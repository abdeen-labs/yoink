// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

//! Clip metadata (the JSON in each clip's `uuid` box), clip ids, file naming and the editor's
//! per-clip edit state (`docs/architecture.md` sections 10 and 14).

use std::fmt::Write as _;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::lenient::{self, lenient_struct};

/// Value of [`ClipMetadata::app`].
pub const APP_NAME: &str = "Yoink";
/// Gain at or below which a track is silent in the editor, dB.
pub const SILENCE_GAIN_DB: f64 = -60.0;
/// Highest editor gain, dB.
pub const MAX_GAIN_DB: f64 = 12.0;
/// Maximum length of a sanitized file-name component, in characters.
pub const MAX_FILE_COMPONENT_CHARS: usize = 80;

/// Role of an audio track. Tracks are always stored in the order Game, Comms, Mic.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackRole {
    /// Game audio.
    Game,
    /// Voice chat.
    Comms,
    /// Microphone.
    Mic,
}

impl TrackRole {
    /// All roles in track order.
    pub const ALL: [TrackRole; 3] = [TrackRole::Game, TrackRole::Comms, TrackRole::Mic];

    /// Zero-based audio track index.
    pub fn index(self) -> u32 {
        match self {
            TrackRole::Game => 0,
            TrackRole::Comms => 1,
            TrackRole::Mic => 2,
        }
    }

    /// Display name: `Game`, `Comms` or `Mic`.
    pub fn display_name(self) -> &'static str {
        match self {
            TrackRole::Game => "Game",
            TrackRole::Comms => "Comms",
            TrackRole::Mic => "Mic",
        }
    }
}

/// The game a clip was recorded from.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ClipGame {
    /// Display name.
    pub name: String,
    /// Executable name.
    pub exe: String,
}

/// Video stream description.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ClipVideo {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Frame rate.
    pub fps: u32,
    /// Target bitrate in kbps.
    pub bitrate_kbps: u32,
    /// Encoder friendly name.
    pub encoder: String,
    /// True if an HDR source was tonemapped to SDR.
    pub hdr_tonemapped: bool,
    /// True if the clip's time range includes a moment when the capture was let go because a
    /// game in exclusive fullscreen owned the display (the picture is frozen there;
    /// the sound is not). Written only when true, so older clips and readers see no change.
    #[serde(skip_serializing_if = "is_false")]
    pub picture_frozen: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// One audio track description.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipTrack {
    /// Zero-based audio track index.
    pub index: u32,
    /// Role.
    pub role: TrackRole,
    /// Track name.
    pub name: String,
}

impl ClipTrack {
    /// The standard description of a role's track.
    pub fn standard(role: TrackRole) -> ClipTrack {
        ClipTrack {
            index: role.index(),
            role,
            name: role.display_name().to_owned(),
        }
    }
}

/// The metadata JSON stored in every clip.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ClipMetadata {
    /// Always `Yoink`.
    pub app: String,
    /// Yoink version that wrote the clip.
    pub version: String,
    /// Clip id (uuid v4, see [`uuid_v4_from_bytes`]).
    pub clip_id: String,
    /// Creation time, see [`format_utc_iso`].
    pub created_utc: String,
    /// The game, or `None` for desktop clips.
    pub game: Option<ClipGame>,
    /// Seconds the user asked for.
    pub requested_seconds: u32,
    /// Video stream.
    pub video: ClipVideo,
    /// Audio tracks in file order.
    pub tracks: Vec<ClipTrack>,
}

impl Default for ClipMetadata {
    fn default() -> Self {
        ClipMetadata {
            app: APP_NAME.to_owned(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
            clip_id: String::new(),
            created_utc: String::new(),
            game: None,
            requested_seconds: 0,
            video: ClipVideo::default(),
            tracks: TrackRole::ALL
                .into_iter()
                .map(ClipTrack::standard)
                .collect(),
        }
    }
}

lenient_struct!(ClipGame { name, exe });
lenient_struct!(ClipVideo {
    width,
    height,
    fps,
    bitrate_kbps,
    encoder,
    hdr_tonemapped,
    picture_frozen
});
lenient_struct!(ClipMetadata {
    app, version, clip_id, created_utc, game, requested_seconds, video
} lists { tracks });

/// A calendar date and time (UTC or local, as the caller decides), obtained from Windows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DateTime {
    /// Year, such as 2026.
    pub year: u16,
    /// Month, 1..=12.
    pub month: u8,
    /// Day, 1..=31.
    pub day: u8,
    /// Hour, 0..=23.
    pub hour: u8,
    /// Minute, 0..=59.
    pub minute: u8,
    /// Second, 0..=59.
    pub second: u8,
}

/// Formats a UTC time as `2026-12-17T21:04:33Z`.
pub fn format_utc_iso(t: &DateTime) -> String {
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        t.year, t.month, t.day, t.hour, t.minute, t.second
    )
}

/// Turns 16 random bytes into a version 4 UUID string (lower case, `8-4-4-4-12`), setting the
/// version and variant bits.
pub fn uuid_v4_from_bytes(mut bytes: [u8; 16]) -> String {
    bytes[6] = (bytes[6] & 0x0F) | 0x40;
    bytes[8] = (bytes[8] & 0x3F) | 0x80;
    let mut s = String::with_capacity(36);
    for (i, b) in bytes.iter().enumerate() {
        if matches!(i, 4 | 6 | 8 | 10) {
            s.push('-');
        }
        let _ = write!(s, "{b:02x}");
    }
    s
}

const RESERVED_NAMES: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

fn is_reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end_matches(' ');
    RESERVED_NAMES.iter().any(|r| r.eq_ignore_ascii_case(stem))
}

/// Makes `name` safe as one Windows file or folder name: `< > : " / \ | ? *` and control
/// characters become spaces, runs of spaces collapse to one, the ends are trimmed, trailing
/// dots and spaces are removed, reserved device names (`CON`, `PRN`, `AUX`, `NUL`, `COM1`..`COM9`,
/// `LPT1`..`LPT9`, with or without an extension) get a `_` prefix, and the result is cut to 80
/// characters. An empty result becomes `Clip`.
pub fn sanitize_file_component(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut last_space = true; // drops leading spaces
    for c in name.chars() {
        let c = if c.is_control()
            || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
        {
            ' '
        } else {
            c
        };
        if c == ' ' {
            if !last_space {
                out.push(' ');
            }
            last_space = true;
        } else {
            out.push(c);
            last_space = false;
        }
    }
    let trimmed = out.trim().trim_end_matches(['.', ' ']);
    let mut result = String::with_capacity(trimmed.len() + 1);
    if is_reserved(trimmed) && !trimmed.is_empty() {
        result.push('_');
    }
    result.push_str(trimmed);
    if let Some((cut, _)) = result.char_indices().nth(MAX_FILE_COMPONENT_CHARS) {
        result.truncate(cut);
        let keep = result.trim_end_matches(['.', ' ']).len();
        result.truncate(keep);
    }
    if result.is_empty() {
        result.push_str("Clip");
    }
    result
}

/// Path of a new clip relative to the clips directory:
/// `<Game>\<Game> YYYY-MM-DD HH-MM-SS.mp4`, or `Desktop\Desktop YYYY-MM-DD HH-MM-SS.mp4` without a
/// game. `local` is local time. `collision` 0 (or 1) adds nothing; 2 and up add ` (2)`, ` (3)`
/// before the extension. The game name goes through [`sanitize_file_component`].
pub fn clip_relative_path(game_name: Option<&str>, local: &DateTime, collision: u32) -> PathBuf {
    let folder = match game_name {
        Some(g) => sanitize_file_component(g),
        None => "Desktop".to_owned(),
    };
    let mut file = format!(
        "{folder} {:04}-{:02}-{:02} {:02}-{:02}-{:02}",
        local.year, local.month, local.day, local.hour, local.minute, local.second
    );
    if collision >= 2 {
        let _ = write!(file, " ({collision})");
    }
    file.push_str(".mp4");
    let mut p = PathBuf::from(folder);
    p.push(file);
    p
}

/// Trim points in seconds from the start of the clip.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Trim {
    /// In point.
    pub in_s: f64,
    /// Out point (greater than `in_s`).
    pub out_s: f64,
}

/// The part of the picture that is kept, in pixels of the clip's video.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Crop {
    /// Left edge.
    pub x: u32,
    /// Top edge.
    pub y: u32,
    /// Width.
    pub width: u32,
    /// Height.
    pub height: u32,
}

/// Editor settings for one audio track.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TrackEdit {
    /// Which track.
    pub role: TrackRole,
    /// Gain in dB, -60..=12; at or below -60 the track is silent.
    pub gain_db: f64,
    /// Muted.
    pub muted: bool,
    /// Soloed.
    pub solo: bool,
}

impl TrackEdit {
    /// A track at 0 dB, not muted or soloed.
    pub fn neutral(role: TrackRole) -> TrackEdit {
        TrackEdit {
            role,
            gain_db: 0.0,
            muted: false,
            solo: false,
        }
    }

    /// True if the gain means silence (at or below [`SILENCE_GAIN_DB`]).
    pub fn is_silent_gain(&self) -> bool {
        self.gain_db <= SILENCE_GAIN_DB
    }
}

/// The editor state stored in `edits\<clip_id>.json`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EditState {
    /// Schema version; always 1.
    pub version: u32,
    /// The clip this state belongs to.
    pub clip_id: String,
    /// Trim, or `None` when untrimmed.
    pub trim: Option<Trim>,
    /// Crop, or `None` for the whole picture.
    pub crop: Option<Crop>,
    /// Per-track settings, Game, Comms, Mic.
    pub tracks: Vec<TrackEdit>,
}

impl Default for EditState {
    fn default() -> Self {
        EditState::default_for("")
    }
}

lenient_struct!(Trim { in_s, out_s });
lenient_struct!(Crop {
    x,
    y,
    width,
    height
});

impl<'de> Deserialize<'de> for TrackEdit {
    /// Lenient except for `role`, which must be present and known.
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let mut map = lenient::object(d)?;
        let role = map
            .remove("role")
            .and_then(|v| TrackRole::deserialize(v).ok())
            .ok_or_else(|| serde::de::Error::custom("track without a known role"))?;
        let mut t = TrackEdit::neutral(role);
        lenient::take(&mut map, "gain_db", &mut t.gain_db);
        lenient::take(&mut map, "muted", &mut t.muted);
        lenient::take(&mut map, "solo", &mut t.solo);
        Ok(t)
    }
}

lenient_struct!(EditState { version, clip_id, trim, crop } lists { tracks });

impl EditState {
    /// The untouched state of a clip: no trim, no crop, three tracks at 0 dB.
    pub fn default_for(clip_id: &str) -> EditState {
        EditState {
            version: 1,
            clip_id: clip_id.to_owned(),
            trim: None,
            crop: None,
            tracks: TrackRole::ALL.into_iter().map(TrackEdit::neutral).collect(),
        }
    }

    /// Returns a copy with `version` 1, exactly the tracks Game, Comms, Mic in that order (the
    /// first entry for each role is kept, missing ones are added at 0 dB), gains clamped to
    /// -60..=12 (NaN becomes 0), and a trim with negative or non-finite times or
    /// `out_s <= in_s` and a crop without an area dropped.
    pub fn sanitized(mut self) -> EditState {
        self.version = 1;
        self.trim = self.trim.filter(|t| {
            t.in_s.is_finite() && t.out_s.is_finite() && t.in_s >= 0.0 && t.out_s > t.in_s
        });
        self.crop = self.crop.filter(|c| c.width > 0 && c.height > 0);
        let old = std::mem::take(&mut self.tracks);
        self.tracks = TrackRole::ALL
            .into_iter()
            .map(|role| {
                let mut t = old
                    .iter()
                    .find(|t| t.role == role)
                    .cloned()
                    .unwrap_or_else(|| TrackEdit::neutral(role));
                t.gain_db = if t.gain_db.is_nan() {
                    0.0
                } else {
                    t.gain_db.clamp(SILENCE_GAIN_DB, MAX_GAIN_DB)
                };
                t
            })
            .collect();
        self
    }

    /// The settings of one track, if present.
    pub fn track(&self, role: TrackRole) -> Option<&TrackEdit> {
        self.tracks.iter().find(|t| t.role == role)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn meta_json() -> Value {
        json!({
            "app": "Yoink", "version": "0.1.0", "clip_id": "4b0c7f2e-1d3a-4c5b-9e8f-0a1b2c3d4e5f",
            "created_utc": "2026-12-17T21:04:33Z",
            "game": { "name": "Counter-Strike 2", "exe": "cs2.exe" },
            "requested_seconds": 30,
            "video": { "width": 1920, "height": 1080, "fps": 60, "bitrate_kbps": 20000,
                       "encoder": "NVIDIA H.264 Encoder MFT", "hdr_tonemapped": false },
            "tracks": [ { "index": 0, "role": "game", "name": "Game" },
                        { "index": 1, "role": "comms", "name": "Comms" },
                        { "index": 2, "role": "mic", "name": "Mic" } ]
        })
    }

    #[test]
    fn metadata_round_trip() {
        let m: ClipMetadata = serde_json::from_value(meta_json()).unwrap();
        assert_eq!(serde_json::to_value(&m).unwrap(), meta_json());
        assert_eq!(m.game.as_ref().unwrap().exe, "cs2.exe");
        assert_eq!(m.tracks, ClipMetadata::default().tracks);
        let text = serde_json::to_string(&m).unwrap();
        assert_eq!(serde_json::from_str::<ClipMetadata>(&text).unwrap(), m);
    }

    #[test]
    fn picture_frozen_is_written_only_when_true() {
        let m: ClipMetadata = serde_json::from_value(meta_json()).unwrap();
        assert!(!m.video.picture_frozen, "older clips read as not frozen");
        let mut v = meta_json();
        v["video"]["picture_frozen"] = json!(true);
        let m: ClipMetadata = serde_json::from_value(v.clone()).unwrap();
        assert!(m.video.picture_frozen);
        assert_eq!(serde_json::to_value(&m).unwrap(), v);
    }

    #[test]
    fn metadata_null_game_and_lenience() {
        let mut v = meta_json();
        v["game"] = Value::Null;
        let m: ClipMetadata = serde_json::from_value(v.clone()).unwrap();
        assert_eq!(m.game, None);
        assert_eq!(serde_json::to_value(&m).unwrap(), v);

        let m: ClipMetadata = serde_json::from_value(json!({
            "clip_id": "x", "game": { "name": "G" }, "video": { "fps": "sixty", "width": 1280 },
            "extra": [1, 2]
        }))
        .unwrap();
        assert_eq!(m.clip_id, "x");
        assert_eq!(m.app, "Yoink");
        assert_eq!(
            m.game.unwrap(),
            ClipGame {
                name: "G".into(),
                exe: String::new()
            }
        );
        assert_eq!(m.video.fps, 0);
        assert_eq!(m.video.width, 1280);
        assert_eq!(m.tracks.len(), 3);
        assert_eq!(m.version, env!("CARGO_PKG_VERSION"));
        assert!(serde_json::from_str::<ClipMetadata>("\"x\"").is_err());
    }

    #[test]
    fn utc_iso() {
        let t = DateTime {
            year: 2026,
            month: 12,
            day: 17,
            hour: 21,
            minute: 4,
            second: 33,
        };
        assert_eq!(format_utc_iso(&t), "2026-12-17T21:04:33Z");
        let t = DateTime {
            year: 999,
            month: 1,
            day: 2,
            hour: 3,
            minute: 0,
            second: 9,
        };
        assert_eq!(format_utc_iso(&t), "0999-01-02T03:00:09Z");
    }

    #[test]
    fn uuid_bits() {
        assert_eq!(
            uuid_v4_from_bytes([0; 16]),
            "00000000-0000-4000-8000-000000000000"
        );
        assert_eq!(
            uuid_v4_from_bytes([0xFF; 16]),
            "ffffffff-ffff-4fff-bfff-ffffffffffff"
        );
        let bytes: [u8; 16] = core::array::from_fn(|i| (i as u8) * 17);
        let u = uuid_v4_from_bytes(bytes);
        assert_eq!(u, "00112233-4455-4677-8899-aabbccddeeff");
        assert_eq!(u.len(), 36);
    }

    #[test]
    fn file_component_rules() {
        assert_eq!(
            sanitize_file_component("Counter-Strike 2"),
            "Counter-Strike 2"
        );
        assert_eq!(
            sanitize_file_component(r#"a<b>c:d"e/f\g|h?i*j"#),
            "a b c d e f g h i j"
        );
        assert_eq!(
            sanitize_file_component("tab\there\u{7}bell\nnl"),
            "tab here bell nl"
        );
        assert_eq!(sanitize_file_component("  many    spaces  "), "many spaces");
        assert_eq!(sanitize_file_component("Game..."), "Game");
        assert_eq!(sanitize_file_component("Game. . ."), "Game");
        assert_eq!(sanitize_file_component("CON"), "_CON");
        assert_eq!(sanitize_file_component("con"), "_con");
        assert_eq!(sanitize_file_component("Nul.txt"), "_Nul.txt");
        assert_eq!(sanitize_file_component("com1"), "_com1");
        assert_eq!(sanitize_file_component("LPT9.tar.gz"), "_LPT9.tar.gz");
        assert_eq!(sanitize_file_component("COM10"), "COM10");
        assert_eq!(sanitize_file_component("CONSOLE"), "CONSOLE");
        assert_eq!(sanitize_file_component("AUX."), "_AUX");
        // Unicode is kept, and the length limit counts characters.
        assert_eq!(sanitize_file_component("原神"), "原神");
        assert_eq!(
            sanitize_file_component("Pokémon: Legends"),
            "Pokémon Legends"
        );
        let long = "é".repeat(100);
        assert_eq!(sanitize_file_component(&long), "é".repeat(80));
        let long = format!("{} tail", "a".repeat(79));
        assert_eq!(sanitize_file_component(&long), "a".repeat(79));
        // Nothing left.
        assert_eq!(sanitize_file_component(r#"<>:"/\|?*"#), "Clip");
        assert_eq!(sanitize_file_component(""), "Clip");
        assert_eq!(sanitize_file_component(" . . "), "Clip");
    }

    #[test]
    fn relative_paths() {
        let t = DateTime {
            year: 2026,
            month: 12,
            day: 17,
            hour: 21,
            minute: 4,
            second: 33,
        };
        assert_eq!(
            clip_relative_path(Some("Counter-Strike 2"), &t, 0),
            PathBuf::from(r"Counter-Strike 2\Counter-Strike 2 2026-12-17 21-04-33.mp4")
        );
        assert_eq!(
            clip_relative_path(None, &t, 0),
            PathBuf::from(r"Desktop\Desktop 2026-12-17 21-04-33.mp4")
        );
        assert_eq!(
            clip_relative_path(None, &t, 2),
            PathBuf::from(r"Desktop\Desktop 2026-12-17 21-04-33 (2).mp4")
        );
        assert_eq!(
            clip_relative_path(Some("A: B?"), &t, 13),
            PathBuf::from(r"A B\A B 2026-12-17 21-04-33 (13).mp4")
        );
        assert_eq!(
            clip_relative_path(Some("A"), &t, 1),
            clip_relative_path(Some("A"), &t, 0)
        );
    }

    #[test]
    fn edit_state_round_trip() {
        let v = json!({ "version": 1, "clip_id": "abc", "trim": { "in_s": 2.5, "out_s": 21.0 },
            "crop": { "x": 656, "y": 0, "width": 608, "height": 1080 },
            "tracks": [ { "role": "game", "gain_db": 0.0, "muted": false, "solo": false },
                        { "role": "comms", "gain_db": -6.0, "muted": false, "solo": false },
                        { "role": "mic", "gain_db": 3.0, "muted": true, "solo": false } ] });
        let e: EditState = serde_json::from_value(v.clone()).unwrap();
        assert_eq!(serde_json::to_value(&e).unwrap(), v);
        assert_eq!(e.clone().sanitized(), e);
        assert_eq!(e.track(TrackRole::Mic).unwrap().gain_db, 3.0);

        let d = EditState::default_for("abc");
        assert_eq!(
            serde_json::to_value(&d).unwrap(),
            json!({ "version": 1, "clip_id": "abc", "trim": null, "crop": null,
                "tracks": [ { "role": "game", "gain_db": 0.0, "muted": false, "solo": false },
                            { "role": "comms", "gain_db": 0.0, "muted": false, "solo": false },
                            { "role": "mic", "gain_db": 0.0, "muted": false, "solo": false } ] })
        );
        let e: EditState = serde_json::from_value(json!({ "clip_id": "abc" })).unwrap();
        assert_eq!(e, d);
    }

    #[test]
    fn edit_state_sanitized() {
        let e: EditState = serde_json::from_value(json!({
            "version": 3, "clip_id": "c", "trim": { "in_s": 5.0, "out_s": 5.0 },
            "crop": { "x": 10, "y": 10, "width": 0, "height": 400 },
            "tracks": [
                { "role": "mic", "gain_db": 40.0, "muted": true },
                { "role": "weird", "gain_db": 1.0 },
                { "gain_db": 1.0 },
                "garbage",
                { "role": "game", "gain_db": -90.0, "solo": "yes" },
                { "role": "game", "gain_db": 5.0 }
            ]
        }))
        .unwrap();
        assert_eq!(e.tracks.len(), 3);
        let s = e.sanitized();
        assert_eq!(s.version, 1);
        assert_eq!(s.trim, None);
        assert_eq!(s.crop, None);
        let roles: Vec<_> = s.tracks.iter().map(|t| t.role).collect();
        assert_eq!(roles, TrackRole::ALL);
        assert_eq!(s.tracks[0].gain_db, -60.0);
        assert!(s.tracks[0].is_silent_gain());
        assert!(!s.tracks[0].solo);
        assert_eq!(s.tracks[1], TrackEdit::neutral(TrackRole::Comms));
        assert_eq!(s.tracks[2].gain_db, 12.0);
        assert!(s.tracks[2].muted);

        let mut e = EditState::default_for("x");
        e.tracks[1].gain_db = f64::NAN;
        e.trim = Some(Trim {
            in_s: -1.0,
            out_s: 3.0,
        });
        let s = e.sanitized();
        assert_eq!(s.tracks[1].gain_db, 0.0);
        assert_eq!(s.trim, None);
        let mut e = EditState::default_for("x");
        e.trim = Some(Trim {
            in_s: 4.0,
            out_s: 2.0,
        });
        assert_eq!(e.sanitized().trim, None);
        let mut e = EditState::default_for("x");
        e.trim = Some(Trim {
            in_s: 0.0,
            out_s: f64::INFINITY,
        });
        assert_eq!(e.sanitized().trim, None);
        let mut e = EditState::default_for("x");
        e.trim = Some(Trim {
            in_s: 0.0,
            out_s: 0.5,
        });
        assert_eq!(e.clone().sanitized().trim, e.trim);
        e.tracks.clear();
        assert_eq!(e.sanitized().tracks.len(), 3);
    }
}
