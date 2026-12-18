// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The tray icon image: an anti-aliased ring with an optional centre dot (ui-spec 9), rasterised
//! in software and turned into an `HICON`.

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
    /// Orange ring with an orange centre dot: buffering.
    Active,
    /// Grey ring, no dot.
    Paused,
    /// Grey ring with a red dot.
    Error,
}

impl TrayState {
    /// `(ring, dot)` colours as `0xRRGGBB`.
    fn colors(self) -> (u32, Option<u32>) {
        match self {
            TrayState::Active => (colors::ACCENT, Some(colors::ACCENT)),
            TrayState::Paused => (colors::FG_2, None),
            TrayState::Error => (colors::FG_2, Some(colors::ERR)),
        }
    }
}

/// Samples per axis per pixel (8 x 8 = 64 coverage levels).
const SS: u32 = 8;

/// Renders the icon at `size` x `size` pixels: premultiplied BGRA, `size * size * 4` bytes,
/// top-down. Pure.
///
/// Geometry at size S, centred on (S/2, S/2): ring outer radius 0.4375 S, stroke S/8, centre dot
/// radius 0.1875 S (a 14 px ring with a 2 px stroke and a 3 px dot at 16 px). Coverage is the
/// fraction of an 8 x 8 grid of samples inside each shape; the sample grid is symmetric, so the
/// image is exactly symmetric.
pub fn render_icon(state: TrayState, size: u32) -> Vec<u8> {
    let s = size as f64;
    let c = s / 2.0;
    let outer = 0.4375 * s;
    let inner = outer - s / 8.0;
    let dot = 0.1875 * s;
    let (outer2, inner2, dot2) = (outer * outer, inner * inner, dot * dot);
    let (ring_rgb, dot_rgb) = state.colors();

    let mut out = vec![0u8; (size * size * 4) as usize];
    let total = (SS * SS) as f64;
    for py in 0..size {
        for px in 0..size {
            let (mut ring_n, mut dot_n) = (0u32, 0u32);
            for sy in 0..SS {
                let dy = py as f64 + (sy as f64 + 0.5) / SS as f64 - c;
                for sx in 0..SS {
                    let dx = px as f64 + (sx as f64 + 0.5) / SS as f64 - c;
                    let d2 = dx * dx + dy * dy;
                    if d2 <= outer2 && d2 >= inner2 {
                        ring_n += 1;
                    } else if dot_rgb.is_some() && d2 <= dot2 {
                        dot_n += 1;
                    }
                }
            }
            let ring_a = ring_n as f64 / total;
            let dot_a = dot_n as f64 / total;
            let dot_rgb = dot_rgb.unwrap_or(0);
            let channel = |shift: u32| {
                let rc = ((ring_rgb >> shift) & 0xFF) as f64;
                let dc = ((dot_rgb >> shift) & 0xFF) as f64;
                (rc * ring_a + dc * dot_a).round().min(255.0) as u8
            };
            let i = ((py * size + px) * 4) as usize;
            out[i] = channel(0); // B
            out[i + 1] = channel(8); // G
            out[i + 2] = channel(16); // R
            out[i + 3] = (255.0 * (ring_a + dot_a)).round().min(255.0) as u8;
        }
    }
    out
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

    #[test]
    fn icon_geometry_and_colours() {
        for state in [TrayState::Active, TrayState::Paused, TrayState::Error] {
            let (ring, dot) = state.colors();
            for size in [16u32, 20, 24, 32] {
                let img = render_icon(state, size);
                assert_eq!(img.len(), (size * size * 4) as usize);
                let s = size as f64;
                let c = size / 2;

                // Centre.
                let centre = px(&img, size, c, c);
                match dot {
                    Some(d) => assert_eq!(centre, bgra(d), "{state:?} {size} centre"),
                    None => assert_eq!(centre, [0, 0, 0, 0], "{state:?} {size} centre"),
                }

                // The ring at 12, 3, 6 and 9 o'clock (radius = outer - stroke / 2).
                let rm = 0.4375 * s - s / 16.0;
                let row = (s / 2.0 - rm).floor() as u32;
                let far = size - 1 - row;
                for (x, y) in [(c, row), (far, c), (c, far), (row, c)] {
                    let p = px(&img, size, x, y);
                    assert!(p[3] >= 250, "{state:?} {size} ring alpha at {x},{y}: {p:?}");
                    let want = bgra(ring);
                    for k in 0..3 {
                        let expect = (want[k] as u32 * p[3] as u32 / 255) as i32;
                        assert!(
                            (p[k] as i32 - expect).abs() <= 1,
                            "{state:?} {size} ring colour"
                        );
                    }
                }

                // Corners.
                for (x, y) in [(0, 0), (size - 1, 0), (0, size - 1), (size - 1, size - 1)] {
                    assert_eq!(px(&img, size, x, y)[3], 0);
                }

                // A pixel wholly between dot and ring.
                let dot_r = 0.1875 * s;
                let inner = 0.4375 * s - s / 8.0;
                let gap = (0..size / 2)
                    .find(|&k| {
                        // Pixel (c + k, c) spans dx in [k, k+1], dy in [0, 1].
                        let min = k as f64;
                        let max = ((k as f64 + 1.0).powi(2) + 1.0).sqrt();
                        min >= dot_r && max <= inner
                    })
                    .expect("a gap pixel exists");
                assert_eq!(px(&img, size, c + gap, c)[3], 0, "{state:?} {size} gap");

                // Anti-aliasing, symmetry, premultiplication.
                assert!(
                    img.as_chunks::<4>()
                        .0
                        .iter()
                        .any(|p| p[3] > 0 && p[3] < 255)
                );
                for y in 0..size {
                    for x in 0..size {
                        let p = px(&img, size, x, y);
                        assert_eq!(p, px(&img, size, size - 1 - x, y), "mirror x");
                        assert_eq!(p, px(&img, size, x, size - 1 - y), "mirror y");
                        assert!(
                            p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3],
                            "premultiplied"
                        );
                    }
                }
            }
        }
    }
}
