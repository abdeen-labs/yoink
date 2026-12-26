// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

//! Recorder status, statistics, meters and save notifications sent over IPC
//! (`docs/architecture.md` section 12).
//!
//! All types read missing fields as their defaults so a newer daemon can add fields.

use serde::{Deserialize, Serialize};

use crate::ipc::IpcError;
use crate::settings::HotkeyMode;

/// Warning strings that may appear in [`RecorderStatus::warnings`].
pub mod warning {
    /// The hotkey could not be registered (another program holds it).
    pub const HOTKEY_UNREGISTERED: &str = "hotkey_unregistered";
    /// The game runs elevated; the hotkey and audio routing may not reach it.
    pub const GAME_ELEVATED: &str = "game_elevated";
    /// Another program (a game in exclusive fullscreen) owns the recorded display: the capture
    /// is released and the recorder records sound only (state stays `buffering`). Present
    /// exactly while the fullscreen guard holds the capture released.
    pub const PICTURE_HIDDEN: &str = "picture_hidden";
}

/// Peak level that means silence, in dBFS.
pub const SILENCE_DBFS: f64 = -120.0;

/// Pipeline state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecorderState {
    /// The pipeline is being built.
    #[default]
    Starting,
    /// Recording into the replay buffer.
    Buffering,
    /// Paused; see [`RecorderStatus::paused_reason`].
    Paused,
    /// Capture mode "games only" and no game is running.
    Waiting,
    /// Failed; see [`RecorderStatus::error`].
    Error,
}

/// Why the buffer is paused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PausedReason {
    /// Paused from the tray or the UI.
    User,
    /// The session is locked.
    Locked,
    /// The machine is going to sleep.
    Sleep,
}

/// The detected game.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GameInfo {
    /// Display name, such as `Counter-Strike 2`.
    pub name: String,
    /// Executable name, such as `cs2.exe`.
    pub exe: String,
    /// Process id.
    pub pid: u32,
}

/// The running video pipeline.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VideoStatus {
    /// Encoded width.
    pub width: u32,
    /// Encoded height.
    pub height: u32,
    /// Frame rate.
    pub fps: u32,
    /// Target bitrate in kbps.
    pub bitrate_kbps: u32,
    /// Encoder friendly name.
    pub encoder: String,
    /// True when the captured display is HDR.
    pub source_hdr: bool,
}

/// Replay buffer fill.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BufferStatus {
    /// Configured length in seconds.
    pub seconds: u32,
    /// Seconds currently held.
    pub seconds_filled: f64,
    /// Bytes currently held.
    pub bytes: u64,
    /// Hard limit in bytes.
    pub max_bytes: u64,
}

/// One audio track.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TrackStatus {
    /// The track is enabled in settings.
    pub enabled: bool,
    /// Number of feeds (sessions or devices) currently mixed into it.
    pub feeds: u32,
    /// Human-readable description of what is captured.
    pub description: String,
}

/// The three audio tracks.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioStatus {
    /// Game track.
    pub game: TrackStatus,
    /// Comms track.
    pub comms: TrackStatus,
    /// Mic track.
    pub mic: TrackStatus,
}

/// Hotkey registration state.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HotkeyStatus {
    /// Canonical combination, such as `Alt+F8`.
    pub combo: String,
    /// Whether the hotkey is active.
    pub registered: bool,
    /// Detection mode.
    pub mode: HotkeyMode,
}

/// Result of `status.get` and the `status` event.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecorderStatus {
    /// Pipeline state.
    pub state: RecorderState,
    /// Set in state `error`.
    pub error: Option<IpcError>,
    /// Set in state `paused`.
    pub paused_reason: Option<PausedReason>,
    /// Warning identifiers, see [`warning`].
    pub warnings: Vec<String>,
    /// The detected game, if any.
    pub game: Option<GameInfo>,
    /// The video pipeline, once it exists.
    pub video: Option<VideoStatus>,
    /// Buffer fill.
    pub buffer: BufferStatus,
    /// Audio tracks.
    pub audio: AudioStatus,
    /// Hotkey.
    pub hotkey: HotkeyStatus,
    /// The hotkey that opens the clips folder, when one is set (always in `register` mode).
    pub folder_hotkey: Option<HotkeyStatus>,
    /// Effective clips directory.
    pub clips_dir: String,
}

/// Result of `stats.get` and the `stats` event (1 Hz).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Stats {
    /// CPU use of the daemon as a percentage of one core.
    pub cpu_core_percent: f64,
    /// CPU use of the daemon as a percentage of the whole machine.
    pub cpu_total_percent: f64,
    /// Working set in bytes.
    pub working_set_bytes: u64,
    /// Private bytes.
    pub private_bytes: u64,
    /// Bytes held by the replay ring.
    pub ring_bytes: u64,
    /// GPU video-encode engine use by the daemon, percent.
    pub gpu_encode_percent: f64,
    /// GPU 3D engine use by the daemon, percent.
    pub gpu_3d_percent: f64,
    /// Frames encoded in the last second.
    pub fps_encoded: u32,
    /// Frames repeated (no new capture) since start.
    pub frames_repeated: u64,
    /// Frames dropped since start.
    pub frames_dropped: u64,
    /// Mean encode time over the last second, ms.
    pub encode_ms_avg: f64,
    /// Maximum encode time over the last second, ms.
    pub encode_ms_max: f64,
    /// Audio gaps filled with silence since start.
    pub audio_gaps: u64,
    /// Audio packets that arrived too late since start.
    pub audio_late: u64,
    /// Seconds since the daemon started.
    pub uptime_s: u64,
}

/// The `meters` event (10 Hz): peak level per track, left and right, in dBFS.
/// [`SILENCE_DBFS`] (-120) means silence.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Meters {
    /// Game track `[left, right]`.
    pub game: [f64; 2],
    /// Comms track `[left, right]`.
    pub comms: [f64; 2],
    /// Mic track `[left, right]`.
    pub mic: [f64; 2],
}

impl Default for Meters {
    fn default() -> Self {
        let s = [SILENCE_DBFS; 2];
        Meters {
            game: s,
            comms: s,
            mic: s,
        }
    }
}

/// Result of `clip.save` and the `clip.saved` event.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClipSaved {
    /// Full path of the new clip.
    pub path: String,
    /// The clip's id (uuid v4).
    pub clip_id: String,
    /// Duration in seconds.
    pub duration_s: f64,
    /// File size in bytes.
    pub bytes: u64,
    /// Game name, or `None` for desktop clips.
    pub game: Option<String>,
    /// Creation time, `YYYY-MM-DDTHH:MM:SSZ`.
    pub created_utc: String,
    /// Time taken to write the file, ms.
    pub save_ms: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc::ErrorCode;
    use serde::de::DeserializeOwned;
    use serde_json::{Value, json};

    fn round_trip<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(v: Value) -> T {
        let t: T = serde_json::from_value(v.clone()).unwrap();
        assert_eq!(serde_json::to_value(&t).unwrap(), v);
        let text = serde_json::to_string(&t).unwrap();
        assert_eq!(serde_json::from_str::<T>(&text).unwrap(), t);
        t
    }

    #[test]
    fn recorder_status_example() {
        let s: RecorderStatus = round_trip(json!({
            "state": "buffering",
            "error": null,
            "paused_reason": null,
            "warnings": [],
            "game": { "name": "Counter-Strike 2", "exe": "cs2.exe", "pid": 1234 },
            "video": { "width": 1920, "height": 1080, "fps": 60, "bitrate_kbps": 20000,
                       "encoder": "NVIDIA H.264 Encoder MFT", "source_hdr": false },
            "buffer": { "seconds": 30, "seconds_filled": 30.0, "bytes": 71234567,
                        "max_bytes": 131072000 },
            "audio": { "game":  { "enabled": true, "feeds": 1, "description": "Counter-Strike 2" },
                       "comms": { "enabled": true, "feeds": 1, "description": "Discord" },
                       "mic":   { "enabled": true, "feeds": 1,
                                  "description": "Microphone (USB Audio)" } },
            "hotkey": { "combo": "Alt+F8", "registered": true, "mode": "register" },
            "folder_hotkey": { "combo": "Ctrl+Alt+O", "registered": false, "mode": "register" },
            "clips_dir": "C:\\Users\\me\\Videos\\Yoink"
        }));
        assert_eq!(s.state, RecorderState::Buffering);
        assert_eq!(s.game.unwrap().pid, 1234);
    }

    #[test]
    fn recorder_status_error_and_paused() {
        let s: RecorderStatus = round_trip(json!({
            "state": "error",
            "error": { "code": "no_encoder", "message": "No hardware H.264 encoder." },
            "paused_reason": "locked",
            "warnings": ["hotkey_unregistered", "game_elevated"],
            "game": null,
            "video": null,
            "buffer": { "seconds": 30, "seconds_filled": 0.0, "bytes": 0, "max_bytes": 0 },
            "audio": { "game":  { "enabled": false, "feeds": 0, "description": "" },
                       "comms": { "enabled": false, "feeds": 0, "description": "" },
                       "mic":   { "enabled": false, "feeds": 0, "description": "" } },
            "hotkey": { "combo": "Alt+F8", "registered": false, "mode": "hook" },
            "folder_hotkey": null,
            "clips_dir": ""
        }));
        assert_eq!(s.error.unwrap().code, ErrorCode::NoEncoder);
        assert_eq!(s.paused_reason, Some(PausedReason::Locked));
        assert_eq!(s.warnings[0], warning::HOTKEY_UNREGISTERED);
        assert_eq!(s.warnings[1], warning::GAME_ELEVATED);
        // Defaults parse from an empty object.
        assert_eq!(
            serde_json::from_value::<RecorderStatus>(json!({})).unwrap(),
            RecorderStatus::default()
        );
    }

    #[test]
    fn stats_example() {
        let s: Stats = round_trip(json!({
            "cpu_core_percent": 1.9, "cpu_total_percent": 0.12, "working_set_bytes": 104857600,
            "private_bytes": 157286400, "ring_bytes": 71234567,
            "gpu_encode_percent": 6.0, "gpu_3d_percent": 0.4,
            "fps_encoded": 60, "frames_repeated": 12, "frames_dropped": 0,
            "encode_ms_avg": 1.4, "encode_ms_max": 3.1,
            "audio_gaps": 0, "audio_late": 0, "uptime_s": 3600
        }));
        assert_eq!(s.uptime_s, 3600);
    }

    #[test]
    fn meters_example() {
        let m: Meters = round_trip(json!({
            "game": [-18.2, -17.9], "comms": [-60.0, -60.0], "mic": [-32.5, -32.5]
        }));
        assert_eq!(m.game, [-18.2, -17.9]);
        assert_eq!(Meters::default().mic, [-120.0, -120.0]);
    }

    #[test]
    fn clip_saved_example() {
        let c: ClipSaved = round_trip(json!({
            "path": "C:\\...\\Counter-Strike 2 2026-12-17 21-04-33.mp4", "clip_id": "...",
            "duration_s": 30.6, "bytes": 76543210, "game": "Counter-Strike 2",
            "created_utc": "2026-12-17T21:04:33Z", "save_ms": 180
        }));
        assert_eq!(c.game.as_deref(), Some("Counter-Strike 2"));
        let c: ClipSaved = round_trip(json!({
            "path": "x.mp4", "clip_id": "id", "duration_s": 5.0, "bytes": 1, "game": null,
            "created_utc": "2026-12-17T21:04:33Z", "save_ms": 0
        }));
        assert_eq!(c.game, None);
    }
}
