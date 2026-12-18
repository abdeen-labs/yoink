// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Settings to crate configurations: capture, encoder, routing policy and ring size. Pure
//! except for [`resolve_monitor`].

use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
};
use windows::core::BOOL;
use yoink_audio::router::KNOWN_AUDIO_ROUTERS;
use yoink_audio::{OutputDevice, RoutingPolicy};
use yoink_capture::{CaptureConfig, CaptureTarget};
use yoink_encode::{EncoderPreset, RateControl, VendorPreference, VideoEncoderConfig};
use yoink_media::RingConfig;
use yoink_proto::settings::{self, Settings};

/// One MiB.
const MIB: u64 = 1024 * 1024;

/// Ring ceiling: `peak_video_bps / 8 * (seconds + 2) * 1.10 + 3 * audio_bps / 8 * (seconds + 2) +
/// 8 MiB`, with `peak_video_bps` = 1.5 x bitrate (VBR) or 1.1 x bitrate (CBR); 64-bit integer
/// maths evaluated left to right.
pub fn ring_max_bytes(s: &Settings) -> u64 {
    let bps = u64::from(s.video.bitrate_kbps) * 1000;
    let peak = match s.video.rate_control {
        settings::RateControl::Vbr => bps * 3 / 2,
        settings::RateControl::Cbr => bps * 11 / 10,
    };
    let secs = u64::from(s.replay.seconds) + 2;
    let audio_bps = u64::from(s.audio.bitrate_kbps) * 1000;
    peak / 8 * secs * 11 / 10 + 3 * audio_bps / 8 * secs + 8 * MIB
}

/// The ring configuration for `s`.
pub fn ring_config(s: &Settings) -> RingConfig {
    RingConfig {
        seconds: s.replay.seconds,
        max_bytes: ring_max_bytes(s),
    }
}

/// Settings rate control to the encoder's.
pub fn rate_control(r: settings::RateControl) -> RateControl {
    match r {
        settings::RateControl::Vbr => RateControl::Vbr,
        settings::RateControl::Cbr => RateControl::Cbr,
    }
}

/// Settings preset to the encoder's.
pub fn preset(p: settings::EncoderPreset) -> EncoderPreset {
    match p {
        settings::EncoderPreset::Performance => EncoderPreset::Performance,
        settings::EncoderPreset::Balanced => EncoderPreset::Balanced,
        settings::EncoderPreset::Quality => EncoderPreset::Quality,
    }
}

/// Settings encoder choice to the vendor preference.
pub fn vendor(c: settings::EncoderChoice) -> VendorPreference {
    match c {
        settings::EncoderChoice::Auto => VendorPreference::Auto,
        settings::EncoderChoice::Nvidia => VendorPreference::Nvidia,
        settings::EncoderChoice::Amd => VendorPreference::Amd,
        settings::EncoderChoice::Intel => VendorPreference::Intel,
    }
}

/// Capture configuration for `monitor`.
pub fn capture_config(s: &Settings, monitor: isize) -> CaptureConfig {
    CaptureConfig {
        target: CaptureTarget::Monitor(monitor),
        cursor: s.capture.cursor,
        fps: s.video.fps,
        max_height: s.video.resolution.max_height(),
        hdr_tonemap: s.video.hdr_tonemap,
    }
}

/// Encoder configuration for an output of `width` x `height`.
pub fn encoder_config(s: &Settings, width: u32, height: u32) -> VideoEncoderConfig {
    VideoEncoderConfig {
        width,
        height,
        fps: s.video.fps,
        bitrate_bps: s.video.bitrate_kbps.saturating_mul(1000),
        rate_control: rate_control(s.video.rate_control),
        preset: preset(s.video.preset),
        vendor: vendor(s.video.encoder),
    }
}

/// The user's exclusions plus every known audio router, lower-cased, trimmed, without empties
/// or duplicates (first occurrence kept). The union is unconditional: a router re-renders other
/// applications' audio from its own process.
pub fn exclude_union(user: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(user.len() + KNOWN_AUDIO_ROUTERS.len());
    for e in user
        .iter()
        .map(String::as_str)
        .chain(KNOWN_AUDIO_ROUTERS.iter().copied())
    {
        let e = e.trim().to_lowercase();
        if !e.is_empty() && !out.contains(&e) {
            out.push(e);
        }
    }
    out
}

/// A track's `device` setting to the output it records: `None` (or blank) is the Windows default
/// output, anything else an endpoint id.
pub fn output_device(device: Option<&str>) -> OutputDevice {
    match device.map(str::trim).filter(|d| !d.is_empty()) {
        Some(id) => OutputDevice::Id(id.to_owned()),
        None => OutputDevice::Default,
    }
}

/// The audio routing policy. `game_pid` is the current game (none without one); `own_pid` is
/// this process.
pub fn routing_policy(s: &Settings, game_pid: Option<u32>, own_pid: u32) -> RoutingPolicy {
    let a = &s.audio;
    RoutingPolicy {
        comms_enabled: a.comms.enabled,
        comms_apps: a
            .comms
            .apps
            .iter()
            .map(|x| x.trim().to_lowercase())
            .collect(),
        game_enabled: a.game.enabled,
        game_pid,
        game_all_other: a.game.source == settings::GameAudioSource::AllOther,
        exclude: exclude_union(&a.game.exclude),
        own_pids: vec![own_pid],
        game_device: (a.game.source == settings::GameAudioSource::Device)
            .then(|| output_device(a.game.device.as_deref())),
        comms_device: (a.comms.source == settings::CommsAudioSource::Device)
            .then(|| output_device(a.comms.device.as_deref())),
        mic_enabled: a.mic.enabled,
        mic_device: a.mic.device.clone(),
        mic_gain_db: a.mic.gain_db as f32,
    }
}

/// The monitor to capture for `capture.display`: `"auto"` is the primary monitor (a game's
/// monitor is chosen by the caller, `Pipeline::start`); anything else is matched against the GDI device names (`\\.\DISPLAY1`), and
/// falls back to the primary monitor with a warning when no monitor matches.
pub fn resolve_monitor(display: &str) -> isize {
    let primary = yoink_win::gpu::primary_monitor();
    if crate::game_state::is_auto(display) {
        return primary;
    }
    match find_monitor(display) {
        Some(m) => m,
        None => {
            log::warn!("capture.display {display:?} not found; capturing the primary display");
            primary
        }
    }
}

/// The monitor whose GDI device name is `display` (trimmed, case-insensitive), if one is
/// connected.
pub fn find_monitor(display: &str) -> Option<isize> {
    let display = display.trim();
    monitors()
        .into_iter()
        .find(|(_, n)| n.eq_ignore_ascii_case(display))
        .map(|(m, _)| m)
}

/// The pixel size of monitor `m` (physical pixels in the per-monitor DPI-aware daemon), or None
/// when Windows no longer knows it.
pub fn monitor_size(m: isize) -> Option<(u32, u32)> {
    if m == 0 {
        return None;
    }
    let mut mi = MONITORINFOEXW::default();
    mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: `mi` is a MONITORINFOEXW with cbSize set; an invalid handle only makes the call
    // fail.
    if !unsafe { GetMonitorInfoW(HMONITOR(m as *mut _), &mut mi.monitorInfo) }.as_bool() {
        return None;
    }
    let r = mi.monitorInfo.rcMonitor;
    let w = u32::try_from(r.right - r.left).ok()?;
    let h = u32::try_from(r.bottom - r.top).ok()?;
    Some((w, h))
}

/// True when `m` is a monitor handle Windows still knows.
pub fn monitor_exists(m: isize) -> bool {
    if m == 0 {
        return false;
    }
    let mut mi = MONITORINFOEXW::default();
    mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: `mi` is a MONITORINFOEXW with cbSize set; an invalid handle only makes the call
    // fail.
    unsafe { GetMonitorInfoW(HMONITOR(m as *mut _), &mut mi.monitorInfo) }.as_bool()
}

/// Every monitor with its GDI device name.
fn monitors() -> Vec<(isize, String)> {
    unsafe extern "system" fn cb(m: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        // SAFETY: `data` is the `&mut Vec` passed to EnumDisplayMonitors below, alive for the
        // whole enumeration, and the callback runs synchronously on the calling thread.
        let out = unsafe { &mut *(data.0 as *mut Vec<(isize, String)>) };
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        // SAFETY: `mi` is a MONITORINFOEXW with cbSize set, as GetMonitorInfoW allows.
        if unsafe { GetMonitorInfoW(m, &mut mi.monitorInfo) }.as_bool() {
            out.push((m.0 as isize, yoink_win::util::from_wide(&mi.szDevice)));
        }
        BOOL(1)
    }
    let mut out: Vec<(isize, String)> = Vec::new();
    // SAFETY: the callback only touches `out` through the pointer, during this call.
    let _ = unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(cb),
            LPARAM(&mut out as *mut Vec<(isize, String)> as isize),
        )
    };
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_size_formula() {
        let s = Settings::default();
        // 20e6*1.5/8*32*1.10 + 3*160e3/8*32 + 8 MiB = 132e6 + 1.92e6 + 8_388_608.
        let expected = 132_000_000 + 1_920_000 + 8_388_608;
        assert_eq!(ring_max_bytes(&s), expected);
        assert_eq!(ring_max_bytes(&s), s.buffer_limit_bytes());
        let mb = ring_max_bytes(&s) as f64 / 1e6;
        assert!((mb - 142.3).abs() < 0.1, "{mb}");

        let mut c = s.clone();
        c.video.rate_control = settings::RateControl::Cbr;
        assert_eq!(ring_max_bytes(&c), 96_800_000 + 1_920_000 + 8_388_608);
        assert_eq!(ring_max_bytes(&c), c.buffer_limit_bytes());

        let mut big = s.clone();
        big.replay.seconds = 600;
        big.video.bitrate_kbps = 150_000;
        big.audio.bitrate_kbps = 192;
        assert_eq!(ring_max_bytes(&big), big.buffer_limit_bytes());
        let cfg = ring_config(&big);
        assert_eq!(cfg.seconds, 600);
        assert_eq!(cfg.max_bytes, ring_max_bytes(&big));
    }

    #[test]
    fn enum_mappings() {
        assert_eq!(rate_control(settings::RateControl::Vbr), RateControl::Vbr);
        assert_eq!(rate_control(settings::RateControl::Cbr), RateControl::Cbr);
        assert_eq!(
            preset(settings::EncoderPreset::Performance),
            EncoderPreset::Performance
        );
        assert_eq!(
            preset(settings::EncoderPreset::Balanced),
            EncoderPreset::Balanced
        );
        assert_eq!(
            preset(settings::EncoderPreset::Quality),
            EncoderPreset::Quality
        );
        assert_eq!(
            vendor(settings::EncoderChoice::Auto),
            VendorPreference::Auto
        );
        assert_eq!(
            vendor(settings::EncoderChoice::Nvidia),
            VendorPreference::Nvidia
        );
        assert_eq!(vendor(settings::EncoderChoice::Amd), VendorPreference::Amd);
        assert_eq!(
            vendor(settings::EncoderChoice::Intel),
            VendorPreference::Intel
        );
    }

    #[test]
    fn capture_and_encoder_configs() {
        let mut s = Settings::default();
        let c = capture_config(&s, 42);
        assert_eq!(c.target, CaptureTarget::Monitor(42));
        assert!(c.cursor && c.hdr_tonemap);
        assert_eq!((c.fps, c.max_height), (60, Some(1080)));
        s.video.resolution = settings::Resolution::Native;
        s.capture.cursor = false;
        s.video.fps = 120;
        let c = capture_config(&s, 1);
        assert_eq!((c.cursor, c.fps, c.max_height), (false, 120, None));

        s.video.bitrate_kbps = 50_000;
        s.video.rate_control = settings::RateControl::Cbr;
        s.video.encoder = settings::EncoderChoice::Intel;
        s.video.preset = settings::EncoderPreset::Quality;
        let e = encoder_config(&s, 2560, 1440);
        assert_eq!(
            e,
            VideoEncoderConfig {
                width: 2560,
                height: 1440,
                fps: 120,
                bitrate_bps: 50_000_000,
                rate_control: RateControl::Cbr,
                preset: EncoderPreset::Quality,
                vendor: VendorPreference::Intel,
            }
        );
    }

    #[test]
    fn exclude_union_adds_known_routers() {
        let user = vec![
            "SteelSeriesSonar.exe".to_string(),
            " custom.exe ".to_string(),
            "".to_string(),
            "wavelink.exe".to_string(),
        ];
        let u = exclude_union(&user);
        assert_eq!(
            &u[..3],
            ["steelseriessonar.exe", "custom.exe", "wavelink.exe"]
        );
        for k in KNOWN_AUDIO_ROUTERS {
            assert_eq!(u.iter().filter(|e| e == k).count(), 1, "{k}");
        }
        assert!(u.contains(&"elgato.wavelink.exe".to_string()));
        assert_eq!(u.len(), 3 + KNOWN_AUDIO_ROUTERS.len() - 2);
        // Empty user list: exactly the known routers.
        assert_eq!(exclude_union(&[]).len(), KNOWN_AUDIO_ROUTERS.len());
        // Defaults: every default entry and every router, no duplicates.
        let d = exclude_union(&Settings::default().audio.game.exclude);
        let mut sorted = d.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), d.len());
    }

    #[test]
    fn auto_is_the_same_everywhere() {
        // A padded or differently cased "auto" is auto for the pipeline start as for game
        // detection; it never goes looking for a display of that name.
        for v in ["auto", " Auto ", "AUTO\t"] {
            assert!(crate::game_state::is_auto(v), "{v:?}");
            assert_eq!(
                resolve_monitor(v),
                yoink_win::gpu::primary_monitor(),
                "{v:?}"
            );
        }
        assert!(!crate::game_state::is_auto("automatic"));
        // A display name is matched trimmed as well.
        assert_eq!(find_monitor(" "), None);
    }

    #[test]
    fn routing_policy_from_settings() {
        let mut s = Settings::default();
        let p = routing_policy(&s, None, 1234);
        assert!(p.comms_enabled && p.game_enabled && p.mic_enabled);
        assert_eq!(p.game_pid, None);
        assert!(!p.game_all_other);
        assert_eq!(p.own_pids, vec![1234]);
        assert_eq!(p.comms_apps, s.audio.comms.apps);
        assert!(p.exclude.contains(&"elgato.wavelink.exe".to_string()));
        assert_eq!(p.mic_device, None);
        assert_eq!(p.mic_gain_db, 0.0);

        s.audio.game.source = settings::GameAudioSource::AllOther;
        s.audio.comms.enabled = false;
        s.audio.mic.enabled = false;
        s.audio.mic.device = Some("{id}".into());
        s.audio.mic.gain_db = -6.5;
        s.audio.game.enabled = false;
        let p = routing_policy(&s, Some(77), 1);
        assert!(p.game_all_other && !p.comms_enabled && !p.mic_enabled && !p.game_enabled);
        assert_eq!(p.game_pid, Some(77));
        assert_eq!(p.mic_device.as_deref(), Some("{id}"));
        assert_eq!(p.mic_gain_db, -6.5);
        assert_eq!((p.game_device, p.comms_device), (None, None));
    }

    #[test]
    fn device_mode_policy() {
        let mut s = Settings::default();
        // App modes: no device, whatever the device fields say.
        s.audio.game.device = Some("{g}".into());
        s.audio.comms.device = Some("{c}".into());
        let p = routing_policy(&s, Some(9), 1);
        assert_eq!(
            (p.game_device.clone(), p.comms_device.clone()),
            (None, None)
        );
        // Device mode with an id, and with the default output.
        s.audio.game.source = settings::GameAudioSource::Device;
        s.audio.comms.source = settings::CommsAudioSource::Device;
        s.audio.comms.device = None;
        let p = routing_policy(&s, Some(9), 1);
        assert_eq!(p.game_device, Some(OutputDevice::Id("{g}".into())));
        assert_eq!(p.comms_device, Some(OutputDevice::Default));
        assert!(!p.game_all_other);
        // The app lists still reach the router (comms apps stay comms for ownership).
        assert_eq!(p.comms_apps, s.audio.comms.apps);
        assert_eq!(p.game_pid, Some(9));
        assert_eq!(output_device(Some("  ")), OutputDevice::Default);
        assert_eq!(output_device(Some(" {x} ")), OutputDevice::Id("{x}".into()));
    }
}
