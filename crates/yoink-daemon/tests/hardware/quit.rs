// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Hardware test of `yoinkd quit` (architecture 11.1, D-46), the command the installer runs
//! before it replaces or removes `yoinkd.exe`. The recorder runs under the test profile and its
//! own data folder; no menu is opened, nothing is clicked, no toast or sound.

use std::process::Output;

use super::ipc::{log_text, start};
use super::pipe_client::*;
use super::*;

/// Runs `yoinkd quit <args>` under the test profile and data folder; returns its output and
/// how long it took.
fn quit(dir: &DataDir, args: &[&str]) -> (Output, Duration) {
    let mut cmd = Command::new(EXE);
    isolate(&mut cmd, dir);
    let t = Instant::now();
    let out = cmd
        .arg("quit")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .expect("run yoinkd quit");
    (out, t.elapsed())
}

/// `quit --wait 15` stops a buffering recorder through its normal shutdown (the tray icon is
/// removed before the shutdown ends) and returns 0 once the process has gone; `quit` without a
/// recorder returns 0 at once and creates nothing; `quit --wait x` returns 2 with one line.
#[test]
#[ignore = "hardware"]
fn hw_quit_stops_the_recorder() {
    let dir = DataDir::new("quit");
    let mut d = start(&dir, &[]);
    let pid = d.child.id();
    let mut c = Client::hello();
    wait_buffering(&mut c, Duration::from_secs(15));
    drop(c);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !log_text(&dir).contains("tray icon added") {
        assert!(
            Instant::now() < deadline,
            "no tray icon:\n{}",
            log_text(&dir)
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_secs(2));

    let (out, took) = quit(&dir, &["--wait", "15"]);
    println!(
        "quit --wait 15: exit {:?} after {} ms",
        out.status.code(),
        took.as_millis()
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.stdout.is_empty() && out.stderr.is_empty(), "{out:?}");
    // `quit` returned only after the process had ended.
    let status = d.child.try_wait().unwrap();
    assert!(status.is_some(), "recorder {pid} still running after quit");
    let (status, _) = d.wait_exit(Duration::from_secs(2));
    assert_eq!(status.code(), Some(0), "stderr:\n{}", d.stderr());
    assert!(Client::try_connect().is_err(), "the pipe still exists");
    let log = log_text(&dir);
    assert!(log.contains("daemon.shutdown requested"), "{log}");
    let removed = log.find("tray icon removed").expect("tray icon removed");
    let stopped = log.find("shutdown took").expect("shutdown took");
    assert!(removed < stopped, "the icon was removed after the shutdown");
    assert!(log.contains("yoinkd exiting with code 0"), "{log}");
    println!("recorder gone, tray icon removed in its normal shutdown, exit code 0");

    // No recorder: 0 at once, and nothing is created (a fresh, missing data folder stays
    // missing).
    let empty = DataDir::new("quit-none");
    std::fs::remove_dir_all(&empty.0).unwrap();
    let mut cmd = Command::new(EXE);
    cmd.env("YOINK_PROFILE", PROFILE)
        .env("YOINK_DATA_DIR", &empty.0)
        .arg("quit")
        .stdin(Stdio::null());
    let t = Instant::now();
    let out = cmd.output().expect("run yoinkd quit");
    let took = t.elapsed();
    println!(
        "quit without a recorder: exit {:?} in {} ms",
        out.status.code(),
        took.as_millis()
    );
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stdout.is_empty() && out.stderr.is_empty(), "{out:?}");
    assert!(took < Duration::from_secs(1), "took {took:?}");
    assert!(!empty.0.exists(), "quit created {}", empty.0.display());

    // Bad arguments: 2 and one line on stderr.
    let (out, _) = quit(&dir, &["--wait", "x"]);
    let err = String::from_utf8_lossy(&out.stderr);
    println!(
        "quit --wait x: exit {:?}: {}",
        out.status.code(),
        err.trim()
    );
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(err.trim_end().lines().count(), 1, "{err}");
    assert!(err.contains("--wait"), "{err}");
}
