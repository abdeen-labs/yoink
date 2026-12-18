// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Starting the window program (`yoink.exe`, next to `yoinkd.exe`) and opening the clips folder,
//! both on a short-lived thread so the main thread never waits on another process.
//!
//! The window program is single-instance: a second start hands over to the running window and
//! exits. `AllowSetForegroundWindow(ASFW_ANY)` right before the start lets that window come to
//! the front.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::Threading::{
    CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS, NORMAL_PRIORITY_CLASS, PROCESS_CREATION_FLAGS,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow, SW_SHOWNORMAL};
use windows::core::{HSTRING, w};

/// The window program's file name.
pub const UI_EXE: &str = "yoink.exe";

/// What would be run to start the window program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchCommand {
    /// `<dir of yoinkd.exe>\yoink.exe`.
    pub program: PathBuf,
    /// Empty, or `--settings`.
    pub args: Vec<String>,
    /// The folder of the executables.
    pub cwd: PathBuf,
}

/// The command starting the window program that lies next to `daemon_exe`, optionally on its
/// settings view. Pure.
pub fn ui_command(daemon_exe: &Path, settings: bool) -> Option<LaunchCommand> {
    let dir = daemon_exe.parent()?.to_path_buf();
    Some(LaunchCommand {
        program: dir.join(UI_EXE),
        args: if settings {
            vec!["--settings".to_owned()]
        } else {
            Vec::new()
        },
        cwd: dir,
    })
}

/// Creation flags of the window program: detached (no console), its own process group, and
/// explicitly `NORMAL_PRIORITY_CLASS`. Without a priority class in the flags, `CreateProcess`
/// gives the child the parent's class when the parent runs below normal or idle, and the daemon
/// runs in `BELOW_NORMAL_PRIORITY_CLASS` (D-16): a window opened from the tray, and every
/// `ffmpeg.exe` it starts, would then run below normal, unlike the same window started from the
/// Start menu.
pub const UI_CREATION_FLAGS: PROCESS_CREATION_FLAGS = PROCESS_CREATION_FLAGS(
    DETACHED_PROCESS.0 | CREATE_NEW_PROCESS_GROUP.0 | NORMAL_PRIORITY_CLASS.0,
);

/// Starts `cmd` detached (no console, its own process group, no inherited standard handles),
/// with this process's environment, and lets go of it.
fn spawn(cmd: &LaunchCommand) {
    if !cmd.program.is_file() {
        log::warn!(
            "the window program was not started: {} does not exist",
            cmd.program.display()
        );
        return;
    }
    // SAFETY: plain call; lets the started window take the foreground (it is ours).
    if let Err(e) = unsafe { AllowSetForegroundWindow(ASFW_ANY) } {
        log::info!("AllowSetForegroundWindow failed: {e}");
    }
    let r = Command::new(&cmd.program)
        .args(&cmd.args)
        .current_dir(&cmd.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(UI_CREATION_FLAGS.0)
        .spawn();
    match r {
        // Dropping the child closes its handles; the process keeps running.
        Ok(child) => log::info!(
            "started {} {} (pid {})",
            cmd.program.display(),
            cmd.args.join(" "),
            child.id()
        ),
        Err(e) => log::warn!(
            "the window program {} could not be started: {e}",
            cmd.program.display()
        ),
    }
}

/// Starts the window program (`--settings` when `settings`) on a short-lived thread.
pub fn open_ui(settings: bool) {
    let cmd = match std::env::current_exe() {
        Ok(exe) => ui_command(&exe, settings),
        Err(e) => {
            log::warn!("the window program was not started: no path of yoinkd.exe ({e})");
            return;
        }
    };
    let Some(cmd) = cmd else {
        log::warn!("the window program was not started: yoinkd.exe has no folder");
        return;
    };
    off_thread("yoink-launch", move || spawn(&cmd));
}

/// Creates `dir` if it is missing and opens it in Explorer, on a short-lived thread. The folder
/// window belongs to the running Explorer (the shell hands the request over), not to a child of
/// the daemon, so it does not inherit the daemon's below-normal priority.
pub fn open_folder(dir: PathBuf) {
    off_thread("yoink-open-folder", move || {
        if let Err(e) = std::fs::create_dir_all(&dir) {
            log::warn!("clips folder {} could not be created: {e}", dir.display());
            return;
        }
        // SAFETY: COM for the shell on this short-lived thread, balanced below.
        let com =
            unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        // SAFETY: plain call; lets the Explorer window take the foreground.
        let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
        let path = HSTRING::from(dir.as_os_str());
        // SAFETY: valid NUL-terminated strings that outlive the call; no owner window.
        let r = unsafe { ShellExecuteW(None, w!("open"), &path, None, None, SW_SHOWNORMAL) };
        // ShellExecuteW returns a value greater than 32 on success.
        if r.0 as isize <= 32 {
            log::warn!(
                "the clips folder {} could not be opened (ShellExecuteW {})",
                dir.display(),
                r.0 as isize
            );
        }
        if com.is_ok() {
            // SAFETY: balances the successful CoInitializeEx above, on the same thread.
            unsafe { CoUninitialize() };
        }
    });
}

fn off_thread(name: &str, f: impl FnOnce() + Send + 'static) {
    if let Err(e) = std::thread::Builder::new().name(name.into()).spawn(f) {
        log::warn!("could not start the {name} thread: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_program_runs_at_normal_priority() {
        for f in [
            NORMAL_PRIORITY_CLASS,
            DETACHED_PROCESS,
            CREATE_NEW_PROCESS_GROUP,
        ] {
            assert_eq!(UI_CREATION_FLAGS.0 & f.0, f.0, "{f:?} missing");
        }
    }

    #[test]
    fn command_next_to_the_daemon() {
        let exe = Path::new(r"C:\Program Files\Yoink\yoinkd.exe");
        let c = ui_command(exe, false).unwrap();
        assert_eq!(c.program, Path::new(r"C:\Program Files\Yoink\yoink.exe"));
        assert!(c.args.is_empty());
        assert_eq!(c.cwd, Path::new(r"C:\Program Files\Yoink"));
        let c = ui_command(exe, true).unwrap();
        assert_eq!(c.program, Path::new(r"C:\Program Files\Yoink\yoink.exe"));
        assert_eq!(c.args, ["--settings"]);
        assert_eq!(c.cwd, Path::new(r"C:\Program Files\Yoink"));
        // A bare file name has an empty parent: the current folder.
        assert_eq!(
            ui_command(Path::new("yoinkd.exe"), false).unwrap().program,
            Path::new("yoink.exe")
        );
        assert_eq!(ui_command(Path::new(""), false), None);
    }
}
