// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! HDR to SDR tonemap: parameters, the CPU reference of the shader maths (architecture 7.3) and
//! the embedded HLSL.

/// HLSL of the HDR pass (fullscreen-triangle vertex shader and tonemap pixel shader).
pub(crate) const HLSL: &str = include_str!("tonemap.hlsl");

/// Fallback SDR white level when Windows does not report one.
pub const DEFAULT_SDR_WHITE_NITS: f32 = 203.0;
/// Fallback display peak when Windows does not report one.
pub const DEFAULT_PEAK_NITS: f32 = 1000.0;
/// Knee: linear values (after SDR-white normalization) below this pass unchanged.
pub const KNEE: f32 = 0.75;

/// Tonemap parameters, already sanitized.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TonemapParams {
    /// `W`: SDR white level in nits.
    pub sdr_white_nits: f32,
    /// `P`: display peak in nits, clamped to `[1.5 * W, 10000]`.
    pub peak_nits: f32,
}

impl TonemapParams {
    /// Builds parameters from what Windows reported; non-finite or non-positive values fall back
    /// to the defaults.
    pub fn new(sdr_white_nits: f32, peak_nits: f32) -> Self {
        let w = if sdr_white_nits.is_finite() && sdr_white_nits > 0.0 {
            sdr_white_nits
        } else {
            DEFAULT_SDR_WHITE_NITS
        };
        let p = if peak_nits.is_finite() && peak_nits > 0.0 {
            peak_nits
        } else {
            DEFAULT_PEAK_NITS
        };
        Self {
            sdr_white_nits: w,
            peak_nits: p.clamp(1.5 * w, 10_000.0_f32.max(1.5 * w)),
        }
    }

    /// The constant buffer of the pixel shader: `[80 / W, 1 / s_max, 0, 0]`.
    pub(crate) fn shader_constants(&self) -> [f32; 4] {
        [80.0 / self.sdr_white_nits, 1.0 / self.s_max(), 0.0, 0.0]
    }

    fn s_max(&self) -> f32 {
        (self.peak_nits / self.sdr_white_nits - KNEE) / (1.0 - KNEE)
    }

    /// The curve on linear light, before clamping and encoding: scRGB in (1.0 = 80 nits),
    /// SDR-white-relative linear out (1.0 = SDR white; `P / W` in lands on 1.0).
    pub fn tonemap_linear(&self, c: [f32; 3]) -> [f32; 3] {
        let scale = 80.0 / self.sdr_white_nits;
        let mut x = c.map(|v| v.max(0.0) * scale);
        let m = x[0].max(x[1]).max(x[2]);
        if m > KNEE {
            let s = (m - KNEE) / (1.0 - KNEE);
            let m2 = KNEE + (1.0 - KNEE) * (s / (1.0 + s)) * (1.0 + 1.0 / self.s_max());
            let r = m2 / m;
            x = x.map(|v| v * r);
        }
        x
    }

    /// The full reference: tonemap, clamp to `[0, 1]`, sRGB OETF. Output in `[0, 1]`.
    pub fn apply(&self, c: [f32; 3]) -> [f32; 3] {
        self.tonemap_linear(c).map(|v| srgb_oetf(v.clamp(0.0, 1.0)))
    }
}

/// The sRGB transfer function (linear to encoded), for `x` in `[0, 1]`.
pub fn srgb_oetf(x: f32) -> f32 {
    if x <= 0.003_130_8 {
        12.92 * x
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    }
}

/// The inverse sRGB transfer function (encoded to linear), for `x` in `[0, 1]`.
#[cfg(test)]
pub(crate) fn srgb_eotf(x: f32) -> f32 {
    if x <= 0.040_45 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params() -> [TonemapParams; 5] {
        [
            TonemapParams::new(203.0, 1000.0),
            TonemapParams::new(80.0, 400.0),
            TonemapParams::new(240.0, 1499.0),
            TonemapParams::new(480.0, 600.0), // peak clamped up to 1.5 W
            TonemapParams::new(100.0, 20_000.0), // peak clamped down to 10000
        ]
    }

    #[test]
    fn sanitizing() {
        let p = TonemapParams::new(f32::NAN, 0.0);
        assert_eq!(p.sdr_white_nits, DEFAULT_SDR_WHITE_NITS);
        assert_eq!(p.peak_nits, DEFAULT_PEAK_NITS);
        assert_eq!(TonemapParams::new(480.0, 600.0).peak_nits, 720.0);
        assert_eq!(TonemapParams::new(100.0, 20_000.0).peak_nits, 10_000.0);
        assert_eq!(TonemapParams::new(-5.0, 300.0).peak_nits, 1.5 * 203.0);
    }

    #[test]
    fn zero_maps_to_zero_and_negatives_clip() {
        for p in params() {
            assert_eq!(p.apply([0.0; 3]), [0.0; 3]);
            assert_eq!(p.apply([-1.0, -0.5, -100.0]), [0.0; 3]);
        }
    }

    #[test]
    fn sdr_white_normalizes_to_one_before_the_curve() {
        // scRGB value of SDR white is W / 80; the scaling puts it on 1.0, and everything at or
        // below the knee is passed through unchanged.
        for p in params() {
            let w = p.sdr_white_nits / 80.0;
            let k = KNEE * w;
            let out = p.tonemap_linear([k, k * 0.5, 0.0]);
            assert!((out[0] - KNEE).abs() < 1e-6);
            assert!((out[1] - KNEE * 0.5).abs() < 1e-6);
            // SDR white itself is above the knee and is compressed below 1.0.
            let white = p.tonemap_linear([w; 3])[0];
            assert!(white > KNEE && white < 1.0, "{white}");
        }
    }

    #[test]
    fn peak_maps_to_exactly_one() {
        for p in params() {
            let peak = p.peak_nits / 80.0; // scRGB value of the display peak
            let out = p.tonemap_linear([peak, peak * 0.25, 0.0]);
            assert!((out[0] - 1.0).abs() < 1e-5, "{p:?}: {}", out[0]);
            // Hue kept: ratios unchanged.
            assert!((out[1] / out[0] - 0.25).abs() < 1e-5);
            assert!(p.apply([peak; 3]).iter().all(|v| (v - 1.0).abs() < 1e-5));
            // In 8-bit terms the peak is exactly white.
            assert!(
                p.apply([peak; 3])
                    .iter()
                    .all(|v| (v * 255.0).round() == 255.0)
            );
            // Above the peak saturates at 1.0.
            let over = p.apply([peak * 3.0; 3]);
            assert_eq!(over, p.apply([peak; 3]));
            assert_eq!(
                p.tonemap_linear([peak * 3.0; 3]).map(|v| v.min(1.0)),
                [1.0; 3]
            );
        }
    }

    #[test]
    fn monotonic_and_continuous() {
        for p in params() {
            let mut prev = -1.0f32;
            let mut prev_lin = 0.0f32;
            let top = p.peak_nits / 80.0 * 1.2;
            let steps = 20_000;
            for i in 0..=steps {
                let v = top * i as f32 / steps as f32;
                let lin = p.tonemap_linear([v, 0.0, 0.0])[0];
                assert!(lin >= prev_lin - 1e-6, "not monotonic at {v}");
                // No jumps: the curve is continuous (also at the knee).
                assert!(lin - prev_lin < 0.01, "jump at {v}");
                prev_lin = lin;
                let enc = p.apply([v, 0.0, 0.0])[0];
                assert!(enc >= prev - 1e-6);
                prev = enc;
            }
        }
    }

    #[test]
    fn srgb_round_trip() {
        for i in 0..=255 {
            let e = i as f32 / 255.0;
            let back = srgb_oetf(srgb_eotf(e));
            assert!((back - e).abs() < 1e-5, "{i}");
        }
        assert_eq!(srgb_oetf(0.0), 0.0);
        assert!((srgb_oetf(1.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn shader_constants() {
        let p = TonemapParams::new(203.0, 1000.0);
        let c = p.shader_constants();
        assert!((c[0] - 80.0 / 203.0).abs() < 1e-7);
        let s_max = (1000.0 / 203.0 - 0.75) / 0.25;
        assert!((c[1] - 1.0 / s_max).abs() < 1e-6);
    }
}
