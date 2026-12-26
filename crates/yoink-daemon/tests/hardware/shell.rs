// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

//! Hardware tests of the daemon's visible surface: the tray icon's lifetime, the save toast
//! (the one test of the suite that shows it) and the keyboard-hook hotkey mode. No menu is ever
//! opened, nothing is clicked and no input is synthesized; the sound stays off.

use serde_json::json;
use yoink_proto::settings::HotkeyMode;
use yoink_proto::status::{ClipSaved, RecorderState, RecorderStatus};

use super::ipc::{log_text, settings_file, shutdown, test_settings, thread_count};
use super::pipe_client::*;
use super::*;

/// Waits until the log contains `needle` at least `count` times (the log is flushed about once a
/// second).
fn wait_log(dir: &DataDir, needle: &str, count: usize, timeout: Duration) -> String {
    let deadline = Instant::now() + timeout;
    loop {
        let log = log_text(dir);
        if log.matches(needle).count() >= count {
            return log;
        }
        assert!(
            Instant::now() < deadline,
            "{count} x {needle:?} not in the log:\n{log}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Waits until the daemon has `want` threads (other short-lived threads may come and go).
fn wait_threads(pid: u32, want: usize, timeout: Duration) -> usize {
    let deadline = Instant::now() + timeout;
    loop {
        let n = thread_count(pid);
        if n == want || Instant::now() >= deadline {
            return n;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The tray icon is added at start and removed at shutdown; a save over IPC with the toast on
/// shows it (or logs why it was skipped).
#[test]
#[ignore = "hardware"]
fn hw_tray_icon_and_toast() {
    let dir = DataDir::new("shell1");
    let mut s = test_settings();
    s.general.save_toast = true;
    store_settings(&dir, &s);
    let mut d = Daemon::start(&dir, &[], &[]);
    let mut c = Client::hello();
    let log = wait_log(&dir, "tray icon added", 1, Duration::from_secs(10));
    assert!(!log.contains("tray icon not added"), "{log}");
    assert!(
        !log.contains("SetProcessDpiAwarenessContext"),
        "DPI awareness failed:\n{log}"
    );
    println!("tray icon added");

    wait_buffering(&mut c, Duration::from_secs(15));
    std::thread::sleep(Duration::from_secs(3));
    let clip: ClipSaved = serde_json::from_value(c.call("clip.save", json!({})).unwrap()).unwrap();
    println!("clip.save: {:.2} s", clip.duration_s);
    let log = wait_log(&dir, "toast: ", 1, Duration::from_secs(5));
    let outcome = log
        .lines()
        .find_map(|l| l.split_once("toast: ").map(|(_, r)| r.to_owned()))
        .unwrap();
    println!("toast outcome: {outcome}");
    assert!(
        outcome.starts_with("Shown")
            || outcome.starts_with("SkippedFullscreen")
            || outcome.starts_with("SkippedNotExcluded"),
        "unexpected toast outcome {outcome}"
    );
    // Let the toast hide itself (1.8 s) before the daemon goes.
    std::thread::sleep(Duration::from_secs(2));

    shutdown(&mut d, &mut c);
    let log = log_text(&dir);
    let removed = log.find("tray icon removed").expect("tray icon removed");
    let stopped = log.find("shutdown took").expect("shutdown took");
    assert!(removed < stopped, "the icon was removed after the shutdown");
    assert_eq!(log.matches("window messages were skipped").count(), 0);
    println!("tray icon removed at shutdown; exit code 0");
}

fn store_settings(dir: &DataDir, s: &yoink_proto::settings::Settings) {
    yoink_proto::settings::store::save(&settings_file(dir), s).unwrap();
}

/// `replay.hotkey_mode` to `hook` and back at run time, and `hotkey.suspend` in hook mode. The clips
/// folder hotkey is registered in both modes and suspended with the save hotkey (it is never pressed).
#[test]
#[ignore = "hardware"]
fn hw_hook_mode() {
    let dir = DataDir::new("shell2");
    store_settings(&dir, &test_settings());
    let mut d = Daemon::start(&dir, &[], &[]);
    let pid = d.child.id();
    let mut c = Client::hello();
    c.call("events.subscribe", json!({"topics": ["status"]}))
        .unwrap();
    wait_buffering(&mut c, Duration::from_secs(15));
    std::thread::sleep(Duration::from_secs(2));
    let base = thread_count(pid);

    // Register -> hook.
    let mut s = test_settings();
    s.replay.hotkey_mode = HotkeyMode::Hook;
    s.replay.folder_hotkey = Some("Ctrl+Alt+Shift+F23".into());
    let folder = |s: &RecorderStatus| s.folder_hotkey.as_ref().is_some_and(|h| h.registered);
    assert_eq!(c.status().folder_hotkey, None);
    let r = c.call("settings.set", json!({"settings": s})).unwrap();
    assert_eq!(r["restarted"], false);
    let st = wait_status(&mut c, Duration::from_secs(5), |s| {
        s.hotkey.mode == HotkeyMode::Hook
    });
    assert!(st.hotkey.registered, "{st:?}");
    assert!(folder(&st), "{st:?}");
    assert!(st.warnings.is_empty(), "{st:?}");
    assert_eq!(st.state, RecorderState::Buffering);
    let hooked = wait_threads(pid, base + 1, Duration::from_secs(2));
    println!(
        "hook mode: {} registered {}, threads {base} -> {hooked}",
        st.hotkey.combo, st.hotkey.registered
    );
    assert_eq!(hooked, base + 1);
    let log = wait_log(&dir, "hooked (thread yoink-hook", 1, Duration::from_secs(5));
    let line = log.lines().find(|l| l.contains("hooked (thread")).unwrap();
    println!("{line}");
    assert!(line.contains("priority 15"), "not time-critical: {line}");

    // hotkey.suspend in hook mode drops the hook (and its thread).
    let mut h = Client::hello();
    h.call("hotkey.suspend", json!({"suspended": true}))
        .unwrap();
    let st = c.status();
    assert!(!st.hotkey.registered && st.warnings.is_empty(), "{st:?}");
    assert!(!folder(&st), "{st:?}");
    assert_eq!(st.hotkey.mode, HotkeyMode::Hook);
    let suspended = wait_threads(pid, base, Duration::from_secs(2));
    wait_log(
        &dir,
        "unhooked (hook thread stopped)",
        1,
        Duration::from_secs(5),
    );
    println!("suspended: threads {suspended}");
    assert_eq!(suspended, base);
    // Released by the disconnect: the hook is back.
    drop(h);
    let st = wait_status(&mut c, Duration::from_secs(5), |s| s.hotkey.registered);
    assert!(folder(&st), "{st:?}");
    assert_eq!(st.hotkey.mode, HotkeyMode::Hook);
    assert_eq!(
        wait_threads(pid, base + 1, Duration::from_secs(2)),
        base + 1
    );
    wait_log(&dir, "hooked (thread yoink-hook", 2, Duration::from_secs(5));
    println!("suspension released: hooked again");

    // Hook -> register.
    s.replay.hotkey_mode = HotkeyMode::Register;
    c.call("settings.set", json!({"settings": s})).unwrap();
    let st = wait_status(&mut c, Duration::from_secs(5), |s| {
        s.hotkey.mode == HotkeyMode::Register
    });
    assert!(st.hotkey.registered && folder(&st), "{st:?}");
    let back = wait_threads(pid, base, Duration::from_secs(2));
    let log = wait_log(
        &dir,
        "unhooked (hook thread stopped)",
        2,
        Duration::from_secs(5),
    );
    println!("register mode again: threads {back}");
    assert_eq!(back, base);
    assert!(log.contains(&format!("hotkey {} registered", st.hotkey.combo)));

    shutdown(&mut d, &mut c);
}
