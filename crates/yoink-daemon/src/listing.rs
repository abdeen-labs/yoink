// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The listing methods: `audio.capture_devices`, `audio.render_devices`, `audio.sessions`,
//! `displays.list` and `encoders.list`. They may take tens of milliseconds, so the daemon runs
//! them on a short-lived thread, never on the main or the IPC thread.

use std::path::Path;

use windows::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
    DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME, DisplayConfigGetDeviceInfo,
    GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
};
use windows::Win32::Foundation::{ERROR_SUCCESS, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplayMonitors, EnumDisplaySettingsW, GetMonitorInfoW,
    HDC, HMONITOR, MONITORINFOEXW,
};
use windows::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;
use windows::core::{BOOL, HSTRING};
use yoink_audio::sessions::SessionProcess;
use yoink_media::TrackId;
use yoink_proto::ipc::{
    AudioSession, CaptureDevice, DisplayInfo, EncoderInfo, ErrorCode, IpcError, RenderDevice,
    SessionTrack,
};
use yoink_win::GpuDevice;

fn internal(e: impl std::fmt::Display) -> IpcError {
    IpcError::new(ErrorCode::Internal, e.to_string())
}

/// `audio.capture_devices`.
pub fn capture_devices() -> Result<Vec<CaptureDevice>, IpcError> {
    Ok(yoink_audio::devices::list_capture_devices()
        .map_err(internal)?
        .into_iter()
        .map(|d| CaptureDevice {
            id: d.id,
            name: d.name,
            is_default: d.is_default,
        })
        .collect())
}

/// `audio.render_devices`: the active outputs, for a track in device mode (D-50).
pub fn render_devices() -> Result<Vec<RenderDevice>, IpcError> {
    Ok(yoink_audio::devices::list_render_devices()
        .map_err(internal)?
        .into_iter()
        .map(|d| RenderDevice {
            id: d.id,
            name: d.name,
            is_default: d.is_default,
        })
        .collect())
}

/// `audio.sessions` from a running engine's routes.
pub fn sessions_from_routes(routes: Vec<(SessionProcess, Option<TrackId>)>) -> Vec<AudioSession> {
    routes.into_iter().map(|(p, t)| session(p, t)).collect()
}

/// `audio.sessions` without a pipeline: every session process, routed nowhere.
pub fn sessions_without_pipeline() -> Result<Vec<AudioSession>, IpcError> {
    Ok(yoink_audio::sessions::list_session_processes()
        .map_err(internal)?
        .into_iter()
        .map(|p| session(p, None))
        .collect())
}

fn session(p: SessionProcess, t: Option<TrackId>) -> AudioSession {
    let name = if p.display_name.trim().is_empty() {
        Path::new(&p.exe)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    } else {
        p.display_name
    };
    AudioSession {
        pid: p.pid,
        exe: p.exe,
        name,
        track: match t {
            Some(TrackId::Game) => SessionTrack::Game,
            Some(TrackId::Comms) => SessionTrack::Comms,
            _ => SessionTrack::None,
        },
    }
}

/// `encoders.list` on `gpu`'s adapter (the running pipeline's device), or on a device created
/// for the call.
pub fn encoders(gpu: Option<GpuDevice>) -> Result<Vec<EncoderInfo>, IpcError> {
    let gpu = match gpu {
        Some(g) => g,
        None => GpuDevice::for_monitor(Some(yoink_win::gpu::primary_monitor()))
            .map_err(|e| internal(format!("GPU device: {e}")))?,
    };
    Ok(yoink_encode::list_video_encoders(&gpu)
        .into_iter()
        .map(|e| EncoderInfo {
            name: e.name,
            vendor: e.vendor.to_lowercase(),
            hardware: e.hardware,
        })
        .collect())
}

/// `displays.list`: every monitor, by GDI device name.
pub fn displays() -> Result<Vec<DisplayInfo>, IpcError> {
    let names = friendly_names();
    let mut out = Vec::new();
    for (m, mi) in monitors() {
        let id = yoink_win::util::from_wide(&mi.szDevice);
        let mut dm = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        // SAFETY: `szDevice` is a NUL-terminated device name; `dm` is a DEVMODEW with dmSize set.
        let ok = unsafe {
            EnumDisplaySettingsW(&HSTRING::from(id.as_str()), ENUM_CURRENT_SETTINGS, &mut dm)
        };
        let (width, height, hz) = if ok.as_bool() {
            (dm.dmPelsWidth, dm.dmPelsHeight, dm.dmDisplayFrequency)
        } else {
            let r = mi.monitorInfo.rcMonitor;
            ((r.right - r.left) as u32, (r.bottom - r.top) as u32, 0)
        };
        let name = names
            .iter()
            .find(|(gdi, _)| gdi.eq_ignore_ascii_case(&id))
            .map(|(_, n)| n.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| id.clone());
        out.push(DisplayInfo {
            hdr: yoink_capture::display_state(m).hdr,
            primary: mi.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
            id,
            name,
            width,
            height,
            refresh_hz: f64::from(hz),
        });
    }
    if out.is_empty() {
        return Err(internal("no display found"));
    }
    Ok(out)
}

/// Every monitor with its info.
fn monitors() -> Vec<(isize, MONITORINFOEXW)> {
    unsafe extern "system" fn cb(m: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        // SAFETY: `data` is the `&mut Vec` passed to EnumDisplayMonitors below, alive for the
        // whole enumeration; the callback runs synchronously on the calling thread.
        let out = unsafe { &mut *(data.0 as *mut Vec<(isize, MONITORINFOEXW)>) };
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        // SAFETY: `mi` is a MONITORINFOEXW with cbSize set, as GetMonitorInfoW allows.
        if unsafe { GetMonitorInfoW(m, &mut mi.monitorInfo) }.as_bool() {
            out.push((m.0 as isize, mi));
        }
        BOOL(1)
    }
    let mut out: Vec<(isize, MONITORINFOEXW)> = Vec::new();
    // SAFETY: the callback only touches `out` through the pointer, during this call.
    let _ = unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(cb),
            LPARAM(&mut out as *mut Vec<(isize, MONITORINFOEXW)> as isize),
        )
    };
    out
}

/// (GDI device name, monitor friendly name) of every active display path.
fn friendly_names() -> Vec<(String, String)> {
    let mut n_paths = 0u32;
    let mut n_modes = 0u32;
    // SAFETY: both out-pointers point to local u32s.
    let r =
        unsafe { GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut n_paths, &mut n_modes) };
    if r != ERROR_SUCCESS {
        return Vec::new();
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
        return Vec::new();
    }
    let mut out = Vec::new();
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
        let mut tgt = DISPLAYCONFIG_TARGET_DEVICE_NAME {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                size: size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
                adapterId: p.targetInfo.adapterId,
                id: p.targetInfo.id,
            },
            ..Default::default()
        };
        // SAFETY: both are correctly sized request packets whose headers describe them.
        let ok = unsafe {
            DisplayConfigGetDeviceInfo(&mut src.header) == 0
                && DisplayConfigGetDeviceInfo(&mut tgt.header) == 0
        };
        if ok {
            out.push((
                yoink_win::util::from_wide(&src.viewGdiDeviceName),
                yoink_win::util::from_wide(&tgt.monitorFriendlyDeviceName),
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_names_and_tracks() {
        let p = |pid, exe: &str, dn: &str| SessionProcess {
            pid,
            exe: exe.into(),
            display_name: dn.into(),
        };
        let s = sessions_from_routes(vec![
            (p(1, "cs2.exe", ""), Some(TrackId::Game)),
            (p(2, "discord.exe", "Discord"), Some(TrackId::Comms)),
            (p(3, "x.exe", ""), None),
            (p(4, "", ""), Some(TrackId::Mic)),
        ]);
        assert_eq!(s[0].name, "cs2");
        assert_eq!(s[0].track, SessionTrack::Game);
        assert_eq!(s[1].name, "Discord");
        assert_eq!(s[1].track, SessionTrack::Comms);
        assert_eq!(s[2].track, SessionTrack::None);
        assert_eq!(s[3].track, SessionTrack::None);
        assert_eq!(s[3].name, "");
    }
}
