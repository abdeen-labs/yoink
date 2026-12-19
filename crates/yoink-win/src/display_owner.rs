// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Whether a program owns one display exclusively, as Windows' graphics kernel reports it
//! (`D3DKMTCheckVidPnExclusiveOwnership`). A game in true exclusive fullscreen owns its display
//! and presents around the desktop compositor; a game in fullscreen with fullscreen optimizations
//! (the usual case) does not. The fullscreen guard (architecture 7.6, D-59) reads this.

use windows::Wdk::Graphics::Direct3D::{
    D3DKMT_CHECKVIDPNEXCLUSIVEOWNERSHIP, D3DKMT_CLOSEADAPTER, D3DKMT_OPENADAPTERFROMGDIDISPLAYNAME,
    D3DKMTCheckVidPnExclusiveOwnership, D3DKMTCloseAdapter, D3DKMTOpenAdapterFromGdiDisplayName,
};
use windows::Win32::Foundation::{STATUS_GRAPHICS_PRESENT_OCCLUDED, STATUS_SUCCESS};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, HMONITOR, MONITORINFOEXW};

/// An open adapter handle for one display, closed on drop.
#[derive(Debug)]
pub struct DisplayOwner {
    adapter: u32,
    source: u32,
}

impl DisplayOwner {
    /// Opens the adapter of monitor `hmonitor` (an `HMONITOR` as an integer), or `None` when
    /// Windows does not know the monitor or its adapter cannot be opened.
    pub fn open(hmonitor: isize) -> Option<DisplayOwner> {
        if hmonitor == 0 {
            return None;
        }
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        // SAFETY: `mi` is a MONITORINFOEXW with cbSize set; an invalid handle only makes the call
        // fail.
        if !unsafe { GetMonitorInfoW(HMONITOR(hmonitor as *mut _), &mut mi.monitorInfo) }.as_bool()
        {
            return None;
        }
        let mut open = D3DKMT_OPENADAPTERFROMGDIDISPLAYNAME {
            DeviceName: mi.szDevice,
            ..Default::default()
        };
        // SAFETY: `open` is a valid, writable struct whose DeviceName holds the NUL-terminated
        // GDI device name (szDevice and DeviceName are both 32 UTF-16 units).
        if unsafe { D3DKMTOpenAdapterFromGdiDisplayName(&mut open) }.is_err() {
            return None;
        }
        Some(DisplayOwner {
            adapter: open.hAdapter,
            source: open.VidPnSourceId,
        })
    }

    /// `Some(true)` while another program owns the display exclusively, `Some(false)` while it
    /// does not, `None` when Windows answers anything else.
    pub fn owned(&self) -> Option<bool> {
        let q = D3DKMT_CHECKVIDPNEXCLUSIVEOWNERSHIP {
            hAdapter: self.adapter,
            VidPnSourceId: self.source,
        };
        // SAFETY: `q` names the adapter handle this value holds open and its source id; the call
        // only reads it.
        match unsafe { D3DKMTCheckVidPnExclusiveOwnership(&q) } {
            STATUS_SUCCESS => Some(false),
            STATUS_GRAPHICS_PRESENT_OCCLUDED => Some(true),
            _ => None,
        }
    }
}

impl Drop for DisplayOwner {
    fn drop(&mut self) {
        let close = D3DKMT_CLOSEADAPTER {
            hAdapter: self.adapter,
        };
        // SAFETY: `close` names the handle `open` returned; it is closed once, here.
        let _ = unsafe { D3DKMTCloseAdapter(&close) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The primary display opens and, on the desktop, is owned by nobody.
    #[test]
    #[ignore = "hardware"]
    fn hw_primary_display_is_not_owned() {
        let monitor = crate::gpu::primary_monitor();
        let owner = DisplayOwner::open(monitor).expect("the primary display opens");
        assert_eq!(owner.owned(), Some(false));
    }
}
