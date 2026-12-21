// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

//! Windows shell calls of the library: Recycle Bin, Explorer, the clipboard and a rename that
//! never replaces. Callers have already checked every path with the guard.

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use windows::Win32::Foundation::{
    E_ABORT, E_NOINTERFACE, E_POINTER, GlobalFree, HANDLE, HGLOBAL, HWND, POINT, S_OK,
};
use windows::Win32::Storage::FileSystem::{MOVE_FILE_FLAGS, MoveFileExW};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
    CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GLOBAL_ALLOC_FLAGS, GMEM_MOVEABLE, GMEM_ZEROINIT, GlobalAlloc, GlobalLock, GlobalUnlock,
};
use windows::Win32::System::Ole::{CF_HDROP, DROPEFFECT_COPY};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    DROPFILES, FILEOPERATION_FLAGS, FOF_ALLOWUNDO, FOF_NO_UI, FOFX_EARLYFAILURE,
    FOFX_RECYCLEONDELETE, FileOperation, IFileOperation, IFileOperationProgressSink,
    IFileOperationProgressSink_Vtbl, ILCreateFromPathW, ILFree, IShellItem,
    SHCreateItemFromParsingName, SHOpenFolderAndSelectItems, ShellExecuteW,
    TSF_DELETE_RECYCLE_IF_POSSIBLE,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{GUID, HRESULT, IUnknown, IUnknown_Vtbl, Interface, PCWSTR, w};

/// `path` as NUL-terminated UTF-16 (exactly, including names that are not valid Unicode).
fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

/// The Win32 error inside an `HRESULT_FROM_WIN32` value, as an `io::Error`.
fn io_error(e: &windows::core::Error) -> std::io::Error {
    let hr = e.code().0 as u32;
    if hr & 0xFFFF_0000 == 0x8007_0000 {
        std::io::Error::from_raw_os_error((hr & 0xFFFF) as i32)
    } else {
        std::io::Error::other(e.message())
    }
}

/// Runs `f` on a new thread in a single-threaded COM apartment (the shell's file operation and
/// Explorer calls require one) and returns its result.
pub fn on_sta_thread<T, F>(f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    std::thread::Builder::new()
        .name("yoink-shell".into())
        .spawn(move || {
            let flags = COINIT(COINIT_APARTMENTTHREADED.0 | COINIT_DISABLE_OLE1DDE.0);
            // SAFETY: no reserved pointer is passed; a successful call is balanced by
            // CoUninitialize below, on this same thread.
            let hr = unsafe { CoInitializeEx(None, flags) };
            let out = f();
            if hr.is_ok() {
                // SAFETY: balances the successful CoInitializeEx above on the same thread.
                unsafe { CoUninitialize() };
            }
            out
        })
        .map_err(|e| e.to_string())?
        .join()
        .map_err(|_| "the shell thread failed".to_owned())
}

/// Renames `src` to `dst` in place; fails (instead of replacing) when `dst` exists. A change of
/// letter case only is allowed.
pub fn move_no_replace(src: &Path, dst: &Path) -> std::io::Result<()> {
    let s = wide(src);
    let d = wide(dst);
    // SAFETY: both buffers are NUL-terminated UTF-16 that outlive the call; flags 0 means no
    // replacing and no copying across volumes.
    unsafe { MoveFileExW(PCWSTR(s.as_ptr()), PCWSTR(d.as_ptr()), MOVE_FILE_FLAGS(0)) }
        .map_err(|e| io_error(&e))
}

// ---------------------------------------------------------------------------------------------
// Recycle Bin

/// A minimal `IFileOperationProgressSink` that notes whether the shell is about to destroy an
/// item instead of recycling it, and cancels the operation when it is.
#[repr(C)]
struct RecycleSink {
    /// Must be first: COM callers see a pointer to this field.
    vtbl: *const IFileOperationProgressSink_Vtbl,
    refs: AtomicU32,
    would_destroy: AtomicBool,
}

static SINK_VTBL: IFileOperationProgressSink_Vtbl = IFileOperationProgressSink_Vtbl {
    base__: IUnknown_Vtbl {
        QueryInterface: sink_query_interface,
        AddRef: sink_add_ref,
        Release: sink_release,
    },
    StartOperations: sink_ok_0,
    FinishOperations: sink_finish,
    PreRenameItem: sink_ok_pre3,
    PostRenameItem: sink_ok_post_rename,
    PreMoveItem: sink_ok_pre4,
    PostMoveItem: sink_ok_post6,
    PreCopyItem: sink_ok_pre4,
    PostCopyItem: sink_ok_post6,
    PreDeleteItem: sink_pre_delete,
    PostDeleteItem: sink_ok_post_delete,
    PreNewItem: sink_ok_pre3,
    PostNewItem: sink_ok_post_new,
    UpdateProgress: sink_ok_progress,
    ResetTimer: sink_ok_0,
    PauseTimer: sink_ok_0,
    ResumeTimer: sink_ok_0,
};

unsafe extern "system" fn sink_query_interface(
    this: *mut c_void,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    // SAFETY: COM passes a valid IID pointer (checked for null) and a writable out pointer.
    let wanted = unsafe { iid.as_ref() }.copied();
    let ok = wanted.is_some_and(|g| g == IUnknown::IID || g == IFileOperationProgressSink::IID);
    if ok {
        // SAFETY: `this` is a live RecycleSink (COM only calls through a reference we handed
        // out); the AddRef keeps it alive for the new pointer written to `out`.
        unsafe {
            sink_add_ref(this);
            *out = this;
        }
        S_OK
    } else {
        // SAFETY: `out` is writable (checked for null above).
        unsafe { *out = std::ptr::null_mut() };
        E_NOINTERFACE
    }
}

unsafe extern "system" fn sink_add_ref(this: *mut c_void) -> u32 {
    // SAFETY: `this` points to a live RecycleSink: the caller holds a reference.
    let sink = unsafe { &*(this as *const RecycleSink) };
    sink.refs.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn sink_release(this: *mut c_void) -> u32 {
    // SAFETY: `this` points to a live RecycleSink: the caller gives up a reference it holds.
    let left = unsafe { &*(this as *const RecycleSink) }
        .refs
        .fetch_sub(1, Ordering::AcqRel)
        - 1;
    if left == 0 {
        // SAFETY: the last reference is gone, so nothing else can reach the object; it was
        // created by Box::into_raw in `RecycleSink::create`.
        drop(unsafe { Box::from_raw(this as *mut RecycleSink) });
    }
    left
}

unsafe extern "system" fn sink_pre_delete(
    this: *mut c_void,
    flags: u32,
    _item: *mut c_void,
) -> HRESULT {
    if flags & (TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32) != 0 {
        return S_OK;
    }
    // SAFETY: `this` points to a live RecycleSink: the shell holds a reference while calling.
    let sink = unsafe { &*(this as *const RecycleSink) };
    sink.would_destroy.store(true, Ordering::Release);
    E_ABORT
}

unsafe extern "system" fn sink_ok_0(_this: *mut c_void) -> HRESULT {
    S_OK
}
unsafe extern "system" fn sink_finish(_this: *mut c_void, _hr: HRESULT) -> HRESULT {
    S_OK
}
unsafe extern "system" fn sink_ok_pre3(
    _: *mut c_void,
    _: u32,
    _: *mut c_void,
    _: PCWSTR,
) -> HRESULT {
    S_OK
}
unsafe extern "system" fn sink_ok_pre4(
    _: *mut c_void,
    _: u32,
    _: *mut c_void,
    _: *mut c_void,
    _: PCWSTR,
) -> HRESULT {
    S_OK
}
unsafe extern "system" fn sink_ok_post_rename(
    _: *mut c_void,
    _: u32,
    _: *mut c_void,
    _: PCWSTR,
    _: HRESULT,
    _: *mut c_void,
) -> HRESULT {
    S_OK
}
unsafe extern "system" fn sink_ok_post6(
    _: *mut c_void,
    _: u32,
    _: *mut c_void,
    _: *mut c_void,
    _: PCWSTR,
    _: HRESULT,
    _: *mut c_void,
) -> HRESULT {
    S_OK
}
unsafe extern "system" fn sink_ok_post_delete(
    _: *mut c_void,
    _: u32,
    _: *mut c_void,
    _: HRESULT,
    _: *mut c_void,
) -> HRESULT {
    S_OK
}
#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn sink_ok_post_new(
    _: *mut c_void,
    _: u32,
    _: *mut c_void,
    _: PCWSTR,
    _: PCWSTR,
    _: u32,
    _: HRESULT,
    _: *mut c_void,
) -> HRESULT {
    S_OK
}
unsafe extern "system" fn sink_ok_progress(_: *mut c_void, _: u32, _: u32) -> HRESULT {
    S_OK
}

impl RecycleSink {
    /// A new sink as a COM interface (holding the only reference) and a pointer for reading its
    /// flag while that interface is alive.
    fn create() -> (IFileOperationProgressSink, *const RecycleSink) {
        let raw = Box::into_raw(Box::new(RecycleSink {
            vtbl: &SINK_VTBL,
            refs: AtomicU32::new(1),
            would_destroy: AtomicBool::new(false),
        }));
        // SAFETY: `raw` is a valid object whose first field is a vtable pointer of the
        // interface's layout, with one reference that the returned interface now owns.
        let iface = unsafe { IFileOperationProgressSink::from_raw(raw as *mut c_void) };
        (iface, raw)
    }
}

/// Moves one file to the Recycle Bin with no shell UI. Never deletes for good: when the shell
/// would destroy the file instead (no Recycle Bin on that drive, or the file is too large for
/// it) the operation is canceled and an error returned. Call on an STA thread.
pub fn recycle(path: &Path) -> Result<(), String> {
    let name = wide(path);
    // SAFETY: plain COM creation on a thread with COM initialized (`on_sta_thread`).
    let op: IFileOperation = unsafe { CoCreateInstance(&FileOperation, None, CLSCTX_ALL) }
        .map_err(|e| format!("The Recycle Bin is not available ({}).", e.message()))?;
    let flags = FILEOPERATION_FLAGS(
        FOF_NO_UI.0 | FOF_ALLOWUNDO.0 | FOFX_RECYCLEONDELETE.0 | FOFX_EARLYFAILURE.0,
    );
    // SAFETY: `op` is a valid IFileOperation; `name` is NUL-terminated and outlives the call.
    let item: IShellItem = unsafe {
        op.SetOperationFlags(flags)
            .and_then(|()| SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None))
    }
    .map_err(|e| io_error(&e).to_string())?;
    let (sink, state) = RecycleSink::create();
    // SAFETY: `item` and `sink` are valid interfaces kept alive across the calls.
    let performed = unsafe {
        op.DeleteItem(&item, &sink)
            .and_then(|()| op.PerformOperations())
    };
    // SAFETY: `state` points to the sink, which `sink` (still alive here) keeps alive.
    let destroyed = unsafe { &*state }.would_destroy.load(Ordering::Acquire);
    drop(sink);
    if destroyed {
        return Err(
            "Not deleted: this drive has no Recycle Bin, or the clip is too large for it.".into(),
        );
    }
    if let Err(e) = performed {
        return Err(format!("Not deleted: {}", io_error(&e)));
    }
    // SAFETY: `op` is a valid IFileOperation that has run.
    let aborted = unsafe { op.GetAnyOperationsAborted() }.is_ok_and(|b| b.as_bool());
    if aborted || path.exists() {
        return Err("Not deleted: the file could not be moved to the Recycle Bin.".into());
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Explorer

/// Opens Explorer on the file's folder with the file selected. Call on an STA thread.
pub fn reveal(path: &Path) -> Result<(), String> {
    let name = wide(path);
    // SAFETY: `name` is NUL-terminated and outlives the call.
    let pidl = unsafe { ILCreateFromPathW(PCWSTR(name.as_ptr())) };
    if pidl.is_null() {
        return Err(format!("{} cannot be shown.", path.display()));
    }
    // SAFETY: `pidl` is a valid absolute item id list; with no children the shell opens its
    // parent folder and selects it.
    let r = unsafe { SHOpenFolderAndSelectItems(pidl, None, 0) };
    // SAFETY: `pidl` came from ILCreateFromPathW and is freed exactly once.
    unsafe { ILFree(Some(pidl)) };
    r.map_err(|e| e.message())
}

/// An absolute item id list from `ILCreateFromPathW`, freed exactly once on drop.
struct Pidl(*mut ITEMIDLIST);

impl Pidl {
    fn from_path(path: &Path) -> Result<Pidl, String> {
        let name = wide(path);
        // SAFETY: `name` is NUL-terminated and outlives the call.
        let pidl = unsafe { ILCreateFromPathW(PCWSTR(name.as_ptr())) };
        if pidl.is_null() {
            Err(format!("{} cannot be shown.", path.display()))
        } else {
            Ok(Pidl(pidl))
        }
    }
}

impl Drop for Pidl {
    fn drop(&mut self) {
        // SAFETY: the list came from ILCreateFromPathW (never null here) and this is its only
        // owner, so it is freed exactly once.
        unsafe { ILFree(Some(self.0)) };
    }
}

/// Opens one Explorer window on `dir` with all of `files` (which lie in it) selected. Call on
/// an STA thread.
pub fn reveal_in_folder(dir: &Path, files: &[PathBuf]) -> Result<(), String> {
    let folder = Pidl::from_path(dir)?;
    let items = files
        .iter()
        .map(|f| Pidl::from_path(f))
        .collect::<Result<Vec<_>, _>>()?;
    let list: Vec<*const ITEMIDLIST> = items.iter().map(|p| p.0 as *const ITEMIDLIST).collect();
    // SAFETY: `folder` and every entry of `list` are valid absolute item id lists, owned by
    // `folder` and `items`, which outlive the call. The shell accepts absolute lists for the
    // items as well as ones relative to the folder.
    let r = unsafe { SHOpenFolderAndSelectItems(folder.0, Some(&list), 0) };
    r.map_err(|e| e.message())
}

/// Opens a folder in Explorer. Call on an STA thread.
pub fn open_folder(dir: &Path) -> Result<(), String> {
    let name = wide(dir);
    // SAFETY: `name` is NUL-terminated and outlives the call; the other strings are static or
    // null, as ShellExecuteW allows.
    let h = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(name.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    // ShellExecuteW reports success with a value above 32.
    if h.0 as isize > 32 {
        Ok(())
    } else {
        Err(format!("{} cannot be opened.", dir.display()))
    }
}

// ---------------------------------------------------------------------------------------------
// Clipboard

/// The `CF_HDROP` payload: a `DROPFILES` header followed by the paths as a double-NUL-terminated
/// UTF-16 list.
pub fn drop_files_bytes(paths: &[PathBuf]) -> Vec<u8> {
    let header = std::mem::size_of::<DROPFILES>();
    let mut list: Vec<u16> = Vec::new();
    for p in paths {
        list.extend(p.as_os_str().encode_wide());
        list.push(0);
    }
    list.push(0);
    let df = DROPFILES {
        pFiles: header as u32,
        pt: POINT { x: 0, y: 0 },
        fNC: false.into(),
        fWide: true.into(),
    };
    let mut bytes = Vec::with_capacity(header + list.len() * 2);
    bytes.extend_from_slice(&df.pFiles.to_le_bytes());
    bytes.extend_from_slice(&df.pt.x.to_le_bytes());
    bytes.extend_from_slice(&df.pt.y.to_le_bytes());
    bytes.extend_from_slice(&df.fNC.0.to_le_bytes());
    bytes.extend_from_slice(&df.fWide.0.to_le_bytes());
    debug_assert_eq!(bytes.len(), header);
    for c in list {
        bytes.extend_from_slice(&c.to_le_bytes());
    }
    bytes
}

/// A movable global memory block holding `bytes`.
fn global_copy(bytes: &[u8]) -> Result<HGLOBAL, String> {
    let flags = GLOBAL_ALLOC_FLAGS(GMEM_MOVEABLE.0 | GMEM_ZEROINIT.0);
    // SAFETY: plain allocation; the size is that of `bytes` (at least 1).
    let h = unsafe { GlobalAlloc(flags, bytes.len().max(1)) }.map_err(|e| e.message())?;
    // SAFETY: `h` is a fresh movable block of at least `bytes.len()` bytes; it is locked for the
    // copy and unlocked right after.
    unsafe {
        let p = GlobalLock(h) as *mut u8;
        if p.is_null() {
            return Err("GlobalLock failed".into());
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
        // GlobalUnlock reports "not locked any more" as an error with code 0.
        let _ = GlobalUnlock(h);
    }
    Ok(h)
}

/// Puts `paths` on the clipboard as files (`CF_HDROP` with "Preferred DropEffect" = copy), so
/// pasting into Explorer copies them and pasting into a chat app attaches them.
pub fn copy_files(owner: isize, paths: &[PathBuf]) -> Result<(), String> {
    let hwnd = HWND(owner as *mut c_void);
    let mut opened = false;
    for _ in 0..10 {
        // SAFETY: `hwnd` is the app window (or null); the clipboard is closed below.
        if unsafe { OpenClipboard(Some(hwnd)) }.is_ok() {
            opened = true;
            break;
        }
        // Another program has the clipboard open for a moment.
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    if !opened {
        return Err("The clipboard is in use by another program.".into());
    }
    let result = (|| -> Result<(), String> {
        // SAFETY: the clipboard is open by this thread.
        unsafe { EmptyClipboard() }.map_err(|e| e.message())?;
        let files = global_copy(&drop_files_bytes(paths))?;
        // SAFETY: the clipboard is open and owned; on success the system owns `files`.
        if let Err(e) = unsafe { SetClipboardData(u32::from(CF_HDROP.0), Some(HANDLE(files.0))) } {
            // SAFETY: the block was not taken by the clipboard, so it is still ours to free.
            let _ = unsafe { GlobalFree(Some(files)) };
            return Err(e.message());
        }
        // SAFETY: the name is a static NUL-terminated string.
        let effect_format = unsafe { RegisterClipboardFormatW(w!("Preferred DropEffect")) };
        if effect_format != 0 {
            let effect = global_copy(&(DROPEFFECT_COPY.0).to_le_bytes())?;
            // SAFETY: as above; the system owns `effect` on success.
            if let Err(e) = unsafe { SetClipboardData(effect_format, Some(HANDLE(effect.0))) } {
                log::debug!("clipboard: Preferred DropEffect not set: {e}");
                // SAFETY: not taken by the clipboard, so still ours to free.
                let _ = unsafe { GlobalFree(Some(effect)) };
            }
        }
        Ok(())
    })();
    // SAFETY: balances the successful OpenClipboard above.
    if let Err(e) = unsafe { CloseClipboard() } {
        log::debug!("CloseClipboard: {e}");
    }
    result
}
