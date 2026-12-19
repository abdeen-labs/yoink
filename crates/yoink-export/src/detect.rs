// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Finding FFmpeg and reading its version and encoders.
//!
//! The window's search also looks at the `PATH` Windows holds now (D-45), so an FFmpeg
//! installed while the recorder runs is found by `Check again` without restarting anything.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::process::{Limits, StdoutMode, run_ffmpeg};
use crate::winpath;
use crate::{ExportError, FfmpegCaps, FfmpegSource};

const PROBE_LIMIT: Duration = Duration::from_secs(5);
const EXE: &str = "ffmpeg.exe";

/// Finds FFmpeg and reads its capabilities.
///
/// Search order: `hint` (if set and the file exists), `ffmpeg.exe` next to the running
/// executable, `ffmpeg.exe` in each absolute directory of this process's `PATH`, then (D-45)
/// in each absolute directory of the `PATH` Windows holds now: the machine's `Path` from the
/// registry followed by the user's, `%NAME%` references expanded. The registry is read only
/// when none of the earlier places has the file. Directories already searched are not searched
/// twice (compared case-insensitively, ignoring a trailing backslash). The first file found is
/// probed with `-version` and `-encoders` (5 s each); if it does not behave like FFmpeg the
/// result is [`ExportError::FfmpegUnusable`]. When no file is found,
/// [`ExportError::FfmpegNotFound`] lists every place looked at, in order.
pub fn detect_ffmpeg(hint: Option<&Path>) -> Result<FfmpegCaps, ExportError> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let path_var = std::env::var_os("PATH");
    let mut searched = Vec::new();

    let first = candidates(hint, exe_dir.as_deref(), path_var.as_deref(), None, None);
    let already = first.len();
    if let Some(found) = first_file(first, &mut searched) {
        return probe(found.0, found.1);
    }

    // Nothing so far: look at the PATH a newly started program would get. The candidate list
    // with the registry values starts with exactly the entries searched above.
    let reg = winpath::registry_path();
    let all = candidates(
        hint,
        exe_dir.as_deref(),
        path_var.as_deref(),
        reg.machine.as_deref(),
        reg.user.as_deref(),
    );
    let rest = all.into_iter().skip(already).collect();
    if let Some(found) = first_file(rest, &mut searched) {
        return probe(found.0, found.1);
    }
    Err(ExportError::FfmpegNotFound { searched })
}

/// The first candidate that is a file; the others before it are added to `searched`.
fn first_file(
    list: Vec<(PathBuf, FfmpegSource)>,
    searched: &mut Vec<PathBuf>,
) -> Option<(PathBuf, FfmpegSource)> {
    for (path, source) in list {
        if path.is_file() {
            return Some((path, source));
        }
        searched.push(path);
    }
    None
}

/// The candidate paths in search order: `hint`, next to the executable, this process's `PATH`
/// (`path_var`), then the registry's machine and user `Path` values (already expanded).
///
/// Relative entries are skipped: they would be resolved against the current directory. Empty
/// entries are skipped and double quotes are removed (as Windows does). An entry from the
/// registry that still holds a `%` was not expanded and is skipped. A directory already listed
/// is not listed again (compared case-insensitively, ignoring trailing separators).
pub(crate) fn candidates(
    hint: Option<&Path>,
    exe_dir: Option<&Path>,
    path_var: Option<&OsStr>,
    machine_path: Option<&OsStr>,
    user_path: Option<&OsStr>,
) -> Vec<(PathBuf, FfmpegSource)> {
    let mut v: Vec<(PathBuf, FfmpegSource)> = Vec::new();
    let mut keys: Vec<String> = Vec::new();
    if let Some(h) = hint
        && !h.as_os_str().is_empty()
    {
        keys.push(file_key(h));
        v.push((h.to_path_buf(), FfmpegSource::Setting));
    }
    if let Some(d) = exe_dir {
        keys.push(dir_key(d));
        v.push((d.join(EXE), FfmpegSource::Bundled));
    }
    let lists = [(path_var, false), (machine_path, true), (user_path, true)];
    for (list, from_registry) in lists {
        let Some(list) = list else { continue };
        for dir in std::env::split_paths(list) {
            if !dir.is_absolute() {
                continue;
            }
            if from_registry && dir.as_os_str().to_string_lossy().contains('%') {
                continue;
            }
            let key = dir_key(&dir);
            if keys.contains(&key) {
                continue;
            }
            keys.push(key);
            v.push((dir.join(EXE), FfmpegSource::Path));
        }
    }
    v
}

/// The comparison key of `ffmpeg.exe` in `dir`: lower case, trailing separators ignored.
fn dir_key(dir: &Path) -> String {
    let s = dir.as_os_str().to_string_lossy().to_lowercase();
    format!("{}\\{EXE}", s.trim_end_matches(['\\', '/']))
}

/// The comparison key of a file path, matching [`dir_key`] for `ffmpeg.exe`.
fn file_key(file: &Path) -> String {
    match (file.parent(), file.file_name()) {
        (Some(p), Some(n)) if n.eq_ignore_ascii_case(EXE) && !p.as_os_str().is_empty() => {
            dir_key(p)
        }
        _ => file.as_os_str().to_string_lossy().to_lowercase(),
    }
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
    let ver_args = args(&["-hide_banner", "-version"]);
    let enc_args = args(&["-hide_banner", "-encoders"]);
    // Run `-version` and `-encoders` in parallel to halve cold FFmpeg probe latency.
    let (ver_out, enc_out) = std::thread::scope(|s| {
        let enc_task = s.spawn(|| {
            run_ffmpeg(
                &path,
                &enc_args,
                StdoutMode::Capture,
                limits,
                None,
                &mut |_| {},
            )
        });
        let ver = run_ffmpeg(
            &path,
            &ver_args,
            StdoutMode::Capture,
            limits,
            None,
            &mut |_| {},
        );
        let enc = enc_task
            .join()
            .unwrap_or_else(|_| Err(ExportError::FfmpegUnusable("encoder probe panicked".into())));
        (ver, enc)
    });
    let out = ver_out.map_err(|e| unusable("-version", e))?;
    let version = parse_version(&String::from_utf8_lossy(&out.stdout)).ok_or_else(|| {
        ExportError::FfmpegUnusable(format!(
            "{} does not report an FFmpeg version",
            path.display()
        ))
    })?;
    let out = enc_out.map_err(|e| unusable("-encoders", e))?;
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
            None,
            None,
        );
        eq(
            shown(c),
            &[
                (r"E:\custom\ffmpeg.exe", FfmpegSource::Setting),
                (r"C:\Program Files\Yoink\ffmpeg.exe", FfmpegSource::Bundled),
                (r"C:\tools\bin\ffmpeg.exe", FfmpegSource::Path),
                (r"D:\ffmpeg\ffmpeg.exe", FfmpegSource::Path),
            ],
        );
        assert!(candidates(Some(Path::new("")), None, None, None, None).is_empty());
    }

    fn shown(c: Vec<(PathBuf, FfmpegSource)>) -> Vec<(String, FfmpegSource)> {
        c.into_iter()
            .map(|(p, s)| (p.display().to_string(), s))
            .collect()
    }

    fn eq(got: Vec<(String, FfmpegSource)>, want: &[(&str, FfmpegSource)]) {
        let want: Vec<(String, FfmpegSource)> =
            want.iter().map(|(p, s)| (p.to_string(), *s)).collect();
        assert_eq!(got, want);
    }

    #[test]
    fn candidate_order_with_registry() {
        let process = OsStr::new(r"C:\Tools\bin;relative\dir;D:\ffmpeg\");
        let machine = OsStr::new(
            r#"c:\tools\BIN\;;C:\Windows;"C:\Program Files\Quoted";"C:\semi;colon";%NOPE%\bin;.\here;E:\Custom"#,
        );
        let user = OsStr::new(
            r#"d:\FFMPEG;C:\WINDOWS\;;C:\Users\me\AppData\Local\FFmpeg\bin;"c:\program files\quoted\""#,
        );
        let c = candidates(
            Some(Path::new(r"E:\custom\ffmpeg.exe")),
            Some(Path::new(r"C:\Program Files\Yoink")),
            Some(process),
            Some(machine),
            Some(user),
        );
        eq(
            shown(c),
            &[
                (r"E:\custom\ffmpeg.exe", FfmpegSource::Setting),
                (r"C:\Program Files\Yoink\ffmpeg.exe", FfmpegSource::Bundled),
                // Process PATH: the relative entry is skipped.
                (r"C:\Tools\bin\ffmpeg.exe", FfmpegSource::Path),
                (r"D:\ffmpeg\ffmpeg.exe", FfmpegSource::Path),
                // Machine Path: `c:\tools\BIN\` is a duplicate (case, trailing backslash), the
                // empty, `%NOPE%` and relative entries are skipped, quotes are removed, and
                // `E:\Custom` is the hint's directory.
                (r"C:\Windows\ffmpeg.exe", FfmpegSource::Path),
                (r"C:\Program Files\Quoted\ffmpeg.exe", FfmpegSource::Path),
                (r"C:\semi;colon\ffmpeg.exe", FfmpegSource::Path),
                // User Path: only the new directory remains.
                (
                    r"C:\Users\me\AppData\Local\FFmpeg\bin\ffmpeg.exe",
                    FfmpegSource::Path,
                ),
            ],
        );
    }

    #[test]
    fn registry_values_alone_and_root_dirs() {
        // Registry values without anything else; a drive root with and without a backslash.
        let c = candidates(
            None,
            None,
            None,
            Some(OsStr::new(r"C:\;C:\")),
            Some(OsStr::new(r"%USERPROFILE%\bin;c:\")),
        );
        eq(shown(c), &[(r"C:\ffmpeg.exe", FfmpegSource::Path)]);
        assert!(
            candidates(
                None,
                None,
                None,
                Some(OsStr::new("")),
                Some(OsStr::new(";;"))
            )
            .is_empty()
        );
    }

    #[test]
    fn missing_everywhere_lists_searched() {
        // A hint that does not exist is reported in `searched`. (PATH may hold a real FFmpeg,
        // so only the hint is checked here.)
        let hint = std::env::temp_dir().join("yoink-export-no-such-dir\\ffmpeg.exe");
        let c = candidates(Some(&hint), None, None, None, None);
        assert_eq!(c.len(), 1);
        let mut searched = Vec::new();
        assert!(first_file(c, &mut searched).is_none());
        assert_eq!(searched, [hint]);
    }
}
