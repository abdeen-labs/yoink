// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The export folder dialog: the shell's `IFileOpenDialog` picking a file-system folder, owned
//! by the app window (no dialog plugin). Call on an STA thread (`shell::on_sta_thread`).

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::{
    FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, IShellItem,
    SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
};
use windows::core::{PCWSTR, w};

/// The nearest existing folder at or above `dir`.
fn existing_ancestor(dir: &Path) -> Option<&Path> {
    dir.ancestors().find(|d| d.is_dir())
}

/// Shows the folder dialog owned by `owner`, opened at `start` (or its nearest existing parent).
/// `Ok(None)` when the user cancels.
pub fn pick_folder(owner: isize, start: &Path) -> Result<Option<PathBuf>, String> {
    // SAFETY: plain COM creation on a thread with COM initialised (`on_sta_thread`).
    let dialog: IFileOpenDialog =
        unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) }
            .map_err(|e| format!("The folder dialog is not available ({}).", e.message()))?;
    // SAFETY: `dialog` is a valid IFileOpenDialog; the strings outlive the calls.
    unsafe {
        let opts = dialog.GetOptions().map_err(|e| e.message())?;
        dialog
            .SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)
            .map_err(|e| e.message())?;
        let _ = dialog.SetTitle(w!("Export folder"));
        if let Some(dir) = existing_ancestor(start) {
            let name: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
            if let Ok(item) =
                SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(name.as_ptr()), None)
            {
                let _ = dialog.SetFolder(&item);
            }
        }
        match dialog.Show(Some(HWND(owner as *mut c_void))) {
            Ok(()) => {}
            // HRESULT_FROM_WIN32(ERROR_CANCELLED): the user closed the dialog.
            Err(e) if e.code().0 as u32 == 0x8007_0000 | ERROR_CANCELLED.0 => return Ok(None),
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
