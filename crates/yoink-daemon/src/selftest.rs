// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! `yoinkd selftest clip`: run the pipeline for about 6 s, save a 5 s clip through the normal
//! save path, validate its structure with `yoink_mp4::read_clip_info`, delete it.
//!
//! Privacy: only container structure is read (track table, durations, metadata box); no pixel
//! or sample data is decoded or kept, and the clip is deleted unless `--keep` is given.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use yoink_mp4::{ClipInfo, TrackKind, read_clip_info};
use yoink_proto::clip::ClipMetadata;
use yoink_proto::settings::Settings;

use crate::logger;
use crate::pipeline::Pipeline;
use crate::saver::Saver;
use crate::supervisor::save_source;

/// Replay length of the self-test clip.
pub const SELFTEST_SECONDS: u32 = 5;
/// Ring fill to wait for before saving.
const FILL_WANTED_S: f32 = 5.5;
/// Longest wait for that fill.
const FILL_TIMEOUT: Duration = Duration::from_secs(20);
/// Allowed audio/video duration difference.
const AV_TOLERANCE_S: f64 = 0.050;

/// What the clip must look like.
#[derive(Clone, Debug, PartialEq)]
pub struct Expect {
    /// Requested seconds.
    pub seconds: u32,
    /// Encoded width.
    pub width: u32,
    /// Encoded height.
    pub height: u32,
    /// Frame rate.
    pub fps: u32,
}

/// One validation line: name and `Ok(detail)` or `Err(reason)`.
pub type Check = (&'static str, Result<String, String>);

/// Validates a clip's structure (pure; `info` from `read_clip_info`).
pub fn validate(info: &ClipInfo, e: &Expect) -> Vec<Check> {
    let mut out: Vec<Check> = Vec::new();
    let video: Vec<_> = info
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Video)
        .collect();
    let audio: Vec<_> = info
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Audio)
        .collect();
    let names: Vec<&str> = audio.iter().map(|t| t.name.as_str()).collect();
    out.push((
        "tracks",
        if video.len() == 1 && names == ["Game", "Comms", "Mic"] {
            Ok(format!("1 video, audio {names:?}"))
        } else {
            Err(format!("{} video, audio {names:?}", video.len()))
        },
    ));
    let Some(v) = video.first() else {
        return out;
    };
    let fps = e.fps.max(1) as f64;
    let max_s = e.seconds as f64 + 1.0 + 2.0 / fps;
    out.push((
        "video duration",
        if v.duration_s >= e.seconds as f64 - 1e-6 && v.duration_s <= max_s + 1e-6 {
            Ok(format!(
                "{:.3} s (allowed {}..{:.3})",
                v.duration_s, e.seconds, max_s
            ))
        } else {
            Err(format!(
                "{:.3} s, allowed {}..{:.3}",
                v.duration_s, e.seconds, max_s
            ))
        },
    ));
    for t in &audio {
        let check = if t.sample_count == 0 {
            Ok(format!(
                "{}: no audio frames (the writer stores an empty track; accepted)",
                t.name
            ))
        } else {
            let d = t.duration_s - v.duration_s;
            if d.abs() <= AV_TOLERANCE_S {
                Ok(format!(
                    "{}: {:.3} s ({:+.1} ms)",
                    t.name,
                    t.duration_s,
                    d * 1000.0
                ))
            } else {
                Err(format!(
                    "{}: {:.3} s differs from video by {:+.1} ms",
                    t.name,
                    t.duration_s,
                    d * 1000.0
                ))
            }
        };
        out.push(("audio duration", check));
    }
    out.push((
        "first keyframe",
        match info.keyframe_times_s.first() {
            Some(&k) if k.abs() < 1e-6 && v.start_offset_s.abs() < 1e-6 => {
                Ok(format!("at 0 ({} keyframes)", info.keyframe_times_s.len()))
            }
            Some(&k) => Err(format!(
                "at {k:.3} s, video starts at {:.3} s",
                v.start_offset_s
            )),
            None => Err("no keyframe".into()),
        },
    ));
    out.push((
        "video format",
        if v.width == e.width && v.height == e.height && (info.fps - fps).abs() < 0.5 {
            Ok(format!("{}x{} {:.2} fps", v.width, v.height, info.fps))
        } else {
            Err(format!(
                "{}x{} {:.2} fps, expected {}x{} {} fps",
                v.width, v.height, info.fps, e.width, e.height, e.fps
            ))
        },
    ));
    out.push((
        "metadata",
        match info
            .meta_json
            .as_deref()
            .map(serde_json::from_str::<ClipMetadata>)
        {
            Some(Ok(m)) if m.clip_id.len() == 36 && m.video.width == e.width => Ok(format!(
                "clip {} encoder \"{}\" requested {} s",
                m.clip_id, m.video.encoder, m.requested_seconds
            )),
            Some(Ok(m)) => Err(format!("unexpected content: {m:?}")),
            Some(Err(err)) => Err(format!("does not parse: {err}")),
            None => Err("missing".into()),
        },
    ));
    out
}

/// Runs the self-test. Returns the exit code (0 pass, 1 fail).
pub fn run(keep: bool) -> i32 {
    let _ = logger::install(None, true);
    logger::install_panic_hook();
    let dir = std::env::temp_dir().join(format!("yoink-selftest-{}", std::process::id()));
    let r = run_inner(&dir, keep);
    let ok = match &r {
        Ok(true) => {
            println!("selftest clip: PASS");
            true
        }
        Ok(false) => {
            println!("selftest clip: FAIL: see the checks above");
            false
        }
        Err(e) => {
            println!("selftest clip: FAIL: {e}");
            false
        }
    };
    if keep {
        println!("clip kept in {}", dir.display());
    } else if let Err(e) = remove_dir(&dir) {
        println!("warning: could not delete {}: {e}", dir.display());
    }
    if ok { 0 } else { 1 }
}

fn remove_dir(dir: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        r => r,
    }
}

fn run_inner(dir: &Path, keep: bool) -> Result<bool, String> {
    let mut settings = Settings::default();
    settings.replay.seconds = SELFTEST_SECONDS;
    settings.general.clips_dir = Some(dir.display().to_string());

    let pipeline = Pipeline::start(&settings, None, None).map_err(|e| format!("pipeline: {e}"))?;
    let info = pipeline.info().clone();
    println!(
        "pipeline: {}x{} @ {} fps, {} kbps, encoder \"{}\"",
        info.width, info.height, info.fps, info.bitrate_kbps, info.encoder
    );

    let started = Instant::now();
    loop {
        if let Some(e) = pipeline.failure() {
            pipeline.stop();
            return Err(format!("pipeline failed: {e}"));
        }
        if pipeline.ring().stats().seconds_filled >= FILL_WANTED_S {
            break;
        }
        if started.elapsed() > FILL_TIMEOUT {
            let s = pipeline.ring().stats();
            pipeline.stop();
            return Err(format!(
                "the ring reached only {:.2} s in {} s (gops {})",
                s.seconds_filled,
                FILL_TIMEOUT.as_secs(),
                s.gops
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    }

    let saver = Saver::new(dir.to_owned(), Box::new(|_| {}));
    saver.set_source(Some(save_source(&pipeline)));
    let saved = match saver.save("selftest") {
        Ok(h) => h
            .join()
            .map_err(|_| "the saver thread panicked".to_string())?,
        Err(e) => Err(crate::saver::SaveError {
            code: yoink_proto::ipc::ErrorCode::SaveFailed,
            message: format!("{e:?}"),
        }),
    };
    saver.set_source(None);
    let v = pipeline.video();
    let (submitted, repeated, dropped, encoded) = (
        v.submitted.load(Ordering::Relaxed),
        v.repeated.load(Ordering::Relaxed),
        v.dropped.load(Ordering::Relaxed),
        v.encoded.load(Ordering::Relaxed),
    );
    let t = Instant::now();
    pipeline.stop();
    println!(
        "frames: submitted {submitted} encoded {encoded} repeated {repeated} dropped {dropped}; \
         pipeline stop {} ms",
        t.elapsed().as_millis()
    );

    let saved = saved.map_err(|e| format!("save: {e}"))?;
    println!(
        "saved {:.3} s, {} bytes in {} ms",
        saved.duration_s, saved.bytes, saved.save_ms
    );
    let path = PathBuf::from(&saved.path);
    let clip = read_clip_info(&path).map_err(|e| format!("read_clip_info: {e}"));
    if !keep {
        let _ = std::fs::remove_file(&path);
    } else {
        println!("clip: {}", path.display());
    }
    let clip = clip?;
    let checks = validate(
        &clip,
        &Expect {
            seconds: SELFTEST_SECONDS,
            width: info.width,
            height: info.height,
            fps: info.fps,
        },
    );
    let mut ok = true;
    for (name, r) in &checks {
        match r {
            Ok(d) => println!("  ok    {name:<15} {d}"),
            Err(d) => {
                ok = false;
                println!("  FAIL  {name:<15} {d}");
            }
        }
    }
    Ok(ok)
}

#[cfg(test)]
mod tests {
    use super::*;
    use yoink_mp4::TrackInfo;

    fn track(kind: TrackKind, name: &str, dur: f64, samples: u32) -> TrackInfo {
        TrackInfo {
            kind,
            codec: if kind == TrackKind::Video {
                "avc1"
            } else {
                "mp4a"
            }
            .into(),
            name: name.into(),
            timescale: 48_000,
            duration_s: dur,
            start_offset_s: 0.0,
            width: if kind == TrackKind::Video { 1920 } else { 0 },
            height: if kind == TrackKind::Video { 1080 } else { 0 },
            sample_count: samples,
            enabled: true,
            bytes: 1,
        }
    }

    fn good() -> ClipInfo {
        let meta = crate::saver::build_metadata(
            &crate::saver::new_clip_id(),
            &Default::default(),
            5,
            &yoink_proto::clip::ClipVideo {
                width: 1920,
                height: 1080,
                fps: 60,
                ..Default::default()
            },
            None,
        );
        ClipInfo {
            duration_s: 5.5,
            tracks: vec![
                track(TrackKind::Video, "Video", 5.5, 330),
                track(TrackKind::Audio, "Game", 5.49, 258),
                track(TrackKind::Audio, "Comms", 5.51, 258),
                track(TrackKind::Audio, "Mic", 0.0, 0),
            ],
            meta_json: Some(serde_json::to_string(&meta).unwrap()),
            fps: 60.0,
            keyframe_times_s: vec![0.0, 1.0, 2.0],
        }
    }

    fn expect() -> Expect {
        Expect {
            seconds: 5,
            width: 1920,
            height: 1080,
            fps: 60,
        }
    }

    #[test]
    fn good_clip_passes() {
        let checks = validate(&good(), &expect());
        assert!(checks.iter().all(|(_, r)| r.is_ok()), "{checks:?}");
        assert!(
            checks
                .iter()
                .any(|(_, r)| r.as_ref().is_ok_and(|d| d.contains("empty track")))
        );
    }

    #[test]
    fn bad_clips_fail() {
        let fails = |c: ClipInfo| {
            validate(&c, &expect())
                .into_iter()
                .filter(|(_, r)| r.is_err())
                .count()
        };
        let mut c = good();
        c.tracks.swap(1, 2);
        assert_eq!(fails(c), 1);
        let mut c = good();
        c.tracks[0].duration_s = 4.9;
        assert!(fails(c) >= 1);
        let mut c = good();
        c.tracks[0].duration_s = 6.1;
        assert!(fails(c) >= 1);
        let mut c = good();
        c.tracks[1].duration_s = 5.43;
        assert_eq!(fails(c), 1);
        let mut c = good();
        c.keyframe_times_s = vec![0.5];
        assert_eq!(fails(c), 1);
        let mut c = good();
        c.fps = 30.0;
        assert_eq!(fails(c), 1);
        let mut c = good();
        c.meta_json = Some("[]".into());
        assert_eq!(fails(c), 1);
        let mut c = good();
        c.tracks.remove(0);
        assert_eq!(fails(c), 1);
    }
}
