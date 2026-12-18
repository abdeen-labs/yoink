// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Painting the toast with GDI (ui-spec 10). Layout at 96 DPI, scaled to the monitor's DPI:
//! accent bar x 0..3 over the full height, text from x = 16 to 16 px before the right edge,
//! line 1 in y 11..29 (13 px semibold), line 2 in y 29..45 (12 px regular).

use std::sync::OnceLock;

use windows::Win32::Foundation::{COLORREF, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateCompatibleDC, CreateFontIndirectW,
    CreateSolidBrush, DEFAULT_CHARSET, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE,
    DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, EnumFontFamiliesExW, FW_NORMAL, FW_SEMIBOLD,
    FillRect, FrameRect, HDC, LOGFONTW, OUT_DEFAULT_PRECIS, SelectObject, SetBkMode, SetTextColor,
    TEXTMETRICW, TRANSPARENT,
};

use crate::colors;
use crate::dpi::scale;
use crate::toast::ToastContent;

const FACE_PRIMARY: &str = "Segoe UI Variable Text";
const FACE_FALLBACK: &str = "Segoe UI";

pub(crate) fn colorref(rgb: u32) -> COLORREF {
    // COLORREF is 0x00BBGGRR.
    COLORREF(((rgb & 0xFF) << 16) | (rgb & 0xFF00) | ((rgb >> 16) & 0xFF))
}

/// Paints the toast's client area into `hdc` (the window's `WM_PAINT`, and tests with a memory
/// DC). `width`/`height` in device pixels, `dpi` the monitor's.
pub fn paint_toast(hdc: isize, width: i32, height: i32, dpi: u32, content: &ToastContent) {
    paint(HDC(hdc as *mut _), width, height, dpi, content, false);
}

/// As [`paint_toast`]; with `own_border` a 1 px `#363C45` frame is drawn too (used when DWM
/// refused the border colour) and the bar sits inside it.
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
    let inset = own_border as i32;
    let bar_rgb = if content.ok {
        colors::ACCENT
    } else {
        colors::ERR
    };
    let bar = RECT {
        left: inset,
        top: inset,
        right: inset + scale(3, dpi),
        bottom: height - inset,
    };
    let text_left = scale(16, dpi);
    let text_right = width - scale(16, dpi);
    let line1 = RECT {
        left: text_left,
        top: scale(11, dpi),
        right: text_right,
        bottom: scale(29, dpi),
    };
    let line2 = RECT {
        left: text_left,
        top: scale(29, dpi),
        right: text_right,
        bottom: scale(45, dpi),
    };

    // SAFETY: `hdc` is a valid DC supplied by the caller; every GDI object created here is
    // deselected and deleted before returning.
    unsafe {
        fill(hdc, &full, colors::BG_1);
        fill(hdc, &bar, bar_rgb);
        if own_border {
            let b = CreateSolidBrush(colorref(colors::LINE_2));
            FrameRect(hdc, &full, b);
            let _ = DeleteObject(b.into());
        }
        SetBkMode(hdc, TRANSPARENT);
        draw_line(
            hdc,
            &content.line1,
            line1,
            scale(13, dpi),
            true,
            colors::FG_0,
        );
        draw_line(
            hdc,
            &content.line2,
            line2,
            scale(12, dpi),
            false,
            colors::FG_1,
        );
    }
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

/// Draws one line, single line, vertically centred in `rc`, ending with an ellipsis if it does
/// not fit, clipped to `rc`.
///
/// # Safety
/// `hdc` must be a valid DC.
unsafe fn draw_line(hdc: HDC, text: &str, mut rc: RECT, px: i32, semibold: bool, rgb: u32) {
    let mut lf = LOGFONTW {
        lfHeight: -px,
        lfWeight: if semibold { FW_SEMIBOLD.0 } else { FW_NORMAL.0 } as i32,
        lfCharSet: DEFAULT_CHARSET,
        lfOutPrecision: OUT_DEFAULT_PRECIS,
        lfClipPrecision: CLIP_DEFAULT_PRECIS,
        lfQuality: CLEARTYPE_QUALITY,
        ..Default::default()
    };
    for (d, s) in lf.lfFaceName.iter_mut().zip(face_name().encode_utf16()) {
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

/// "Segoe UI Variable Text" when installed, else "Segoe UI". Looked up once.
fn face_name() -> &'static str {
    static FACE: OnceLock<&'static str> = OnceLock::new();
    FACE.get_or_init(|| {
        if font_installed(FACE_PRIMARY) {
            FACE_PRIMARY
        } else {
            log::info!("toast: {FACE_PRIMARY} not installed, using {FACE_FALLBACK}");
            FACE_FALLBACK
        }
    })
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
