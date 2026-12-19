// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Hardware tests of `FrameSource`. They need the interactive desktop of the dev machine:
//! `cargo test -p yoink-capture -- --ignored --nocapture --test-threads=1`.
//!
//! Privacy: only pixels inside test windows these tests create are read back, and only as
//! numbers; nothing is written to disk.

use std::sync::Arc;

use yoink_capture::geometry::output_size;
use yoink_capture::testing::{
    AnimWindow, PatchWindow, check_colors, drive, monitor_rect, set_dpi_aware,
};
use yoink_capture::{CaptureConfig, CaptureTarget, FrameSource};
use yoink_media::{HNS_PER_SEC, Hns};
use yoink_win::gpu::primary_monitor;
use yoink_win::{ComGuard, GpuDevice, PreciseTimer, QpcClock};

struct Env {
    _com: ComGuard,
    gpu: GpuDevice,
    clock: Arc<QpcClock>,
    timer: PreciseTimer,
    monitor: isize,
}

fn env() -> Env {
    let com = ComGuard::init_mta().expect("COM");
    set_dpi_aware();
    let monitor = primary_monitor();
    Env {
        _com: com,
        gpu: GpuDevice::for_monitor(Some(monitor)).expect("GPU device"),
        clock: Arc::new(QpcClock::new()),
        timer: PreciseTimer::new().expect("timer"),
        monitor,
    }
}

fn config(target: CaptureTarget, max_height: Option<u32>) -> CaptureConfig {
    CaptureConfig {
        target,
        cursor: false,
        fps: 60,
        max_height,
        hdr_tonemap: true,
    }
}

#[test]
#[ignore = "hardware"]
fn hw_monitor_1080p60_delivers_and_cycles_tokens() {
    let e = env();
    let (mx, my, mw, mh) = monitor_rect(e.monitor);
    let anim = AnimWindow::show(mx, my, 320, 180);
    let cfg = config(CaptureTarget::Monitor(e.monitor), Some(1080));
    let mut src = FrameSource::new(&e.gpu, Arc::clone(&e.clock), &cfg).expect("FrameSource");
    assert_eq!(
        src.output_size(),
        output_size(mw as u32, mh as u32, Some(1080))
    );
    println!(
        "monitor {mw}x{mh} -> output {:?}, display {:?}",
        src.output_size(),
        src.display_state()
    );

    // A fresh frame within 2 seconds.
    let first = drive(&mut src, &e.clock, &e.timer, 60, 120, 1).expect("drive");
    println!("first fresh frame at tick {:?}", first.first_fresh_tick);
    assert!(first.first_fresh_tick.is_some(), "no frame within 2 s");

    // 300 ticks with every token held for two ticks.
    let before = src.stats();
    let rep = drive(&mut src, &e.clock, &e.timer, 60, 300, 2).expect("drive");
    let after = src.stats();
    println!(
        "300 ticks hold 2: fresh {} repeats {} starved {} violations {} max late {:.2} ms, \
         arrived {} (animation presents {})",
        rep.fresh,
        after.frames_repeated - before.frames_repeated,
        after.starved - before.starved,
        rep.violations,
        rep.max_late as f64 / 10_000.0,
        after.frames_arrived - before.frames_arrived,
        anim.presents()
    );
    assert_eq!(rep.violations, 0);
    assert_eq!(after.starved, 0);
    assert_eq!(src.outstanding_tokens(), 0);
    assert!(rep.fresh > 200, "only {} fresh frames of 300", rep.fresh);
    assert_eq!(after.frames_used + after.frames_repeated, 420);
}

fn color_test(max_height: Option<u32>) {
    let e = env();
    let (mx, my, mw, mh) = monitor_rect(e.monitor);
    let win = PatchWindow::show(mx + 100, my + 100, 640, 320);
    let cfg = config(CaptureTarget::Monitor(e.monitor), max_height);
    let mut src = FrameSource::new(&e.gpu, Arc::clone(&e.clock), &cfg).expect("FrameSource");
    drive(&mut src, &e.clock, &e.timer, 60, 60, 1).expect("drive");
    let report = {
        let iv: Hns = HNS_PER_SEC / 60;
        let f = src
            .frame_for_slot(e.clock.now(), iv)
            .expect("frame_for_slot");
        let token = f.token;
        let r = check_colors(&e.gpu, &src, token, (mx, my), (mw as u32, mh as u32), &win);
        src.release(token);
        r
    };
    println!("{}", report.table());
    assert!(report.passed(), "color check failed");
}

#[test]
#[ignore = "hardware"]
fn hw_colors_1080() {
    color_test(Some(1080));
}

#[test]
#[ignore = "hardware"]
fn hw_colors_native() {
    color_test(None);
}

#[test]
#[ignore = "hardware"]
fn hw_colors_window_letterboxed() {
    // The output is sized for the monitor (16:9); the 2:1 test window is letterboxed into it.
    let e = env();
    let (mx, my, _, _) = monitor_rect(e.monitor);
    let win = PatchWindow::show(mx + 100, my + 100, 640, 320);
    let cfg = config(CaptureTarget::Monitor(e.monitor), Some(1080));
    let mut src = FrameSource::new(&e.gpu, Arc::clone(&e.clock), &cfg).expect("FrameSource");
    src.retarget(CaptureTarget::Window(win.hwnd()))
        .expect("retarget");
    drive(&mut src, &e.clock, &e.timer, 60, 60, 1).expect("drive");
    let st = src.stats();
    assert_eq!((st.source_width, st.source_height), (640, 320));
    let f = src
        .frame_for_slot(e.clock.now(), HNS_PER_SEC / 60)
        .expect("frame_for_slot");
    let token = f.token;
    let report = check_colors(&e.gpu, &src, token, (mx + 100, my + 100), (640, 320), &win);
    src.release(token);
    println!("{}", report.table());
    assert!(report.letterbox.is_some());
    assert!(report.passed(), "color check failed");
}

#[test]
#[ignore = "hardware"]
fn hw_retarget_keeps_output_size_and_delivers() {
    let e = env();
    let (mx, my, _, _) = monitor_rect(e.monitor);
    let anim = AnimWindow::show(mx + 200, my + 200, 320, 180);
    let cfg = config(CaptureTarget::Monitor(e.monitor), Some(1080));
    let mut src = FrameSource::new(&e.gpu, Arc::clone(&e.clock), &cfg).expect("FrameSource");
    let size = src.output_size();
    let mut phases = Vec::new();
    for target in [
        CaptureTarget::Monitor(e.monitor),
        CaptureTarget::Window(anim.hwnd()),
        CaptureTarget::Monitor(e.monitor),
    ] {
        if !phases.is_empty() {
            src.retarget(target).expect("retarget");
        }
        let rep = drive(&mut src, &e.clock, &e.timer, 60, 90, 2).expect("drive");
        let st = src.stats();
        println!(
            "{target:?}: source {}x{} output {:?} fresh {} of 90",
            st.source_width,
            st.source_height,
            src.output_size(),
            rep.fresh
        );
        assert_eq!(src.output_size(), size);
        assert_eq!(rep.violations, 0);
        assert!(rep.fresh > 30, "{target:?}: only {} fresh", rep.fresh);
        phases.push(rep.fresh);
    }
    assert_eq!(src.outstanding_tokens(), 0);
    assert_eq!(src.stats().starved, 0);
}

/// `suspend` lets go of the session: only repeats, no error, no arrivals; `resume` brings fresh
/// frames back, and every token comes back through both.
#[test]
#[ignore = "hardware"]
fn hw_suspend_and_resume() {
    let e = env();
    let (mx, my, _, _) = monitor_rect(e.monitor);
    let anim = AnimWindow::show(mx + 200, my + 200, 320, 180);
    let cfg = config(CaptureTarget::Monitor(e.monitor), Some(1080));
    let mut src = FrameSource::new(&e.gpu, Arc::clone(&e.clock), &cfg).expect("FrameSource");

    let before = drive(&mut src, &e.clock, &e.timer, 60, 90, 2).expect("drive before");
    println!("before suspend: fresh {} of 90", before.fresh);
    assert!(
        before.fresh > 30,
        "only {} fresh before suspend",
        before.fresh
    );
    assert!(!src.is_suspended());

    src.suspend();
    assert!(src.is_suspended());
    let arrived = src.stats().frames_arrived;
    // About a second: past the once-per-second health check, which must still pass.
    let held = drive(&mut src, &e.clock, &e.timer, 60, 70, 2).expect("drive while suspended");
    println!(
        "suspended: fresh {} of 70, arrived {} -> {} (animation presents {})",
        held.fresh,
        arrived,
        src.stats().frames_arrived,
        anim.presents()
    );
    assert_eq!(held.fresh, 0, "fresh frames while suspended");
    assert_eq!(held.violations, 0);
    assert_eq!(
        src.stats().frames_arrived,
        arrived,
        "frames arrived while suspended"
    );
    assert_eq!(src.outstanding_tokens(), 0);
    // A second suspend changes nothing.
    src.suspend();
    assert!(src.is_suspended());

    src.resume().expect("resume");
    assert!(!src.is_suspended());
    let after = drive(&mut src, &e.clock, &e.timer, 60, 90, 2).expect("drive after resume");
    println!(
        "after resume: fresh {} of 90, arrived {}",
        after.fresh,
        src.stats().frames_arrived - arrived
    );
    assert!(after.fresh > 30, "only {} fresh after resume", after.fresh);
    assert!(src.stats().frames_arrived > arrived);
    assert_eq!(after.violations, 0);
    // resume with a session open is a no-op.
    src.resume().expect("second resume");
    assert_eq!(src.outstanding_tokens(), 0);
    let st = src.stats();
    assert_eq!(st.frames_used + st.frames_repeated, 90 + 70 + 90);
    assert_eq!(st.starved, 0);
}

/// A capture restarted on a fresh thread after every earlier COM thread has gone (what a pipeline
/// restart does). Regression test for the windows-rs factory cache outliving the MTA.
#[test]
#[ignore = "hardware"]
fn hw_restart_on_fresh_threads() {
    for i in 0..3 {
        std::thread::spawn(move || {
            let e = env();
            let cfg = config(CaptureTarget::Monitor(e.monitor), Some(1080));
            let mut src =
                FrameSource::new(&e.gpu, Arc::clone(&e.clock), &cfg).expect("FrameSource");
            let rep = drive(&mut src, &e.clock, &e.timer, 60, 30, 1).expect("drive");
            println!("restart {i}: first fresh tick {:?}", rep.first_fresh_tick);
            assert!(rep.first_fresh_tick.is_some());
        })
        .join()
        .expect("capture thread");
    }
}

/// Closing the captured window surfaces as `ItemClosed` from `frame_for_slot`, and keeps doing so.
#[test]
#[ignore = "hardware"]
fn hw_window_closed_is_reported() {
    let e = env();
    let (mx, my, _, _) = monitor_rect(e.monitor);
    let win = PatchWindow::show(mx + 100, my + 100, 640, 320);
    let cfg = config(CaptureTarget::Window(win.hwnd()), None);
    let mut src = FrameSource::new(&e.gpu, Arc::clone(&e.clock), &cfg).expect("FrameSource");
    drive(&mut src, &e.clock, &e.timer, 60, 30, 1).expect("drive");
    drop(win);
    let mut r = Ok(Default::default());
    for i in 0..10 {
        r = drive(&mut src, &e.clock, &e.timer, 60, 60, 1);
        println!(
            "{i} s after closing the window: {:?} {:?}",
            r.as_ref().err(),
            src.stats()
        );
        if r.is_err() {
            break;
        }
    }
    assert!(matches!(r, Err(yoink_capture::CaptureError::ItemClosed)));
    let again = src
        .frame_for_slot(e.clock.now(), HNS_PER_SEC / 60)
        .map(|f| f.token);
    assert!(matches!(
        again,
        Err(yoink_capture::CaptureError::ItemClosed)
    ));
}
