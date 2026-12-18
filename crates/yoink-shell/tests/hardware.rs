// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Hardware tests: a real tray icon, a real toast and a real keyboard hook, each briefly, on a
//! thread of its own with its own hidden window and message loop. No input is synthesised and
//! nothing takes the foreground. Run with
//! `cargo test -p yoink-shell --test hardware -- --ignored --nocapture --test-threads=1`.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
    SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowExW, GWL_EXSTYLE,
    GetForegroundWindow, GetWindowDisplayAffinity, GetWindowLongPtrW, GetWindowRect,
    GetWindowThreadProcessId, HTTRANSPARENT, MSG, PM_REMOVE, PeekMessageW, RegisterClassExW,
    SendMessageW, TranslateMessage, WDA_EXCLUDEFROMCAPTURE, WM_NCHITTEST, WM_USER, WNDCLASSEXW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    WS_OVERLAPPED, WindowFromPoint,
};
use windows::core::{PCWSTR, w};
use yoink_shell::{
    HookHotkey, HookThread, Mods, ShellError, Toast, ToastContent, ToastOutcome, TrayIcon,
    TrayState, toast_rect, tooltip_text,
};

/// Runs `f` on a fresh thread (per-monitor-v2 DPI aware, like the daemon) and propagates panics.
fn on_thread<F: FnOnce() + Send + 'static>(f: F) {
    std::thread::spawn(move || {
        // SAFETY: affects only this test thread.
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        f()
    })
    .join()
    .expect("test thread panicked");
}

unsafe extern "system" fn host_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: default handling.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// A hidden top-level host window (never shown), destroyed on drop.
struct Host(HWND);

impl Host {
    fn new() -> Host {
        // SAFETY: standard class registration and window creation on this thread; registering
        // the class a second time fails harmlessly.
        unsafe {
            let instance = GetModuleHandleW(PCWSTR::null()).unwrap();
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(host_proc),
                hInstance: instance.into(),
                lpszClassName: w!("YoinkShellTestHost"),
                ..Default::default()
            };
            RegisterClassExW(&wc);
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("YoinkShellTestHost"),
                w!("yoink-shell test"),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance.into()),
                None,
            )
            .expect("CreateWindowExW");
            Host(hwnd)
        }
    }

    fn raw(&self) -> isize {
        self.0.0 as isize
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        // SAFETY: our window, on its thread.
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

/// Pumps this thread's messages for `d`, calling `each` after every round.
fn pump(d: Duration, mut each: impl FnMut()) {
    let end = Instant::now() + d;
    let mut msg = MSG::default();
    while Instant::now() < end {
        // SAFETY: standard message pump on this thread.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        each();
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
#[ignore = "hardware"]
fn hw_tray_add_update_readd() {
    on_thread(|| {
        let host = Host::new();
        let started = Instant::now();
        let mut tray = TrayIcon::add(
            host.raw(),
            WM_USER + 1,
            TrayState::Active,
            &tooltip_text("buffering 30 s · 1080p60", None),
        )
        .expect("add");
        let after_add = tray.system_calls();
        assert_eq!(after_add, 2, "NIM_ADD + NIM_SETVERSION");

        tray.update(TrayState::Paused, &tooltip_text("paused", None))
            .expect("update paused");
        let warn = tooltip_text(
            "Counter-Strike 2 is running elevated",
            Some("Alt+F8 is in use by another app"),
        );
        tray.update(TrayState::Error, &warn).expect("update error");
        let calls = tray.system_calls();
        assert_eq!(calls, after_add + 2);
        tray.update(TrayState::Error, &warn).expect("same update");
        assert_eq!(
            tray.system_calls(),
            calls,
            "an identical update makes no system call"
        );

        tray.re_add().expect("re_add");
        assert!(tray.system_calls() > calls);
        pump(Duration::from_millis(200), || {});
        drop(tray);
        let shown = started.elapsed();
        println!("tray icon present for {shown:?}");
        assert!(shown < Duration::from_secs(2));
    });
}

fn primary_work_and_dpi() -> ((i32, i32, i32, i32), u32) {
    // SAFETY: plain calls with valid out-parameters.
    unsafe {
        let mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        assert!(GetMonitorInfoW(mon, &mut mi).as_bool());
        let (mut x, mut y) = (0, 0);
        GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut x, &mut y).unwrap();
        let w = mi.rcWork;
        ((w.left, w.top, w.right, w.bottom), x)
    }
}

/// Toast windows of this process (by class).
fn toast_windows() -> usize {
    let mut n = 0;
    let mut after: Option<HWND> = None;
    // SAFETY: plain enumeration calls.
    unsafe {
        while let Ok(h) = FindWindowExW(None, after, w!("YoinkToast"), PCWSTR::null()) {
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if pid == std::process::id() {
                n += 1;
            }
            after = Some(h);
        }
    }
    n
}

/// Pumps until the toast hides (at most `limit`); returns when it hid, measured from `since`.
fn wait_hidden(toast: &Toast, since: Instant, limit: Duration) -> Option<Duration> {
    let mut hidden_at = None;
    pump(limit, || {
        if hidden_at.is_none() && !toast.is_visible() {
            hidden_at = Some(since.elapsed());
        }
    });
    hidden_at
}

#[test]
#[ignore = "hardware"]
fn hw_toast_show_and_hide() {
    on_thread(|| {
        let mut toast = Toast::new().expect("Toast::new");
        assert!(!toast.is_visible());
        let hwnd = HWND(toast.hwnd() as *mut _);

        let shown_at = Instant::now();
        let outcome = toast.show(0, &ToastContent::saved("Desktop", 30.0));
        if outcome == ToastOutcome::SkippedFullscreen {
            println!("SKIPPED: an exclusive-fullscreen application is running");
            return;
        }
        assert_eq!(outcome, ToastOutcome::Shown);
        assert!(toast.is_visible());

        // SAFETY: plain queries on our window.
        unsafe {
            assert_ne!(
                GetForegroundWindow(),
                hwnd,
                "the toast must not take the foreground"
            );
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            for (bit, name) in [
                (WS_EX_TOPMOST.0, "TOPMOST"),
                (WS_EX_NOACTIVATE.0, "NOACTIVATE"),
                (WS_EX_TOOLWINDOW.0, "TOOLWINDOW"),
                (WS_EX_LAYERED.0, "LAYERED"),
                (WS_EX_TRANSPARENT.0, "TRANSPARENT"),
            ] {
                assert_ne!(ex & bit, 0, "missing WS_EX_{name}");
            }
            let (corner_hr, border_hr) = toast.dwm_results();
            println!(
                "DWMWA_WINDOW_CORNER_PREFERENCE -> 0x{corner_hr:08X}, \
                 DWMWA_BORDER_COLOR -> 0x{border_hr:08X}"
            );

            let mut aff = 0u32;
            GetWindowDisplayAffinity(hwnd, &mut aff).unwrap();
            println!("display affinity read back: 0x{aff:X}");
            assert_eq!(aff, WDA_EXCLUDEFROMCAPTURE.0);

            let (work, dpi) = primary_work_and_dpi();
            let mut rc = RECT::default();
            GetWindowRect(hwnd, &mut rc).unwrap();
            let want = toast_rect(work, dpi);
            assert_eq!(
                (rc.left, rc.top, rc.right, rc.bottom),
                want,
                "rect at {dpi} dpi"
            );
            println!("toast rect {want:?} at {dpi} dpi, work area {work:?}");

            let hit = SendMessageW(hwnd, WM_NCHITTEST, None, None);
            assert_eq!(hit.0, HTTRANSPARENT as isize);

            // Click-through for other programs: hit-testing the centre finds a window below
            // (which one is not printed).
            let centre = POINT {
                x: (want.0 + want.2) / 2,
                y: (want.1 + want.3) / 2,
            };
            assert_ne!(
                WindowFromPoint(centre),
                hwnd,
                "the toast must not be hit-testable"
            );
        }

        let visible = wait_hidden(&toast, shown_at, Duration::from_millis(2100))
            .expect("hidden again within 2.1 s");
        println!("toast visible for {visible:?}");
        assert!(
            visible >= Duration::from_millis(1700) && visible <= Duration::from_millis(2000),
            "visible {visible:?}"
        );

        // Show twice: the second show restarts the timer; still one window.
        let first = Instant::now();
        assert_eq!(
            toast.show(0, &ToastContent::failed("The disk is full")),
            ToastOutcome::Shown
        );
        pump(Duration::from_millis(1000), || {});
        assert!(toast.is_visible());
        let second = Instant::now();
        assert_eq!(
            toast.show(0, &ToastContent::saved("Counter-Strike 2", 65.0)),
            ToastOutcome::Shown
        );
        assert_eq!(toast_windows(), 1, "one toast window");
        let after_second = wait_hidden(&toast, second, Duration::from_millis(2100))
            .expect("hidden after the second show");
        println!(
            "double show: hidden {after_second:?} after the second show ({:?} after the first)",
            after_second + (second - first)
        );
        assert!(
            after_second >= Duration::from_millis(1700)
                && after_second <= Duration::from_millis(2000),
            "timer restarted by the second show"
        );
        drop(toast);
        assert_eq!(toast_windows(), 0);
    });
}

#[test]
#[ignore = "hardware"]
fn hw_hook_install_once() {
    const VK_F24: u32 = 0x87;
    on_thread(|| {
        let host = Host::new();
        let started = Instant::now();
        let hook =
            HookHotkey::install(host.raw(), WM_USER + 2, VK_F24, Mods::default()).expect("install");
        match HookHotkey::install(host.raw(), WM_USER + 2, VK_F24, Mods::default()) {
            Err(ShellError::HookAlreadyInstalled) => {}
            Err(e) => panic!("unexpected error {e}"),
            Ok(_) => panic!("a second hook must be refused"),
        }
        pump(Duration::from_millis(300), || {});
        drop(hook);
        let installed = started.elapsed();
        let again =
            HookHotkey::install(host.raw(), WM_USER + 2, VK_F24, Mods::default()).expect("again");
        drop(again);
        println!("hook installed for {installed:?}");
        assert!(installed < Duration::from_secs(1));
    });
}

#[test]
#[ignore = "hardware"]
fn hw_hook_thread() {
    const VK_F24: u32 = 0x87;
    /// `THREAD_PRIORITY_TIME_CRITICAL`.
    const TIME_CRITICAL: i32 = 15;
    let all = Mods {
        ctrl: true,
        alt: true,
        shift: true,
        win: false,
    };
    on_thread(move || {
        // The target window lives on this thread; the hook thread posts to it.
        let host = Host::new();
        let started = Instant::now();
        let hook = HookThread::spawn(host.raw(), WM_USER + 3, VK_F24, all).expect("spawn");
        assert_eq!(hook.priority(), TIME_CRITICAL, "hook thread priority");
        match HookThread::spawn(host.raw(), WM_USER + 3, VK_F24, all) {
            Err(ShellError::HookAlreadyInstalled) => {}
            Err(e) => panic!("unexpected error {e}"),
            Ok(_) => panic!("a second hook thread must be refused"),
        }
        pump(Duration::from_millis(300), || {});
        let dropping = Instant::now();
        drop(hook);
        let drop_took = dropping.elapsed();
        let installed = started.elapsed();
        assert!(
            drop_took < Duration::from_secs(1),
            "drop took {drop_took:?}"
        );

        let again = HookThread::spawn(host.raw(), WM_USER + 3, VK_F24, all).expect("again");
        drop(again);
        println!("hook thread: installed for {installed:?}, drop took {drop_took:?}");
        assert!(installed < Duration::from_secs(1));
    });
}

#[test]
#[ignore = "hardware"]
fn hw_enable_dark_menus_twice() {
    on_thread(|| {
        yoink_shell::enable_dark_menus();
        assert_eq!(yoink_shell::dark_menus_applied(), 1);
        yoink_shell::enable_dark_menus();
        assert_eq!(
            yoink_shell::dark_menus_applied(),
            1,
            "second call is a no-op"
        );
    });
}
