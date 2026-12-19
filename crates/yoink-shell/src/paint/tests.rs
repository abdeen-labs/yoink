// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! `paint_toast` into an off-screen 32-bit DIB; pixels are read back and checked.

use std::ffi::c_void;

use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, GdiFlush, SelectObject,
};

use super::*;
use crate::toast::{TOAST_H, TOAST_W};

/// A rendered toast: `width * height` pixels as `0xRRGGBB`.
struct Image {
    w: i32,
    h: i32,
    px: Vec<u32>,
}

impl Image {
    fn at(&self, x: i32, y: i32) -> u32 {
        self.px[(y * self.w + x) as usize]
    }

    /// The brightest pixel (by channel sum) in the rectangle, and whether any differs from `bg`.
    fn brightest(&self, x0: i32, y0: i32, x1: i32, y1: i32) -> (u32, usize) {
        let mut best = 0u32;
        let mut differing = 0;
        for y in y0..y1 {
            for x in x0..x1 {
                let p = self.at(x, y);
                if p != colors::BG_1 {
                    differing += 1;
                }
                if sum(p) > sum(best) {
                    best = p;
                }
            }
        }
        (best, differing)
    }
}

fn sum(p: u32) -> u32 {
    (p >> 16 & 0xFF) + (p >> 8 & 0xFF) + (p & 0xFF)
}

fn close(a: u32, b: u32, tol: i32) -> bool {
    (0..3).all(|k| (((a >> (k * 8)) & 0xFF) as i32 - ((b >> (k * 8)) & 0xFF) as i32).abs() <= tol)
}

fn render(w: i32, h: i32, dpi: u32, content: &ToastContent) -> Image {
    render_with(w, h, |dc| paint_toast(dc.0 as isize, w, h, dpi, content))
}

fn render_with(w: i32, h: i32, draw: impl FnOnce(HDC)) -> Image {
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut c_void = std::ptr::null_mut();
    // SAFETY: a memory DC and a DIB section are created, used and freed here; the DIB holds
    // w * h 32-bit pixels at `bits`, read only after GdiFlush.
    unsafe {
        let dc = CreateCompatibleDC(None);
        assert!(!dc.is_invalid());
        let bmp = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
            .expect("CreateDIBSection");
        let old = SelectObject(dc, bmp.into());
        draw(dc);
        let _ = GdiFlush();
        let px = std::slice::from_raw_parts(bits as *const u32, (w * h) as usize)
            .iter()
            .map(|p| p & 0xFF_FFFF)
            .collect();
        SelectObject(dc, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(dc);
        Image { w, h, px }
    }
}

#[test]
fn toast_pixels() {
    let long = "An extremely long reason that will never fit on one line of a 300 pixel toast, \
                not even close, so it must end with an ellipsis";
    for dpi in [96u32, 144] {
        let w = scale(TOAST_W, dpi);
        let h = scale(TOAST_H, dpi);
        for content in [
            ToastContent::saved("Counter-Strike 2", 30.0),
            ToastContent::failed("The disk is full"),
            ToastContent::failed(long),
        ] {
            let img = render(w, h, dpi, &content);
            let mark = if content.ok {
                colors::ACCENT
            } else {
                colors::ERR
            };

            // The mark: 28 px, 16 px in, centered vertically; solid in the middle of its dome
            // (5 of the box's 24 units down with the beam on, 9.9 with it off), background in
            // the corners of its box, anti-aliased at its edge.
            let size = scale(MARK_SIZE, dpi);
            let (mx, my) = (scale(MARK_X, dpi), (h - size) / 2);
            assert_eq!(my, scale(18, dpi), "mark centered at {dpi} dpi");
            let dome = if content.ok { 50 } else { 99 };
            assert_eq!(
                img.at(mx + size / 2, my + size * dome / 240),
                mark,
                "mark ({dpi} dpi)"
            );
            // A saved clip has the beam on, a paler blend under the saucer; a failure has none.
            let under = img.at(mx + size / 2, my + size * 19 / 24);
            if content.ok {
                assert!(under != colors::BG_1 && under != mark, "beam ({dpi} dpi)");
            } else {
                assert_eq!(under, colors::BG_1, "no beam ({dpi} dpi)");
            }
            for (x, y) in [
                (mx, my),
                (mx + size - 1, my),
                (mx, my + size - 1),
                (mx + size - 1, my + size - 1),
            ] {
                assert_eq!(
                    img.at(x, y),
                    colors::BG_1,
                    "mark box corner {x},{y} ({dpi} dpi)"
                );
            }
            let blended = (mx..mx + size)
                .filter(|&x| ![colors::BG_1, mark].contains(&img.at(x, my + size / 2 - 3)))
                .count();
            assert!(blended > 0, "mark anti-aliased ({dpi} dpi)");
            // Nothing left of the mark, between the mark and the text, or in the right padding,
            // even with the long line.
            for y in 0..h {
                for x in (0..mx).chain(scale(46, dpi)..scale(TEXT_X, dpi)) {
                    assert_eq!(img.at(x, y), colors::BG_1, "gap at {x},{y} ({dpi} dpi)");
                }
                for x in (w - scale(PAD_RIGHT, dpi) + 1)..w {
                    assert_eq!(img.at(x, y), colors::BG_1, "padding at {x},{y} ({dpi} dpi)");
                }
            }
            // Above line 1 and below line 2.
            assert_eq!(img.at(w / 2, 1), colors::BG_1);
            assert_eq!(img.at(w / 2, h - 2), colors::BG_1);

            let x0 = scale(TEXT_X, dpi);
            let x1 = w - scale(PAD_RIGHT, dpi);
            let (b1, n1) = img.brightest(x0, scale(LINE1.0, dpi), x1, scale(LINE1.1, dpi));
            let (b2, n2) = img.brightest(x0, scale(LINE2.0, dpi), x1, scale(LINE2.1, dpi));
            assert!(n1 > 20 && n2 > 20, "text drawn ({n1}, {n2}) at {dpi} dpi");
            assert!(
                close(b1, colors::FG_0, 24),
                "line 1 brightest {b1:06X} at {dpi} dpi"
            );
            assert!(
                close(b2, colors::FG_1, 24),
                "line 2 brightest {b2:06X} at {dpi} dpi"
            );
            // Nothing brighter than line 2's color leaks into line 2's box.
            assert!(sum(b2) <= sum(colors::FG_1) + 3 * 24);
        }
    }
}

#[test]
fn own_border_frame() {
    let content = ToastContent::saved("Desktop", 30.0);
    let (w, h) = (TOAST_W, TOAST_H);
    let img = render_with(w, h, |dc| paint(dc, w, h, 96, &content, true));
    for x in 0..w {
        assert_eq!(img.at(x, 0), colors::LINE_2);
        assert_eq!(img.at(x, h - 1), colors::LINE_2);
    }
    for y in 0..h {
        assert_eq!(img.at(0, y), colors::LINE_2);
        assert_eq!(img.at(w - 1, y), colors::LINE_2);
    }
    for y in 1..h - 1 {
        for x in 1..MARK_X {
            assert_eq!(img.at(x, y), colors::BG_1);
        }
    }
    // The middle of the mark's dome.
    assert_eq!(
        img.at(
            MARK_X + MARK_SIZE / 2,
            (h - MARK_SIZE) / 2 + MARK_SIZE * 5 / 24
        ),
        colors::ACCENT
    );
    assert_eq!(img.h, h);
}
