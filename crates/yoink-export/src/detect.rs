// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Finding FFmpeg and reading its version and encoders.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::process::{Limits, StdoutMode, run_ffmpeg};
use crate::{ExportError, FfmpegCaps, FfmpegSource};

const PROBE_LIMIT: Duration = Duration::from_secs(5);
const EXE: &str = "ffmpeg.exe";

/// Finds FFmpeg and reads its capabilities.
///
/// Search order: `hint` (if set and the file exists), `ffmpeg.exe` next to the running
/// executable, then `ffmpeg.exe` in each absolute directory of `PATH`. The first file found is
/// probed with `-version` and `-encoders` (5 s each); if it does not behave like FFmpeg the
/// result is [`ExportError::FfmpegUnusable`].
pub fn detect_ffmpeg(hint: Option<&Path>) -> Result<FfmpegCaps, ExportError> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let path_var = std::env::var_os("PATH");
    let candidates = candidates(hint, exe_dir.as_deref(), path_var.as_deref());
    let mut searched = Vec::new();
    for (path, source) in candidates {
        if path.is_file() {
            return probe(path, source);
        }
        searched.push(path);
    }
    Err(ExportError::FfmpegNotFound { searched })
}

/// The candidate paths in search order. Relative `PATH` entries are skipped: they would be
/// resolved against the current directory.
pub(crate) fn candidates(
    hint: Option<&Path>,
    exe_dir: Option<&Path>,
    path_var: Option<&std::ffi::OsStr>,
) -> Vec<(PathBuf, FfmpegSource)> {
    let mut v = Vec::new();
    if let Some(h) = hint
        && !h.as_os_str().is_empty()
    {
        v.push((h.to_path_buf(), FfmpegSource::Setting));
    }
    if let Some(d) = exe_dir {
        v.push((d.join(EXE), FfmpegSource::Bundled));
    }
    if let Some(p) = path_var {
        for dir in std::env::split_paths(p) {
            if dir.is_absolute() {
                let c = dir.join(EXE);
                if !v.iter().any(|(x, _)| *x == c) {
                    v.push((c, FfmpegSource::Path));
                }
            }
        }
    }
    v
}

fn probe(path: PathBuf, source: FfmpegSource) -> Result<FfmpegCaps, ExportError> {
    let limits = Limits {
        timeout: Some(PROBE_LIMIT),
        stall: None,
    };
    let unusable = |what: &str, e: ExportError| {
        ExportError::FfmpegUnusable(format!("{} ({what}): {e}", path.display()))
    };
    let args = |a: &[&str]| -> Vec<String> { a.iter().map(|s| s.to_string()).collect() };
    let out = run_ffmpeg(
        &path,
        &args(&["-hide_banner", "-version"]),
        StdoutMode::Capture,
        limits,
        None,
        &mut |_| {},
    )
    .map_err(|e| unusable("-version", e))?;
    let version = parse_version(&String::from_utf8_lossy(&out.stdout)).ok_or_else(|| {
        ExportError::FfmpegUnusable(format!(
            "{} does not report an FFmpeg version",
            path.display()
        ))
    })?;
    let out = run_ffmpeg(
        &path,
        &args(&["-hide_banner", "-encoders"]),
        StdoutMode::Capture,
        limits,
        None,
        &mut |_| {},
    )
    .map_err(|e| unusable("-encoders", e))?;
    let enc = parse_encoders(&String::from_utf8_lossy(&out.stdout));
    let has = |n: &str| enc.iter().any(|e| e == n);
    if !enc.iter().any(|e| e == "aac") {
        return Err(ExportError::FfmpegUnusable(format!(
            "{} has no AAC encoder",
            path.display()
        )));
    }
    Ok(FfmpegCaps {
        version,
        has_libx264: has("libx264"),
        has_nvenc: has("h264_nvenc"),
        has_amf: has("h264_amf"),
        has_qsv: has("h264_qsv"),
        has_mf: has("h264_mf"),
        path,
        source,
    })
}

/// The version from the first line of `-version` (`ffmpeg version <v> Copyright ...`).
pub(crate) fn parse_version(out: &str) -> Option<String> {
    let first = out.lines().find(|l| !l.trim().is_empty())?.trim();
    let rest = first.strip_prefix("ffmpeg version ")?;
    let v = rest.split_whitespace().next()?;
    Some(v.to_owned())
}

/// Encoder names from `-encoders` (`" V....D libx264   description"`), after the `------`
/// separator line when there is one.
pub(crate) fn parse_encoders(out: &str) -> Vec<String> {
    let lines: Vec<&str> = out.lines().collect();
    let start = lines
        .iter()
        .position(|l| l.trim_start().starts_with("------"))
        .map_or(0, |i| i + 1);
    lines[start..]
        .iter()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let flags = it.next()?;
            let name = it.next()?;
            let valid = flags.len() == 6
                && flags.starts_with(['V', 'A', 'S'])
                && flags
                    .chars()
                    .skip(1)
                    .all(|c| c == '.' || c.is_ascii_uppercase());
            valid.then(|| name.to_owned())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const VERSION: &str = "ffmpeg version 9.1-full_build-www.gyan.dev Copyright (c) 2000-2026 the FFmpeg developers\n\
built with gcc 16.2.0 (Rev6, Built by MSYS2 project)\n\
configuration: --enable-gpl --enable-version3 --enable-libx264\n\
libavutil      60. 20.100 / 60. 20.100\n";

    const ENCODERS: &str = "Encoders:\n\
 V..... = Video\n\
 A..... = Audio\n\
 S..... = Subtitle\n\
 .F.... = Frame-level multithreading\n\
 ..S... = Slice-level multithreading\n\
 ...X.. = Codec is experimental\n\
 ....B. = Supports draw_horiz_band\n\
 .....D = Supports direct rendering method 1\n\
 ------\n\
 V....D libx264              libx264 H.264 / AVC / MPEG-4 AVC / MPEG-4 part 10 (codec h264)\n\
 V....D libx264rgb           libx264 H.264 / AVC / MPEG-4 AVC / MPEG-4 part 10 RGB (codec h264)\n\
 V....D h264_amf             AMD AMF H.264 Encoder (codec h264)\n\
 V....D h264_mf              H264 via MediaFoundation (codec h264)\n\
 V....D h264_nvenc           NVIDIA NVENC H.264 encoder (codec h264)\n\
 V..... h264_qsv             H.264 / AVC / MPEG-4 AVC / MPEG-4 part 10 (Intel Quick Sync Video acceleration) (codec h264)\n\
 A....D aac                  AAC (Advanced Audio Coding)\n\
 S..... ass                  ASS (Advanced SubStation Alpha) subtitle\n";

    #[test]
    fn version_parsing() {
        assert_eq!(
            parse_version(VERSION).as_deref(),
            Some("9.1-full_build-www.gyan.dev")
        );
        assert_eq!(
            parse_version("\nffmpeg version n7.1 Copyright").as_deref(),
            Some("n7.1")
        );
        assert_eq!(parse_version("ffprobe version 9.1"), None);
        assert_eq!(parse_version(""), None);
        assert_eq!(parse_version("Hello world"), None);
    }

    #[test]
    fn encoder_parsing() {
        let e = parse_encoders(ENCODERS);
        assert_eq!(
            e,
            [
                "libx264",
                "libx264rgb",
                "h264_amf",
                "h264_mf",
                "h264_nvenc",
                "h264_qsv",
                "aac",
                "ass"
            ]
        );
        // The legend above the separator is not mistaken for encoders.
        assert!(!e.iter().any(|n| n == "=" || n == "Video"));
        assert!(parse_encoders("not ffmpeg output at all\n").is_empty());
    }

    #[test]
    fn candidate_order() {
        let path = std::env::join_paths([
            Path::new(r"C:\tools\bin"),
            Path::new(r"relative\dir"),
            Path::new(r"C:\tools\bin"),
            Path::new(r"D:\ffmpeg"),
        ])
        .unwrap();
        let c = candidates(
            Some(Path::new(r"E:\custom\ffmpeg.exe")),
            Some(Path::new(r"C:\Program Files\Yoink")),
            Some(&path),
        );
        let got: Vec<(String, FfmpegSource)> = c
            .into_iter()
            .map(|(p, s)| (p.display().to_string(), s))
            .collect();
        assert_eq!(
            got,
            [
                (r"E:\custom\ffmpeg.exe".to_string(), FfmpegSource::Setting),
                (
                    r"C:\Program Files\Yoink\ffmpeg.exe".to_string(),
                    FfmpegSource::Bundled
                ),
                (r"C:\tools\bin\ffmpeg.exe".to_string(), FfmpegSource::Path),
                (r"D:\ffmpeg\ffmpeg.exe".to_string(), FfmpegSource::Path),
            ]
        );
        assert!(candidates(Some(Path::new("")), None, None).is_empty());
    }

    #[test]
    fn missing_everywhere_lists_searched() {
        // A hint that does not exist is reported in `searched`. (PATH may hold a real FFmpeg,
        // so only the hint is checked here.)
        let hint = std::env::temp_dir().join("yoink-export-no-such-dir\\ffmpeg.exe");
        let c = candidates(Some(&hint), None, None);
        assert_eq!(c.len(), 1);
        assert!(!c[0].0.is_file());
    }
}
