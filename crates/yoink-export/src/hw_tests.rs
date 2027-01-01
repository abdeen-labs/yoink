// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

//! FFmpeg tests (`#[ignore = "hardware"]`). Run with
//! `cargo test -p yoink-export -- --ignored --nocapture`. They skip with a message when FFmpeg
//! is not on `PATH`.
//!
//! The test clip is made by FFmpeg itself: 10 s of 1280x720 at 60 fps, H.264 with a keyframe
//! every second and no B-frames, noisy `testsrc2` at about 8 Mbps, and three stereo AAC tracks
//! Game (440 Hz), Comms (660 Hz) and Mic (880 Hz, starting 0.25 s late). A two-frame white flash
//! at 4.5 s (not a keyframe) and a 3 ms click in the Game track at the same time serve as sync
//! marks.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};

use yoink_mp4::{ClipInfo, TrackKind, read_clip_info};

use crate::process::SPAWNED_PIDS;
use crate::runner::test_hooks::FIRST_ATTEMPT_SCALE;
use crate::{
    CropRect, ExportError, ExportRequest, ExportResult, FfmpegCaps, Preset, Progress, Stage,
    TrackMix, TrimRange,
};

const FLASH_S: f64 = 4.5;
const TONE: f64 = 0.2;
const CLICK: f64 = 0.75;
const MIC_DELAY_S: f64 = 0.25;

/// FFmpeg tests run one at a time: they share the CPU and check for leftover temp folders.
static LOCK: Mutex<()> = Mutex::new(());

struct Env {
    caps: FfmpegCaps,
    dir: PathBuf,
    clip: PathBuf,
    info: ClipInfo,
    _guard: MutexGuard<'static, ()>,
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
        assert_no_work_dirs();
    }
}

/// Our temp folders (`yoink-export-<pid>-...`) still present.
fn work_dirs() -> Vec<PathBuf> {
    let prefix = format!("yoink-export-{}-", std::process::id());
    std::fs::read_dir(std::env::temp_dir())
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter(|e| e.file_name().to_string_lossy().starts_with(&prefix))
                .map(|e| e.path())
                .collect()
        })
        .unwrap_or_default()
}

fn assert_no_work_dirs() {
    let left = work_dirs();
    assert!(left.is_empty(), "temporary folders left: {left:?}");
}

/// Makes the test clip in `dir`.
fn source_clip(caps: &FfmpegCaps, dir: &Path) -> PathBuf {
    {
        let clip = dir.join("source.mp4");
        let video = format!(
            "testsrc2=size=1280x720:rate=60:duration=10,noise=alls=24:allf=t,\
             drawbox=x=0:y=0:w=iw:h=ih:color=white:t=fill:enable='between(n,{},{})'",
            (FLASH_S * 60.0) as u32,
            (FLASH_S * 60.0) as u32 + 1
        );
        let tone = |f: u32, click: bool| {
            let e = if click {
                format!(
                    "{TONE}*sin(2*PI*{f}*t)+if(between(t,{FLASH_S},{}),{CLICK},0)",
                    FLASH_S + 0.003
                )
            } else {
                format!("{TONE}*sin(2*PI*{f}*t)")
            };
            format!("aevalsrc='{e}|{e}':s=48000:d=10")
        };
        let delay = MIC_DELAY_S.to_string();
        let mut args: Vec<String> = [
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            &video,
            "-f",
            "lavfi",
            "-i",
            &tone(440, true),
            "-f",
            "lavfi",
            "-i",
            &tone(660, false),
            "-itsoffset",
            &delay,
            "-f",
            "lavfi",
            "-i",
            &tone(880, false),
            "-map",
            "0:v",
            "-map",
            "1:a",
            "-map",
            "2:a",
            "-map",
            "3:a",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-profile:v",
            "high",
            "-pix_fmt",
            "yuv420p",
            "-b:v",
            "8M",
            "-maxrate",
            "8M",
            "-bufsize",
            "8M",
            "-g",
            "60",
            "-keyint_min",
            "60",
            "-sc_threshold",
            "0",
            "-bf",
            "0",
            "-colorspace",
            "bt709",
            "-color_primaries",
            "bt709",
            "-color_trc",
            "bt709",
            "-color_range",
            "tv",
            "-c:a",
            "aac",
            "-b:a",
            "160k",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        for (k, n) in ["Game", "Comms", "Mic"].iter().enumerate() {
            args.extend([
                format!("-metadata:s:a:{k}"),
                format!("title={n}"),
                format!("-metadata:s:a:{k}"),
                format!("handler_name={n}"),
            ]);
        }
        args.push(clip.to_string_lossy().into_owned());
        let out = Command::new(&caps.path).args(&args).output().unwrap();
        assert!(
            out.status.success(),
            "making the test clip failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        clip
    }
}

/// Sets up a test, or returns None (with a message) when FFmpeg is missing.
fn env(name: &str) -> Option<Env> {
    let guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let caps = match crate::detect_ffmpeg(None) {
        Ok(c) => c,
        Err(e) => {
            println!("SKIP {name}: FFmpeg not found on PATH ({e})");
            return None;
        }
    };
    let dir = std::env::temp_dir().join(format!("yoink-export-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let clip = source_clip(&caps, &dir);
    let info = read_clip_info(&clip).unwrap();
    Some(Env {
        caps,
        dir,
        clip,
        info,
        _guard: guard,
    })
}

fn all_tracks() -> Vec<TrackMix> {
    (0..3)
        .map(|index| TrackMix {
            index,
            gain_db: 0.0,
            muted: false,
        })
        .collect()
}

impl Env {
    fn req(
        &self,
        out: &str,
        preset: Preset,
        trim: Option<(f64, f64)>,
        tracks: Vec<TrackMix>,
    ) -> ExportRequest {
        ExportRequest {
            input: self.clip.clone(),
            output: self.dir.join(out),
            trim: trim.map(|(in_s, out_s)| TrimRange { in_s, out_s }),
            crop: None,
            tracks,
            preset,
        }
    }

    fn run_with(
        &self,
        caps: &FfmpegCaps,
        r: &ExportRequest,
        cancel_at: Option<f32>,
    ) -> (Result<ExportResult, ExportError>, Vec<Progress>) {
        let cancel = AtomicBool::new(false);
        let mut seen = Vec::new();
        let t = std::time::Instant::now();
        let res = crate::run(
            &self.info,
            r,
            caps,
            &mut |p| {
                if cancel_at.is_some_and(|c| p.fraction >= c) {
                    cancel.store(true, Ordering::Relaxed);
                }
                seen.push(p);
            },
            &cancel,
        );
        println!(
            "  run {:?} took {:.2} s, {} progress reports",
            r.output.file_name().unwrap_or_default(),
            t.elapsed().as_secs_f64(),
            seen.len()
        );
        (res, seen)
    }

    fn run(&self, r: &ExportRequest) -> ExportResult {
        let (res, seen) = self.run_with(&self.caps, r, None);
        let res = res.unwrap_or_else(|e| panic!("export failed: {e} {:?}", e.details()));
        check_progress(&seen);
        assert!(!crate::planner::part_path(&r.output).exists());
        res
    }

    fn ff(&self, args: &[&str]) -> std::process::Output {
        Command::new(&self.caps.path).args(args).output().unwrap()
    }

    /// Mean luma of each frame (32x18 gray) and the video start time.
    fn luma(&self, file: &Path) -> Vec<f64> {
        let f = file.to_string_lossy();
        let out = self.ff(&[
            "-hide_banner",
            "-loglevel",
            "error",
            "-i",
            &f,
            "-map",
            "0:v:0",
            "-vf",
            "scale=32:18,format=gray",
            "-fps_mode",
            "passthrough",
            "-f",
            "rawvideo",
            "pipe:1",
        ]);
        assert!(out.status.success());
        out.stdout
            .chunks(32 * 18)
            .map(|c| c.iter().map(|&b| f64::from(b)).sum::<f64>() / c.len() as f64)
            .collect()
    }

    /// Mono 48 kHz samples of output audio stream `k`, starting at movie time 0.
    fn pcm(&self, file: &Path, k: u32) -> Vec<f64> {
        let f = file.to_string_lossy();
        let map = format!("0:a:{k}");
        let out = self.ff(&[
            "-hide_banner",
            "-loglevel",
            "error",
            "-copyts",
            "-i",
            &f,
            "-map",
            &map,
            "-af",
            "aresample=async=1:first_pts=0",
            "-ac",
            "1",
            "-ar",
            "48000",
            "-f",
            "s16le",
            "pipe:1",
        ]);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| f64::from(i16::from_le_bytes(*c)) / 32768.0)
            .collect()
    }

    /// Time of the first frame brighter than 200 (the flash), using the file's frame rate.
    fn flash_time(&self, file: &Path) -> f64 {
        let info = read_clip_info(file).unwrap();
        let v = info
            .tracks
            .iter()
            .find(|t| t.kind == TrackKind::Video)
            .unwrap();
        let l = self.luma(file);
        let i = l.iter().position(|&m| m > 200.0).expect("no flash frame");
        v.start_offset_s.max(0.0) + i as f64 / info.fps
    }

    /// Time of the first sample over 0.7 (the click).
    fn click_time(&self, file: &Path, k: u32) -> f64 {
        let p = self.pcm(file, k);
        let i = p.iter().position(|s| s.abs() > 0.7).expect("no click");
        i as f64 / 48000.0
    }

    fn stream_info(&self, file: &Path) -> String {
        let out = self.ff(&["-hide_banner", "-i", &file.to_string_lossy()]);
        String::from_utf8_lossy(&out.stderr).into_owned()
    }
}

fn rms(s: &[f64], from: f64, to: f64) -> f64 {
    let a = (from * 48000.0) as usize;
    let b = ((to * 48000.0) as usize).min(s.len());
    (s[a..b].iter().map(|x| x * x).sum::<f64>() / (b - a) as f64).sqrt()
}

fn check_progress(seen: &[Progress]) {
    assert!(!seen.is_empty());
    assert_eq!(seen.last().unwrap().stage, Stage::Finishing);
    assert_eq!(
        seen.iter().filter(|p| p.stage == Stage::Finishing).count(),
        1
    );
    for p in seen {
        assert!((0.0..=1.0).contains(&p.fraction));
    }
}

fn audio_tracks(info: &ClipInfo) -> Vec<&yoink_mp4::TrackInfo> {
    info.tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Audio && t.sample_count > 0)
        .collect()
}

fn ffmpeg_pids_alive(pids: &[u32]) -> Vec<u32> {
    let table = yoink_win::ProcessTable::snapshot().unwrap();
    pids.iter()
        .copied()
        .filter(|&p| table.get(p).is_some_and(|e| e.exe == "ffmpeg.exe"))
        .collect()
}

// ---------------------------------------------------------------------------------------------

#[test]
#[ignore = "hardware"]
fn hw_detect() {
    let Some(e) = env("detect") else { return };
    let c = &e.caps;
    println!(
        "FFmpeg {} at {} ({:?}); libx264 {} nvenc {} amf {} qsv {} mf {}",
        c.version,
        c.path.display(),
        c.source,
        c.has_libx264,
        c.has_nvenc,
        c.has_amf,
        c.has_qsv,
        c.has_mf
    );
    assert!(c.path.is_absolute());
    assert!(c.has_libx264);
    assert!(!c.version.is_empty());
    // The hint wins when it exists; a file that is not FFmpeg is unusable.
    let again = crate::detect_ffmpeg(Some(&c.path)).unwrap();
    assert_eq!(again.source, crate::FfmpegSource::Setting);
    let fake = e.dir.join("ffmpeg.exe");
    std::fs::copy(std::env::current_exe().unwrap(), &fake).unwrap();
    let err = crate::detect_ffmpeg(Some(&fake)).unwrap_err();
    println!("non-FFmpeg hint: {err}");
    assert_eq!(err.code(), "ffmpeg_unusable");
    let notext = e.dir.join("notes.exe");
    std::fs::write(&notext, b"not a program").unwrap();
    assert_eq!(
        crate::detect_ffmpeg(Some(&notext)).unwrap_err().code(),
        "ffmpeg_unusable"
    );
}

#[test]
#[ignore = "hardware"]
fn hw_full_quality_file_copy() {
    let Some(e) = env("fq_copy") else { return };
    let r = e.req(
        "copy.mp4",
        Preset::FullQuality { keep_tracks: true },
        None,
        all_tracks(),
    );
    let res = e.run(&r);
    assert!(res.plan.file_copy);
    let a = std::fs::read(&e.clip).unwrap();
    let b = std::fs::read(&r.output).unwrap();
    println!("file copy: {} bytes, identical {}", b.len(), a == b);
    assert_eq!(a, b);
    assert_eq!(res.bytes, a.len() as u64);
}

#[test]
#[ignore = "hardware"]
fn hw_full_quality_trim_keep_tracks() {
    let Some(e) = env("fq_trim") else { return };
    let r = e.req(
        "trim.mp4",
        Preset::FullQuality { keep_tracks: true },
        Some((3.3, 8.0)),
        all_tracks(),
    );
    let res = e.run(&r);
    println!("passes: {:?}", res.plan.passes);
    assert_eq!(res.plan.in_s, 3.0);
    let info = read_clip_info(&r.output).unwrap();
    let names: Vec<&str> = audio_tracks(&info)
        .iter()
        .map(|t| t.name.as_str())
        .collect();
    let enabled: Vec<bool> = audio_tracks(&info).iter().map(|t| t.enabled).collect();
    println!(
        "tracks {names:?}, enabled {enabled:?}, duration {:.3}",
        info.duration_s
    );
    assert_eq!(names, ["Game", "Comms", "Mic"]);
    assert_eq!(enabled, [true, false, false]);
    assert!(e.stream_info(&r.output).contains("(default)"));
    let expect = FLASH_S - 3.0;
    let flash = e.flash_time(&r.output);
    let click = e.click_time(&r.output, 0);
    println!("flash at {flash:.4} s, click at {click:.4} s, expected {expect:.4} s");
    let frame = 1.0 / 60.0;
    assert!((flash - expect).abs() <= frame + 1e-6);
    assert!((click - expect).abs() <= frame);
    assert!((flash - click).abs() <= frame);
    assert!((info.duration_s - 5.0).abs() < 0.05, "{}", info.duration_s);
}

#[test]
#[ignore = "hardware"]
fn hw_full_quality_gains() {
    let Some(e) = env("fq_gain") else { return };
    let tracks = vec![
        TrackMix {
            index: 0,
            gain_db: 6.0,
            muted: false,
        },
        TrackMix {
            index: 1,
            gain_db: 0.0,
            muted: true,
        },
        TrackMix {
            index: 2,
            gain_db: 0.0,
            muted: false,
        },
    ];
    let r = e.req(
        "gain.mp4",
        Preset::FullQuality { keep_tracks: true },
        None,
        tracks,
    );
    let res = e.run(&r);
    println!("passes: {:?}", res.plan.passes);
    let info = read_clip_info(&r.output).unwrap();
    let names: Vec<&str> = audio_tracks(&info)
        .iter()
        .map(|t| t.name.as_str())
        .collect();
    assert_eq!(names, ["Game", "Mic"]);
    let src_game = rms(&e.pcm(&e.clip, 0), 0.5, 4.0);
    let out_game = rms(&e.pcm(&r.output, 0), 0.5, 4.0);
    let src_mic = rms(&e.pcm(&e.clip, 2), 0.5, 4.0);
    let out_mic = rms(&e.pcm(&r.output, 1), 0.5, 4.0);
    let g = 20.0 * (out_game / src_game).log10();
    let m = 20.0 * (out_mic / src_mic).log10();
    println!("Game {g:+.2} dB (rms {src_game:.4} -> {out_game:.4}), Mic {m:+.2} dB");
    assert!((g - 6.0).abs() < 0.3);
    assert!(m.abs() < 0.05);
}

#[test]
#[ignore = "hardware"]
fn hw_size_target_encode() {
    let Some(e) = env("size") else { return };
    let target = 500_000;
    let r = e.req(
        "small.mp4",
        Preset::TargetSize { bytes: target },
        Some((3.3, 8.0)),
        all_tracks(),
    );
    let planned = crate::plan(&e.info, &r, &e.caps).unwrap();
    println!("plan: {:?} {:?}", planned.video, planned.audio);
    for p in &planned.passes {
        println!("  ffmpeg {}", p.join(" "));
    }
    let res = e.run(&r);
    check_size_target(&e, &r, &res, target, 1.0 / 30.0);
    assert!(res.plan.video.two_pass);
}

fn check_size_target(e: &Env, r: &ExportRequest, res: &ExportResult, target: u64, frame: f64) {
    let info = read_clip_info(&r.output).unwrap();
    let v = info
        .tracks
        .iter()
        .find(|t| t.kind == TrackKind::Video)
        .unwrap();
    println!(
        "size {} of {} bytes ({:.1} %), {} attempt(s), {}x{} at {:.2} fps, encoder {}",
        res.bytes,
        target,
        res.bytes as f64 * 100.0 / target as f64,
        res.attempts,
        v.width,
        v.height,
        info.fps,
        res.plan.video.encoder
    );
    assert!(res.bytes <= target);
    assert!(res.bytes as f64 >= 0.8 * target as f64);
    assert!(!res.plan.video.copy);
    assert_eq!(audio_tracks(&info).len(), 1);
    assert_eq!(
        (v.width, v.height),
        (res.plan.video.width, res.plan.video.height)
    );
    assert!(v.height < 720, "the plan changes the size");
    assert!((info.fps - res.plan.video.fps).abs() < 0.1, "{}", info.fps);
    let s = e.stream_info(&r.output);
    assert!(s.contains("h264 (High)"), "{s}");
    let expect = FLASH_S - 3.3;
    let flash = e.flash_time(&r.output);
    let click = e.click_time(&r.output, 0);
    println!("flash at {flash:.4} s, click at {click:.4} s, expected {expect:.4} s");
    assert!((flash - expect).abs() <= frame + 1e-6);
    assert!((click - expect).abs() <= frame);
    assert!((flash - click).abs() <= frame + 1e-6);
}

#[test]
#[ignore = "hardware"]
fn hw_size_target_nvenc() {
    let Some(e) = env("nvenc") else { return };
    if !e.caps.has_nvenc {
        println!("SKIP: this FFmpeg has no h264_nvenc");
        return;
    }
    let caps = FfmpegCaps {
        has_libx264: false,
        ..e.caps.clone()
    };
    let target = 500_000;
    let r = e.req(
        "nvenc.mp4",
        Preset::TargetSize { bytes: target },
        Some((3.3, 8.0)),
        all_tracks(),
    );
    let planned = crate::plan(&e.info, &r, &caps).unwrap();
    for p in &planned.passes {
        println!("  ffmpeg {}", p.join(" "));
    }
    let (res, seen) = e.run_with(&caps, &r, None);
    let res = match res {
        Ok(r) => r,
        Err(err) => panic!(
            "NVENC is not usable here: {err}\n{}",
            err.details().unwrap_or_default()
        ),
    };
    check_progress(&seen);
    let mut retries: Vec<Stage> = seen
        .iter()
        .map(|p| p.stage)
        .filter(|s| matches!(s, Stage::Retrying { .. }))
        .collect();
    retries.dedup();
    println!(
        "NVENC corrective encodes: {retries:?}; final bitrate {}",
        res.plan.video.bitrate_bps
    );
    assert_eq!(
        res.plan.video.encoder, "h264_nvenc",
        "NVENC failed and the export fell back to another encoder"
    );
    check_size_target(&e, &r, &res, target, 1.0 / 30.0);
}

/// A hardware encoder that cannot start (AMF without an AMD GPU) falls back to the next one.
/// On a machine where AMF works this exercises AMF itself instead.
#[test]
#[ignore = "hardware"]
fn hw_hardware_fallback_and_mf() {
    let Some(e) = env("hwfallback") else { return };
    if !(e.caps.has_amf && e.caps.has_mf) {
        println!("SKIP: this FFmpeg lacks h264_amf or h264_mf");
        return;
    }
    let caps = FfmpegCaps {
        has_libx264: false,
        has_nvenc: false,
        has_qsv: false,
        ..e.caps.clone()
    };
    let target = 500_000;
    let r = e.req(
        "fallback.mp4",
        Preset::TargetSize { bytes: target },
        Some((3.3, 8.0)),
        all_tracks(),
    );
    let (res, seen) = e.run_with(&caps, &r, None);
    match res {
        Ok(res) => {
            println!(
                "AMF requested, produced by {}: {} of {target} bytes after {} attempt(s)",
                res.plan.video.encoder, res.bytes, res.attempts
            );
            check_progress(&seen);
            assert!(res.bytes <= target);
            assert!(e.stream_info(&r.output).contains("h264 (High)"));
        }
        // MF may also overshoot past two corrective encodes; that is an honest result.
        Err(err) => panic!("AMF -> MF fallback failed: {err} {:?}", err.details()),
    }
}

#[test]
#[ignore = "hardware"]
fn hw_size_target_copy() {
    let Some(e) = env("size_copy") else { return };
    let r = e.req(
        "big.mp4",
        Preset::TargetSize { bytes: 50_000_000 },
        None,
        all_tracks(),
    );
    let res = e.run(&r);
    assert!(res.plan.video.copy);
    let info = read_clip_info(&r.output).unwrap();
    let src_v = e
        .info
        .tracks
        .iter()
        .find(|t| t.kind == TrackKind::Video)
        .unwrap();
    let v = info
        .tracks
        .iter()
        .find(|t| t.kind == TrackKind::Video)
        .unwrap();
    println!(
        "video copy: {} bytes (source video {} bytes, output video {} bytes), estimate {}",
        res.bytes, src_v.bytes, v.bytes, res.plan.estimated_bytes
    );
    assert_eq!(v.bytes, src_v.bytes);
    assert_eq!(v.sample_count, src_v.sample_count);
    assert_eq!(audio_tracks(&info).len(), 1);
    assert!(res.bytes <= res.plan.estimated_bytes);
}

#[test]
#[ignore = "hardware"]
fn hw_mix_limiter_and_mute() {
    let Some(e) = env("mix") else { return };
    // Comms and Mic at +12 dB: two 0.8 peaks summed would reach 1.6 without the limiter.
    let tracks = vec![
        TrackMix {
            index: 0,
            gain_db: 0.0,
            muted: true,
        },
        TrackMix {
            index: 1,
            gain_db: 12.0,
            muted: false,
        },
        TrackMix {
            index: 2,
            gain_db: 12.0,
            muted: false,
        },
    ];
    let r = e.req(
        "loud.mp4",
        Preset::FullQuality { keep_tracks: false },
        None,
        tracks,
    );
    let res = e.run(&r);
    println!("passes: {:?}", res.plan.passes);
    let p = e.pcm(&r.output, 0);
    let peak = p.iter().fold(0.0f64, |m, s| m.max(s.abs()));
    let peak_db = 20.0 * peak.log10();
    let level = rms(&p, 1.0, 9.0);
    println!(
        "+12 dB mix: peak {peak:.4} ({peak_db:.2} dBFS), rms {level:.4} ({:.2} dBFS)",
        20.0 * level.log10()
    );
    assert!(peak_db <= -0.8, "{peak_db}");
    assert!(level > 0.3, "the limiter must not drop the level");

    let muted: Vec<TrackMix> = (0..3)
        .map(|index| TrackMix {
            index,
            gain_db: 0.0,
            muted: true,
        })
        .collect();
    let r = e.req(
        "silent.mp4",
        Preset::TargetSize { bytes: 50_000_000 },
        None,
        muted,
    );
    let res = e.run(&r);
    let info = read_clip_info(&r.output).unwrap();
    println!(
        "all muted: {} bytes, {} audio tracks",
        res.bytes,
        audio_tracks(&info).len()
    );
    assert!(info.tracks.iter().all(|t| t.kind != TrackKind::Audio));
    assert_eq!(res.plan.audio.tracks, 0);
}

#[test]
#[ignore = "hardware"]
fn hw_limiter_delay() {
    // The click passes through the limiter (multi-track mix); with look-ahead compensation it
    // must stay where it was relative to the picture.
    let Some(e) = env("limiter") else { return };
    let r = e.req(
        "mixdelay.mp4",
        Preset::FullQuality { keep_tracks: false },
        Some((3.3, 8.0)),
        all_tracks(),
    );
    let res = e.run(&r);
    let click = e.click_time(&r.output, 0);
    let expect = FLASH_S - res.plan.in_s;
    let flash = e.flash_time(&r.output);
    let len = e.pcm(&r.output, 0).len() as f64 / 48000.0;
    println!(
        "mixed through the limiter: click {click:.4} s, flash {flash:.4} s, expected {expect:.4} s, \
         audio length {len:.3} s"
    );
    assert!(
        (click - expect).abs() < 0.004,
        "limiter delay {}",
        click - expect
    );
    // For the record: the same mix without `latency=true`.
    let mut args = res.plan.passes[0].clone();
    for a in args.iter_mut() {
        *a = a.replace("latency=true", "latency=false");
    }
    let uncomp = e.dir.join("uncompensated.mp4");
    *args.last_mut().unwrap() = format!("file:{}", uncomp.display());
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    assert!(e.ff(&a).status.success());
    let click2 = e.click_time(&uncomp, 0);
    println!(
        "without latency compensation: click {click2:.4} s ({:+.1} ms); with it {:+.1} ms",
        (click2 - expect) * 1000.0,
        (click - expect) * 1000.0
    );
}

#[test]
#[ignore = "hardware"]
fn hw_cancel() {
    let Some(e) = env("cancel") else { return };
    SPAWNED_PIDS.with(|p| p.borrow_mut().clear());
    let r = e.req(
        "cancel.mp4",
        // 720p60 at about 6.8 Mbps, two passes of x264 medium: slow enough to stop half-way.
        Preset::TargetSize { bytes: 9_000_000 },
        None,
        all_tracks(),
    );
    let (res, seen) = e.run_with(&e.caps, &r, Some(0.5));
    let at = seen.iter().find(|p| p.fraction >= 0.5).copied();
    println!(
        "cancel requested at {at:?}, last report {:?}: {res:?}",
        seen.last()
    );
    assert!(
        at.is_some_and(|p| p.fraction < 0.9),
        "cancel came too late to test"
    );
    assert!(matches!(res, Err(ExportError::Canceled)));
    assert!(!r.output.exists());
    assert!(!crate::planner::part_path(&r.output).exists());
    let pids = SPAWNED_PIDS.with(|p| p.borrow().clone());
    assert!(!pids.is_empty());
    let alive = ffmpeg_pids_alive(&pids);
    println!("FFmpeg pids {pids:?}, still alive {alive:?}");
    assert!(alive.is_empty());
    assert_no_work_dirs();
}

#[test]
#[ignore = "hardware"]
fn hw_retry_after_overshoot() {
    let Some(e) = env("retry") else { return };
    let target = 500_000;
    let r = e.req(
        "retry.mp4",
        Preset::TargetSize { bytes: target },
        Some((3.3, 8.0)),
        all_tracks(),
    );
    FIRST_ATTEMPT_SCALE.with(|c| c.set(Some(1.6)));
    let (res, seen) = e.run_with(&e.caps, &r, None);
    FIRST_ATTEMPT_SCALE.with(|c| c.set(None));
    let res = res.unwrap();
    let retries: Vec<Stage> = seen
        .iter()
        .map(|p| p.stage)
        .filter(|s| matches!(s, Stage::Retrying { .. }))
        .collect();
    println!(
        "retry: {} bytes of {target} after {} attempts, retry stages {:?}",
        res.bytes,
        res.attempts,
        retries.first()
    );
    assert!(res.attempts >= 2);
    assert!(!retries.is_empty());
    assert!(res.bytes <= target);
    check_progress(&seen);
}

#[test]
#[ignore = "hardware"]
fn hw_media_tools() {
    let Some(e) = env("tools") else { return };
    // Thumbnail.
    let thumb = e.dir.join("thumb.jpg");
    crate::thumbnail(&e.caps, &e.clip, 1.0, 480, &thumb).unwrap();
    let (w, h) = jpeg_size(&std::fs::read(&thumb).unwrap());
    println!("thumbnail {w}x{h}");
    assert_eq!((w, h), (480, 270));
    // Past the end falls back to the first frame.
    let thumb2 = e.dir.join("thumb2.jpg");
    crate::thumbnail(&e.caps, &e.clip, 60.0, 320, &thumb2).unwrap();
    assert_eq!(jpeg_size(&std::fs::read(&thumb2).unwrap()), (320, 180));

    // Extracted tracks: packet-identical, same start offset.
    for k in [0u32, 2] {
        let m4a = e.dir.join(format!("track{k}.m4a"));
        assert!(crate::extract_audio_track(&e.caps, &e.info, &e.clip, k, &m4a).unwrap());
        let src = audio_tracks(&e.info)[k as usize].clone();
        let out_info = read_clip_info(&m4a).unwrap();
        let out = audio_tracks(&out_info)[0].clone();
        let md5_src = e.md5(&e.clip, k);
        let md5_out = e.md5(&m4a, 0);
        println!(
            "track {k}: start offset {:.6} -> {:.6} s, samples {} -> {}, md5 equal {}",
            src.start_offset_s,
            out.start_offset_s,
            src.sample_count,
            out.sample_count,
            md5_src == md5_out
        );
        assert_eq!(md5_src, md5_out);
        assert_eq!(src.sample_count, out.sample_count);
        assert!((src.start_offset_s - out.start_offset_s).abs() < 1e-6);
    }
    let mut empty = e.info.clone();
    for t in empty
        .tracks
        .iter_mut()
        .filter(|t| t.kind == TrackKind::Audio)
    {
        t.sample_count = 0;
    }
    let none = e.dir.join("none.m4a");
    assert!(!crate::extract_audio_track(&e.caps, &empty, &e.clip, 1, &none).unwrap());
    assert!(!none.exists());

    // Peaks.
    let peaks = crate::waveform_peaks(&e.caps, &e.info, &e.clip, 0).unwrap();
    let (imax, vmax) = peaks
        .values
        .iter()
        .enumerate()
        .max_by_key(|(_, v)| **v)
        .map(|(i, v)| (i, *v))
        .unwrap();
    println!(
        "peaks: {} buckets, loudest #{imax} = {vmax} (click expected in #{})",
        peaks.values.len(),
        (FLASH_S * 100.0) as usize
    );
    assert_eq!(peaks.per_second, 100);
    assert!((imax as i64 - (FLASH_S * 100.0) as i64).abs() <= 1);
    assert!((peaks.values.len() as i64 - 1000).abs() <= 3);
    let mic = crate::waveform_peaks(&e.caps, &e.info, &e.clip, 2).unwrap();
    let lead = mic.values.iter().take_while(|&&v| v < 300).count();
    println!(
        "mic peaks: {} silent buckets at the front (expected {})",
        lead,
        (MIC_DELAY_S * 100.0) as usize
    );
    // Without the front padding there would be no silent bucket at all. AAC's overlapping
    // windows let the tone fade in up to one frame (21 ms, two buckets) before its start.
    assert!((22..=26).contains(&lead), "{lead}");
    assert_eq!(crate::Peaks::from_bytes(&peaks.to_bytes()), Some(peaks));
    assert!(
        crate::waveform_peaks(&e.caps, &empty, &e.clip, 0)
            .unwrap()
            .values
            .is_empty()
    );

    // Filmstrip.
    let strip = e.dir.join("strip.jpg");
    let f = crate::filmstrip(&e.caps, &e.info, &e.clip, 4, 90, &strip).unwrap();
    let (w, h) = jpeg_size(&std::fs::read(&strip).unwrap());
    println!("filmstrip {f:?}, sprite {w}x{h}");
    assert_eq!((f.tiles, f.tile_width, f.tile_height), (4, 160, 90));
    assert!((f.interval_s - 3.0).abs() < 1e-6);
    assert_eq!((w, h), (f.tiles * f.tile_width, f.tile_height));
    let strip = e.dir.join("strip_all.jpg");
    let f = crate::filmstrip(&e.caps, &e.info, &e.clip, 60, 72, &strip).unwrap();
    let (w, h) = jpeg_size(&std::fs::read(&strip).unwrap());
    println!("filmstrip {f:?}, sprite {w}x{h}");
    assert_eq!(f.tiles, 10);
    assert_eq!((w, h), (f.tiles * f.tile_width, f.tile_height));
    // The flash keyframe is not a keyframe, so no tile is white; tile 0 is not black.
    let parts: Vec<_> = std::fs::read_dir(&e.dir)
        .unwrap()
        .filter_map(|x| x.ok())
        .filter(|x| x.file_name().to_string_lossy().contains(".part."))
        .collect();
    assert!(parts.is_empty());
}

impl Env {
    fn md5(&self, file: &Path, k: u32) -> String {
        let map = format!("0:a:{k}");
        let out = self.ff(&[
            "-hide_banner",
            "-loglevel",
            "error",
            "-i",
            &file.to_string_lossy(),
            "-map",
            &map,
            "-c",
            "copy",
            "-f",
            "md5",
            "pipe:1",
        ]);
        assert!(out.status.success());
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }
}

/// Width and height from a JPEG's SOF marker.
fn jpeg_size(b: &[u8]) -> (u32, u32) {
    let mut i = 2;
    while i + 9 < b.len() {
        if b[i] != 0xFF {
            i += 1;
            continue;
        }
        let m = b[i + 1];
        let len = usize::from(u16::from_be_bytes([b[i + 2], b[i + 3]]));
        if matches!(m, 0xC0..=0xC3) {
            let h = u32::from(u16::from_be_bytes([b[i + 5], b[i + 6]]));
            let w = u32::from(u16::from_be_bytes([b[i + 7], b[i + 8]]));
            return (w, h);
        }
        i += 2 + len;
    }
    panic!("no SOF marker");
}

/// Onset of the click (a 3 ms DC step) even under a loud tone: the first sample where the mean
/// over one 440 Hz period exceeds 0.3. The tone averages out over its period, the step does not.
fn dc_onset(p: &[f64]) -> f64 {
    let w = 109usize; // 48000 / 440
    let mut sum: f64 = p.iter().take(w).sum();
    for i in w..p.len() {
        if sum / w as f64 > 0.3 {
            return i as f64 / 48000.0;
        }
        sum += p[i] - p[i - w];
    }
    panic!("no click");
}

#[test]
#[ignore = "hardware"]
fn hw_kept_track_boost_limited() {
    let Some(e) = env("keep_boost") else { return };
    let tracks = vec![
        TrackMix {
            index: 0,
            gain_db: 12.0,
            muted: false,
        },
        TrackMix {
            index: 1,
            gain_db: 0.0,
            muted: false,
        },
        TrackMix {
            index: 2,
            gain_db: 0.0,
            muted: false,
        },
    ];
    let r = e.req(
        "boost.mp4",
        Preset::FullQuality { keep_tracks: true },
        None,
        tracks,
    );
    let res = e.run(&r);
    println!("passes: {:?}", res.plan.passes);
    let src = e.pcm(&e.clip, 0);
    let out = e.pcm(&r.output, 0);
    let peak = out.iter().fold(0.0f64, |m, s| m.max(s.abs()));
    let peak_db = 20.0 * peak.log10();
    let level = 20.0 * (rms(&out, 0.5, 4.0) / rms(&src, 0.5, 4.0)).log10();
    let (c_src, c_out) = (dc_onset(&src), dc_onset(&out));
    println!(
        "kept +12 dB track: peak {peak:.4} ({peak_db:.2} dBFS), tone level {level:+.2} dB, \
         click {c_src:.5} s -> {c_out:.5} s ({:+.2} ms)",
        (c_out - c_src) * 1000.0
    );
    assert!(peak_db <= -0.9, "{peak_db}");
    assert!((c_out - c_src).abs() <= 0.001);
    let info = read_clip_info(&r.output).unwrap();
    assert_eq!(audio_tracks(&info).len(), 3);
}

/// A cropped export at full quality: the part asked for, from exactly the in point, in sync with
/// the copied sound.
#[test]
#[ignore = "hardware"]
fn hw_crop() {
    let Some(e) = env("crop") else { return };
    let mut hw = e.caps.clone();
    hw.has_libx264 = false;
    for (name, caps) in [("crop.mp4", &e.caps), ("crop-hw.mp4", &hw)] {
        let mut r = e.req(
            name,
            Preset::FullQuality { keep_tracks: true },
            Some((3.3, 8.0)),
            all_tracks(),
        );
        r.crop = Some(CropRect {
            x: 400,
            y: 40,
            width: 360,
            height: 640,
        });
        let (res, seen) = e.run_with(caps, &r, None);
        let res = res.unwrap_or_else(|e| panic!("export failed: {e} {:?}", e.details()));
        check_progress(&seen);
        let info = read_clip_info(&r.output).unwrap();
        let v = &info.tracks[0];
        assert_eq!((v.width, v.height), (360, 640));
        assert_eq!(audio_tracks(&info).len(), 3);
        let (flash, click) = (e.flash_time(&r.output), e.click_time(&r.output, 0));
        println!(
            "{}: flash at {flash:.4} s, click at {click:.4} s",
            res.plan.video.encoder
        );
        let frame = 1.0 / 60.0;
        assert!((flash - 1.2).abs() <= frame + 1e-6, "{flash}");
        assert!((flash - click).abs() <= frame + 1e-6, "{click}");
        assert!((info.duration_s - 4.7).abs() < 0.05, "{}", info.duration_s);

        // The picture is that part of the clip's.
        let gray = |file: &Path, at: &str, crop: &str| {
            let vf = format!("{crop}scale=36:64,format=gray");
            let args = ["-v", "error", "-ss", at, "-i", &file.to_string_lossy()];
            let out = ["-frames:v", "1", "-vf", &vf, "-f", "rawvideo", "pipe:1"];
            e.ff(&[&args[..], &out[..]].concat()).stdout
        };
        let got = gray(&r.output, "2", "");
        let want = gray(&e.clip, "5.3", "crop=360:640:400:40,");
        assert_eq!((got.len(), want.len()), (36 * 64, 36 * 64));
        let off = got
            .iter()
            .zip(&want)
            .map(|(a, b)| f64::from(a.abs_diff(*b)))
            .sum::<f64>()
            / got.len() as f64;
        println!("mean difference {off:.2}");
        assert!(off < 5.0, "{off}");
    }
}
