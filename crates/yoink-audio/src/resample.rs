// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Streaming stereo resampler with 4-point, third-order Hermite interpolation (D-12).
//!
//! The input is a continuous stream of interleaved stereo `f32` frames delivered in packets of any
//! length. The resampler keeps the last three input frames and the fractional read position across
//! packets, so packet boundaries are invisible in the output. Because Hermite interpolation looks
//! two frames ahead, the last two frames of every packet are held back and come out at the start
//! of the next call (a constant delay of two frames, 42 us, also at ratio 1).

/// Resampler state. `ratio` is input frames consumed per output frame: `1.0005` shortens the
/// stream by 0.05 %, `0.9995` lengthens it.
#[derive(Clone, Debug)]
pub struct Resampler {
    /// The three input frames before the current packet: `s[-3]`, `s[-2]`, `s[-1]`.
    hist: [[f32; 2]; 3],
    /// Read position of the next output frame, relative to the first frame of the next packet.
    /// Always in `[-2, 0]` between calls (exactly 0 only before the first packet).
    pos: f64,
    ratio: f64,
}

impl Default for Resampler {
    fn default() -> Self {
        Self::new()
    }
}

impl Resampler {
    /// A resampler at ratio 1 that starts with the first frame of the next packet.
    pub fn new() -> Self {
        Self {
            hist: [[0.0; 2]; 3],
            pos: 0.0,
            ratio: 1.0,
        }
    }

    /// Forgets the history: the next packet's first frame is the next output frame.
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// Current ratio.
    pub fn ratio(&self) -> f64 {
        self.ratio
    }

    /// Changes the ratio for following output. Returning to exactly 1 rounds the read position to
    /// a whole frame (a sub-sample step, under 11 us), so the plain-copy path is used again.
    pub fn set_ratio(&mut self, ratio: f64) {
        self.ratio = ratio;
        if ratio == 1.0 {
            self.pos = self.pos.round();
        }
    }

    /// Position of the next output frame relative to the first frame of the next packet, in input
    /// frames (between -2 and 0). The next packet's first frame comes out `-held()` frames after
    /// the next output frame.
    pub fn held(&self) -> f64 {
        self.pos
    }

    /// Upper bound of the number of output frames for an input of `frames` frames.
    pub fn max_output(&self, frames: usize) -> usize {
        ((frames as f64 + 3.0) / self.ratio.min(1.0)) as usize + 2
    }

    /// Resamples `input` (interleaved stereo, `input.len() / 2` frames) into `out`, which must hold
    /// at least [`max_output`](Self::max_output) frames (`2 *` that many values). Returns the
    /// number of output frames written.
    pub fn process(&mut self, input: &[f32], out: &mut [f32]) -> usize {
        let n = (input.len() / 2) as isize;
        let hist = self.hist;
        let s = |k: isize| -> [f32; 2] {
            if k < 0 {
                hist[(k + 3) as usize]
            } else {
                let i = 2 * k as usize;
                [input[i], input[i + 1]]
            }
        };
        let mut written = 0usize;
        let cap = out.len() / 2;
        if self.ratio == 1.0 && self.pos.fract() == 0.0 {
            // Plain copy: output frame = s[pos], up to s[n - 3] (two frames held back).
            let mut k = self.pos as isize;
            let limit = n - 2;
            while k < 0 && k < limit && written < cap {
                let f = hist[(k + 3) as usize];
                out[2 * written] = f[0];
                out[2 * written + 1] = f[1];
                written += 1;
                k += 1;
            }
            if k >= 0 && k < limit && written < cap {
                let count = ((limit - k) as usize).min(cap - written);
                let src_start = 2 * k as usize;
                let dst_start = 2 * written;
                out[dst_start..dst_start + 2 * count]
                    .copy_from_slice(&input[src_start..src_start + 2 * count]);
                written += count;
                k += count as isize;
            }
            self.pos = k as f64;
        } else {
            let mut pos = self.pos;
            let limit = n - 2;
            // Prefix: frames whose 4-point stencil touches `hist` (`pos < 1.0`, at most 3 frames).
            while pos < 1.0 && written < cap {
                let i = pos.floor() as isize;
                if i >= limit {
                    break;
                }
                let t = (pos - i as f64) as f32;
                let (xm1, x0, x1, x2) = (s(i - 1), s(i), s(i + 1), s(i + 2));
                out[2 * written] = hermite(xm1[0], x0[0], x1[0], x2[0], t);
                out[2 * written + 1] = hermite(xm1[1], x0[1], x1[1], x2[1], t);
                written += 1;
                pos += self.ratio;
            }
            // Main loop: `pos >= 1.0`, so `pos as usize` is exact floor without CRT `floor()` and
            // all four stencil frames lie directly in `input`.
            let limit_u = limit.max(0) as usize;
            let ratio = self.ratio;
            while written < cap {
                let i = pos as usize;
                if i >= limit_u {
                    break;
                }
                let t = (pos - i as f64) as f32;
                let w = &input[2 * (i - 1)..2 * (i + 3)];
                out[2 * written] = hermite(w[0], w[2], w[4], w[6], t);
                out[2 * written + 1] = hermite(w[1], w[3], w[5], w[7], t);
                written += 1;
                pos += ratio;
            }
            self.pos = pos;
        }
        // New history: the last three frames of hist ++ input.
        let mut h = [[0.0f32; 2]; 3];
        for (j, slot) in h.iter_mut().enumerate() {
            *slot = s(n - 3 + j as isize);
        }
        self.hist = h;
        self.pos -= n as f64;
        written
    }
}

/// Third-order Hermite (Catmull-Rom) interpolation between `x0` and `x1` at `t` in `[0, 1)`.
#[inline]
fn hermite(xm1: f32, x0: f32, x1: f32, x2: f32, t: f32) -> f32 {
    let c1 = 0.5 * (x1 - xm1);
    let c2 = xm1 - 2.5 * x0 + 2.0 * x1 - 0.5 * x2;
    let c3 = 0.5 * (x2 - xm1) + 1.5 * (x0 - x1);
    ((c3 * t + c2) * t + c1) * t + x0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(frames: usize, freq: f64, amp: f64) -> Vec<f32> {
        let mut v = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let x = (amp * (2.0 * std::f64::consts::PI * freq * i as f64 / 48_000.0).sin()) as f32;
            v.push(x);
            v.push(x);
        }
        v
    }

    /// Runs `input` through the resampler in packets of varying size.
    fn run(r: &mut Resampler, input: &[f32]) -> Vec<f32> {
        let sizes = [480usize, 441, 1, 2, 3, 960, 17, 512];
        let mut out = Vec::new();
        let mut buf = vec![0.0f32; 2 * r.max_output(2000)];
        let mut at = 0;
        let mut k = 0;
        while at < input.len() / 2 {
            let len = sizes[k % sizes.len()].min(input.len() / 2 - at);
            k += 1;
            let w = r.process(&input[2 * at..2 * (at + len)], &mut buf);
            out.extend_from_slice(&buf[..2 * w]);
            at += len;
        }
        out
    }

    #[test]
    fn ratio_one_is_exact_copy_with_two_frame_delay() {
        let input: Vec<f32> = (0..2000).flat_map(|i| [i as f32, -(i as f32)]).collect();
        let mut r = Resampler::new();
        let out = run(&mut r, &input);
        assert_eq!(out.len(), input.len() - 4);
        assert_eq!(&out[..], &input[..out.len()]);
        assert_eq!(r.held(), -2.0);
    }

    fn rms_db(x: &[f32]) -> f64 {
        let s: f64 = x.iter().step_by(2).map(|&v| (v as f64) * (v as f64)).sum();
        10.0 * (s / (x.len() / 2) as f64).log10()
    }

    #[test]
    fn sine_through_both_ratios_keeps_level_and_is_smooth() {
        let amp = 0.5;
        let input = sine(48_000 * 2, 1000.0, amp);
        let ref_db = rms_db(&input[2 * 1000..]);
        for ratio in [1.0005, 0.9995] {
            let mut r = Resampler::new();
            r.set_ratio(ratio);
            let out = run(&mut r, &input);
            let frames = out.len() / 2;
            let expected = (input.len() / 2) as f64 / ratio;
            assert!(
                (frames as f64 - expected).abs() < 4.0,
                "{frames} vs {expected}"
            );
            let db = rms_db(&out[2 * 1000..2 * (frames - 1000)]);
            assert!((db - ref_db).abs() < 0.1, "ratio {ratio}: {db} vs {ref_db}");
            // No discontinuities: the largest step between neighbors stays at the sine's
            // maximum slope (2 pi f A / fs), with a small margin, everywhere, including at packet
            // boundaries.
            let max_step = 2.0 * std::f64::consts::PI * 1000.0 * amp / 48_000.0 * ratio;
            let worst = out
                .as_chunks::<2>()
                .0
                .iter()
                .collect::<Vec<_>>()
                .windows(2)
                .skip(4)
                .map(|w| (w[1][0] - w[0][0]).abs() as f64)
                .fold(0.0, f64::max);
            assert!(
                worst < max_step * 1.01,
                "ratio {ratio}: step {worst} > {max_step}"
            );
            // And the output really is a sine at the shifted frequency: compare with the ideal
            // resampled signal (allowing for the two-frame delay).
            let mut err = 0.0f64;
            for (j, f) in out
                .as_chunks::<2>()
                .0
                .iter()
                .enumerate()
                .skip(10)
                .take(frames - 20)
            {
                let t = j as f64 * ratio;
                let ideal = amp * (2.0 * std::f64::consts::PI * 1000.0 * t / 48_000.0).sin();
                err = err.max((f[0] as f64 - ideal).abs());
            }
            assert!(err < 1e-3, "ratio {ratio}: max error {err}");
        }
    }

    #[test]
    fn switching_back_to_one_snaps_and_copies() {
        let input = sine(10_000, 440.0, 0.3);
        let mut r = Resampler::new();
        r.set_ratio(1.0005);
        let mut buf = vec![0.0; 2 * r.max_output(5000)];
        r.process(&input[..2 * 5000], &mut buf);
        r.set_ratio(1.0);
        assert_eq!(r.held().fract(), 0.0);
        assert!((-2.0..=-1.0).contains(&r.held()));
        let w = r.process(&input[2 * 5000..], &mut buf);
        assert!(w >= 4997);
    }
}
