// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! DPI helpers: a scoped per-monitor-v2 thread context, monitor lookup and monitor DPI.

use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::{HMONITOR, MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor,
    MDT_EFFECTIVE_DPI, SetThreadDpiAwarenessContext,
};

/// Switches the calling thread to per-monitor-v2 DPI awareness until dropped. A no-op in effect
/// when the process already is per-monitor-v2 aware (the daemon's case).
pub(crate) struct PerMonitorScope {
    previous: DPI_AWARENESS_CONTEXT,
}

impl PerMonitorScope {
    pub(crate) fn enter() -> PerMonitorScope {
        // SAFETY: plain call with a valid predefined context; affects only the calling thread.
        let previous =
            unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        PerMonitorScope { previous }
    }
}

impl Drop for PerMonitorScope {
    fn drop(&mut self) {
        if !self.previous.0.is_null() {
            // SAFETY: restores the context SetThreadDpiAwarenessContext returned on this thread.
            unsafe { SetThreadDpiAwarenessContext(self.previous) };
        }
    }
}

/// The primary monitor.
pub(crate) fn primary_monitor() -> HMONITOR {
    // SAFETY: plain call; MONITOR_DEFAULTTOPRIMARY always yields a monitor.
    unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) }
}

/// Effective DPI of `monitor` (96 if it cannot be read). Call inside a [`PerMonitorScope`] or a
/// per-monitor aware process, otherwise Windows reports 96.
pub(crate) fn monitor_dpi(monitor: HMONITOR) -> u32 {
    let (mut x, mut y) = (0u32, 0u32);
    // SAFETY: `x` and `y` are valid, writable u32s; an invalid monitor only makes the call fail.
    match unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y) } {
        Ok(()) if x > 0 => x,
        _ => 96,
    }
}

/// `v` logical pixels at 96 DPI scaled to `dpi`, rounded to the nearest device pixel.
pub(crate) fn scale(v: i32, dpi: u32) -> i32 {
    ((v as i64 * dpi as i64 + 48) / 96) as i32
}
