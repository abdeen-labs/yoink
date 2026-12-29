// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

//! Hardware tests of the IPC server (architecture 12), with a small synchronous pipe client.
//! Every daemon runs without `--console` (the console is a stats watcher), so its log is read
//! from `<data>\local\logs\yoinkd.log`.

use std::os::windows::io::AsRawHandle;

use serde_json::json;
use windows::Win32::Foundation::{FILETIME, HANDLE};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows::Win32::System::Threading::GetProcessTimes;
use yoink_proto::settings::{CaptureWhen, Settings, store};
use yoink_proto::status::{ClipSaved, Meters, PausedReason, RecorderState, RecorderStatus, Stats};

use super::pipe_client::*;
use super::*;

/// The hotkey the IPC tests run with (not the default, which the user may rely on).
const TEST_HOTKEY: &str = "Ctrl+Alt+F22";

/// Settings the tests write before starting a daemon.
pub(super) fn test_settings() -> Settings {
    let mut s = Settings::default();
    s.replay.hotkey = TEST_HOTKEY.into();
    s.general.start_with_windows = false;
    // No toast flashes on the desktop during the suite (one test turns it on); never a sound.
    s.general.save_toast = false;
    s.general.save_sound = false;
    s.sanitized()
}

pub(super) fn settings_file(dir: &DataDir) -> PathBuf {
    dir.0.join("config").join("settings.json")
}

pub(super) fn log_text(dir: &DataDir) -> String {
    std::fs::read_to_string(dir.0.join("local").join("logs").join("yoinkd.log")).unwrap_or_default()
}

/// Starts a daemon with the test settings written first.
pub(super) fn start(dir: &DataDir, env: &[(&str, &str)]) -> Daemon {
    store::save(&settings_file(dir), &test_settings()).unwrap();
    Daemon::start(dir, &[], env)
}

/// `daemon.shutdown`: the response arrives, the process exits with 0 within 3 s, the pipe is
/// gone.
pub(super) fn shutdown(d: &mut Daemon, c: &mut Client) {
    let t = Instant::now();
    c.call("daemon.shutdown", json!({})).expect("shutdown");
    let (status, at) = d.wait_exit(Duration::from_secs(10));
    let took = at.duration_since(t);
    println!("daemon.shutdown: exit {status} after {took:?}");
    assert!(status.success(), "exit status {status}");
    assert!(took <= Duration::from_secs(3), "exit took {took:?}");
    assert!(Client::try_connect().is_err(), "the pipe still exists");
}

/// Tests 1, 2, 6, 7 and 9: hello rules, framing errors, settings (live and restart), capture
/// mode, hotkey suspension, shutdown.
#[test]
#[ignore = "hardware"]
fn hw_ipc_protocol_settings_and_shutdown() {
    let dir = DataDir::new("ipc1");
    let mut d = start(&dir, &[]);

    // Refusals.
    let mut c0 = Client::connect();
    assert_eq!(error_code(c0.call("status.get", json!({}))), "bad_request");
    let e = c0
        .call("hello", json!({"client": "old", "protocol": 99}))
        .unwrap_err();
    println!("wrong protocol: {}", e.message);
    assert!(e.message.contains("99") && e.message.contains('1'));
    assert!(
        c0.wait_closed(Duration::from_secs(2)),
        "not closed after a protocol mismatch"
    );

    let mut c = Client::hello();
    let t0 = Instant::now();
    let s = wait_buffering(&mut c, Duration::from_secs(15));
    let v = s.video.clone().expect("video");
    println!(
        "buffering after {:?}: {}x{} {} fps {}, hotkey {} registered {}, clips {}",
        t0.elapsed(),
        v.width,
        v.height,
        v.fps,
        v.encoder,
        s.hotkey.combo,
        s.hotkey.registered,
        s.clips_dir
    );
    assert!(v.width > 0 && v.height > 0 && !v.encoder.is_empty());
    assert_eq!(s.hotkey.combo, TEST_HOTKEY);
    assert!(s.hotkey.registered);
    assert_eq!(Path::new(&s.clips_dir), dir.clips());

    // A garbage line: one bad_request with id 0, the connection survives.
    c.send_raw(b"{this is not json\n").unwrap();
    let r = c.wait_response(0, Duration::from_secs(5));
    assert_eq!(error_code(r), "bad_request");
    assert_eq!(c.status().state, RecorderState::Buffering);
    // A 2 MiB line closes the connection.
    let mut big = Client::hello();
    let _ = big.send_raw(&vec![b'x'; 2 << 20]);
    assert!(
        big.wait_closed(Duration::from_secs(5)),
        "2 MiB line did not close"
    );
    println!("2 MiB line: connection closed");

    // settings.get is what the test wrote.
    let got: Settings = serde_json::from_value(c.call("settings.get", json!({})).unwrap()).unwrap();
    assert_eq!(got, test_settings());

    c.call("events.subscribe", json!({"topics": ["status"]}))
        .unwrap();
    std::thread::sleep(Duration::from_secs(2));
    let before = c.status().buffer.seconds_filled;

    // A live change: the hotkey.
    let mut new = test_settings();
    new.replay.hotkey = "Ctrl+Alt+F23".into();
    let r = c
        .call("settings.set", json!({"settings": new}))
        .expect("settings.set hotkey");
    assert_eq!(r["restarted"], false);
    let s = wait_status(&mut c, Duration::from_secs(5), |s| {
        s.hotkey.combo == "Ctrl+Alt+F23"
    });
    assert!(s.hotkey.registered, "{s:?}");
    let on_disk = store::load(&settings_file(&dir)).settings;
    assert_eq!(on_disk.replay.hotkey, "Ctrl+Alt+F23");
    std::thread::sleep(Duration::from_secs(2));
    let s = c.status();
    println!(
        "hotkey change: filled {before:.1} s -> {:.1} s, state {:?}",
        s.buffer.seconds_filled, s.state
    );
    assert_eq!(s.state, RecorderState::Buffering);
    assert!(
        s.buffer.seconds_filled > before,
        "buffering was interrupted"
    );

    // A restart-set change: replay.seconds.
    new.replay.seconds = 20;
    let r = c
        .call("settings.set", json!({"settings": new}))
        .expect("settings.set seconds");
    assert_eq!(r["restarted"], true);
    let t = Instant::now();
    let s = wait_status(&mut c, Duration::from_secs(20), |s| {
        s.state == RecorderState::Buffering && s.buffer.seconds == 20 && s.video.is_some()
    });
    println!("replay.seconds 20: buffering again after {:?}", t.elapsed());
    assert_eq!(s.buffer.seconds, 20);

    // The same settings again: answered at once, nothing written.
    let mtime = std::fs::metadata(settings_file(&dir))
        .unwrap()
        .modified()
        .unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let t = Instant::now();
    let r = c.call("settings.set", json!({"settings": new})).unwrap();
    let took = t.elapsed();
    println!("same settings: answered in {took:?}");
    assert_eq!(r["restarted"], false);
    assert!(took < Duration::from_millis(500));
    let mtime2 = std::fs::metadata(settings_file(&dir))
        .unwrap()
        .modified()
        .unwrap();
    assert_eq!(mtime, mtime2, "settings file rewritten");

    // Capture mode: games only waits (the test's foreground file is empty: no game), always
    // buffers again.
    new.capture.when = CaptureWhen::GamesOnly;
    c.call("settings.set", json!({"settings": new})).unwrap();
    let s = wait_status(&mut c, Duration::from_secs(5), |s| {
        s.state == RecorderState::Waiting
    });
    assert!(s.video.is_none());
    new.capture.when = CaptureWhen::Always;
    c.call("settings.set", json!({"settings": new})).unwrap();
    wait_status(&mut c, Duration::from_secs(20), |s| {
        s.state == RecorderState::Buffering
    });
    println!("capture.when: waiting, then buffering again");

    // Hotkey suspension, released by a disconnect.
    let mut h = Client::hello();
    h.call("hotkey.suspend", json!({"suspended": true}))
        .unwrap();
    let s = c.status();
    assert!(!s.hotkey.registered, "{s:?}");
    assert!(s.warnings.is_empty(), "warning while suspended: {s:?}");
    drop(h);
    let s = wait_status(&mut c, Duration::from_secs(5), |s| s.hotkey.registered);
    println!(
        "suspension released by disconnect: {} registered",
        s.hotkey.combo
    );

    shutdown(&mut d, &mut c);
}

/// Test 3: saves over IPC.
#[test]
#[ignore = "hardware"]
fn hw_ipc_clip_save() {
    let dir = DataDir::new("ipc2");
    let mut d = start(&dir, &[]);
    let mut c = Client::hello();
    let mut watcher = Client::hello();
    watcher
        .call("events.subscribe", json!({"topics": ["clips"]}))
        .unwrap();
    wait_buffering(&mut c, Duration::from_secs(15));
    std::thread::sleep(Duration::from_secs(8));

    let clip: ClipSaved = serde_json::from_value(c.call("clip.save", json!({})).unwrap()).unwrap();
    println!("clip.save: {:.2} s, {} ms", clip.duration_s, clip.save_ms);
    validate_clip(Path::new(&clip.path), 5.0, 31.0);
    let ev = watcher
        .wait_event(Duration::from_secs(5), |n, _| n == "clip.saved")
        .expect("clip.saved event");
    let ev: ClipSaved = serde_json::from_value(ev).unwrap();
    assert_eq!(ev.path, clip.path);
    assert_eq!(ev.clip_id, clip.clip_id);

    // Two at once: one saves, the other is refused.
    let a = c.send("clip.save", json!({}));
    let b = c.send("clip.save", json!({}));
    let ra = c.wait_response(a, Duration::from_secs(20));
    let rb = c.wait_response(b, Duration::from_secs(20));
    let codes: Vec<String> = [&ra, &rb]
        .iter()
        .map(|r| match r {
            Ok(_) => "ok".to_owned(),
            Err(e) => e.code.as_str().to_owned(),
        })
        .collect();
    println!("two saves: {codes:?}");
    assert!(codes.contains(&"ok".to_owned()) && codes.contains(&"save_in_progress".to_owned()));

    // A shorter clip.
    let clip: ClipSaved =
        serde_json::from_value(c.call("clip.save", json!({"seconds": 3})).unwrap()).unwrap();
    println!("clip.save 3 s: {:.2} s", clip.duration_s);
    validate_clip(Path::new(&clip.path), 2.5, 4.5);

    shutdown(&mut d, &mut c);
    drop(watcher);
}

/// Only what's new (D-64): turned on without a restart, a clip starts where the last one ended,
/// at most one GOP earlier; turned off, a clip goes back the whole replay length again. Then a
/// part cut out of the recorded clip (D-65) reads back whole and decodes.
#[test]
#[ignore = "hardware"]
fn hw_ipc_only_whats_new() {
    let dir = DataDir::new("ipc-new");
    let mut d = start(&dir, &[]);
    let mut c = Client::hello();
    wait_buffering(&mut c, Duration::from_secs(15));
    std::thread::sleep(Duration::from_secs(9));
    let save = |c: &mut Client| -> ClipSaved {
        let clip: ClipSaved =
            serde_json::from_value(c.call("clip.save", json!({})).unwrap()).unwrap();
        println!("clip.save: {:.2} s", clip.duration_s);
        clip
    };

    let first = save(&mut c);
    let t = Instant::now();
    validate_clip(Path::new(&first.path), 7.0, 31.0);
    let mut new = test_settings();
    new.replay.only_new = true;
    let r = c.call("settings.set", json!({"settings": new})).unwrap();
    assert_eq!(r["restarted"], false);
    std::thread::sleep(Duration::from_secs(4));

    // The clip saved before the switch was turned on counts.
    let since = t.elapsed().as_secs_f64();
    let second = save(&mut c);
    println!("{since:.2} s after the first");
    validate_clip(Path::new(&second.path), since - 0.5, since + 1.6);

    new.replay.only_new = false;
    let r = c.call("settings.set", json!({"settings": new})).unwrap();
    assert_eq!(r["restarted"], false);
    let third = save(&mut c);
    validate_clip(Path::new(&third.path), first.duration_s + 3.0, 31.0);
    shutdown(&mut d, &mut c);

    let part = dir.0.join("part.mp4");
    let out = std::fs::File::create(&part).unwrap();
    let meta = read_clip_info(Path::new(&third.path))
        .unwrap()
        .meta_json
        .unwrap();
    let cut = yoink_mp4::cut_clip(Path::new(&third.path), 3.5, 8.25, &meta, out).unwrap();
    println!("cut from 3.5 s starts at {:.3} s", cut.start_s);
    assert!(cut.start_s > 2.4 && cut.start_s <= 3.5);
    let kept = 8.25 - cut.start_s;
    validate_clip(&part, kept - 0.05, kept + 0.05);
    match Command::new("ffmpeg")
        .args(["-hide_banner", "-nostdin", "-v", "error", "-xerror", "-i"])
        .arg(&part)
        .args(["-map", "0", "-f", "null", "-"])
        .output()
    {
        Ok(o) => assert!(
            o.status.success() && o.stderr.is_empty(),
            "{}",
            String::from_utf8_lossy(&o.stderr)
        ),
        Err(_) => println!("SKIPPED: the decode of the cut (no ffmpeg on PATH)"),
    }
}

/// Tests 4 and 5: stats and meters subscriptions, pause, restart after a failure.
#[test]
#[ignore = "hardware"]
fn hw_ipc_events_pause_and_restart() {
    let dir = DataDir::new("ipc3");
    let mut d = start(
        &dir,
        &[
            ("YOINK_TEST_FAIL_VIDEO_AFTER_S", "3"),
            ("YOINK_TEST_BACKOFF_S", "60"),
        ],
    );
    let mut c = Client::hello();
    c.call("events.subscribe", json!({"topics": ["status"]}))
        .unwrap();
    wait_buffering(&mut c, Duration::from_secs(15));

    // The injected failure, then recorder.restart well before the 60 s back-off.
    let s = wait_status(&mut c, Duration::from_secs(15), |s| {
        s.state == RecorderState::Error
    });
    println!("injected failure: {:?}", s.error);
    let t = Instant::now();
    let r: RecorderStatus =
        serde_json::from_value(c.call("recorder.restart", json!({})).unwrap()).unwrap();
    assert_ne!(r.state, RecorderState::Paused);
    wait_status(&mut c, Duration::from_secs(15), |s| {
        s.state == RecorderState::Buffering
    });
    println!("recorder.restart: buffering after {:?}", t.elapsed());
    assert!(t.elapsed() < Duration::from_secs(20));

    // Stats and meters.
    let mut w = Client::hello();
    let nominal = c.status().video.expect("video").fps as f64;
    w.call("events.subscribe", json!({"topics": ["stats", "meters"]}))
        .unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    let (stats, meters, all) = w.count_events(Duration::from_secs(5));
    let last: Stats = serde_json::from_value(all.last().cloned().expect("a stats event")).unwrap();
    println!(
        "5 s subscribed: {stats} stats, {meters} meters; last fps {} (nominal {nominal}), cpu {:.2} % \
         of a core, ws {} MB",
        last.fps_encoded,
        last.cpu_core_percent,
        last.working_set_bytes >> 20
    );
    assert!((4..=6).contains(&stats), "stats events {stats}");
    assert!((40..=60).contains(&meters), "meter events {meters}");
    assert!(
        (last.fps_encoded as f64 - nominal).abs() <= nominal * 0.2,
        "fps {}",
        last.fps_encoded
    );
    assert!(last.working_set_bytes > 0);
    let m = w
        .wait_event(Duration::from_secs(1), |n, _| n == "meters")
        .expect("meters");
    let m: Meters = serde_json::from_value(m).unwrap();
    assert!(m.mic[0] <= 0.0 && m.game[0] >= -120.0);

    // Unsubscribe: nothing more arrives, samplers stop.
    w.call("events.subscribe", json!({"topics": []})).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let (stats, meters, _) = w.count_events(Duration::from_secs(3));
    println!("after unsubscribing: {stats} stats, {meters} meters");
    assert_eq!((stats, meters), (0, 0));
    std::thread::sleep(Duration::from_millis(1500));
    let log = log_text(&dir);
    assert!(log.contains("stats samplers stopped") && log.contains("meters stopped"));
    // And after a disconnect.
    w.call("events.subscribe", json!({"topics": ["stats"]}))
        .unwrap();
    w.wait_event(Duration::from_secs(3), |n, _| n == "stats")
        .expect("stats again");
    drop(w);
    std::thread::sleep(Duration::from_millis(1500));
    let log = log_text(&dir);
    assert_eq!(log.matches("stats samplers stopped").count(), 2, "{log}");
    println!("samplers stopped after unsubscribe and after disconnect");

    // Pause.
    let r: RecorderStatus = serde_json::from_value(
        c.call("buffer.set_paused", json!({"paused": true}))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(r.state, RecorderState::Paused);
    assert_eq!(r.paused_reason, Some(PausedReason::User));
    assert!(r.video.is_none());
    assert_eq!(error_code(c.call("clip.save", json!({}))), "not_buffering");
    // recorder.restart while paused does nothing.
    let r: RecorderStatus =
        serde_json::from_value(c.call("recorder.restart", json!({})).unwrap()).unwrap();
    assert_eq!(r.state, RecorderState::Paused);
    c.call("buffer.set_paused", json!({"paused": false}))
        .unwrap();
    wait_status(&mut c, Duration::from_secs(15), |s| {
        s.state == RecorderState::Buffering
    });
    println!("pause: paused (user), save refused, buffering again");

    shutdown(&mut d, &mut c);
}

/// Test 8: the four listings.
#[test]
#[ignore = "hardware"]
fn hw_ipc_listings() {
    let dir = DataDir::new("ipc4");
    let mut d = start(&dir, &[]);
    let mut c = Client::hello();
    // Before the pipeline (a device of its own for the encoders), and after.
    let enc_early = c.call("encoders.list", json!({})).unwrap();
    wait_buffering(&mut c, Duration::from_secs(15));

    let displays = c.call("displays.list", json!({})).unwrap();
    let displays = displays.as_array().unwrap();
    for x in displays {
        println!(
            "display {} \"{}\" {}x{} {} Hz hdr {} primary {}",
            x["id"], x["name"], x["width"], x["height"], x["refresh_hz"], x["hdr"], x["primary"]
        );
        assert!(x["width"].as_u64().unwrap() > 0 && x["refresh_hz"].as_f64().unwrap() > 0.0);
    }
    assert!(displays.iter().filter(|x| x["primary"] == true).count() >= 1);

    let enc = c.call("encoders.list", json!({})).unwrap();
    let enc = enc.as_array().unwrap();
    for e in enc {
        println!(
            "encoder \"{}\" vendor {} hardware {}",
            e["name"], e["vendor"], e["hardware"]
        );
        let v = e["vendor"].as_str().unwrap();
        assert_eq!(v, v.to_lowercase());
    }
    assert!(enc.iter().any(|e| e["hardware"] == true));
    assert_eq!(enc_early.as_array().unwrap().len(), enc.len());

    let devices = c.call("audio.capture_devices", json!({})).unwrap();
    let devices = devices.as_array().unwrap();
    assert!(
        devices
            .iter()
            .all(|x| x["id"].is_string() && x["name"].is_string())
    );
    assert!(devices.iter().filter(|x| x["is_default"] == true).count() <= 1);
    let sessions = c.call("audio.sessions", json!({})).unwrap();
    let sessions = sessions.as_array().unwrap();
    assert!(sessions.iter().all(|x| {
        x["pid"].is_u64() && ["game", "comms", "none"].contains(&x["track"].as_str().unwrap())
    }));
    println!(
        "{} displays, {} encoders, {} capture devices, {} audio sessions",
        displays.len(),
        enc.len(),
        devices.len(),
        sessions.len()
    );
    shutdown(&mut d, &mut c);
}

fn filetime(f: FILETIME) -> u64 {
    (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime)
}

/// Kernel + user time of the child, in 100 ns units.
fn cpu_time(d: &Daemon) -> u64 {
    let h = HANDLE(d.child.as_raw_handle());
    let (mut a, mut b, mut k, mut u) = Default::default();
    // SAFETY: `h` is the live child's process handle owned by `d.child`; all four out-pointers
    // are local FILETIMEs.
    unsafe { GetProcessTimes(h, &mut a, &mut b, &mut k, &mut u) }.unwrap();
    filetime(k) + filetime(u)
}

pub(super) fn thread_count(pid: u32) -> usize {
    // SAFETY: plain snapshot call; the handle is closed below.
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) }.unwrap();
    let mut e = THREADENTRY32 {
        dwSize: size_of::<THREADENTRY32>() as u32,
        ..Default::default()
    };
    let mut n = 0;
    // SAFETY: `snap` is a valid thread snapshot and `e` has dwSize set.
    let mut ok = unsafe { Thread32First(snap, &mut e) }.is_ok();
    while ok {
        if e.th32OwnerProcessID == pid {
            n += 1;
        }
        // SAFETY: as above.
        ok = unsafe { Thread32Next(snap, &mut e) }.is_ok();
    }
    // SAFETY: the snapshot handle from above, closed once.
    let _ = unsafe { windows::Win32::Foundation::CloseHandle(snap) };
    n
}

/// Percent of one core over `d`.
fn measure(daemon: &Daemon, d: Duration) -> f64 {
    let t0 = Instant::now();
    let c0 = cpu_time(daemon);
    std::thread::sleep(d);
    let c1 = cpu_time(daemon);
    (c1 - c0) as f64 / 1e7 / t0.elapsed().as_secs_f64() * 100.0
}

/// Test 10: the idle cost, with no client, then with one client subscribed to stats and
/// meters. Both figures and thread counts are printed for the record. They are measured one
/// after the other while the desktop changes underneath (the recorder encodes whatever is on
/// screen), so their difference is noise of more than a point either way and cannot be a
/// pass/fail condition. Asserted instead: each figure stays below a ceiling that only a runaway
/// loop would reach, and the daemon logs its samplers stopping once the subscriber leaves.
#[test]
#[ignore = "hardware"]
fn hw_ipc_idle_cost() {
    let dir = DataDir::new("ipc5");
    let mut d = start(&dir, &[]);
    let pid = d.child.id();
    let deadline = Instant::now() + Duration::from_secs(20);
    while !log_text(&dir).contains("state: Buffering") {
        assert!(
            Instant::now() < deadline,
            "not buffering:\n{}",
            log_text(&dir)
        );
        std::thread::sleep(Duration::from_millis(200));
    }
    std::thread::sleep(Duration::from_secs(5));
    let idle = measure(&d, Duration::from_secs(20));
    let idle_threads = thread_count(pid);

    let mut c = Client::hello();
    c.call("events.subscribe", json!({"topics": ["stats", "meters"]}))
        .unwrap();
    // Keep reading so the queue never fills; the reads are in this process.
    let drain = Instant::now() + Duration::from_secs(5);
    while Instant::now() < drain {
        c.count_events(Duration::from_millis(500));
    }
    let t0 = Instant::now();
    let c0 = cpu_time(&d);
    while t0.elapsed() < Duration::from_secs(20) {
        c.count_events(Duration::from_millis(500));
    }
    let subscribed = (cpu_time(&d) - c0) as f64 / 1e7 / t0.elapsed().as_secs_f64() * 100.0;
    let sub_threads = thread_count(pid);
    println!(
        "IDLE COST: no client {idle:.3} % of one core, {idle_threads} threads; \
         stats+meters subscriber {subscribed:.3} % of one core, {sub_threads} threads"
    );
    const CEILING: f64 = 25.0;
    assert!(idle < CEILING, "no client: {idle} % of one core");
    assert!(
        subscribed < CEILING,
        "subscribed: {subscribed} % of one core"
    );

    // The subscriber leaves: the samplers and the meter timer stop (the log is flushed about
    // once a second).
    let log = log_text(&dir);
    let (stats0, meters0) = (
        log.matches("stats samplers stopped").count(),
        log.matches("meters stopped").count(),
    );
    c.call("events.subscribe", json!({"topics": []})).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let log = log_text(&dir);
        if log.matches("stats samplers stopped").count() > stats0
            && log.matches("meters stopped").count() > meters0
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "samplers not stopped after the subscriber left:\n{log}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    println!("samplers stopped after the subscriber left");
    shutdown(&mut d, &mut c);
}
