// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Hardware tests of the `yoinkd` binary: they need the dev machine's desktop, GPU and audio
//! devices. Run with
//! `cargo test -p yoink-daemon --release -- --ignored --nocapture --test-threads=1`.
//!
//! Every child runs with `YOINK_PROFILE=t24` and `YOINK_DATA_DIR` pointing at a fresh folder
//! under `%TEMP%`, which is deleted at the end of each test (clips included). Clips are only
//! inspected for container structure, except in `device_mode`, which decodes the audio of its
//! own clip into memory and computes levels at its test tone's frequency and neighbors only;
//! no picture or sound is kept.
//!
//! The real foreground window never enters a test: every child gets
//! `YOINK_TEST_FOREGROUND_FILE` pointing at `foreground.txt` in its data folder (empty: no
//! foreground window). The game tests write their helper window's handle there.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use yoink_mp4::{TrackKind, read_clip_info};
use yoink_proto::clip::ClipMetadata;

const EXE: &str = env!("CARGO_BIN_EXE_yoinkd");
/// The profile every child runs under.
const PROFILE: &str = "t24";

#[path = "hardware/device_mode.rs"]
mod device_mode;
#[path = "hardware/game.rs"]
mod game;
#[path = "hardware/ipc.rs"]
mod ipc;
#[path = "hardware/pipe_client.rs"]
mod pipe_client;
#[path = "hardware/quit.rs"]
mod quit;
#[path = "hardware/recovery.rs"]
mod recovery;
#[path = "hardware/shell.rs"]
mod shell;
/// Judging a test tone on an output in use: the test-support module of `yoink-audio`, shared as a
/// file so the recorder gains no public item. Not every item is used here.
#[allow(dead_code)]
#[path = "../../yoink-audio/src/tone_check.rs"]
mod tone_check;

/// A test data folder, deleted on drop.
struct DataDir(PathBuf);

impl DataDir {
    fn new(tag: &str) -> Self {
        let d = std::env::temp_dir().join(format!("yoinkd-hw-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        DataDir(d)
    }

    fn clips(&self) -> PathBuf {
        self.0.join("clips")
    }

    /// The daemon's stand-in for the foreground window (`YOINK_TEST_FOREGROUND_FILE`).
    fn foreground_file(&self) -> PathBuf {
        self.0.join("foreground.txt")
    }
}

/// The environment every child of a test gets: its profile and data folder, no inherited test
/// hook, and a foreground file (created empty when missing) instead of the real foreground.
fn isolate(cmd: &mut Command, dir: &DataDir) {
    let fg = dir.foreground_file();
    if !fg.exists() {
        std::fs::write(&fg, "").unwrap();
    }
    cmd.env("YOINK_PROFILE", PROFILE)
        .env("YOINK_DATA_DIR", &dir.0)
        .env("YOINK_TEST_FOREGROUND_FILE", &fg)
        .env_remove("YOINK_TEST_FAIL_VIDEO_AFTER_S")
        .env_remove("YOINK_TEST_SAVE_AFTER_S")
        .env_remove("YOINK_TEST_BACKOFF_S")
        .env_remove("YOINK_TEST_RETARGET_AFTER_S")
        .env_remove("YOINK_TEST_FAIL_AUDIO_START")
        .env_remove("YOINK_TEST_HIDE_PICTURE_S");
}

impl Drop for DataDir {
    fn drop(&mut self) {
        for _ in 0..20 {
            if std::fs::remove_dir_all(&self.0).is_ok() || !self.0.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        eprintln!("warning: could not delete {}", self.0.display());
    }
}

/// Writes a settings file with the save toast and sound off, for a test that saves a clip
/// without looking at the toast.
fn write_quiet_settings(dir: &DataDir) {
    let cfg = dir.0.join("config");
    std::fs::create_dir_all(&cfg).unwrap();
    std::fs::write(
        cfg.join("settings.json"),
        r#"{ "general": { "save_toast": false, "save_sound": false } }"#,
    )
    .unwrap();
}

/// A line from the child: `(is_stderr, text)`.
type Line = (bool, String);

/// A running daemon whose output is collected line by line.
struct Daemon {
    child: Child,
    lines: Receiver<Line>,
    all: Vec<Line>,
}

impl Daemon {
    fn start(dir: &DataDir, args: &[&str], env: &[(&str, &str)]) -> Daemon {
        let mut cmd = Command::new(EXE);
        isolate(&mut cmd, dir);
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in env {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn().expect("spawn yoinkd");
        let (tx, rx) = channel();
        for (is_err, stream) in [
            (
                false,
                Box::new(child.stdout.take().unwrap()) as Box<dyn std::io::Read + Send>,
            ),
            (true, Box::new(child.stderr.take().unwrap())),
        ] {
            let tx = tx.clone();
            std::thread::spawn(move || {
                for l in BufReader::new(stream).lines().map_while(Result::ok) {
                    if tx.send((is_err, l)).is_err() {
                        break;
                    }
                }
            });
        }
        Daemon {
            child,
            lines: rx,
            all: Vec::new(),
        }
    }

    /// Waits for a line matching `f` (stdout and stderr), up to `timeout`.
    fn wait_for(&mut self, timeout: Duration, mut f: impl FnMut(&Line) -> bool) -> Option<Line> {
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(l) => {
                    if !l.0 {
                        println!("  | {}", l.1);
                    }
                    self.all.push(l.clone());
                    if f(&l) {
                        return Some(l);
                    }
                }
                Err(_) => return None,
            }
        }
    }

    /// Waits for the process to exit, up to `timeout`; kills it (and fails) after that.
    fn wait_exit(&mut self, timeout: Duration) -> (ExitStatus, Instant) {
        let deadline = Instant::now() + timeout;
        loop {
            while let Ok(l) = self.lines.try_recv() {
                if !l.0 {
                    println!("  | {}", l.1);
                }
                self.all.push(l);
            }
            if let Some(s) = self.child.try_wait().unwrap() {
                let at = Instant::now();
                // Collect the rest of the output.
                while let Ok(l) = self.lines.recv_timeout(Duration::from_millis(300)) {
                    if !l.0 {
                        println!("  | {}", l.1);
                    }
                    self.all.push(l);
                }
                return (s, at);
            }
            if Instant::now() > deadline {
                let _ = self.child.kill();
                let _ = self.child.wait();
                panic!("yoinkd did not exit in time; stderr:\n{}", self.stderr());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn stderr(&self) -> String {
        self.all
            .iter()
            .filter(|l| l.0)
            .map(|l| l.1.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        if let Ok(None) = self.child.try_wait() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// The numbers of one console readout line.
#[derive(Debug, Clone, PartialEq)]
struct Readout {
    state: String,
    fps: f64,
    drop: u64,
    ring_mb: f64,
    ring_s: f64,
}

fn parse_readout(line: &str) -> Option<Readout> {
    let t: Vec<&str> = line.split_whitespace().collect();
    let state = t.first()?.to_string();
    if !["starting", "buffering", "error", "paused", "waiting"].contains(&state.as_str()) {
        return None;
    }
    let after = |k: &str, off: usize| -> Option<&str> {
        let i = t.iter().position(|x| *x == k)?;
        t.get(i + off).copied()
    };
    let fps: f64 = t.get(1)?.parse().ok()?;
    let drop: u64 = after("drop", 1)?.parse().ok()?;
    let ring = after("ring", 1)?;
    let ring_mb: f64 = ring.split('/').next()?.parse().ok()?;
    let ring_s: f64 = after("ring", 3)?.parse().ok()?;
    Some(Readout {
        state,
        fps,
        drop,
        ring_mb,
        ring_s,
    })
}

fn files_with_suffix(dir: &Path, suffix: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return out;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(files_with_suffix(&p, suffix));
        } else if p.to_string_lossy().ends_with(suffix) {
            out.push(p);
        }
    }
    out
}

/// The self-test's structural checks, for a clip of at least `min_s` seconds; the frame rate
/// within 0.5 fps of 60.
fn validate_clip(path: &Path, min_s: f64, max_s: f64) {
    validate_clip_with(path, min_s, max_s, None);
}

/// [`validate_clip`], but for a clip that may miss up to `max_missing` frames (a capture
/// retarget): instead of the 0.5 fps tolerance, the clip has at most `round(duration x 60)`
/// frames and at most `max_missing` fewer. Returns the number of missing frames.
fn validate_clip_with(path: &Path, min_s: f64, max_s: f64, max_missing: Option<u32>) -> i64 {
    let info = read_clip_info(path).expect("read_clip_info");
    let video: Vec<_> = info
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Video)
        .collect();
    let audio: Vec<_> = info
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Audio)
        .collect();
    assert_eq!(video.len(), 1, "video tracks");
    let names: Vec<&str> = audio.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["Game", "Comms", "Mic"]);
    let v = video[0];
    println!(
        "clip: video {}x{} {:.3} s {:.2} fps, audio {:?}",
        v.width,
        v.height,
        v.duration_s,
        info.fps,
        audio
            .iter()
            .map(|t| (t.sample_count, t.duration_s))
            .collect::<Vec<_>>()
    );
    assert!(
        v.duration_s >= min_s && v.duration_s <= max_s,
        "video duration {} not in {min_s}..{max_s}",
        v.duration_s
    );
    for t in &audio {
        if t.sample_count > 0 {
            assert!(
                (t.duration_s - v.duration_s).abs() <= 0.05,
                "{} duration {} vs video {}",
                t.name,
                t.duration_s,
                v.duration_s
            );
        }
    }
    assert_eq!(info.keyframe_times_s.first().copied(), Some(0.0));
    assert!(v.start_offset_s.abs() < 1e-6);
    assert_eq!((v.width, v.height), (1920, 1080));
    let expected = (v.duration_s * 60.0).round() as i64;
    let missing = expected - i64::from(v.sample_count);
    println!(
        "clip: {} frames of {expected} at 60 fps, {missing} missing",
        v.sample_count
    );
    match max_missing {
        None => assert!((info.fps - 60.0).abs() < 0.5, "fps {}", info.fps),
        Some(m) => {
            assert!(
                missing >= 0,
                "{} frames, more than {expected}",
                v.sample_count
            );
            assert!(
                missing <= i64::from(m),
                "{missing} frames missing (at most {m})"
            );
        }
    }
    let meta: ClipMetadata =
        serde_json::from_str(info.meta_json.as_deref().expect("metadata")).expect("parse");
    assert_eq!(meta.clip_id.len(), 36);
    assert_eq!(meta.video.width, 1920);
    missing
}

#[test]
#[ignore = "hardware"]
fn hw_selftest_clip_passes() {
    let dir = DataDir::new("selftest");
    let mut cmd = Command::new(EXE);
    isolate(&mut cmd, &dir);
    let child = cmd
        .args(["selftest", "clip"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run selftest");
    let pid = child.id();
    let out = child.wait_with_output().expect("selftest output");
    let stdout = String::from_utf8_lossy(&out.stdout);
    println!("{stdout}");
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(stdout.contains("selftest clip: PASS"));
    // The self-test deletes its own clip folder.
    let folder = std::env::temp_dir().join(format!("yoink-selftest-{pid}"));
    assert!(!folder.exists(), "{} left behind", folder.display());
}

#[test]
#[ignore = "hardware"]
fn hw_daemon_buffers_and_exits_cleanly() {
    let dir = DataDir::new("buffer");
    let start = Instant::now();
    let mut d = Daemon::start(&dir, &["--console", "--exit-after", "12"], &[]);
    let (status, exited) = d.wait_exit(Duration::from_secs(30));
    let after_deadline = exited.duration_since(start).as_secs_f64() - 12.0;
    println!("exit {status:?}, {after_deadline:.2} s after the deadline");
    assert_eq!(status.code(), Some(0), "stderr:\n{}", d.stderr());
    assert!(
        after_deadline < 3.0,
        "exit {after_deadline:.2} s after the deadline"
    );

    let r: Vec<Readout> = d
        .all
        .iter()
        .filter(|l| !l.0)
        .filter_map(|l| parse_readout(&l.1))
        .collect();
    assert!(r.len() >= 9, "only {} readout lines", r.len());
    let buffering: Vec<&Readout> = r.iter().filter(|x| x.state == "buffering").collect();
    assert!(buffering.len() >= 7, "{r:?}");
    // A 5 s window after the start-up transient.
    let window = &buffering[buffering.len() - 6..buffering.len() - 1];
    let frames: f64 = window.iter().map(|x| x.fps).sum();
    println!("5 s window: {frames:.0} frames encoded (nominal 300)");
    assert!(frames >= 0.95 * 300.0, "{frames} frames in 5 s");
    let drops = r.last().unwrap().drop;
    println!("dropped frames: {drops}");
    assert_eq!(drops, 0, "dropped frames");
    // The ring grows.
    let first = buffering.first().unwrap();
    let last = buffering.last().unwrap();
    assert!(last.ring_s > first.ring_s + 5.0 && last.ring_mb >= first.ring_mb);
    assert!(files_with_suffix(&dir.0, ".part").is_empty());
}

#[test]
#[ignore = "hardware"]
fn hw_second_instance_exits_at_once() {
    let dir = DataDir::new("single");
    let mut a = Daemon::start(&dir, &["--console", "--exit-after", "8"], &[]);
    assert!(
        a.wait_for(Duration::from_secs(10), |l| !l.0
            && l.1.starts_with("buffering"))
            .is_some(),
        "first daemon never buffered"
    );
    let t = Instant::now();
    let mut cmd = Command::new(EXE);
    isolate(&mut cmd, &dir);
    let b = cmd.args(["--console"]).output().expect("second instance");
    let took = t.elapsed();
    let out = String::from_utf8_lossy(&b.stdout);
    println!(
        "second instance: exit {:?} in {} ms: {}",
        b.status.code(),
        took.as_millis(),
        out.trim()
    );
    assert_eq!(b.status.code(), Some(0));
    assert!(out.contains("already running"));
    assert!(took < Duration::from_secs(3));
    let (status, _) = a.wait_exit(Duration::from_secs(20));
    assert_eq!(status.code(), Some(0));
}

#[test]
#[ignore = "hardware"]
fn hw_restart_after_video_failure() {
    let dir = DataDir::new("restart");
    write_quiet_settings(&dir);
    let mut d = Daemon::start(
        &dir,
        &["--console", "--exit-after", "16"],
        &[
            ("YOINK_TEST_FAIL_VIDEO_AFTER_S", "3"),
            ("YOINK_TEST_SAVE_AFTER_S", "12"),
        ],
    );
    assert!(
        d.wait_for(Duration::from_secs(10), |l| !l.0
            && l.1.starts_with("buffering"))
            .is_some()
    );
    let failed = d.wait_for(Duration::from_secs(10), |l| {
        l.0 && l.1.contains("restarting in 1 s")
    });
    assert!(failed.is_some(), "no restart logged");
    let t_fail = Instant::now();
    // Back to buffering within the first back-off step (1 s) plus the pipeline start.
    let back = d.wait_for(Duration::from_secs(5), |l| {
        l.0 && l.1.contains("state: Buffering")
    });
    let took = t_fail.elapsed();
    println!(
        "buffering again {} ms after the failure was logged",
        took.as_millis()
    );
    assert!(back.is_some(), "did not return to buffering");
    assert!(took < Duration::from_secs(3), "took {took:?}");
    // The test hook saves at 12 s, about 8 s after the restart.
    let saved = d.wait_for(Duration::from_secs(12), |l| {
        !l.0 && l.1.starts_with("saved ")
    });
    let saved = saved.expect("no clip saved after the restart");
    let (status, _) = d.wait_exit(Duration::from_secs(20));
    assert_eq!(status.code(), Some(0));
    let clips = files_with_suffix(&dir.clips(), ".mp4");
    assert_eq!(clips.len(), 1, "{clips:?} ({})", saved.1);
    validate_clip(&clips[0], 5.0, 12.0);
    assert!(files_with_suffix(&dir.0, ".part").is_empty());
}

/// Sends one bare F24 key press (down and up) with `SendInput`.
fn press_f24() -> u32 {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VK_F24,
    };
    let key = |flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VK_F24,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let inputs = [key(Default::default()), key(KEYEVENTF_KEYUP)];
    // SAFETY: `inputs` is a valid array of keyboard INPUTs; cbSize is the size of one INPUT.
    unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) }
}

#[test]
#[ignore = "hardware"]
fn hw_hotkey_saves_one_clip() {
    let dir = DataDir::new("hotkey");
    let cfg = dir.0.join("config");
    std::fs::create_dir_all(&cfg).unwrap();
    std::fs::write(
        cfg.join("settings.json"),
        r#"{ "replay": { "hotkey": "F24" }, "general": { "save_toast": false, "save_sound": false } }"#,
    )
    .unwrap();
    let mut d = Daemon::start(&dir, &["--console", "--exit-after", "25"], &[]);
    let reg = d
        .wait_for(Duration::from_secs(10), |l| {
            !l.0 && l.1.starts_with("hotkey ")
        })
        .expect("no hotkey line");
    if !reg.1.contains("F24 registered") {
        println!("SKIPPED: F24 could not be registered: {}", reg.1);
        return;
    }
    let ready = d.wait_for(Duration::from_secs(20), |l| {
        !l.0 && parse_readout(&l.1).is_some_and(|r| r.state == "buffering" && r.ring_s >= 6.0)
    });
    assert!(ready.is_some(), "never buffered 6 s");

    // Exactly two presses in total: one, then a second 100 ms later while the save runs.
    assert_eq!(press_f24(), 2, "SendInput");
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(press_f24(), 2, "SendInput");

    let saved = d.wait_for(Duration::from_secs(5), |l| {
        !l.0 && l.1.starts_with("saved ")
    });
    let saved = saved.expect("no clip saved");
    println!("{}", saved.1);
    // Give a (wrong) second save time to show up.
    let second = d.wait_for(Duration::from_secs(3), |l| {
        !l.0 && l.1.starts_with("saved ")
    });
    assert!(second.is_none(), "a second clip was saved: {second:?}");
    let ignored = d.all.iter().any(|l| l.1.contains("save ignored: Busy"));
    println!("second press ignored as busy: {ignored}");

    let clips = files_with_suffix(&dir.clips(), ".mp4");
    assert_eq!(clips.len(), 1, "{clips:?}");
    validate_clip(&clips[0], 6.0, 32.0);
    assert!(files_with_suffix(&dir.0, ".part").is_empty());
    let (status, _) = d.wait_exit(Duration::from_secs(30));
    assert_eq!(status.code(), Some(0), "stderr:\n{}", d.stderr());
}

/// Runs `yoinkd <args>` to completion in a fresh data folder; returns exit code, stdout and
/// the child's pid.
fn run_to_end(tag: &str, args: &[&str]) -> (Option<i32>, String, u32) {
    let dir = DataDir::new(tag);
    let mut cmd = Command::new(EXE);
    isolate(&mut cmd, &dir);
    let child = cmd
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn yoinkd");
    let pid = child.id();
    let out = child.wait_with_output().expect("yoinkd output");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    println!("{stdout}");
    if out.status.code() != Some(0) {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let tail: Vec<&str> = stderr.lines().rev().take(30).collect();
        println!("stderr (last lines, newest first):\n{}", tail.join("\n"));
    }
    (out.status.code(), stdout, pid)
}

/// The JSON after `prefix` on the line that has it.
fn json_line(stdout: &str, prefix: &str) -> serde_json::Value {
    let line = stdout
        .lines()
        .find_map(|l| l.strip_prefix(prefix).filter(|r| r.starts_with('{')))
        .unwrap_or_else(|| panic!("no line starting with {prefix:?}{{"));
    serde_json::from_str(line).expect("JSON line parses")
}

#[test]
#[ignore = "hardware"]
fn hw_selftest_sync() {
    let (code, stdout, pid) = run_to_end("sync", &["selftest", "sync"]);
    let folder = std::env::temp_dir().join(format!("yoink-selftest-{pid}"));
    assert!(!folder.exists(), "{} left behind", folder.display());
    if code == Some(3) {
        println!("SKIPPED: FFmpeg not found");
        assert!(stdout.contains("selftest sync: SKIPPED"));
        return;
    }
    let v = json_line(&stdout, "selftest sync: ");
    for k in ["av_error_ms", "video_error_ms", "audio_error_ms"] {
        println!("{k}: median {} spread {}", v[k]["median"], v[k]["spread"]);
    }
    assert_eq!(code, Some(0), "selftest sync failed: {}", v["reason"]);
    assert_eq!(v["pass"], true);
    assert!(stdout.contains("selftest sync: PASS"));
}

/// Runs `bench` with `extra` arguments and checks the common expectations; returns the JSON.
fn bench(tag: &str, extra: &[&str]) -> serde_json::Value {
    let mut args = vec!["bench", "--seconds", "6"];
    args.extend_from_slice(extra);
    let (code, stdout, _) = run_to_end(tag, &args);
    assert_eq!(code, Some(0), "bench failed");
    let v = json_line(&stdout, "bench: ");
    let nominal = v["config"]["fps"].as_f64().expect("fps");
    let fps = v["metrics"]["fps_encoded"]["avg"]
        .as_f64()
        .expect("fps_encoded");
    let dropped = v["totals"]["frames_dropped"]
        .as_u64()
        .expect("frames_dropped");
    println!("encoded {fps:.2} fps of {nominal}; dropped {dropped}");
    assert!(fps >= 0.95 * nominal, "encoded {fps} fps of {nominal}");
    assert_eq!(dropped, 0, "dropped frames");
    v
}

#[test]
#[ignore = "hardware"]
fn hw_bench() {
    let v = bench("bench", &[]);
    assert_eq!(v["config"]["animated"], false);
}

#[test]
#[ignore = "hardware"]
fn hw_bench_animated() {
    let v = bench("bench-anim", &["--animate"]);
    assert_eq!(v["config"]["animated"], true);
    let rep = v["metrics"]["repeated_per_s"]["max"]
        .as_f64()
        .expect("repeated_per_s");
    println!("repeated frames per second, maximum: {rep:.2}");
    assert!(
        rep < 5.0,
        "{rep} repeated frames per second with an animated window"
    );
}

#[test]
fn readout_parsing() {
    let l = "buffering   60.0 fps  rep  12  drop 0  enc 4.1/6.3 ms  cpu 1.4% core (0.06% total)  \
             ws 212 MiB  ring 71.2/131.0 MB 30.0 s  gpu enc 3% 3d 1%  audio gaps 0 late 0  \
             G -31 C -120 M -44 dBFS";
    assert_eq!(
        parse_readout(l),
        Some(Readout {
            state: "buffering".into(),
            fps: 60.0,
            drop: 0,
            ring_mb: 71.2,
            ring_s: 30.0
        })
    );
    assert_eq!(parse_readout("hotkey Alt+F8 registered"), None);
}
