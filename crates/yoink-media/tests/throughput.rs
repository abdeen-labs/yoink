// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Throughput and allocation check of the ring's hot path. Prints numbers; the only assertion
//! is on steady-state allocations per `push_video`, which is deterministic.
//!
//! `cargo test -p yoink-media --release -- --nocapture throughput`

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::time::{Duration, Instant};

use yoink_media::{
    AAC_FRAME_SAMPLES, AudioParams, HNS_PER_SEC, ReplayRing, RingConfig, TrackId, frame_pts,
    sample_pts,
};

#[path = "../src/test_util.rs"]
mod test_util;
use test_util::*;

/// Counts allocator calls (alloc, alloc_zeroed, realloc) made by the current thread, so other
/// tests running in parallel in this binary do not disturb the figures.
struct Counting;

thread_local! {
    static ALLOCS: Cell<u64> = const { Cell::new(0) };
}

fn count() {
    // `try_with` cannot fail with a const-initialised Cell, but never panic in an allocator.
    let _ = ALLOCS.try_with(|c| c.set(c.get() + 1));
}

fn allocs() -> u64 {
    ALLOCS.with(|c| c.get())
}

// SAFETY: forwards every call unchanged to the system allocator; only counts.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count();
        // SAFETY: same contract as the caller's.
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count();
        // SAFETY: same contract as the caller's.
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: same contract as the caller's.
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count();
        // SAFETY: same contract as the caller's.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

#[test]
fn throughput_push() {
    const FPS: u32 = 60;
    const SECONDS: i64 = 60;
    const BITRATE: usize = 20_000_000;
    const AAC_BYTES: usize = 160_000 / 8 * AAC_FRAME_SAMPLES as usize / 48_000; // ~426
    let frame_bytes = BITRATE / 8 / FPS as usize; // ~41.7 KB
    let ring = ReplayRing::new(
        RingConfig {
            seconds: 20,
            max_bytes: 512 * 1024 * 1024,
        },
        FPS,
    );
    for t in TrackId::ALL {
        ring.set_audio_params(
            t,
            AudioParams {
                sample_rate: 48_000,
                channels: 2,
                bitrate_bps: 160_000,
                asc: vec![0x11, 0x90],
            },
        );
    }
    // A few distinct access units, made before measuring. Sizes vary by +-25 % so arena
    // growth and shrinking are exercised.
    let idrs: Vec<Vec<u8>> = (0..4)
        .map(|i| idr_au(frame_bytes * 3 + i * 7919, i as u8))
        .collect();
    let ps: Vec<Vec<u8>> = (0..16)
        .map(|i| p_au(frame_bytes * 3 / 4 + i * frame_bytes / 30, i as u8))
        .collect();
    let aac: Vec<Vec<u8>> = (0..8).map(|i| vec![0x21 + i as u8; AAC_BYTES]).collect();

    let total_frames = SECONDS * i64::from(FPS);
    let steady_from = 30 * i64::from(FPS); // ring full (20 s) and arenas settled
    let mut audio_i = 0i64;
    let (mut v_time, mut v_calls, mut v_allocs) = (Duration::ZERO, 0u64, 0u64);
    let (mut a_time, mut a_calls, mut a_allocs) = (Duration::ZERO, 0u64, 0u64);
    let mut bytes_in = 0usize;
    let mut worst = Duration::ZERO;
    for n in 0..total_frames {
        let pts = frame_pts(n, FPS);
        let key = n % i64::from(FPS) == 0;
        let au = if key {
            &idrs[(n / 60) as usize % idrs.len()]
        } else {
            &ps[(n * 7) as usize % ps.len()]
        };
        let a0 = allocs();
        let t0 = Instant::now();
        ring.push_video(pts, key, au);
        let dt = t0.elapsed();
        let da = allocs() - a0;
        if n >= steady_from {
            v_time += dt;
            v_calls += 1;
            v_allocs += da;
            bytes_in += au.len();
            worst = worst.max(dt);
        }
        while sample_pts(audio_i * i64::from(AAC_FRAME_SAMPLES)) <= pts {
            let apts = sample_pts(audio_i * i64::from(AAC_FRAME_SAMPLES));
            for t in TrackId::ALL {
                let frame = &aac[(audio_i as usize + t.index()) % aac.len()];
                let a0 = allocs();
                let t0 = Instant::now();
                ring.push_audio(t, apts, frame);
                let dt = t0.elapsed();
                let da = allocs() - a0;
                if n >= steady_from {
                    a_time += dt;
                    a_calls += 1;
                    a_allocs += da;
                }
            }
            audio_i += 1;
        }
    }
    let st = ring.stats();
    let a0 = allocs();
    let t0 = Instant::now();
    let snap = ring.snapshot(20, st.video_end_pts).expect("snapshot");
    let snap_time = t0.elapsed();
    let snap_allocs = allocs() - a0;

    let per_video = v_time.as_secs_f64() * 1e6 / v_calls as f64;
    let mbps = bytes_in as f64 / v_time.as_secs_f64() / 1e9;
    println!(
        "throughput: {total_frames} frames of {:.1} Mbps video at {FPS} fps, 3 audio tracks, {SECONDS} s simulated",
        BITRATE as f64 / 1e6
    );
    println!(
        "throughput: push_video  {per_video:.2} us/call (worst {:.1} us), {mbps:.2} GB/s, allocator calls/call {:.4} ({v_allocs} in {v_calls} steady-state calls)",
        worst.as_secs_f64() * 1e6,
        v_allocs as f64 / v_calls as f64
    );
    println!(
        "throughput: push_audio  {:.3} us/call, allocator calls/call {:.4} ({a_allocs} in {a_calls})",
        a_time.as_secs_f64() * 1e6 / a_calls as f64,
        a_allocs as f64 / a_calls as f64
    );
    println!(
        "throughput: snapshot(20 s) {:.1} us, {snap_allocs} allocator calls, {} GOPs; ring {:.1} MB, {:.1} s filled",
        snap_time.as_secs_f64() * 1e6,
        snap.gops.len(),
        st.bytes as f64 / 1e6,
        st.seconds_filled
    );
    assert!(snap.end_pts - snap.start_pts >= 20 * HNS_PER_SEC);
    assert!(
        (v_allocs as f64 / v_calls as f64) < 0.1,
        "steady-state allocations per push_video: {}",
        v_allocs as f64 / v_calls as f64
    );
}
