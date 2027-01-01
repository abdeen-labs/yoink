// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

//! The export's hardware tests: a real 20 s clip made with FFmpeg (needs ffmpeg.exe and
//! ffprobe.exe on PATH), exported through the same functions the commands call. Only the
//! structure of the results is checked (streams, codecs, sizes, durations); everything is
//! written under a temporary folder that is removed at the end. The clipboard is never used.

use super::*;
use crate::export::{Started, ffmpeg_runner};

/// A 20 s clip: `testsrc2` with noise, 1280x720 at 60 fps, at a high bitrate (so a 10 MB export
/// must encode), and three AAC tracks (sines at -30 dBFS).
fn make_clip(out: &Path) {
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    let mut cmd = std::process::Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error", "-y"])
        .args([
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=1280x720:rate=60,noise=alls=30:allf=t",
        ]);
    for f in [220, 440, 660] {
        cmd.args([
            "-f",
            "lavfi",
            "-i",
            &format!("sine=frequency={f}:sample_rate=48000,volume=-30dB"),
        ]);
    }
    cmd.args(["-map", "0:v", "-map", "1:a", "-map", "2:a", "-map", "3:a"])
        .args(["-t", "20", "-c:v", "libx264", "-preset", "ultrafast"])
        .args(["-crf", "30", "-g", "60", "-pix_fmt", "yuv420p"])
        .args(["-c:a", "aac", "-b:a", "128k", "-ac", "2"])
        .args([
            "-metadata:s:a:0",
            "title=Game",
            "-metadata:s:a:1",
            "title=Comms",
        ])
        .args(["-metadata:s:a:2", "title=Mic"])
        .arg(out);
    let status = cmd.status().expect("ffmpeg on PATH");
    assert!(status.success(), "ffmpeg failed for {}", out.display());
}

/// Streams of a file as ffprobe sees them: `(codec_type, codec_name)` and the duration.
fn probe(path: &Path) -> (Vec<(String, String)>, f64) {
    let out = std::process::Command::new("ffprobe")
        .args(["-v", "error"])
        .args([
            "-show_entries",
            "stream=codec_type,codec_name:format=duration",
        ])
        .args(["-of", "csv=p=0"])
        .arg(path)
        .output()
        .expect("ffprobe on PATH");
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let mut streams = Vec::new();
    let mut duration = 0.0;
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let parts: Vec<&str> = line.split(',').collect();
        match parts.as_slice() {
            [name, kind] => streams.push(((*kind).to_owned(), (*name).to_owned())),
            [d] => duration = d.parse().unwrap_or(0.0),
            _ => {}
        }
    }
    (streams, duration)
}

fn count(streams: &[(String, String)], kind: &str) -> usize {
    streams.iter().filter(|(k, _)| k == kind).count()
}

fn real_caps() -> FfmpegCaps {
    yoink_export::detect_ffmpeg(None).expect("ffmpeg on PATH")
}

fn tracks(muted: &[u32]) -> Vec<TrackMix> {
    (0..3)
        .map(|index| TrackMix {
            index,
            gain_db: 0.0,
            muted: muted.contains(&index),
        })
        .collect()
}

/// Export folders of `yoink_export::run` left in %TEMP% by this process.
fn work_dirs() -> Vec<String> {
    let prefix = format!("yoink-export-{}-", std::process::id());
    files_in(&std::env::temp_dir())
        .into_iter()
        .filter(|n| n.starts_with(&prefix))
        .collect()
}

fn ok_output(f: &FinishedEvent) -> (PathBuf, u64) {
    match f {
        FinishedEvent::Done {
            ok: true,
            output,
            bytes,
            ..
        } => (PathBuf::from(output), *bytes),
        other => panic!("export failed: {other:?}"),
    }
}

#[test]
#[ignore = "hardware"]
fn hw_exports() {
    let t = TempDir::new("hw-export");
    let clip = t
        .path()
        .join("clips")
        .join("Desktop")
        .join("Desktop 2026-12-17 21-04-33.mp4");
    let t0 = Instant::now();
    make_clip(&clip);
    let clip_bytes = std::fs::metadata(&clip).unwrap().len();
    assert!(
        clip_bytes > 20_000_000,
        "the clip must be too large for 10 MB: {clip_bytes}"
    );
    println!(
        "clip: {clip_bytes} bytes, made in {:.1} s",
        t0.elapsed().as_secs_f64()
    );
    let ex = Exporter::new(Library::new(t.paths()));
    let caps = real_caps();
    let dir = t.path().join("clips").join("Exports");
    let events = Arc::new(Collect::default());
    let mut finished = 0usize;
    let run = |a: StartArgs, finished: &mut usize| -> (Started, FinishedEvent) {
        let s = ex
            .start(caps.clone(), a, ffmpeg_runner(), None, events.clone())
            .unwrap();
        *finished += 1;
        let fin = events.wait_finished(*finished, Duration::from_secs(300));
        assert_eq!(fin.len(), *finished, "no finished event");
        (s, fin[*finished - 1].clone())
    };

    // 1. Full quality, no trim, default gains, separate tracks: the file is copied.
    let mut a = args(&clip, "full");
    a.preset = Preset::FullQuality { keep_tracks: true };
    let rows = ex
        .plans(
            &caps,
            PlansArgs {
                input: a.input.clone(),
                trim: None,
                crop: None,
                tracks: a.tracks.clone(),
                presets: vec![a.preset],
            },
        )
        .unwrap();
    assert!(rows[0].plan.as_ref().unwrap().file_copy, "{rows:?}");
    let (_, fin) = run(a, &mut finished);
    let (out, bytes) = ok_output(&fin);
    let (streams, d) = probe(&out);
    println!("full: {} bytes, {streams:?}, {d:.3} s", bytes);
    assert_eq!(out, dir.join("full.mp4"));
    assert_eq!(bytes, clip_bytes);
    assert_eq!(count(&streams, "video"), 1);
    assert_eq!(count(&streams, "audio"), 3);

    // 2. Full quality with a trim and the Comms track muted.
    let mut a = args(&clip, "full trim");
    a.preset = Preset::FullQuality { keep_tracks: true };
    a.trim = Some(TrimRange {
        in_s: 5.0,
        out_s: 12.0,
    });
    a.tracks = tracks(&[1]);
    let (_, fin) = run(a, &mut finished);
    let (out, bytes) = ok_output(&fin);
    let (streams, d) = probe(&out);
    println!("full trim: {bytes} bytes, {streams:?}, {d:.3} s");
    assert_eq!(count(&streams, "video"), 1);
    assert_eq!(count(&streams, "audio"), 2);
    // Copied video starts at the keyframe at or before 5 s (every second here).
    assert!((6.9..=7.2).contains(&d), "{d}");

    // 3. 10 MB: fits, one audio track, H.264; progress in order, never above 1.
    let before = events.progress.lock().unwrap().len();
    let mut a = args(&clip, "small");
    a.preset = Preset::TargetSize { bytes: 10_000_000 };
    let t1 = Instant::now();
    let (s, fin) = run(a, &mut finished);
    let (out, bytes) = ok_output(&fin);
    let (streams, d) = probe(&out);
    println!(
        "10 MB: {bytes} bytes in {:.1} s, {streams:?}, {d:.3} s",
        t1.elapsed().as_secs_f64()
    );
    assert!(bytes <= 10_000_000, "{bytes}");
    assert_eq!(std::fs::metadata(&out).unwrap().len(), bytes);
    assert_eq!(count(&streams, "video"), 1);
    assert_eq!(count(&streams, "audio"), 1);
    assert!(
        streams.contains(&("video".into(), "h264".into())),
        "{streams:?}"
    );
    let progress: Vec<ProgressEvent> = events.progress.lock().unwrap()[before..].to_vec();
    assert!(!progress.is_empty(), "no progress");
    assert!(progress.iter().all(|p| p.job == s.job));
    assert!(progress.iter().all(|p| (0.0..=1.0).contains(&p.fraction)));
    let mut stages: Vec<Stage> = Vec::new();
    for p in &progress {
        if stages.last() != Some(&p.stage) {
            stages.push(p.stage);
        }
    }
    println!("stages: {stages:?} ({} events)", progress.len());
    let rank = |s: &Stage| match s {
        Stage::Copying | Stage::Mixing => 0,
        Stage::Encoding { pass, .. } => *pass,
        Stage::Retrying { attempt, .. } => 10 + *attempt,
        Stage::Finishing => 100,
    };
    assert!(
        stages.windows(2).all(|w| rank(&w[0]) < rank(&w[1])),
        "stages out of order: {stages:?}"
    );
    assert_eq!(stages.last(), Some(&Stage::Finishing));
    // At most ten a second (stage changes aside).
    let span = progress
        .last()
        .map(|_| t1.elapsed().as_secs_f64())
        .unwrap_or(1.0);
    assert!(
        (progress.len() as f64) <= span * 10.0 + stages.len() as f64 + 2.0,
        "{} events in {span:.1} s",
        progress.len()
    );

    // 4. Cancel one second into a 10 MB export: nothing is left, and a new export starts at once.
    let mut a = args(&clip, "canceled");
    a.preset = Preset::TargetSize { bytes: 10_000_000 };
    let s = ex
        .start(caps.clone(), a, ffmpeg_runner(), None, events.clone())
        .unwrap();
    finished += 1;
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(ex.running(), Some(s.job));
    let tc = Instant::now();
    ex.cancel(s.job);
    let fin = events.wait_finished(finished, Duration::from_secs(30));
    println!("cancel: ended after {:?}", tc.elapsed());
    assert!(
        matches!(&fin[finished - 1], FinishedEvent::Failed { code, .. } if code == "canceled"),
        "{:?}",
        fin[finished - 1]
    );
    let names = files_in(&dir);
    println!("exports: {names:?}");
    assert!(
        !names.iter().any(|n| n.starts_with("canceled")),
        "{names:?}"
    );
    assert!(!names.iter().any(|n| n.contains(".part")), "{names:?}");
    assert!(work_dirs().is_empty(), "{:?}", work_dirs());
    // Right away: a new export (the same name, so it is also the collision case below).
    let mut a = args(&clip, "full");
    a.preset = Preset::FullQuality { keep_tracks: true };
    let (s, fin) = run(a, &mut finished);
    // 5. Name collision: `full.mp4` exists, so this one is `full (2).mp4`.
    let (out, _) = ok_output(&fin);
    assert_eq!(PathBuf::from(&s.output), dir.join("full (2).mp4"));
    assert_eq!(out, dir.join("full (2).mp4"));
    assert_eq!(
        std::fs::metadata(dir.join("full.mp4")).unwrap().len(),
        clip_bytes
    );

    let names = files_in(&dir);
    println!("exports at the end: {names:?}");
    assert_eq!(
        names,
        vec!["full (2).mp4", "full trim.mp4", "full.mp4", "small.mp4"]
    );
    assert!(work_dirs().is_empty());
    assert_eq!(ex.running(), None);
    drop(t);
}
