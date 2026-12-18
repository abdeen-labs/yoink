// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Reads a [`WindowInfo`] from the system.
//!
//! None of the calls here sends a window message, so a hung window cannot block the caller: the
//! title is read with `InternalGetWindowText` (not `GetWindowTextW`, which sends `WM_GETTEXT` to
//! windows of the calling process), the class with `GetClassNameW`, geometry from DWM and the
//! window manager, process facts with `PROCESS_QUERY_LIMITED_INFORMATION` handles.

use std::ffi::c_void;

use windows::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, FILETIME, HANDLE, HWND, RECT};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetProcessTimes, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GWL_EXSTYLE, GetClassNameW, GetForegroundWindow, GetWindowLongPtrW,
    GetWindowRect, GetWindowThreadProcessId, InternalGetWindowText, IsIconic, IsWindow,
    IsWindowVisible, IsZoomed, WS_EX_TOOLWINDOW,
};
use windows::core::{PCWSTR, PWSTR, w};
use yoink_win::util::from_wide;

use crate::classify::{Rect, WindowInfo};

/// Class of the frame window of UWP and Xbox-app windows (process `ApplicationFrameHost.exe`).
const FRAME_CLASS: &str = "ApplicationFrameWindow";

/// The foreground window right now, or None when there is none (for example while the secure
/// desktop is up) or it vanished while being read.
pub fn foreground_window() -> Option<WindowInfo> {
    // SAFETY: plain call without arguments.
    let h = unsafe { GetForegroundWindow() };
    if h.is_invalid() {
        return None;
    }
    window_info(h.0 as isize)
}

/// Reads one top-level window. None when `hwnd` is not a window (any more).
///
/// Coordinates are physical pixels whatever the caller's DPI awareness: the calling thread is
/// switched to per-monitor-v2 awareness for the duration of the call.
///
/// UWP and Xbox-app windows: when the window is an `ApplicationFrameWindow` whose child
/// `Windows.UI.Core.CoreWindow` belongs to another process, the process facts (`pid`, `created`,
/// `exe_path`, `exe`, `elevated`) are those of that process; the window facts stay the frame's.
pub fn window_info(hwnd: isize) -> Option<WindowInfo> {
    if hwnd == 0 {
        return None;
    }
    let h = HWND(hwnd as *mut c_void);
    // SAFETY: IsWindow accepts any value and only checks it.
    if !unsafe { IsWindow(Some(h)) }.as_bool() {
        return None;
    }
    let _dpi = DpiScope::per_monitor_v2();

    let mut pid = 0u32;
    // SAFETY: `pid` is a writable local; an invalid window yields 0.
    if unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) } == 0 || pid == 0 {
        return None;
    }
    let class = class_name(h);
    if class == FRAME_CLASS
        && let Some(app_pid) = uwp_app_pid(h)
        && app_pid != pid
    {
        pid = app_pid;
    }

    let mut info = WindowInfo {
        hwnd,
        pid,
        class,
        title: window_title(h),
        ..Default::default()
    };
    // SAFETY: the following four calls take a window handle and only read window state; a
    // destroyed window yields FALSE / 0.
    unsafe {
        info.visible = IsWindowVisible(h).as_bool();
        info.minimized = IsIconic(h).as_bool();
        info.maximized = IsZoomed(h).as_bool();
        info.tool_window =
            GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 == WS_EX_TOOLWINDOW.0;
    }
    info.cloaked = dwm_get::<u32>(h, DWMWA_CLOAKED).is_some_and(|c| c != 0);
    let r = dwm_get::<RECT>(h, DWMWA_EXTENDED_FRAME_BOUNDS).or_else(|| {
        let mut r = RECT::default();
        // SAFETY: `r` is a writable RECT.
        unsafe { GetWindowRect(h, &mut r) }.ok().map(|()| r)
    });
    info.rect = r.map(rect).unwrap_or_default();

    // SAFETY: plain call; NEAREST never returns null for a valid window.
    let mon = unsafe { MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) };
    if !mon.is_invalid() {
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: `mi` is a MONITORINFO with cbSize set; `mon` came from MonitorFromWindow.
        if unsafe { GetMonitorInfoW(mon, &mut mi) }.as_bool() {
            info.monitor = mon.0 as isize;
            info.monitor_rect = rect(mi.rcMonitor);
        }
    }

    read_process(&mut info);
    Some(info)
}

/// Fills `created`, `exe_path`, `exe` and `elevated` from one process handle.
fn read_process(info: &mut WindowInfo) {
    // SAFETY: plain call; the handle is owned by `Handle` and closed on drop.
    let h = match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, info.pid) } {
        Ok(h) => Handle(h),
        Err(e) => {
            info.elevated = (e.code() == ERROR_ACCESS_DENIED.to_hresult()).then_some(true);
            return;
        }
    };
    let (mut c, mut x, mut k, mut u) = Default::default();
    // SAFETY: `h` has PROCESS_QUERY_LIMITED_INFORMATION access; the out-pointers are locals.
    if unsafe { GetProcessTimes(h.0, &mut c, &mut x, &mut k, &mut u) }.is_ok() {
        info.created = filetime(c);
    }
    info.exe_path = image_path(h.0).unwrap_or_default();
    info.exe = info
        .exe_path
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
        .to_lowercase();
    info.elevated = token_elevated(h.0);
}

/// Whether this process runs elevated (`TokenElevation` of its own token); None when it cannot
/// be read.
pub fn current_process_elevated() -> Option<bool> {
    // SAFETY: plain call; the pseudo-handle needs no closing.
    token_elevated(unsafe { GetCurrentProcess() })
}

/// `TokenElevation` of a process; see [`WindowInfo::elevated`] for the failure mapping.
fn token_elevated(process: HANDLE) -> Option<bool> {
    let mut token = HANDLE::default();
    // SAFETY: `process` is a live process handle with query access; `token` is writable.
    if let Err(e) = unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } {
        return (e.code() == ERROR_ACCESS_DENIED.to_hresult()).then_some(true);
    }
    let token = Handle(token);
    let mut te = TOKEN_ELEVATION::default();
    let mut len = 0u32;
    // SAFETY: `te` is a TOKEN_ELEVATION of the size passed; `len` is writable.
    let r = unsafe {
        GetTokenInformation(
            token.0,
            TokenElevation,
            Some(&mut te as *mut _ as *mut c_void),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        )
    };
    match r {
        Ok(()) => Some(te.TokenIsElevated != 0),
        Err(e) if e.code() == ERROR_ACCESS_DENIED.to_hresult() => Some(true),
        Err(_) => None,
    }
}

/// Full Win32 path of the process image.
fn image_path(process: HANDLE) -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: `buf` holds `len` u16s; `len` is updated to the length written.
    if unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
    }
    .is_ok()
    {
        return Some(String::from_utf16_lossy(&buf[..len as usize]));
    }
    // Long paths: one retry with the maximum length.
    let mut big = vec![0u16; 32_768];
    let mut len = big.len() as u32;
    // SAFETY: as above with `big`.
    unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(big.as_mut_ptr()),
            &mut len,
        )
    }
    .ok()?;
    Some(String::from_utf16_lossy(&big[..len as usize]))
}

/// Pid of the `Windows.UI.Core.CoreWindow` child of a UWP frame window, if it has one.
fn uwp_app_pid(frame: HWND) -> Option<u32> {
    // SAFETY: plain call with a static class name; does not send messages.
    let child = unsafe {
        FindWindowExW(
            Some(frame),
            None,
            w!("Windows.UI.Core.CoreWindow"),
            PCWSTR::null(),
        )
    }
    .ok()?;
    let mut pid = 0u32;
    // SAFETY: `pid` is a writable local.
    (unsafe { GetWindowThreadProcessId(child, Some(&mut pid)) } != 0 && pid != 0).then_some(pid)
}

fn class_name(h: HWND) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: `buf` is a writable slice; the call writes at most its length.
    let n = unsafe { GetClassNameW(h, &mut buf) };
    from_wide(&buf[..n.max(0) as usize])
}

fn window_title(h: HWND) -> String {
    let mut buf = [0u16; 512];
    // SAFETY: `buf` is a writable slice; InternalGetWindowText never sends a message.
    let n = unsafe { InternalGetWindowText(h, &mut buf) };
    from_wide(&buf[..n.max(0) as usize])
}

/// One DWM attribute of plain-data type `T`.
fn dwm_get<T: Default>(
    h: HWND,
    attr: windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE,
) -> Option<T> {
    let mut v = T::default();
    // SAFETY: `v` is a writable `T` of the size passed; the callers pick `T` to match `attr`
    // (u32 for DWMWA_CLOAKED, RECT for DWMWA_EXTENDED_FRAME_BOUNDS).
    unsafe {
        DwmGetWindowAttribute(
            h,
            attr,
            &mut v as *mut T as *mut c_void,
            size_of::<T>() as u32,
        )
    }
    .ok()
    .map(|()| v)
}

fn rect(r: RECT) -> Rect {
    Rect {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

fn filetime(f: FILETIME) -> u64 {
    ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
}

/// Closes a kernel handle on drop.
pub(crate) struct Handle(pub(crate) HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle came from a successful Win32 call, is owned here and closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Switches the calling thread to per-monitor-v2 DPI awareness and restores the previous
/// context on drop.
struct DpiScope(DPI_AWARENESS_CONTEXT);

impl DpiScope {
    fn per_monitor_v2() -> DpiScope {
        // SAFETY: plain call with a predefined context; returns the previous one (null on
        // failure, which restoring then ignores).
        DpiScope(unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
        })
    }
}

impl Drop for DpiScope {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: restores the context returned by the matching set call on this thread.
            unsafe { SetThreadDpiAwarenessContext(self.0) };
        }
    }
}
