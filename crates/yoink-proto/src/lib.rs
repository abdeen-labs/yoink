// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Pure Rust protocol types shared by the Yoink daemon and UI: settings schema, IPC messages,
//! status and stats types, hotkey parsing, profile and path resolution, and clip metadata.
//!
//! No Windows API calls; the only I/O is loading and saving the settings file
//! ([`settings::store`]).

mod lenient;

pub mod clip;
pub mod hotkey;
pub mod ipc;
pub mod paths;
pub mod settings;
pub mod status;

pub use clip::{
    ClipGame, ClipMetadata, ClipTrack, ClipVideo, DateTime, EditState, TrackEdit, TrackRole, Trim,
    clip_relative_path, format_utc_iso, sanitize_file_component, uuid_v4_from_bytes,
};
pub use hotkey::{Hotkey, HotkeyError, Modifiers};
pub use ipc::{
    ErrorCode, Event, FrameError, IpcError, LineDecoder, MAX_MESSAGE_BYTES, PROTOCOL_VERSION,
    Request, RequestError, Response, ServerMessage, Topic, encode_event, encode_line,
    encode_request, encode_response_err, encode_response_ok,
};
pub use paths::{
    DEFAULT_PROFILE_DEBUG, DEFAULT_PROFILE_RELEASE, Paths, PathsError, daemon_mutex_name,
    pipe_name, ui_mutex_name,
};
pub use settings::store::{LoadOutcome, LoadResult};
pub use settings::{
    AudioSettings, CaptureMode, CaptureSettings, CaptureWhen, CommsAudioSource, CommsSettings,
    EncoderChoice, EncoderPreset, ExportSettings, GameAudioSettings, GameAudioSource,
    GamesSettings, GeneralSettings, GpuPriority, HotkeyMode, MicSettings, PerformanceSettings,
    RateControl, ReplaySettings, Resolution, SaveSoundKind, Settings, VideoSettings,
};
pub use status::{
    AudioStatus, BufferStatus, ClipSaved, GameInfo, HotkeyStatus, Meters, PausedReason,
    RecorderState, RecorderStatus, Stats, TrackStatus, VideoStatus,
};
