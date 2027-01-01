// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

//! The export planner and FFmpeg argument builder. Pure: no processes, no file access.

use std::path::{Path, PathBuf};

use yoink_mp4::{ClipInfo, TrackInfo, TrackKind};

use crate::{
    AudioPlan, CropRect, ExportError, ExportPlan, ExportRequest, FfmpegCaps, Preset, VideoPlan,
};

/// Shortest exportable range.
pub(crate) const MIN_RANGE_S: f64 = 0.1;
/// A trim within this distance of both ends counts as no trim.
const UNTRIMMED_TOLERANCE_S: f64 = 0.001;
/// Gains at or below this are muted.
const MUTE_DB: f64 = -60.0;
/// Highest accepted gain; larger values are clamped.
const MAX_GAIN_DB: f64 = 12.0;
/// AAC bitrate of re-encoded full-quality audio.
const FULL_AUDIO_BPS: u64 = 192_000;
/// Share of the target given to the streams; the rest is container overhead and margin.
const TARGET_MARGIN: f64 = 0.97;
/// Lowest video bitrate a size target may plan.
const MIN_VIDEO_BPS: f64 = 150_000.0;
/// Lowest audio bitrate a size target may plan.
const MIN_AUDIO_BPS: u64 = 64_000;
/// Container overhead allowed for in the "already fits" test.
const FIT_OVERHEAD: u64 = 64 * 1024;
/// Factor on the proportional video size of a trimmed stream copy (bitrate varies along a clip).
const TRIM_COPY_FACTOR: f64 = 1.10;
/// Share of the planned video bitrate a single-pass hardware encoder gets on its first attempt.
/// Measured: NVENC came out 3.2 % and 4.2 % over the target on a 4.7 s clip at the full budget
/// and needed both corrective encodes. libx264 two-pass hits the target and keeps the full
/// budget.
pub(crate) const HW_FIRST_ATTEMPT: f64 = 0.95;
/// Frame-rate ladder threshold in bits per pixel per frame.
const FPS_BPP: f64 = 0.06;
/// Height ladder threshold in bits per pixel per frame.
const HEIGHT_BPP: f64 = 0.04;
/// Heights tried after the source height.
const HEIGHTS: [u32; 6] = [1440, 1080, 720, 540, 480, 360];
/// Smallest width and height of a crop (smaller only when the picture itself is).
const MIN_CROP: u32 = 160;
/// Highest bitrate planned for a cropped video that is encoded at full quality.
const MAX_CROP_BPS: f64 = 200_000_000.0;
/// Limiter at the end of every multi-input mix (-1 dBFS, no auto-level, look-ahead delay
/// compensated).
pub(crate) const LIMITER: &str = "alimiter=limit=0.891:level=false:latency=true";

/// An H.264 encoder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Encoder {
    X264,
    Nvenc,
    Amf,
    Qsv,
    Mf,
}

impl Encoder {
    /// Hardware encoders in order of preference.
    pub(crate) const HARDWARE: [Encoder; 4] =
        [Encoder::Nvenc, Encoder::Amf, Encoder::Qsv, Encoder::Mf];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Encoder::X264 => "libx264",
            Encoder::Nvenc => "h264_nvenc",
            Encoder::Amf => "h264_amf",
            Encoder::Qsv => "h264_qsv",
            Encoder::Mf => "h264_mf",
        }
    }

    pub(crate) fn available(self, caps: &FfmpegCaps) -> bool {
        match self {
            Encoder::X264 => caps.has_libx264,
            Encoder::Nvenc => caps.has_nvenc,
            Encoder::Amf => caps.has_amf,
            Encoder::Qsv => caps.has_qsv,
            Encoder::Mf => caps.has_mf,
        }
    }

    /// The encoder a size target uses: libx264, else the first hardware encoder.
    pub(crate) fn preferred(caps: &FfmpegCaps) -> Option<Encoder> {
        if caps.has_libx264 {
            return Some(Encoder::X264);
        }
        Self::HARDWARE.into_iter().find(|e| e.available(caps))
    }

    /// The next available hardware encoder after `self`.
    pub(crate) fn next_hardware(self, caps: &FfmpegCaps) -> Option<Encoder> {
        let pos = Self::HARDWARE.iter().position(|&e| e == self)?;
        Self::HARDWARE[pos + 1..]
            .iter()
            .copied()
            .find(|e| e.available(caps))
    }

    /// Codec arguments (without bitrate).
    pub(crate) fn args(self) -> &'static [&'static str] {
        match self {
            Encoder::X264 => &[
                "-c:v",
                "libx264",
                "-preset",
                "medium",
                "-profile:v",
                "high",
                "-pix_fmt",
                "yuv420p",
            ],
            Encoder::Nvenc => &[
                "-c:v",
                "h264_nvenc",
                "-preset",
                "p6",
                "-rc",
                "vbr",
                "-multipass",
                "fullres",
                "-profile:v",
                "high",
                "-pix_fmt",
                "yuv420p",
            ],
            Encoder::Amf => &[
                "-c:v",
                "h264_amf",
                "-usage",
                "transcoding",
                "-quality",
                "quality",
                "-rc",
                "vbr_peak",
                "-profile:v",
                "high",
                "-pix_fmt",
                "yuv420p",
            ],
            Encoder::Qsv => &[
                "-c:v",
                "h264_qsv",
                "-preset",
                "slow",
                "-profile:v",
                "high",
                "-pix_fmt",
                "nv12",
            ],
            Encoder::Mf => &[
                "-c:v",
                "h264_mf",
                "-rate_control",
                "pc_vbr",
                // The software MFT ignores the bitrate on detailed content (11x over in tests);
                // a hardware MFT honors it, and without one this fails fast.
                "-hw_encoding",
                "1",
                "-profile:v",
                "100", // h264_mf takes only the numeric High profile
                "-pix_fmt",
                "nv12",
            ],
        }
    }
}

/// Knobs `run` uses to re-plan; [`plan`](crate::plan) uses the defaults.
#[derive(Clone, Debug)]
pub(crate) struct PlanOptions {
    /// x264 pass-log prefix.
    pub passlog: PathBuf,
    /// Replace the planned video bitrate (corrective encodes).
    pub video_bps: Option<u64>,
    /// Use this encoder instead of the preferred one.
    pub encoder: Option<Encoder>,
    /// Encode even if the video would fit as a stream copy.
    pub force_encode: bool,
}

impl PlanOptions {
    /// Options for a preview plan: an illustrative pass-log path, no overrides.
    pub(crate) fn preview() -> Self {
        PlanOptions {
            passlog: std::env::temp_dir()
                .join(format!("yoink-export-{}", std::process::id()))
                .join("x264"),
            video_bps: None,
            encoder: None,
            force_encode: false,
        }
    }
}

/// A plan plus what `run` needs to execute and re-plan it.
#[derive(Clone, Debug)]
pub(crate) struct Built {
    pub plan: ExportPlan,
    /// The video encoder of an encode plan.
    pub encoder: Option<Encoder>,
    /// The `.part.mp4` path the passes write.
    pub part: PathBuf,
}

/// One audible track.
#[derive(Clone, Debug)]
struct Audible {
    /// Index among the file's audio tracks.
    index: u32,
    /// Gain rounded to 0.01 dB (exactly 0.0 for "unchanged").
    gain: f64,
    name: String,
    bytes: u64,
    duration_s: f64,
}

/// Validated request.
struct Ctx<'a> {
    info: &'a ClipInfo,
    video: &'a TrackInfo,
    crop: Option<CropRect>,
    /// What an encode starts from: the video track, or the cropped part of it.
    picture: TrackInfo,
    /// Non-empty audio tracks of the file, by audio index.
    present_audio: Vec<u32>,
    audible: Vec<Audible>,
    gains_unchanged: bool,
    trimmed: bool,
    in_s: f64,
    out_s: f64,
    input: String,
    output: String,
    part: PathBuf,
}

/// `<output stem>.part.mp4` beside `output`.
pub(crate) fn part_path(output: &Path) -> PathBuf {
    let stem = output
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "export".into());
    output.with_file_name(format!("{stem}.part.mp4"))
}

/// The path as an FFmpeg `file:` URL (absolute, UTF-8).
pub(crate) fn file_url(path: &Path) -> Result<String, ExportError> {
    let abs = std::path::absolute(path)
        .map_err(|e| ExportError::InvalidRequest(format!("bad path {}: {e}", path.display())))?;
    let s = abs.to_str().ok_or_else(|| {
        ExportError::InvalidRequest(format!("path is not valid Unicode: {}", path.display()))
    })?;
    Ok(format!("file:{s}"))
}

/// `-hide_banner -nostdin -y` plus progress on stdout.
pub(crate) fn base_args(progress: bool) -> Vec<String> {
    let mut v = strs(&["-hide_banner", "-nostdin", "-y"]);
    if progress {
        v.extend(strs(&["-progress", "pipe:1", "-nostats"]));
    }
    v
}

/// `[-ss <t>] -protocol_whitelist file,pipe -i <url>`.
pub(crate) fn input_args(ss: Option<f64>, url: &str) -> Vec<String> {
    let mut v = Vec::new();
    if let Some(t) = ss {
        v.push("-ss".into());
        v.push(fmt_seek(t));
    }
    v.extend(strs(&["-protocol_whitelist", "file,pipe", "-i", url]));
    v
}

pub(crate) fn strs(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| (*s).to_owned()).collect()
}

/// Seconds rounded up to the next microsecond (ignoring float noise below a nanosecond), so an
/// input seek to a keyframe time lands on that keyframe and not the one before.
pub(crate) fn fmt_seek(t: f64) -> String {
    let us = (t * 1e6 - 1e-3).ceil().max(0.0);
    format!("{:.6}", us / 1e6)
}

/// Seconds with microsecond precision.
pub(crate) fn fmt_secs(t: f64) -> String {
    format!("{:.6}", t.max(0.0))
}

/// A gain with at most two decimals and no trailing zeros.
pub(crate) fn fmt_gain(g: f64) -> String {
    let s = format!("{g:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

/// Rounds to 0.01 dB and normalizes -0.
fn round_gain(g: f32) -> f64 {
    let r = (f64::from(g) * 100.0).round() / 100.0;
    if r == 0.0 { 0.0 } else { r }
}

/// Rounds to the nearest even integer (at least 2).
pub(crate) fn even(x: f64) -> u32 {
    (((x / 2.0).round() * 2.0).max(2.0)).min(f64::from(u32::MAX - 1)) as u32
}

/// The last keyframe at or before `t`, or 0 when there is none.
pub(crate) fn snap_back(keyframes: &[f64], t: f64) -> f64 {
    keyframes
        .iter()
        .copied()
        .filter(|&k| k.is_finite() && k <= t + 1e-6)
        .fold(None, |m: Option<f64>, k| Some(m.map_or(k, |m| m.max(k))))
        .unwrap_or(0.0)
        .max(0.0)
}

fn invalid(msg: impl Into<String>) -> ExportError {
    ExportError::InvalidRequest(msg.into())
}

/// `crop` with even edges, or `None` when it keeps the whole picture of `v`.
pub(crate) fn fit_crop(v: &TrackInfo, crop: CropRect) -> Result<Option<CropRect>, ExportError> {
    // 4:2:0 video has one color sample for two pixels each way.
    let (w, h) = (v.width & !1, v.height & !1);
    let c = CropRect {
        x: crop.x & !1,
        y: crop.y & !1,
        width: crop.width & !1,
        height: crop.height & !1,
    };
    let inside = |at: u32, size: u32, of: u32| {
        size >= MIN_CROP.min(of) && size > 0 && at.checked_add(size).is_some_and(|end| end <= of)
    };
    if !inside(c.x, c.width, w) || !inside(c.y, c.height, h) {
        return Err(invalid(format!(
            "the crop {}x{} at {},{} does not fit the {}x{} picture",
            crop.width, crop.height, crop.x, crop.y, v.width, v.height
        )));
    }
    Ok((c.width < w || c.height < h).then_some(c))
}

/// The cropped part of `v` as a track of its own. Its bitrate falls with the square root of the
/// area: the middle of a game's picture holds more detail than the rest, and the video is
/// encoded a second time.
pub(crate) fn cropped_track(v: &TrackInfo, c: CropRect) -> TrackInfo {
    let area = |w: u32, h: u32| f64::from(w) * f64::from(h);
    let share = (area(c.width, c.height) / area(v.width, v.height).max(1.0)).min(1.0);
    TrackInfo {
        width: c.width,
        height: c.height,
        bytes: (v.bytes as f64 * share.sqrt()) as u64,
        ..v.clone()
    }
}

/// The bitrate a cropped video is encoded at when there is no size to meet.
pub(crate) fn crop_bitrate(picture: &TrackInfo) -> u64 {
    (video_bitrate(picture).min(MAX_CROP_BPS) as u64).max(1)
}

pub(crate) fn crop_filter(c: CropRect) -> String {
    format!("crop={}:{}:{}:{}", c.width, c.height, c.x, c.y)
}

fn validate<'a>(info: &'a ClipInfo, req: &ExportRequest) -> Result<Ctx<'a>, ExportError> {
    let video = info
        .tracks
        .iter()
        .find(|t| t.kind == TrackKind::Video && t.sample_count > 0)
        .ok_or_else(|| invalid("the clip has no video track"))?;
    let dur = info.duration_s;
    if !(dur.is_finite() && dur > 0.0) {
        return Err(invalid("the clip has no duration"));
    }
    let audio: Vec<&TrackInfo> = info
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Audio)
        .collect();
    let present_audio: Vec<u32> = audio
        .iter()
        .enumerate()
        .filter(|(_, t)| t.sample_count > 0)
        .map(|(i, _)| i as u32)
        .collect();

    let mut audible = Vec::new();
    let mut seen = Vec::new();
    let mut gains_unchanged = true;
    for m in &req.tracks {
        let Some(t) = audio.get(m.index as usize) else {
            return Err(invalid(format!("audio track {} does not exist", m.index)));
        };
        if seen.contains(&m.index) {
            return Err(invalid(format!("audio track {} is listed twice", m.index)));
        }
        seen.push(m.index);
        if !m.gain_db.is_finite() {
            return Err(invalid(format!(
                "audio track {} has no valid gain",
                m.index
            )));
        }
        let gain = round_gain(m.gain_db).min(MAX_GAIN_DB);
        if t.sample_count == 0 {
            continue;
        }
        if m.muted || gain != 0.0 {
            gains_unchanged = false;
        }
        if !m.muted && gain > MUTE_DB {
            audible.push(Audible {
                index: m.index,
                gain,
                name: t.name.clone(),
                bytes: t.bytes,
                duration_s: t.duration_s,
            });
        }
    }
    audible.sort_by_key(|a| a.index);
    // Every present track must be listed for the gains to count as unchanged.
    if present_audio.iter().any(|i| !seen.contains(i)) {
        gains_unchanged = false;
    }

    let (trimmed, in_s, out_s) = match req.trim {
        None => (false, 0.0, dur),
        Some(t) => {
            if !(t.in_s.is_finite() && t.out_s.is_finite()) {
                return Err(invalid("the trim range is not a number"));
            }
            let i = t.in_s.clamp(0.0, dur);
            let o = t.out_s.clamp(0.0, dur);
            if o - i < MIN_RANGE_S - 1e-9 {
                return Err(invalid(format!(
                    "the trimmed range must be at least {MIN_RANGE_S} s"
                )));
            }
            if i <= UNTRIMMED_TOLERANCE_S && o >= dur - UNTRIMMED_TOLERANCE_S {
                (false, 0.0, dur)
            } else {
                (true, i, o)
            }
        }
    };

    if req.input == req.output {
        return Err(invalid("the output would overwrite the source clip"));
    }
    if req.output.file_name().is_none() {
        return Err(invalid("the output has no file name"));
    }
    let part = part_path(&req.output);
    let crop = match req.crop {
        Some(c) => fit_crop(video, c)?,
        None => None,
    };
    Ok(Ctx {
        info,
        video,
        crop,
        picture: crop.map_or_else(|| video.clone(), |c| cropped_track(video, c)),
        present_audio,
        audible,
        gains_unchanged,
        trimmed,
        in_s,
        out_s,
        input: file_url(&req.input)?,
        output: file_url(&part)?,
        part,
    })
}

/// How the audible tracks become one stream.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Mix {
    /// No audible track.
    None,
    /// One track at 0 dB: map `0:a:<index>` directly.
    Direct(u32),
    /// A `-filter_complex` graph whose output is `[aout]`.
    Graph(String),
}

/// The mix chain for `(index, gain)` pairs of audible tracks, in file order.
pub(crate) fn mix_chain(tracks: &[(u32, f64)]) -> Mix {
    match tracks {
        [] => Mix::None,
        [(i, g)] if *g == 0.0 => Mix::Direct(*i),
        [(i, g)] => {
            let limiter = if *g > 0.0 {
                format!(",{LIMITER}")
            } else {
                String::new()
            };
            Mix::Graph(format!("[0:a:{i}]volume={}dB{limiter}[aout]", fmt_gain(*g)))
        }
        many => {
            let mut parts = Vec::new();
            let mut inputs = String::new();
            for (i, g) in many {
                if *g == 0.0 {
                    inputs.push_str(&format!("[0:a:{i}]"));
                } else {
                    parts.push(format!("[0:a:{i}]volume={}dB[a{i}]", fmt_gain(*g)));
                    inputs.push_str(&format!("[a{i}]"));
                }
            }
            parts.push(format!(
                "{inputs}amix=inputs={}:normalize=0:dropout_transition=0,{LIMITER}[aout]",
                many.len()
            ));
            Mix::Graph(parts.join(";"))
        }
    }
}

/// AAC-LC stereo 48 kHz at `bps`, for all audio (`stream: None`) or output audio stream `k`.
fn aac_args(stream: Option<usize>, bps: u64) -> Vec<String> {
    let s = |k: &str| match stream {
        None => format!("{k}:a"),
        Some(i) => format!("{k}:a:{i}"),
    };
    vec![
        s("-c"),
        "aac".into(),
        s("-b"),
        bps.to_string(),
        s("-ac"),
        "2".into(),
        s("-ar"),
        "48000".into(),
    ]
}

fn name_args(k: usize, name: &str) -> Vec<String> {
    vec![
        format!("-metadata:s:a:{k}"),
        format!("title={name}"),
        format!("-metadata:s:a:{k}"),
        format!("handler_name={name}"),
    ]
}

pub(crate) fn color_args() -> Vec<String> {
    strs(&[
        "-colorspace",
        "bt709",
        "-color_primaries",
        "bt709",
        "-color_trc",
        "bt709",
        "-color_range",
        "tv",
    ])
}

fn mp4_out(url: &str) -> Vec<String> {
    strs(&["-movflags", "+faststart", "-f", "mp4", url])
}

/// Plans with explicit options. [`crate::plan`] calls this with [`PlanOptions::preview`].
pub(crate) fn build(
    info: &ClipInfo,
    req: &ExportRequest,
    caps: &FfmpegCaps,
    opts: &PlanOptions,
) -> Result<Built, ExportError> {
    let cx = validate(info, req)?;
    let plan = match req.preset {
        Preset::FullQuality { keep_tracks } => full_quality(&cx, keep_tracks, caps, opts)?,
        Preset::TargetSize { bytes } => target_size(&cx, bytes, caps, opts)?,
    };
    Ok(Built {
        plan: plan.0,
        encoder: plan.1,
        part: cx.part,
    })
}

fn video_bitrate(v: &TrackInfo) -> f64 {
    if v.duration_s > 0.0 {
        v.bytes as f64 * 8.0 / v.duration_s
    } else {
        f64::INFINITY
    }
}

fn proportional(bytes: u64, range: f64, duration: f64) -> f64 {
    if duration > 0.0 {
        bytes as f64 * (range / duration).min(1.0)
    } else {
        bytes as f64
    }
}

/// The in-point of a stream copy and the `-ss` to pass (none at 0).
fn copy_in(cx: &Ctx) -> (f64, Option<f64>) {
    if !cx.trimmed {
        return (0.0, None);
    }
    let s = snap_back(&cx.info.keyframe_times_s, cx.in_s);
    (s, (s > 0.0).then_some(s))
}

/// The encoder to use: the one `opts` asks for, else the preferred one.
fn pick_encoder(caps: &FfmpegCaps, opts: &PlanOptions) -> Result<Encoder, ExportError> {
    opts.encoder
        .or_else(|| Encoder::preferred(caps))
        .ok_or_else(|| ExportError::FfmpegUnusable("this FFmpeg has no H.264 encoder".into()))
}

/// Encoder arguments for an average of `bps`.
pub(crate) fn encoder_args(enc: Encoder, bps: u64) -> Vec<String> {
    let mut a = strs(enc.args());
    a.extend([
        "-b:v".to_owned(),
        bps.to_string(),
        "-maxrate".to_owned(),
        (bps.saturating_mul(3) / 2).to_string(),
        "-bufsize".to_owned(),
        bps.saturating_mul(2).to_string(),
    ]);
    a
}

/// The parts of an encode, which `passes` puts together.
struct Encode<'a> {
    enc: Encoder,
    bps: u64,
    /// Filters of the picture, in order.
    filters: Vec<String>,
    /// The `-filter_complex` graph of the sound.
    audio_filter: Option<String>,
    /// Maps and codecs of the sound.
    audio_out: Vec<String>,
    passlog: &'a Path,
}

impl Encode<'_> {
    /// Two passes with libx264, one with a hardware encoder.
    fn two_pass(&self) -> bool {
        self.enc == Encoder::X264
    }

    /// The argument lists for the part from the in point to the out point.
    fn passes(self, cx: &Ctx) -> Vec<Vec<String>> {
        let mut head = base_args(true);
        head.extend(input_args(
            (cx.trimmed && cx.in_s > 0.0).then_some(cx.in_s),
            &cx.input,
        ));
        if cx.trimmed {
            head.extend(strs(&["-t", &fmt_secs(cx.out_s - cx.in_s)]));
        }
        let mut video = strs(&["-map", "0:v:0"]);
        if !self.filters.is_empty() {
            video.extend(["-vf".to_owned(), self.filters.join(",")]);
        }
        video.extend(encoder_args(self.enc, self.bps));
        let passlog = self.passlog.to_string_lossy().into_owned();

        let mut passes = Vec::new();
        if self.two_pass() {
            let mut p1 = head.clone();
            p1.extend(video.clone());
            p1.extend(strs(&["-pass", "1", "-passlogfile", &passlog]));
            p1.extend(color_args());
            p1.extend(strs(&["-an", "-f", "null", "-"]));
            passes.push(p1);
        }
        let two_pass = self.two_pass();
        let mut p = head;
        if let Some(g) = self.audio_filter {
            p.extend(["-filter_complex".to_owned(), g]);
        }
        p.extend(video);
        if two_pass {
            p.extend(strs(&["-pass", "2", "-passlogfile", &passlog]));
        }
        p.extend(color_args());
        p.extend(self.audio_out);
        p.extend(mp4_out(&cx.output));
        passes.push(p);
        passes
    }
}

/// The original video, copied; encoded at about its own quality when it is cropped.
fn full_quality(
    cx: &Ctx,
    keep_tracks: bool,
    caps: &FfmpegCaps,
    opts: &PlanOptions,
) -> Result<(ExportPlan, Option<Encoder>), ExportError> {
    let v = cx.video;
    let src_video = VideoPlan {
        copy: true,
        width: v.width,
        height: v.height,
        fps: cx.info.fps,
        bitrate_bps: video_bitrate(v).min(u64::MAX as f64) as u64,
        encoder: "copy".into(),
        two_pass: false,
    };
    if keep_tracks && !cx.trimmed && cx.crop.is_none() && cx.gains_unchanged {
        let bytes: u64 = cx.info.tracks.iter().map(|t| t.bytes).sum();
        let plan = ExportPlan {
            file_copy: true,
            video: src_video,
            audio: AudioPlan {
                copy: !cx.present_audio.is_empty(),
                mix_to_one: false,
                bitrate_bps: 0,
                tracks: cx.present_audio.len() as u32,
            },
            in_s: 0.0,
            out_s: cx.info.duration_s,
            duration_s: cx.info.duration_s,
            estimated_bytes: bytes + FIT_OVERHEAD,
            passes: Vec::new(),
        };
        return Ok((plan, None));
    }

    // A copied picture starts at a keyframe, an encoded one where it is asked to.
    let (in_s, ss) = if cx.crop.is_some() {
        (cx.in_s, None)
    } else {
        copy_in(cx)
    };
    let out_s = cx.out_s;
    let range = out_s - in_s;
    let mut est = FIT_OVERHEAD as f64;
    let mut filters = Vec::new();
    let mut maps = Vec::new();
    let mut codecs = Vec::new();
    let audio;
    if keep_tracks {
        let mut any_encoded = false;
        for (k, a) in cx.audible.iter().enumerate() {
            if a.gain == 0.0 {
                maps.extend(strs(&["-map", &format!("0:a:{}", a.index)]));
                codecs.extend(strs(&[&format!("-c:a:{k}"), "copy"]));
                est += proportional(a.bytes, range, a.duration_s);
            } else {
                any_encoded = true;
                // A boosted track gets the same limiter as the mix so it cannot clip.
                let limiter = if a.gain > 0.0 {
                    format!(",{LIMITER}")
                } else {
                    String::new()
                };
                filters.push(format!(
                    "[0:a:{}]volume={}dB{limiter}[o{k}]",
                    a.index,
                    fmt_gain(a.gain)
                ));
                maps.extend(strs(&["-map", &format!("[o{k}]")]));
                codecs.extend(aac_args(Some(k), FULL_AUDIO_BPS));
                est += FULL_AUDIO_BPS as f64 * range / 8.0;
            }
            codecs.extend(name_args(k, &a.name));
            codecs.extend(strs(&[
                &format!("-disposition:a:{k}"),
                if k == 0 { "default" } else { "0" },
            ]));
        }
        audio = AudioPlan {
            copy: !cx.audible.is_empty() && !any_encoded,
            mix_to_one: false,
            bitrate_bps: if any_encoded { FULL_AUDIO_BPS } else { 0 },
            tracks: cx.audible.len() as u32,
        };
    } else {
        let pairs: Vec<(u32, f64)> = cx.audible.iter().map(|a| (a.index, a.gain)).collect();
        match mix_chain(&pairs) {
            Mix::None => {
                audio = AudioPlan {
                    copy: false,
                    mix_to_one: true,
                    bitrate_bps: 0,
                    tracks: 0,
                };
            }
            Mix::Direct(i) => {
                maps.extend(strs(&["-map", &format!("0:a:{i}")]));
                codecs.extend(strs(&["-c:a", "copy", "-disposition:a:0", "default"]));
                if let Some(a) = cx.audible.first() {
                    est += proportional(a.bytes, range, a.duration_s);
                }
                audio = AudioPlan {
                    copy: true,
                    mix_to_one: true,
                    bitrate_bps: 0,
                    tracks: 1,
                };
            }
            Mix::Graph(g) => {
                filters.push(g);
                maps.extend(strs(&["-map", "[aout]"]));
                codecs.extend(aac_args(None, FULL_AUDIO_BPS));
                codecs.extend(name_args(0, "Mix"));
                codecs.extend(strs(&["-disposition:a:0", "default"]));
                est += FULL_AUDIO_BPS as f64 * range / 8.0;
                audio = AudioPlan {
                    copy: false,
                    mix_to_one: true,
                    bitrate_bps: FULL_AUDIO_BPS,
                    tracks: 1,
                };
            }
        }
    }
    let audio_filter = (!filters.is_empty()).then(|| filters.join(";"));

    let (video, encoder, passes) = if let Some(crop) = cx.crop {
        let enc = pick_encoder(caps, opts)?;
        let bps = opts
            .video_bps
            .unwrap_or_else(|| crop_bitrate(&cx.picture))
            .max(1);
        est += bps as f64 * range / 8.0;
        maps.extend(codecs);
        let encode = Encode {
            enc,
            bps,
            filters: vec![crop_filter(crop)],
            audio_filter,
            audio_out: maps,
            passlog: &opts.passlog,
        };
        let video = VideoPlan {
            copy: false,
            width: crop.width,
            height: crop.height,
            fps: cx.info.fps,
            bitrate_bps: bps,
            encoder: enc.name().into(),
            two_pass: encode.two_pass(),
        };
        (video, Some(enc), encode.passes(cx))
    } else {
        est += proportional(v.bytes, range, v.duration_s);
        let mut args = base_args(true);
        args.extend(input_args(ss, &cx.input));
        if cx.trimmed {
            args.extend(strs(&["-t", &fmt_secs(range)]));
        }
        if let Some(g) = audio_filter {
            args.extend(["-filter_complex".to_owned(), g]);
        }
        args.extend(strs(&["-map", "0:v:0"]));
        args.extend(maps);
        args.extend(strs(&["-c:v", "copy"]));
        args.extend(codecs);
        args.extend(mp4_out(&cx.output));
        (src_video, None, vec![args])
    };
    let plan = ExportPlan {
        file_copy: false,
        video,
        audio,
        in_s,
        out_s,
        duration_s: range,
        estimated_bytes: est as u64,
        passes,
    };
    Ok((plan, encoder))
}

/// Bitrates and ladder of a size target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Budget {
    pub duration: f64,
    pub audio_bps: u64,
    pub video_bps: f64,
    pub fps: u32,
    pub height: u32,
    pub width: u32,
    pub src_fps: u32,
}

/// The bitrate split and the frame-rate/size ladder for `bytes` over `range` seconds.
pub(crate) fn budget(
    info: &ClipInfo,
    v: &TrackInfo,
    range: f64,
    bytes: u64,
    has_audio: bool,
) -> Result<Budget, ExportError> {
    let duration = ((range * 1000.0).round() / 1000.0).max(0.001);
    let total = bytes as f64 * 8.0 * TARGET_MARGIN / duration;
    let audio_bps: u64 = if !has_audio {
        0
    } else if total - 128_000.0 >= 1_500_000.0 {
        128_000
    } else if total - 96_000.0 >= 400_000.0 {
        96_000
    } else {
        MIN_AUDIO_BPS
    };
    let mut video_bps = total - audio_bps as f64;
    if video_bps < MIN_VIDEO_BPS {
        let floor_audio = if has_audio { MIN_AUDIO_BPS as f64 } else { 0.0 };
        let max = bytes as f64 * 8.0 * TARGET_MARGIN / (MIN_VIDEO_BPS + floor_audio);
        return Err(ExportError::TooLong {
            max_duration_s: (max * 1000.0).floor() / 1000.0,
        });
    }
    // A budget at or above the source's own bitrate gains nothing from more bits, and the
    // source's frame rate and size are by definition good enough for its own bitrate: keep them.
    let capped = video_bps >= video_bitrate(v);
    video_bps = video_bps.min(video_bitrate(v));

    let (sw, sh) = (f64::from(v.width.max(2)), v.height.max(2));
    let width_at = |h: u32| -> u32 { even(sw * f64::from(h) / f64::from(sh)) };
    let bpp = |h: u32, f: u32| video_bps / (f64::from(width_at(h)) * f64::from(h) * f64::from(f));
    let src_fps = if info.fps.is_finite() && info.fps >= 1.0 {
        info.fps.round().min(1000.0) as u32
    } else {
        30
    };
    let mut fps = src_fps;
    while !capped && fps >= 50 && bpp(sh, fps) < FPS_BPP {
        fps = (fps / 2).max(30);
    }
    let height = if capped {
        sh
    } else {
        std::iter::once(sh)
            .chain(HEIGHTS.into_iter().filter(|&h| h < sh))
            .find(|&h| bpp(h, fps) >= HEIGHT_BPP)
            .unwrap_or(sh.min(360))
    };
    Ok(Budget {
        duration,
        audio_bps,
        video_bps,
        fps,
        height,
        width: width_at(height),
        src_fps,
    })
}

fn target_size(
    cx: &Ctx,
    bytes: u64,
    caps: &FfmpegCaps,
    opts: &PlanOptions,
) -> Result<(ExportPlan, Option<Encoder>), ExportError> {
    let v = cx.video;
    let range = cx.out_s - cx.in_s;
    let b = budget(cx.info, &cx.picture, range, bytes, !cx.audible.is_empty())?;
    let pairs: Vec<(u32, f64)> = cx.audible.iter().map(|a| (a.index, a.gain)).collect();
    let mix = mix_chain(&pairs);
    let audio_tracks = u32::from(mix != Mix::None);
    let audio = AudioPlan {
        copy: false,
        mix_to_one: true,
        bitrate_bps: b.audio_bps,
        tracks: audio_tracks,
    };
    let (audio_filter, audio_out) = match &mix {
        Mix::None => (None, Vec::new()),
        Mix::Direct(i) => {
            let mut a = strs(&["-map", &format!("0:a:{i}")]);
            a.extend(aac_args(None, b.audio_bps));
            (None, a)
        }
        Mix::Graph(g) => {
            let mut a = strs(&["-map", "[aout]"]);
            a.extend(aac_args(None, b.audio_bps));
            (Some(g.clone()), a)
        }
    };
    let changes = cx.crop.is_some() || b.fps != b.src_fps || b.height != v.height;

    // Video copy when nothing needs to change and the copy fits.
    if !changes && !opts.force_encode {
        let (in_s, ss) = copy_in(cx);
        let range_c = cx.out_s - in_s;
        let video_est = if cx.trimmed {
            proportional(v.bytes, range_c, v.duration_s) * TRIM_COPY_FACTOR
        } else {
            v.bytes as f64
        };
        let audio_est = b.audio_bps as f64 * range_c / 8.0;
        let total = video_est + audio_est + FIT_OVERHEAD as f64;
        if total <= bytes as f64 {
            let mut args = base_args(true);
            args.extend(input_args(ss, &cx.input));
            if cx.trimmed {
                args.extend(strs(&["-t", &fmt_secs(range_c)]));
            }
            if let Some(g) = &audio_filter {
                args.extend(["-filter_complex".to_owned(), g.clone()]);
            }
            args.extend(strs(&["-map", "0:v:0", "-c:v", "copy"]));
            args.extend(audio_out);
            args.extend(mp4_out(&cx.output));
            let plan = ExportPlan {
                file_copy: false,
                video: VideoPlan {
                    copy: true,
                    width: v.width,
                    height: v.height,
                    fps: cx.info.fps,
                    bitrate_bps: (video_est * 8.0 / range_c.max(1e-3)) as u64,
                    encoder: "copy".into(),
                    two_pass: false,
                },
                audio,
                in_s,
                out_s: cx.out_s,
                duration_s: range_c,
                estimated_bytes: total as u64,
                passes: vec![args],
            };
            return Ok((plan, None));
        }
    }

    let enc = pick_encoder(caps, opts)?;
    let first_bps = if enc == Encoder::X264 {
        b.video_bps
    } else {
        b.video_bps * HW_FIRST_ATTEMPT
    };
    let video_bps = opts.video_bps.unwrap_or(first_bps.round() as u64).max(1);
    let mut vf: Vec<String> = cx.crop.map(crop_filter).into_iter().collect();
    if b.fps != b.src_fps {
        vf.push(format!("fps={}", b.fps));
    }
    if b.height != cx.picture.height {
        vf.push(format!("scale=-2:{}:flags=lanczos", b.height));
    }
    let encode = Encode {
        enc,
        bps: video_bps,
        filters: vf,
        audio_filter,
        audio_out,
        passlog: &opts.passlog,
    };
    let two_pass = encode.two_pass();
    let passes = encode.passes(cx);

    let plan = ExportPlan {
        file_copy: false,
        video: VideoPlan {
            copy: false,
            width: b.width,
            height: b.height,
            fps: if b.fps != b.src_fps {
                f64::from(b.fps)
            } else {
                cx.info.fps
            },
            bitrate_bps: video_bps,
            encoder: enc.name().into(),
            two_pass,
        },
        audio,
        in_s: cx.in_s,
        out_s: cx.out_s,
        duration_s: b.duration,
        estimated_bytes: ((video_bps + b.audio_bps) as f64 * b.duration / 8.0) as u64,
        passes,
    };
    Ok((plan, Some(enc)))
}

#[cfg(test)]
#[path = "planner_tests.rs"]
mod tests;
