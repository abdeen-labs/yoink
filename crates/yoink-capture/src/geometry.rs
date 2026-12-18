// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Pure arithmetic: output size, letterbox rectangle and frame-to-slot assignment.

use yoink_media::Hns;

/// Smallest output dimension. NV12 needs even sizes; 2x2 keeps degenerate sources (a minimized
/// window) from producing a zero-sized texture.
const MIN_DIM: u32 = 2;

/// Output size for a source of `src_w x src_h` (architecture 7.3).
///
/// `out_height = min(src_h, max_height)` (never upscale), `out_width` from the source aspect ratio,
/// both rounded down to even. `None` means the source size, rounded down to even.
pub fn output_size(src_w: u32, src_h: u32, max_height: Option<u32>) -> (u32, u32) {
    if src_w == 0 || src_h == 0 {
        return (MIN_DIM, MIN_DIM);
    }
    let h = match max_height {
        Some(m) if m < src_h => m,
        _ => src_h,
    };
    let w = if h == src_h {
        src_w
    } else {
        (src_w as u64 * h as u64 / src_h as u64) as u32
    };
    (even(w), even(h))
}

#[inline]
fn even(v: u32) -> u32 {
    (v & !1).max(MIN_DIM)
}

/// An axis-aligned rectangle in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    /// Left edge.
    pub x: u32,
    /// Top edge.
    pub y: u32,
    /// Width.
    pub w: u32,
    /// Height.
    pub h: u32,
}

impl Rect {
    /// Exclusive right edge.
    pub fn right(&self) -> u32 {
        self.x + self.w
    }
    /// Exclusive bottom edge.
    pub fn bottom(&self) -> u32 {
        self.y + self.h
    }
}

/// Where a `src` picture lands in an `out` frame: aspect ratio kept, centered, even coordinates
/// and sizes.
///
/// If the bars would be at most 2 pixels in total on both axes (an output size that was rounded
/// to even, or a source whose aspect differs from the output by a fraction of a pixel), the
/// picture fills the whole frame instead: a stretch of under 0.2 % is invisible, a one-pixel black
/// line at the edge is not.
pub fn dest_rect(src: (u32, u32), out: (u32, u32)) -> Rect {
    let (sw, sh) = (src.0.max(1) as u64, src.1.max(1) as u64);
    let (ow, oh) = (out.0 as u64, out.1 as u64);
    let full = Rect {
        x: 0,
        y: 0,
        w: out.0,
        h: out.1,
    };
    // Compare aspect ratios without division: sw/sh <= ow/oh.
    let (dw, dh) = if sw * oh <= ow * sh {
        // Source is narrower (or equal): full height, pillarbox.
        ((sw * oh / sh) as u32, out.1)
    } else {
        // Source is wider: full width, letterbox.
        (out.0, (sh * ow / sw) as u32)
    };
    let dw = (dw & !1).clamp(MIN_DIM.min(out.0), out.0);
    let dh = (dh & !1).clamp(MIN_DIM.min(out.1), out.1);
    if out.0 - dw <= 2 && out.1 - dh <= 2 {
        return full;
    }
    Rect {
        x: ((out.0 - dw) / 2) & !1,
        y: ((out.1 - dh) / 2) & !1,
        w: dw,
        h: dh,
    }
}

/// The slot a frame captured at `frame_time` belongs to: `round((frame_time - t0) / interval)`,
/// with halves rounded up (architecture 7.2).
pub fn slot_index(frame_time: Hns, t0: Hns, interval: Hns) -> i64 {
    debug_assert!(interval > 0);
    (frame_time - t0 + interval / 2).div_euclid(interval)
}

/// True if a frame captured at `frame_time` may be used for the slot whose nominal time is
/// `slot_time`, i.e. its slot index is at most that slot's. Equivalent to
/// `slot_index(frame_time, t0, interval) <= n` for `slot_time = t0 + n * interval`.
#[inline]
pub fn usable_for_slot(frame_time: Hns, slot_time: Hns, interval: Hns) -> bool {
    frame_time < slot_time + (interval - interval / 2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use yoink_media::HNS_PER_SEC;

    #[test]
    fn output_size_common_displays() {
        assert_eq!(output_size(3840, 2160, Some(1080)), (1920, 1080));
        assert_eq!(output_size(2560, 1440, Some(1080)), (1920, 1080));
        assert_eq!(output_size(3840, 2160, None), (3840, 2160));
        assert_eq!(output_size(3840, 2160, Some(720)), (1280, 720));
        assert_eq!(output_size(3440, 1440, Some(1080)), (2580, 1080));
        assert_eq!(output_size(1920, 1200, Some(1080)), (1728, 1080));
        // 1366x768 at 720: 1280.6 wide, rounded down to even.
        assert_eq!(output_size(1366, 768, Some(720)), (1280, 720));
        // Portrait.
        assert_eq!(output_size(1080, 1920, Some(1080)), (606, 1080));
    }

    #[test]
    fn output_size_never_upscales() {
        assert_eq!(output_size(1920, 1080, Some(1440)), (1920, 1080));
        assert_eq!(output_size(1920, 1080, Some(1080)), (1920, 1080));
        assert_eq!(output_size(1280, 720, Some(2160)), (1280, 720));
    }

    #[test]
    fn output_size_odd_and_degenerate() {
        assert_eq!(output_size(1921, 1081, None), (1920, 1080));
        assert_eq!(output_size(1921, 1081, Some(1440)), (1920, 1080));
        assert_eq!(output_size(641, 361, Some(181)), (320, 180));
        assert_eq!(output_size(1, 1, None), (2, 2));
        assert_eq!(output_size(0, 0, Some(1080)), (2, 2));
        assert_eq!(output_size(5000, 3, Some(1080)), (5000, 2));
        for (w, h) in [(1001, 777), (333, 999), (7, 5), (4097, 2161)] {
            for m in [None, Some(100), Some(480), Some(1080)] {
                let (ow, oh) = output_size(w, h, m);
                assert_eq!(ow % 2, 0);
                assert_eq!(oh % 2, 0);
                assert!(oh <= h.max(2));
                assert!(ow <= w.max(2));
            }
        }
    }

    #[test]
    fn dest_rect_same_aspect_fills() {
        assert_eq!(
            dest_rect((3840, 2160), (1920, 1080)),
            Rect {
                x: 0,
                y: 0,
                w: 1920,
                h: 1080
            }
        );
        // Odd source rounded to even output: within 2 px, fill.
        assert_eq!(dest_rect((1921, 1081), (1920, 1080)).w, 1920);
        assert_eq!(dest_rect((1366, 768), (1280, 720)).h, 720);
    }

    #[test]
    fn dest_rect_letterbox_and_pillarbox() {
        // 2:1 window into 16:9: bars top and bottom.
        let r = dest_rect((640, 320), (1920, 1080));
        assert_eq!(
            r,
            Rect {
                x: 0,
                y: 60,
                w: 1920,
                h: 960
            }
        );
        // 4:3 into 16:9: bars left and right.
        let r = dest_rect((1024, 768), (1920, 1080));
        assert_eq!(
            r,
            Rect {
                x: 240,
                y: 0,
                w: 1440,
                h: 1080
            }
        );
        // 21:9 into 16:9.
        let r = dest_rect((3440, 1440), (1920, 1080));
        assert_eq!(r.w, 1920);
        assert_eq!(r.h, 802);
        assert_eq!(r.y, 138);
    }

    #[test]
    fn dest_rect_properties() {
        for src in [
            (1, 1),
            (7, 3),
            (3, 7),
            (1000, 1),
            (1, 1000),
            (2561, 1439),
            (800, 600),
        ] {
            for out in [(2, 2), (1920, 1080), (1280, 720), (606, 1080), (3840, 2160)] {
                let r = dest_rect(src, out);
                assert_eq!(r.x % 2, 0, "{src:?} {out:?} {r:?}");
                assert_eq!(r.y % 2, 0, "{src:?} {out:?} {r:?}");
                assert_eq!(r.w % 2, 0, "{src:?} {out:?} {r:?}");
                assert_eq!(r.h % 2, 0, "{src:?} {out:?} {r:?}");
                assert!(
                    r.right() <= out.0 && r.bottom() <= out.1,
                    "{src:?} {out:?} {r:?}"
                );
                assert!(r.w >= 2 && r.h >= 2);
                // Centered within one pixel of rounding.
                let left = r.x as i64;
                let right = (out.0 - r.right()) as i64;
                assert!((left - right).abs() <= 2, "{src:?} {out:?} {r:?}");
                let top = r.y as i64;
                let bottom = (out.1 - r.bottom()) as i64;
                assert!((top - bottom).abs() <= 2, "{src:?} {out:?} {r:?}");
            }
        }
    }

    #[test]
    fn slot_assignment() {
        let iv = HNS_PER_SEC / 60; // 166_666
        let t0 = 1_000_000;
        assert_eq!(slot_index(t0, t0, iv), 0);
        assert_eq!(slot_index(t0 + iv / 2 - 1, t0, iv), 0);
        assert_eq!(slot_index(t0 + iv / 2, t0, iv), 1);
        assert_eq!(slot_index(t0 + iv, t0, iv), 1);
        assert_eq!(slot_index(t0 - iv / 2, t0, iv), 0);
        assert_eq!(slot_index(t0 - iv / 2 - 1, t0, iv), -1);
        assert_eq!(slot_index(t0 + 10 * iv + 3, t0, iv), 10);
    }

    #[test]
    fn usable_matches_slot_index() {
        for iv in [HNS_PER_SEC / 60, HNS_PER_SEC / 144, HNS_PER_SEC / 240, 7, 8] {
            let t0 = 12_345;
            for n in 0..5i64 {
                let slot_time = t0 + n * iv;
                for ft in (t0 - 2 * iv)..(t0 + 7 * iv) {
                    if iv > 1000 && (ft - t0) % 97 != 0 {
                        continue;
                    }
                    assert_eq!(
                        usable_for_slot(ft, slot_time, iv),
                        slot_index(ft, t0, iv) <= n,
                        "iv {iv} n {n} ft {ft}"
                    );
                }
            }
        }
    }
}
