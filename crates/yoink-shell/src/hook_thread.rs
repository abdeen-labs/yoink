// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! A dedicated thread for the low-level keyboard hook. Windows calls a `WH_KEYBOARD_LL` hook
//! synchronously, for every key press on the machine, on the thread that installed it; if that
//! thread is busy (the daemon's main thread blocks while the pipeline starts or stops) or starved
//! (the daemon runs below normal priority), the user's keyboard lags, and Windows silently
//! removes a hook that times out. This thread does nothing but pump messages, at time-critical
//! priority (the callback compares one number and returns, so this costs nothing).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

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

/// How long [`HookThread::spawn`] waits for the thread to report its install.
pub const SPAWN_TIMEOUT: Duration = Duration::from_secs(2);

/// What the thread reports: its id and priority, or why the install failed.
type Report = Result<(u32, i32), ShellError>;

/// Owns a thread ("yoink-hook") that installs the hook and does nothing but pump its messages.
/// Dropping it quits the thread, which removes the hook on its own thread, and joins it.
pub struct HookThread {
    handle: Option<JoinHandle<()>>,
    thread_id: u32,
    priority: i32,
}

impl HookThread {
    /// Starts the thread "yoink-hook", raises it to `THREAD_PRIORITY_TIME_CRITICAL`, installs the
    /// hook there and returns once the install has succeeded or failed, or after 2 s
    /// ([`ShellError::Timeout`]; the thread is then told to exit and removes the hook itself if
    /// it installs one later). When `vk` goes down with exactly `mods` held, `msg` is posted to
    /// `hwnd` (a window of any thread) with `wParam` and `lParam` 0. One hook per process,
    /// shared with [`HookHotkey::install`]: a second spawn while one lives returns
    /// [`ShellError::HookAlreadyInstalled`].
    pub fn spawn(hwnd: isize, msg: u32, vk: u32, mods: Mods) -> Result<HookThread, ShellError> {
        spawn_with(SPAWN_TIMEOUT, move || {
            HookHotkey::install(hwnd, msg, vk, mods)
        })
    }

    /// The thread priority the hook thread read back after raising itself. For tests.
    #[doc(hidden)]
    pub fn priority(&self) -> i32 {
        self.priority
    }
}

/// [`HookThread::spawn`] with the install step and the timeout given, so the timeout path can be
/// tested without a real hook. `install` runs on the new thread; what it returns is dropped
/// there when the thread exits.
fn spawn_with<H: 'static>(
    timeout: Duration,
    install: impl FnOnce() -> Result<H, ShellError> + Send + 'static,
) -> Result<HookThread, ShellError> {
    let (tx, rx) = mpsc::channel::<Report>();
    let abandoned = Arc::new(AtomicBool::new(false));
    let gone = abandoned.clone();
    let handle = std::thread::Builder::new()
        .name("yoink-hook".into())
        .spawn(move || run(install, tx, &gone))
        .map_err(|e| {
            log::warn!("hook thread: spawn failed: {e}");
            ShellError::Failed("spawning the hook thread")
        })?;
    match rx.recv_timeout(timeout) {
        Ok(Ok((thread_id, priority))) => Ok(HookThread {
            handle: Some(handle),
            thread_id,
            priority,
        }),
        Ok(Err(e)) => {
            let _ = handle.join();
            Err(e)
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            let _ = handle.join();
            Err(ShellError::Failed("the hook thread"))
        }
        Err(mpsc::RecvTimeoutError::Timeout) => {
            log::warn!(
                "hook thread: no report within {} ms; telling it to exit",
                timeout.as_millis()
            );
            // From here on the thread exits on its own after an install (it checks the flag
            // after reporting). A report that got in before the flag was set is answered here.
            abandoned.store(true, Ordering::SeqCst);
            if let Ok(Ok((id, _))) = rx.try_recv() {
                quit(id);
            }
            // Not joined: the thread may still be stuck in the install; it ends by itself.
            drop(handle);
            Err(ShellError::Timeout("the hook thread"))
        }
    }
}

/// Posts `WM_QUIT` to the hook thread `id`.
fn quit(id: u32) {
    // SAFETY: plain call; the thread's queue exists (created before it reported back).
    if let Err(e) = unsafe { PostThreadMessageW(id, WM_QUIT, WPARAM(0), LPARAM(0)) } {
        log::warn!("hook thread: PostThreadMessageW(WM_QUIT) failed: {e}");
    }
}

impl Drop for HookThread {
    fn drop(&mut self) {
        quit(self.thread_id);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

/// The thread body: raise priority, create the queue, install, report, pump until WM_QUIT. Exits
/// at once (dropping the hook) when the spawner gave up waiting (`abandoned`).
fn run<H>(
    install: impl FnOnce() -> Result<H, ShellError>,
    tx: mpsc::Sender<Report>,
    abandoned: &AtomicBool,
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
    let hook = match install() {
        Ok(h) => h,
        Err(e) => {
            let _ = tx.send(Err(e));
            return;
        }
    };
    // SAFETY: plain call.
    let id = unsafe { GetCurrentThreadId() };
    // A failed send (the spawner is gone) or a set flag (it gave up waiting): nobody owns this
    // thread, so it must not keep the hook.
    if tx.send(Ok((id, priority))).is_err() || abandoned.load(Ordering::SeqCst) {
        drop(hook);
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    /// Stands in for the hook: records its drop (the hook's removal).
    struct Fake(Arc<AtomicBool>);

    impl Drop for Fake {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }

    fn wait_true(flag: &AtomicBool, within: Duration) -> bool {
        let end = Instant::now() + within;
        while Instant::now() < end {
            if flag.load(Ordering::Acquire) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        flag.load(Ordering::Acquire)
    }

    #[test]
    fn a_quick_install_reports_and_drop_removes_it() {
        let removed = Arc::new(AtomicBool::new(false));
        let r = removed.clone();
        let t = spawn_with(Duration::from_secs(2), move || Ok(Fake(r))).expect("spawn");
        assert_ne!(t.thread_id, 0);
        assert!(!removed.load(Ordering::Acquire));
        drop(t);
        assert!(
            removed.load(Ordering::Acquire),
            "joined with the hook removed"
        );
    }

    #[test]
    fn a_failed_install_is_reported() {
        let r = spawn_with::<Fake>(Duration::from_secs(2), || {
            Err(ShellError::HookAlreadyInstalled)
        });
        assert!(matches!(r, Err(ShellError::HookAlreadyInstalled)));
    }

    #[test]
    fn a_slow_install_times_out_and_the_thread_does_not_keep_the_hook() {
        let removed = Arc::new(AtomicBool::new(false));
        let r = removed.clone();
        let t0 = Instant::now();
        let res = spawn_with(Duration::from_millis(100), move || {
            std::thread::sleep(Duration::from_millis(400));
            Ok(Fake(r))
        });
        let waited = t0.elapsed();
        assert!(
            matches!(res, Err(ShellError::Timeout(_))),
            "{:?}",
            res.err()
        );
        assert!(waited < Duration::from_millis(350), "waited {waited:?}");
        // The install finishes later; the thread drops the hook and ends instead of pumping.
        assert!(
            wait_true(&removed, Duration::from_secs(3)),
            "the late hook was kept"
        );
    }
}
