// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The notification-area icon (ui-spec 9): add, update, re-add after an Explorer restart, decode
//! its callback messages, remove on drop.

use std::marker::PhantomData;

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::HiDpi::GetSystemMetricsForDpi;
use windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION,
    NIN_SELECT, NOTIFY_ICON_MESSAGE, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, RegisterWindowMessageW, SM_CXSMICON, WM_CONTEXTMENU, WM_LBUTTONDBLCLK,
    WM_LBUTTONUP, WM_RBUTTONUP,
};
use windows::core::w;

use crate::dpi::{PerMonitorScope, monitor_dpi, primary_monitor};
use crate::error::ShellError;
use crate::icon::{IconCache, TrayState};

/// `szTip` holds 128 UTF-16 units including the terminating NUL.
const TIP_MAX_UNITS: usize = 127;
/// The icon's id within the owning window.
const ICON_ID: u32 = 1;
/// `NIN_KEYSELECT` (`NIN_SELECT | NINF_KEY`): Space or Enter on the focused icon.
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;

/// Builds the tooltip: `Yoink: <line1>`, plus `warning` on a second line. Cut to 127 UTF-16
/// units on a character boundary, ending with `…` when cut. Pure.
pub fn tooltip_text(line1: &str, warning: Option<&str>) -> String {
    let mut full = format!("Yoink: {line1}");
    if let Some(w) = warning.filter(|w| !w.is_empty()) {
        full.push('\n');
        full.push_str(w);
    }
    fit_tip(&full)
}

/// What a click on the icon asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayEvent {
    /// Left click, double-click or keyboard select: open the app window.
    Open,
    /// Context menu requested; anchor in screen coordinates.
    Menu {
        /// Anchor x (physical pixels).
        x: i32,
        /// Anchor y (physical pixels).
        y: i32,
    },
}

/// `RegisterWindowMessageW("TaskbarCreated")`: sent to top-level windows when Explorer (re)starts.
pub fn taskbar_created_message() -> u32 {
    // SAFETY: plain call with a static NUL-terminated string.
    unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) }
}

/// The tray icon. Must be used on the thread that owns its window. Dropping it removes the icon
/// and destroys its `HICON`s.
pub struct TrayIcon {
    hwnd: HWND,
    callback_msg: u32,
    /// The state and tooltip asked for last.
    state: TrayState,
    tooltip: String,
    /// The last change of `state` or `tooltip` did not reach the shell (`NIM_MODIFY` failed).
    dirty: bool,
    size: u32,
    icons: IconCache,
    /// `NIM_SETVERSION` to version 4 succeeded: callbacks use the version 4 layout.
    v4: bool,
    /// `GetDoubleClickTime()`, read once at `add`.
    double_click_ms: u64,
    /// When the last `Open` was seen (`GetTickCount64` ms).
    last_open_ms: Option<u64>,
    /// `Shell_NotifyIconW` calls made, for tests.
    calls: u64,
    _not_send: PhantomData<*const ()>,
}

impl TrayIcon {
    /// Adds the icon. `hwnd` receives `callback_msg` for mouse events. Must be called on the
    /// thread that owns `hwnd`.
    pub fn add(
        hwnd: isize,
        callback_msg: u32,
        state: TrayState,
        tooltip: &str,
    ) -> Result<TrayIcon, ShellError> {
        let mut t = TrayIcon {
            hwnd: HWND(hwnd as *mut _),
            callback_msg,
            state,
            tooltip: tooltip.to_owned(),
            dirty: true,
            size: small_icon_size(),
            icons: IconCache::default(),
            v4: false,
            // SAFETY: plain call.
            double_click_ms: unsafe { GetDoubleClickTime() } as u64,
            last_open_ms: None,
            calls: 0,
            _not_send: PhantomData,
        };
        t.add_now()?;
        Ok(t)
    }

    /// Changes icon and tooltip; does nothing (no system call) when both are unchanged and the
    /// last change reached the shell. A failed change is tried again by the next call, even
    /// with the same state and tooltip.
    pub fn update(&mut self, state: TrayState, tooltip: &str) -> Result<(), ShellError> {
        if !must_modify(self.dirty, (self.state, &self.tooltip), (state, tooltip)) {
            return Ok(());
        }
        self.state = state;
        self.tooltip.clear();
        self.tooltip.push_str(tooltip);
        // Until the shell has it, what it shows is not what `state` and `tooltip` say.
        self.dirty = true;
        let data = self.data()?;
        self.notify(NIM_MODIFY, &data, "Shell_NotifyIconW(NIM_MODIFY)")?;
        self.dirty = false;
        Ok(())
    }

    /// Adds the icon again after Explorer restarted (`TaskbarCreated`). Also picks up a changed
    /// small-icon size (DPI change).
    pub fn re_add(&mut self) -> Result<(), ShellError> {
        self.size = small_icon_size();
        // The old icon is normally gone with the old Explorer; delete it anyway in case it is not.
        let data = self.base_data();
        // SAFETY: `data` is a valid NOTIFYICONDATAW identifying our icon.
        let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &data) };
        self.calls += 1;
        self.add_now()
    }

    /// Decodes a `callback_msg` message (its `wParam` and `lParam`). One click or double-click
    /// opens the app once: an `Open` less than the double-click time after the previous one is
    /// dropped.
    pub fn decode(&mut self, wparam: usize, lparam: isize) -> Option<TrayEvent> {
        let ev = decode_callback(self.v4, wparam, lparam, cursor_pos);
        // SAFETY: plain call.
        let now = unsafe { GetTickCount64() };
        debounce_open(&mut self.last_open_ms, ev, now, self.double_click_ms)
    }

    /// Number of `Shell_NotifyIconW` calls made so far. For tests.
    #[doc(hidden)]
    pub fn system_calls(&self) -> u64 {
        self.calls
    }

    fn add_now(&mut self) -> Result<(), ShellError> {
        let mut data = self.data()?;
        self.notify(NIM_ADD, &data, "Shell_NotifyIconW(NIM_ADD)")?;
        // The icon now shows the latest state and tooltip.
        self.dirty = false;
        data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        // SAFETY: `data` is a valid NOTIFYICONDATAW identifying our icon.
        self.v4 = unsafe { Shell_NotifyIconW(NIM_SETVERSION, &data) }.as_bool();
        self.calls += 1;
        if !self.v4 {
            log::warn!("tray: NOTIFYICON_VERSION_4 refused; using the legacy callback layout");
        }
        Ok(())
    }

    fn notify(
        &mut self,
        msg: NOTIFY_ICON_MESSAGE,
        data: &NOTIFYICONDATAW,
        what: &'static str,
    ) -> Result<(), ShellError> {
        self.calls += 1;
        // SAFETY: `data` is a fully initialized NOTIFYICONDATAW with cbSize set.
        if unsafe { Shell_NotifyIconW(msg, data) }.as_bool() {
            Ok(())
        } else {
            Err(ShellError::Failed(what))
        }
    }

    fn base_data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: ICON_ID,
            ..Default::default()
        }
    }

    fn data(&mut self) -> Result<NOTIFYICONDATAW, ShellError> {
        let mut d = self.base_data();
        d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        d.uCallbackMessage = self.callback_msg;
        d.hIcon = self.icons.get(self.state, self.size)?;
        let tip = fit_tip(&self.tooltip);
        for (dst, src) in d.szTip.iter_mut().zip(tip.encode_utf16()) {
            *dst = src;
        }
        Ok(d)
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        let data = self.base_data();
        // SAFETY: `data` identifies our icon; the HICONs are destroyed after it is removed.
        let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &data) };
    }
}

/// Whether [`TrayIcon::update`] must call the shell: the wanted state or tooltip differs from
/// the last one asked for, or that one never reached the shell (`dirty`). Pure.
fn must_modify(dirty: bool, last: (TrayState, &str), want: (TrayState, &str)) -> bool {
    dirty || last != want
}

/// `s` cut to 127 UTF-16 units on a character boundary, ending with `…` when cut.
fn fit_tip(s: &str) -> String {
    if s.encode_utf16().count() <= TIP_MAX_UNITS {
        return s.to_owned();
    }
    let mut out = String::new();
    let mut units = 0;
    for ch in s.chars() {
        if units + ch.len_utf16() > TIP_MAX_UNITS - 1 {
            break;
        }
        units += ch.len_utf16();
        out.push(ch);
    }
    out.push('…');
    out
}

/// Decodes a tray callback. With version 4 (`v4`), LOWORD(lParam) is the event, HIWORD(lParam)
/// the icon id and wParam the anchor point; a right click sends WM_RBUTTONUP and then
/// WM_CONTEXTMENU, so only the latter opens the menu. In the legacy layout lParam is the mouse
/// message and there is no anchor, so right button up opens the menu at the cursor.
fn decode_callback(
    v4: bool,
    wparam: usize,
    lparam: isize,
    cursor: impl FnOnce() -> (i32, i32),
) -> Option<TrayEvent> {
    if v4 {
        let x = (wparam & 0xFFFF) as u16 as i16 as i32;
        let y = ((wparam >> 16) & 0xFFFF) as u16 as i16 as i32;
        match (lparam as u32) & 0xFFFF {
            WM_LBUTTONUP | WM_LBUTTONDBLCLK | NIN_KEYSELECT => Some(TrayEvent::Open),
            WM_CONTEXTMENU => Some(TrayEvent::Menu { x, y }),
            _ => None,
        }
    } else {
        match lparam as u32 {
            WM_LBUTTONUP | WM_LBUTTONDBLCLK => Some(TrayEvent::Open),
            WM_RBUTTONUP | WM_CONTEXTMENU => {
                let (x, y) = cursor();
                Some(TrayEvent::Menu { x, y })
            }
            _ => None,
        }
    }
}

/// Drops an `Open` that follows the previous `Open` (shown or dropped) by less than
/// `interval_ms`, so the up / double-click / up of one double-click, or a repeated Enter, opens
/// once. Other events pass unchanged.
fn debounce_open(
    last_open_ms: &mut Option<u64>,
    ev: Option<TrayEvent>,
    now_ms: u64,
    interval_ms: u64,
) -> Option<TrayEvent> {
    if ev != Some(TrayEvent::Open) {
        return ev;
    }
    let previous = last_open_ms.replace(now_ms);
    match previous {
        Some(p) if now_ms.saturating_sub(p) < interval_ms => None,
        _ => ev,
    }
}

fn cursor_pos() -> (i32, i32) {
    let mut p = POINT::default();
    // SAFETY: `p` is a valid, writable POINT.
    let _ = unsafe { GetCursorPos(&mut p) };
    (p.x, p.y)
}

/// `SM_CXSMICON` at the primary monitor's DPI.
fn small_icon_size() -> u32 {
    let _scope = PerMonitorScope::enter();
    let dpi = monitor_dpi(primary_monitor());
    // SAFETY: plain call.
    let s = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, dpi) };
    if s > 0 { s as u32 } else { 16 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tooltip_lines_and_cut() {
        assert_eq!(
            tooltip_text("buffering 30 s · 1080p60", None),
            "Yoink: buffering 30 s · 1080p60"
        );
        assert_eq!(tooltip_text("paused", Some("")), "Yoink: paused");
        assert_eq!(
            tooltip_text("paused", Some("Alt+F8 is in use by another app")),
            "Yoink: paused\nAlt+F8 is in use by another app"
        );

        // Exactly 127 units: kept.
        let exact = "a".repeat(127 - 7);
        assert_eq!(tooltip_text(&exact, None).encode_utf16().count(), 127);
        assert!(!tooltip_text(&exact, None).ends_with('…'));

        // A non-BMP character (2 units) straddling the limit is dropped whole.
        for pad in 115..122 {
            let line = format!("{}🎮{}", "b".repeat(pad), "c".repeat(20));
            let t = tooltip_text(&line, Some("warning"));
            let units = t.encode_utf16().count();
            assert!(units <= 127, "{pad}: {units}");
            assert!(t.ends_with('…'));
            assert!(t.starts_with("Yoink: "));
            // Still valid UTF-16 (no lone surrogate) by construction; and no lost prefix.
            assert_eq!(
                String::from_utf16(&t.encode_utf16().collect::<Vec<_>>()).unwrap(),
                t
            );
            assert!(units >= 125, "{pad}: cut too much ({units})");
        }
    }

    #[test]
    fn decode_v4_and_legacy() {
        let no_cursor = || -> (i32, i32) { panic!("cursor not needed in v4") };
        let lp = |event: u32| ((ICON_ID << 16) | event) as isize;
        // Anchor (-10, 1200): a monitor left of the primary.
        let wp = ((1200u32 << 16) | (-10i16 as u16 as u32)) as usize;
        assert_eq!(
            decode_callback(true, wp, lp(WM_LBUTTONUP), no_cursor),
            Some(TrayEvent::Open)
        );
        assert_eq!(
            decode_callback(true, wp, lp(WM_LBUTTONDBLCLK), no_cursor),
            Some(TrayEvent::Open)
        );
        assert_eq!(
            decode_callback(true, wp, lp(NIN_KEYSELECT), no_cursor),
            Some(TrayEvent::Open)
        );
        assert_eq!(
            decode_callback(true, wp, lp(WM_CONTEXTMENU), no_cursor),
            Some(TrayEvent::Menu { x: -10, y: 1200 })
        );
        assert_eq!(decode_callback(true, wp, lp(WM_RBUTTONUP), no_cursor), None);
        assert_eq!(decode_callback(true, wp, lp(NIN_SELECT), no_cursor), None);
        assert_eq!(decode_callback(true, wp, lp(0x0200), no_cursor), None); // WM_MOUSEMOVE

        let at = || (5, 6);
        assert_eq!(
            decode_callback(false, 1, WM_RBUTTONUP as isize, at),
            Some(TrayEvent::Menu { x: 5, y: 6 })
        );
        assert_eq!(
            decode_callback(false, 1, WM_LBUTTONUP as isize, at),
            Some(TrayEvent::Open)
        );
        assert_eq!(decode_callback(false, 1, 0x0200, at), None);
    }

    #[test]
    fn one_open_per_click_or_double_click() {
        const DBL: u64 = 500;
        let open = Some(TrayEvent::Open);
        let menu = Some(TrayEvent::Menu { x: 1, y: 2 });
        let mut last = None;
        // A double-click: up, double-click, up, all inside the interval: one Open.
        assert_eq!(debounce_open(&mut last, open, 10_000, DBL), open);
        assert_eq!(debounce_open(&mut last, open, 10_250, DBL), None);
        assert_eq!(debounce_open(&mut last, open, 10_330, DBL), None);
        // Other events pass through untouched and do not reset anything.
        assert_eq!(debounce_open(&mut last, menu, 10_400, DBL), menu);
        assert_eq!(debounce_open(&mut last, None, 10_410, DBL), None);
        // A later click opens again.
        assert_eq!(debounce_open(&mut last, open, 11_000, DBL), open);
        // Enter delivered twice in quick succession: once.
        assert_eq!(debounce_open(&mut last, open, 13_000, DBL), open);
        assert_eq!(debounce_open(&mut last, open, 13_005, DBL), None);
    }

    #[test]
    fn a_failed_update_is_retried() {
        let p = TrayState::Paused;
        let a = TrayState::Active;
        // Nothing changed and the shell has it: no call.
        assert!(!must_modify(
            false,
            (p, "Yoink: paused"),
            (p, "Yoink: paused")
        ));
        // A new state or a new tooltip: a call.
        assert!(must_modify(
            false,
            (p, "Yoink: paused"),
            (a, "Yoink: paused")
        ));
        assert!(must_modify(
            false,
            (p, "Yoink: paused"),
            (p, "Yoink: starting")
        ));
        // The last NIM_MODIFY failed: the same state and tooltip are sent again.
        assert!(must_modify(
            true,
            (a, "Yoink: buffering"),
            (a, "Yoink: buffering")
        ));
    }

    #[test]
    fn raw_cut_matches() {
        let long = "x".repeat(300);
        assert_eq!(fit_tip(&long).encode_utf16().count(), 127);
    }
}
