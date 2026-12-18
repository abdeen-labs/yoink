// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The system folder and file dialogs: the shell's `IFileOpenDialog`, owned by the app window
//! (no dialog plugin). Used by the settings page (`pick_folder`, `pick_file`) and the export
//! panel (`export_pick_folder`).
//!
//! The Win32 part ([`show`]) only shows the dialog. Everything around it (where it starts, what
//! a cancelled dialog returns, how a failure reaches the page) is plain code that the tests run
//! with a fake dialog in its place ([`pick`]).

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog,
    IShellItem, SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
};
use windows::core::PCWSTR;

use crate::daemon::IpcErrorDto;
use crate::library::{code, err};

/// A file type offered by the file dialog, such as `FFmpeg` / `ffmpeg.exe`.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
pub struct FileFilter {
    /// Shown in the dialog's type list.
    pub name: String,
    /// A pattern such as `ffmpeg.exe` or `*.exe`; several are separated by `;`.
    pub pattern: String,
}

/// What to ask the user for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DialogKind {
    /// A file-system folder.
    Folder,
    /// An existing file of one of these types.
    File(Vec<FileFilter>),
}

/// One dialog: what it picks, its title and the folder it opens at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DialogRequest {
    pub kind: DialogKind,
    pub title: String,
    /// An existing folder, or `None` to let the shell choose.
    pub start: Option<PathBuf>,
}

/// The nearest existing folder at or above `path` (a file's own folder for a file).
pub fn existing_folder(path: &Path) -> Option<PathBuf> {
    path.ancestors().find(|d| d.is_dir()).map(Path::to_path_buf)
}

/// Where a dialog opens: the page's `start` (a folder or a file) or, when it is empty, the
/// `fallback`; in both cases the nearest folder that exists. `None` when nothing exists.
pub fn start_folder(start: Option<&str>, fallback: Option<&Path>) -> Option<PathBuf> {
    let given = start
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_absolute());
    given
        .as_deref()
        .and_then(existing_folder)
        .or_else(|| fallback.and_then(existing_folder))
}

/// `HRESULT_FROM_WIN32(ERROR_CANCELLED)`: the user closed the dialog.
pub fn is_cancelled(hresult: i32) -> bool {
    hresult as u32 == 0x8007_0000 | ERROR_CANCELLED.0
}

/// Shows a dialog through `show` and turns its result into the command's answer: the chosen
/// path, `None` when cancelled, or an `io` error with the shell's message.
pub fn pick(
    request: &DialogRequest,
    show: impl FnOnce(&DialogRequest) -> Result<Option<PathBuf>, String>,
) -> Result<Option<String>, IpcErrorDto> {
    match show(request) {
        Ok(Some(p)) => {
            log::info!("dialog \"{}\": {}", request.title, p.display());
            Ok(Some(p.to_string_lossy().into_owned()))
        }
        Ok(None) => Ok(None),
        Err(m) => {
            log::warn!("dialog \"{}\" failed: {m}", request.title);
            Err(err(code::IO, m))
        }
    }
}

fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
    s.encode_wide().chain([0]).collect()
}

/// Shows the dialog owned by window `owner`. `Ok(None)` when the user cancels. Call on an STA
/// thread (`library::shell::on_sta_thread`).
pub fn show(owner: isize, request: &DialogRequest) -> Result<Option<PathBuf>, String> {
    // SAFETY: plain COM creation on a thread with COM initialised (`on_sta_thread`).
    let dialog: IFileOpenDialog =
        unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) }
            .map_err(|e| format!("The dialog is not available ({}).", e.message()))?;
    let title = wide(std::ffi::OsStr::new(&request.title));
    // The filter strings must outlive SetFileTypes; keep them here.
    let filters: Vec<(Vec<u16>, Vec<u16>)> = match &request.kind {
        DialogKind::Folder => Vec::new(),
        DialogKind::File(f) => f
            .iter()
            .map(|f| {
                let label = format!("{} ({})", f.name, f.pattern);
                (
                    wide(std::ffi::OsStr::new(&label)),
                    wide(std::ffi::OsStr::new(&f.pattern)),
                )
            })
            .collect(),
    };
    let specs: Vec<COMDLG_FILTERSPEC> = filters
        .iter()
        .map(|(n, p)| COMDLG_FILTERSPEC {
            pszName: PCWSTR(n.as_ptr()),
            pszSpec: PCWSTR(p.as_ptr()),
        })
        .collect();
    // SAFETY: `dialog` is a valid IFileOpenDialog; every string and the filter array outlive
    // the calls that use them (they live until the end of this function).
    unsafe {
        let opts = dialog.GetOptions().map_err(|e| e.message())?;
        let extra = match request.kind {
            DialogKind::Folder => FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM,
            DialogKind::File(_) => FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM,
        };
        dialog.SetOptions(opts | extra).map_err(|e| e.message())?;
        let _ = dialog.SetTitle(PCWSTR(title.as_ptr()));
        if !specs.is_empty() {
            dialog.SetFileTypes(&specs).map_err(|e| e.message())?;
        }
        if let Some(dir) = &request.start {
            let name = wide(dir.as_os_str());
            if let Ok(item) =
                SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(name.as_ptr()), None)
            {
                let _ = dialog.SetFolder(&item);
            }
        }
        match dialog.Show(Some(HWND(owner as *mut c_void))) {
            Ok(()) => {}
            Err(e) if is_cancelled(e.code().0) => return Ok(None),
            Err(e) => return Err(e.message()),
        }
        let item = dialog.GetResult().map_err(|e| e.message())?;
        let name = item
            .GetDisplayName(SIGDN_FILESYSPATH)
            .map_err(|e| e.message())?;
        let path = name.to_string().map_err(|e| e.to_string());
        CoTaskMemFree(Some(name.0 as *const c_void));
        Ok(Some(PathBuf::from(path?)))
    }
}
