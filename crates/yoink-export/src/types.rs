// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

//! Types that cross to the UI. All are serde with snake_case fields; enums are internally tagged
//! with `"kind"`.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// What kind of export to make.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Preset {
    /// Original video (stream copy); audio tracks kept separate or mixed to one.
    FullQuality {
        /// Keep each audible track as its own stream.
        keep_tracks: bool,
    },
    /// Fit the file into `bytes` (decimal megabytes times 1,000,000).
    TargetSize {
        /// The size limit in bytes.
        bytes: u64,
    },
}

/// A trim range in seconds on the clip's timeline.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrimRange {
    /// In-point.
    pub in_s: f64,
    /// Out-point.
    pub out_s: f64,
}

/// The part of the picture that is kept, in pixels of the clip's video.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CropRect {
    /// Left edge.
    pub x: u32,
    /// Top edge.
    pub y: u32,
    /// Width.
    pub width: u32,
    /// Height.
    pub height: u32,
}

/// Volume and mute of one audio track.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrackMix {
    /// Index among the file's audio tracks (FFmpeg's `0:a:<index>`).
    pub index: u32,
    /// Gain in dB, -60.0..=12.0; -60 or less counts as muted.
    pub gain_db: f32,
    /// Muted.
    pub muted: bool,
}

/// One export.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExportRequest {
    /// Source clip.
    pub input: PathBuf,
    /// Final output path (`.mp4`).
    pub output: PathBuf,
    /// Trim, or the whole clip.
    pub trim: Option<TrimRange>,
    /// Crop, or the whole picture. A cropped video is always encoded.
    #[serde(default)]
    pub crop: Option<CropRect>,
    /// Audio tracks to include; tracks not listed are left out.
    pub tracks: Vec<TrackMix>,
    /// What to make.
    pub preset: Preset,
}

/// Where [`FfmpegCaps::path`] was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FfmpegSource {
    /// The path from settings (the `hint`).
    Setting,
    /// Next to the running executable.
    Bundled,
    /// A directory of `PATH`.
    Path,
}

/// A usable FFmpeg and what it can do.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FfmpegCaps {
    /// Full path of `ffmpeg.exe`.
    pub path: PathBuf,
    /// Where it was found.
    pub source: FfmpegSource,
    /// Version string from `-version`, e.g. `9.1-full_build-www.gyan.dev`.
    pub version: String,
    /// `libx264` is available.
    pub has_libx264: bool,
    /// `h264_nvenc` is listed.
    pub has_nvenc: bool,
    /// `h264_amf` is listed.
    pub has_amf: bool,
    /// `h264_qsv` is listed.
    pub has_qsv: bool,
    /// `h264_mf` is listed.
    pub has_mf: bool,
}

/// The video side of a plan.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VideoPlan {
    /// Video is stream-copied.
    pub copy: bool,
    /// Output width.
    pub width: u32,
    /// Output height.
    pub height: u32,
    /// Output frame rate.
    pub fps: f64,
    /// Video bitrate: the encoder target, or the estimated bitrate of the copied video.
    pub bitrate_bps: u64,
    /// FFmpeg encoder name, or `"copy"`.
    pub encoder: String,
    /// libx264 two-pass.
    pub two_pass: bool,
}

/// The audio side of a plan.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AudioPlan {
    /// Every output audio stream is stream-copied (also true when there is no audio).
    pub copy: bool,
    /// The audible tracks are mixed into one stream.
    pub mix_to_one: bool,
    /// Bitrate of each re-encoded audio stream; 0 when nothing is re-encoded.
    pub bitrate_bps: u64,
    /// Audio streams in the output; 0 = no audio.
    pub tracks: u32,
}

/// What an export will do. Pure data, computed by [`plan`](crate::plan).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExportPlan {
    /// The whole file is simply copied.
    pub file_copy: bool,
    /// Video side.
    pub video: VideoPlan,
    /// Audio side.
    pub audio: AudioPlan,
    /// Start of the exported range (may be snapped back to a keyframe).
    pub in_s: f64,
    /// End of the exported range.
    pub out_s: f64,
    /// Exported length in seconds.
    pub duration_s: f64,
    /// Expected output size.
    pub estimated_bytes: u64,
    /// FFmpeg argument lists of the first attempt, without the program name.
    pub passes: Vec<Vec<String>>,
}

/// What `run` is doing.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Stage {
    /// Copying (the whole file, or streams without re-encoding).
    Copying,
    /// Video copied, audio being mixed or re-encoded.
    Mixing,
    /// Encoding video.
    Encoding {
        /// 1-based pass number.
        pass: u32,
        /// Number of passes.
        passes: u32,
    },
    /// A corrective encode after the file came out too large.
    Retrying {
        /// 1-based number of the corrective encode.
        attempt: u32,
        /// How far over the target the previous attempt was, in percent.
        over_percent: f32,
    },
    /// Renaming the finished file into place.
    Finishing,
}

/// A progress report.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Progress {
    /// Current stage.
    pub stage: Stage,
    /// 0..=1 over the current attempt.
    pub fraction: f32,
}

/// A finished export.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExportResult {
    /// The final file.
    pub output: PathBuf,
    /// Its size.
    pub bytes: u64,
    /// FFmpeg attempts that produced an output (1 unless a fallback or corrective encode ran).
    pub attempts: u32,
    /// The plan that produced the file.
    pub plan: ExportPlan,
}
