// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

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
