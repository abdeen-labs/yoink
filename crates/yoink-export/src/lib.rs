// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

//! FFmpeg sidecar for Yoink (architecture section 15): finding FFmpeg, planning an export,
//! building FFmpeg command lines, running them with progress, retries and cancellation, and the
//! small media tools the library and editor need (thumbnail, per-track audio, waveform peaks,
//! filmstrip).
//!
//! FFmpeg always runs as a separate `ffmpeg.exe` process: no console window, below-normal
//! priority, inside a job object that kills it when the job handle closes.

mod detect;
mod error;
mod planner;
mod process;
mod recode;
mod runner;
mod tools;
mod types;
mod winpath;

#[cfg(test)]
mod hw_tests;

use yoink_mp4::ClipInfo;

pub use detect::detect_ffmpeg;
pub use error::ExportError;
pub use recode::{CropVideo, checked_crop, crop_video};
pub use runner::run;
pub use tools::{Filmstrip, Peaks, extract_audio_track, filmstrip, thumbnail, waveform_peaks};
pub use types::{
    AudioPlan, CropRect, ExportPlan, ExportRequest, ExportResult, FfmpegCaps, FfmpegSource, Preset,
    Progress, Stage, TrackMix, TrimRange, VideoPlan,
};

/// Plans an export: what resolution, frame rate, bitrates and FFmpeg passes a request would use.
///
/// Pure and fast (no process, no file access); the UI calls it on every trim change for every
/// preset. [`run`] plans with the same function, so what the UI previewed is what runs.
pub fn plan(
    info: &ClipInfo,
    req: &ExportRequest,
    caps: &FfmpegCaps,
) -> Result<ExportPlan, ExportError> {
    planner::build(info, req, caps, &planner::PlanOptions::preview()).map(|b| b.plan)
}
