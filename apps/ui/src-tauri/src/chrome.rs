// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The window's chrome (ui-spec 4, D-49). The window has no native title bar: it is built with
//! `decorations(false)` and `shadow(true)`, so Windows still draws its shadow, rounds its corners
//! and resizes it from the edges, and the page's top bar is the title bar. Windows 11 also draws
//! a 1 px border around such a window; this module gives it the colour `--line-1`.

use std::ffi::c_void;

use tauri::{Runtime, WebviewWindow};
use windows::Win32::Foundation::{COLORREF, HWND};
use windows::Win32::Graphics::Dwm::{DWMWA_BORDER_COLOR, DwmSetWindowAttribute};

/// `--line-1` (`#2A2640`, apps/ui/src/styles/tokens.css) as red, green, blue.
pub const BORDER_RGB: (u8, u8, u8) = (0x2A, 0x26, 0x40);

/// A `COLORREF` (`0x00BBGGRR`).
pub fn colorref((r, g, b): (u8, u8, u8)) -> COLORREF {
    COLORREF(u32::from(r) | (u32::from(g) << 8) | (u32::from(b) << 16))
}

/// Colours the window's 1 px system border (`DWMWA_BORDER_COLOR`). A failure is logged only:
/// the window keeps the system's border.
pub fn set_border_color<R: Runtime>(window: &WebviewWindow<R>) {
    let hwnd = match window.hwnd() {
        // Tauri's handle is from another release of the `windows` crate: same pointer.
        Ok(h) => HWND(h.0),
        Err(e) => {
            log::warn!("could not colour the window border: {e}");
            return;
        }
    };
    let color = colorref(BORDER_RGB);
    // SAFETY: `hwnd` is this process's live window; the attribute reads a COLORREF from `color`,
    // which outlives the call, and the size passed is that of a COLORREF.
    let res = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            (&raw const color).cast::<c_void>(),
            size_of::<COLORREF>() as u32,
        )
    };
    if let Err(e) = res {
        log::warn!("could not colour the window border: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn border_is_line_1_as_a_colorref() {
        // #2A2640 is 0x00BBGGRR = 0x0040262A.
        assert_eq!(colorref(BORDER_RGB).0, 0x0040_262A);
        assert_eq!(colorref((0x12, 0x34, 0x56)).0, 0x0056_3412);
    }
}
