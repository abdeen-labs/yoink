// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Capture probe: drives `FrameSource` like the daemon's video thread, without an encoder, and
//! measures what Windows Graphics Capture really delivers.
//!
//! ```text
//! cargo run --release -p yoink-capture --example probe -- [--fps 60] [--seconds 10]
//!     [--height 1080|native] [--animate] [--min-interval half|full|none] [--hold 1]
//!     [--verify-colors] [--window]
//! probe --animate-only --seconds 13   # only the animated window, to run beside a probe
//! ```
//!
//! Privacy: it never reads captured pixels except inside its own test window (with
//! `--verify-colors`), prints only numbers, and writes nothing to disk.

use std::collections::VecDeque;
use std::process::ExitCode;
use std::sync::Arc;

use yoink_capture::testing::{
    AnimWindow, PatchWindow, check_colors, current_thread_cpu, monitor_rect, process_cpu,
    set_dpi_aware,
};
use yoink_capture::{CaptureConfig, CaptureStats, CaptureTarget, FrameSource, MinUpdateInterval};
use yoink_media::{HNS_PER_SEC, Hns, frame_pts};
use yoink_win::gpu::primary_monitor;
use yoink_win::{ComGuard, GpuDevice, PreciseTimer, QpcClock};

struct Args {
    fps: u32,
    seconds: u32,
    height: Option<u32>,
    animate: bool,
    animate_only: bool,
    min_interval: MinUpdateInterval,
    hold: u64,
    verify_colors: bool,
    window: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args {
        fps: 60,
        seconds: 10,
        height: Some(1080),
        animate: false,
        animate_only: false,
        min_interval: MinUpdateInterval::Half,
        hold: 1,
        verify_colors: false,
        window: false,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut value = |name: &str| it.next().ok_or(format!("{name} needs a value"));
        match arg.as_str() {
            "--fps" => a.fps = value("--fps")?.parse().map_err(|e| format!("--fps: {e}"))?,
            "--seconds" => {
                a.seconds = value("--seconds")?
                    .parse()
                    .map_err(|e| format!("--seconds: {e}"))?
            }
            "--height" => {
                let v = value("--height")?;
                a.height = if v == "native" {
                    None
                } else {
                    Some(v.parse().map_err(|e| format!("--height: {e}"))?)
                };
            }
            "--animate" => a.animate = true,
            // Only the animated window, for --seconds, in this process: run it next to a probe
            // without --animate to measure the capture CPU without the animation (and its
            // driver threads) in the same process.
            "--animate-only" => a.animate_only = true,
            "--min-interval" => {
                a.min_interval = match value("--min-interval")?.as_str() {
                    "half" => MinUpdateInterval::Half,
                    "full" => MinUpdateInterval::Full,
                    "none" => MinUpdateInterval::Unset,
                    v => return Err(format!("--min-interval: unknown value {v}")),
                }
            }
            "--hold" => {
                a.hold = value("--hold")?
                    .parse()
                    .map_err(|e| format!("--hold: {e}"))?
            }
            "--verify-colors" => a.verify_colors = true,
            "--window" => a.window = true,
            "-h" | "--help" => {
                return Err(
                    "usage: probe [--fps 60] [--seconds 10] [--height 1080|native] \
                            [--animate] [--min-interval half|full|none] [--hold 1] \
                            [--verify-colors] [--window] | --animate-only [--seconds N]"
                        .into(),
                );
            }
            other => return Err(format!("unknown argument {other}")),
        }
    }
    if a.fps == 0 || a.fps > 1000 {
        return Err("--fps must be 1..=1000".into());
    }
    if a.window && !a.animate && !a.verify_colors {
        return Err(
            "--window captures the probe's own test window: add --animate or \
                    --verify-colors"
                .into(),
        );
    }
    Ok(a)
}

/// Minimal stderr logger for the `log` facade (warnings and info from the crate).
struct StderrLog;

impl log::Log for StderrLog {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= log::Level::Info
    }
    fn log(&self, r: &log::Record) {
        if self.enabled(r.metadata()) {
            eprintln!("[{}] {}", r.level(), r.args());
        }
    }
    fn flush(&self) {}
}

static LOGGER: StderrLog = StderrLog;

fn main() -> ExitCode {
    let _ = log::set_logger(&LOGGER).map(|()| log::set_max_level(log::LevelFilter::Info));
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    match run(&args) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("probe failed: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &Args) -> Result<bool, Box<dyn std::error::Error>> {
    let _com = ComGuard::init_mta()?;
    set_dpi_aware();
    let monitor = primary_monitor();
    let (mx, my, mw, mh) = monitor_rect(monitor);
    if args.animate_only {
        let anim = AnimWindow::show(mx, my, 320, 180);
        std::thread::sleep(std::time::Duration::from_secs(args.seconds as u64));
        let presents = anim.presents();
        anim.stop();
        println!(
            "animation only: {presents} presents in {} s ({:.1}/s)",
            args.seconds,
            presents as f64 / args.seconds as f64
        );
        return Ok(true);
    }
    let gpu = GpuDevice::for_monitor(Some(monitor))?;
    let clock = Arc::new(QpcClock::new());
    let timer = PreciseTimer::new()?;

    let ds = yoink_capture::display_state(monitor);
    println!(
        "adapter \"{}\", primary monitor {mw}x{mh}, display: hdr {} sdr white {:.1} nits peak {:.1} nits",
        gpu.adapter_name, ds.hdr, ds.sdr_white_nits, ds.peak_nits
    );

    let anim = args.animate.then(|| AnimWindow::show(mx, my, 320, 180));
    let patches = args.verify_colors.then(|| {
        let y = if args.animate { my + 300 } else { my + 100 };
        PatchWindow::show(mx + 100, y, 640, 320)
    });
    let target = if args.window {
        let hwnd = patches
            .as_ref()
            .map(|p| p.hwnd())
            .or(anim.as_ref().map(|a| a.hwnd()))
            .expect("checked in parse_args");
        CaptureTarget::Window(hwnd)
    } else {
        CaptureTarget::Monitor(monitor)
    };
    let cfg = CaptureConfig {
        target,
        cursor: !args.verify_colors,
        fps: args.fps,
        max_height: args.height,
        hdr_tonemap: true,
    };
    let mut source =
        FrameSource::with_min_update_interval(&gpu, Arc::clone(&clock), &cfg, args.min_interval)?;
    let (ow, oh) = source.output_size();
    let seconds = if args.verify_colors {
        1
    } else {
        args.seconds.max(1)
    };
    println!(
        "target {target:?}, output {ow}x{oh}, fps {}, min interval {:?}, hold {}, {seconds} s",
        args.fps, args.min_interval, args.hold
    );

    // The video thread loop of architecture 7.5, with the encoder replaced by a hold queue.
    let fps = args.fps;
    let interval: Hns = HNS_PER_SEC / fps as Hns;
    let ticks_total = seconds as u64 * fps as u64;
    let mut held: VecDeque<(u64, u32)> = VecDeque::with_capacity(args.hold as usize + 2);
    let t0 = clock.now() + interval;
    let cpu0 = process_cpu();
    let thread_cpu0 = current_thread_cpu();
    let wall0 = clock.now();
    let mut n: i64 = 0;
    let mut ticks: u64 = 0;
    let mut stalls = 0u64;
    let mut prev = source.stats();
    let mut prev_diag = source.diagnostics();
    let mut max_late_sec: Hns = 0;
    let mut max_late: Hns = 0;
    let mut sec = 0u32;
    println!(
        "{:>4} {:>8} {:>6} {:>8} {:>7} {:>9} {:>7} {:>8}",
        "sec", "arrived", "used", "repeated", "starved", "late ms", "toonew", "replaced"
    );
    while ticks < ticks_total {
        let slot_time = t0 + frame_pts(n, fps);
        let tick = slot_time + interval / 2;
        timer.sleep_until(&clock, tick);
        let now = clock.now();
        let late = now - tick;
        if late > interval {
            // Stall: skip ahead, never more than one second of catch-up (architecture 7.2).
            stalls += 1;
            let slot_now = (now - t0) * fps as i64 / HNS_PER_SEC;
            let skip_to = (n + 1).max(slot_now - fps as i64);
            if skip_to > n + 1 {
                n = skip_to;
                continue;
            }
        }
        max_late_sec = max_late_sec.max(late);
        // The encoder gives back the inputs it no longer needs.
        while let Some(&(due, t)) = held.front() {
            if due > ticks {
                break;
            }
            source.release(t);
            held.pop_front();
        }
        let f = source.frame_for_slot(slot_time, interval)?;
        held.push_back((ticks + args.hold.max(1), f.token));
        ticks += 1;
        n += 1;

        if ticks.is_multiple_of(fps as u64) {
            sec += 1;
            let s = source.stats();
            let d = source.diagnostics();
            println!(
                "{:>4} {:>8} {:>6} {:>8} {:>7} {:>9.2} {:>7} {:>8}",
                sec,
                s.frames_arrived - prev.frames_arrived,
                s.frames_used - prev.frames_used,
                s.frames_repeated - prev.frames_repeated,
                s.starved - prev.starved,
                max_late_sec as f64 / 10_000.0,
                d.too_new - prev_diag.too_new,
                d.replaced_unread - prev_diag.replaced_unread,
            );
            max_late = max_late.max(max_late_sec);
            max_late_sec = 0;
            prev = s;
            prev_diag = d;
        }
    }
    let wall = (clock.now() - wall0) as f64 / HNS_PER_SEC as f64;
    let cpu_process = (process_cpu() - cpu0) as f64 / HNS_PER_SEC as f64;
    let cpu_thread = (current_thread_cpu() - thread_cpu0) as f64 / HNS_PER_SEC as f64;

    let mut ok = true;
    if let Some(win) = &patches {
        let f = source.frame_for_slot(clock.now(), interval)?;
        let token = f.token;
        let (origin, size) = if args.window {
            let (x, y, w, h) = win.rect();
            ((x, y), (w as u32, h as u32))
        } else {
            ((mx, my), (mw as u32, mh as u32))
        };
        let report = check_colors(&gpu, &source, token, origin, size, win);
        source.release(token);
        println!("{}", report.table());
        ok = report.passed();
        println!("colour check: {}", if ok { "PASS" } else { "FAIL" });
    }
    for (_, t) in held.drain(..) {
        source.release(t);
    }

    let s: CaptureStats = source.stats();
    let d = source.diagnostics();
    let presents = anim.as_ref().map(|a| a.presents());
    let anim_cpu = anim.map(|a| a.stop()).unwrap_or(0) as f64 / HNS_PER_SEC as f64;
    println!("--- summary over {wall:.2} s ({ticks} ticks, {stalls} stalls) ---");
    println!(
        "totals: arrived {} used {} repeated {} starved {} | per second: arrived {:.1} used {:.1} \
         repeated {:.1} starved {:.2}",
        s.frames_arrived,
        s.frames_used,
        s.frames_repeated,
        s.starved,
        s.frames_arrived as f64 / wall,
        s.frames_used as f64 / wall,
        s.frames_repeated as f64 / wall,
        s.starved as f64 / wall,
    );
    println!(
        "max tick lateness {:.2} ms | too new {} replaced unread {} dropped (size {}, format {}) | \
         frame age at arrival {:.2}..{:.2} ms",
        max_late.max(max_late_sec) as f64 / 10_000.0,
        d.too_new,
        d.replaced_unread,
        d.dropped_size,
        d.dropped_format,
        d.min_age as f64 / 10_000.0,
        d.max_age as f64 / 10_000.0,
    );
    if let Some(p) = presents {
        println!(
            "animation: {p} presents ({:.1}/s), animation thread CPU {:.3} s",
            p as f64 / wall,
            anim_cpu
        );
    }
    println!(
        "CPU: process {:.1}% of one core ({:.3} s), probe main thread {:.2}%, process minus \
         animation thread {:.2}%",
        cpu_process / wall * 100.0,
        cpu_process,
        cpu_thread / wall * 100.0,
        (cpu_process - anim_cpu).max(0.0) / wall * 100.0,
    );
    println!(
        "source {}x{} output {ow}x{oh} hdr {}",
        s.source_width, s.source_height, s.hdr
    );
    Ok(ok)
}
