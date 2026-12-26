// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

//! `RecorderStatus` (architecture 12): one builder used by `status.get`, the `status` event and
//! the results of `buffer.set_paused` and `recorder.restart`, and the comparison that decides
//! whether a `status` event is due.

use yoink_audio::TrackStats;
use yoink_media::TRACK_COUNT;
use yoink_proto::settings::Settings;
use yoink_proto::status::{
    AudioStatus, BufferStatus, GameInfo, HotkeyStatus, PausedReason, RecorderState, RecorderStatus,
    TrackStatus, VideoStatus, warning,
};

use crate::config;
use crate::error::PipelineError;
use crate::pipeline::{Pipeline, PipelineInfo};

/// Everything the status is built from.
pub struct StatusInputs<'a> {
    /// Supervisor state.
    pub state: RecorderState,
    /// The last pipeline error (kept while restarting).
    pub error: Option<&'a PipelineError>,
    /// Set in state `paused`.
    pub paused_reason: Option<PausedReason>,
    /// Video and buffer of the running pipeline (see [`pipeline_facts`]).
    pub pipeline: Option<(VideoStatus, BufferStatus)>,
    /// The latest audio track stats of the running pipeline.
    pub tracks: Option<&'a [TrackStats; TRACK_COUNT]>,
    /// Settings in effect.
    pub settings: &'a Settings,
    /// Hotkey registration.
    pub hotkey: HotkeyStatus,
    /// Registration of the hotkey that opens the clips folder, when one is set.
    pub folder_hotkey: Option<HotkeyStatus>,
    /// The hotkey should be registered and is not (not suspended).
    pub hotkey_failed: bool,
    /// The current game runs elevated (`game_elevated`; set by game detection).
    pub game_elevated: bool,
    /// The fullscreen guard has released the capture (`picture_hidden`; set by the video
    /// thread).
    pub picture_hidden: bool,
    /// The resolved clips folder.
    pub clips_dir: String,
    /// The current game (none until game detection exists).
    pub game: Option<GameInfo>,
}

/// Video and buffer facts of a running pipeline: a few atomic and mutex-protected reads.
pub fn pipeline_facts(p: &Pipeline) -> (VideoStatus, BufferStatus) {
    let info = p.info();
    let rs = p.ring().stats();
    let hdr_now = p.video().hdr.load(std::sync::atomic::Ordering::Acquire);
    (
        video_status(info, hdr_now),
        BufferStatus {
            seconds: info.seconds,
            seconds_filled: rs.seconds_filled as f64,
            bytes: rs.bytes,
            max_bytes: rs.max_bytes,
        },
    )
}

/// The video part of the status: the run's facts, and the captured display's HDR state as it
/// is now (`hdr_now`, kept current by the video thread), not as it was at start. Pure.
pub fn video_status(info: &PipelineInfo, hdr_now: bool) -> VideoStatus {
    VideoStatus {
        width: info.width,
        height: info.height,
        fps: info.fps,
        bitrate_kbps: info.bitrate_kbps,
        encoder: info.encoder.clone(),
        source_hdr: hdr_now,
    }
}

fn track(enabled: bool, t: Option<&TrackStats>) -> TrackStatus {
    TrackStatus {
        enabled,
        feeds: t.map_or(0, |t| t.feeds),
        description: t.map(|t| t.description.clone()).unwrap_or_default(),
    }
}

/// The status.
pub fn build(i: &StatusInputs) -> RecorderStatus {
    let s = i.settings;
    let (video, buffer) = match &i.pipeline {
        Some((v, b)) => (Some(v.clone()), b.clone()),
        None => (
            None,
            BufferStatus {
                seconds: s.replay.seconds,
                seconds_filled: 0.0,
                bytes: 0,
                max_bytes: config::ring_max_bytes(s),
            },
        ),
    };
    let t = |k: usize| i.tracks.map(|ts| &ts[k]);
    let mut warnings = Vec::new();
    if i.hotkey_failed {
        warnings.push(warning::HOTKEY_UNREGISTERED.to_owned());
    }
    if i.game_elevated {
        warnings.push(warning::GAME_ELEVATED.to_owned());
    }
    if i.picture_hidden && i.state == RecorderState::Buffering {
        warnings.push(warning::PICTURE_HIDDEN.to_owned());
    }
    RecorderStatus {
        state: i.state,
        error: i.error.map(PipelineError::to_ipc),
        paused_reason: if i.state == RecorderState::Paused {
            i.paused_reason
        } else {
            None
        },
        warnings,
        game: i.game.clone(),
        video,
        buffer,
        audio: AudioStatus {
            game: track(s.audio.game.enabled, t(0)),
            comms: track(s.audio.comms.enabled, t(1)),
            mic: track(s.audio.mic.enabled, t(2)),
        },
        hotkey: i.hotkey.clone(),
        folder_hotkey: i.folder_hotkey.clone(),
        clips_dir: i.clips_dir.clone(),
    }
}

/// The part of a status that decides whether an event is due: `buffer.seconds_filled` rounded
/// down to whole seconds and `buffer.bytes` left out, so a filling buffer does not produce an
/// event per tick (live bytes are in `stats.ring_bytes`).
pub fn change_key(s: &RecorderStatus) -> RecorderStatus {
    let mut k = s.clone();
    k.buffer.seconds_filled = k.buffer.seconds_filled.floor();
    k.buffer.bytes = 0;
    k
}

#[cfg(test)]
mod tests {
    use super::*;
    use yoink_proto::ipc::ErrorCode;
    use yoink_proto::settings::HotkeyMode;

    fn inputs(s: &Settings) -> StatusInputs<'_> {
        StatusInputs {
            state: RecorderState::Buffering,
            error: None,
            paused_reason: None,
            pipeline: None,
            tracks: None,
            settings: s,
            hotkey: HotkeyStatus {
                combo: "Alt+S".into(),
                registered: true,
                mode: HotkeyMode::Register,
            },
            folder_hotkey: None,
            hotkey_failed: false,
            game_elevated: false,
            picture_hidden: false,
            clips_dir: r"C:\clips".into(),
            game: None,
        }
    }

    fn ts(desc: &str, feeds: u32) -> TrackStats {
        TrackStats {
            feeds,
            description: desc.into(),
            gaps: 0,
            overlaps: 0,
            late: 0,
            resample_active: false,
            peak_dbfs: [-120.0; 2],
            untrusted_stamps: 0,
        }
    }

    #[test]
    fn without_a_pipeline() {
        let s = Settings::default();
        let mut i = inputs(&s);
        i.state = RecorderState::Paused;
        i.paused_reason = Some(PausedReason::User);
        let st = build(&i);
        assert_eq!(st.state, RecorderState::Paused);
        assert_eq!(st.paused_reason, Some(PausedReason::User));
        assert_eq!(st.video, None);
        assert_eq!(st.buffer.seconds, 30);
        assert_eq!(st.buffer.max_bytes, config::ring_max_bytes(&s));
        assert!(st.audio.mic.enabled && st.audio.mic.feeds == 0);
        assert!(st.warnings.is_empty());
        assert_eq!(st.clips_dir, r"C:\clips");
        // paused_reason only in state paused.
        i.state = RecorderState::Starting;
        assert_eq!(build(&i).paused_reason, None);
        // Lock and sleep travel as they are.
        i.state = RecorderState::Paused;
        for r in [PausedReason::Locked, PausedReason::Sleep] {
            i.paused_reason = Some(r);
            let st = build(&i);
            assert_eq!(st.paused_reason, Some(r));
            assert_eq!(st.video, None);
            assert_eq!(st.buffer.seconds_filled, 0.0);
        }
    }

    #[test]
    fn with_pipeline_error_and_warning() {
        let mut s = Settings::default();
        s.audio.comms.enabled = false;
        let tracks = [
            ts("All apps except Comms (2)", 2),
            ts("Not running", 0),
            ts("Mic", 1),
        ];
        let err = PipelineError::new(crate::error::codes::NO_KEYFRAMES, "x");
        let mut i = inputs(&s);
        i.tracks = Some(&tracks);
        i.error = Some(&err);
        i.hotkey_failed = true;
        i.game_elevated = true;
        i.pipeline = Some((
            VideoStatus {
                width: 1920,
                height: 1080,
                fps: 60,
                bitrate_kbps: 20_000,
                encoder: "E".into(),
                source_hdr: false,
            },
            BufferStatus {
                seconds: 30,
                seconds_filled: 12.5,
                bytes: 1000,
                max_bytes: 2000,
            },
        ));
        let st = build(&i);
        assert_eq!(st.video.as_ref().unwrap().width, 1920);
        assert_eq!(st.buffer.seconds_filled, 12.5);
        assert_eq!(st.audio.game.feeds, 2);
        assert_eq!(st.audio.game.description, "All apps except Comms (2)");
        assert!(!st.audio.comms.enabled);
        assert_eq!(st.error.unwrap().code, ErrorCode::NoKeyframes);
        assert_eq!(
            st.warnings,
            [warning::HOTKEY_UNREGISTERED, warning::GAME_ELEVATED]
        );
    }

    #[test]
    fn picture_hidden_only_while_recording() {
        let s = Settings::default();
        let mut i = inputs(&s);
        i.picture_hidden = true;
        let st = build(&i);
        // Still recording: sound and the replay go on.
        assert_eq!(st.state, RecorderState::Buffering);
        assert_eq!(st.warnings, [warning::PICTURE_HIDDEN]);
        i.picture_hidden = false;
        assert!(build(&i).warnings.is_empty());
        // A leftover flag outside recording is not reported.
        i.picture_hidden = true;
        i.state = RecorderState::Paused;
        assert!(build(&i).warnings.is_empty());
    }

    #[test]
    fn device_mode_descriptions() {
        // A track in device mode reports the output's name with one feed, or "Output not
        // connected" with none (D-50); the router writes the text, the status carries it.
        let mut s = Settings::default();
        s.audio.game.source = yoink_proto::settings::GameAudioSource::Device;
        s.audio.comms.source = yoink_proto::settings::CommsAudioSource::Device;
        let tracks = [
            ts("Game (Elgato Virtual Audio)", 1),
            ts(yoink_audio::router::OUTPUT_NOT_CONNECTED, 0),
            ts("Mic", 1),
        ];
        let mut i = inputs(&s);
        i.tracks = Some(&tracks);
        let st = build(&i);
        assert_eq!(
            (
                st.audio.game.enabled,
                st.audio.game.feeds,
                st.audio.game.description.as_str()
            ),
            (true, 1, "Game (Elgato Virtual Audio)")
        );
        assert_eq!(
            (st.audio.comms.feeds, st.audio.comms.description.as_str()),
            (0, "Output not connected")
        );
        let v = serde_json::to_value(&st.audio.comms).unwrap();
        assert_eq!(
            v,
            serde_json::json!({"enabled": true, "feeds": 0, "description": "Output not connected"})
        );
    }

    #[test]
    fn hdr_follows_the_display() {
        let info = PipelineInfo {
            width: 3840,
            height: 2160,
            fps: 60,
            bitrate_kbps: 20_000,
            encoder: "E".into(),
            source_hdr: true,
            hdr_tonemap: true,
            seconds: 30,
            max_bytes: 1,
            monitor: 1,
            display_size: Some((3840, 2160)),
        };
        // Started in HDR, switched off since: the status says SDR.
        assert!(!video_status(&info, false).source_hdr);
        assert!(video_status(&info, true).source_hdr);
        // Started in SDR, switched on since.
        let sdr = PipelineInfo {
            source_hdr: false,
            ..info
        };
        let v = video_status(&sdr, true);
        assert!(v.source_hdr);
        assert_eq!(
            (v.width, v.height, v.fps, v.encoder.as_str()),
            (3840, 2160, 60, "E")
        );
    }

    #[test]
    fn change_key_rules() {
        let s = Settings::default();
        let a = build(&inputs(&s));
        let mut b = a.clone();
        // Bytes are not compared.
        b.buffer.bytes = 123_456;
        assert_eq!(change_key(&a), change_key(&b));
        // Fill within the same whole second is not a change; a new second is.
        let mut a2 = a.clone();
        a2.buffer.seconds_filled = 10.1;
        b.buffer.seconds_filled = 10.9;
        assert_eq!(change_key(&a2), change_key(&b));
        b.buffer.seconds_filled = 11.0;
        assert_ne!(change_key(&a2), change_key(&b));
        // Any other field counts.
        for f in [
            (|s: &mut RecorderStatus| s.state = RecorderState::Error) as fn(&mut RecorderStatus),
            |s| s.hotkey.registered = false,
            |s| s.hotkey.combo = "Ctrl+F9".into(),
            |s| s.folder_hotkey = Some(HotkeyStatus::default()),
            |s| s.warnings.push("x".into()),
            |s| s.buffer.seconds = 60,
            |s| s.buffer.max_bytes = 1,
            |s| s.audio.mic.feeds = 3,
            |s| s.clips_dir = "D:".into(),
            |s| s.video = Some(VideoStatus::default()),
        ] {
            let mut c = a.clone();
            f(&mut c);
            assert_ne!(change_key(&a), change_key(&c), "{c:?}");
        }
    }
}
