// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

//! The settings schema (`settings.json`), its defaults, sanitizing, the restart set and the
//! replay-buffer size maths. See `docs/architecture.md` section 13.
//!
//! Reading is lenient: unknown fields are ignored, missing fields take their defaults, and a
//! field with a value of the wrong type or an unknown enum string takes its default while the
//! rest of the document is kept. Only a document that is not a JSON object is an error.

pub mod store;

use serde::{Deserialize, Serialize};

use crate::hotkey::Hotkey;
use crate::lenient::lenient_struct;

/// The default replay hotkey.
pub const DEFAULT_HOTKEY: &str = "Alt+S";
/// The default export preset.
pub const DEFAULT_EXPORT_PRESET: &str = "20mb";
/// Accepted AAC bitrates in kbps; `audio.bitrate_kbps` snaps to the nearest.
pub const AUDIO_BITRATES_KBPS: [u32; 4] = [96, 128, 160, 192];
/// Range of `replay.seconds`.
pub const REPLAY_SECONDS_RANGE: (u32, u32) = (5, 600);
/// Range of `video.fps`.
pub const FPS_RANGE: (u32, u32) = (10, 240);
/// Range of `video.bitrate_kbps`.
pub const VIDEO_BITRATE_KBPS_RANGE: (u32, u32) = (2000, 150_000);
/// Range of `audio.mic.gain_db`.
pub const MIC_GAIN_DB_RANGE: (f64, f64) = (-20.0, 20.0);

/// Number of audio tracks in every clip (Game, Comms, Mic).
const AUDIO_TRACKS: u64 = 3;
/// Fixed overhead added to the ring limit.
const RING_OVERHEAD_BYTES: u64 = 8 * 1024 * 1024;

/// The whole settings document.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Settings {
    /// Schema version; always 1.
    pub version: u32,
    /// General behavior.
    pub general: GeneralSettings,
    /// Replay length and hotkey.
    pub replay: ReplaySettings,
    /// What and when to capture.
    pub capture: CaptureSettings,
    /// Video encoding.
    pub video: VideoSettings,
    /// Audio tracks.
    pub audio: AudioSettings,
    /// Game detection overrides.
    pub games: GamesSettings,
    /// Process priority tuning.
    pub performance: PerformanceSettings,
    /// Export (UI process).
    pub export: ExportSettings,
}

/// `general` section.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GeneralSettings {
    /// Start the daemon at login.
    pub start_with_windows: bool,
    /// Clips directory; `None` means `%USERPROFILE%\Videos\Yoink` (see `Paths::clips_dir`).
    pub clips_dir: Option<String>,
    /// Show a toast after a save.
    pub save_toast: bool,
    /// Play a sound after a save.
    pub save_sound: bool,
    /// Which sound that is (D-54). Kept while `save_sound` is off.
    pub save_sound_kind: SaveSoundKind,
    /// The window asks once a day whether a newer version exists (D-57). The recorder only
    /// stores this: it never makes a network connection.
    pub check_for_updates: bool,
}

impl GeneralSettings {
    /// The sound to play after a save; `None` while the save sound is off.
    pub fn sound(&self) -> Option<SaveSoundKind> {
        self.save_sound.then_some(self.save_sound_kind)
    }
}

/// A save sound (D-54).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SaveSoundKind {
    /// A light click, then two small bell notes.
    #[default]
    Glint,
    /// Two round, soft synth notes.
    Bloop,
    /// Three soft-mallet notes rolling up a chord.
    Marimba,
}

/// `replay` section.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ReplaySettings {
    /// Seconds kept in the buffer, 5..=600.
    pub seconds: u32,
    /// A clip starts no earlier than the end of the clip saved before it, so two saves in a row
    /// do not hold the same moments twice (D-64). Read at each save.
    pub only_new: bool,
    /// Hotkey text in canonical form (see [`Hotkey`]).
    pub hotkey: String,
    /// How the hotkey is detected.
    pub hotkey_mode: HotkeyMode,
    /// Hotkey that opens the clips folder, in canonical form; `None` means there is none. Always
    /// registered with Windows, whatever `hotkey_mode` says.
    pub folder_hotkey: Option<String>,
}

/// How the replay hotkey is detected.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HotkeyMode {
    /// `RegisterHotKey`.
    #[default]
    Register,
    /// Low-level keyboard hook, for games that swallow registered hotkeys.
    Hook,
}

/// `capture` section.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CaptureSettings {
    /// When to buffer.
    pub when: CaptureWhen,
    /// `"auto"` (follow the game, else primary) or a display id from `displays.list`.
    pub display: String,
    /// Capture the mouse cursor.
    pub cursor: bool,
    /// Capture source kind.
    pub mode: CaptureMode,
}

/// When the replay buffer runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureWhen {
    /// Always buffer.
    #[default]
    Always,
    /// Only while a game is detected.
    GamesOnly,
}

/// Capture source kind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureMode {
    /// A whole display.
    #[default]
    Display,
    /// The game window only (experimental).
    GameWindow,
}

/// `video` section. Every field is in the restart set.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct VideoSettings {
    /// Output resolution cap.
    pub resolution: Resolution,
    /// Frame rate, 10..=240 (the UI offers 30, 60, 120).
    pub fps: u32,
    /// Video bitrate in kbps, 2000..=150000.
    pub bitrate_kbps: u32,
    /// Rate control mode.
    pub rate_control: RateControl,
    /// Encoder vendor choice.
    pub encoder: EncoderChoice,
    /// Encoder speed/quality preset.
    pub preset: EncoderPreset,
    /// Tonemap HDR displays to SDR.
    pub hdr_tonemap: bool,
}

/// Output resolution cap (by height; the width follows the source aspect ratio).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Resolution {
    /// Source resolution.
    #[serde(rename = "native")]
    Native,
    /// At most 2160 lines.
    #[serde(rename = "2160p")]
    P2160,
    /// At most 1440 lines.
    #[serde(rename = "1440p")]
    P1440,
    /// At most 1080 lines.
    #[default]
    #[serde(rename = "1080p")]
    P1080,
    /// At most 720 lines.
    #[serde(rename = "720p")]
    P720,
}

impl Resolution {
    /// Maximum output height, or `None` for native.
    pub fn max_height(&self) -> Option<u32> {
        match self {
            Resolution::Native => None,
            Resolution::P2160 => Some(2160),
            Resolution::P1440 => Some(1440),
            Resolution::P1080 => Some(1080),
            Resolution::P720 => Some(720),
        }
    }
}

/// Encoder rate control.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RateControl {
    /// Variable bitrate (peak 1.5x).
    #[default]
    Vbr,
    /// Constant bitrate.
    Cbr,
}

/// Which hardware encoder to use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EncoderChoice {
    /// The adapter the capture runs on.
    #[default]
    Auto,
    /// NVIDIA NVENC.
    Nvidia,
    /// AMD AMF.
    Amd,
    /// Intel Quick Sync.
    Intel,
}

/// Encoder speed/quality trade-off.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EncoderPreset {
    /// Fastest.
    Performance,
    /// Default.
    #[default]
    Balanced,
    /// Best quality.
    Quality,
}

/// `audio` section.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AudioSettings {
    /// AAC bitrate per track in kbps: 96, 128, 160 or 192. In the restart set.
    pub bitrate_kbps: u32,
    /// Microphone track.
    pub mic: MicSettings,
    /// Comms track.
    pub comms: CommsSettings,
    /// Game track.
    pub game: GameAudioSettings,
}

/// `audio.mic` section.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MicSettings {
    /// Record the microphone.
    pub enabled: bool,
    /// Capture device id; `None` follows the default communications/console device.
    pub device: Option<String>,
    /// Gain in dB, -20..=20.
    pub gain_db: f64,
}

/// `audio.comms` section.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CommsSettings {
    /// Record the comms track.
    pub enabled: bool,
    /// What goes on the comms track: the comms apps, or one output device (D-50).
    pub source: CommsAudioSource,
    /// Device mode: the render endpoint id of the output to record; `None` is the Windows
    /// default output. Kept (and ignored) in app mode.
    pub device: Option<String>,
    /// Executable names (lower case) routed to the comms track. Kept (and ignored) in device
    /// mode.
    pub apps: Vec<String>,
}

/// What goes on the comms track.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommsAudioSource {
    /// The processes of the apps in `audio.comms.apps` (process loopback).
    #[default]
    Apps,
    /// Everything that plays on the output `audio.comms.device` (endpoint loopback).
    Device,
}

/// `audio.game` section.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GameAudioSettings {
    /// Record the game track.
    pub enabled: bool,
    /// What goes on the game track.
    pub source: GameAudioSource,
    /// Device mode: the render endpoint id of the output to record; `None` is the Windows
    /// default output. Kept (and ignored) in the app modes.
    pub device: Option<String>,
    /// Executable names (lower case) never recorded on the game track, empty by default. The
    /// [`AUDIO_ROUTERS`] are never recorded anyway and are not kept here. Kept (and ignored) in
    /// device mode.
    pub exclude: Vec<String>,
}

/// What goes on the game track.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GameAudioSource {
    /// Every app except the comms apps and the exclusions ("All apps except Comms"). A file
    /// that says `game_only` reads as this.
    #[default]
    #[serde(alias = "game_only")]
    AllOther,
    /// Everything that plays on the output `audio.game.device` (endpoint loopback, D-50).
    Device,
}

/// Exe names of audio routers: programs that play other applications' sound again from their
/// own process, voice chat included. The recorder never records them on the Game track,
/// whatever `audio.game.exclude` says, so [`Settings::sanitized`] drops them from that list. The
/// same names as `yoink_audio::router::KNOWN_AUDIO_ROUTERS` (a test of the recorder holds them
/// equal).
pub const AUDIO_ROUTERS: &[&str] = &[
    "elgato.wavelink.exe",
    "wavelink.exe",
    "steelseriessonar.exe",
    "steelseriesgg.exe",
    "audiorelay.exe",
    "voicemeeter.exe",
    "voicemeeter_x64.exe",
    "voicemeeterpro.exe",
    "voicemeeterpro_x64.exe",
    "voicemeeter8.exe",
    "voicemeeter8x64.exe",
];

/// Longest `audio.<track>.device` kept, in bytes; longer values are cut (at a character
/// boundary). Windows endpoint ids are about 55 characters.
pub const MAX_DEVICE_ID_LEN: usize = 512;

/// `games` section: detection overrides by executable name (lower case).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct GamesSettings {
    /// Always treated as games.
    pub always: Vec<String>,
    /// Never treated as games.
    pub never: Vec<String>,
}

/// `performance` section.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct PerformanceSettings {
    /// GPU scheduling priority of the daemon.
    pub gpu_priority: GpuPriority,
}

/// GPU scheduling priority of the daemon.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GpuPriority {
    /// `SetGPUThreadPriority(-2)`.
    #[default]
    Low,
    /// Leave the default.
    Normal,
}

/// `export` section (used by the UI process).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ExportSettings {
    /// Explicit `ffmpeg.exe` path; `None` searches next to the executable, then `PATH`.
    pub ffmpeg_path: Option<String>,
    /// Export directory; `None` means `<clips_dir>\Exports`.
    pub dir: Option<String>,
    /// Copy the exported file to the clipboard.
    pub copy_to_clipboard: bool,
    /// Last used preset: `full`, `10mb`, `20mb`, `50mb`, `100mb`, `1gb` or `custom:<megabytes>`.
    pub last_preset: String,
    /// Size of the copies made for sharing, in the form of `last_preset`.
    pub share_preset: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            version: 1,
            general: GeneralSettings::default(),
            replay: ReplaySettings::default(),
            capture: CaptureSettings::default(),
            video: VideoSettings::default(),
            audio: AudioSettings::default(),
            games: GamesSettings::default(),
            performance: PerformanceSettings::default(),
            export: ExportSettings::default(),
        }
    }
}

impl Default for GeneralSettings {
    fn default() -> Self {
        GeneralSettings {
            start_with_windows: true,
            clips_dir: None,
            save_toast: true,
            save_sound: false,
            save_sound_kind: SaveSoundKind::Glint,
            check_for_updates: true,
        }
    }
}

impl Default for ReplaySettings {
    fn default() -> Self {
        ReplaySettings {
            seconds: 30,
            only_new: false,
            hotkey: DEFAULT_HOTKEY.to_owned(),
            hotkey_mode: HotkeyMode::Register,
            folder_hotkey: None,
        }
    }
}

impl Default for CaptureSettings {
    fn default() -> Self {
        CaptureSettings {
            when: CaptureWhen::Always,
            display: "auto".to_owned(),
            cursor: true,
            mode: CaptureMode::Display,
        }
    }
}

impl Default for VideoSettings {
    fn default() -> Self {
        VideoSettings {
            resolution: Resolution::P1080,
            fps: 60,
            bitrate_kbps: 20_000,
            rate_control: RateControl::Vbr,
            encoder: EncoderChoice::Auto,
            preset: EncoderPreset::Balanced,
            hdr_tonemap: true,
        }
    }
}

impl Default for AudioSettings {
    fn default() -> Self {
        AudioSettings {
            bitrate_kbps: 160,
            mic: MicSettings::default(),
            comms: CommsSettings::default(),
            game: GameAudioSettings::default(),
        }
    }
}

impl Default for MicSettings {
    fn default() -> Self {
        MicSettings {
            enabled: true,
            device: None,
            gain_db: 0.0,
        }
    }
}

fn strings(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

impl Default for CommsSettings {
    fn default() -> Self {
        CommsSettings {
            enabled: true,
            source: CommsAudioSource::Apps,
            device: None,
            apps: strings(&[
                "discord.exe",
                "discordptb.exe",
                "discordcanary.exe",
                "ts3client_win64.exe",
                "teamspeak.exe",
                "mumble.exe",
            ]),
        }
    }
}

impl Default for GameAudioSettings {
    fn default() -> Self {
        GameAudioSettings {
            enabled: true,
            source: GameAudioSource::AllOther,
            device: None,
            exclude: Vec::new(),
        }
    }
}

impl Default for ExportSettings {
    fn default() -> Self {
        ExportSettings {
            ffmpeg_path: None,
            dir: None,
            copy_to_clipboard: true,
            last_preset: DEFAULT_EXPORT_PRESET.to_owned(),
            share_preset: DEFAULT_EXPORT_PRESET.to_owned(),
        }
    }
}

lenient_struct!(Settings {
    version,
    general,
    replay,
    capture,
    video,
    audio,
    games,
    performance,
    export
});
lenient_struct!(GeneralSettings {
    start_with_windows,
    clips_dir,
    save_toast,
    save_sound,
    save_sound_kind,
    check_for_updates
});
lenient_struct!(ReplaySettings {
    seconds,
    only_new,
    hotkey,
    hotkey_mode,
    folder_hotkey
});
lenient_struct!(CaptureSettings {
    when,
    display,
    cursor,
    mode
});
lenient_struct!(VideoSettings {
    resolution,
    fps,
    bitrate_kbps,
    rate_control,
    encoder,
    preset,
    hdr_tonemap
});
lenient_struct!(AudioSettings {
    bitrate_kbps,
    mic,
    comms,
    game
});
lenient_struct!(MicSettings {
    enabled,
    device,
    gain_db
});
lenient_struct!(CommsSettings { enabled, source, device } lists { apps });
lenient_struct!(GameAudioSettings { enabled, source, device } lists { exclude });
lenient_struct!(GamesSettings {} lists { always, never });
lenient_struct!(PerformanceSettings { gpu_priority });
lenient_struct!(ExportSettings {
    ffmpeg_path,
    dir,
    copy_to_clipboard,
    last_preset,
    share_preset
});

/// Trims, lower-cases, removes empty entries and duplicates (keeping the first occurrence).
fn sanitize_exe_list(list: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(list.len());
    for item in list {
        let s = item.trim().to_lowercase();
        if !s.is_empty() && !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

/// Blank becomes `None`; anything else is trimmed.
fn sanitize_opt(s: Option<String>) -> Option<String> {
    s.and_then(|s| {
        let t = s.trim();
        if t.is_empty() {
            None
        } else if t.len() == s.len() {
            Some(s)
        } else {
            Some(t.to_owned())
        }
    })
}

/// An output device id: blank becomes `None`, anything else is trimmed and cut to
/// [`MAX_DEVICE_ID_LEN`] bytes (at a character boundary). Otherwise opaque and kept as it is.
fn sanitize_device(s: Option<String>) -> Option<String> {
    sanitize_opt(s).map(|mut s| {
        if s.len() > MAX_DEVICE_ID_LEN {
            let mut end = MAX_DEVICE_ID_LEN;
            while !s.is_char_boundary(end) {
                end -= 1;
            }
            s.truncate(end);
            // The cut may leave trailing whitespace.
            s.truncate(s.trim_end().len());
        }
        s
    })
}

fn snap_audio_bitrate(kbps: u32) -> u32 {
    let mut best = AUDIO_BITRATES_KBPS[0];
    for b in AUDIO_BITRATES_KBPS {
        if b.abs_diff(kbps) < best.abs_diff(kbps) {
            best = b;
        }
    }
    best
}

impl Settings {
    /// Returns a copy with every value brought into range:
    ///
    /// - `version` forced to 1;
    /// - `replay.seconds` clamped to 5..=600, `video.fps` to 10..=240, `video.bitrate_kbps` to
    ///   2000..=150000;
    /// - `audio.bitrate_kbps` snapped to the nearest of 96, 128, 160, 192 (ties go down);
    /// - `audio.mic.gain_db` clamped to -20..=20, NaN and infinities become 0;
    /// - executable-name lists trimmed, lower-cased, de-duplicated (order kept), empties removed;
    ///   the [`AUDIO_ROUTERS`] removed from `audio.game.exclude`;
    /// - `replay.hotkey` rewritten in canonical form, or reset to `Alt+S` if it does not parse;
    /// - `replay.folder_hotkey` rewritten in canonical form, or `None` if it does not parse or is
    ///   the same combination as `replay.hotkey`;
    /// - optional strings that are empty or whitespace become `None`, others are trimmed;
    ///   `audio.game.device` and `audio.comms.device` are also cut to [`MAX_DEVICE_ID_LEN`]
    ///   bytes (an unknown `source` string already reads as the default);
    /// - `capture.display` trimmed, empty becomes `"auto"`; the presets of `export` trimmed, empty
    ///   becomes `"20mb"`.
    pub fn sanitized(mut self) -> Settings {
        self.version = 1;

        let g = &mut self.general;
        g.clips_dir = sanitize_opt(g.clips_dir.take());

        let r = &mut self.replay;
        r.seconds = r
            .seconds
            .clamp(REPLAY_SECONDS_RANGE.0, REPLAY_SECONDS_RANGE.1);
        r.hotkey = match Hotkey::parse(&r.hotkey) {
            Ok(hk) => hk.to_string(),
            Err(_) => DEFAULT_HOTKEY.to_owned(),
        };
        r.folder_hotkey = r
            .folder_hotkey
            .as_deref()
            .and_then(|t| Hotkey::parse(t).ok())
            .map(|hk| hk.to_string())
            .filter(|t| *t != r.hotkey);

        let c = &mut self.capture;
        let display = c.display.trim();
        c.display = if display.is_empty() {
            "auto".to_owned()
        } else {
            display.to_owned()
        };

        let v = &mut self.video;
        v.fps = v.fps.clamp(FPS_RANGE.0, FPS_RANGE.1);
        v.bitrate_kbps = v
            .bitrate_kbps
            .clamp(VIDEO_BITRATE_KBPS_RANGE.0, VIDEO_BITRATE_KBPS_RANGE.1);

        let a = &mut self.audio;
        a.bitrate_kbps = snap_audio_bitrate(a.bitrate_kbps);
        a.mic.device = sanitize_opt(a.mic.device.take());
        a.mic.gain_db = if a.mic.gain_db.is_finite() {
            a.mic
                .gain_db
                .clamp(MIC_GAIN_DB_RANGE.0, MIC_GAIN_DB_RANGE.1)
        } else {
            0.0
        };
        a.comms.apps = sanitize_exe_list(std::mem::take(&mut a.comms.apps));
        a.comms.device = sanitize_device(a.comms.device.take());
        a.game.exclude = sanitize_exe_list(std::mem::take(&mut a.game.exclude));
        a.game
            .exclude
            .retain(|e| !AUDIO_ROUTERS.contains(&e.as_str()));
        a.game.device = sanitize_device(a.game.device.take());

        let gm = &mut self.games;
        gm.always = sanitize_exe_list(std::mem::take(&mut gm.always));
        gm.never = sanitize_exe_list(std::mem::take(&mut gm.never));

        let e = &mut self.export;
        e.ffmpeg_path = sanitize_opt(e.ffmpeg_path.take());
        e.dir = sanitize_opt(e.dir.take());
        for preset in [&mut e.last_preset, &mut e.share_preset] {
            let p = preset.trim();
            *preset = if p.is_empty() {
                DEFAULT_EXPORT_PRESET.to_owned()
            } else {
                p.to_owned()
            };
        }

        self
    }

    /// The parsed replay hotkey, or the default if the stored text does not parse.
    pub fn hotkey(&self) -> Hotkey {
        Hotkey::parse(&self.replay.hotkey)
            .or_else(|_| Hotkey::parse(DEFAULT_HOTKEY))
            .expect("the default hotkey parses")
    }

    /// The parsed hotkey that opens the clips folder, if one is set.
    pub fn folder_hotkey(&self) -> Option<Hotkey> {
        Hotkey::parse(self.replay.folder_hotkey.as_deref()?).ok()
    }

    /// True when going from `self` to `new` needs the capture pipeline restarted: any change to
    /// `replay.seconds`, anything under `video`, `capture.display` or `audio.bitrate_kbps`.
    pub fn restart_required(&self, new: &Settings) -> bool {
        self.replay.seconds != new.replay.seconds
            || self.video != new.video
            || self.capture.display != new.capture.display
            || self.audio.bitrate_kbps != new.audio.bitrate_kbps
    }

    /// Target video bitrate in bits per second.
    pub fn video_bps(&self) -> u64 {
        u64::from(self.video.bitrate_kbps) * 1000
    }

    /// AAC bitrate of one audio track in bits per second.
    pub fn audio_bps(&self) -> u64 {
        u64::from(self.audio.bitrate_kbps) * 1000
    }

    /// Expected peak video bitrate in bits per second: 1.5x the target for VBR, 1.1x for CBR.
    pub fn peak_video_bps(&self) -> u64 {
        let bps = self.video_bps();
        match self.video.rate_control {
            RateControl::Vbr => bps * 3 / 2,
            RateControl::Cbr => bps * 11 / 10,
        }
    }

    /// Hard size limit of the replay ring in bytes:
    /// `peak_video_bps / 8 * (seconds + 2) * 1.10 + 3 * audio_bps / 8 * (seconds + 2) + 8 MiB`,
    /// evaluated left to right in integer arithmetic.
    pub fn buffer_limit_bytes(&self) -> u64 {
        let secs = u64::from(self.replay.seconds) + 2;
        let video = self.peak_video_bps() / 8 * secs * 11 / 10;
        let audio = AUDIO_TRACKS * self.audio_bps() / 8 * secs;
        video + audio + RING_OVERHEAD_BYTES
    }

    /// Typical memory use of a full replay ring in bytes:
    /// `(video_bps + 3 * audio_bps) / 8 * seconds`.
    pub fn buffer_typical_bytes(&self) -> u64 {
        (self.video_bps() + AUDIO_TRACKS * self.audio_bps()) / 8 * u64::from(self.replay.seconds)
    }
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default, clippy::type_complexity)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn default_json() -> Value {
        json!({
          "version": 1,
          "general": {
            "start_with_windows": true,
            "clips_dir": null,
            "save_toast": true,
            "save_sound": false,
            "save_sound_kind": "glint",
            "check_for_updates": true
          },
          "replay": { "seconds": 30, "only_new": false, "hotkey": "Alt+S",
                      "hotkey_mode": "register", "folder_hotkey": null },
          "capture": { "when": "always", "display": "auto", "cursor": true, "mode": "display" },
          "video": {
            "resolution": "1080p", "fps": 60, "bitrate_kbps": 20000, "rate_control": "vbr",
            "encoder": "auto", "preset": "balanced", "hdr_tonemap": true
          },
          "audio": {
            "bitrate_kbps": 160,
            "mic":   { "enabled": true, "device": null, "gain_db": 0.0 },
            "comms": { "enabled": true,
                       "source": "apps",
                       "device": null,
                       "apps": ["discord.exe", "discordptb.exe", "discordcanary.exe",
                                "ts3client_win64.exe", "teamspeak.exe", "mumble.exe"] },
            "game":  { "enabled": true,
                       "source": "all_other",
                       "device": null,
                       "exclude": [] }
          },
          "games": { "always": [], "never": [] },
          "performance": { "gpu_priority": "low" },
          "export": {
            "ffmpeg_path": null, "dir": null, "copy_to_clipboard": true, "last_preset": "20mb",
            "share_preset": "20mb"
          }
        })
    }

    /// Every field changed from its default.
    fn non_default() -> Settings {
        Settings {
            version: 1,
            general: GeneralSettings {
                start_with_windows: false,
                clips_dir: Some(r"D:\Clips".into()),
                save_toast: false,
                save_sound: true,
                save_sound_kind: SaveSoundKind::Marimba,
                check_for_updates: false,
            },
            replay: ReplaySettings {
                seconds: 120,
                only_new: true,
                hotkey: "Ctrl+Shift+F9".into(),
                hotkey_mode: HotkeyMode::Hook,
                folder_hotkey: Some("Ctrl+Alt+O".into()),
            },
            capture: CaptureSettings {
                when: CaptureWhen::GamesOnly,
                display: "display-2".into(),
                cursor: false,
                mode: CaptureMode::GameWindow,
            },
            video: VideoSettings {
                resolution: Resolution::P1440,
                fps: 120,
                bitrate_kbps: 50_000,
                rate_control: RateControl::Cbr,
                encoder: EncoderChoice::Nvidia,
                preset: EncoderPreset::Quality,
                hdr_tonemap: false,
            },
            audio: AudioSettings {
                bitrate_kbps: 192,
                mic: MicSettings {
                    enabled: false,
                    device: Some("{0.0.1.00000000}.{abc}".into()),
                    gain_db: -3.5,
                },
                comms: CommsSettings {
                    enabled: false,
                    source: CommsAudioSource::Device,
                    device: Some("{0.0.0.00000000}.{chat}".into()),
                    apps: vec!["skype.exe".into()],
                },
                game: GameAudioSettings {
                    enabled: false,
                    source: GameAudioSource::Device,
                    device: Some("{0.0.0.00000000}.{game}".into()),
                    exclude: vec!["obs64.exe".into()],
                },
            },
            games: GamesSettings {
                always: vec!["emu.exe".into()],
                never: vec!["blender.exe".into()],
            },
            performance: PerformanceSettings {
                gpu_priority: GpuPriority::Normal,
            },
            export: ExportSettings {
                ffmpeg_path: Some(r"C:\ffmpeg\ffmpeg.exe".into()),
                dir: Some(r"D:\Exports".into()),
                copy_to_clipboard: false,
                last_preset: "custom:25".into(),
                share_preset: "10mb".into(),
            },
        }
    }

    fn parse(v: Value) -> Settings {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn default_serializes_to_document() {
        let v = serde_json::to_value(Settings::default()).unwrap();
        assert_eq!(v, default_json());
        assert_eq!(parse(default_json()), Settings::default());
        let text = serde_json::to_string_pretty(&Settings::default()).unwrap();
        assert_eq!(
            serde_json::from_str::<Settings>(&text).unwrap(),
            Settings::default()
        );
    }

    #[test]
    fn every_field_round_trips() {
        let s = non_default();
        let text = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<Settings>(&text).unwrap(), s);
        assert_eq!(s.clone().sanitized(), s);
    }

    #[test]
    fn lenient_empty_object() {
        assert_eq!(parse(json!({})), Settings::default());
    }

    #[test]
    fn lenient_bad_fields_keep_the_rest() {
        let mut v = serde_json::to_value(non_default()).unwrap();
        v["video"]["rate_control"] = json!("turbo");
        v["replay"]["seconds"] = json!("ninety");
        let s = parse(v);
        let mut expected = non_default();
        expected.video.rate_control = RateControl::Vbr;
        expected.replay.seconds = 30;
        assert_eq!(s, expected);

        // A section of the wrong type takes its defaults.
        let s = parse(json!({ "video": 5, "audio": { "mic": [] } }));
        assert_eq!(s, Settings::default());
        // A wrongly typed list entry is dropped; the rest of the list is kept.
        let s = parse(json!({ "audio": { "comms": { "apps": ["a.exe", 3, "b.exe"] } } }));
        assert_eq!(s.audio.comms.apps, vec!["a.exe", "b.exe"]);
        // null for a non-optional field keeps the default.
        let s = parse(json!({ "general": { "save_toast": null } }));
        assert!(s.general.save_toast);
    }

    #[test]
    fn save_sound_kind() {
        // A file from before there was a choice: the sound stays on, with the default sound.
        let s = parse(json!({ "general": { "save_sound": true } }));
        assert_eq!(s.general.sound(), Some(SaveSoundKind::Glint));
        // A sound this version does not know keeps the default; the switch is kept.
        let s = parse(json!({ "general": { "save_sound": true, "save_sound_kind": "gong" } }));
        assert_eq!(s.general.sound(), Some(SaveSoundKind::Glint));
        // The choice is kept while the sound is off.
        let s = parse(json!({ "general": { "save_sound_kind": "bloop" } }));
        assert_eq!(s.general.save_sound_kind, SaveSoundKind::Bloop);
        assert_eq!(s.general.sound(), None);
        for (kind, name) in [
            (SaveSoundKind::Glint, "glint"),
            (SaveSoundKind::Bloop, "bloop"),
            (SaveSoundKind::Marimba, "marimba"),
        ] {
            assert_eq!(serde_json::to_value(kind).unwrap(), json!(name));
            let s = parse(json!({ "general": { "save_sound": true, "save_sound_kind": name } }));
            assert_eq!(s.general.sound(), Some(kind));
        }
    }

    #[test]
    fn lenient_unknown_fields_ignored() {
        let mut v = default_json();
        v["future"] = json!({ "x": 1 });
        v["video"]["av1"] = json!(true);
        assert_eq!(parse(v), Settings::default());
    }

    #[test]
    fn lenient_nested_partial() {
        let s = parse(json!({
            "video": { "fps": 120 },
            "audio": { "mic": { "gain_db": 4 } },
            "export": { "dir": "E:\\x" }
        }));
        let mut expected = Settings::default();
        expected.video.fps = 120;
        expected.audio.mic.gain_db = 4.0;
        expected.export.dir = Some("E:\\x".into());
        assert_eq!(s, expected);
    }

    #[test]
    fn not_an_object_is_an_error() {
        assert!(serde_json::from_str::<Settings>("[1,2]").is_err());
        assert!(serde_json::from_str::<Settings>("3").is_err());
        assert!(serde_json::from_str::<Settings>("null").is_err());
        assert!(serde_json::from_str::<Settings>("{").is_err());
    }

    #[test]
    fn sanitized_clamps() {
        let mut s = Settings::default();
        s.version = 7;
        s.replay.seconds = 1;
        s.video.fps = 1000;
        s.video.bitrate_kbps = 10;
        let s = s.sanitized();
        assert_eq!(s.version, 1);
        assert_eq!(s.replay.seconds, 5);
        assert_eq!(s.video.fps, 240);
        assert_eq!(s.video.bitrate_kbps, 2000);

        let mut s = Settings::default();
        s.replay.seconds = 601;
        s.video.fps = 0;
        s.video.bitrate_kbps = 1_000_000;
        let s = s.sanitized();
        assert_eq!(s.replay.seconds, 600);
        assert_eq!(s.video.fps, 10);
        assert_eq!(s.video.bitrate_kbps, 150_000);
    }

    #[test]
    fn sanitized_audio_bitrate_snaps() {
        for (input, want) in [
            (0, 96),
            (96, 96),
            (111, 96),
            (112, 96),
            (113, 128),
            (150, 160),
            (160, 160),
            (176, 160),
            (177, 192),
            (9999, 192),
        ] {
            let mut s = Settings::default();
            s.audio.bitrate_kbps = input;
            assert_eq!(s.sanitized().audio.bitrate_kbps, want, "{input}");
        }
    }

    #[test]
    fn sanitized_gain() {
        for (input, want) in [
            (f64::NAN, 0.0),
            (f64::INFINITY, 0.0),
            (f64::NEG_INFINITY, 0.0),
            (-25.0, -20.0),
            (25.0, 20.0),
            (-7.5, -7.5),
        ] {
            let mut s = Settings::default();
            s.audio.mic.gain_db = input;
            assert_eq!(s.sanitized().audio.mic.gain_db, want, "{input}");
        }
    }

    #[test]
    fn sanitized_lists() {
        let mut s = Settings::default();
        s.audio.comms.apps = vec![
            " Discord.EXE ".into(),
            "".into(),
            "mumble.exe".into(),
            "discord.exe".into(),
            "   ".into(),
            "Zoom.exe".into(),
        ];
        s.audio.game.exclude = vec!["A.exe".into(), "a.exe".into()];
        s.games.always = vec![" X.exe".into(), "x.EXE".into(), "".into()];
        s.games.never = vec!["B.exe ".into(), "c.exe".into(), "b.exe".into()];
        let s = s.sanitized();
        assert_eq!(
            s.audio.comms.apps,
            vec!["discord.exe", "mumble.exe", "zoom.exe"]
        );
        assert_eq!(s.audio.game.exclude, vec!["a.exe"]);
        assert_eq!(s.games.always, vec!["x.exe"]);
        assert_eq!(s.games.never, vec!["b.exe", "c.exe"]);
    }

    #[test]
    fn sanitized_hotkey() {
        let mut s = Settings::default();
        s.replay.hotkey = "shift + ctrl + f9".into();
        assert_eq!(s.clone().sanitized().replay.hotkey, "Ctrl+Shift+F9");
        s.replay.hotkey = "Banana".into();
        assert_eq!(s.clone().sanitized().replay.hotkey, "Alt+S");
        s.replay.hotkey = "A".into();
        assert_eq!(s.clone().sanitized().replay.hotkey, "Alt+S");
        assert_eq!(s.hotkey().to_string(), "Alt+S");
    }

    #[test]
    fn sanitized_folder_hotkey() {
        let clean = |hotkey: &str, folder: Option<&str>| {
            let mut s = Settings::default();
            s.replay.hotkey = hotkey.into();
            s.replay.folder_hotkey = folder.map(Into::into);
            s.sanitized()
        };
        let s = clean("Alt+S", Some("shift + ctrl + f9"));
        assert_eq!(s.replay.folder_hotkey.as_deref(), Some("Ctrl+Shift+F9"));
        assert_eq!(s.folder_hotkey().unwrap().to_string(), "Ctrl+Shift+F9");
        // None, empty and what is not a hotkey: there is none.
        for t in [None, Some(""), Some("Banana"), Some("A")] {
            let s = clean("Alt+S", t);
            assert_eq!(s.replay.folder_hotkey, None, "{t:?}");
            assert_eq!(s.folder_hotkey(), None, "{t:?}");
        }
        // The combination that saves a clip keeps doing that, however it is written.
        let s = clean("ctrl+alt+o", Some("Alt+Ctrl+O"));
        assert_eq!(s.replay.hotkey, "Ctrl+Alt+O");
        assert_eq!(s.replay.folder_hotkey, None);
        assert_eq!(clean("Banana", Some("Alt+S")).replay.folder_hotkey, None);
    }

    #[test]
    fn default_hotkey_is_canonical_and_valid() {
        let hk = Hotkey::parse(DEFAULT_HOTKEY).expect("the default hotkey parses");
        assert_eq!(hk.to_string(), "Alt+S");
        assert_eq!(hk.to_string(), DEFAULT_HOTKEY);
        assert_eq!(hk.validate(), Ok(()));
        let s = Settings::default();
        assert_eq!(s.replay.hotkey, "Alt+S");
        assert_eq!(s.clone().sanitized().replay.hotkey, "Alt+S");
        assert_eq!(s.hotkey(), hk);
    }

    #[test]
    fn stored_hotkey_survives_a_new_default() {
        // A settings file written under the old default keeps its value.
        let mut v = default_json();
        v["replay"]["hotkey"] = json!("Alt+F8");
        let s = parse(v).sanitized();
        assert_eq!(s.replay.hotkey, "Alt+F8");
        assert_eq!(s.hotkey().to_string(), "Alt+F8");
    }

    #[test]
    fn sanitized_optional_strings() {
        let mut s = Settings::default();
        s.general.clips_dir = Some("   ".into());
        s.audio.mic.device = Some("".into());
        s.export.ffmpeg_path = Some(" C:\\ff\\ffmpeg.exe ".into());
        s.export.dir = Some("\t".into());
        s.capture.display = "  ".into();
        s.export.last_preset = " ".into();
        s.export.share_preset = " ".into();
        let s = s.sanitized();
        assert_eq!(s.general.clips_dir, None);
        assert_eq!(s.audio.mic.device, None);
        assert_eq!(s.export.ffmpeg_path.as_deref(), Some("C:\\ff\\ffmpeg.exe"));
        assert_eq!(s.export.dir, None);
        assert_eq!(s.capture.display, "auto");
        assert_eq!(s.export.last_preset, "20mb");
        assert_eq!(s.export.share_preset, "20mb");
        assert_eq!(Settings::default().sanitized(), Settings::default());
    }

    #[test]
    fn restart_set() {
        let base = Settings::default();
        let changes: Vec<(&str, fn(&mut Settings))> = vec![
            ("replay.seconds", |s| s.replay.seconds = 60),
            ("video.resolution", |s| {
                s.video.resolution = Resolution::Native
            }),
            ("video.fps", |s| s.video.fps = 30),
            ("video.bitrate_kbps", |s| s.video.bitrate_kbps = 30_000),
            ("video.rate_control", |s| {
                s.video.rate_control = RateControl::Cbr
            }),
            ("video.encoder", |s| s.video.encoder = EncoderChoice::Intel),
            ("video.preset", |s| {
                s.video.preset = EncoderPreset::Performance
            }),
            ("video.hdr_tonemap", |s| s.video.hdr_tonemap = false),
            ("capture.display", |s| s.capture.display = "x".into()),
            ("audio.bitrate_kbps", |s| s.audio.bitrate_kbps = 128),
        ];
        for (name, f) in changes {
            let mut new = base.clone();
            f(&mut new);
            assert!(base.restart_required(&new), "{name}");
        }
        let live: Vec<(&str, fn(&mut Settings))> = vec![
            ("replay.only_new", |s| s.replay.only_new = true),
            ("replay.hotkey", |s| s.replay.hotkey = "Alt+F9".into()),
            ("replay.hotkey_mode", |s| {
                s.replay.hotkey_mode = HotkeyMode::Hook
            }),
            ("replay.folder_hotkey", |s| {
                s.replay.folder_hotkey = Some("Ctrl+Alt+O".into())
            }),
            ("capture.cursor", |s| s.capture.cursor = false),
            ("capture.when", |s| s.capture.when = CaptureWhen::GamesOnly),
            ("audio.mic.gain_db", |s| s.audio.mic.gain_db = 3.0),
            ("audio.comms.apps", |s| s.audio.comms.apps.clear()),
            ("audio.comms.source", |s| {
                s.audio.comms.source = CommsAudioSource::Device
            }),
            ("audio.comms.device", |s| {
                s.audio.comms.device = Some("{x}".into())
            }),
            ("audio.game.source", |s| {
                s.audio.game.source = GameAudioSource::Device
            }),
            ("audio.game.device", |s| {
                s.audio.game.device = Some("{y}".into())
            }),
            ("general.clips_dir", |s| {
                s.general.clips_dir = Some("D:\\".into())
            }),
            ("performance", |s| {
                s.performance.gpu_priority = GpuPriority::Normal
            }),
            ("export.share_preset", |s| {
                s.export.share_preset = "10mb".into()
            }),
            ("export.last_preset", |s| {
                s.export.last_preset = "full".into()
            }),
        ];
        for (name, f) in live {
            let mut new = base.clone();
            f(&mut new);
            assert!(!base.restart_required(&new), "{name}");
        }
        assert!(!base.restart_required(&base.clone()));
    }

    #[test]
    fn output_device_fields() {
        // A file written before device mode existed: the new fields take their defaults and the
        // rest is kept.
        let s = parse(json!({ "audio": {
            "comms": { "enabled": false, "apps": ["mumble.exe"] },
            "game": { "source": "all_other", "exclude": ["x.exe"] }
        } }));
        assert_eq!(s.audio.comms.source, CommsAudioSource::Apps);
        assert_eq!(s.audio.comms.device, None);
        assert!(!s.audio.comms.enabled);
        assert_eq!(s.audio.comms.apps, ["mumble.exe"]);
        assert_eq!(s.audio.game.source, GameAudioSource::AllOther);
        assert_eq!(s.audio.game.device, None);
        assert_eq!(s.audio.game.exclude, ["x.exe"]);

        // Device mode, as the Settings page writes it.
        let id = "{0.0.0.00000000}.{8f0c3c5e-0d4f-4f8e-9f0e-2b1d7c1b9a11}";
        let v = json!({ "audio": {
            "comms": { "source": "device", "device": id },
            "game": { "source": "device", "device": null }
        } });
        let s = parse(v);
        assert_eq!(s.audio.comms.source, CommsAudioSource::Device);
        assert_eq!(s.audio.comms.device.as_deref(), Some(id));
        assert_eq!(s.audio.game.source, GameAudioSource::Device);
        assert_eq!(s.audio.game.device, None);
        // The app lists are kept untouched in device mode.
        assert_eq!(s.audio.comms.apps, CommsSettings::default().apps);
        assert_eq!(s.audio.game.exclude, GameAudioSettings::default().exclude);
        // Round trip, sanitized or not.
        let text = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<Settings>(&text).unwrap(), s);
        assert_eq!(s.clone().sanitized(), s);
        let out = serde_json::to_value(&s).unwrap();
        assert_eq!(out["audio"]["comms"]["source"], "device");
        assert_eq!(out["audio"]["comms"]["device"], id);
        assert_eq!(out["audio"]["game"]["source"], "device");
        assert_eq!(out["audio"]["game"]["device"], Value::Null);

        // Unknown source strings and wrongly typed values take the defaults; the rest stays.
        let s = parse(json!({ "audio": {
            "comms": { "source": "speakers", "device": 7, "apps": ["a.exe"] },
            "game": { "source": "everything", "device": ["x"], "enabled": false }
        } }));
        assert_eq!(s.audio.comms.source, CommsAudioSource::Apps);
        assert_eq!(s.audio.comms.device, None);
        assert_eq!(s.audio.comms.apps, ["a.exe"]);
        assert_eq!(s.audio.game.source, GameAudioSource::AllOther);
        assert_eq!(s.audio.game.device, None);
        assert!(!s.audio.game.enabled);

        // The id is opaque: trimmed, case and braces kept, blank is the default output.
        let mut s = Settings::default();
        s.audio.game.device = Some(format!("  {id}\t"));
        s.audio.comms.device = Some("   ".into());
        let s = s.sanitized();
        assert_eq!(s.audio.game.device.as_deref(), Some(id));
        assert_eq!(s.audio.comms.device, None);
        let mut s = Settings::default();
        s.audio.game.device = Some("{ABC}.{Def}".into());
        assert_eq!(
            s.sanitized().audio.game.device.as_deref(),
            Some("{ABC}.{Def}")
        );

        // An absurdly long value is cut to the limit, at a character boundary.
        let mut s = Settings::default();
        s.audio.comms.device = Some("é".repeat(MAX_DEVICE_ID_LEN));
        let d = s.sanitized().audio.comms.device.unwrap();
        assert!(d.len() <= MAX_DEVICE_ID_LEN && d.len() >= MAX_DEVICE_ID_LEN - 1);
        assert!(d.chars().all(|c| c == 'é'));
    }

    /// `audio.game` as earlier versions wrote it by default: the source `game_only` and the
    /// list of audio routers.
    fn earlier_game_defaults() -> Value {
        json!({
            "enabled": true,
            "source": "game_only",
            "device": null,
            "exclude": ["steelseriessonar.exe", "steelseriesgg.exe", "voicemeeter.exe",
                        "voicemeeterpro.exe", "voicemeeter8.exe", "wavelink.exe",
                        "audiorelay.exe", "elgato.wavelink.exe", "voicemeeter_x64.exe",
                        "voicemeeterpro_x64.exe", "voicemeeter8x64.exe"]
        })
    }

    fn load(v: Value) -> Settings {
        parse(v).sanitized()
    }

    #[test]
    fn earlier_game_settings_load_as_all_apps_except_comms() {
        // A whole file written with the earlier defaults loads as today's defaults.
        let mut v = default_json();
        v["audio"]["game"] = earlier_game_defaults();
        assert_eq!(load(v), Settings::default());

        // `game_only` on its own is the app source.
        let s = parse(json!({ "audio": { "game": { "source": "game_only" } } }));
        assert_eq!(s.audio.game.source, GameAudioSource::AllOther);
        // It is written back as `all_other`.
        let out = serde_json::to_value(&s).unwrap();
        assert_eq!(out["audio"]["game"]["source"], "all_other");

        // The routers go, the user's own entries stay, in their order; the other fields are
        // kept.
        let mut g = earlier_game_defaults();
        g["enabled"] = json!(false);
        g["device"] = json!("{0.0.0.00000000}.{game}");
        g["exclude"] = json!([
            "steelseriessonar.exe",
            "OBS64.exe",
            "wavelink.exe",
            "audiorelay.exe",
            "spotify.exe",
            "Elgato.WaveLink.exe",
            "obs64.exe"
        ]);
        let s = load(json!({ "audio": { "game": g } }));
        assert_eq!(s.audio.game.exclude, ["obs64.exe", "spotify.exe"]);
        assert_eq!(s.audio.game.source, GameAudioSource::AllOther);
        assert!(!s.audio.game.enabled);
        assert_eq!(
            s.audio.game.device.as_deref(),
            Some("{0.0.0.00000000}.{game}")
        );

        // Device mode stays device mode; its list is cleaned the same way.
        let mut g = earlier_game_defaults();
        g["source"] = json!("device");
        let s = load(json!({ "audio": { "game": g } }));
        assert_eq!(s.audio.game.source, GameAudioSource::Device);
        assert!(s.audio.game.exclude.is_empty());

        // A router added later is not kept either: it is never recorded anyway.
        let mut s = Settings::default();
        s.audio.game.exclude = vec!["voicemeeter8x64.exe".into(), "discord.exe".into()];
        assert_eq!(s.sanitized().audio.game.exclude, ["discord.exe"]);
        // Every router name is dropped.
        let mut s = Settings::default();
        s.audio.game.exclude = AUDIO_ROUTERS.iter().map(|r| r.to_string()).collect();
        assert!(s.sanitized().audio.game.exclude.is_empty());
    }

    #[test]
    fn resolution_heights() {
        assert_eq!(Resolution::Native.max_height(), None);
        assert_eq!(Resolution::P2160.max_height(), Some(2160));
        assert_eq!(Resolution::P1440.max_height(), Some(1440));
        assert_eq!(Resolution::P1080.max_height(), Some(1080));
        assert_eq!(Resolution::P720.max_height(), Some(720));
    }

    #[test]
    fn buffer_maths_defaults() {
        let s = Settings::default();
        assert_eq!(s.peak_video_bps(), 30_000_000);
        // 30e6 / 8 = 3_750_000; * 32 = 120_000_000; * 1.1 = 132_000_000
        // 3 * 160_000 / 8 = 60_000; * 32 = 1_920_000; + 8 MiB = 8_388_608
        assert_eq!(s.buffer_limit_bytes(), 142_308_608);
        // (20_000_000 + 480_000) / 8 * 30
        assert_eq!(s.buffer_typical_bytes(), 76_800_000);

        let mut cbr = s.clone();
        cbr.video.rate_control = RateControl::Cbr;
        assert_eq!(cbr.peak_video_bps(), 22_000_000);
        // 22e6 / 8 = 2_750_000; * 32 = 88_000_000; * 1.1 = 96_800_000
        assert_eq!(cbr.buffer_limit_bytes(), 96_800_000 + 1_920_000 + 8_388_608);
    }
}
