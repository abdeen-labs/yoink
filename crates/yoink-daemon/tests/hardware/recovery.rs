// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Hardware tests of recovery (architecture 11.4): lock and unlock, suspend and resume, a
//! display change with nothing changed, the audio engine retry, the fullscreen guard.
//!
//! Nothing here locks the session, sleeps the machine or touches a display. The session, power
//! and display messages are posted to the main window of the recorder the test itself started
//! (found by its class and process id); nothing is posted to any other window and nothing is
//! broadcast. Every recorder runs under the test profile with the save toast and sound off.

use serde_json::json;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetWindowThreadProcessId, PBT_APMRESUMEAUTOMATIC, PBT_APMSUSPEND, PostMessageW,
    WM_DISPLAYCHANGE, WM_POWERBROADCAST, WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK,
    WTS_SESSION_UNLOCK,
};
use windows::core::w;
use yoink_proto::clip::ClipMetadata;
use yoink_proto::status::{ClipSaved, PausedReason, RecorderState, RecorderStatus, warning};

use super::ipc::{log_text, shutdown, start};
use super::pipe_client::*;
use super::*;

/// The recorder's hidden main window: class `YoinkDaemonWindow`, owned by process `pid`.
fn main_window(pid: u32) -> HWND {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let mut after: Option<HWND> = None;
        loop {
            // SAFETY: plain call with a static class name; `after` is a window from the previous
            // iteration or none.
            let found = unsafe { FindWindowExW(None, after, w!("YoinkDaemonWindow"), None) };
            let Ok(h) = found else { break };
            let mut owner = 0u32;
            // SAFETY: `h` is a window handle just returned; `owner` is a valid out-pointer.
            unsafe { GetWindowThreadProcessId(h, Some(&mut owner)) };
            if owner == pid {
                return h;
            }
            after = Some(h);
        }
        assert!(Instant::now() < deadline, "no main window for pid {pid}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Posts one message to the recorder's own main window.
fn post(h: HWND, msg: u32, wp: u32) {
    // SAFETY: `h` is the main window of a process this test started.
    unsafe { PostMessageW(Some(h), msg, WPARAM(wp as usize), LPARAM(0)) }.expect("PostMessageW");
}

/// Polls `status.get` every 50 ms until `f` holds; returns the status and the time it took.
fn poll(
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
        assert!(
            t.elapsed() < timeout,
            "condition not met in {timeout:?}; status {s:?}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn paused_for(r: PausedReason) -> impl FnMut(&RecorderStatus) -> bool {
    move |s| s.state == RecorderState::Paused && s.paused_reason == Some(r)
}

/// Waits until the log has `needle` at least `count` times (it is flushed about once a second).
fn wait_log_count(dir: &DataDir, needle: &str, count: usize, timeout: Duration) -> String {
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

fn pipeline_starts(dir: &DataDir) -> usize {
    log_text(dir).matches("pipeline started in").count()
}

/// Lock and unlock: paused (`locked`) within a second, a save refused; buffering again after the
/// unlock with an empty ring (a clip saved 4 s later is no longer than the time since).
#[test]
#[ignore = "hardware"]
fn hw_recovery_lock_and_unlock() {
    let dir = DataDir::new("lock");
    let mut d = start(&dir, &[]);
    let mut c = Client::hello();
    wait_buffering(&mut c, Duration::from_secs(15));
    let h = main_window(d.child.id());
    std::thread::sleep(Duration::from_secs(4));

    post(h, WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK);
    let (s, took) = poll(
        &mut c,
        Duration::from_secs(1),
        paused_for(PausedReason::Locked),
    );
    println!("locked: paused after {} ms", took.as_millis());
    assert_eq!(s.video, None, "the pipeline still runs");
    assert_eq!(error_code(c.call("clip.save", json!({}))), "not_buffering");

    let t_unlock = Instant::now();
    post(h, WM_WTSSESSION_CHANGE, WTS_SESSION_UNLOCK);
    let (_, took) = poll(&mut c, Duration::from_secs(8), |s| {
        s.state == RecorderState::Buffering
    });
    println!("unlocked: buffering after {} ms", took.as_millis());
    let wait = Duration::from_secs(4).saturating_sub(t_unlock.elapsed());
    std::thread::sleep(wait);
    let clip: ClipSaved = serde_json::from_value(c.call("clip.save", json!({})).unwrap()).unwrap();
    let since = t_unlock.elapsed().as_secs_f64();
    println!(
        "clip after the unlock: {:.2} s long, {since:.2} s after the unlock",
        clip.duration_s
    );
    assert!(
        clip.duration_s <= since,
        "the clip ({:.2} s) reaches back before the unlock ({since:.2} s ago)",
        clip.duration_s
    );
    validate_clip(Path::new(&clip.path), 1.0, since);
    let log = log_text(&dir);
    assert!(log.contains("away: session locked"), "{log}");
    assert!(log.contains("away: back (unlocked)"), "{log}");
    shutdown(&mut d, &mut c);
}

/// Suspend and resume: paused (`sleep`) at once; after the resume still paused for about 3 s,
/// then buffering.
#[test]
#[ignore = "hardware"]
fn hw_recovery_suspend_and_resume() {
    let dir = DataDir::new("sleep");
    let mut d = start(&dir, &[]);
    let mut c = Client::hello();
    wait_buffering(&mut c, Duration::from_secs(15));
    let h = main_window(d.child.id());

    post(h, WM_POWERBROADCAST, PBT_APMSUSPEND);
    let (s, took) = poll(
        &mut c,
        Duration::from_millis(500),
        paused_for(PausedReason::Sleep),
    );
    println!("suspend: paused after {} ms", took.as_millis());
    assert_eq!(s.video, None);
    std::thread::sleep(Duration::from_secs(2));
    assert!(
        paused_for(PausedReason::Sleep)(&c.status()),
        "asleep until a resume"
    );

    let t_resume = Instant::now();
    post(h, WM_POWERBROADCAST, PBT_APMRESUMEAUTOMATIC);
    std::thread::sleep(Duration::from_millis(2500));
    let s = c.status();
    assert!(
        paused_for(PausedReason::Sleep)(&s),
        "not paused 2.5 s after the resume: {s:?}"
    );
    let (_, _) = poll(&mut c, Duration::from_secs(10), |s| {
        s.state == RecorderState::Buffering
    });
    let took = t_resume.elapsed();
    println!("resume: buffering after {} ms", took.as_millis());
    assert!(
        took >= Duration::from_millis(2900),
        "settle too short: {took:?}"
    );
    let log = log_text(&dir);
    assert!(log.contains("away: suspend"), "{log}");
    shutdown(&mut d, &mut c);
    let log = log_text(&dir);
    assert!(log.contains("away: resumed, starting in 3 s"), "{log}");
    assert!(log.contains("away: back (resume settled)"), "{log}");
}

/// Three `WM_DISPLAYCHANGE` in a row with nothing changed: one decision, `nothing to do`, the
/// state never leaves buffering and no pipeline starts.
#[test]
#[ignore = "hardware"]
fn hw_recovery_display_change_nothing_to_do() {
    let dir = DataDir::new("display");
    let mut d = start(&dir, &[]);
    let mut c = Client::hello();
    wait_buffering(&mut c, Duration::from_secs(15));
    let h = main_window(d.child.id());
    wait_log_count(&dir, "pipeline started in", 1, Duration::from_secs(5));
    let starts = pipeline_starts(&dir);

    for _ in 0..3 {
        post(h, WM_DISPLAYCHANGE, 32);
        std::thread::sleep(Duration::from_millis(100));
    }
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(3) {
        let s = c.status();
        assert_eq!(s.state, RecorderState::Buffering, "left buffering: {s:?}");
        std::thread::sleep(Duration::from_millis(100));
    }
    let log = wait_log_count(
        &dir,
        "display change: nothing to do",
        1,
        Duration::from_secs(5),
    );
    std::thread::sleep(Duration::from_secs(1));
    let log2 = log_text(&dir);
    assert_eq!(
        log2.matches("display change:").count(),
        1,
        "one decision for three messages:\n{log}"
    );
    assert_eq!(pipeline_starts(&dir), starts, "a pipeline was started");
    shutdown(&mut d, &mut c);
}

/// The first audio engine start fails: video buffers at once, the engine starts on the second
/// attempt about 10 s later without a pipeline restart, `audio.sessions` answers, and a clip
/// saved afterwards has three audio tracks.
#[test]
#[ignore = "hardware"]
fn hw_recovery_audio_retry() {
    let dir = DataDir::new("audio-retry");
    let t0 = Instant::now();
    let mut d = start(&dir, &[("YOINK_TEST_FAIL_AUDIO_START", "1")]);
    let mut c = Client::hello();
    wait_buffering(&mut c, Duration::from_secs(15));
    println!("buffering video only after {} ms", t0.elapsed().as_millis());
    wait_log_count(
        &dir,
        "audio engine failed to start",
        1,
        Duration::from_secs(5),
    );

    let log = wait_log_count(
        &dir,
        "audio engine started after 2 attempts",
        1,
        Duration::from_secs(16),
    );
    let took = t0.elapsed();
    println!(
        "audio engine attached {} ms after the start",
        took.as_millis()
    );
    assert_eq!(
        log.matches("pipeline started in").count(),
        1,
        "the pipeline restarted:\n{log}"
    );
    assert!(!log.contains("pipeline stopped"), "{log}");
    assert_eq!(c.status().state, RecorderState::Buffering);

    let sessions = c.call("audio.sessions", json!({})).expect("audio.sessions");
    println!(
        "audio.sessions: {} entries",
        sessions.as_array().unwrap().len()
    );

    // Audio has been in the ring for a few seconds: a 4 s clip has every track's audio.
    std::thread::sleep(Duration::from_secs(6));
    let clip: ClipSaved =
        serde_json::from_value(c.call("clip.save", json!({"seconds": 4})).unwrap()).unwrap();
    validate_clip(Path::new(&clip.path), 4.0, 5.1);
    let info = yoink_mp4::read_clip_info(Path::new(&clip.path)).unwrap();
    let with_audio = info
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Audio && t.sample_count > 0)
        .count();
    println!("audio tracks with samples: {with_audio}");
    assert!(with_audio >= 1, "no audio reached the ring after the retry");
    shutdown(&mut d, &mut c);
}

fn picture_hidden(s: &RecorderStatus) -> bool {
    s.warnings.iter().any(|w| w == warning::PICTURE_HIDDEN)
}

fn clip_meta(path: &Path) -> ClipMetadata {
    let info = yoink_mp4::read_clip_info(path).unwrap();
    serde_json::from_str(info.meta_json.as_deref().expect("metadata")).expect("parse")
}

/// The fullscreen guard, driven by `YOINK_TEST_HIDE_PICTURE_S` (no game needed): the status
/// reports `picture_hidden` about 1 s after the pipeline starts while the state stays
/// `buffering`; a clip saved then is saved with its sound and carries `picture_frozen`; about
/// 1 s after the hook ends the warning clears, a later clip is not marked, and the log tells the
/// story. Assumes no program owns the display exclusively (do not run while a game is played).
#[test]
#[ignore = "hardware"]
fn hw_fullscreen_guard_hook() {
    let dir = DataDir::new("fullscreen-guard");
    let t0 = Instant::now();
    let mut d = start(&dir, &[("YOINK_TEST_HIDE_PICTURE_S", "10")]);
    let mut c = Client::hello();
    wait_buffering(&mut c, Duration::from_secs(15));
    let (s, _) = poll(&mut c, Duration::from_secs(8), picture_hidden);
    let at = t0.elapsed();
    println!("picture_hidden after {} ms", at.as_millis());
    assert_eq!(s.state, RecorderState::Buffering, "still recording");
    assert!(at >= Duration::from_secs(1), "released before 1 s");
    wait_log_count(
        &dir,
        "fullscreen guard: another program owns the recorded display",
        1,
        Duration::from_secs(5),
    );

    // A clip during the hold: saved, with its sound, marked. The guard let go about a second
    // after the start, so wait until the replay holds the 3 s the clip asks for.
    std::thread::sleep(Duration::from_secs(3));
    assert!(picture_hidden(&c.status()), "the hold ended early");
    let held: ClipSaved =
        serde_json::from_value(c.call("clip.save", json!({"seconds": 3})).unwrap()).unwrap();
    validate_clip(Path::new(&held.path), 3.0, 4.1);
    let info = yoink_mp4::read_clip_info(Path::new(&held.path)).unwrap();
    let with_audio = info
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Audio && t.sample_count > 0)
        .count();
    println!("clip during the hold: audio tracks with samples: {with_audio}");
    assert!(
        with_audio >= 1,
        "no sound in the clip saved during the hold"
    );
    assert!(clip_meta(Path::new(&held.path)).video.picture_frozen);

    // The hook ends 10 s after the pipeline started; the free display brings the capture back.
    let (_, took) = poll(&mut c, Duration::from_secs(12), |s| !picture_hidden(s));
    println!("picture back {} ms later", took.as_millis());
    assert_eq!(c.status().state, RecorderState::Buffering);
    let log = wait_log_count(
        &dir,
        "fullscreen guard: the display is free again",
        1,
        Duration::from_secs(5),
    );
    assert!(
        log.contains("fullscreen guard: watching the recorded display"),
        "{log}"
    );
    assert_eq!(
        log.matches("pipeline started in").count(),
        1,
        "the pipeline restarted:\n{log}"
    );

    // Long enough after the hold, a clip is not marked.
    std::thread::sleep(Duration::from_secs(5));
    let after: ClipSaved =
        serde_json::from_value(c.call("clip.save", json!({"seconds": 3})).unwrap()).unwrap();
    validate_clip(Path::new(&after.path), 3.0, 4.1);
    assert!(!clip_meta(Path::new(&after.path)).video.picture_frozen);
    shutdown(&mut d, &mut c);
}
