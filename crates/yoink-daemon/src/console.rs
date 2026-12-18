// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Console output for a `windows`-subsystem binary, and Ctrl+C.
//!
//! When the standard handles were inherited (redirected to a pipe or file, as cargo tests and
//! scripts do), they are used as they are. Otherwise the process attaches to its parent's console
//! and points stdout and stderr at it. Rust's `std` looks the handles up on every write, so
//! `println!` / `eprintln!` work afterwards.

use std::sync::atomic::{AtomicIsize, Ordering};

use windows::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TYPE_UNKNOWN,
    GetFileType, OPEN_EXISTING,
};
use windows::Win32::System::Console::{
    ATTACH_PARENT_PROCESS, AttachConsole, CTRL_BREAK_EVENT, CTRL_C_EVENT, CTRL_CLOSE_EVENT,
    GetStdHandle, STD_ERROR_HANDLE, STD_HANDLE, STD_OUTPUT_HANDLE, SetConsoleCtrlHandler,
    SetStdHandle,
};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
use windows::core::{BOOL, w};

/// The window that Ctrl+C closes (0 = none yet).
static CTRL_TARGET: AtomicIsize = AtomicIsize::new(0);

fn usable(which: STD_HANDLE) -> bool {
    // SAFETY: plain query of this process's standard handle.
    match unsafe { GetStdHandle(which) } {
        Ok(h) if !h.is_invalid() && !h.0.is_null() => {
            // SAFETY: `h` is a handle this process owns as a standard handle.
            (unsafe { GetFileType(h) }) != FILE_TYPE_UNKNOWN
        }
        _ => false,
    }
}

/// Makes stdout and stderr usable: inherited handles if valid, else the parent's console.
/// Returns false when neither exists (output then goes nowhere, which is harmless).
pub fn setup() -> bool {
    let out_ok = usable(STD_OUTPUT_HANDLE);
    let err_ok = usable(STD_ERROR_HANDLE);
    if out_ok && err_ok {
        return true;
    }
    // SAFETY: plain call; fails harmlessly when there is no parent console.
    if unsafe { AttachConsole(ATTACH_PARENT_PROCESS) }.is_err() {
        return out_ok || err_ok;
    }
    // SAFETY: opens the attached console's output buffer; the handle stays open for the life of
    // the process as a standard handle.
    let conout: Option<HANDLE> = unsafe {
        CreateFileW(
            w!("CONOUT$"),
            (GENERIC_READ | GENERIC_WRITE).0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
    }
    .ok();
    if let Some(h) = conout {
        if !out_ok {
            // SAFETY: `h` is a valid console handle owned for the rest of the process.
            let _ = unsafe { SetStdHandle(STD_OUTPUT_HANDLE, h) };
        }
        if !err_ok {
            // SAFETY: as above.
            let _ = unsafe { SetStdHandle(STD_ERROR_HANDLE, h) };
        }
        // Start on a fresh line: the shell has already printed its prompt.
        println!();
        true
    } else {
        out_ok || err_ok
    }
}

unsafe extern "system" fn ctrl_handler(ctrl: u32) -> BOOL {
    if ctrl == CTRL_C_EVENT || ctrl == CTRL_BREAK_EVENT || ctrl == CTRL_CLOSE_EVENT {
        let h = CTRL_TARGET.load(Ordering::Acquire);
        if h != 0 {
            // SAFETY: posting to a window handle is safe even if the window is gone (it fails).
            let _ =
                unsafe { PostMessageW(Some(HWND(h as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0)) };
            return BOOL(1);
        }
    }
    BOOL(0)
}

/// Routes Ctrl+C / Ctrl+Break / console close to `WM_CLOSE` on `hwnd`.
pub fn install_ctrl_handler(hwnd: HWND) {
    CTRL_TARGET.store(hwnd.0 as isize, Ordering::Release);
    // SAFETY: `ctrl_handler` is a valid `extern "system"` routine that lives for the program.
    if let Err(e) = unsafe { SetConsoleCtrlHandler(Some(ctrl_handler), true) } {
        log::warn!("SetConsoleCtrlHandler failed: {e}");
    }
}
