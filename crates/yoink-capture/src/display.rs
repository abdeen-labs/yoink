// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! HDR state of a monitor: `IDXGIOutput6::GetDesc1` for the colour space and peak, and
//! `DisplayConfigGetDeviceInfo(DISPLAYCONFIG_SDR_WHITE_LEVEL)` for the SDR white level.

use windows::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
    DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_SDR_WHITE_LEVEL, DISPLAYCONFIG_SOURCE_DEVICE_NAME, DisplayConfigGetDeviceInfo,
    GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
};
use windows::Win32::Foundation::{ERROR_SUCCESS, LUID};
use windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, IDXGIOutput6};
use windows::core::Interface;

use crate::tonemap::{DEFAULT_PEAK_NITS, DEFAULT_SDR_WHITE_NITS};

/// What Windows reports about a monitor's colour mode.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DisplayState {
    /// The monitor is in HDR (advanced colour, PQ / BT.2020) mode.
    pub hdr: bool,
    /// SDR content brightness in nits (`SDRWhiteLevel / 1000 * 80`; 203 if unknown).
    pub sdr_white_nits: f32,
    /// Peak luminance in nits (`DXGI_OUTPUT_DESC1::MaxLuminance`; 1000 if unknown).
    pub peak_nits: f32,
}

impl Default for DisplayState {
    fn default() -> Self {
        Self {
            hdr: false,
            sdr_white_nits: DEFAULT_SDR_WHITE_NITS,
            peak_nits: DEFAULT_PEAK_NITS,
        }
    }
}

/// Caches the DXGI output and display-config target of one monitor, so a re-read is two cheap
/// calls. The cache is rebuilt when the monitor changes or the DXGI factory is no longer current
/// (display configuration changed).
pub(crate) struct DisplayProbe {
    factory: Option<IDXGIFactory1>,
    monitor: isize,
    output: Option<IDXGIOutput6>,
    target: Option<(LUID, u32)>,
}

impl DisplayProbe {
    pub(crate) fn new() -> Self {
        Self {
            factory: None,
            monitor: 0,
            output: None,
            target: None,
        }
    }

    /// Current state of `monitor` (an HMONITOR as isize). Never fails: anything that cannot be
    /// read falls back to SDR defaults.
    pub(crate) fn query(&mut self, monitor: isize) -> DisplayState {
        let stale = match &self.factory {
            // SAFETY: `f` is a live factory.
            Some(f) => !unsafe { f.IsCurrent() }.as_bool(),
            None => true,
        };
        if stale || monitor != self.monitor {
            self.resolve(monitor);
        }
        let mut state = DisplayState::default();
        if let Some(out) = &self.output {
            // SAFETY: `out` is a live output.
            match unsafe { out.GetDesc1() } {
                Ok(d) => {
                    state.hdr = d.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
                    if d.MaxLuminance.is_finite() && d.MaxLuminance > 0.0 {
                        state.peak_nits = d.MaxLuminance;
                    }
                }
                Err(e) => log::debug!("IDXGIOutput6::GetDesc1 failed: {e}"),
            }
        }
        if let Some((adapter, id)) = self.target
            && let Some(nits) = sdr_white_level(adapter, id)
        {
            state.sdr_white_nits = nits;
        }
        state
    }

    fn resolve(&mut self, monitor: isize) {
        self.monitor = monitor;
        self.output = None;
        self.target = None;
        // SAFETY: plain factory creation.
        let factory: IDXGIFactory1 = match unsafe { CreateDXGIFactory1() } {
            Ok(f) => f,
            Err(e) => {
                log::warn!("CreateDXGIFactory1 failed: {e}; HDR state unknown");
                self.factory = None;
                return;
            }
        };
        let mut device_name = [0u16; 32];
        'outer: for i in 0.. {
            // SAFETY: `factory` is live; enumeration ends with an error.
            let Ok(adapter) = (unsafe { factory.EnumAdapters1(i) }) else {
                break;
            };
            for j in 0.. {
                // SAFETY: `adapter` is live; enumeration ends with an error.
                let Ok(output) = (unsafe { adapter.EnumOutputs(j) }) else {
                    break;
                };
                let Ok(o6) = output.cast::<IDXGIOutput6>() else {
                    continue;
                };
                // SAFETY: `o6` is live.
                if let Ok(d) = unsafe { o6.GetDesc1() }
                    && d.Monitor.0 as isize == monitor
                {
                    device_name = d.DeviceName;
                    self.output = Some(o6);
                    break 'outer;
                }
            }
        }
        self.factory = Some(factory);
        if self.output.is_none() {
            log::debug!("monitor {monitor:#x} has no DXGI output; HDR state unknown");
            return;
        }
        self.target = find_target(&device_name);
    }
}

/// The display-config target (adapter, target id) whose source is the GDI device `name`.
fn find_target(name: &[u16; 32]) -> Option<(LUID, u32)> {
    let mut n_paths = 0u32;
    let mut n_modes = 0u32;
    // SAFETY: both out-pointers point to local u32s.
    let r =
        unsafe { GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut n_paths, &mut n_modes) };
    if r != ERROR_SUCCESS {
        log::debug!("GetDisplayConfigBufferSizes failed: {r:?}");
        return None;
    }
    let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); n_paths as usize];
    let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); n_modes as usize];
    // SAFETY: the arrays hold the number of elements passed in the counts.
    let r = unsafe {
        QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut n_paths,
            paths.as_mut_ptr(),
            &mut n_modes,
            modes.as_mut_ptr(),
            None,
        )
    };
    if r != ERROR_SUCCESS {
        log::debug!("QueryDisplayConfig failed: {r:?}");
        return None;
    }
    let want_len = name.iter().position(|&c| c == 0).unwrap_or(32);
    for p in &paths[..n_paths as usize] {
        let mut src = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                adapterId: p.sourceInfo.adapterId,
                id: p.sourceInfo.id,
            },
            ..Default::default()
        };
        // SAFETY: `src` is a correctly sized request packet whose header describes it.
        if unsafe { DisplayConfigGetDeviceInfo(&mut src.header) } != 0 {
            continue;
        }
        let got = &src.viewGdiDeviceName;
        let got_len = got.iter().position(|&c| c == 0).unwrap_or(32);
        if got[..got_len] == name[..want_len] {
            return Some((p.targetInfo.adapterId, p.targetInfo.id));
        }
    }
    None
}

fn sdr_white_level(adapter: LUID, id: u32) -> Option<f32> {
    let mut req = DISPLAYCONFIG_SDR_WHITE_LEVEL {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,
            size: size_of::<DISPLAYCONFIG_SDR_WHITE_LEVEL>() as u32,
            adapterId: adapter,
            id,
        },
        SDRWhiteLevel: 0,
    };
    // SAFETY: `req` is a correctly sized request packet whose header describes it.
    let r = unsafe { DisplayConfigGetDeviceInfo(&mut req.header) };
    if r != 0 || req.SDRWhiteLevel == 0 {
        return None;
    }
    Some(req.SDRWhiteLevel as f32 / 1000.0 * 80.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "hardware"]
    fn hw_primary_display_state() {
        let mut p = DisplayProbe::new();
        let m = yoink_win::gpu::primary_monitor();
        let s = p.query(m);
        println!(
            "primary display: hdr {} sdr white {:.1} nits peak {:.1} nits (target found: {})",
            s.hdr,
            s.sdr_white_nits,
            s.peak_nits,
            p.target.is_some()
        );
        assert!(p.output.is_some());
        // A second read uses the cache and agrees.
        assert_eq!(p.query(m), s);
    }
}
