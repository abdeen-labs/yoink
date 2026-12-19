// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The "Yoinked!" toast (ui-spec 10, architecture 11.3, D-17): a small opaque popup that
//! never takes focus, lets clicks through to whatever is under it (layered + transparent, alpha
//! 255), is excluded from capture, and hides itself after 1.8 s with a one-shot timer. Created
//! once (hidden) and reused.

use std::cell::RefCell;
use std::ffi::c_void;
use std::marker::PhantomData;

use windows::Win32::Foundation::{
    COLORREF, ERROR_CLASS_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, RECT, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUNDSMALL, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetMonitorInfoW, HMONITOR, InvalidateRect, MONITORINFO, PAINTSTRUCT,
    UpdateWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetClientRect,
    GetWindowDisplayAffinity, GetWindowLongPtrW, HTTRANSPARENT, HWND_TOPMOST, IsWindowVisible,
    KillTimer, LWA_ALPHA, MA_NOACTIVATE, RegisterClassExW, SW_HIDE, SW_SHOWNOACTIVATE,
    SWP_NOACTIVATE, SetLayeredWindowAttributes, SetTimer, SetWindowDisplayAffinity,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, WDA_EXCLUDEFROMCAPTURE, WM_DPICHANGED,
    WM_ERASEBKGND, WM_MOUSEACTIVATE, WM_NCHITTEST, WM_PAINT, WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use crate::colors;
use crate::dpi::{PerMonitorScope, monitor_dpi, primary_monitor, scale};
use crate::error::{ResultExt, ShellError};
use crate::paint;

/// What the toast says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToastContent {
    /// The mark in the accent with its beam on (saved) or in the error color with its beam off
    /// (failed).
    pub ok: bool,
    /// Line 1, 15 px bold.
    pub line1: String,
    /// Line 2, 12 px regular.
    pub line2: String,
}

impl ToastContent {
    /// "Yoinked!" / `Counter-Strike 2 · 0:30`. The duration is rounded to whole seconds.
    pub fn saved(game_or_desktop: &str, duration_s: f64) -> ToastContent {
        let secs = if duration_s.is_finite() && duration_s > 0.0 {
            duration_s.round() as u64
        } else {
            0
        };
        ToastContent {
            ok: true,
            line1: "Yoinked!".to_owned(),
            line2: format!("{game_or_desktop} · {}:{:02}", secs / 60, secs % 60),
        }
    }

    /// "Couldn't save the clip" / the reason.
    pub fn failed(reason: &str) -> ToastContent {
        ToastContent {
            ok: false,
            line1: "Couldn't save the clip".to_owned(),
            line2: reason.to_owned(),
        }
    }
}

/// What [`Toast::show`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastOutcome {
    /// The toast is visible.
    Shown,
    /// An exclusive-fullscreen game is running; showing a window would minimize it.
    SkippedFullscreen,
    /// `WDA_EXCLUDEFROMCAPTURE` did not stick; the toast would end up in clips.
    SkippedNotExcluded,
    /// A system call failed (logged).
    Failed,
}

/// The toast's size at 96 DPI (ui-spec 10).
pub(crate) const TOAST_W: i32 = 300;
pub(crate) const TOAST_H: i32 = 64;

/// Where the toast goes, pure: 300 x 64 logical pixels, 24 px from the right and bottom edges of
/// `work`, scaled to `dpi`. `work` and the result are `(left, top, right, bottom)` in physical
/// pixels.
pub fn toast_rect(work: (i32, i32, i32, i32), dpi: u32) -> (i32, i32, i32, i32) {
    let (w, h, m) = (scale(TOAST_W, dpi), scale(TOAST_H, dpi), scale(24, dpi));
    let right = work.2 - m;
    let bottom = work.3 - m;
    (right - w, bottom - h, right, bottom)
}

/// State the window procedure reads when painting.
struct Shared {
    content: ToastContent,
    dpi: u32,
    /// DWM refused the border color: paint the border ourselves.
    own_border: bool,
}

const TIMER_ID: usize = 1;

/// The toast window. Must be used on the thread that created it, which must pump messages.
pub struct Toast {
    hwnd: HWND,
    shared: Box<RefCell<Shared>>,
    /// HRESULTs of the corner-preference and border-color calls (0 = accepted).
    dwm_results: (u32, u32),
    _not_send: PhantomData<*const ()>,
}

impl Toast {
    /// How long the toast stays visible.
    pub const VISIBLE_MS: u32 = 1800;

    /// Creates the hidden window on the calling thread (which must pump messages).
    pub fn new() -> Result<Toast, ShellError> {
        let _scope = PerMonitorScope::enter();
        // SAFETY: handle of this executable.
        let instance = unsafe { GetModuleHandleW(PCWSTR::null()) }.ctx("GetModuleHandleW")?;
        let class = w!("YoinkToast");
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: class,
            ..Default::default()
        };
        // SAFETY: `wc` is fully initialized and its strings are static. Registering twice
        // (a second Toast in the process) fails with ERROR_CLASS_ALREADY_EXISTS, which is fine.
        if unsafe { RegisterClassExW(&wc) } == 0 {
            // SAFETY: plain call.
            let err = unsafe { GetLastError() };
            if err != ERROR_CLASS_ALREADY_EXISTS {
                return Err(ShellError::Windows {
                    context: "RegisterClassExW",
                    source: err.into(),
                });
            }
        }
        // SAFETY: the class is registered; the window is created hidden.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOOLWINDOW
                    | WS_EX_LAYERED
                    | WS_EX_TRANSPARENT,
                class,
                w!("Yoink"),
                WS_POPUP,
                0,
                0,
                scale(TOAST_W, 96),
                scale(TOAST_H, 96),
                None,
                None,
                Some(instance.into()),
                None,
            )
        }
        .ctx("CreateWindowExW")?;

        // Layered + transparent makes the window click-through for every program's windows
        // (HTTRANSPARENT alone only passes clicks to windows of this thread). Fully opaque, so
        // plain GDI painting in WM_PAINT, with ClearType on the opaque background, still applies.
        // SAFETY: our own layered window.
        if let Err(e) = unsafe { SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA) } {
            log::warn!("toast: SetLayeredWindowAttributes failed: {e}");
        }

        let corner = DWMWCP_ROUNDSMALL;
        // SAFETY: `corner` is a 4-byte DWM_WINDOW_CORNER_PREFERENCE that outlives the call.
        let corner_hr = hresult(unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &corner as *const _ as *const c_void,
                size_of_val(&corner) as u32,
            )
        });
        if corner_hr != 0 {
            log::warn!("toast: DWMWA_WINDOW_CORNER_PREFERENCE refused: 0x{corner_hr:08X}");
        }
        let border = paint::colorref(colors::LINE_2);
        // SAFETY: `border` is a 4-byte COLORREF that outlives the call.
        let border_hr = hresult(unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_BORDER_COLOR,
                &border as *const _ as *const c_void,
                size_of_val(&border) as u32,
            )
        });
        let own_border = border_hr != 0;
        if own_border {
            log::warn!("toast: DWMWA_BORDER_COLOR refused (0x{border_hr:08X}); drawing the border");
        }
        // SAFETY: our own top-level window. Checked again (read back) before every show.
        if let Err(e) = unsafe { SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) } {
            log::warn!("toast: SetWindowDisplayAffinity failed at creation: {e}");
        }

        let shared = Box::new(RefCell::new(Shared {
            content: ToastContent::saved("", 0.0),
            dpi: 96,
            own_border,
        }));
        // SAFETY: the pointer stays valid until Drop clears it before destroying the window.
        unsafe {
            SetWindowLongPtrW(
                hwnd,
                GWLP_USERDATA,
                &*shared as *const RefCell<Shared> as isize,
            )
        };
        Ok(Toast {
            hwnd,
            shared,
            dwm_results: (corner_hr, border_hr),
            _not_send: PhantomData,
        })
    }

    /// Shows the toast on `monitor` (an HMONITOR; 0 = primary): repositions, repaints and
    /// restarts the 1.8 s timer. A toast already visible is replaced.
    pub fn show(&mut self, monitor: isize, content: &ToastContent) -> ToastOutcome {
        let _scope = PerMonitorScope::enter();
        // SAFETY: plain call.
        if let Ok(state) = unsafe { SHQueryUserNotificationState() }
            && state == QUNS_RUNNING_D3D_FULL_SCREEN
        {
            log::info!("toast: skipped, an exclusive-fullscreen application is running");
            self.hide();
            return ToastOutcome::SkippedFullscreen;
        }
        let monitor = if monitor == 0 {
            primary_monitor()
        } else {
            HMONITOR(monitor as *mut _)
        };
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: `mi` is a valid MONITORINFO with cbSize set; a stale handle just fails.
        if !unsafe { GetMonitorInfoW(monitor, &mut mi) }.as_bool() {
            log::warn!("toast: GetMonitorInfoW failed");
            return ToastOutcome::Failed;
        }
        let dpi = monitor_dpi(monitor);
        let w = mi.rcWork;
        let (l, t, r, b) = toast_rect((w.left, w.top, w.right, w.bottom), dpi);

        if !self.excluded() {
            // SAFETY: our own top-level window.
            let _ = unsafe { SetWindowDisplayAffinity(self.hwnd, WDA_EXCLUDEFROMCAPTURE) };
            if !self.excluded() {
                log::warn!("toast: WDA_EXCLUDEFROMCAPTURE did not stick; not showing it");
                self.hide();
                return ToastOutcome::SkippedNotExcluded;
            }
        }

        {
            let mut s = self.shared.borrow_mut();
            s.content = content.clone();
            s.dpi = dpi;
        }
        // SAFETY: our own window, on its thread; no activation, no focus change.
        unsafe {
            if let Err(e) = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                l,
                t,
                r - l,
                b - t,
                SWP_NOACTIVATE,
            ) {
                log::warn!("toast: SetWindowPos failed: {e}");
                return ToastOutcome::Failed;
            }
            let _ = InvalidateRect(Some(self.hwnd), None, false);
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            let _ = UpdateWindow(self.hwnd);
            // Re-arming the same id replaces a running timer.
            if SetTimer(Some(self.hwnd), TIMER_ID, Self::VISIBLE_MS, None) == 0 {
                log::warn!("toast: SetTimer failed; hiding at once");
                self.hide();
                return ToastOutcome::Failed;
            }
        }
        ToastOutcome::Shown
    }

    /// Hides the toast now.
    pub fn hide(&mut self) {
        hide_window(self.hwnd);
    }

    /// The toast is on screen.
    pub fn is_visible(&self) -> bool {
        // SAFETY: plain call on our window.
        unsafe { IsWindowVisible(self.hwnd) }.as_bool()
    }

    /// The window handle. For tests.
    #[doc(hidden)]
    pub fn hwnd(&self) -> isize {
        self.hwnd.0 as isize
    }

    /// HRESULTs of `DWMWA_WINDOW_CORNER_PREFERENCE` and `DWMWA_BORDER_COLOR` at creation
    /// (0 = S_OK). For tests.
    #[doc(hidden)]
    pub fn dwm_results(&self) -> (u32, u32) {
        self.dwm_results
    }

    fn excluded(&self) -> bool {
        let mut a = 0u32;
        // SAFETY: `a` is a valid, writable u32.
        unsafe { GetWindowDisplayAffinity(self.hwnd, &mut a) }.is_ok()
            && a == WDA_EXCLUDEFROMCAPTURE.0
    }
}

impl Drop for Toast {
    fn drop(&mut self) {
        // SAFETY: our window, on its thread. The user-data pointer is cleared before the window
        // (which could still receive messages) is destroyed and before `shared` is freed.
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_ID);
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

/// The HRESULT of a call as `u32` (0 = success).
fn hresult(r: windows::core::Result<()>) -> u32 {
    r.err().map_or(0, |e| e.code().0 as u32)
}

fn hide_window(hwnd: HWND) {
    // SAFETY: plain calls on our window.
    unsafe {
        let _ = KillTimer(Some(hwnd), TIMER_ID);
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => LRESULT(1),
        // Size and position are set on every show from the target monitor's DPI.
        WM_DPICHANGED => LRESULT(0),
        WM_TIMER if wp.0 == TIMER_ID => {
            hide_window(hwnd);
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            // SAFETY: WM_PAINT on our window; BeginPaint/EndPaint pair. The user-data pointer is
            // null or points to the live `Shared` owned by the Toast (see Toast::new / Drop), and
            // no borrow_mut is outstanding while messages are dispatched.
            unsafe {
                let hdc = BeginPaint(hwnd, &mut ps);
                let shared = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<Shared>;
                let mut rc = RECT::default();
                if !hdc.is_invalid()
                    && !shared.is_null()
                    && GetClientRect(hwnd, &mut rc).is_ok()
                    && let Ok(s) = (*shared).try_borrow()
                {
                    paint::paint(hdc, rc.right, rc.bottom, s.dpi, &s.content, s.own_border);
                }
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        // SAFETY: default handling for everything else.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content() {
        let s = ToastContent::saved("Counter-Strike 2", 30.0);
        assert!(s.ok);
        assert_eq!(s.line1, "Yoinked!");
        assert_eq!(s.line2, "Counter-Strike 2 · 0:30");
        assert_eq!(ToastContent::saved("Desktop", 29.6).line2, "Desktop · 0:30");
        assert_eq!(ToastContent::saved("Desktop", 65.0).line2, "Desktop · 1:05");
        assert_eq!(
            ToastContent::saved("Desktop", 600.0).line2,
            "Desktop · 10:00"
        );
        assert_eq!(
            ToastContent::saved("Desktop", f64::NAN).line2,
            "Desktop · 0:00"
        );
        let f = ToastContent::failed("The disk is full");
        assert!(!f.ok);
        assert_eq!(f.line1, "Couldn't save the clip");
        assert_eq!(f.line2, "The disk is full");
    }

    #[test]
    fn rect() {
        let work = (0, 0, 1920, 1040);
        assert_eq!(
            toast_rect(work, 96),
            (1920 - 24 - 300, 1040 - 24 - 64, 1896, 1016)
        );
        // 150 %: 450 x 96, 36 px margin.
        let (l, t, r, b) = toast_rect((0, 0, 3840, 2088), 144);
        assert_eq!((r - l, b - t), (450, 96));
        assert_eq!((r, b), (3840 - 36, 2088 - 36));
        // 200 %: 600 x 128, 48 px margin.
        let (l, t, r, b) = toast_rect((0, 0, 3840, 2088), 192);
        assert_eq!((r - l, b - t, r, b), (600, 128, 3840 - 48, 2088 - 48));
        // A secondary monitor left of and above the primary, taskbar at the top.
        let (l, t, r, b) = toast_rect((-2560, -1400, 0, -40), 96);
        assert_eq!((l, t, r, b), (-24 - 300, -40 - 24 - 64, -24, -64));
    }
}
