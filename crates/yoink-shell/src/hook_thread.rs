// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! A dedicated thread for the low-level keyboard hook. Windows calls a `WH_KEYBOARD_LL` hook
//! synchronously, for every key press on the machine, on the thread that installed it; if that
//! thread is busy (the daemon's main thread blocks while the pipeline starts or stops) or starved
//! (the daemon runs below normal priority), the user's keyboard lags, and Windows silently
//! removes a hook that times out. This thread does nothing but pump messages, at time-critical
//! priority (the callback compares one number and returns, so this costs nothing).

use std::sync::mpsc;
use std::thread::JoinHandle;

use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Threading::{
    GetCurrentThread, GetCurrentThreadId, GetThreadPriority, SetThreadPriority,
    THREAD_PRIORITY_TIME_CRITICAL,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, WM_QUIT,
    WM_USER,
};

use crate::error::ShellError;
use crate::hook::{HookHotkey, Mods};

/// Owns a thread ("yoink-hook") that installs the hook and does nothing but pump its messages.
/// Dropping it quits the thread, which removes the hook on its own thread, and joins it.
pub struct HookThread {
    handle: Option<JoinHandle<()>>,
    thread_id: u32,
    priority: i32,
}

impl HookThread {
    /// Starts the thread "yoink-hook", raises it to `THREAD_PRIORITY_TIME_CRITICAL`, installs the
    /// hook there and returns once the install has succeeded or failed. When `vk` goes down with
    /// exactly `mods` held, `msg` is posted to `hwnd` (a window of any thread) with `wParam` and
    /// `lParam` 0. One hook per process, shared with [`HookHotkey::install`]: a second spawn
    /// while one lives returns [`ShellError::HookAlreadyInstalled`].
    pub fn spawn(hwnd: isize, msg: u32, vk: u32, mods: Mods) -> Result<HookThread, ShellError> {
        let (tx, rx) = mpsc::channel::<Result<(u32, i32), ShellError>>();
        let handle = std::thread::Builder::new()
            .name("yoink-hook".into())
            .spawn(move || run(hwnd, msg, vk, mods, tx))
            .map_err(|e| {
                log::warn!("hook thread: spawn failed: {e}");
                ShellError::Failed("spawning the hook thread")
            })?;
        match rx.recv() {
            Ok(Ok((thread_id, priority))) => Ok(HookThread {
                handle: Some(handle),
                thread_id,
                priority,
            }),
            Ok(Err(e)) => {
                let _ = handle.join();
                Err(e)
            }
            Err(_) => {
                let _ = handle.join();
                Err(ShellError::Failed("the hook thread"))
            }
        }
    }

    /// The thread priority the hook thread read back after raising itself. For tests.
    #[doc(hidden)]
    pub fn priority(&self) -> i32 {
        self.priority
    }
}

impl Drop for HookThread {
    fn drop(&mut self) {
        // SAFETY: plain call; the thread's queue exists (created before it reported back).
        if let Err(e) = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) }
        {
            log::warn!("hook thread: PostThreadMessageW(WM_QUIT) failed: {e}");
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

/// The thread body: raise priority, create the queue, install, report, pump until WM_QUIT.
fn run(
    hwnd: isize,
    msg: u32,
    vk: u32,
    mods: Mods,
    tx: mpsc::Sender<Result<(u32, i32), ShellError>>,
) {
    // SAFETY: plain calls on the current thread's pseudo-handle.
    let priority = unsafe {
        if let Err(e) = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) {
            log::warn!("hook thread: SetThreadPriority failed: {e}");
        }
        GetThreadPriority(GetCurrentThread())
    };
    let mut m = MSG::default();
    // Creates this thread's message queue before the id is handed out, so a WM_QUIT posted by
    // Drop cannot be lost.
    // SAFETY: `m` is a valid MSG; PM_NOREMOVE leaves the (empty) queue untouched.
    let _ = unsafe { PeekMessageW(&mut m, None, WM_USER, WM_USER, PM_NOREMOVE) };
    let hook = match HookHotkey::install(hwnd, msg, vk, mods) {
        Ok(h) => h,
        Err(e) => {
            let _ = tx.send(Err(e));
            return;
        }
    };
    // SAFETY: plain call.
    let id = unsafe { GetCurrentThreadId() };
    if tx.send(Ok((id, priority))).is_err() {
        return;
    }
    // The hook procedure runs inside GetMessageW. No timers, no polling.
    // SAFETY: standard message loop on this thread.
    while unsafe { GetMessageW(&mut m, None, 0, 0) }.0 > 0 {
        // SAFETY: `m` was filled by GetMessageW.
        unsafe { DispatchMessageW(&m) };
    }
    drop(hook);
}
