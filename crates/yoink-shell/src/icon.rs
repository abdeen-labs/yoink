// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The tray icon image: the mark (ui-spec 2.5 and 9, `docs/design/mark.svg`), a little flying
//! saucer whose beam is on while the recorder records, with a dot at the bottom right for errors,
//! rasterized in software with supersampling and turned into an `HICON`. The same shapes are
//! drawn by the toast (`paint.rs`) through [`render_mark`].

use std::ffi::c_void;

use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
    DeleteObject, GdiFlush, HGDIOBJ,
};
use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, DestroyIcon, HICON, ICONINFO};

use crate::colors;
use crate::error::{ResultExt, ShellError};

/// What the tray icon shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TrayState {
    /// The mark with its beam on, in the accent (`#FFD23F`): buffering.
    Active,
    /// The mark with its beam off, in `#8E87AB`.
    Paused,
    /// The mark with its beam off, in `#8E87AB`, with a `#FF6B7A` dot at the bottom right.
    Error,
}

impl TrayState {
    /// `(mark, beam, dot)`: the mark's color as `0xRRGGBB`, whether its beam is on, and the
    /// dot's color.
    fn look(self) -> (u32, bool, Option<u32>) {
        match self {
            TrayState::Active => (colors::ACCENT, true, None),
            TrayState::Paused => (colors::FG_2, false, None),
            TrayState::Error => (colors::FG_2, false, Some(colors::ERR)),
        }
    }
}

/// Samples per axis per pixel (8 x 8 = 64 coverage levels).
const SS: u32 = 8;

/// The mark's box, in units (`viewBox="0 0 24 24"`, y down).
const BOX: f64 = 24.0;
/// The vertical line the mark is symmetric about.
const MID_X: f64 = 12.0;
/// The dome: the upper half of a circle of this radius about (MID_X, DOME_Y).
const DOME_Y: f64 = 8.0;
const DOME_R: f64 = 6.0;
/// The brim: an ellipse about (MID_X, BRIM_Y) with these radii.
const BRIM_Y: f64 = 8.8;
const BRIM_RX: f64 = 10.5;
const BRIM_RY: f64 = 3.4;
/// The cut that sets the dome off from the brim: a round-ended line, 1 unit wide, along the front
/// of the dome's base (the lower half of an ellipse about the dome's center, as wide as the dome
/// and with this vertical radius) and on up both sides of the dome to this height.
const CUT_RY: f64 = 1.7;
const CUT_TOP: f64 = 5.9;
const CUT_R: f64 = 0.5;
/// Straight segments in one half of the cut's base, and in the side above it.
const BASE_SEGS: usize = 16;
const SIDE_SEGS: usize = 4;
const CUT_PTS: usize = BASE_SEGS + SIDE_SEGS + 1;
/// The three lights, round holes in the brim: one on the middle line and one to each side of it,
/// as (distance from the middle line, y).
const LIGHTS: [(f64, f64); 2] = [(0.0, 11.2), (7.3, 9.8)];
const LIGHT_R: f64 = 0.95;
/// The beam: a trapezoid from under the saucer to the bottom of the box, with these half widths
/// at its top and at its bottom. Its opacity falls evenly from `BEAM_ALPHA` at its top to nothing
/// at its bottom.
const BEAM_TOP: f64 = 11.2;
const BEAM_HALF_TOP: f64 = 3.7;
const BEAM_HALF_BOTTOM: f64 = 8.6;
const BEAM_ALPHA: f64 = 0.7;
/// With the beam off the saucer is drawn this much lower, in the middle of the box.
const REST_DY: f64 = 4.9;

/// The error dot: diameter 44 % of the side, center 22 % in from the right and bottom edges, and
/// a gap of 1 unit (1/24 of the side) cut out of the mark around it.
const DOT_R: f64 = 0.22;
const DOT_C: f64 = 0.78;
const DOT_GAP: f64 = 1.0 / BOX;

/// The mark's shapes (`docs/design/mark.svg`), in units of its box.
///
/// The mark is its own mirror image, so a point is folded onto the right half: `u` is its
/// distance from the middle line.
struct Mark {
    /// The right half of the cut between the dome and the brim, flattened into segments, as
    /// `(u, y)`: from the lowest point of the base out to the dome's edge, then up its side.
    cut: [(f64, f64); CUT_PTS],
}

impl Mark {
    fn new() -> Mark {
        // The angle above the horizontal at which the dome's edge is CUT_TOP high.
        let top = ((DOME_Y - CUT_TOP) / DOME_R).asin();
        let mut cut = [(0.0, 0.0); CUT_PTS];
        for (i, p) in cut.iter_mut().enumerate() {
            *p = if i <= BASE_SEGS {
                let a = std::f64::consts::FRAC_PI_2 * (1.0 - i as f64 / BASE_SEGS as f64);
                (DOME_R * a.cos(), DOME_Y + CUT_RY * a.sin())
            } else {
                let a = top * (i - BASE_SEGS) as f64 / SIDE_SEGS as f64;
                (DOME_R * a.cos(), DOME_Y - DOME_R * a.sin())
            };
        }
        Mark { cut }
    }

    /// Whether `(x, y)` is in the saucer: the dome or the brim, less the cut and the lights.
    fn saucer(&self, x: f64, y: f64) -> bool {
        let u = (x - MID_X).abs();
        let dome = y <= DOME_Y && u * u + (y - DOME_Y) * (y - DOME_Y) <= DOME_R * DOME_R;
        let (bu, by) = (u / BRIM_RX, (y - BRIM_Y) / BRIM_RY);
        if !dome && bu * bu + by * by > 1.0 {
            return false;
        }
        let within =
            |(cu, cy): (f64, f64), r: f64| (u - cu) * (u - cu) + (y - cy) * (y - cy) <= r * r;
        if LIGHTS.iter().any(|&c| within(c, LIGHT_R)) {
            return false;
        }
        if y < CUT_TOP - CUT_R || y > DOME_Y + CUT_RY + CUT_R {
            return true;
        }
        // The left half of the cut is never nearer to a point on the right than the right half.
        !self.cut.windows(2).any(|w| {
            let ((u0, y0), (u1, y1)) = (w[0], w[1]);
            let (du, dy) = (u1 - u0, y1 - y0);
            let t = (((u - u0) * du + (y - y0) * dy) / (du * du + dy * dy)).clamp(0.0, 1.0);
            within((u0 + t * du, y0 + t * dy), CUT_R)
        })
    }

    /// The beam's opacity at `(x, y)`: nothing outside the beam.
    fn beam(x: f64, y: f64) -> f64 {
        let t = (y - BEAM_TOP) / (BOX - BEAM_TOP);
        if !(0.0..=1.0).contains(&t) {
            return 0.0;
        }
        let half = BEAM_HALF_TOP + (BEAM_HALF_BOTTOM - BEAM_HALF_TOP) * t;
        if (x - MID_X).abs() <= half {
            BEAM_ALPHA * (1.0 - t)
        } else {
            0.0
        }
    }

    /// How much of the mark's color is at `(x, y)`, 0 to 1. With the beam on: all of it in the
    /// saucer, the beam's opacity in the beam (which also shows through the middle light). With
    /// the beam off: the saucer alone, in the middle of the box.
    fn alpha(&self, x: f64, y: f64, beam: bool) -> f64 {
        if !beam {
            return if self.saucer(x, y - REST_DY) {
                1.0
            } else {
                0.0
            };
        }
        if self.saucer(x, y) {
            1.0
        } else {
            Mark::beam(x, y)
        }
    }
}

/// Renders the mark in `rgb`, with its beam on or off, filling a `size` x `size` box as the
/// 24-unit box of `docs/design/mark.svg`, with an optional error dot in `dot_rgb`: premultiplied
/// BGRA, `size * size * 4` bytes, top-down. A pixel's coverage is the mean of the mark's opacity
/// over an 8 x 8 grid of samples. Pure.
pub(crate) fn render_mark(size: u32, rgb: u32, beam: bool, dot_rgb: Option<u32>) -> Vec<u8> {
    let mark = Mark::new();
    let s = size as f64;
    let unit = BOX / s;
    let (dc, dr, dg) = (DOT_C * s, DOT_R * s, (DOT_R + DOT_GAP) * s);
    let (dr2, dg2) = (dr * dr, dg * dg);

    let mut out = vec![0u8; (size * size * 4) as usize];
    let total = (SS * SS) as f64;
    for py in 0..size {
        for px in 0..size {
            let (mut mark_sum, mut dot_n) = (0.0f64, 0u32);
            for sy in 0..SS {
                let y = py as f64 + (sy as f64 + 0.5) / SS as f64;
                for sx in 0..SS {
                    let x = px as f64 + (sx as f64 + 0.5) / SS as f64;
                    if dot_rgb.is_some() {
                        let d2 = (x - dc) * (x - dc) + (y - dc) * (y - dc);
                        if d2 <= dr2 {
                            dot_n += 1;
                            continue;
                        }
                        if d2 <= dg2 {
                            continue;
                        }
                    }
                    mark_sum += mark.alpha(x * unit, y * unit, beam);
                }
            }
            let mark_a = mark_sum / total;
            let dot_a = dot_n as f64 / total;
            let dot_rgb = dot_rgb.unwrap_or(0);
            let channel = |shift: u32| {
                let mc = ((rgb >> shift) & 0xFF) as f64;
                let dc = ((dot_rgb >> shift) & 0xFF) as f64;
                (mc * mark_a + dc * dot_a).round().min(255.0) as u8
            };
            let i = ((py * size + px) * 4) as usize;
            out[i] = channel(0); // B
            out[i + 1] = channel(8); // G
            out[i + 2] = channel(16); // R
            out[i + 3] = (255.0 * (mark_a + dot_a)).round().min(255.0) as u8;
        }
    }
    out
}

/// Renders the tray icon at `size` x `size` pixels: premultiplied BGRA, `size * size * 4` bytes,
/// top-down. Pure.
///
/// The mark (ui-spec 9) fills the icon as its 24-unit box: the saucer spans 87.5 % of the side,
/// and its beam, on while the recorder records, reaches the bottom edge. With the beam off the
/// saucer sits in the middle of the icon. The error state adds a dot of 44 % of the side touching
/// the right and bottom edges, with a 1-unit transparent gap cut out of the mark around it. The
/// sample grid is symmetric, so the mark alone is its own mirror image.
pub fn render_icon(state: TrayState, size: u32) -> Vec<u8> {
    let (mark, beam, dot) = state.look();
    render_mark(size, mark, beam, dot)
}

/// An owned `HICON`, destroyed on drop.
pub(crate) struct OwnedIcon(pub(crate) HICON);

impl Drop for OwnedIcon {
    fn drop(&mut self) {
        // SAFETY: the icon was created by CreateIconIndirect and is destroyed once, here.
        if let Err(e) = unsafe { DestroyIcon(self.0) } {
            log::warn!("DestroyIcon failed: {e}");
        }
    }
}

/// Creates an `HICON` from [`render_icon`]. Icon bitmaps carry straight (not premultiplied)
/// alpha, so the color channels are divided by alpha on the way in.
pub(crate) fn create_icon(state: TrayState, size: u32) -> Result<OwnedIcon, ShellError> {
    let mut px = render_icon(state, size);
    for p in px.as_chunks_mut::<4>().0 {
        let a = p[3] as u32;
        if a != 0 && a != 255 {
            for c in &mut p[..3] {
                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size as i32,
            biHeight: -(size as i32), // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut c_void = std::ptr::null_mut();
    // SAFETY: `bmi` describes a 32-bpp top-down DIB; `bits` receives its pixel pointer.
    let color = unsafe { CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) }
        .ctx("CreateDIBSection")?;
    let color = GdiBitmap(color.into());
    // SAFETY: the DIB section has exactly size * size * 4 bytes at `bits`, `px` has the same
    // length, and the two do not overlap. GdiFlush makes GDI see the write.
    unsafe {
        std::ptr::copy_nonoverlapping(px.as_ptr(), bits as *mut u8, px.len());
        let _ = GdiFlush();
    }
    // An all-zero AND mask: with a 32-bpp color bitmap the alpha channel decides transparency.
    let mask_bits = vec![0u8; (size.div_ceil(16) * 2 * size) as usize];
    // SAFETY: `mask_bits` holds a word-aligned 1-bpp image of size x size pixels.
    let mask = unsafe {
        CreateBitmap(
            size as i32,
            size as i32,
            1,
            1,
            Some(mask_bits.as_ptr() as *const c_void),
        )
    };
    if mask.is_invalid() {
        return Err(ShellError::Failed("CreateBitmap"));
    }
    let mask = GdiBitmap(mask.into());
    let info = ICONINFO {
        fIcon: true.into(),
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: windows::Win32::Graphics::Gdi::HBITMAP(mask.0.0),
        hbmColor: windows::Win32::Graphics::Gdi::HBITMAP(color.0.0),
    };
    // SAFETY: both bitmaps are valid; CreateIconIndirect copies them, so they are freed after.
    let icon = unsafe { CreateIconIndirect(&info) }.ctx("CreateIconIndirect")?;
    Ok(OwnedIcon(icon))
}

/// A GDI object deleted on drop.
struct GdiBitmap(HGDIOBJ);

impl Drop for GdiBitmap {
    fn drop(&mut self) {
        // SAFETY: the object was created by this module and is not selected into any DC.
        let _ = unsafe { DeleteObject(self.0) };
    }
}

/// Icons created once per (state, size) and kept until dropped.
#[derive(Default)]
pub(crate) struct IconCache {
    icons: Vec<(TrayState, u32, OwnedIcon)>,
}

impl IconCache {
    pub(crate) fn get(&mut self, state: TrayState, size: u32) -> Result<HICON, ShellError> {
        if let Some((_, _, i)) = self
            .icons
            .iter()
            .find(|(s, z, _)| *s == state && *z == size)
        {
            return Ok(i.0);
        }
        let icon = create_icon(state, size)?;
        let h = icon.0;
        self.icons.push((state, size, icon));
        Ok(h)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(img: &[u8], size: u32, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * size + x) * 4) as usize;
        [img[i], img[i + 1], img[i + 2], img[i + 3]]
    }

    fn bgra(rgb: u32) -> [u8; 4] {
        [rgb as u8, (rgb >> 8) as u8, (rgb >> 16) as u8, 255]
    }

    fn close(a: [u8; 4], b: [u8; 4], tol: i32) -> bool {
        (0..4).all(|k| (a[k] as i32 - b[k] as i32).abs() <= tol)
    }

    #[test]
    fn icon_geometry_and_colors() {
        for state in [TrayState::Active, TrayState::Paused, TrayState::Error] {
            let (mark, beam, dot) = state.look();
            for size in [16u32, 20, 24, 32] {
                let img = render_icon(state, size);
                assert_eq!(img.len(), (size * size * 4) as usize);
                let last = size - 1;
                // The pixel that holds a point of the mark's box.
                let at = |x: f64, y: f64| {
                    let k = |v: f64| (v / BOX * size as f64) as u32;
                    px(&img, size, k(x), k(y))
                };
                // Where the saucer is: lower, in the middle of the box, with the beam off.
                let dy = if beam { 0.0 } else { REST_DY };

                // The middle of the dome is the mark's color, fully opaque.
                assert_eq!(at(12.0, 5.0 + dy), bgra(mark), "{state:?} {size} dome");
                // The brim reaches almost to the left and right edges.
                assert!(at(2.5, 8.8 + dy)[3] > 0, "{state:?} {size} brim, left");
                if dot.is_none() {
                    assert!(at(21.5, 8.8 + dy)[3] > 0, "{state:?} {size} brim, right");
                }

                // The beam: fainter toward the bottom, and absent when it is off.
                let (high, low) = (at(12.0, 15.0)[3], at(12.0, 22.8)[3]);
                if beam {
                    assert!(
                        high < 255 && high > low && low > 0,
                        "{state:?} {size} beam {high} {low}"
                    );
                } else if dot.is_none() {
                    assert_eq!(low, 0, "{state:?} {size} no beam");
                    assert_eq!(at(12.0, 19.0)[3], 0, "{state:?} {size} no beam");
                }

                // Corners are transparent (the round dot does not reach its corner either).
                for (x, y) in [(0, 0), (last, 0), (0, last), (last, last)] {
                    assert_eq!(
                        px(&img, size, x, y)[3],
                        0,
                        "{state:?} {size} corner {x},{y}"
                    );
                }

                // Anti-aliased: partially transparent pixels along the edge.
                let partial = img
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .filter(|p| p[3] > 0 && p[3] < 255)
                    .count();
                assert!(
                    partial >= size as usize,
                    "{state:?} {size}: {partial} partial"
                );

                for y in 0..size {
                    for x in 0..size {
                        let p = px(&img, size, x, y);
                        assert!(
                            p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3],
                            "premultiplied"
                        );
                        if dot.is_none() {
                            // The mark is its own mirror image.
                            let mirrored = px(&img, size, last - x, y);
                            assert!(close(p, mirrored, 1), "{state:?} {size} mirror {x},{y}");
                        }
                    }
                }

                if let Some(d) = dot {
                    // The dot's center is 22 % in from the right and bottom edges.
                    let k = (DOT_C * size as f64).floor() as u32;
                    assert_eq!(px(&img, size, k, k), bgra(d), "{state:?} {size} dot");
                    // It touches both edges: the edge pixels in line with its center are drawn.
                    assert!(
                        px(&img, size, last, k)[3] > 0,
                        "{state:?} {size} right edge"
                    );
                    assert!(
                        px(&img, size, k, last)[3] > 0,
                        "{state:?} {size} bottom edge"
                    );
                    // The rest of the mark is unchanged: the top-left quadrant equals the
                    // paused mark's.
                    let paused = render_icon(TrayState::Paused, size);
                    for y in 0..size / 2 {
                        for x in 0..size / 2 {
                            assert_eq!(px(&img, size, x, y), px(&paused, size, x, y));
                        }
                    }
                }
            }
        }
    }

    /// The saucer is the same shape with the beam on and off, only lower when it is off.
    #[test]
    fn beam_off_is_the_saucer_alone() {
        let on = render_mark(240, colors::ACCENT, true, None);
        let off = render_mark(240, colors::ACCENT, false, None);
        // At 240 px one unit is 10 px and the saucer is exactly 49 px lower. The rows down to
        // the beam's top (11.2 units) hold the saucer alone.
        for y in 0..110u32 {
            for x in 0..240u32 {
                assert_eq!(
                    px(&on, 240, x, y)[3],
                    px(&off, 240, x, y + 49)[3],
                    "saucer at {x},{y}"
                );
            }
        }
        // Nothing of the beam is left under the lowered saucer.
        for y in 180..240u32 {
            for x in 0..240u32 {
                assert_eq!(px(&off, 240, x, y)[3], 0, "beam off at {x},{y}");
            }
        }
    }

    #[test]
    fn saucer_outline() {
        let m = Mark::new();
        // The dome's top and middle, the ends of the brim, and its lower edge beside the middle
        // light: inside.
        for (x, y) in [
            (12.0, 2.1),
            (12.0, 5.0),
            (7.6, 4.6),
            (1.6, 8.8),
            (22.4, 8.8),
            (9.0, 12.0),
            (15.0, 12.0),
        ] {
            assert!(m.saucer(x, y), "{x},{y}");
        }
        // Above the dome, past the ends of the brim, under it, and the box's corners: outside.
        for (x, y) in [
            (12.0, 1.9),
            (1.4, 8.8),
            (22.6, 8.8),
            (12.0, 12.3),
            (5.0, 3.0),
            (0.5, 0.5),
            (23.5, 23.5),
        ] {
            assert!(!m.saucer(x, y), "{x},{y}");
        }
        // The three lights are holes of radius 0.95.
        for (x, y) in [(4.7, 9.8), (12.0, 11.2), (19.3, 9.8)] {
            assert!(!m.saucer(x, y), "light {x},{y}");
            assert!(!m.saucer(x + 0.9, y), "light {x},{y}");
            assert!(m.saucer(x + 1.0, y), "beside the light {x},{y}");
        }
        // The cut: half a unit to each side of the base's lowest point (12, 9.7), from the
        // dome's edge at its base (6, 8) and (18, 8), and up its sides to (6.38, 5.9).
        assert!(!m.saucer(12.0, 9.7));
        assert!(!m.saucer(12.0, 9.25));
        assert!(m.saucer(12.0, 9.15));
        assert!(!m.saucer(12.0, 10.15));
        assert!(!m.saucer(6.0, 8.0));
        assert!(!m.saucer(18.0, 8.0));
        assert!(!m.saucer(6.38, 5.9));
        assert!(!m.saucer(17.62, 5.9));
        // The cut ends there, rounded: the dome's edge further up is whole.
        assert!(!m.saucer(6.6, 5.5));
        assert!(m.saucer(7.0, 4.9));
    }

    #[test]
    fn beam_shape_and_fade() {
        // From 70 % under the saucer to nothing at the bottom of the box, evenly.
        assert_eq!(Mark::beam(12.0, BEAM_TOP), BEAM_ALPHA);
        assert_eq!(Mark::beam(12.0, BOX), 0.0);
        assert!((Mark::beam(12.0, 17.6) - 0.35).abs() < 1e-9);
        // 7.4 units wide at its top, 17.2 at its bottom.
        assert!(Mark::beam(8.4, 11.3) > 0.0 && Mark::beam(15.6, 11.3) > 0.0);
        assert_eq!(Mark::beam(8.2, 11.3), 0.0);
        assert_eq!(Mark::beam(15.8, 11.3), 0.0);
        assert!(Mark::beam(3.6, 23.9) > 0.0 && Mark::beam(20.4, 23.9) > 0.0);
        assert_eq!(Mark::beam(3.2, 23.9), 0.0);
        assert_eq!(Mark::beam(20.8, 23.9), 0.0);
        // Nothing above its top.
        assert_eq!(Mark::beam(12.0, 11.1), 0.0);

        // In the mark the saucer covers the beam, and the beam shows through the middle light.
        let m = Mark::new();
        assert_eq!(m.alpha(9.0, 12.0, true), 1.0);
        let through = m.alpha(12.0, 11.6, true);
        assert!(through > 0.6 && through < BEAM_ALPHA, "{through}");
        assert_eq!(m.alpha(12.0, 11.6 + REST_DY, false), 0.0);
        assert_eq!(m.alpha(12.0, 20.0, false), 0.0);
    }
}
