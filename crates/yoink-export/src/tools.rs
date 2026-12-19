// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Media tools for the library and editor: thumbnail, per-track audio, waveform peaks and the
//! filmstrip sprite. Each runs FFmpeg under the common rules with a 60 s limit and writes through
//! a `.part` file.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use yoink_mp4::{ClipInfo, TrackInfo, TrackKind};

use crate::planner::{base_args, even, file_url, input_args, strs};
use crate::process::{Limits, StdoutMode, run_ffmpeg};
use crate::runner::{PartFile, remove_with_retries, rename_with_retries};
use crate::{ExportError, FfmpegCaps};

/// Time limit of each media tool.
const TOOL_LIMIT: Duration = Duration::from_secs(60);
/// JPEG quality (`-q:v`, 2 best .. 31 worst).
const JPEG_Q: &str = "4";
/// Widest sprite a JPEG can hold, with some margin.
const MAX_SPRITE_WIDTH: u32 = 65_000;

/// Waveform peaks: the maximum absolute sample of each bucket.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Peaks {
    /// Buckets per second (100).
    pub per_second: u32,
    /// One value per bucket, 0..=32767; bucket 0 starts at time 0 of the clip.
    pub values: Vec<u16>,
}

/// Magic of [`Peaks::to_bytes`].
const PEAKS_MAGIC: &[u8; 4] = b"YPKS";
/// Version of [`Peaks::to_bytes`].
const PEAKS_VERSION: u32 = 1;

impl Peaks {
    /// A small versioned binary form for a cache file: `"YPKS"`, version (u32 LE),
    /// `per_second` (u32 LE), count (u32 LE), then `count` u16 LE values.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut v = Vec::with_capacity(16 + self.values.len() * 2);
        v.extend_from_slice(PEAKS_MAGIC);
        v.extend_from_slice(&PEAKS_VERSION.to_le_bytes());
        v.extend_from_slice(&self.per_second.to_le_bytes());
        v.extend_from_slice(&(self.values.len() as u32).to_le_bytes());
        for x in &self.values {
            v.extend_from_slice(&x.to_le_bytes());
        }
        v
    }

    /// Parses [`to_bytes`](Self::to_bytes) output; `None` for anything else (wrong magic,
    /// version, length or values over 32767), so a stale cache file is simply regenerated.
    pub fn from_bytes(b: &[u8]) -> Option<Peaks> {
        let u32_at = |i: usize| -> Option<u32> {
            Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?))
        };
        if b.get(0..4)? != PEAKS_MAGIC || u32_at(4)? != PEAKS_VERSION {
            return None;
        }
        let per_second = u32_at(8)?;
        let count = u32_at(12)? as usize;
        let body = b.get(16..)?;
        if per_second == 0 || body.len() != count.checked_mul(2)? {
            return None;
        }
        let values: Vec<u16> = body
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        if values.iter().any(|&x| x > 32767) {
            return None;
        }
        Some(Peaks { per_second, values })
    }
}

/// Geometry of a filmstrip sprite.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Filmstrip {
    /// Number of tiles, side by side in one row.
    pub tiles: u32,
    /// Width of one tile.
    pub tile_width: u32,
    /// Height of one tile.
    pub tile_height: u32,
    /// Tile `i` shows the frame at `i * interval_s`.
    pub interval_s: f64,
}

fn tool_limits() -> Limits {
    Limits {
        timeout: Some(TOOL_LIMIT),
        stall: None,
    }
}

fn run_tool(caps: &FfmpegCaps, args: &[String], mode: StdoutMode) -> Result<Vec<u16>, ExportError> {
    run_ffmpeg(&caps.path, args, mode, tool_limits(), None, &mut |_| {}).map(|f| f.peaks)
}

/// `<stem>.part.<ext>` beside `output`.
fn part_for(output: &Path, ext: &str) -> PathBuf {
    let stem = output
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "out".into());
    output.with_file_name(format!("{stem}.part.{ext}"))
}

fn nonempty(p: &Path) -> bool {
    std::fs::metadata(p).is_ok_and(|m| m.len() > 0)
}

fn audio_track(info: &ClipInfo, index: u32) -> Result<&TrackInfo, ExportError> {
    info.tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Audio)
        .nth(index as usize)
        .ok_or_else(|| ExportError::InvalidRequest(format!("audio track {index} does not exist")))
}

/// Thumbnail arguments.
pub(crate) fn thumbnail_args(input: &str, at_s: f64, width: u32, part: &str) -> Vec<String> {
    let mut a = base_args(false);
    a.extend(input_args((at_s > 0.0).then_some(at_s), input));
    a.extend(strs(&[
        "-map",
        "0:v:0",
        "-an",
        "-frames:v",
        "1",
        "-vf",
        &format!("scale={width}:-2:flags=lanczos"),
        "-q:v",
        JPEG_Q,
        "-update",
        "1",
        "-f",
        "image2",
        "-c:v",
        "mjpeg",
        part,
    ]));
    a
}

/// Writes one JPEG of the frame at `at_s`, `width` pixels wide (height keeps the aspect ratio,
/// even). If there is no frame at `at_s` (past the end), the first frame is used.
pub fn thumbnail(
    caps: &FfmpegCaps,
    input: &Path,
    at_s: f64,
    width: u32,
    output: &Path,
) -> Result<(), ExportError> {
    if width < 2 || !at_s.is_finite() {
        return Err(ExportError::InvalidRequest(
            "thumbnail width or time is invalid".into(),
        ));
    }
    let part = part_for(output, "jpg");
    let guard = PartFile(Some(part.clone()));
    let input = file_url(input)?;
    let url = file_url(&part)?;
    remove_with_retries(&part);
    let first = run_tool(
        caps,
        &thumbnail_args(&input, at_s, width, &url),
        StdoutMode::Null,
    );
    // Past the end FFmpeg gets no frame: it either writes nothing or fails to open the encoder.
    if at_s > 0.0 && !(first.is_ok() && nonempty(&part)) {
        if let Err(e) = &first {
            log::debug!("no thumbnail at {at_s} s ({e}), using the first frame");
        }
        remove_with_retries(&part);
        run_tool(
            caps,
            &thumbnail_args(&input, 0.0, width, &url),
            StdoutMode::Null,
        )?;
    } else {
        first?;
    }
    if !nonempty(&part) {
        return Err(ExportError::Ffmpeg {
            code: Some(0),
            stderr_tail: "FFmpeg produced no frame".into(),
        });
    }
    rename_with_retries(&part, output)?;
    guard.disarm();
    Ok(())
}

/// Track-extraction arguments. Local preview `.m4a` cache files are read straight from disk
/// (never uploaded), so `-movflags +faststart` is skipped to avoid a second full-file rewrite.
pub(crate) fn extract_args(input: &str, audio_index: u32, part: &str) -> Vec<String> {
    let mut a = base_args(false);
    a.extend(input_args(None, input));
    a.extend(strs(&[
        "-map",
        &format!("0:a:{audio_index}"),
        "-c",
        "copy",
        "-f",
        "mp4",
        part,
    ]));
    a
}

/// Stream-copies one audio track into its own `.m4a` (no re-encode), keeping its position in
/// time. `Ok(false)` and no file for an empty track.
pub fn extract_audio_track(
    caps: &FfmpegCaps,
    info: &ClipInfo,
    input: &Path,
    audio_index: u32,
    output: &Path,
) -> Result<bool, ExportError> {
    let t = audio_track(info, audio_index)?;
    if t.sample_count == 0 {
        return Ok(false);
    }
    let part = part_for(output, "m4a");
    let guard = PartFile(Some(part.clone()));
    remove_with_retries(&part);
    run_tool(
        caps,
        &extract_args(&file_url(input)?, audio_index, &file_url(&part)?),
        StdoutMode::Null,
    )?;
    rename_with_retries(&part, output)?;
    guard.disarm();
    Ok(true)
}

/// Waveform decode arguments.
pub(crate) fn peaks_args(input: &str, audio_index: u32) -> Vec<String> {
    let mut a = base_args(false);
    a.extend(input_args(None, input));
    a.extend(strs(&[
        "-map",
        &format!("0:a:{audio_index}"),
        "-vn",
        // Pad (or cut) the front so the first sample is at time 0 of the clip, from the real
        // timestamps of the decoded audio.
        "-af",
        "aresample=async=1:first_pts=0",
        "-ac",
        "1",
        "-ar",
        "8000",
        "-c:a",
        "pcm_s16le",
        "-f",
        "s16le",
        "pipe:1",
    ]));
    a
}

/// Decodes one audio track to mono 8 kHz and reduces it to 100 peaks per second (80 samples
/// each). Bucket 0 starts at time 0 of the clip. Empty for an empty track.
pub fn waveform_peaks(
    caps: &FfmpegCaps,
    info: &ClipInfo,
    input: &Path,
    audio_index: u32,
) -> Result<Peaks, ExportError> {
    let t = audio_track(info, audio_index)?;
    let mut peaks = Peaks {
        per_second: 100,
        values: Vec::new(),
    };
    if t.sample_count == 0 {
        return Ok(peaks);
    }
    peaks.values = run_tool(
        caps,
        &peaks_args(&file_url(input)?, audio_index),
        StdoutMode::Peaks,
    )?;
    Ok(peaks)
}

/// Filmstrip geometry and the keyframe step `k` for `max_tiles`.
pub(crate) fn filmstrip_layout(
    info: &ClipInfo,
    max_tiles: u32,
    tile_height: u32,
) -> Result<(Filmstrip, u32), ExportError> {
    let v = info
        .tracks
        .iter()
        .find(|t| t.kind == TrackKind::Video && t.sample_count > 0)
        .ok_or_else(|| ExportError::InvalidRequest("the clip has no video track".into()))?;
    let kf = &info.keyframe_times_s;
    if kf.is_empty() || max_tiles == 0 || tile_height < 2 || v.height == 0 {
        return Err(ExportError::InvalidRequest(
            "no keyframes, or an empty filmstrip was requested".into(),
        ));
    }
    let tile_height = even(f64::from(tile_height));
    let tile_width = even(f64::from(v.width) * f64::from(tile_height) / f64::from(v.height));
    let max_tiles = max_tiles.min((MAX_SPRITE_WIDTH / tile_width).max(1));
    let count = kf.len() as u32;
    let k = count.div_ceil(max_tiles);
    let tiles = count.div_ceil(k);
    let spacing = if count >= 2 {
        (kf[kf.len() - 1] - kf[0]) / f64::from(count - 1)
    } else {
        info.duration_s
    };
    Ok((
        Filmstrip {
            tiles,
            tile_width,
            tile_height,
            interval_s: spacing * f64::from(k),
        },
        k,
    ))
}

/// Filmstrip arguments.
pub(crate) fn filmstrip_args(input: &str, f: &Filmstrip, k: u32, part: &str) -> Vec<String> {
    let mut a = base_args(false);
    a.extend(strs(&["-skip_frame", "nokey"]));
    a.extend(input_args(None, input));
    let mut vf = Vec::new();
    if k > 1 {
        vf.push(format!("framestep={k}"));
    }
    vf.push(format!(
        "scale={}:{}:flags=bilinear",
        f.tile_width, f.tile_height
    ));
    vf.push(format!("tile={}x1", f.tiles));
    a.extend(strs(&[
        "-map",
        "0:v:0",
        "-an",
        "-vf",
        &vf.join(","),
        "-fps_mode",
        "passthrough",
        "-frames:v",
        "1",
        "-q:v",
        JPEG_Q,
        "-update",
        "1",
        "-f",
        "image2",
        "-c:v",
        "mjpeg",
        part,
    ]));
    a
}

/// One JPEG sprite with tiles side by side in one row; tile `i` shows the frame at
/// `i * interval_s`. Only keyframes are decoded, and every k-th is used so that
/// `tiles <= max_tiles`.
pub fn filmstrip(
    caps: &FfmpegCaps,
    info: &ClipInfo,
    input: &Path,
    max_tiles: u32,
    tile_height: u32,
    output: &Path,
) -> Result<Filmstrip, ExportError> {
    let (f, k) = filmstrip_layout(info, max_tiles, tile_height)?;
    let part = part_for(output, "jpg");
    let guard = PartFile(Some(part.clone()));
    remove_with_retries(&part);
    run_tool(
        caps,
        &filmstrip_args(&file_url(input)?, &f, k, &file_url(&part)?),
        StdoutMode::Null,
    )?;
    if !nonempty(&part) {
        return Err(ExportError::Ffmpeg {
            code: Some(0),
            stderr_tail: "FFmpeg produced no image".into(),
        });
    }
    rename_with_retries(&part, output)?;
    guard.disarm();
    Ok(f)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peaks_round_trip_and_rejects() {
        let p = Peaks {
            per_second: 100,
            values: vec![0, 1, 32767, 1234],
        };
        let b = p.to_bytes();
        assert_eq!(b.len(), 16 + 8);
        assert_eq!(Peaks::from_bytes(&b), Some(p.clone()));
        let empty = Peaks {
            per_second: 100,
            values: vec![],
        };
        assert_eq!(Peaks::from_bytes(&empty.to_bytes()), Some(empty));
        assert_eq!(Peaks::from_bytes(&b[..b.len() - 1]), None);
        let mut bad = b.clone();
        bad[4] = 2;
        assert_eq!(Peaks::from_bytes(&bad), None);
        let mut bad = b.clone();
        bad[0] = b'X';
        assert_eq!(Peaks::from_bytes(&bad), None);
        let mut bad = b.clone();
        bad[16] = 0xff;
        bad[17] = 0xff;
        assert_eq!(Peaks::from_bytes(&bad), None);
        assert_eq!(Peaks::from_bytes(&[]), None);
    }

    fn clip(keyframes: usize, w: u32, h: u32) -> ClipInfo {
        ClipInfo {
            duration_s: keyframes as f64,
            tracks: vec![TrackInfo {
                kind: TrackKind::Video,
                codec: "avc1".into(),
                name: "VideoHandler".into(),
                timescale: 60000,
                duration_s: keyframes as f64,
                start_offset_s: 0.0,
                width: w,
                height: h,
                sample_count: keyframes as u32 * 60,
                enabled: true,
                bytes: 1,
            }],
            meta_json: None,
            fps: 60.0,
            keyframe_times_s: (0..keyframes).map(|i| i as f64).collect(),
        }
    }

    #[test]
    fn filmstrip_geometry() {
        let (f, k) = filmstrip_layout(&clip(30, 1920, 1080), 12, 90).unwrap();
        assert_eq!(k, 3);
        assert_eq!(f.tiles, 10);
        assert_eq!((f.tile_width, f.tile_height), (160, 90));
        assert!((f.interval_s - 3.0).abs() < 1e-9);
        let (f, k) = filmstrip_layout(&clip(10, 1280, 720), 60, 72).unwrap();
        assert_eq!((k, f.tiles, f.tile_width), (1, 10, 128));
        assert!((f.interval_s - 1.0).abs() < 1e-9);
        // Odd tile height rounds to even.
        let (f, _) = filmstrip_layout(&clip(10, 1280, 720), 60, 71).unwrap();
        assert_eq!(f.tile_height % 2, 0);
        assert!(filmstrip_layout(&clip(10, 1280, 720), 0, 72).is_err());
        let args = filmstrip_args("file:C:\\a.mp4", &f, 3, "file:C:\\s.part.jpg");
        let vf = args[args.iter().position(|a| a == "-vf").unwrap() + 1].clone();
        assert!(vf.starts_with("framestep=3,scale="));
        assert!(args.windows(2).any(|w| w == ["-skip_frame", "nokey"]));
    }

    #[test]
    fn tool_args_follow_common_rules() {
        let sets = [
            thumbnail_args("file:C:\\a.mp4", 1.0, 480, "file:C:\\t.part.jpg"),
            extract_args("file:C:\\a.mp4", 2, "file:C:\\x.part.m4a"),
            peaks_args("file:C:\\a.mp4", 1),
        ];
        for a in &sets {
            assert_eq!(&a[..3], ["-hide_banner", "-nostdin", "-y"]);
            let i = a.iter().position(|x| x == "-i").unwrap();
            assert_eq!(&a[i - 2..i], ["-protocol_whitelist", "file,pipe"]);
            assert!(
                !a.iter()
                    .any(|x| x == "-shortest" || x.contains("make_zero"))
            );
        }
        assert!(sets[0].windows(2).any(|w| w == ["-ss", "1.000000"]));
        assert!(sets[1].windows(2).any(|w| w == ["-map", "0:a:2"]));
        assert!(sets[1].windows(2).any(|w| w == ["-c", "copy"]));
    }

    #[test]
    fn part_names() {
        assert_eq!(
            part_for(Path::new(r"C:\c\thumb.jpg"), "jpg"),
            Path::new(r"C:\c\thumb.part.jpg")
        );
    }
}
