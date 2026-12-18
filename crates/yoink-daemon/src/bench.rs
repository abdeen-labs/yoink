// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! `yoinkd bench`: runs the normal pipeline for N seconds after a 3 s warm-up, samples the same
//! 1 Hz `Stats` the daemon publishes, and prints averages, 95th percentiles and maxima, then one
//! JSON line. Settings come from the profile's `settings.json`, read only (never written, moved
//! or backed up), with the command-line overrides applied in memory. No mutex, no hotkey,
//! nothing saved. `--animate` adds a helper window whose content changes on every refresh.

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use yoink_proto::paths::Paths;
use yoink_proto::settings::{Resolution, Settings};

use crate::args::{self, BenchArgs};
use crate::helper_proc::HelperProcess;
use crate::pipeline::Pipeline;
use crate::stats::{SharedStatus, StatsPublisher};
use crate::{daemon, logger};

/// Seconds sampled but not counted.
const WARMUP_TICKS: u32 = 3;
const MIB: f64 = 1024.0 * 1024.0;

/// Average, 95th percentile (nearest rank) and maximum of a series.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Agg {
    /// Mean.
    pub avg: f64,
    /// 95th percentile, nearest-rank.
    pub p95: f64,
    /// Maximum.
    pub max: f64,
}

/// Nearest-rank percentile `p` (0..=100) of `v`; `None` when empty.
pub fn percentile(v: &[f64], p: f64) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    let rank = ((p / 100.0) * s.len() as f64).ceil() as usize;
    Some(s[rank.clamp(1, s.len()) - 1])
}

/// [`Agg`] of `v`; `None` when empty.
pub fn aggregate(v: &[f64]) -> Option<Agg> {
    Some(Agg {
        avg: v.iter().sum::<f64>() / v.len().max(1) as f64,
        p95: percentile(v, 95.0)?,
        max: v.iter().copied().fold(f64::NEG_INFINITY, f64::max),
    })
}

/// The measured rows: JSON key, table label, unit.
pub const METRICS: [(&str, &str, &str); 10] = [
    ("cpu_core_percent", "CPU, share of one core", "%"),
    ("cpu_total_percent", "CPU, share of the machine", "%"),
    ("working_set_mib", "working set", "MiB"),
    ("private_mib", "private bytes", "MiB"),
    ("gpu_encode_percent", "GPU video encode", "%"),
    ("gpu_3d_percent", "GPU 3D", "%"),
    ("fps_encoded", "encoded frames per second", "fps"),
    ("repeated_per_s", "repeated frames per second", "fps"),
    ("encode_ms_avg", "encoder latency, average", "ms"),
    ("encode_ms_max", "encoder latency, maximum", "ms"),
];

/// End-of-run totals.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Totals {
    /// Frames dropped over the whole run (warm-up included).
    pub frames_dropped: u64,
    /// Audio gaps, summed over tracks, since the pipeline started.
    pub audio_gaps: u64,
    /// Audio late packets, summed over tracks.
    pub audio_late: u64,
    /// Ring bytes at the end.
    pub ring_bytes: u64,
    /// Ring ceiling.
    pub ring_max_bytes: u64,
    /// Threads of this process at the end.
    pub threads: u32,
}

/// The run's configuration, for the header line and the JSON.
#[derive(Clone, Debug, PartialEq)]
pub struct Header {
    /// Encoded width.
    pub width: u32,
    /// Encoded height.
    pub height: u32,
    /// Frame rate.
    pub fps: u32,
    /// Video bitrate, kbps.
    pub bitrate_kbps: u32,
    /// Encoder name.
    pub encoder: String,
    /// Replay length, seconds.
    pub replay_seconds: u32,
    /// `--animate`.
    pub animated: bool,
    /// Measured seconds.
    pub seconds: u32,
}

/// Applies the command-line overrides to `s` (in memory).
pub fn apply_overrides(s: &mut Settings, a: &BenchArgs) {
    if let Some(f) = a.fps {
        s.video.fps = f;
    }
    if let Some(h) = a.height {
        s.video.resolution = match h {
            None => Resolution::Native,
            Some(2160) => Resolution::P2160,
            Some(1440) => Resolution::P1440,
            Some(720) => Resolution::P720,
            Some(_) => Resolution::P1080,
        };
    }
    if let Some(b) = a.bitrate_kbps {
        s.video.bitrate_kbps = b;
    }
}

/// The profile's settings, read only: the file is read and parsed, never written, moved or backed
/// up. Defaults on any problem. Returns the settings and where they came from.
fn read_settings() -> (Settings, String) {
    let file = match Paths::from_process_env() {
        Ok(p) => p.settings_file(),
        Err(e) => return (Settings::default(), format!("defaults ({e})")),
    };
    match std::fs::read_to_string(&file) {
        Ok(text) => match serde_json::from_str::<Settings>(&text) {
            Ok(s) => (s.sanitized(), file.display().to_string()),
            Err(e) => (
                Settings::default(),
                format!("defaults ({} does not parse: {e})", file.display()),
            ),
        },
        Err(_) => (
            Settings::default(),
            format!("defaults (no {})", file.display()),
        ),
    }
}

/// Threads of this process (Toolhelp snapshot); 0 if it cannot be read.
fn thread_count() -> u32 {
    let pid = std::process::id();
    // SAFETY: plain snapshot call; the handle is closed below.
    let Ok(snap) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return 0;
    };
    let mut e = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut n = 0;
    // SAFETY: `snap` is a live snapshot handle and `e` a writable entry with dwSize set.
    let mut ok = unsafe { Process32FirstW(snap, &mut e) }.is_ok();
    while ok {
        if e.th32ProcessID == pid {
            n = e.cntThreads;
            break;
        }
        // SAFETY: as above.
        ok = unsafe { Process32NextW(snap, &mut e) }.is_ok();
    }
    // SAFETY: the snapshot handle is owned here and closed once.
    let _ = unsafe { CloseHandle(snap) };
    n
}

/// The header line.
pub fn header_line(h: &Header) -> String {
    format!(
        "bench: {}x{} @ {} fps, {} kbps, encoder \"{}\", replay {} s, {}, {} s measured after a \
         {WARMUP_TICKS} s warm-up",
        h.width,
        h.height,
        h.fps,
        h.bitrate_kbps,
        h.encoder,
        h.replay_seconds,
        if h.animated {
            "animated window (480x270, changes every refresh)"
        } else {
            "desktop as it is"
        },
        h.seconds
    )
}

/// The table, one line per metric, then the totals.
pub fn table_lines(rows: &[(usize, Agg)], t: &Totals) -> Vec<String> {
    let mut out = vec![format!(
        "{:<30} {:>9} {:>9} {:>9}",
        "", "average", "p95", "maximum"
    )];
    for &(i, a) in rows {
        let (_, label, unit) = METRICS[i];
        let label = format!("{label} ({unit})");
        out.push(format!(
            "{label:<30} {:>9.2} {:>9.2} {:>9.2}",
            a.avg, a.p95, a.max
        ));
    }
    out.push(format!(
        "totals: frames dropped {}, audio gaps {}, audio late packets {}, ring {:.1} of {:.1} MB, \
         threads {}",
        t.frames_dropped,
        t.audio_gaps,
        t.audio_late,
        t.ring_bytes as f64 / 1e6,
        t.ring_max_bytes as f64 / 1e6,
        t.threads
    ));
    out
}

/// The JSON printed after `bench: `.
pub fn bench_json(h: &Header, rows: &[(usize, Agg)], t: &Totals) -> Value {
    let r = |x: f64| (x * 100.0).round() / 100.0;
    let mut metrics = serde_json::Map::new();
    for &(i, a) in rows {
        metrics.insert(
            METRICS[i].0.to_owned(),
            json!({ "avg": r(a.avg), "p95": r(a.p95), "max": r(a.max) }),
        );
    }
    json!({
        "config": {
            "width": h.width,
            "height": h.height,
            "fps": h.fps,
            "bitrate_kbps": h.bitrate_kbps,
            "encoder": h.encoder,
            "replay_seconds": h.replay_seconds,
            "animated": h.animated,
            "seconds": h.seconds,
        },
        "metrics": metrics,
        "totals": {
            "frames_dropped": t.frames_dropped,
            "audio_gaps": t.audio_gaps,
            "audio_late": t.audio_late,
            "ring_bytes": t.ring_bytes,
            "ring_max_bytes": t.ring_max_bytes,
            "threads": t.threads,
        },
    })
}

/// Runs the bench; returns the exit code (0, or 1 if the pipeline failed).
pub fn run(a: &BenchArgs) -> i32 {
    let _ = logger::install(None, true);
    logger::install_panic_hook();
    let (mut settings, origin) = read_settings();
    apply_overrides(&mut settings, a);
    let settings = settings.sanitized();
    log::info!("bench: settings from {origin}");
    let code = match run_inner(&settings, a) {
        Ok(()) => 0,
        Err(e) => {
            println!("bench: FAILED: {e}");
            1
        }
    };
    log::logger().flush();
    code
}

fn run_inner(settings: &Settings, a: &BenchArgs) -> Result<(), String> {
    daemon::tune_process(settings);
    let helper = if a.animate {
        let h = HelperProcess::spawn(&[args::ANIMATE_HELPER_CMD])?;
        h.wait_for(Duration::from_secs(10), |l| {
            (l == "ready" || l.starts_with("ready ")).then_some(())
        })?;
        Some(h)
    } else {
        None
    };
    let pipeline = Pipeline::start(settings, None, None).map_err(|e| format!("pipeline: {e}"))?;
    let info = pipeline.info().clone();
    let header = Header {
        width: info.width,
        height: info.height,
        fps: info.fps,
        bitrate_kbps: info.bitrate_kbps,
        encoder: info.encoder.clone(),
        replay_seconds: info.seconds,
        animated: a.animate,
        seconds: a.seconds,
    };
    println!("{}", header_line(&header));

    let shared = SharedStatus::default();
    let mut publisher = StatsPublisher::new();
    // The bench is a watcher: the expensive samplers run.
    publisher.set_sampling(true);
    let start = Instant::now();
    let mut last = start;
    let mut cols: Vec<Vec<f64>> = vec![Vec::new(); METRICS.len()];
    let mut failure = None;
    for k in 1..=WARMUP_TICKS + a.seconds {
        let due = start + Duration::from_secs(k as u64);
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        if let Some(e) = pipeline.failure() {
            failure = Some(format!("pipeline failed: {e}"));
            break;
        }
        let r = publisher.tick(pipeline.state(), Some(&pipeline), &shared);
        let now = Instant::now();
        let dt = now.duration_since(last).as_secs_f64().max(1e-3);
        last = now;
        if k <= WARMUP_TICKS {
            continue;
        }
        let st = shared.lock().stats.clone();
        let vals = [
            r.cpu.0,
            r.cpu.1,
            r.working_set as f64 / MIB,
            st.private_bytes as f64 / MIB,
            r.gpu.0,
            r.gpu.1,
            r.fps,
            r.repeated as f64 / dt,
            r.enc_ms.0,
            r.enc_ms.1,
        ];
        for (c, v) in cols.iter_mut().zip(vals) {
            c.push(v);
        }
    }
    let rs = pipeline.ring().stats();
    let audio = shared.lock().stats.clone();
    let totals = Totals {
        frames_dropped: pipeline.video().dropped.load(Ordering::Relaxed),
        audio_gaps: audio.audio_gaps,
        audio_late: audio.audio_late,
        ring_bytes: rs.bytes,
        ring_max_bytes: rs.max_bytes,
        threads: thread_count(),
    };
    pipeline.stop();
    if let Some(h) = helper {
        h.finish();
    }
    if let Some(e) = failure {
        return Err(e);
    }
    let rows: Vec<(usize, Agg)> = cols
        .iter()
        .enumerate()
        .filter_map(|(i, c)| aggregate(c).map(|a| (i, a)))
        .collect();
    for l in table_lines(&rows, &totals) {
        println!("{l}");
    }
    println!("bench: {}", bench_json(&header, &rows, &totals));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentiles_and_averages() {
        let v: Vec<f64> = (1..=20).map(|x| x as f64).collect();
        assert_eq!(percentile(&v, 95.0), Some(19.0));
        assert_eq!(percentile(&v, 100.0), Some(20.0));
        assert_eq!(percentile(&v, 0.0), Some(1.0));
        assert_eq!(percentile(&[5.0], 95.0), Some(5.0));
        assert_eq!(percentile(&[], 95.0), None);
        // Unsorted input.
        assert_eq!(percentile(&[3.0, 1.0, 2.0], 50.0), Some(2.0));
        let a = aggregate(&[1.0, 2.0, 3.0, 10.0]).unwrap();
        assert_eq!(
            a,
            Agg {
                avg: 4.0,
                p95: 10.0,
                max: 10.0
            }
        );
        assert_eq!(aggregate(&[]), None);
    }

    #[test]
    fn overrides() {
        let mut s = Settings::default();
        apply_overrides(&mut s, &BenchArgs::default());
        assert_eq!(s, Settings::default());
        apply_overrides(
            &mut s,
            &BenchArgs {
                fps: Some(120),
                height: Some(Some(1440)),
                bitrate_kbps: Some(50_000),
                ..Default::default()
            },
        );
        assert_eq!(s.video.fps, 120);
        assert_eq!(s.video.resolution, Resolution::P1440);
        assert_eq!(s.video.bitrate_kbps, 50_000);
        for (h, r) in [
            (Some(2160), Resolution::P2160),
            (Some(1080), Resolution::P1080),
            (Some(720), Resolution::P720),
            (None, Resolution::Native),
        ] {
            apply_overrides(
                &mut s,
                &BenchArgs {
                    height: Some(h),
                    ..Default::default()
                },
            );
            assert_eq!(s.video.resolution, r);
        }
    }

    #[test]
    fn json_shape() {
        let h = Header {
            width: 1920,
            height: 1080,
            fps: 60,
            bitrate_kbps: 20_000,
            encoder: "NVIDIA H.264 Encoder MFT".into(),
            replay_seconds: 30,
            animated: true,
            seconds: 20,
        };
        let rows: Vec<(usize, Agg)> = (0..METRICS.len())
            .map(|i| {
                (
                    i,
                    Agg {
                        avg: i as f64 + 0.123,
                        p95: 1.0,
                        max: 2.0,
                    },
                )
            })
            .collect();
        let t = Totals {
            frames_dropped: 0,
            audio_gaps: 1,
            audio_late: 2,
            ring_bytes: 3,
            ring_max_bytes: 4,
            threads: 25,
        };
        let text = bench_json(&h, &rows, &t).to_string();
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["config"]["fps"], 60);
        assert_eq!(v["config"]["animated"], true);
        assert_eq!(v["config"]["encoder"], "NVIDIA H.264 Encoder MFT");
        for (key, _, _) in METRICS {
            for f in ["avg", "p95", "max"] {
                assert!(v["metrics"][key][f].is_number(), "{key}.{f}");
            }
        }
        assert_eq!(v["metrics"]["cpu_core_percent"]["avg"], 0.12);
        assert_eq!(v["totals"]["threads"], 25);
        assert_eq!(v["totals"]["frames_dropped"], 0);
        assert_eq!(table_lines(&rows, &t).len(), METRICS.len() + 2);
        assert!(header_line(&h).contains("1920x1080 @ 60 fps, 20000 kbps"));
    }
}
