// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Starting `yoinkd.exe` from the directory of the running executable.

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::{
    CREATE_NEW_PROCESS_GROUP, CreateProcessW, DETACHED_PROCESS, PROCESS_INFORMATION, STARTUPINFOW,
};
use windows::core::{PCWSTR, PWSTR};
use yoink_win::util::to_wide;

/// File name of the daemon executable.
pub const DAEMON_EXE: &str = "yoinkd.exe";

/// Path of `yoinkd.exe` next to the running executable.
fn daemon_path() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| format!("cannot locate yoink.exe: {e}"))?;
    let dir = exe
        .parent()
        .ok_or_else(|| "yoink.exe has no parent directory".to_owned())?;
    Ok(dir.join(DAEMON_EXE))
}

/// Spawns `yoinkd.exe` from the directory of the running executable: detached, without a
/// console window and without inheriting any handle. Returns an error if the file is missing or
/// the process cannot be created. The child inherits the environment (and so the profile).
pub fn start_daemon() -> Result<(), String> {
    let path = daemon_path()?;
    if !path.is_file() {
        return Err(format!("{} was not found", path.display()));
    }
    spawn_detached(&path)
}

fn spawn_detached(path: &Path) -> Result<(), String> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let app = to_wide(&path.to_string_lossy());
    let cwd = to_wide(&dir.to_string_lossy());
    // CreateProcessW may write into the command line buffer, so it must be mutable.
    let mut cmdline = to_wide(&format!("\"{}\"", path.to_string_lossy()));
    let startup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    let mut info = PROCESS_INFORMATION::default();
    // SAFETY: every string is a NUL-terminated UTF-16 buffer that outlives the call; `cmdline`
    // is writable as CreateProcessW requires; `startup` and `info` are valid for reads and
    // writes respectively; no handles are inherited and no environment block is passed (the
    // child gets a copy of ours).
    unsafe {
        CreateProcessW(
            PCWSTR(app.as_ptr()),
            Some(PWSTR(cmdline.as_mut_ptr())),
            None,
            None,
            false,
            DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP,
            None,
            PCWSTR(cwd.as_ptr()),
            &startup,
            &mut info,
        )
    }
    .map_err(|e| format!("could not start {}: {e}", path.display()))?;
    log::info!("started {} (pid {})", path.display(), info.dwProcessId);
    // SAFETY: both handles were just returned by CreateProcessW and are owned by us; closing
    // them does not affect the child.
    unsafe {
        let _ = CloseHandle(info.hThread);
        let _ = CloseHandle(info.hProcess);
    }
    Ok(())
}
