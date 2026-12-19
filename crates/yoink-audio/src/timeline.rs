// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The per-track timeline mixer (architecture 8.4).
//!
//! A [`Timeline`] is a 2-second ring of stereo `f32` frames addressed by absolute sample index on
//! the shared clock (sample `i` is at `sample_pts(i)`). Feeds *add* into it, so feeds of one track
//! mix by summation. Every tick the track emits all complete 1024-frame blocks that end at or
//! before `now - LAG`, through a soft knee to `i16`, and clears them; regions nothing wrote to come
//! out as silence.
//!
//! A [`FeedClock`] places one feed's packets: contiguously while the packet's timestamp stays
//! within [`SLACK`] of where the previous packet ended, with an exponential moving average of the
//! error driving a 0.05 % resample when the feed's clock drifts (D-12), and as a gap or an overlap
//! otherwise.
//!
//! Nothing here allocates after construction.

use crate::resample::Resampler;

/// Frames per emitted block (one AAC frame).
pub const BLOCK: i64 = 1024;
/// Contiguity tolerance: 480 frames (10 ms).
pub const SLACK: i64 = 480;
/// Emission lag behind "now": 4800 frames (100 ms).
pub const LAG: i64 = 4800;
/// Ring length: 94 blocks = 96 256 frames (2.005 s). A whole number of blocks, so a block never
/// wraps around the end of the ring.
pub const CAPACITY: i64 = 94 * BLOCK;
/// Smoothed error above which resampling starts: 96 frames (2 ms).
pub const DRIFT_START: f64 = 96.0;
/// Smoothed error below which resampling stops: 24 frames (0.5 ms).
pub const DRIFT_STOP: f64 = 24.0;
/// Resampling ratio offset while correcting (0.05 %).
pub const DRIFT_RATIO: f64 = 0.0005;
/// Time constant of the drift estimator, in frames (2 s).
pub const DRIFT_TAU: f64 = 96_000.0;
/// The soft knee: linear below this magnitude (-1 dBFS).
pub const KNEE: f32 = 0.891;

/// Largest packet the feed path handles in one piece; longer packets are processed in parts.
pub const MAX_PACKET_FRAMES: usize = 48_000;

/// Counters a track accumulates between stats publications.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counters {
    /// Packets placed after a gap.
    pub gaps: u64,
    /// Packets whose start was trimmed as an overlap.
    pub overlaps: u64,
    /// Packets (partly) dropped because their region was already emitted.
    pub late: u64,
    /// Packets placed with the fallback time because the device stamp was not trusted.
    pub untrusted: u64,
    /// Packets (partly) dropped because they lay more than the ring length ahead.
    pub early: u64,
}

/// `x` through the soft knee: identity for `|x| <= KNEE`, above it
/// `KNEE + (1 - KNEE) * tanh((|x| - KNEE) / (1 - KNEE))`, which has slope 1 at the knee, is
/// monotonic and stays below 1.
#[inline]
pub fn soft_knee(x: f32) -> f32 {
    let a = x.abs();
    if a <= KNEE {
        x
    } else {
        let y = KNEE + (1.0 - KNEE) * ((a - KNEE) / (1.0 - KNEE)).tanh();
        // tanh in f32 rounds to exactly 1.0 for large arguments; keep the result strictly inside
        // full scale either way (32767 after scaling).
        y.min(1.0).copysign(x)
    }
}

/// `x` (already through the knee, so within [-1, 1]) to `i16`, rounded half away from zero.
///
/// Uses branchless arithmetic rather than `f32::round()` so baseline x86_64 builds (SSE2 without
/// `roundss`) vectorize the block-conversion loop instead of calling CRT `roundf` per sample.
#[inline]
pub fn to_i16(x: f32) -> i16 {
    let scaled = (x * 32767.0).clamp(-32767.0, 32767.0);
    (scaled + 0.5_f32.copysign(scaled)) as i16
}

static ZERO_BLOCK: [i16; 2 * BLOCK as usize] = [0; 2 * BLOCK as usize];
/// Number of blocks in the ring (`CAPACITY / BLOCK = 94`, fits in a `u128` bitmask).
const BLOCK_COUNT: usize = (CAPACITY / BLOCK) as usize;
const _: () = assert!(BLOCK_COUNT <= 128);

/// One track's ring of stereo frames.
pub struct Timeline {
    /// Interleaved stereo, `2 * CAPACITY` values; frame `i` lives at `i.rem_euclid(CAPACITY)`.
    ring: Vec<f32>,
    /// Bit `b` is set if any feed has written into ring block `b` since it was last emitted.
    /// Untouched blocks are emitted straight from [`ZERO_BLOCK`] without scanning `ring`.
    dirty: u128,
    /// Next sample index to emit. Always a multiple of [`BLOCK`]. Everything before it has been
    /// emitted and cleared; writes are accepted in `[emitted, emitted + CAPACITY)`.
    emitted: i64,
    /// Conversion buffer for one block.
    out: Vec<i16>,
    /// Linear gain applied before the knee.
    gain: f32,
}

impl Timeline {
    /// A silent timeline whose first block starts at `start`, rounded down to a block boundary.
    pub fn new(start: i64) -> Self {
        Self {
            ring: vec![0.0; 2 * CAPACITY as usize],
            dirty: 0,
            emitted: start.div_euclid(BLOCK) * BLOCK,
            out: vec![0; 2 * BLOCK as usize],
            gain: 1.0,
        }
    }

    /// Next sample index to be emitted (a block boundary).
    pub fn emitted(&self) -> i64 {
        self.emitted
    }

    /// Sets the linear gain applied before the knee at emission.
    pub fn set_gain(&mut self, gain: f32) {
        self.gain = gain;
    }

    /// End (exclusive) of the blocks due at `now_index`: the last block boundary at or before
    /// `now_index - LAG`.
    pub fn due_end(now_index: i64) -> i64 {
        (now_index - LAG).div_euclid(BLOCK) * BLOCK
    }

    /// Adds `frames` (interleaved stereo) starting at sample index `start`. The part before
    /// `emitted` is dropped (late), the part at or beyond `emitted + CAPACITY` too (early).
    /// Returns `(late_frames, early_frames)`.
    pub fn add(&mut self, start: i64, frames: &[f32]) -> (usize, usize) {
        let n = (frames.len() / 2) as i64;
        let end = start + n;
        let lo = start.max(self.emitted);
        let hi = end.min(self.emitted + CAPACITY);
        let late = (lo - start).clamp(0, n) as usize;
        let early = (end - hi).clamp(0, n) as usize;
        if lo < hi {
            let mut i = lo;
            while i < hi {
                let slot = i.rem_euclid(CAPACITY);
                let run = (hi - i).min(CAPACITY - slot);
                let first_block = (slot / BLOCK) as usize;
                let last_block = ((slot + run - 1) / BLOCK) as usize;
                let span = last_block - first_block + 1;
                let mask = if span >= 128 {
                    u128::MAX
                } else {
                    ((1u128 << span) - 1) << first_block
                };
                self.dirty |= mask;
                let dst = &mut self.ring[2 * slot as usize..2 * (slot + run) as usize];
                let src = &frames[2 * (i - start) as usize..2 * (i - start + run) as usize];
                for (d, s) in dst.iter_mut().zip(src) {
                    *d += *s;
                }
                i += run;
            }
        }
        (late, early)
    }

    /// Emits every complete block that ends at or before `end` (rounded down to a block
    /// boundary), calling `sink(first_sample_index, pcm)` for each, and folds the per-channel peak
    /// of the emitted samples (after gain and knee) into `peak`. Returns the number of blocks.
    ///
    /// Blocks that start at or beyond `emitted + CAPACITY` (as of the call) cannot hold any data,
    /// because writes never reach that far; they are passed to the sink as a shared zero block
    /// without touching the ring. A stall of any length is therefore caught up in one call, with
    /// at most one ring pass (2 s of audio) of real work plus one sink call per silent block.
    pub fn emit_until(
        &mut self,
        end: i64,
        peak: &mut [f32; 2],
        sink: &mut dyn FnMut(i64, &[i16]),
    ) -> u64 {
        let end = end.div_euclid(BLOCK) * BLOCK;
        let ring_end = self.emitted + CAPACITY;
        let mut blocks = 0;
        while self.emitted + BLOCK <= end {
            let start = self.emitted;
            if start >= ring_end {
                sink(start, &ZERO_BLOCK);
            } else {
                // Block-aligned and CAPACITY is a whole number of blocks: no wrap inside a block.
                let slot = start.rem_euclid(CAPACITY) as usize;
                let bit = 1u128 << (slot / BLOCK as usize);
                if self.dirty & bit == 0 {
                    sink(start, &ZERO_BLOCK);
                } else {
                    self.dirty &= !bit;
                    let src = &mut self.ring[2 * slot..2 * (slot + BLOCK as usize)];
                    let gain = self.gain;
                    let mut p0 = peak[0];
                    let mut p1 = peak[1];
                    // Fast scan: if every scaled sample stays inside the linear region (|y| <= KNEE),
                    // convert in a tight SIMD-friendly loop without calling `tanh`.
                    let mut peak_raw = 0.0f32;
                    for &v in src.iter() {
                        let a = (v * gain).abs();
                        if a > peak_raw {
                            peak_raw = a;
                        }
                    }
                    let (src_pairs, _) = src.as_chunks_mut::<2>();
                    let (out_pairs, _) = self.out.as_chunks_mut::<2>();
                    if peak_raw <= KNEE {
                        for (pair_src, pair_out) in src_pairs.iter_mut().zip(out_pairs.iter_mut()) {
                            let y0 = pair_src[0] * gain;
                            let y1 = pair_src[1] * gain;
                            *pair_src = [0.0, 0.0];
                            p0 = p0.max(y0.abs());
                            p1 = p1.max(y1.abs());
                            *pair_out = [to_i16(y0), to_i16(y1)];
                        }
                    } else {
                        for (pair_src, pair_out) in src_pairs.iter_mut().zip(out_pairs.iter_mut()) {
                            let y0 = soft_knee(pair_src[0] * gain);
                            let y1 = soft_knee(pair_src[1] * gain);
                            *pair_src = [0.0, 0.0];
                            p0 = p0.max(y0.abs());
                            p1 = p1.max(y1.abs());
                            *pair_out = [to_i16(y0), to_i16(y1)];
                        }
                    }
                    peak[0] = p0;
                    peak[1] = p1;
                    sink(start, &self.out);
                }
            }
            self.emitted += BLOCK;
            blocks += 1;
        }
        blocks
    }
}

/// Placement state of one feed on its track's timeline.
#[derive(Clone, Debug)]
pub struct FeedClock {
    /// Timeline index of the next output frame; `None` before the first packet.
    out_index: Option<i64>,
    /// Exponential moving average of the placement error, in frames.
    ema: f64,
    resampler: Resampler,
    /// Whether drift correction may engage (always true in the engine; tests turn it off).
    correction: bool,
}

impl Default for FeedClock {
    fn default() -> Self {
        Self::new()
    }
}

impl FeedClock {
    /// A feed that has not delivered anything yet.
    pub fn new() -> Self {
        Self {
            out_index: None,
            ema: 0.0,
            resampler: Resampler::new(),
            correction: true,
        }
    }

    /// Enables or disables drift correction (for tests that show it matters).
    pub fn set_correction(&mut self, on: bool) {
        self.correction = on;
        if !on {
            self.resampler.set_ratio(1.0);
        }
    }

    /// Whether the feed is currently being resampled.
    pub fn resampling(&self) -> bool {
        self.resampler.ratio() != 1.0
    }

    /// The smoothed placement error in frames (positive: packets arrive later than expected).
    pub fn drift_estimate(&self) -> f64 {
        self.ema
    }

    /// Where the next packet's first frame is expected, if any packet came before.
    pub fn expected(&self) -> Option<i64> {
        self.out_index
            .map(|o| o - self.resampler.held().round() as i64)
    }

    /// Places one packet whose first frame's timestamp converts to sample index `q`. `data` is
    /// interleaved stereo. `scratch` must hold `2 * (MAX_PACKET_FRAMES + 64)` values.
    pub fn place(
        &mut self,
        q: i64,
        data: &[f32],
        timeline: &mut Timeline,
        scratch: &mut [f32],
        counters: &mut Counters,
    ) {
        let len = (data.len() / 2) as i64;
        if len == 0 {
            return;
        }
        let mut data = data;
        match self.expected() {
            None => self.restart(q),
            Some(expected) => {
                let err = q - expected;
                if err > SLACK {
                    counters.gaps += 1;
                    self.restart(q);
                } else if err < -SLACK {
                    counters.overlaps += 1;
                    let drop = (-err).min(len) as usize;
                    data = &data[2 * drop..];
                    self.ema = 0.0;
                    self.set_ratio(1.0);
                } else {
                    let alpha = (len as f64 / DRIFT_TAU).min(1.0);
                    self.ema += alpha * (err as f64 - self.ema);
                    if self.correction {
                        let mag = self.ema.abs();
                        if !self.resampling() && mag > DRIFT_START {
                            // Negative error: we are ahead of the stamps (the device delivers more
                            // than 48 000 frames per second), so consume input faster.
                            let r = if self.ema < 0.0 {
                                1.0 + DRIFT_RATIO
                            } else {
                                1.0 - DRIFT_RATIO
                            };
                            self.set_ratio(r);
                        } else if self.resampling() && mag < DRIFT_STOP {
                            self.set_ratio(1.0);
                        }
                    }
                }
            }
        }
        let mut late_any = false;
        let mut early_any = false;
        for part in data.chunks(2 * MAX_PACKET_FRAMES) {
            let w = self.resampler.process(part, scratch);
            let at = self.out_index.unwrap_or(q);
            let (late, early) = timeline.add(at, &scratch[..2 * w]);
            late_any |= late > 0;
            early_any |= early > 0;
            self.out_index = Some(at + w as i64);
        }
        if late_any {
            counters.late += 1;
        }
        if early_any {
            counters.early += 1;
        }
    }

    fn restart(&mut self, q: i64) {
        self.out_index = Some(q);
        self.ema = 0.0;
        self.resampler.reset();
    }

    fn set_ratio(&mut self, r: f64) {
        self.resampler.set_ratio(r);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch() -> Vec<f32> {
        vec![0.0; 2 * (MAX_PACKET_FRAMES + 64)]
    }

    fn constant(frames: usize, v: f32) -> Vec<f32> {
        vec![v; 2 * frames]
    }

    /// Collects emitted blocks as (start, samples).
    fn emit_all(tl: &mut Timeline, end: i64) -> Vec<(i64, Vec<i16>)> {
        let mut v = Vec::new();
        let mut peak = [0.0; 2];
        tl.emit_until(end, &mut peak, &mut |s, pcm| v.push((s, pcm.to_vec())));
        v
    }

    fn flatten(blocks: &[(i64, Vec<i16>)]) -> Vec<i16> {
        blocks.iter().flat_map(|(_, b)| b.iter().copied()).collect()
    }

    const V: f32 = 0.25;
    const VI: i16 = 8192; // round(0.25 * 32767)

    #[test]
    fn contiguous_packets_with_jitter_stay_contiguous() {
        let mut tl = Timeline::new(0);
        let mut fc = FeedClock::new();
        let mut c = Counters::default();
        let mut s = scratch();
        let jitter = [0i64, 37, -50, 400, -480, 12, 480, -3];
        for k in 0..100i64 {
            let q = 1000 + k * 480 + jitter[k as usize % jitter.len()];
            fc.place(q, &constant(480, V), &mut tl, &mut s, &mut c);
        }
        assert_eq!(c, Counters::default());
        let out = flatten(&emit_all(&mut tl, 1000 + 100 * 480 + 2000));
        // Exactly frames [1000, 1000 + 48000 - 2) hold the value (2 frames still held back).
        for (i, f) in out.as_chunks::<2>().0.iter().enumerate() {
            let i = i as i64;
            let want = if (1000..1000 + 48_000 - 2).contains(&i) {
                VI
            } else {
                0
            };
            assert_eq!(*f, [want, want], "frame {i}");
        }
    }

    #[test]
    fn gap_leaves_silence_and_is_counted() {
        let mut tl = Timeline::new(0);
        let mut fc = FeedClock::new();
        let mut c = Counters::default();
        let mut s = scratch();
        fc.place(0, &constant(480, V), &mut tl, &mut s, &mut c);
        fc.place(480 + 2000, &constant(480, V), &mut tl, &mut s, &mut c);
        assert_eq!(c.gaps, 1);
        let out = flatten(&emit_all(&mut tl, 4096));
        let f = |i: usize| out[2 * i];
        assert_eq!(f(0), VI);
        assert_eq!(f(477), VI);
        assert_eq!(f(478), 0); // held back by the resampler and lost on the restart
        assert_eq!(f(2479), 0);
        assert_eq!(f(2480), VI);
        assert_eq!(f(2480 + 477), VI);
        assert_eq!(f(2480 + 478), 0);
    }

    #[test]
    fn overlap_trims_the_start() {
        let mut tl = Timeline::new(0);
        let mut fc = FeedClock::new();
        let mut c = Counters::default();
        let mut s = scratch();
        fc.place(0, &constant(960, V), &mut tl, &mut s, &mut c);
        // Second packet claims to start 600 frames before the first ended; 2 marker frames show
        // where its data goes.
        let mut p = constant(960, 0.5);
        p[2 * 600] = -0.5;
        p[2 * 600 + 1] = -0.5;
        fc.place(960 - 600, &p, &mut tl, &mut s, &mut c);
        assert_eq!(c.overlaps, 1);
        assert_eq!(fc.expected(), Some(960 + 360));
        let out = flatten(&emit_all(&mut tl, 2048));
        assert_eq!(out[2 * 957], VI);
        assert_eq!(out[2 * 958], VI); // held frames of the first packet
        assert_eq!(out[2 * 959], VI);
        assert_eq!(out[2 * 960], to_i16(-0.5)); // marker lands right after the first packet
        assert_eq!(out[2 * 961], to_i16(0.5));
    }

    #[test]
    fn late_packet_is_dropped_and_counted() {
        let mut tl = Timeline::new(0);
        let mut peak = [0.0; 2];
        tl.emit_until(4096, &mut peak, &mut |_, _| {});
        assert_eq!(tl.emitted(), 4096);
        let mut fc = FeedClock::new();
        let mut c = Counters::default();
        let mut s = scratch();
        fc.place(4096 - 100, &constant(480, V), &mut tl, &mut s, &mut c);
        assert_eq!(c.late, 1);
        let out = flatten(&emit_all(&mut tl, 4096 + 1024));
        assert_eq!(out[0], VI); // the part after `emitted` survives
        assert_eq!(out[2 * 377], VI);
        assert_eq!(out[2 * 378], 0);
    }

    #[test]
    fn two_feeds_sum() {
        let mut tl = Timeline::new(0);
        let (mut a, mut b) = (FeedClock::new(), FeedClock::new());
        let mut c = Counters::default();
        let mut s = scratch();
        a.place(0, &constant(1024, 0.25), &mut tl, &mut s, &mut c);
        b.place(512, &constant(1024, 0.125), &mut tl, &mut s, &mut c);
        let out = flatten(&emit_all(&mut tl, 2048));
        assert_eq!(out[2 * 100], to_i16(0.25));
        assert_eq!(out[2 * 600], to_i16(0.375));
        assert_eq!(out[2 * 1100], to_i16(0.125));
    }

    #[test]
    fn emission_respects_lag_and_alignment() {
        let mut tl = Timeline::new(10_000); // rounds down to 9216
        assert_eq!(tl.emitted(), 9216);
        let now = 9216 + LAG + 3000;
        let blocks = emit_all(&mut tl, Timeline::due_end(now));
        let starts: Vec<i64> = blocks.iter().map(|b| b.0).collect();
        assert_eq!(starts, [9216, 10240]); // 11264 + 1024 > 9216 + 3000
        for (s, b) in &blocks {
            assert_eq!(s % BLOCK, 0);
            assert_eq!(b.len(), 2048);
        }
        assert!(tl.emitted() <= now - LAG);
        assert!(now - LAG - tl.emitted() < BLOCK);
        // Silence when nothing is written.
        assert!(blocks.iter().all(|(_, b)| b.iter().all(|&x| x == 0)));
        // Negative indices work too.
        let mut tl = Timeline::new(-1);
        assert_eq!(tl.emitted(), -1024);
        assert_eq!(emit_all(&mut tl, 0).len(), 1);
    }

    #[test]
    fn soft_knee_shape() {
        for i in 0..=891 {
            let x = i as f32 / 1000.0;
            assert_eq!(soft_knee(x), x);
            assert_eq!(soft_knee(-x), -x);
            // Exact below the knee after conversion too.
            assert_eq!(to_i16(soft_knee(x)), (x * 32767.0).round() as i16);
        }
        let mut prev = soft_knee(KNEE);
        for i in 1..20_000 {
            let x = KNEE + i as f32 * 0.001;
            let y = soft_knee(x);
            assert!(y >= prev, "not monotonic at {x}");
            assert!(y <= 1.0);
            assert_eq!(soft_knee(-x), -y);
            prev = y;
        }
        assert!(soft_knee(1.0) > 0.95 && soft_knee(1.0) < 1.0);
        assert_eq!(to_i16(soft_knee(1e9)), 32767);
        assert_eq!(to_i16(soft_knee(-1e9)), -32767);
        // Two full-scale feeds sum to +/-2.0: no wrap, close to full scale.
        for sign in [1.0f32, -1.0] {
            let mut tl = Timeline::new(0);
            let (mut a, mut b) = (FeedClock::new(), FeedClock::new());
            let mut c = Counters::default();
            let mut s = scratch();
            a.place(0, &constant(1100, sign), &mut tl, &mut s, &mut c);
            b.place(0, &constant(1100, sign), &mut tl, &mut s, &mut c);
            let out = flatten(&emit_all(&mut tl, 1024));
            assert!(out.iter().all(|&x| (x as f32 * sign) > 32000.0), "{sign}");
        }
    }

    #[test]
    fn gain_is_applied_before_the_knee_and_peaks_are_reported() {
        let mut tl = Timeline::new(0);
        tl.set_gain(2.0);
        tl.add(0, &constant(1024, 0.25));
        let mut peak = [0.0; 2];
        let mut first = 0;
        tl.emit_until(1024, &mut peak, &mut |_, pcm| first = pcm[0]);
        assert_eq!(first, to_i16(0.5));
        assert_eq!(peak, [0.5, 0.5]);
    }

    #[test]
    fn stall_catch_up_is_one_call_and_contiguous() {
        let mut tl = Timeline::new(0);
        tl.add(0, &constant(2048, V));
        // Data placed near the end of the ring's reach before the stall.
        tl.add(CAPACITY - 2048, &constant(1024, V));
        // A 60-second stall.
        let now = 60 * 48_000 + LAG;
        let mut starts = Vec::new();
        let mut nonzero = Vec::new();
        let mut peak = [0.0; 2];
        let t0 = std::time::Instant::now();
        let n = tl.emit_until(Timeline::due_end(now), &mut peak, &mut |s, pcm| {
            starts.push(s);
            if pcm.iter().any(|&x| x != 0) {
                nonzero.push(s);
            }
        });
        let took = t0.elapsed();
        assert_eq!(n as usize, starts.len());
        assert_eq!(tl.emitted(), Timeline::due_end(now));
        for w in starts.windows(2) {
            assert_eq!(w[1] - w[0], BLOCK);
        }
        assert_eq!(starts[0], 0);
        // The real data before the stall was still emitted.
        assert!(nonzero.contains(&0) && nonzero.contains(&1024));
        assert!(nonzero.iter().any(|&s| s >= CAPACITY - 3072));
        println!("60 s stall: {n} blocks caught up in {took:?}");
        // The ring is clean afterwards.
        let end = tl.emitted() + CAPACITY + 4096;
        let blocks = emit_all(&mut tl, end);
        assert!(blocks.iter().all(|(_, b)| b.iter().all(|&x| x == 0)));
    }

    #[test]
    fn writes_beyond_the_ring_are_dropped_as_early() {
        let mut tl = Timeline::new(0);
        let (late, early) = tl.add(CAPACITY - 10, &constant(30, V));
        assert_eq!((late, early), (0, 20));
        // Nothing wrapped onto the start.
        let out = flatten(&emit_all(&mut tl, 1024));
        assert!(out.iter().all(|&x| x == 0));
    }

    /// Simulates a feed whose clock runs `ppm` fast (positive) or slow for `secs` seconds:
    /// 480-frame packets whose stamps follow the real clock, with +/- 1 ms jitter. Returns the
    /// counters and the largest smoothed error seen after the first 30 s.
    fn simulate_drift(ppm: f64, secs: f64, correction: bool) -> (Counters, f64, f64) {
        let mut tl = Timeline::new(0);
        let mut fc = FeedClock::new();
        fc.set_correction(correction);
        let mut c = Counters::default();
        let mut s = scratch();
        let packet = 480usize;
        let data = constant(packet, 0.1);
        let device_rate = 48_000.0 * (1.0 + ppm * 1e-6);
        let packets = (secs * device_rate / packet as f64) as usize;
        let mut worst_after_settle = 0.0f64;
        let mut seed = 12345u64;
        let mut peak = [0.0; 2];
        for k in 0..packets {
            let t = k as f64 * packet as f64 / device_rate; // real seconds
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let jitter = ((seed >> 33) % 97) as i64 - 48;
            let q = (t * 48_000.0).round() as i64 + 4800 + jitter;
            fc.place(q, &data, &mut tl, &mut s, &mut c);
            if t > 30.0 {
                worst_after_settle = worst_after_settle.max(fc.drift_estimate().abs());
            }
            tl.emit_until(Timeline::due_end(q), &mut peak, &mut |_, _| {});
        }
        (c, worst_after_settle, fc.drift_estimate())
    }

    #[test]
    fn drift_is_corrected_without_gaps_or_overlaps() {
        for ppm in [200.0, -200.0] {
            let (c, worst, last) = simulate_drift(ppm, 300.0, true);
            println!("{ppm} ppm, corrected: {c:?}, worst |ema| {worst:.1}, last {last:.1}");
            assert_eq!(c.gaps, 0, "{ppm}");
            assert_eq!(c.overlaps, 0, "{ppm}");
            assert_eq!(c.late, 0, "{ppm}");
            // The estimator settles: it stays within a few ms of zero.
            assert!(worst < 200.0, "{ppm}: {worst}");
        }
    }

    #[test]
    fn drift_without_correction_breaks_continuity() {
        let (fast, _, _) = simulate_drift(200.0, 300.0, false);
        let (slow, _, _) = simulate_drift(-200.0, 300.0, false);
        println!("uncorrected: fast {fast:?}, slow {slow:?}");
        assert!(fast.overlaps > 0);
        assert!(slow.gaps > 0);
    }

    #[test]
    fn to_i16_matches_round_half_away_from_zero() {
        let cases = [
            0.0_f32,
            -0.0,
            1.0,
            -1.0,
            1.5,
            -1.5,
            0.5 / 32767.0,
            -0.5 / 32767.0,
            0.4999 / 32767.0,
            -0.4999 / 32767.0,
            1234.5 / 32767.0,
            -1234.5 / 32767.0,
            0.891,
            -0.891,
        ];
        for x in cases {
            let expected = (x * 32767.0).round().clamp(-32767.0, 32767.0) as i16;
            assert_eq!(to_i16(x), expected, "mismatch for {x}");
        }
    }
}
