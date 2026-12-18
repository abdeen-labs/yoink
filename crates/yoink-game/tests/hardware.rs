// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Hardware tests: need a desktop session. Run with
//! `cargo test -p yoink-game --test hardware -- --ignored --nocapture --test-threads=1`.
//!
//! Privacy: these tests print class names, exe names and verdicts only, never window titles.
//! They never change the foreground window: the test windows are shown without activation,
//! are fully transparent and click-through, and live for well under a second.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, HWND_MESSAGE, LWA_ALPHA, MSG,
    PM_REMOVE, PeekMessageW, RegisterClassExW, SW_SHOWNOACTIVATE, SetLayeredWindowAttributes,
    ShowWindow, TranslateMessage, WINDOW_EX_STYLE, WM_APP, WNDCLASSEXW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::w;
use yoink_game::{
    ForegroundHook, GameRules, ProcessProbe, Reason, Rect, Rejection, SystemProbe, Tracker,
    Verdict, WindowInfo, classify, foreground_window, window_info,
};

#[test]
#[ignore = "hardware"]
fn foreground_window_reads_quickly() {
    let t = Instant::now();
    let w = foreground_window();
    let dt = t.elapsed();
    match &w {
        Some(w) => println!(
            "foreground: class {:?}, exe {:?}, verdict {:?}, elevated {:?} ({:.2} ms)",
            w.class,
            w.exe,
            classify(w, &GameRules::default()),
            w.elevated,
            dt.as_secs_f64() * 1e3
        ),
        None => println!("no foreground window ({:.2} ms)", dt.as_secs_f64() * 1e3),
    }
    assert!(dt < Duration::from_millis(50), "took {dt:?}");
}

#[test]
#[ignore = "hardware"]
fn two_hundred_reads_under_100_ms() {
    let _ = foreground_window(); // warm-up (DLL loads)
    let t = Instant::now();
    let mut some = 0;
    for _ in 0..200 {
        some += foreground_window().is_some() as u32;
    }
    let dt = t.elapsed();
    println!(
        "foreground_window: 200 calls in {:.2} ms, {:.1} us each ({some} with a window)",
        dt.as_secs_f64() * 1e3,
        dt.as_secs_f64() * 1e6 / 200.0
    );
    assert!(dt < Duration::from_millis(100), "took {dt:?}");
}

#[test]
#[ignore = "hardware"]
fn tracker_update_with_real_probe_is_cheap() {
    // The current game is this test process (alive), so every update makes one real is_alive.
    let me = std::process::id();
    let created = yoink_win::process::process_creation_time(me).expect("own creation time");
    let exe_path = std::env::current_exe().unwrap().display().to_string();
    let w = WindowInfo {
        hwnd: 1,
        pid: me,
        created,
        exe: exe_path.rsplit('\\').next().unwrap().to_lowercase(),
        exe_path,
        visible: true,
        rect: Rect {
            left: 0,
            top: 0,
            right: 100,
            bottom: 100,
        },
        monitor: 1,
        monitor_rect: Rect {
            left: 0,
            top: 0,
            right: 100,
            bottom: 100,
        },
        ..Default::default()
    };
    let rules = GameRules::default();
    let probe = SystemProbe;
    let mut t = Tracker::new();
    let s = Tracker::SETTLE_HNS;
    assert!(t.update(0, Some(&w), &rules, &probe).is_empty());
    let ev = t.update(s, Some(&w), &rules, &probe);
    assert_eq!(ev.len(), 1);
    println!("settled as {:?}", t.current().unwrap().reason);
    let start = Instant::now();
    for i in 0..200 {
        assert!(
            t.update(2 * s + i * 2 * s, Some(&w), &rules, &probe)
                .is_empty()
        );
    }
    let dt = start.elapsed();
    println!(
        "Tracker::update (nothing changes, real probe): 200 calls in {:.2} ms, {:.1} us each",
        dt.as_secs_f64() * 1e3,
        dt.as_secs_f64() * 1e6 / 200.0
    );
    assert!(dt < Duration::from_millis(100), "took {dt:?}");
}

unsafe extern "system" fn wndproc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: forwarding the arguments the system passed us.
    unsafe { DefWindowProcW(h, m, wp, lp) }
}

fn register_class() -> windows::core::PCWSTR {
    let class = w!("YoinkGameTestWindow");
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(wndproc),
        // SAFETY: plain call for the current module.
        hInstance: unsafe { GetModuleHandleW(None) }.unwrap().into(),
        lpszClassName: class,
        ..Default::default()
    };
    // SAFETY: `wc` is fully initialised; registering twice fails harmlessly.
    unsafe { RegisterClassExW(&wc) };
    class
}

/// Primary monitor rectangle (physical pixels; the calling thread must be PMv2-aware) and handle.
fn primary_monitor() -> (Rect, isize) {
    // SAFETY: plain call.
    let m = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    let mut mi = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `mi` has cbSize set.
    assert!(unsafe { GetMonitorInfoW(m, &mut mi) }.as_bool());
    let r = mi.rcMonitor;
    (
        Rect {
            left: r.left,
            top: r.top,
            right: r.right,
            bottom: r.bottom,
        },
        m.0 as isize,
    )
}

/// Creates an invisible, click-through, non-activating popup covering the primary monitor,
/// shows it without activation, reads it, destroys it at once.
fn read_test_window(tool: bool) -> (WindowInfo, Rect, isize, Duration) {
    // SAFETY: plain call; physical coordinates for this thread.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let class = register_class();
    let (mon, hmon) = primary_monitor();
    let mut ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE;
    if tool {
        ex |= WS_EX_TOOLWINDOW;
    }
    let started = Instant::now();
    // SAFETY: registered class; plain popup without parent, menu or create parameter.
    let h = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(ex.0),
            class,
            w!(""),
            WS_POPUP,
            mon.left,
            mon.top,
            mon.right - mon.left,
            mon.bottom - mon.top,
            None,
            None,
            None,
            None,
        )
    }
    .expect("CreateWindowExW");
    // SAFETY: `h` is our window; alpha 0 makes it invisible, SW_SHOWNOACTIVATE keeps the
    // foreground where it is.
    let info = unsafe {
        SetLayeredWindowAttributes(h, Default::default(), 0, LWA_ALPHA).expect("alpha");
        let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        let info = window_info(h.0 as isize);
        DestroyWindow(h).expect("DestroyWindow");
        info
    };
    let lived = started.elapsed();
    (info.expect("window_info of our window"), mon, hmon, lived)
}

/// Whether this process runs at high integrity (elevated), from `whoami /groups`: the mandatory
/// label S-1-16-12288 is High, S-1-16-8192 Medium.
fn self_is_high_integrity() -> bool {
    let out = Command::new(r"C:\Windows\System32\whoami.exe")
        .arg("/groups")
        .stderr(Stdio::null())
        .output()
        .expect("whoami");
    let text = String::from_utf8_lossy(&out.stdout);
    let high = text.contains("S-1-16-12288");
    assert!(high || text.contains("S-1-16-8192"), "no integrity label");
    println!(
        "test process integrity: {}",
        if high { "high (elevated)" } else { "medium" }
    );
    high
}

fn check_own_window(w: &WindowInfo, mon: Rect, hmon: isize) {
    let me = std::process::id();
    assert_eq!(w.pid, me);
    assert!(
        w.exe.ends_with(".exe") && w.exe.starts_with("hardware"),
        "{}",
        w.exe
    );
    assert_eq!(w.exe, w.exe.to_lowercase());
    assert!(!w.exe_path.is_empty());
    assert_ne!(w.created, 0);
    assert_eq!(
        Some(w.created),
        yoink_win::process::process_creation_time(me)
    );
    assert_eq!(w.monitor, hmon);
    assert_eq!(w.monitor_rect, mon);
    assert_eq!(w.rect, mon);
    // Some(false) from a normal (medium-integrity) shell; the test runner may itself be
    // elevated, so compare with an independent answer.
    assert_eq!(w.elevated, Some(self_is_high_integrity()));
    assert!(w.visible);
    assert!(!w.minimized && !w.maximized && !w.cloaked);
    assert_eq!(w.class, "YoinkGameTestWindow");
}

#[test]
#[ignore = "hardware"]
fn own_covering_window_is_a_game_unless_own() {
    let (w, mon, hmon, lived) = read_test_window(false);
    println!(
        "test window: class {:?}, exe {:?}, rect {:?}, lived {:.1} ms",
        w.class,
        w.exe,
        w.rect,
        lived.as_secs_f64() * 1e3
    );
    check_own_window(&w, mon, hmon);
    assert!(!w.tool_window);
    assert_eq!(
        classify(&w, &GameRules::default()),
        Verdict::Game(Reason::CoversMonitor)
    );
    let own = GameRules {
        own_pids: vec![std::process::id()],
        ..Default::default()
    };
    assert_eq!(classify(&w, &own), Verdict::NotGame(Rejection::OwnProcess));
    assert!(lived < Duration::from_millis(500));
}

#[test]
#[ignore = "hardware"]
fn own_tool_window_is_rejected() {
    let (w, mon, hmon, lived) = read_test_window(true);
    println!(
        "tool window: class {:?}, exe {:?}, lived {:.1} ms",
        w.class,
        w.exe,
        lived.as_secs_f64() * 1e3
    );
    check_own_window(&w, mon, hmon);
    assert!(w.tool_window);
    assert_eq!(
        classify(&w, &GameRules::default()),
        Verdict::NotGame(Rejection::ToolWindow)
    );
    assert!(lived < Duration::from_millis(500));
}

#[test]
#[ignore = "hardware"]
fn foreground_hook_installs_and_unhooks() {
    std::thread::spawn(|| {
        let class = register_class();
        // SAFETY: message-only window of our registered class.
        let h = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                w!(""),
                Default::default(),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
        }
        .expect("message-only window");
        let hook = ForegroundHook::install(h.0 as isize, WM_APP + 7).expect("install");
        let mut posted = 0;
        let until = Instant::now() + Duration::from_millis(200);
        while Instant::now() < until {
            let mut msg = MSG::default();
            // SAFETY: standard message pump on this thread.
            while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                if msg.message == WM_APP + 7 {
                    posted += 1;
                }
                // SAFETY: `msg` came from PeekMessageW.
                unsafe {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        drop(hook);
        // A second install on the same thread after the drop works too.
        drop(ForegroundHook::install(h.0 as isize, WM_APP + 8).expect("reinstall"));
        // SAFETY: our window.
        unsafe { DestroyWindow(h) }.expect("DestroyWindow");
        println!("hook installed and removed; {posted} foreground messages in 200 ms");
    })
    .join()
    .unwrap();
}

#[test]
#[ignore = "hardware"]
fn system_probe() {
    let p = SystemProbe;
    let me = std::process::id();
    let created = yoink_win::process::process_creation_time(me).unwrap();
    assert!(p.is_alive(me, created));
    assert!(p.is_alive(me, 0));
    assert!(!p.is_alive(me, created + 1));
    assert!(!p.is_alive(0xFFFF_FFF0, 0));

    let t = Instant::now();
    let desc = p.file_description(r"C:\Windows\System32\cmd.exe");
    println!(
        "cmd.exe FileDescription {:?} ({:.2} ms)",
        desc,
        t.elapsed().as_secs_f64() * 1e3
    );
    assert!(desc.is_some_and(|d| !d.is_empty()));
    let notepad = p.file_description(r"C:\Windows\System32\notepad.exe");
    println!("notepad.exe FileDescription {notepad:?}");
    assert_eq!(p.file_description(r"C:\does\not\exist.exe"), None);
    assert_eq!(p.file_description(""), None);

    // A child we start and stop ourselves.
    let mut child = Command::new(r"C:\Windows\System32\cmd.exe")
        .args(["/d", "/c", "pause"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn cmd");
    let cpid = child.id();
    let ccreated = yoink_win::process::process_creation_time(cpid).unwrap();
    let t = Instant::now();
    let desc_ok = p.is_descendant_of(cpid, &[me]);
    println!(
        "is_descendant_of (process snapshot): {:.2} ms",
        t.elapsed().as_secs_f64() * 1e3
    );
    assert!(desc_ok);
    assert!(p.is_descendant_of(cpid, &[cpid]));
    assert!(!p.is_descendant_of(me, &[cpid]));
    assert!(p.is_alive(cpid, ccreated));
    child.kill().expect("kill our child");
    child.wait().unwrap();
    assert!(!p.is_alive(cpid, ccreated));
}
