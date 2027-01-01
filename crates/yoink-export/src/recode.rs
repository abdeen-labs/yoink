// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

//! Encoding the pictures of a clip again, cropped, to be put back into a clip of Yoink's own form
//! (`yoink_mp4::replace_video`): exactly the pictures asked for, one out for each one in, without
//! reordering, and with a sync sample every second like a recorded clip.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use yoink_mp4::{ClipInfo, FrameRange, TrackInfo, TrackKind};

use crate::planner::{
    Built, Encoder, base_args, color_args, crop_bitrate, crop_filter, cropped_track, encoder_args,
    file_url, fit_crop, fmt_secs, strs,
};
use crate::runner::{PartFile, Reporter, WorkDir, execute};
use crate::{AudioPlan, CropRect, ExportError, ExportPlan, FfmpegCaps, Progress, VideoPlan};

/// A crop to make.
#[derive(Clone, Debug)]
pub struct CropVideo<'a> {
    /// The clip.
    pub input: &'a Path,
    /// The MP4 file to write, with a video track only.
    pub output: &'a Path,
    /// What is kept of the picture (even edges: [`checked_crop`]).
    pub crop: CropRect,
    /// The pictures to encode.
    pub frames: FrameRange,
}

fn video_track(info: &ClipInfo) -> Result<&TrackInfo, ExportError> {
    info.tracks
        .iter()
        .find(|t| t.kind == TrackKind::Video && t.sample_count > 0)
        .ok_or_else(|| ExportError::InvalidRequest("the clip has no video track".into()))
}

/// The crop as it is made, with even edges; `None` when it keeps the whole picture.
/// `InvalidRequest` when it does not fit the picture.
pub fn checked_crop(info: &ClipInfo, crop: CropRect) -> Result<Option<CropRect>, ExportError> {
    fit_crop(video_track(info)?, crop)
}

/// The argument lists of a crop.
fn passes(
    req: &CropVideo,
    enc: Encoder,
    bps: u64,
    passlog: &Path,
) -> Result<Vec<Vec<String>>, ExportError> {
    let f = &req.frames;
    let mut head = base_args(true);
    // Half a picture early, so rounding never drops the first one.
    let from = f.start_s - 0.5 / f64::from(f.fps.max(1));
    if from > 0.0 {
        head.extend(strs(&["-ss", &fmt_secs(from)]));
    }
    head.extend(strs(&["-protocol_whitelist", "file,pipe", "-i"]));
    head.push(file_url(req.input)?);
    head.extend(strs(&["-map", "0:v:0", "-an", "-vf"]));
    head.push(format!(
        "trim=end_frame={},setpts=PTS-STARTPTS,{}",
        f.frames,
        crop_filter(req.crop)
    ));
    head.extend(strs(&["-fps_mode", "passthrough"]));
    head.extend(encoder_args(enc, bps));
    head.extend(strs(&["-bf", "0", "-g", &f.fps.max(1).to_string()]));
    head.extend(color_args());

    let out = |mut args: Vec<String>| -> Result<Vec<String>, ExportError> {
        let timescale = (f.fps.max(1) * 1000).to_string();
        args.extend(strs(&["-video_track_timescale", &timescale]));
        args.extend(strs(&["-use_editlist", "0", "-f", "mp4"]));
        args.push(file_url(req.output)?);
        Ok(args)
    };
    if enc != Encoder::X264 {
        return Ok(vec![out(head)?]);
    }
    let log = passlog.to_string_lossy();
    let pass = |n: &str| {
        let mut a = head.clone();
        a.extend(strs(&["-pass", n, "-passlogfile", &log]));
        a
    };
    let mut first = pass("1");
    first.extend(strs(&["-f", "null", "-"]));
    Ok(vec![first, out(pass("2"))?])
}

/// Encodes the cropped pictures. `on_progress` and `cancel` as in [`run`](crate::run); nothing is
/// left at `output` on a failure.
pub fn crop_video(
    info: &ClipInfo,
    req: &CropVideo,
    caps: &FfmpegCaps,
    on_progress: &mut dyn FnMut(Progress),
    cancel: &AtomicBool,
) -> Result<(), ExportError> {
    let picture = cropped_track(video_track(info)?, req.crop);
    let bps = crop_bitrate(&picture);
    let work = WorkDir::create()?;
    let part = PartFile(Some(req.output.to_path_buf()));
    let mut rep = Reporter::new(on_progress);
    let mut encoder = Encoder::preferred(caps);
    loop {
        let enc = encoder.ok_or_else(|| {
            ExportError::FfmpegUnusable("this FFmpeg has no H.264 encoder".into())
        })?;
        let built = built(info, req, enc, bps, &work.path.join("x264"))?;
        match execute(&built, caps, false, None, &mut rep, cancel) {
            Ok(()) => break,
            Err((e @ ExportError::Ffmpeg { .. }, false)) if enc != Encoder::X264 => {
                encoder = enc.next_hardware(caps);
                let Some(next) = encoder else {
                    return Err(e);
                };
                log::warn!("{} failed, trying {}: {e}", enc.name(), next.name());
            }
            Err((e, _)) => return Err(e),
        }
    }
    part.disarm();
    Ok(())
}

fn built(
    info: &ClipInfo,
    req: &CropVideo,
    enc: Encoder,
    bps: u64,
    passlog: &Path,
) -> Result<Built, ExportError> {
    let range = req.frames.end_s - req.frames.start_s;
    Ok(Built {
        plan: ExportPlan {
            file_copy: false,
            video: VideoPlan {
                copy: false,
                width: req.crop.width,
                height: req.crop.height,
                fps: info.fps,
                bitrate_bps: bps,
                encoder: enc.name().into(),
                two_pass: enc == Encoder::X264,
            },
            audio: AudioPlan {
                copy: false,
                mix_to_one: false,
                bitrate_bps: 0,
                tracks: 0,
            },
            in_s: req.frames.start_s,
            out_s: req.frames.end_s,
            duration_s: range,
            estimated_bytes: (bps as f64 * range / 8.0) as u64,
            passes: passes(req, enc, bps, passlog)?,
        },
        encoder: Some(enc),
        part: PathBuf::from(req.output),
    })
}
