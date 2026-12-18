// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

use super::*;
use crate::h264::{NAL_AUD, NAL_IDR, NAL_PPS, NAL_SPS, nal_type};
use crate::test_util::*;
use crate::types::{frame_pts, sample_pts};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const FPS: u32 = 60;
const AUDIO_FRAME: usize = 200;

fn fpts(n: i64) -> Hns {
    frame_pts(n, FPS)
}

fn apts(i: i64) -> Hns {
    sample_pts(i * i64::from(AAC_FRAME_SAMPLES))
}

fn aparams() -> AudioParams {
    AudioParams {
        sample_rate: 48_000,
        channels: 2,
        bitrate_bps: 128_000,
        asc: vec![0x11, 0x90],
    }
}

fn ring(seconds: u32, max_bytes: u64) -> ReplayRing {
    let r = ReplayRing::new(RingConfig { seconds, max_bytes }, FPS);
    for t in TrackId::ALL {
        r.set_audio_params(t, aparams());
    }
    r
}

fn check_bytes(r: &ReplayRing) {
    let g = r.lock();
    assert_eq!(g.bytes, g.stored_bytes());
}

/// Drives a ring with 60 fps video (GOPs of `gop` frames) and optionally three audio tracks.
struct Feeder {
    n: i64,
    audio_i: i64,
    gop: i64,
    audio: bool,
    idr: Vec<u8>,
    p: Vec<u8>,
}

impl Feeder {
    fn new(gop: i64, size: usize, audio: bool) -> Self {
        Feeder {
            n: 0,
            audio_i: 0,
            gop,
            audio,
            idr: idr_au(size * 4, 7),
            p: p_au(size, 3),
        }
    }

    /// Pushes the next video frame and the audio up to its pts.
    fn step(&mut self, r: &ReplayRing) {
        let pts = fpts(self.n);
        if self.n % self.gop == 0 {
            r.push_video(pts, true, &self.idr);
        } else {
            r.push_video(pts, false, &self.p);
        }
        if self.audio {
            while apts(self.audio_i) <= pts {
                for t in TrackId::ALL {
                    r.push_audio(t, apts(self.audio_i), &[0x21; AUDIO_FRAME]);
                }
                self.audio_i += 1;
            }
        }
        self.n += 1;
    }

    fn run(&mut self, r: &ReplayRing, frames: i64) {
        for _ in 0..frames {
            self.step(r);
        }
    }

    /// End pts of everything pushed so far.
    fn end(&self) -> Hns {
        fpts(self.n)
    }
}

/// Asserts every structural invariant of a snapshot.
fn check_snapshot(s: &ClipSnapshot) {
    assert!(!s.gops.is_empty());
    assert_eq!(s.start_pts, s.gops[0].start_pts());
    assert!(s.start_pts < s.end_pts);
    assert_eq!(s.frame_duration, HNS_PER_SEC / Hns::from(s.video.fps));
    let mut last = Hns::MIN;
    for g in &s.gops {
        assert!(!g.samples.is_empty());
        for (k, smp) in g.samples.iter().enumerate() {
            assert!(smp.pts > last, "video pts not increasing");
            last = smp.pts;
            let end = smp.offset as usize + smp.len as usize;
            assert!(end <= g.data.len(), "sample outside arena");
            // Walk the AVCC NAL units of the sample.
            let bytes = g.bytes(smp);
            let mut i = 0;
            let mut first_type = None;
            while i < bytes.len() {
                assert!(i + 4 <= bytes.len());
                let len = u32::from_be_bytes(bytes[i..i + 4].try_into().unwrap()) as usize;
                assert!(len > 0 && i + 4 + len <= bytes.len());
                let t = nal_type(bytes[i + 4]);
                assert!(![NAL_SPS, NAL_PPS, NAL_AUD].contains(&t));
                if t == 1 || t == 5 {
                    first_type.get_or_insert(t);
                }
                i += 4 + len;
            }
            if k == 0 {
                assert_eq!(first_type, Some(NAL_IDR), "GOP does not start with an IDR");
            } else {
                assert_ne!(first_type, Some(NAL_IDR));
            }
        }
    }
    for t in &s.audio {
        let mut last = Hns::MIN;
        for c in &t.chunks {
            assert!(!c.samples.is_empty());
            for smp in &c.samples {
                assert!(smp.pts > last, "audio pts not increasing");
                last = smp.pts;
                assert!(smp.offset as usize + smp.len as usize <= c.data.len());
            }
        }
    }
}

fn checksum(s: &ClipSnapshot) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |b: &[u8], pts: Hns| {
        for &x in b {
            h = (h ^ u64::from(x)).wrapping_mul(0x100_0000_01b3);
        }
        h = (h ^ pts as u64).wrapping_mul(0x100_0000_01b3);
    };
    for g in &s.gops {
        for smp in &g.samples {
            eat(g.bytes(smp), smp.pts);
        }
    }
    for t in &s.audio {
        for c in &t.chunks {
            for smp in &c.samples {
                eat(c.bytes(smp), smp.pts);
            }
        }
    }
    h
}

#[test]
fn ring_is_send_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<ReplayRing>();
}

#[test]
fn drops_before_first_idr() {
    let r = ring(30, u64::MAX);
    for n in 0..5 {
        r.push_video(fpts(n), false, &p_au(100, 1));
    }
    let st = r.stats();
    assert_eq!(st.dropped_before_key, 5);
    assert_eq!((st.gops, st.bytes, st.video_end_pts), (0, 0, 0));
    assert!(r.snapshot(10, fpts(5)).is_none());
    r.push_video(fpts(5), true, &idr_au(1000, 1));
    r.push_video(fpts(6), false, &p_au(100, 1));
    let st = r.stats();
    assert_eq!(st.dropped_before_key, 5);
    assert_eq!(st.gops, 1);
    assert_eq!(st.video_end_pts, fpts(6) + HNS_PER_SEC / 60);
    let s = r.snapshot(10, fpts(7)).unwrap();
    check_snapshot(&s);
    assert_eq!(s.gops[0].samples.len(), 2);
    assert_eq!(
        (s.video.width, s.video.height, s.video.fps),
        (1920, 1080, 60)
    );
    assert_eq!(s.video.sps, SPS_1080_HIGH);
    assert_eq!(s.video.pps, PPS_1080_HIGH);
    check_bytes(&r);

    // An IDR without parameter sets is unusable before parameters are known.
    let r = ring(30, u64::MAX);
    r.push_video(0, true, &bare_idr_au(100, 1));
    r.push_video(1, false, &p_au(100, 1));
    assert_eq!(r.stats().dropped_before_key, 2);
    assert_eq!(r.stats().gops, 0);
    // ... and fine afterwards.
    r.push_video(2, true, &idr_au(100, 1));
    r.push_video(3, true, &bare_idr_au(100, 1));
    assert_eq!(r.stats().gops, 2);
    assert_eq!(r.stats().dropped_before_key, 2);
}

#[test]
fn gops_close_on_idr() {
    let r = ring(30, u64::MAX);
    let mut f = Feeder::new(60, 500, false);
    f.run(&r, 190);
    let st = r.stats();
    assert_eq!(st.gops, 4);
    {
        let g = r.lock();
        assert_eq!(g.gops.len(), 3);
        for gop in &g.gops {
            assert_eq!(gop.samples.len(), 60);
            assert!(gop.samples.capacity() >= 64);
        }
        assert_eq!(g.open.as_ref().unwrap().samples.len(), 10);
    }
    let s = r.snapshot(100, f.end()).unwrap();
    check_snapshot(&s);
    assert_eq!(s.gops.len(), 4);
    assert_eq!(r.keyframe_hint_mismatches(), 0);
    // The bitstream decides; a wrong hint is only counted.
    r.push_video(f.end(), false, &idr_au(100, 2));
    r.push_video(f.end() + 1, true, &p_au(100, 2));
    assert_eq!(r.keyframe_hint_mismatches(), 2);
    assert_eq!(r.stats().gops, 5);
    check_snapshot(&r.snapshot(100, f.end() + 2).unwrap());
    check_bytes(&r);
}

#[test]
fn time_eviction_keeps_window() {
    const S: u32 = 10;
    let r = ring(S, u64::MAX);
    let mut f = Feeder::new(60, 300, true);
    let fd = 1.0 / 60.0;
    for n in 0..(5 * 60 * 60) {
        f.step(&r);
        let st = r.stats();
        let t = (n + 1) as f32 / 60.0;
        if t >= S as f32 + 1.0 {
            assert!(
                st.seconds_filled >= S as f32 - 1e-3,
                "n {n}: {}",
                st.seconds_filled
            );
        }
        assert!(st.seconds_filled <= S as f32 + 2.0 + 1e-3);
        if n % 60 == 0 {
            // Right after a GOP close: at most one GOP more than the window.
            assert!(
                st.seconds_filled <= S as f32 + 1.0 + fd + 1e-3,
                "n {n}: {}",
                st.seconds_filled
            );
        }
    }
    let s = r.snapshot(S, f.end()).unwrap();
    check_snapshot(&s);
    let len = (s.end_pts - s.start_pts) as f64 / HNS_PER_SEC as f64;
    assert!(len >= S as f64 && len <= S as f64 + 1.0, "{len}");
    check_bytes(&r);
}

#[test]
fn size_eviction() {
    let gop_bytes = {
        let probe = ring(60, u64::MAX);
        Feeder::new(60, 2000, false).run(&probe, 60);
        probe.stats().bytes
    };
    let max = gop_bytes * 7 / 2;
    let r2 = ReplayRing::new(
        RingConfig {
            seconds: 60,
            max_bytes: max,
        },
        FPS,
    );
    let mut f = Feeder::new(60, 2000, false);
    for n in 0..(20 * 60) {
        f.step(&r2);
        if n % 60 == 0 {
            let g = r2.lock();
            assert!(g.bytes <= max || g.gops.len() == 1);
        }
    }
    let st = r2.stats();
    assert!(st.evicted_for_size > 0);
    assert!(st.seconds_filled < 5.0);
    assert_eq!(st.max_bytes, max);
    check_bytes(&r2);
    check_snapshot(&r2.snapshot(60, f.end()).unwrap());
}

#[test]
fn newest_closed_gop_survives_tiny_limit() {
    let r = ring(60, 1000);
    let mut f = Feeder::new(60, 2000, false);
    f.run(&r, 61);
    assert_eq!(r.lock().gops.len(), 1);
    assert_eq!(r.stats().evicted_for_size, 0);
    f.run(&r, 60);
    assert_eq!(r.lock().gops.len(), 1);
    assert_eq!(r.stats().evicted_for_size, 1);
    let s = r.snapshot(60, f.end()).unwrap();
    check_snapshot(&s);
    assert_eq!(s.gops.len(), 2);
    assert_eq!(s.gops[0].start_pts(), fpts(60));
    check_bytes(&r);
}

#[test]
fn audio_follows_oldest_gop() {
    const S: u32 = 5;
    let r = ring(S, u64::MAX);
    let mut f = Feeder::new(60, 200, true);
    for n in 0..(60 * 60) {
        f.step(&r);
        let g = r.lock();
        let floor = g.oldest_gop_start().unwrap() - HNS_PER_SEC;
        for t in &g.tracks {
            if let Some(front) = t.chunks.front() {
                assert!(chunk_end(front) >= floor);
                if n > (S as i64 + 5) * 60 {
                    assert!(chunk_start(front) <= floor, "n {n}");
                }
            }
            assert!(t.chunks.len() <= S as usize + 4, "{}", t.chunks.len());
        }
    }
    check_bytes(&r);
}

#[test]
fn audio_before_first_keyframe_is_bounded() {
    const S: u32 = 5;
    let r = ring(S, u64::MAX);
    for i in 0..(60 * 47) {
        for t in TrackId::ALL {
            r.push_audio(t, apts(i), &[1; AUDIO_FRAME]);
        }
    }
    let g = r.lock();
    for t in &g.tracks {
        let span = chunk_end(&t.open) - chunk_start(t.chunks.front().unwrap());
        assert!(span <= (S as i64 + 3) * HNS_PER_SEC, "{span}");
        assert!(span >= (S as i64 + 2) * HNS_PER_SEC, "{span}");
    }
    assert_eq!(g.bytes, g.stored_bytes());
    assert!(g.bytes < 3 * (S as u64 + 4) * 48 * AUDIO_FRAME as u64);
}

#[test]
fn audio_dropped_without_params() {
    let r = ReplayRing::new(
        RingConfig {
            seconds: 10,
            max_bytes: u64::MAX,
        },
        FPS,
    );
    r.push_audio(TrackId::Mic, 0, &[1; 10]);
    assert_eq!(r.stats().bytes, 0);
    r.set_audio_params(TrackId::Mic, aparams());
    r.push_audio(TrackId::Mic, 0, &[1; 10]);
    r.push_audio(TrackId::Mic, 0, &[1; 10]); // same pts: dropped
    r.push_audio(TrackId::Mic, 5, &[]); // empty: dropped
    assert_eq!(r.stats().bytes, 10);
    assert_eq!(r.stats().audio_end_pts, [0, 0, AAC_FRAME_DURATION]);
    // Same params again: nothing changes. Different params: the track is dropped.
    r.set_audio_params(TrackId::Mic, aparams());
    assert_eq!(r.stats().bytes, 10);
    let mut other = aparams();
    other.bitrate_bps = 96_000;
    r.set_audio_params(TrackId::Mic, other);
    assert_eq!(r.stats().bytes, 0);
    check_bytes(&r);

    // A snapshot gives a track without parameters the defaults and no chunks.
    r.push_video(0, true, &idr_au(100, 1));
    let s = r.snapshot(10, 1).unwrap();
    assert_eq!(s.audio[0].params, default_audio_params());
    assert!(s.audio[0].chunks.is_empty());
}

#[test]
fn bytes_invariant_random() {
    let mut rng = XorShift(0x9e37_79b9_7f4a_7c15);
    let r = ring(4, 2_000_000);
    let p_frames: Vec<Vec<u8>> = (0..8).map(|i| p_au(100 + i * 997, i as u8)).collect();
    let idrs: Vec<Vec<u8>> = (0..4).map(|i| idr_au(5000 + i * 3001, i as u8)).collect();
    let mut vpts: Hns = 0;
    let mut apts_: [Hns; 3] = [0; 3];
    for step in 0..40_000 {
        match rng.below(100) {
            0..=44 => {
                vpts += 166_666 + rng.below(3) as Hns - 1;
                let au = if rng.below(50) == 0 {
                    &idrs[rng.below(4) as usize]
                } else {
                    &p_frames[rng.below(8) as usize]
                };
                r.push_video(vpts, rng.below(2) == 0, au);
            }
            45..=46 => {
                // Out of order or duplicate.
                r.push_video(vpts - rng.below(300_000) as Hns, false, &p_frames[0]);
            }
            47..=90 => {
                let t = rng.below(3) as usize;
                apts_[t] += AAC_FRAME_DURATION;
                let len = 1 + rng.below(700) as usize;
                r.push_audio(TrackId::ALL[t], apts_[t], &vec![0x55; len]);
            }
            91..=94 => {
                if let Some(s) = r.snapshot(1 + rng.below(10) as u32, vpts + 1) {
                    check_snapshot(&s);
                }
            }
            95 => {
                let mut p = aparams();
                p.bitrate_bps = 64_000 * (1 + rng.below(2) as u32);
                r.set_audio_params(TrackId::ALL[rng.below(3) as usize], p);
            }
            96 if rng.below(20) == 0 => {
                r.clear();
                assert_eq!(r.stats().bytes, 0);
            }
            97 => {
                let sps = if rng.below(2) == 0 {
                    (SPS_720_HIGH, PPS_720_HIGH)
                } else {
                    (SPS_1080_HIGH, PPS_1080_HIGH)
                };
                vpts += 166_666;
                r.push_video(vpts, true, &idr_au_with(sps.0, sps.1, 3000, 9));
            }
            _ => {
                let _ = r.stats();
            }
        }
        let g = r.lock();
        assert_eq!(g.bytes, g.stored_bytes(), "step {step}");
    }
}

#[test]
fn sps_change_clears() {
    let r = ring(30, u64::MAX);
    let mut f = Feeder::new(60, 300, true);
    f.run(&r, 180);
    assert_eq!(r.stats().gops, 3);
    let au = idr_au_with(SPS_720_HIGH, PPS_720_HIGH, 1000, 4);
    let pts = f.end();
    r.push_video(pts, true, &au);
    let st = r.stats();
    assert_eq!(st.gops, 1);
    assert_eq!(st.audio_end_pts, [0; 3]);
    let s = r.snapshot(30, pts + 1).unwrap();
    assert_eq!((s.video.width, s.video.height), (1280, 720));
    assert_eq!(s.gops.len(), 1);
    assert_eq!(st.bytes, s.gops[0].data.len() as u64);
    // Audio parameters survive the clear.
    r.push_audio(TrackId::Game, pts, &[1; 10]);
    assert_eq!(r.stats().audio_end_pts[0], pts + AAC_FRAME_DURATION);
    check_bytes(&r);
}

#[test]
fn out_of_order_video_dropped() {
    let r = ring(30, u64::MAX);
    r.push_video(1000, true, &idr_au(100, 1));
    r.push_video(2000, false, &p_au(100, 1));
    r.push_video(1500, false, &p_au(100, 1)); // out of order: dropped, GOP broken
    r.push_video(2000, false, &p_au(100, 1)); // duplicate pts: dropped
    r.push_video(3000, false, &p_au(100, 1)); // waits for the next IDR
    r.push_video(4000, true, &idr_au(100, 1));
    r.push_video(5000, false, &p_au(100, 1));
    assert_eq!(r.dropped_out_of_order(), 2);
    assert_eq!(r.stats().dropped_before_key, 1);
    let s = r.snapshot(30, 6000).unwrap();
    check_snapshot(&s);
    let pts: Vec<Vec<Hns>> = s
        .gops
        .iter()
        .map(|g| g.samples.iter().map(|x| x.pts).collect())
        .collect();
    assert_eq!(pts, vec![vec![1000, 2000], vec![4000, 5000]]);
    check_bytes(&r);
}

#[test]
fn clear_keeps_config_and_counters() {
    let r = ring(30, u64::MAX);
    r.push_video(0, false, &p_au(10, 1));
    let mut f = Feeder::new(60, 300, true);
    f.run(&r, 100);
    r.clear();
    let st = r.stats();
    assert_eq!((st.bytes, st.gops, st.video_end_pts), (0, 0, 0));
    assert_eq!(st.audio_end_pts, [0; 3]);
    assert_eq!(st.dropped_before_key, 1);
    assert!(r.snapshot(30, f.end()).is_none());
    // Pts may restart after a clear; audio params are kept.
    r.push_video(0, true, &idr_au(100, 1));
    r.push_audio(TrackId::Comms, 0, &[1; 10]);
    let s = r.snapshot(30, 1).unwrap();
    assert_eq!(s.audio[1].chunks.len(), 1);
    assert_eq!(s.audio[1].params, aparams());
    check_bytes(&r);
}

#[test]
fn snapshot_start_gop() {
    let r = ring(60, u64::MAX);
    let mut f = Feeder::new(60, 300, true);
    f.run(&r, 1200); // 20 s, GOPs start on whole seconds
    let end = f.end();
    assert_eq!(end, 20 * HNS_PER_SEC);
    let s = r.snapshot(10, end).unwrap();
    check_snapshot(&s);
    assert_eq!(s.start_pts, 10 * HNS_PER_SEC);
    assert_eq!(s.gops.len(), 10);
    let s = r.snapshot(10, end - 1).unwrap();
    assert_eq!(s.start_pts, 9 * HNS_PER_SEC);
    // More than the buffer holds: the oldest GOP.
    let s = r.snapshot(60, end).unwrap();
    assert_eq!(s.start_pts, 0);
    assert_eq!(s.gops.len(), 20);
    // The open GOP as the start.
    f.run(&r, 30);
    let s = r.snapshot(0, f.end()).unwrap();
    assert_eq!(s.start_pts, 20 * HNS_PER_SEC);
    assert_eq!(s.gops.len(), 1);
    assert_eq!(s.gops[0].samples.len(), 30);
}

#[test]
fn snapshot_shares_closed_gops() {
    let r = ring(60, u64::MAX);
    let mut f = Feeder::new(60, 300, true);
    f.run(&r, 330);
    let a = r.snapshot(60, f.end()).unwrap();
    let b = r.snapshot(60, f.end()).unwrap();
    assert_eq!(a.gops.len(), 6);
    {
        let g = r.lock();
        for i in 0..5 {
            assert!(Arc::ptr_eq(&a.gops[i], &g.gops[i]));
            assert!(Arc::ptr_eq(&a.gops[i], &b.gops[i]));
        }
        for t in 0..3 {
            let closed = g.tracks[t].chunks.len();
            for i in 0..closed {
                assert!(Arc::ptr_eq(&a.audio[t].chunks[i], &g.tracks[t].chunks[i]));
            }
            // The open chunk is a copy.
            assert_eq!(a.audio[t].chunks.len(), closed + 1);
        }
    }
    // The open GOP is a copy with exactly its data.
    assert!(!Arc::ptr_eq(&a.gops[5], &b.gops[5]));
    assert_eq!(a.gops[5].samples.len(), 30);
    assert_eq!(a.gops[5].data, b.gops[5].data);
}

#[test]
fn snapshot_open_and_future_gops() {
    let r = ring(60, u64::MAX);
    let mut f = Feeder::new(60, 300, false);
    f.run(&r, 150); // GOPs at 0 s, 1 s and an open one at 2 s with 30 frames
    let s = r.snapshot(1, fpts(150)).unwrap();
    assert_eq!(s.gops.len(), 2);
    assert_eq!(s.start_pts, HNS_PER_SEC);
    assert_eq!(s.gops[1].samples.len(), 30);
    // A GOP starting exactly at end_pts is left out; samples after end_pts in the last GOP
    // are left in.
    let s = r.snapshot(1, fpts(120)).unwrap();
    assert_eq!(s.gops.len(), 1);
    assert_eq!(s.start_pts, HNS_PER_SEC);
    let s = r.snapshot(1, fpts(60) + 1).unwrap();
    assert_eq!(s.gops.len(), 2);
    assert_eq!(s.start_pts, 0);
    assert_eq!(s.gops[1].samples.len(), 60);
    assert_eq!(s.end_pts, fpts(60) + 1);
    check_snapshot(&s);
}

#[test]
fn snapshot_audio_range() {
    let r = ring(60, u64::MAX);
    let mut f = Feeder::new(60, 300, true);
    f.run(&r, 20 * 60 + 25);
    for (seconds, end) in [
        (5, 12 * HNS_PER_SEC),
        (5, f.end()),
        (3, 7 * HNS_PER_SEC + 12345),
        (60, f.end()),
    ] {
        let s = r.snapshot(seconds, end).unwrap();
        check_snapshot(&s);
        let from = s.start_pts - HNS_PER_SEC;
        let g = r.lock();
        for t in 0..3 {
            let chunks = &s.audio[t].chunks;
            assert!(!chunks.is_empty());
            for c in chunks.iter() {
                assert!(chunk_end(c) > from && chunk_start(c) < end);
            }
            // Coverage: from start_pts - 1 s (or the oldest audio) to end_pts.
            let first = chunk_start(&chunks[0]);
            let oldest = chunk_start(g.tracks[t].chunks.front().unwrap());
            assert!(first <= from.max(oldest), "track {t}");
            assert!(chunk_end(chunks.last().unwrap()) >= end.min(f.end()) - AAC_FRAME_DURATION);
            // Nothing that qualifies was left out.
            let all = g.tracks[t]
                .chunks
                .iter()
                .filter(|c| chunk_end(c) > from && chunk_start(c) < end)
                .count();
            let open = usize::from(
                chunk_end(&g.tracks[t].open) > from && chunk_start(&g.tracks[t].open) < end,
            );
            assert_eq!(chunks.len(), all + open);
        }
    }
}

#[test]
fn snapshot_none_cases() {
    let r = ring(30, u64::MAX);
    assert!(r.snapshot(30, HNS_PER_SEC).is_none());
    for i in 0..100 {
        r.push_audio(TrackId::Game, apts(i), &[1; 10]);
    }
    assert!(r.snapshot(30, 100 * HNS_PER_SEC).is_none());
    r.push_video(HNS_PER_SEC, true, &idr_au(100, 1));
    assert!(r.snapshot(30, HNS_PER_SEC).is_none());
    assert!(r.snapshot(30, 0).is_none());
    assert!(r.snapshot(30, HNS_PER_SEC + 1).is_some());
}

#[test]
fn snapshot_survives_eviction() {
    let r = ring(3, 5_000_000);
    let mut f = Feeder::new(60, 1000, true);
    f.run(&r, 5 * 60 + 10);
    let s = r.snapshot(3, f.end()).unwrap();
    check_snapshot(&s);
    let sum = checksum(&s);
    let copy = s.clone();
    f.run(&r, 30 * 60);
    {
        let g = r.lock();
        for gop in &s.gops {
            assert!(!g.gops.iter().any(|x| Arc::ptr_eq(x, gop)));
        }
    }
    check_snapshot(&s);
    assert_eq!(checksum(&s), sum);
    assert_eq!(checksum(&copy), sum);
    check_bytes(&r);
}

#[test]
fn concurrent_push_and_snapshot() {
    let r = Arc::new(ring(4, 40_000_000));
    let stop = Arc::new(AtomicBool::new(false));
    let start = Instant::now();
    let video = {
        let r = r.clone();
        let stop = stop.clone();
        std::thread::spawn(move || {
            let mut f = Feeder::new(60, 3000, false);
            while !stop.load(Ordering::Relaxed) {
                f.step(&r);
                if f.n % 4 == 0 {
                    std::thread::yield_now();
                }
            }
            f.n
        })
    };
    let audio = {
        let r = r.clone();
        let stop = stop.clone();
        std::thread::spawn(move || {
            let mut i = 0i64;
            while !stop.load(Ordering::Relaxed) {
                for t in TrackId::ALL {
                    r.push_audio(t, apts(i), &[7; AUDIO_FRAME]);
                }
                i += 1;
                if i % 4 == 0 {
                    std::thread::yield_now();
                }
            }
        })
    };
    let mut snaps = 0;
    while start.elapsed() < Duration::from_secs(2) {
        let st = r.stats();
        if st.video_end_pts > 0
            && let Some(s) = r.snapshot(1 + (snaps % 5), st.video_end_pts)
        {
            check_snapshot(&s);
            snaps += 1;
        }
    }
    stop.store(true, Ordering::Relaxed);
    let frames = video.join().unwrap();
    audio.join().unwrap();
    assert!(snaps > 10, "{snaps} snapshots");
    assert!(frames > 600, "{frames} frames");
    check_bytes(&r);
}
