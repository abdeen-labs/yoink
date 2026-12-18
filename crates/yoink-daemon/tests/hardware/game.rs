// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Hardware tests of game detection in the daemon (architecture 11.5). The stand-in game is
//! `yoinkd bench-animate-helper`: a small topmost window that never takes focus
//! (`SW_SHOWNOACTIVATE`). Its handle goes into the daemon's `YOINK_TEST_FOREGROUND_FILE`, and
//! `games.always` names `yoinkd.exe`, so the daemon takes the helper for a game without the real
//! foreground window ever being read. The daemon's own pid is excluded by its rules. Save toast
//! and sound stay off.

use std::io::{BufRead, BufReader};
use std::process::ChildStdin;

use serde_json::json;
use yoink_proto::clip::sanitize_file_component;
use yoink_proto::settings::{CaptureWhen, Settings};
use yoink_proto::status::{ClipSaved, RecorderState, RecorderStatus};

use super::ipc::{log_text, settings_file, shutdown, test_settings};
use super::pipe_client::*;
use super::*;

/// The helper's exe, as `games.always` names it.
const HELPER_EXE: &str = "yoinkd.exe";

/// A running stand-in game.
struct Helper {
    child: Child,
    stdin: Option<ChildStdin>,
    hwnd: isize,
}

impl Helper {
    /// Starts the helper and waits for `ready <hwnd>`.
    fn start(dir: &DataDir) -> Helper {
        let mut cmd = Command::new(EXE);
        isolate(&mut cmd, dir);
        let mut child = cmd
            .arg("bench-animate-helper")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("start the helper");
        let stdin = child.stdin.take();
        let out = child.stdout.take().unwrap();
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            for l in BufReader::new(out).lines().map_while(Result::ok) {
                if tx.send(l).is_err() {
                    break;
                }
            }
        });
        let line = rx
            .recv_timeout(Duration::from_secs(10))
            .expect("the helper said nothing");
        let hwnd: isize = line
            .strip_prefix("ready ")
            .and_then(|h| h.trim().parse().ok())
            .unwrap_or_else(|| panic!("unexpected helper line {line:?}"));
        assert_ne!(hwnd, 0);
        Helper { child, stdin, hwnd }
    }

    fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Makes this helper the daemon's foreground window.
    fn to_foreground(&self, dir: &DataDir) {
        std::fs::write(dir.foreground_file(), self.hwnd.to_string()).unwrap();
    }

    /// Closes stdin and waits for the helper to exit (kills this one process after 5 s).
    fn stop(mut self) -> Instant {
        self.end();
        Instant::now()
    }

    fn end(&mut self) {
        drop(self.stdin.take());
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        if let Ok(None) = self.child.try_wait() {
            self.end();
        }
    }
}

/// Test settings with the helper as a game and the given capture mode.
fn game_settings(when: CaptureWhen) -> Settings {
    let mut s = test_settings();
    s.games.always = vec![HELPER_EXE.into()];
    s.capture.when = when;
    s.sanitized()
}

fn start_daemon(dir: &DataDir, s: &Settings, env: &[(&str, &str)]) -> Daemon {
    yoink_proto::settings::store::save(&settings_file(dir), s).unwrap();
    Daemon::start(dir, &[], env)
}

/// Polls `status.get` until `f` holds; returns the status and how long it took.
fn wait_until(
    c: &mut Client,
    timeout: Duration,
    mut f: impl FnMut(&RecorderStatus) -> bool,
) -> (RecorderStatus, Duration) {
    let t = Instant::now();
    loop {
        let s = c.status();
        if f(&s) {
            return (s, t.elapsed());
        }
        assert!(t.elapsed() < timeout, "condition not met; status {s:?}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Waits until the log contains `needle` (the log is flushed about once a second).
fn wait_log(dir: &DataDir, needle: &str, timeout: Duration) -> String {
    let deadline = Instant::now() + timeout;
    loop {
        let log = log_text(dir);
        if log.contains(needle) {
            return log;
        }
        assert!(
            Instant::now() < deadline,
            "{needle:?} not in the log:\n{log}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn pipeline_starts(dir: &DataDir) -> usize {
    log_text(dir).matches("pipeline started in").count()
}

/// The clip is filed under the game's folder, its name starts with the game's name, and its
/// metadata carries the game's name and exe.
fn check_game_clip(dir: &DataDir, clip: &ClipSaved, name: &str) {
    let folder = sanitize_file_component(name);
    let path = Path::new(&clip.path);
    assert_eq!(
        path.parent().unwrap(),
        dir.clips().join(&folder),
        "{clip:?}"
    );
    let file = path.file_name().unwrap().to_string_lossy().into_owned();
    assert!(file.starts_with(&format!("{folder} ")), "{file}");
    assert_eq!(clip.game.as_deref(), Some(name));
    let info = yoink_mp4::read_clip_info(path).expect("read_clip_info");
    let meta: serde_json::Value =
        serde_json::from_str(info.meta_json.as_deref().expect("metadata")).unwrap();
    assert_eq!(meta["game"]["name"], name);
    assert_eq!(meta["game"]["exe"], HELPER_EXE);
}

/// Game seen, audio policy updated live, clip named after the game.
#[test]
#[ignore = "hardware"]
fn hw_game_seen_clip_named() {
    let dir = DataDir::new("game1");
    let mut d = start_daemon(&dir, &game_settings(CaptureWhen::Always), &[]);
    let mut c = Client::hello();
    let mut watcher = Client::hello();
    watcher
        .call("events.subscribe", json!({"topics": ["clips"]}))
        .unwrap();
    wait_buffering(&mut c, Duration::from_secs(15));
    assert_eq!(c.status().game, None, "a game before the helper exists");

    let h = Helper::start(&dir);
    h.to_foreground(&dir);
    let (s, took) = wait_until(&mut c, Duration::from_secs(6), |s| s.game.is_some());
    let g = s.game.clone().unwrap();
    println!(
        "game seen after {took:?}: {:?} ({}, pid {})",
        g.name, g.exe, g.pid
    );
    assert_eq!(g.pid, h.pid());
    assert_eq!(g.exe, HELPER_EXE);
    assert!(!g.name.is_empty());
    assert!(took <= Duration::from_millis(3500), "took {took:?}");
    assert!(s.warnings.is_empty(), "{s:?}");
    let log = wait_log(
        &dir,
        &format!("audio policy updated live: game pid Some({})", h.pid()),
        Duration::from_secs(5),
    );
    assert_eq!(pipeline_starts(&dir), 1, "pipeline restarted:\n{log}");
    println!(
        "audio policy took pid {} without a pipeline restart",
        h.pid()
    );

    std::thread::sleep(Duration::from_secs(6));
    let clip: ClipSaved = serde_json::from_value(c.call("clip.save", json!({})).unwrap()).unwrap();
    println!("clip.save: {}", clip.path);
    check_game_clip(&dir, &clip, &g.name);
    validate_clip(Path::new(&clip.path), 5.0, 31.0);
    let ev = watcher
        .wait_event(Duration::from_secs(5), |n, _| n == "clip.saved")
        .expect("clip.saved event");
    let ev: ClipSaved = serde_json::from_value(ev).unwrap();
    assert_eq!(ev.game.as_deref(), Some(g.name.as_str()));

    h.stop();
    let (_, took) = wait_until(&mut c, Duration::from_secs(4), |s| s.game.is_none());
    println!("helper stopped: no game after {took:?}");
    shutdown(&mut d, &mut c);
    drop(watcher);
}

/// "Only in games": waiting without a game, buffering with it, still buffering (and naming
/// clips after it) for the grace period after it ends, then waiting.
#[test]
#[ignore = "hardware"]
fn hw_game_only_in_games_with_grace() {
    let dir = DataDir::new("game2");
    let mut d = start_daemon(&dir, &game_settings(CaptureWhen::GamesOnly), &[]);
    let mut c = Client::hello();
    let (s, _) = wait_until(&mut c, Duration::from_secs(10), |s| {
        s.state == RecorderState::Waiting
    });
    assert!(s.video.is_none() && s.game.is_none());
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(c.status().state, RecorderState::Waiting);
    println!("no game: waiting");

    let h = Helper::start(&dir);
    h.to_foreground(&dir);
    let (s, took) = wait_until(&mut c, Duration::from_secs(20), |s| {
        s.state == RecorderState::Buffering
    });
    let name = s.game.clone().expect("game while buffering").name;
    println!("helper appeared: buffering after {took:?} as {name:?}");
    std::thread::sleep(Duration::from_secs(4));

    let stopped = h.stop();
    let (_, took) = wait_until(&mut c, Duration::from_secs(4), |s| s.game.is_none());
    println!("helper stopped: no game in status after {took:?}");

    // The grace period: buffering throughout, a save is still named after the game.
    let mut saved = None;
    let mut waiting_after = None;
    while stopped.elapsed() < Duration::from_secs(25) {
        let s = c.status();
        let t = stopped.elapsed();
        if s.state != RecorderState::Buffering {
            assert_eq!(s.state, RecorderState::Waiting, "{s:?}");
            waiting_after = Some(t);
            break;
        }
        assert!(s.game.is_none(), "{s:?}");
        if saved.is_none() && t >= Duration::from_secs(5) {
            let clip: ClipSaved =
                serde_json::from_value(c.call("clip.save", json!({})).unwrap()).unwrap();
            println!("save {t:?} after the game ended: {}", clip.path);
            check_game_clip(&dir, &clip, &name);
            saved = Some(clip);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(saved.is_some(), "no save during the grace period");
    let waiting_after = waiting_after.expect("never went back to waiting");
    println!("waiting {waiting_after:?} after the helper exited (grace 15 s + detection)");
    assert!(
        waiting_after >= Duration::from_secs(14) && waiting_after <= Duration::from_secs(19),
        "{waiting_after:?}"
    );
    let s = c.status();
    assert!(s.video.is_none(), "{s:?}");
    assert_eq!(error_code(c.call("clip.save", json!({}))), "not_buffering");
    shutdown(&mut d, &mut c);
}

/// The game's exe under a new pid becomes the game again, without a pipeline restart.
#[test]
#[ignore = "hardware"]
fn hw_game_rebinding() {
    let dir = DataDir::new("game3");
    let mut d = start_daemon(&dir, &game_settings(CaptureWhen::Always), &[]);
    let mut c = Client::hello();
    wait_buffering(&mut c, Duration::from_secs(15));
    let a = Helper::start(&dir);
    a.to_foreground(&dir);
    let (s, _) = wait_until(&mut c, Duration::from_secs(6), |s| {
        s.game.as_ref().is_some_and(|g| g.pid == a.pid())
    });
    let first = s.game.unwrap();
    let starts = pipeline_starts(&dir);

    let a_pid = a.pid();
    a.stop();
    let b = Helper::start(&dir);
    b.to_foreground(&dir);
    let (s, took) = wait_until(&mut c, Duration::from_secs(8), |s| {
        s.game.as_ref().is_some_and(|g| g.pid == b.pid())
    });
    let second = s.game.unwrap();
    println!(
        "rebound after {took:?}: {:?} pid {a_pid} -> {}",
        second.name, second.pid
    );
    assert_eq!(second.name, first.name);
    assert_eq!(second.exe, first.exe);
    assert_eq!(s.state, RecorderState::Buffering);
    let log = wait_log(
        &dir,
        &format!("pid {a_pid} -> {}", b.pid()),
        Duration::from_secs(5),
    );
    assert!(log.contains("game rebound"), "{log}");
    assert_eq!(pipeline_starts(&dir), starts, "pipeline restarted");
    assert!(log.contains(&format!(
        "audio policy updated live: game pid Some({})",
        b.pid()
    )));
    b.stop();
    shutdown(&mut d, &mut c);
}

/// Removing the helper's exe from `games.always` ends the game at once; adding it back brings
/// it back.
#[test]
#[ignore = "hardware"]
fn hw_game_list_change() {
    let dir = DataDir::new("game4");
    let mut s = game_settings(CaptureWhen::Always);
    let mut d = start_daemon(&dir, &s, &[]);
    let mut c = Client::hello();
    wait_buffering(&mut c, Duration::from_secs(15));
    let h = Helper::start(&dir);
    h.to_foreground(&dir);
    wait_until(&mut c, Duration::from_secs(6), |s| s.game.is_some());

    s.games.always.clear();
    let r = c.call("settings.set", json!({"settings": s})).unwrap();
    assert_eq!(r["restarted"], false);
    let st = c.status();
    println!("games.always emptied: game {:?}", st.game);
    assert_eq!(st.game, None, "the game did not end at once");
    assert_eq!(st.state, RecorderState::Buffering);
    wait_log(
        &dir,
        "game lists changed, no grace period",
        Duration::from_secs(5),
    );
    // It stays gone (the helper is a built-in non-game without the list entry).
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(c.status().game, None);

    s.games.always = vec![HELPER_EXE.into()];
    c.call("settings.set", json!({"settings": s})).unwrap();
    let (st, took) = wait_until(&mut c, Duration::from_secs(4), |s| s.game.is_some());
    println!("games.always restored: game back after {took:?}");
    assert_eq!(st.game.unwrap().pid, h.pid());
    assert_eq!(pipeline_starts(&dir), 1);
    h.stop();
    shutdown(&mut d, &mut c);
}

/// The retarget mechanism on the video thread, exercised on one display through the test hook.
#[test]
#[ignore = "hardware"]
fn hw_game_retarget_mechanism() {
    let dir = DataDir::new("game5");
    let mut d = start_daemon(
        &dir,
        &game_settings(CaptureWhen::Always),
        &[("YOINK_TEST_RETARGET_AFTER_S", "4")],
    );
    let mut c = Client::hello();
    wait_buffering(&mut c, Duration::from_secs(15));
    let buffering = Instant::now();
    // From the first buffering on, the state never leaves it.
    let mut retargeted = false;
    while buffering.elapsed() < Duration::from_secs(10) {
        let s = c.status();
        assert_eq!(s.state, RecorderState::Buffering, "{s:?}");
        if !retargeted && log_text(&dir).contains("video thread: capture retargeted") {
            retargeted = true;
            println!("retargeted {:?} after buffering began", buffering.elapsed());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let log = wait_log(
        &dir,
        "video thread: capture retargeted",
        Duration::from_secs(5),
    );
    let line = log
        .lines()
        .find(|l| l.contains("video thread: capture retargeted"))
        .unwrap();
    println!("{line}");
    assert!(log.contains("requested"), "{log}");
    assert!(
        !log.contains("retarget to monitor"),
        "a retarget failed:\n{log}"
    );
    assert_eq!(pipeline_starts(&dir), 1, "pipeline restarted");

    let clip: ClipSaved = serde_json::from_value(c.call("clip.save", json!({})).unwrap()).unwrap();
    println!("clip after the retarget: {:.2} s", clip.duration_s);
    // A retarget may cost a few frame slots while the capture session is replaced: at most
    // 15 (250 ms at 60 fps), and never more frames than the duration holds.
    let missing = validate_clip_with(Path::new(&clip.path), 5.0, 31.0, Some(15));
    println!("frames missing in the clip spanning the retarget: {missing}");
    assert_eq!(c.status().state, RecorderState::Buffering);
    shutdown(&mut d, &mut c);
}
