// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The tray icon image: the mark (ui-spec 2.5 and 9, `docs/design/mark.svg`), with a dot at the
//! bottom right for errors, rasterised in software with supersampling and turned into an `HICON`.
//! The same outline is drawn by the toast (`paint.rs`) through [`render_mark`].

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
    /// The mark in the accent (`#FFD23F`): buffering.
    Active,
    /// The mark in `#8E87AB`.
    Paused,
    /// The mark in `#8E87AB` with a `#FF6B7A` dot at the bottom right.
    Error,
}

impl TrayState {
    /// `(mark, dot)` colours as `0xRRGGBB`.
    fn colors(self) -> (u32, Option<u32>) {
        match self {
            TrayState::Active => (colors::ACCENT, None),
            TrayState::Paused => (colors::FG_2, None),
            TrayState::Error => (colors::FG_2, Some(colors::ERR)),
        }
    }
}

/// Samples per axis per pixel (8 x 8 = 64 coverage levels).
const SS: u32 = 8;

/// The mark's box, in units (`viewBox="0 0 24 24"`).
const BOX: f64 = 24.0;
/// Distance from the centre to each of the four points of the path, in units.
const TIP: f64 = 9.5;
/// Each quadratic curve's control point is (±CTRL, ±CTRL) from the centre.
const CTRL: f64 = 2.32;
/// Half the 2.6-unit round-joined stroke.
const STROKE_R: f64 = 1.3;
/// Straight segments per curve.
const SEGS: usize = 32;

/// The error dot: diameter 44 % of the side, centre 22 % in from the right and bottom edges, and
/// a gap of 1 unit (1/24 of the side) cut out of the mark around it.
const DOT_R: f64 = 0.22;
const DOT_C: f64 = 0.78;
const DOT_GAP: f64 = 1.0 / BOX;

/// The mark's outline: the four quadratic curves of `docs/design/mark.svg` plus everything
/// within half the stroke width of them.
///
/// The path is symmetric about both axes through the centre, so a point is folded into the
/// quadrant `x, y >= 0` (centred, y up), where the outline is a single curve from (0, TIP) via
/// (CTRL, CTRL) to (TIP, 0), flattened into [`SEGS`] segments. The curve is monotone in both
/// coordinates, so "inside the path" is "below the curve".
struct Mark {
    pts: [(f64, f64); SEGS + 1],
}

impl Mark {
    fn new() -> Mark {
        let mut pts = [(0.0, 0.0); SEGS + 1];
        for (i, p) in pts.iter_mut().enumerate() {
            let t = i as f64 / SEGS as f64;
            let (a, b, c) = ((1.0 - t) * (1.0 - t), 2.0 * (1.0 - t) * t, t * t);
            *p = (b * CTRL + c * TIP, a * TIP + b * CTRL);
        }
        Mark { pts }
    }

    /// `(x, y)` in units from the centre of the box.
    fn contains(&self, x: f64, y: f64) -> bool {
        let (u, v) = (x.abs(), y.abs());
        if u > TIP + STROKE_R || v > TIP + STROKE_R {
            return false;
        }
        if u <= TIP {
            let i = self.pts[1..].partition_point(|p| p.0 < u).min(SEGS - 1);
            let ((x0, y0), (x1, y1)) = (self.pts[i], self.pts[i + 1]);
            let f = if x1 > x0 { (u - x0) / (x1 - x0) } else { 0.0 };
            if v <= y0 + (y1 - y0) * f.clamp(0.0, 1.0) {
                return true;
            }
        }
        let r2 = STROKE_R * STROKE_R;
        self.pts.windows(2).any(|w| {
            let ((x0, y0), (x1, y1)) = (w[0], w[1]);
            let (dx, dy) = (x1 - x0, y1 - y0);
            let t = (((u - x0) * dx + (v - y0) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
            let (ex, ey) = (u - x0 - t * dx, v - y0 - t * dy);
            ex * ex + ey * ey <= r2
        })
    }
}

/// Renders the mark in `rgb`, filling a `size` x `size` box as the 24-unit box of
/// `docs/design/mark.svg`, with an optional error dot in `dot_rgb`: premultiplied BGRA,
/// `size * size * 4` bytes, top-down. Coverage is the fraction of an 8 x 8 grid of samples per
/// pixel inside each shape. Pure.
pub(crate) fn render_mark(size: u32, rgb: u32, dot_rgb: Option<u32>) -> Vec<u8> {
    let mark = Mark::new();
    let s = size as f64;
    let unit = BOX / s;
    let (dc, dr, dg) = (DOT_C * s, DOT_R * s, (DOT_R + DOT_GAP) * s);
    let (dr2, dg2) = (dr * dr, dg * dg);

    let mut out = vec![0u8; (size * size * 4) as usize];
    let total = (SS * SS) as f64;
    for py in 0..size {
        for px in 0..size {
            let (mut mark_n, mut dot_n) = (0u32, 0u32);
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
                    if mark.contains(x * unit - BOX / 2.0, y * unit - BOX / 2.0) {
                        mark_n += 1;
                    }
                }
            }
            let mark_a = mark_n as f64 / total;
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
/// The mark (ui-spec 9) fills the icon as its 24-unit box (with the stroke it spans 90 % of the
/// side, centred); the error state adds a dot of 44 % of the side touching the right and bottom
/// edges, with a 1-unit transparent gap cut out of the mark around it. The sample grid is
/// symmetric, so the mark alone is symmetric under mirroring and quarter turns.
pub fn render_icon(state: TrayState, size: u32) -> Vec<u8> {
    let (mark, dot) = state.colors();
    render_mark(size, mark, dot)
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
/// alpha, so the colour channels are divided by alpha on the way in.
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
    // An all-zero AND mask: with a 32-bpp colour bitmap the alpha channel decides transparency.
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
    fn icon_geometry_and_colours() {
        for state in [TrayState::Active, TrayState::Paused, TrayState::Error] {
            let (mark, dot) = state.colors();
            for size in [16u32, 20, 24, 32] {
                let img = render_icon(state, size);
                assert_eq!(img.len(), (size * size * 4) as usize);
                let c = size / 2;
                let last = size - 1;

                // The centre is the mark's colour, fully opaque.
                assert_eq!(px(&img, size, c, c), bgra(mark), "{state:?} {size} centre");
                assert_eq!(px(&img, size, c - 1, c - 1), bgra(mark), "{state:?} {size}");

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
                            // Four-fold symmetry: a quarter turn and a mirror image.
                            let turned = px(&img, size, last - y, x);
                            assert!(close(p, turned, 1), "{state:?} {size} turn {x},{y}");
                            let mirrored = px(&img, size, last - x, y);
                            assert!(close(p, mirrored, 1), "{state:?} {size} mirror {x},{y}");
                        }
                    }
                }

                if let Some(d) = dot {
                    // The dot's centre is 22 % in from the right and bottom edges.
                    let k = (DOT_C * size as f64).floor() as u32;
                    assert_eq!(px(&img, size, k, k), bgra(d), "{state:?} {size} dot");
                    // It touches both edges: the edge pixels in line with its centre are drawn.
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
                    for y in 0..c {
                        for x in 0..c {
                            assert_eq!(px(&img, size, x, y), px(&paused, size, x, y));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn mark_outline() {
        let m = Mark::new();
        // The four tips and the centre, inside.
        for (x, y) in [(0.0, 0.0), (0.0, 9.5), (9.5, 0.0), (0.0, -9.5), (-9.5, 0.0)] {
            assert!(m.contains(x, y), "{x},{y}");
        }
        // The stroke reaches 1.3 units past the tips, and no further.
        assert!(m.contains(0.0, 10.75));
        assert!(!m.contains(0.0, 10.85));
        assert!(m.contains(-10.75, 0.0));
        assert!(!m.contains(-10.85, 0.0));
        // On the diagonal the curve is at 3.535 units per axis; the stroke adds 1.3 units
        // (0.919 per axis).
        assert!(m.contains(4.4, 4.4));
        assert!(!m.contains(4.5, 4.5));
        // The box's corners are far outside.
        assert!(!m.contains(11.9, 11.9));
    }
}
