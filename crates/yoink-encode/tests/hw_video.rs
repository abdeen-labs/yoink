// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Hardware tests of the Media Foundation H.264 encoder. Run on the dev machine with
//! `cargo test -p yoink-encode --release -- --ignored --nocapture --test-threads=1`.

mod common;

use std::time::{Duration, Instant};

use common::*;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use yoink_encode::annexb::{AuSummary, summarize};
use yoink_encode::{
    EncoderPreset, EncoderStats, RateControl, SubmitResult, VendorPreference, VideoEncoder,
    VideoEncoderConfig, create_video_encoder, list_video_encoders,
};
use yoink_media::{HNS_PER_SEC, Hns, frame_pts};
use yoink_win::{ComGuard, GpuDevice, PreciseTimer, QpcClock};

#[global_allocator]
static ALLOC: CountingAlloc = CountingAlloc;

fn setup() -> (ComGuard, GpuDevice) {
    init_logger();
    let com = ComGuard::init_mta().expect("COM");
    let gpu = GpuDevice::for_monitor(None).expect("GPU");
    (com, gpu)
}

fn config(w: u32, h: u32, fps: u32, mbps: u32, rc: RateControl) -> VideoEncoderConfig {
    VideoEncoderConfig {
        width: w,
        height: h,
        fps,
        bitrate_bps: mbps * 1_000_000,
        rate_control: rc,
        preset: EncoderPreset::Balanced,
        vendor: VendorPreference::Auto,
    }
}

/// One delivered access unit.
#[derive(Clone, Copy, Debug)]
struct Out {
    pts: Hns,
    keyframe: bool,
    summary: AuSummary,
}

#[derive(Default)]
struct RunResult {
    accepted: Vec<Hns>,
    outs: Vec<Out>,
    stream: Vec<u8>,
    accepted_per_token: Vec<u64>,
    released_per_token: Vec<u64>,
    not_ready_seen: u64,
    stats: EncoderStats,
    max_window_avg_us: u32,
    max_window_max_us: u32,
    steady_allocs: u64,
    steady_frames: u64,
    wall: Duration,
}

/// How the frames are paced.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pace {
    /// Real time with `PreciseTimer`, as the daemon's video thread does.
    RealTime,
    /// As fast as possible.
    Flat,
}

/// Drives `enc` exactly like the daemon's loop: pump, then submit. Texture `i % len` with
/// token `i % len` (or always texture 0 when `textures` has one entry).
fn drive(
    enc: &mut dyn VideoEncoder,
    textures: &[ID3D11Texture2D],
    fps: u32,
    frames: u64,
    pace: Pace,
) -> RunResult {
    let mut r = RunResult {
        accepted: Vec::with_capacity(frames as usize),
        outs: Vec::with_capacity(frames as usize),
        stream: Vec::with_capacity(256 << 20),
        accepted_per_token: vec![0; textures.len()],
        released_per_token: vec![0; textures.len()],
        ..Default::default()
    };
    let clock = QpcClock::new();
    let timer = PreciseTimer::new().expect("timer");
    let t0 = clock.now() + HNS_PER_SEC / 20;
    let start = Instant::now();
    // Steady state: count allocations from 2 s (or 1/3 of the run) to the end of submission.
    let steady_from = (2 * fps as u64).min(frames / 3);

    let mut step = |n: u64, r: &mut RunResult| {
        if pace == Pace::RealTime {
            timer.sleep_until(&clock, t0 + frame_pts(n as i64, fps));
        }
        let RunResult {
            outs,
            stream,
            released_per_token,
            ..
        } = r;
        enc.pump(
            &mut |f| {
                outs.push(Out {
                    pts: f.pts,
                    keyframe: f.keyframe,
                    summary: summarize(f.data),
                });
                stream.extend_from_slice(f.data);
            },
            &mut |t| released_per_token[t as usize] += 1,
        )
        .expect("pump");
        let idx = (n as usize) % textures.len();
        let pts = frame_pts(n as i64, fps);
        match enc
            .try_submit(&textures[idx], idx as u32, pts)
            .expect("try_submit")
        {
            SubmitResult::Accepted => {
                r.accepted.push(pts);
                r.accepted_per_token[idx] += 1;
            }
            SubmitResult::NotReady => r.not_ready_seen += 1,
        }
        if n % fps as u64 == fps as u64 - 1 {
            let s = enc.stats();
            r.max_window_avg_us = r.max_window_avg_us.max(s.latency_avg_us);
            r.max_window_max_us = r.max_window_max_us.max(s.latency_max_us);
        }
    };
    // Real time: `frames` ticks. Flat: offer until `frames` were accepted (10 s at most).
    let mut n = 0u64;
    let more = |n: u64, r: &RunResult, until: u64| match pace {
        Pace::RealTime => n < until,
        Pace::Flat => {
            (r.accepted.len() as u64) < until && start.elapsed() < Duration::from_secs(10)
        }
    };
    while more(n, &r, steady_from) {
        step(n, &mut r);
        n += 1;
    }
    let accepted_before = r.accepted.len() as u64;
    let (allocs, ()) = count_allocs(|| {
        while more(n, &r, frames) {
            step(n, &mut r);
            n += 1;
        }
    });
    r.steady_allocs = allocs;
    r.steady_frames = r.accepted.len() as u64 - accepted_before;
    drop(step);

    // Final drain: everything accepted must come out and every reference must come back.
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let RunResult {
            outs,
            stream,
            released_per_token,
            ..
        } = &mut r;
        enc.pump(
            &mut |f| {
                outs.push(Out {
                    pts: f.pts,
                    keyframe: f.keyframe,
                    summary: summarize(f.data),
                });
                stream.extend_from_slice(f.data);
            },
            &mut |t| released_per_token[t as usize] += 1,
        )
        .expect("pump (drain)");
        let done = r.outs.len() >= r.accepted.len() && r.released_per_token == r.accepted_per_token;
        if done || Instant::now() > deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    r.wall = start.elapsed();
    r.stats = enc.stats();
    r
}

fn keyframe_cadence(r: &RunResult) -> Vec<usize> {
    let idx: Vec<usize> = r
        .outs
        .iter()
        .enumerate()
        .filter(|(_, o)| o.keyframe)
        .map(|(i, _)| i)
        .collect();
    idx.windows(2).map(|w| w[1] - w[0]).collect()
}

fn bitrate_mbps(r: &RunResult, fps: u32) -> f64 {
    let secs = r.outs.len() as f64 / fps as f64;
    r.stream.len() as f64 * 8.0 / secs / 1e6
}

fn report(label: &str, r: &RunResult, fps: u32) {
    println!(
        "{label}: accepted {} / encoded {} / not_ready {} in {:.2} s; latency (1 s windows) worst \
         avg {:.2} ms, worst max {:.2} ms; final window avg {:.2} ms max {:.2} ms; bitrate {:.2} \
         Mbps; steady-state Rust allocations {} over {} frames ({:.2}/frame)",
        r.accepted.len(),
        r.outs.len(),
        r.not_ready_seen,
        r.wall.as_secs_f64(),
        r.max_window_avg_us as f64 / 1000.0,
        r.max_window_max_us as f64 / 1000.0,
        r.stats.latency_avg_us as f64 / 1000.0,
        r.stats.latency_max_us as f64 / 1000.0,
        bitrate_mbps(r, fps),
        r.steady_allocs,
        r.steady_frames,
        r.steady_allocs as f64 / r.steady_frames.max(1) as f64,
    );
}

/// The invariants every run must hold.
fn check_stream(r: &RunResult, fps: u32, exact_gop: bool) {
    // Every accepted pts exactly once, in order.
    let out_pts: Vec<Hns> = r.outs.iter().map(|o| o.pts).collect();
    assert_eq!(out_pts.len(), r.accepted.len(), "output count");
    assert_eq!(out_pts, r.accepted, "output pts differ from submitted pts");
    // Tokens.
    assert_eq!(
        r.released_per_token, r.accepted_per_token,
        "releases per token differ from accepted submits"
    );
    assert_eq!(r.stats.submitted, r.accepted.len() as u64);
    assert_eq!(r.stats.encoded, r.outs.len() as u64);
    // Bitstream.
    assert!(r.outs[0].keyframe, "first output is not a keyframe");
    for (i, o) in r.outs.iter().enumerate() {
        assert!(o.summary.annex_b, "frame {i} is not Annex B");
        if o.keyframe {
            assert!(
                o.summary.sps_pps_before_idr,
                "keyframe {i} lacks SPS, PPS before IDR: {:?}",
                o.summary
            );
        } else {
            assert!(!o.summary.has_idr, "non-keyframe {i} has an IDR slice");
        }
    }
    let cadence = keyframe_cadence(r);
    println!("keyframe cadence (frames between keyframes): {cadence:?}");
    if exact_gop {
        assert!(
            cadence.iter().all(|&c| c == fps as usize),
            "keyframes not every {fps} frames: {cadence:?}"
        );
    } else {
        assert!(
            cadence.iter().all(|&c| c <= 2 * fps as usize),
            "keyframe gap over 2 s: {cadence:?}"
        );
    }
}

/// Writes the stream and checks it with ffprobe / ffmpeg: High profile, size, decodes cleanly
/// with the right frame count.
fn ffmpeg_check(r: &RunResult, w: u32, h: u32, fps: u32, tag: &str) {
    if !have_tool("ffmpeg") || !have_tool("ffprobe") {
        return;
    }
    let dir = TempDir::new(tag);
    let file = dir.path("x.h264");
    std::fs::write(&file, &r.stream).expect("write h264");
    let f = path_str(&file);
    let (ok, out, err) = run(
        "ffprobe",
        &[
            "-v",
            "error",
            "-count_frames",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=profile,width,height,r_frame_rate,nb_read_frames",
            "-of",
            "default=nw=1",
            f,
        ],
    );
    let out = String::from_utf8_lossy(&out);
    println!("ffprobe: {}", out.trim().replace(['\r', '\n'], " "));
    assert!(ok, "ffprobe failed: {err}");
    assert!(out.contains("profile=High"), "not High profile: {out}");
    assert!(out.contains(&format!("width={w}")), "width: {out}");
    assert!(out.contains(&format!("height={h}")), "height: {out}");
    assert!(
        out.contains(&format!("nb_read_frames={}", r.outs.len())),
        "frame count {} expected: {out}",
        r.outs.len()
    );
    // Raw H.264 carries no timestamps; give the demuxer the real rate so the null muxer gets
    // monotonic ones.
    let rate = fps.to_string();
    let (ok, _, err) = run(
        "ffmpeg",
        &[
            "-v",
            "error",
            "-xerror",
            "-framerate",
            &rate,
            "-i",
            f,
            "-f",
            "null",
            "-",
        ],
    );
    assert!(ok, "ffmpeg decode failed: {err}");
    assert!(err.trim().is_empty(), "ffmpeg stderr not empty: {err}");
    println!("ffmpeg decode: exit 0, empty stderr");
}

#[test]
#[ignore = "hardware"]
fn hw_list_encoders() {
    let (_com, gpu) = setup();
    let list = list_video_encoders(&gpu);
    println!(
        "adapter: {} (vendor {:#06x})",
        gpu.adapter_name, gpu.vendor_id
    );
    for e in &list {
        println!("encoder: {:?}", e);
    }
    assert!(
        list.iter().any(|e| e.vendor == "NVIDIA"),
        "no NVIDIA encoder"
    );
    assert!(list.iter().all(|e| e.hardware));
}

fn textures(gpu: &GpuDevice, w: u32, h: u32, n: u32) -> Vec<ID3D11Texture2D> {
    (0..n).map(|i| pattern_texture(gpu, w, h, i)).collect()
}

#[test]
#[ignore = "hardware"]
fn hw_1080p60_vbr() {
    let (_com, gpu) = setup();
    let cfg = config(1920, 1080, 60, 20, RateControl::Vbr);
    let tex = textures(&gpu, 1920, 1080, 6);
    let mut enc = create_video_encoder(&gpu, &cfg).expect("encoder");
    println!("encoder: {:?}", enc.info());
    let r = drive(enc.as_mut(), &tex, 60, 300, Pace::RealTime);
    report("1080p60 VBR 20 Mbps", &r, 60);
    check_stream(&r, 60, true);
    assert!(
        r.not_ready_seen <= 3,
        "not_ready {} at real-time pace",
        r.not_ready_seen
    );
    ffmpeg_check(&r, 1920, 1080, 60, "1080p60");
}

#[test]
#[ignore = "hardware"]
fn hw_1440p120_vbr() {
    let (_com, gpu) = setup();
    let cfg = config(2560, 1440, 120, 40, RateControl::Vbr);
    let tex = textures(&gpu, 2560, 1440, 6);
    let mut enc = create_video_encoder(&gpu, &cfg).expect("encoder");
    let r = drive(enc.as_mut(), &tex, 120, 360, Pace::RealTime);
    report("1440p120 VBR 40 Mbps", &r, 120);
    check_stream(&r, 120, false);
    ffmpeg_check(&r, 2560, 1440, 120, "1440p120");
}

#[test]
#[ignore = "hardware"]
fn hw_2160p60_vbr() {
    let (_com, gpu) = setup();
    let cfg = config(3840, 2160, 60, 50, RateControl::Vbr);
    let tex = textures(&gpu, 3840, 2160, 6);
    let mut enc = create_video_encoder(&gpu, &cfg).expect("encoder");
    let r = drive(enc.as_mut(), &tex, 60, 180, Pace::RealTime);
    report("2160p60 VBR 50 Mbps", &r, 60);
    check_stream(&r, 60, false);
    ffmpeg_check(&r, 3840, 2160, 60, "2160p60");
}

#[test]
#[ignore = "hardware"]
fn hw_1080p60_cbr_noise() {
    let (_com, gpu) = setup();
    let cfg = config(1920, 1080, 60, 10, RateControl::Cbr);
    let tex: Vec<_> = (0..8)
        .map(|i| noise_texture(&gpu, 1920, 1080, i + 1, 12))
        .collect();
    let mut enc = create_video_encoder(&gpu, &cfg).expect("encoder");
    let r = drive(enc.as_mut(), &tex, 60, 300, Pace::RealTime);
    report("1080p60 CBR 10 Mbps noise", &r, 60);
    check_stream(&r, 60, false);
    let mbps = bitrate_mbps(&r, 60);
    println!("CBR measured {mbps:.2} Mbps for 10 Mbps target");
    assert!(
        (8.5..=11.5).contains(&mbps),
        "CBR bitrate {mbps:.2} Mbps not within 15 % of 10"
    );
    ffmpeg_check(&r, 1920, 1080, 60, "cbr");
}

#[test]
#[ignore = "hardware"]
fn hw_back_pressure() {
    let (_com, gpu) = setup();
    let cfg = config(1920, 1080, 60, 20, RateControl::Vbr);
    let tex = textures(&gpu, 1920, 1080, 6);
    let mut enc = create_video_encoder(&gpu, &cfg).expect("encoder");
    let r = drive(enc.as_mut(), &tex, 60, 300, Pace::Flat);
    report("back-pressure (no pacing) until 300 accepted", &r, 60);
    assert_eq!(r.accepted.len(), 300, "300 frames not accepted within 10 s");
    assert!(r.not_ready_seen > 0, "no NotReady without pacing");
    check_stream(&r, 60, false);
}

#[test]
#[ignore = "hardware"]
fn hw_repeat_same_texture() {
    let (_com, gpu) = setup();
    let cfg = config(1920, 1080, 60, 20, RateControl::Vbr);
    let tex = textures(&gpu, 1920, 1080, 1);
    let mut enc = create_video_encoder(&gpu, &cfg).expect("encoder");
    let r = drive(enc.as_mut(), &tex, 60, 120, Pace::RealTime);
    report("repeat one texture x120", &r, 60);
    println!(
        "token 0: accepted {}, released {}",
        r.accepted_per_token[0], r.released_per_token[0]
    );
    check_stream(&r, 60, true);
    ffmpeg_check(&r, 1920, 1080, 60, "repeat");
}

#[test]
#[ignore = "hardware"]
fn hw_create_drop_cycles() {
    let (_com, gpu) = setup();
    let cfg = config(1920, 1080, 60, 20, RateControl::Vbr);
    let tex = textures(&gpu, 1920, 1080, 2);
    for i in 0..10 {
        let t = Instant::now();
        let mut enc = create_video_encoder(&gpu, &cfg).expect("encoder");
        let created = t.elapsed();
        let r = drive(enc.as_mut(), &tex, 60, 10, Pace::RealTime);
        let t = Instant::now();
        drop(enc);
        let dropped = t.elapsed();
        println!(
            "cycle {i}: create {:.1} ms, {} frames out, drop {:.2} ms",
            created.as_secs_f64() * 1000.0,
            r.outs.len(),
            dropped.as_secs_f64() * 1000.0
        );
        assert!(
            dropped < Duration::from_millis(100),
            "drop took {dropped:?}"
        );
    }
    // The test returns while release threads are still parked; the process then exits normally.
}

/// Encoder latency without the loop's one-tick granularity: after each submit, `pump` is spun
/// until the access unit comes out.
fn spin_latency(gpu: &GpuDevice, w: u32, h: u32, fps: u32, mbps: u32) {
    let cfg = config(w, h, fps, mbps, RateControl::Vbr);
    let tex = textures(gpu, w, h, 6);
    let mut enc = create_video_encoder(gpu, &cfg).expect("encoder");
    let clock = QpcClock::new();
    let timer = PreciseTimer::new().expect("timer");
    let t0 = clock.now() + HNS_PER_SEC / 20;
    let mut lat = Vec::new();
    for n in 0..(2 * fps as i64) {
        timer.sleep_until(&clock, t0 + frame_pts(n, fps));
        let idx = n as usize % tex.len();
        let accepted = enc
            .try_submit(&tex[idx], idx as u32, frame_pts(n, fps))
            .expect("submit");
        if accepted != SubmitResult::Accepted {
            // Let the next tick's pump collect the input request.
            enc.pump(&mut |_| {}, &mut |_| {}).expect("pump");
            continue;
        }
        let t = Instant::now();
        let mut got = false;
        while !got {
            enc.pump(&mut |_| got = true, &mut |_| {}).expect("pump");
            assert!(
                t.elapsed() < Duration::from_millis(500),
                "no output in 500 ms"
            );
            std::hint::spin_loop();
        }
        lat.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    let steady = &mut lat[10..];
    steady.sort_by(f64::total_cmp);
    let avg = steady.iter().sum::<f64>() / steady.len() as f64;
    println!(
        "encode latency {w}x{h}@{fps} (submit to output, spinning pump, {} frames): avg {avg:.2} \
         ms, p50 {:.2} ms, p99 {:.2} ms, max {:.2} ms",
        steady.len(),
        steady[steady.len() / 2],
        steady[steady.len() * 99 / 100],
        steady[steady.len() - 1]
    );
}

#[test]
#[ignore = "hardware"]
fn hw_encode_latency() {
    let (_com, gpu) = setup();
    spin_latency(&gpu, 1920, 1080, 60, 20);
    spin_latency(&gpu, 2560, 1440, 120, 40);
    spin_latency(&gpu, 3840, 2160, 60, 50);
}
