// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Painting the toast with GDI (ui-spec 10). Layout at 96 DPI (300 x 64), scaled to the
//! monitor's DPI: the mark, 28 px, at x 16..44 and centered vertically (y 18..46), in the accent
//! with its beam on or, for a failure, in the error color with its beam off; text from x = 56 to 16 px before the right edge, the two
//! lines centered as a pair: line 1 in y 14..34 (Segoe UI Variable Display 15 px bold), line 2 in
//! y 34..50 (Segoe UI Variable Text 12 px regular). No font or image file is loaded: the mark is
//! rasterized by `icon::render_mark` and the faces are the system's.

use std::ffi::c_void;
use std::sync::OnceLock;

use windows::Win32::Foundation::{COLORREF, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
    CreateCompatibleDC, CreateFontIndirectW, CreateSolidBrush, DEFAULT_CHARSET, DIB_RGB_COLORS,
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject,
    DrawTextW, EnumFontFamiliesExW, FW_BOLD, FW_NORMAL, FillRect, FrameRect, HDC, LOGFONTW,
    OUT_DEFAULT_PRECIS, SelectObject, SetBkMode, SetDIBitsToDevice, SetTextColor, TEXTMETRICW,
    TRANSPARENT,
};

use crate::colors;
use crate::dpi::scale;
use crate::icon::render_mark;
use crate::toast::ToastContent;

/// Line 1's face.
const FACE_DISPLAY: &str = "Segoe UI Variable Display";
/// Line 2's face.
const FACE_TEXT: &str = "Segoe UI Variable Text";
/// Used for either when the Segoe UI Variable family is missing.
const FACE_FALLBACK: &str = "Segoe UI";

/// Layout at 96 DPI.
const MARK_X: i32 = 16;
const MARK_SIZE: i32 = 28;
const TEXT_X: i32 = 56;
const PAD_RIGHT: i32 = 16;
const LINE1: (i32, i32) = (14, 34);
const LINE2: (i32, i32) = (34, 50);
const LINE1_PX: i32 = 15;
const LINE2_PX: i32 = 12;

pub(crate) fn colorref(rgb: u32) -> COLORREF {
    // COLORREF is 0x00BBGGRR.
    COLORREF(((rgb & 0xFF) << 16) | (rgb & 0xFF00) | ((rgb >> 16) & 0xFF))
}

/// Paints the toast's client area into `hdc` (the window's `WM_PAINT`, and tests with a memory
/// DC). `width`/`height` in device pixels, `dpi` the monitor's.
pub fn paint_toast(hdc: isize, width: i32, height: i32, dpi: u32, content: &ToastContent) {
    paint(HDC(hdc as *mut _), width, height, dpi, content, false);
}

/// As [`paint_toast`]; with `own_border` a 1 px `#3F3960` frame is drawn too (used when DWM
/// refused the border color).
pub(crate) fn paint(
    hdc: HDC,
    width: i32,
    height: i32,
    dpi: u32,
    content: &ToastContent,
    own_border: bool,
) {
    let full = RECT {
        left: 0,
        top: 0,
        right: width,
        bottom: height,
    };
    let mark_rgb = if content.ok {
        colors::ACCENT
    } else {
        colors::ERR
    };
    let mark_size = scale(MARK_SIZE, dpi);
    let mark_x = scale(MARK_X, dpi);
    let mark_y = (height - mark_size) / 2;
    let text_left = scale(TEXT_X, dpi);
    let text_right = width - scale(PAD_RIGHT, dpi);
    let line = |(top, bottom): (i32, i32)| RECT {
        left: text_left,
        top: scale(top, dpi),
        right: text_right,
        bottom: scale(bottom, dpi),
    };

    // SAFETY: `hdc` is a valid DC supplied by the caller; every GDI object created here is
    // deselected and deleted before returning.
    unsafe {
        fill(hdc, &full, colors::BG_1);
        if own_border {
            let b = CreateSolidBrush(colorref(colors::LINE_2));
            FrameRect(hdc, &full, b);
            let _ = DeleteObject(b.into());
        }
        draw_mark(hdc, mark_x, mark_y, mark_size, mark_rgb, content.ok);
        SetBkMode(hdc, TRANSPARENT);
        draw_line(
            hdc,
            &content.line1,
            line(LINE1),
            scale(LINE1_PX, dpi),
            Font::Display,
            colors::FG_0,
        );
        draw_line(
            hdc,
            &content.line2,
            line(LINE2),
            scale(LINE2_PX, dpi),
            Font::Text,
            colors::FG_1,
        );
    }
}

/// Draws the mark, `size` x `size` device pixels with its top-left at `(x, y)`, in `rgb`, with
/// its beam on or off, blended in software onto the toast's opaque background.
///
/// # Safety
/// `hdc` must be a valid DC.
unsafe fn draw_mark(hdc: HDC, x: i32, y: i32, size: i32, rgb: u32, beam: bool) {
    if size <= 0 {
        return;
    }
    // Premultiplied BGRA; turned into opaque pixels over the background, in place.
    let mut px = render_mark(size as u32, rgb, beam, None);
    for p in px.as_chunks_mut::<4>().0 {
        let inv = 255 - p[3] as u32;
        for (k, c) in p[..3].iter_mut().enumerate() {
            let bg = (colors::BG_1 >> (8 * k)) & 0xFF;
            *c = (*c as u32 + (bg * inv + 127) / 255).min(255) as u8;
        }
        p[3] = 255;
    }
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            biHeight: -size, // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: the caller guarantees `hdc`; `px` holds exactly size * size 32-bit pixels as
    // described by `bmi` and outlives the synchronous call.
    unsafe {
        SetDIBitsToDevice(
            hdc,
            x,
            y,
            size as u32,
            size as u32,
            0,
            0,
            0,
            size as u32,
            px.as_ptr() as *const c_void,
            &bmi,
            DIB_RGB_COLORS,
        );
    }
}

/// Which of the toast's two fonts.
#[derive(Clone, Copy)]
enum Font {
    /// Line 1: Segoe UI Variable Display, bold.
    Display,
    /// Line 2: Segoe UI Variable Text, regular.
    Text,
}

/// Fills `rc` with `rgb`.
///
/// # Safety
/// `hdc` must be a valid DC.
unsafe fn fill(hdc: HDC, rc: &RECT, rgb: u32) {
    // SAFETY: the caller guarantees `hdc`; the brush is deleted after use.
    unsafe {
        let b = CreateSolidBrush(colorref(rgb));
        FillRect(hdc, rc, b);
        let _ = DeleteObject(b.into());
    }
}

/// Draws one line, single line, vertically centered in `rc`, ending with an ellipsis if it does
/// not fit, clipped to `rc`.
///
/// # Safety
/// `hdc` must be a valid DC.
unsafe fn draw_line(hdc: HDC, text: &str, mut rc: RECT, px: i32, font: Font, rgb: u32) {
    let (face, weight) = match font {
        Font::Display => (display_face(), FW_BOLD),
        Font::Text => (text_face(), FW_NORMAL),
    };
    let mut lf = LOGFONTW {
        lfHeight: -px,
        lfWeight: weight.0 as i32,
        lfCharSet: DEFAULT_CHARSET,
        lfOutPrecision: OUT_DEFAULT_PRECIS,
        lfClipPrecision: CLIP_DEFAULT_PRECIS,
        lfQuality: CLEARTYPE_QUALITY,
        ..Default::default()
    };
    for (d, s) in lf.lfFaceName.iter_mut().zip(face.encode_utf16()) {
        *d = s;
    }
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    if wide.is_empty() {
        return;
    }
    // SAFETY: the caller guarantees `hdc`; the font is selected out and deleted after use, and
    // `wide` / `rc` are valid for DrawTextW (which may modify neither without DT_MODIFYSTRING).
    unsafe {
        let font = CreateFontIndirectW(&lf);
        let old = SelectObject(hdc, font.into());
        SetTextColor(hdc, colorref(rgb));
        DrawTextW(
            hdc,
            &mut wide,
            &mut rc,
            DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        SelectObject(hdc, old);
        let _ = DeleteObject(font.into());
    }
}

/// "Segoe UI Variable Display" when installed, else "Segoe UI". Looked up once.
fn display_face() -> &'static str {
    static FACE: OnceLock<&'static str> = OnceLock::new();
    FACE.get_or_init(|| installed_or_fallback(FACE_DISPLAY))
}

/// "Segoe UI Variable Text" when installed, else "Segoe UI". Looked up once.
fn text_face() -> &'static str {
    static FACE: OnceLock<&'static str> = OnceLock::new();
    FACE.get_or_init(|| installed_or_fallback(FACE_TEXT))
}

fn installed_or_fallback(face: &'static str) -> &'static str {
    if font_installed(face) {
        face
    } else {
        log::info!("toast: {face} not installed, using {FACE_FALLBACK}");
        FACE_FALLBACK
    }
}

fn font_installed(face: &str) -> bool {
    unsafe extern "system" fn found(
        _lf: *const LOGFONTW,
        _tm: *const TEXTMETRICW,
        _kind: u32,
        lparam: LPARAM,
    ) -> i32 {
        // SAFETY: lParam is the address of the `bool` below, alive for the enumeration.
        unsafe { *(lparam.0 as *mut bool) = true };
        0 // stop
    }
    let mut lf = LOGFONTW {
        lfCharSet: DEFAULT_CHARSET,
        ..Default::default()
    };
    for (d, s) in lf.lfFaceName.iter_mut().zip(face.encode_utf16()) {
        *d = s;
    }
    let mut hit = false;
    // SAFETY: a memory DC is created and deleted here; `hit` outlives the synchronous
    // enumeration that writes it.
    unsafe {
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return false;
        }
        EnumFontFamiliesExW(
            dc,
            &lf,
            Some(found),
            LPARAM(&mut hit as *mut bool as isize),
            0,
        );
        let _ = DeleteDC(dc);
    }
    hit
}

#[cfg(test)]
mod tests;
