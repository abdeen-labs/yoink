// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

//! The editor's hardware test: a real clip made with FFmpeg (needs ffmpeg.exe and ffprobe.exe
//! on PATH).

use super::*;

/// A 4 s clip: `testsrc2` 640x360 at 30 fps and three AAC tracks from `sources` (lavfi audio
/// graphs, at -30 dBFS or lower).
fn make_clip(out: &Path, sources: [&str; 3]) {
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    let mut cmd = std::process::Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error", "-y"])
        .args(["-f", "lavfi", "-i", "testsrc2=size=640x360:rate=30"]);
    for s in sources {
        cmd.args(["-f", "lavfi", "-i", s]);
    }
    cmd.args(["-map", "0:v", "-map", "1:a", "-map", "2:a", "-map", "3:a"])
        .args([
            "-t", "4", "-c:v", "libx264", "-g", "30", "-pix_fmt", "yuv420p",
        ])
        .args(["-c:a", "aac", "-b:a", "96k", "-ac", "2"])
        .arg(out);
    let status = cmd.status().expect("ffmpeg on PATH");
    assert!(status.success(), "ffmpeg failed for {}", out.display());
}

/// `(codec, duration)` of the first audio stream as ffprobe sees it.
fn probe_audio(path: &Path) -> (String, f64) {
    let out = std::process::Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "a:0"])
        .args(["-show_entries", "stream=codec_name:format=duration"])
        .args(["-of", "default=noprint_wrappers=1"])
        .arg(path)
        .output()
        .expect("ffprobe on PATH");
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let field = |k: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(&format!("{k}=")))
            .unwrap_or_default()
            .trim()
            .to_owned()
    };
    (
        field("codec_name"),
        field("duration").parse().unwrap_or(0.0),
    )
}

#[test]
#[ignore = "hardware"]
fn hw_audio_and_peaks() {
    let t = TempDir::new("hw");
    let clips = t.path().join("clips");
    let tones = clips
        .join("Desktop")
        .join("Desktop 2026-12-17 21-04-33.mp4");
    let quiet = t.path().join("outside").join("quiet.mp4");
    let sine = |f: u32| format!("sine=frequency={f}:sample_rate=48000,volume=-30dB");
    make_clip(&tones, [&sine(220), &sine(440), &sine(660)]);
    make_clip(
        &quiet,
        [
            &sine(220),
            "anullsrc=channel_layout=stereo:sample_rate=48000",
            &sine(660),
        ],
    );

    let lib = Library::new(t.paths());
    let editor = Editor::new(Arc::clone(&lib));
    let rt = rt();
    rt.block_on(async {
        let open = editor.open(tones.clone()).await.unwrap();
        assert!(open.ffmpeg);
        assert!(open.in_library);
        assert_eq!(open.tracks.len(), 3);
        let duration = open.duration_s;
        println!("clip: {duration:.3} s, tracks {:?}", open.tracks);

        // Three .m4a files, AAC, the clip's duration.
        let t0 = std::time::Instant::now();
        let mut files = Vec::new();
        for k in 0..3 {
            let f = editor.audio(tones.clone(), k).await.unwrap().unwrap();
            assert!(f.starts_with(t.paths().audio_cache_dir()));
            let (codec, d) = probe_audio(&f);
            println!("track {k}: {} {codec} {d:.3} s", f.display());
            assert_eq!(codec, "aac");
            assert!((d - duration).abs() < 0.1, "{d} vs {duration}");
            files.push(f);
        }
        println!("audio: three tracks in {:?}", t0.elapsed());
        assert_eq!(editor.runs(), 3);
        // A second call runs no FFmpeg.
        for k in 0..3 {
            assert_eq!(
                editor.audio(tones.clone(), k).await.unwrap().unwrap(),
                files[k as usize]
            );
        }
        assert_eq!(editor.runs(), 3, "a cached track was extracted again");
        // Two requests at once share one job.
        let spawn = |k: u32| {
            let e = Arc::clone(&editor);
            let p = quiet.clone();
            tokio::spawn(async move { e.audio(p, k).await })
        };
        let (x, y) = (spawn(0), spawn(0));
        assert_eq!(x.await.unwrap().unwrap(), y.await.unwrap().unwrap());
        assert_eq!(
            editor.runs(),
            4,
            "a request did not wait for the running job"
        );

        // Peaks: 100 per second for the whole clip; tones are not zero, silence is.
        let expected = duration * 100.0;
        for k in 0..3 {
            let p = editor.peaks(tones.clone(), k).await.unwrap();
            let n = p.values.len() as f64;
            let max = p.values.iter().copied().max().unwrap_or(0);
            println!(
                "peaks {k}: {} values (expected {expected:.0}), max {max}",
                p.values.len()
            );
            assert_eq!(p.per_second, 100);
            assert!((n - expected).abs() <= expected * 0.01, "{n} vs {expected}");
            // `sine` peaks at 1/8 (-18 dBFS); 30 dB lower is -48 dBFS, about 130 of 32767.
            assert!(max > 50 && max < 300, "{max}");
        }
        let silent = editor.peaks(quiet.clone(), 1).await.unwrap();
        println!(
            "silent track: {} values, max {:?}",
            silent.values.len(),
            silent.values.iter().max()
        );
        assert!(!silent.values.is_empty());
        assert!(silent.values.iter().all(|&v| v == 0));
        let runs = editor.runs();
        editor.peaks(tones.clone(), 0).await.unwrap();
        assert_eq!(editor.runs(), runs, "cached peaks were made again");
    });

    // A new library and editor (a new window) reuse the cache.
    let lib2 = Library::new(t.paths());
    let editor2 = Editor::new(lib2);
    rt.block_on(async {
        for k in 0..3 {
            editor2.audio(tones.clone(), k).await.unwrap().unwrap();
            editor2.peaks(tones.clone(), k).await.unwrap();
        }
    });
    assert_eq!(editor2.runs(), 0);
}

/// Runs FFmpeg and returns what it wrote to its output.
fn ffmpeg(args: &[&str]) -> Vec<u8> {
    let out = std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .args(args)
        .output()
        .expect("ffmpeg on PATH");
    // The sound of the synthetic clips is not AAC, which FFmpeg says and passes over.
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

/// Every frame of `file` after `filter`, 32x32 gray.
fn frames(file: &Path, filter: &str) -> Vec<Vec<u8>> {
    let vf = format!("{filter}scale=32:32,format=gray");
    let raw = ffmpeg(&[
        "-i",
        file.to_str().unwrap(),
        "-map",
        "0:v:0",
        "-vf",
        &vf,
        "-fps_mode",
        "passthrough",
        "-f",
        "rawvideo",
        "pipe:1",
    ]);
    raw.chunks(32 * 32).map(<[u8]>::to_vec).collect()
}

fn difference(a: &[u8], b: &[u8]) -> f64 {
    let sum: u32 = a
        .iter()
        .zip(b)
        .map(|(a, b)| u32::from(a.abs_diff(*b)))
        .sum();
    f64::from(sum) / a.len() as f64
}

/// A crop with a trim saved into a clip with a picture that can be decoded: the same pictures as
/// in the clip before, cropped, each at its time, over an older crop-free copy and as a new clip.
#[test]
#[ignore = "hardware"]
fn hw_crop_saved() {
    let t = TempDir::new("hw-crop");
    let id = "5b0c7f2e-1d3a-4c5b-9e8f-0a1b2c3d4e65";
    let (lib, editor, file) = trimmed_clip(&t, id);
    let exporter = Exporter::new(Arc::clone(&lib));
    // The 60 pictures of the synthetic clip become moving ones.
    let moving = t.path().join("moving.mp4");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=1920x1080:rate=30:duration=2",
        "-c:v",
        "libx264",
        "-preset",
        "veryfast",
        "-b:v",
        "20M",
        "-pix_fmt",
        "yuv420p",
        "-bf",
        "0",
        "-g",
        "30",
        "-video_track_timescale",
        "30000",
        "-use_editlist",
        "0",
        moving.to_str().unwrap(),
    ]);
    let mut whole = Vec::new();
    yoink_mp4::replace_video(&file, &moving, 0.0, 2.0, &meta(id, &STD_TRACKS), &mut whole).unwrap();
    std::fs::write(&file, &whole).unwrap();
    lib.scan.forget(&file);
    let source = t.path().join("source.mp4");
    std::fs::write(&source, &whole).unwrap();
    let cropped = frames(&source, "crop=608:1080:656:0,");
    assert_eq!(cropped.len(), 60);

    let caps = yoink_export::detect_ffmpeg(None).unwrap();
    let edits = Edits {
        trim: Some(LAST),
        crop: Some(MIDDLE),
    };
    for as_new in [true, false] {
        let mut seen = Vec::new();
        let t0 = std::time::Instant::now();
        let clip = editor
            .save_clip(&exporter, Some(&caps), &file, edits, as_new, &mut |p| {
                seen.push(p.fraction);
            })
            .unwrap();
        println!("saved in {:?}, {} reports", t0.elapsed(), seen.len());
        assert!(seen.is_sorted() && !seen.is_empty(), "{seen:?}");
        assert_eq!((clip.width, clip.height), (608, 1080));
        assert!((clip.duration_s - 0.6).abs() < 1e-3, "{}", clip.duration_s);
        let path = Path::new(&clip.path);
        let open = editor.open_blocking(path).unwrap();
        assert!(open.can_save);
        assert_eq!((open.edit.trim, open.edit.crop), (None, None));
        assert_eq!(open.edit.tracks[1].gain_db, -6.0);
        // The pictures from 1.2 s on, and not their neighbors.
        let got = frames(path, "");
        assert_eq!(got.len(), 18);
        for (i, g) in got.iter().enumerate() {
            let at = |k: usize| difference(g, &cropped[k]);
            let right = at(36 + i);
            assert!(right < 3.0, "picture {i}: {right}");
            assert!(
                right < at(35 + i) && (i == 17 || right < at(37 + i)),
                "picture {i}"
            );
        }
        // It can be edited and saved again.
        let p = editor.save_plan(
            path,
            only_trim(Trim {
                in_s: 0.0,
                out_s: 0.5,
            }),
        );
        assert!(p.unwrap().changes);
    }
    assert_eq!(lib.list().clips.len(), 2);
    assert_eq!(parts_in(file.parent().unwrap()), 0);

    // Canceled from the start: nothing changes.
    let bytes = std::fs::read(&file).unwrap();
    let e = editor
        .save_clip(
            &exporter,
            Some(&caps),
            &file,
            Edits {
                trim: None,
                crop: Some(Crop {
                    x: 0,
                    y: 0,
                    width: 320,
                    height: 320,
                }),
            },
            false,
            &mut |p| exporter.cancel(p.job),
        )
        .unwrap_err();
    assert_eq!(e.code, "canceled");
    assert!(std::fs::read(&file).unwrap() == bytes);
    assert_eq!(parts_in(file.parent().unwrap()), 0);
}
