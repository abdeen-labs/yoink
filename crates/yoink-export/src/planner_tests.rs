// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

//! Planner tests (pure, no FFmpeg).

use std::path::PathBuf;

use yoink_mp4::{ClipInfo, TrackInfo, TrackKind};

use super::*;
use crate::{ExportPlan, ExportRequest, FfmpegCaps, FfmpegSource, Preset, TrackMix, TrimRange};

const MB: u64 = 1_000_000;

fn caps() -> FfmpegCaps {
    FfmpegCaps {
        path: PathBuf::from(r"C:\ffmpeg\ffmpeg.exe"),
        source: FfmpegSource::Path,
        version: "9.1".into(),
        has_libx264: true,
        has_nvenc: true,
        has_amf: true,
        has_qsv: true,
        has_mf: true,
    }
}

fn caps_hw_only() -> FfmpegCaps {
    FfmpegCaps {
        has_libx264: false,
        ..caps()
    }
}

fn audio_track(name: &str, dur: f64, samples: u32) -> TrackInfo {
    TrackInfo {
        kind: TrackKind::Audio,
        codec: "mp4a".into(),
        name: name.into(),
        timescale: 48000,
        duration_s: dur,
        start_offset_s: 0.0,
        width: 0,
        height: 0,
        sample_count: samples,
        enabled: name == "Game",
        bytes: if samples == 0 {
            0
        } else {
            (160_000.0 * dur / 8.0) as u64
        },
    }
}

/// A clip with a keyframe every second and three audio tracks Game, Comms, Mic.
fn clip(w: u32, h: u32, fps: f64, dur: f64, video_bytes: u64) -> ClipInfo {
    let frames = (fps * dur).round() as u32;
    ClipInfo {
        duration_s: dur,
        tracks: vec![
            TrackInfo {
                kind: TrackKind::Video,
                codec: "avc1".into(),
                name: "VideoHandler".into(),
                timescale: (fps * 1000.0) as u32,
                duration_s: dur,
                start_offset_s: 0.0,
                width: w,
                height: h,
                sample_count: frames,
                enabled: true,
                bytes: video_bytes,
            },
            audio_track("Game", dur, (dur * 48000.0 / 1024.0) as u32),
            audio_track("Comms", dur, (dur * 48000.0 / 1024.0) as u32),
            audio_track("Mic", dur, (dur * 48000.0 / 1024.0) as u32),
        ],
        meta_json: None,
        fps,
        keyframe_times_s: (0..dur.ceil() as u32).map(f64::from).collect(),
    }
}

fn source() -> ClipInfo {
    clip(1920, 1080, 60.0, 30.0, 75_000_000)
}

fn mix(index: u32, gain_db: f32, muted: bool) -> TrackMix {
    TrackMix {
        index,
        gain_db,
        muted,
    }
}

fn all_tracks() -> Vec<TrackMix> {
    (0..3).map(|i| mix(i, 0.0, false)).collect()
}

fn req(preset: Preset, trim: Option<(f64, f64)>, tracks: Vec<TrackMix>) -> ExportRequest {
    ExportRequest {
        input: PathBuf::from(r"C:\clips\Game\clip.mp4"),
        output: PathBuf::from(r"C:\exports\clip 20MB.mp4"),
        trim: trim.map(|(in_s, out_s)| TrimRange { in_s, out_s }),
        crop: None,
        tracks,
        preset,
    }
}

fn cropped(r: ExportRequest, x: u32, y: u32, width: u32, height: u32) -> ExportRequest {
    ExportRequest {
        crop: Some(CropRect {
            x,
            y,
            width,
            height,
        }),
        ..r
    }
}

fn size(mb: u64) -> Preset {
    Preset::TargetSize { bytes: mb * MB }
}

/// Plans and checks the rules every argument list must follow.
fn p(info: &ClipInfo, r: &ExportRequest, c: &FfmpegCaps) -> ExportPlan {
    let plan = crate::plan(info, r, c).expect("plan");
    check_rules(&plan);
    plan
}

fn check_rules(plan: &ExportPlan) {
    for args in &plan.passes {
        assert_eq!(&args[..3], ["-hide_banner", "-nostdin", "-y"], "{args:?}");
        assert!(args.windows(2).any(|w| w == ["-progress", "pipe:1"]));
        assert!(args.iter().any(|a| a == "-nostats"));
        for (i, a) in args.iter().enumerate() {
            assert_ne!(a, "-shortest");
            assert!(!a.contains("make_zero"), "{a}");
            if a == "-i" {
                assert_eq!(&args[i - 2..i], ["-protocol_whitelist", "file,pipe"]);
                assert!(args[i + 1].starts_with("file:"));
            }
        }
        let last = args.last().unwrap();
        assert!(last == "-" || last.ends_with(".part.mp4"), "{last}");
    }
}

fn arg_after<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == flag)
        .map(|i| args[i + 1].as_str())
}

fn has_pair(args: &[String], a: &str, b: &str) -> bool {
    args.windows(2).any(|w| w[0] == a && w[1] == b)
}

// ---- size targets on the reference source ----

#[test]
fn ten_mb_is_720p30() {
    let plan = p(&source(), &req(size(10), None, all_tracks()), &caps());
    assert!(!plan.video.copy && !plan.file_copy);
    assert_eq!((plan.video.width, plan.video.height), (1280, 720));
    assert_eq!(plan.video.fps, 30.0);
    assert!(
        [2_458_666, 2_458_667].contains(&plan.video.bitrate_bps),
        "{}",
        plan.video.bitrate_bps
    );
    assert_eq!(plan.audio.bitrate_bps, 128_000);
    assert_eq!(plan.audio.tracks, 1);
    assert!(plan.audio.mix_to_one);
    assert_eq!(plan.video.encoder, "libx264");
    assert!(plan.video.two_pass);
    assert_eq!(plan.passes.len(), 2);
    assert_eq!(plan.duration_s, 30.0);
    let est = (plan.video.bitrate_bps + 128_000) as f64 * 30.0 / 8.0;
    assert!((plan.estimated_bytes as f64 - est).abs() < 2.0);
    assert!(plan.estimated_bytes <= 10 * MB);

    let p1 = &plan.passes[0];
    let p2 = &plan.passes[1];
    assert_eq!(
        arg_after(p1, "-vf"),
        Some("fps=30,scale=-2:720:flags=lanczos")
    );
    assert_eq!(arg_after(p1, "-pass"), Some("1"));
    assert!(p1.iter().any(|a| a == "-an"));
    assert!(p1.ends_with(&["-f".into(), "null".into(), "-".into()]));
    assert!(!p1.iter().any(|a| a == "-filter_complex"));
    assert_eq!(arg_after(p2, "-pass"), Some("2"));
    assert_eq!(arg_after(p1, "-passlogfile"), arg_after(p2, "-passlogfile"));
    let b = plan.video.bitrate_bps;
    assert_eq!(arg_after(p2, "-b:v"), Some(b.to_string().as_str()));
    assert_eq!(
        arg_after(p2, "-maxrate"),
        Some((b * 3 / 2).to_string().as_str())
    );
    assert_eq!(
        arg_after(p2, "-bufsize"),
        Some((b * 2).to_string().as_str())
    );
    assert_eq!(arg_after(p2, "-preset"), Some("medium"));
    assert_eq!(arg_after(p2, "-profile:v"), Some("high"));
    assert_eq!(arg_after(p2, "-pix_fmt"), Some("yuv420p"));
    for (k, v) in [
        ("-colorspace", "bt709"),
        ("-color_primaries", "bt709"),
        ("-color_trc", "bt709"),
        ("-color_range", "tv"),
    ] {
        assert!(has_pair(p1, k, v) && has_pair(p2, k, v));
    }
    assert!(has_pair(p2, "-movflags", "+faststart"));
    assert_eq!(arg_after(p2, "-b:a"), Some("128000"));
    assert!(has_pair(p2, "-map", "[aout]"));
    assert_eq!(
        arg_after(p2, "-filter_complex"),
        Some(
            "[0:a:0][0:a:1][0:a:2]amix=inputs=3:normalize=0:dropout_transition=0,\
             alimiter=limit=0.891:level=false:latency=true[aout]"
        )
    );
    // Untrimmed: no seek, no length.
    assert!(!p2.iter().any(|a| a == "-ss" || a == "-t"));
    assert!(
        p2.last()
            .unwrap()
            .ends_with(r"C:\exports\clip 20MB.part.mp4")
    );
}

#[test]
fn twenty_mb_is_1080p30() {
    let plan = p(&source(), &req(size(20), None, all_tracks()), &caps());
    assert_eq!(
        (plan.video.width, plan.video.height, plan.video.fps),
        (1920, 1080, 30.0)
    );
    assert!((plan.video.bitrate_bps as i64 - 5_045_333).abs() <= 1);
    assert_eq!(arg_after(&plan.passes[1], "-vf"), Some("fps=30"));
}

#[test]
fn fifty_mb_is_1080p60() {
    let plan = p(&source(), &req(size(50), None, all_tracks()), &caps());
    assert_eq!(
        (plan.video.width, plan.video.height, plan.video.fps),
        (1920, 1080, 60.0)
    );
    assert!((plan.video.bitrate_bps as i64 - 12_805_333).abs() <= 1);
    assert!(!plan.video.copy);
    assert_eq!(arg_after(&plan.passes[1], "-vf"), None);
}

#[test]
fn hundred_mb_and_1gb_copy_video() {
    for mb in [100, 1000] {
        let plan = p(&source(), &req(size(mb), None, all_tracks()), &caps());
        assert!(plan.video.copy, "{mb} MB");
        assert_eq!(plan.video.encoder, "copy");
        assert_eq!(plan.passes.len(), 1);
        let a = &plan.passes[0];
        assert!(has_pair(a, "-c:v", "copy"));
        assert!(has_pair(a, "-map", "[aout]"));
        assert_eq!(arg_after(a, "-c:a"), Some("aac"));
        assert_eq!(arg_after(a, "-b:a"), Some("128000"));
        assert_eq!(plan.audio.tracks, 1);
        assert_eq!(plan.estimated_bytes, 75_000_000 + 480_000 + 65_536);
        assert_eq!((plan.in_s, plan.out_s), (0.0, 30.0));
    }
}

#[test]
fn copy_fit_boundary_untrimmed() {
    // Exactly fits: video + audio + 64 KiB == bytes. The video bitrate must not need a change
    // either, so use a source whose bitrate is under the budget at this size.
    let info = clip(1920, 1080, 60.0, 30.0, 75_000_000);
    let need = 75_000_000 + 480_000 + 65_536;
    let r = |b: u64| req(Preset::TargetSize { bytes: b }, None, all_tracks());
    assert!(p(&info, &r(need), &caps()).video.copy);
    assert!(!p(&info, &r(need - 1), &caps()).video.copy);
}

#[test]
fn trimmed_copy_uses_ten_percent_margin() {
    // 1080p60 at 20 Mbps, trimmed to 10.0..20.0 (on keyframes): video estimate 25 MB * 1.10.
    let info = source();
    let est: f64 = 25_000_000.0 * 1.10 + 128_000.0 * 10.0 / 8.0 + 65_536.0;
    let r = |b: u64| {
        req(
            Preset::TargetSize { bytes: b },
            Some((10.0, 20.0)),
            all_tracks(),
        )
    };
    let fits = p(&info, &r(est.ceil() as u64), &caps());
    assert!(fits.video.copy);
    assert_eq!(fits.estimated_bytes, est as u64);
    assert_eq!(fits.in_s, 10.0);
    assert!(has_pair(&fits.passes[0], "-ss", "10.000000"));
    assert!(has_pair(&fits.passes[0], "-t", "10.000000"));
    assert!(!p(&info, &r(est as u64 - 1), &caps()).video.copy);
}

// ---- audio bitrate steps, TooLong, cap ----

/// A 1-pixel-high budget probe: a range of 7.76 s makes `bytes * 8 * 0.97 / duration == bytes`.
fn total_budget(total: u64, has_audio: bool) -> Result<Budget, ExportError> {
    let info = clip(1920, 1080, 60.0, 30.0, u64::MAX / 16);
    budget(&info, &info.tracks[0], 7.76, total, has_audio)
}

#[test]
fn audio_steps_at_boundaries() {
    let a = |t: u64| total_budget(t, true).unwrap().audio_bps;
    assert_eq!(a(10_000_000), 128_000);
    assert_eq!(a(1_628_001), 128_000);
    assert_eq!(a(1_627_999), 96_000);
    assert_eq!(a(496_001), 96_000);
    assert_eq!(a(495_999), 64_000);
    assert_eq!(a(214_001), 64_000);
    let b = total_budget(1_627_999, true).unwrap();
    assert!((b.video_bps - (1_627_999.0 - 96_000.0)).abs() < 1.0);
    // Without audio the video gets everything.
    let b = total_budget(1_000_000, false).unwrap();
    assert_eq!(b.audio_bps, 0);
    assert!((b.video_bps - 1_000_000.0).abs() < 1.0);
    assert!(total_budget(150_001, false).is_ok());
}

#[test]
fn too_long_reports_max_duration() {
    match total_budget(213_999, true) {
        Err(ExportError::TooLong { max_duration_s }) => {
            let exact = 213_999.0 * 8.0 * 0.97 / 214_000.0;
            assert!(max_duration_s <= exact && exact - max_duration_s < 0.001);
        }
        other => panic!("{other:?}"),
    }
    // A ten-minute clip into 10 MB: the reported maximum works, a little more does not.
    let info = clip(1920, 1080, 60.0, 600.0, 1_500_000_000);
    let e = crate::plan(&info, &req(size(10), None, all_tracks()), &caps()).unwrap_err();
    let ExportError::TooLong { max_duration_s } = e else {
        panic!("{e:?}")
    };
    let expect = (10e6_f64 * 8.0 * 0.97 / 214_000.0 * 1000.0).floor() / 1000.0;
    assert!((max_duration_s - expect).abs() < 1e-9, "{max_duration_s}");
    let ok = crate::plan(
        &info,
        &req(size(10), Some((0.0, max_duration_s)), all_tracks()),
        &caps(),
    )
    .unwrap();
    assert!(ok.video.bitrate_bps >= 150_000);
    assert_eq!(ok.audio.bitrate_bps, 64_000);
    assert!(
        crate::plan(
            &info,
            &req(size(10), Some((0.0, max_duration_s + 0.01)), all_tracks()),
            &caps()
        )
        .is_err()
    );
    // Without audio the limit is longer.
    let e = crate::plan(&info, &req(size(10), None, vec![]), &caps()).unwrap_err();
    let ExportError::TooLong { max_duration_s: m2 } = e else {
        panic!()
    };
    assert!(m2 > max_duration_s);
}

#[test]
fn source_bitrate_caps_video() {
    // A 2 Mbps 1080p60 source into 20 MB: the video gets at most 2 Mbps.
    let info = clip(1920, 1080, 60.0, 30.0, 7_500_000);
    let plan = p(&info, &req(size(20), None, all_tracks()), &caps());
    assert!(plan.video.copy, "the source fits as it is");
    // Trimmed (so the copy estimate is +10 %) and with a target that only just misses the
    // copy: the encode is capped at the source bitrate.
    let plan = p(
        &info,
        &req(
            Preset::TargetSize { bytes: 3_000_000 },
            Some((0.5, 10.5)),
            all_tracks(),
        ),
        &caps(),
    );
    assert!(!plan.video.copy);
    assert!(plan.video.bitrate_bps <= 2_000_000);
    let plan = p(
        &info,
        &req(
            Preset::TargetSize { bytes: 2_900_000 },
            Some((1.0, 11.0)),
            all_tracks(),
        ),
        &caps(),
    );
    assert_eq!(plan.video.bitrate_bps, 2_000_000);
}

// ---- other sources ----

#[test]
fn source_4k120() {
    let info = clip(3840, 2160, 120.0, 30.0, 150_000_000);
    let plan = p(&info, &req(size(20), None, all_tracks()), &caps());
    assert_eq!(
        (plan.video.width, plan.video.height, plan.video.fps),
        (2560, 1440, 30.0)
    );
    assert_eq!(
        arg_after(&plan.passes[0], "-vf"),
        Some("fps=30,scale=-2:1440:flags=lanczos")
    );
    let plan = p(&info, &req(size(50), None, all_tracks()), &caps());
    assert_eq!((plan.video.height, plan.video.fps), (2160, 30.0));
    // 1 GB: the budget is above the 40 Mbps source, so the source is kept as it is.
    let plan = p(&info, &req(size(1000), None, all_tracks()), &caps());
    assert!(plan.video.copy);
    assert_eq!((plan.video.height, plan.video.fps), (2160, 120.0));
    // Trimmed so the copy estimate (+10 %) misses a target just above the source bitrate:
    // encoded at the source bitrate, frame rate and size.
    let plan = p(
        &info,
        &req(
            Preset::TargetSize { bytes: 54_000_000 },
            Some((0.5, 10.5)),
            all_tracks(),
        ),
        &caps(),
    );
    assert!(!plan.video.copy);
    assert_eq!(plan.video.bitrate_bps, 40_000_000);
    assert_eq!((plan.video.height, plan.video.fps), (2160, 120.0));
    assert_eq!(arg_after(&plan.passes[0], "-vf"), None);
    let plan = p(&info, &req(size(10), None, all_tracks()), &caps());
    assert_eq!(
        (plan.video.width, plan.video.height, plan.video.fps),
        (1280, 720, 30.0)
    );
}

#[test]
fn source_720p30_never_scaled_up_or_below_30() {
    let info = clip(1280, 720, 30.0, 30.0, 15_000_000);
    for mb in [2, 5, 10, 20, 50, 100, 1000] {
        let plan = p(&info, &req(size(mb), None, all_tracks()), &caps());
        assert!(plan.video.height <= 720, "{mb}");
        assert_eq!(plan.video.fps, 30.0, "{mb}");
    }
    let plan = p(&info, &req(size(10), None, all_tracks()), &caps());
    assert_eq!(plan.video.height, 720);
    assert!(!plan.video.copy);
    assert_eq!(arg_after(&plan.passes[0], "-vf"), None);
    let plan = p(&info, &req(size(2), None, all_tracks()), &caps());
    assert_eq!((plan.video.width, plan.video.height), (640, 360));
    assert_eq!(plan.audio.bitrate_bps, 96_000);
    let plan = p(&info, &req(size(20), None, all_tracks()), &caps());
    assert!(plan.video.copy);
    // A source smaller than 360 lines with a starved budget stays at its own height.
    let tiny = clip(426, 240, 30.0, 30.0, 15_000_000);
    let plan = p(&tiny, &req(size(1), None, vec![]), &caps());
    assert_eq!(plan.video.height, 240);
}

#[test]
fn fps_halving_stops_at_30() {
    // 50 fps halves to 30, not 25.
    let info = clip(1920, 1080, 50.0, 30.0, 75_000_000);
    let plan = p(&info, &req(size(10), None, all_tracks()), &caps());
    assert_eq!(plan.video.fps, 30.0);
    // 59.94 counts as 60 and is not "changed" when kept.
    let info = clip(1920, 1080, 59.94, 30.0, 75_000_000);
    let plan = p(&info, &req(size(50), None, all_tracks()), &caps());
    assert_eq!(plan.video.fps, 59.94);
    assert_eq!(arg_after(&plan.passes[0], "-vf"), None);
}

#[test]
fn hardware_encoders() {
    let plan = p(
        &source(),
        &req(size(20), None, all_tracks()),
        &caps_hw_only(),
    );
    assert_eq!(plan.video.encoder, "h264_nvenc");
    assert!(!plan.video.two_pass);
    assert_eq!(plan.passes.len(), 1);
    let a = &plan.passes[0];
    for (k, v) in [
        ("-c:v", "h264_nvenc"),
        ("-preset", "p6"),
        ("-rc", "vbr"),
        ("-multipass", "fullres"),
        ("-profile:v", "high"),
    ] {
        assert!(has_pair(a, k, v), "{k} {v}");
    }
    assert!(!a.iter().any(|x| x == "-pass" || x == "-passlogfile"));
    let amf = FfmpegCaps {
        has_nvenc: false,
        ..caps_hw_only()
    };
    assert_eq!(
        p(&source(), &req(size(20), None, all_tracks()), &amf)
            .video
            .encoder,
        "h264_amf"
    );
    let qsv = FfmpegCaps {
        has_amf: false,
        ..amf.clone()
    };
    let plan = p(&source(), &req(size(20), None, all_tracks()), &qsv);
    assert_eq!(plan.video.encoder, "h264_qsv");
    assert!(has_pair(&plan.passes[0], "-pix_fmt", "nv12"));
    let mf = FfmpegCaps {
        has_qsv: false,
        ..qsv.clone()
    };
    assert_eq!(
        p(&source(), &req(size(20), None, all_tracks()), &mf)
            .video
            .encoder,
        "h264_mf"
    );
    let none = FfmpegCaps {
        has_mf: false,
        ..mf
    };
    let e = crate::plan(&source(), &req(size(20), None, all_tracks()), &none).unwrap_err();
    assert_eq!(e.code(), "ffmpeg_unusable");
    // Full quality needs no encoder at all.
    assert!(
        crate::plan(
            &source(),
            &req(
                Preset::FullQuality { keep_tracks: false },
                None,
                all_tracks()
            ),
            &none
        )
        .is_ok()
    );
    // Fallback order.
    assert_eq!(Encoder::Nvenc.next_hardware(&caps()), Some(Encoder::Amf));
    assert_eq!(Encoder::Nvenc.next_hardware(&qsv), Some(Encoder::Qsv));
    assert_eq!(Encoder::Mf.next_hardware(&caps()), None);
    assert_eq!(Encoder::X264.next_hardware(&caps()), None);
}

// ---- mix chain ----

#[test]
fn mix_chain_rules() {
    let lim = LIMITER;
    assert_eq!(mix_chain(&[]), Mix::None);
    assert_eq!(mix_chain(&[(1, 0.0)]), Mix::Direct(1));
    assert_eq!(
        mix_chain(&[(0, 6.0)]),
        Mix::Graph(format!("[0:a:0]volume=6dB,{lim}[aout]"))
    );
    assert_eq!(
        mix_chain(&[(2, -6.5)]),
        Mix::Graph("[0:a:2]volume=-6.5dB[aout]".into())
    );
    assert_eq!(
        mix_chain(&[(0, 0.0), (1, -3.5)]),
        Mix::Graph(format!(
            "[0:a:1]volume=-3.5dB[a1];[0:a:0][a1]amix=inputs=2:normalize=0:dropout_transition=0,{lim}[aout]"
        ))
    );
    assert_eq!(
        mix_chain(&[(0, 12.0), (1, 12.0), (2, -0.25)]),
        Mix::Graph(format!(
            "[0:a:0]volume=12dB[a0];[0:a:1]volume=12dB[a1];[0:a:2]volume=-0.25dB[a2];\
             [a0][a1][a2]amix=inputs=3:normalize=0:dropout_transition=0,{lim}[aout]"
        ))
    );
}

#[test]
fn mute_and_gain_combinations_in_plans() {
    let info = source();
    let fc = |tracks: Vec<TrackMix>| -> (ExportPlan, Option<String>) {
        let plan = p(&info, &req(size(20), None, tracks), &caps());
        let f = arg_after(&plan.passes[1], "-filter_complex").map(str::to_owned);
        (plan, f)
    };
    // All muted (by flag, by -60 dB, or not listed).
    for tracks in [
        vec![mix(0, 0.0, true), mix(1, 3.0, true), mix(2, 0.0, true)],
        vec![
            mix(0, -60.0, false),
            mix(1, -75.0, false),
            mix(2, 0.0, true),
        ],
        vec![],
    ] {
        let (plan, f) = fc(tracks);
        assert_eq!(f, None);
        assert_eq!(plan.audio.tracks, 0);
        assert_eq!(plan.audio.bitrate_bps, 0);
        assert!(
            !plan.passes[1]
                .iter()
                .any(|a| a.starts_with("0:a") || a == "-c:a")
        );
    }
    // One track at 0 dB: mapped directly and re-encoded at the target's audio bitrate.
    let (plan, f) = fc(vec![
        mix(0, 0.0, true),
        mix(1, 0.0, false),
        mix(2, -60.0, false),
    ]);
    assert_eq!(f, None);
    assert!(has_pair(&plan.passes[1], "-map", "0:a:1"));
    assert_eq!(arg_after(&plan.passes[1], "-b:a"), Some("128000"));
    assert_eq!(plan.audio.tracks, 1);
    // One boosted track gets the limiter, one cut track does not.
    let (_, f) = fc(vec![mix(2, 4.0, false)]);
    assert_eq!(f.unwrap(), format!("[0:a:2]volume=4dB,{LIMITER}[aout]"));
    let (_, f) = fc(vec![mix(2, -4.0, false), mix(0, 0.0, true)]);
    assert_eq!(f.unwrap(), "[0:a:2]volume=-4dB[aout]");
    // Gains are rounded to two decimals, clamped at +12, and -59.99 is still audible.
    let (_, f) = fc(vec![
        mix(0, 2.333, false),
        mix(1, 15.0, false),
        mix(2, -59.99, false),
    ]);
    assert_eq!(
        f.unwrap(),
        format!(
            "[0:a:0]volume=2.33dB[a0];[0:a:1]volume=12dB[a1];[0:a:2]volume=-59.99dB[a2];\
             [a0][a1][a2]amix=inputs=3:normalize=0:dropout_transition=0,{LIMITER}[aout]"
        )
    );
    // Listing order does not matter: file order is used.
    let (_, f) = fc(vec![mix(2, 0.0, false), mix(0, 0.0, false)]);
    assert!(f.unwrap().starts_with("[0:a:0][0:a:2]amix=inputs=2"));
}

#[test]
fn gain_formatting() {
    assert_eq!(fmt_gain(6.0), "6");
    assert_eq!(fmt_gain(-3.5), "-3.5");
    assert_eq!(fmt_gain(2.33), "2.33");
    assert_eq!(fmt_gain(-0.0), "0");
    assert_eq!(fmt_gain(-0.001), "0");
    assert_eq!(round_gain(0.004), 0.0);
    assert_eq!(round_gain(-0.004), 0.0);
    assert!(round_gain(-0.004).is_sign_positive());
    assert_eq!(round_gain(2.333), 2.33);
}

// ---- full quality ----

#[test]
fn full_quality_file_copy() {
    let fq = Preset::FullQuality { keep_tracks: true };
    for trim in [
        None,
        Some((0.0, 30.0)),
        Some((-1.0, 99.0)),
        Some((0.0004, 29.9995)),
    ] {
        let plan = p(&source(), &req(fq, trim, all_tracks()), &caps());
        assert!(plan.file_copy, "{trim:?}");
        assert!(plan.passes.is_empty());
        assert_eq!(plan.audio.tracks, 3);
        assert_eq!((plan.in_s, plan.out_s), (0.0, 30.0));
    }
    // Any change makes it a remux.
    let mut t = all_tracks();
    t[1].gain_db = 1.0;
    assert!(!p(&source(), &req(fq, None, t), &caps()).file_copy);
    let mut t = all_tracks();
    t[2].muted = true;
    assert!(!p(&source(), &req(fq, None, t), &caps()).file_copy);
    assert!(
        !p(
            &source(),
            &req(fq, None, all_tracks()[..2].to_vec()),
            &caps()
        )
        .file_copy
    );
    assert!(
        !p(
            &source(),
            &req(fq, Some((1.0, 30.0)), all_tracks()),
            &caps()
        )
        .file_copy
    );
    let fq_mix = Preset::FullQuality { keep_tracks: false };
    assert!(!p(&source(), &req(fq_mix, None, all_tracks()), &caps()).file_copy);
}

#[test]
fn full_quality_keep_tracks_mixed_copy_and_reencode() {
    let fq = Preset::FullQuality { keep_tracks: true };
    let tracks = vec![mix(0, 6.0, false), mix(1, 0.0, true), mix(2, 0.0, false)];
    let plan = p(&source(), &req(fq, Some((3.3, 8.0)), tracks), &caps());
    assert!(!plan.file_copy && plan.video.copy);
    assert_eq!(plan.audio.tracks, 2);
    assert!(!plan.audio.copy && !plan.audio.mix_to_one);
    assert_eq!(plan.audio.bitrate_bps, 192_000);
    assert_eq!(plan.in_s, 3.0);
    assert_eq!(plan.out_s, 8.0);
    assert!((plan.duration_s - 5.0).abs() < 1e-9);
    let a = &plan.passes[0];
    assert_eq!(arg_after(a, "-ss"), Some("3.000000"));
    assert_eq!(arg_after(a, "-t"), Some("5.000000"));
    assert!(a.iter().position(|x| x == "-ss") < a.iter().position(|x| x == "-i"));
    assert_eq!(
        arg_after(a, "-filter_complex"),
        Some(format!("[0:a:0]volume=6dB,{LIMITER}[o0]").as_str())
    );
    let maps: Vec<&str> = a
        .windows(2)
        .filter(|w| w[0] == "-map")
        .map(|w| w[1].as_str())
        .collect();
    assert_eq!(maps, ["0:v:0", "[o0]", "0:a:2"]);
    assert!(has_pair(a, "-c:v", "copy"));
    assert!(has_pair(a, "-c:a:0", "aac"));
    assert!(has_pair(a, "-b:a:0", "192000"));
    assert!(has_pair(a, "-ar:a:0", "48000"));
    assert!(has_pair(a, "-ac:a:0", "2"));
    assert!(has_pair(a, "-c:a:1", "copy"));
    assert!(has_pair(a, "-metadata:s:a:0", "title=Game"));
    assert!(has_pair(a, "-metadata:s:a:0", "handler_name=Game"));
    assert!(has_pair(a, "-metadata:s:a:1", "title=Mic"));
    assert!(has_pair(a, "-metadata:s:a:1", "handler_name=Mic"));
    assert!(has_pair(a, "-disposition:a:0", "default"));
    assert!(has_pair(a, "-disposition:a:1", "0"));
    // All three at 0 dB but trimmed: everything copied.
    let plan = p(&source(), &req(fq, Some((3.3, 8.0)), all_tracks()), &caps());
    assert!(plan.audio.copy);
    assert_eq!(plan.audio.bitrate_bps, 0);
    assert_eq!(arg_after(&plan.passes[0], "-filter_complex"), None);
}

#[test]
fn full_quality_mixed_to_one() {
    let fq = Preset::FullQuality { keep_tracks: false };
    let plan = p(&source(), &req(fq, None, all_tracks()), &caps());
    assert!(plan.video.copy && plan.audio.mix_to_one);
    assert_eq!(plan.audio.tracks, 1);
    assert_eq!(plan.audio.bitrate_bps, 192_000);
    let a = &plan.passes[0];
    assert!(
        arg_after(a, "-filter_complex")
            .unwrap()
            .contains("amix=inputs=3")
    );
    assert_eq!(arg_after(a, "-b:a"), Some("192000"));
    assert!(!a.iter().any(|x| x == "-ss" || x == "-t"));
    // One audible track at 0 dB is simply copied.
    let plan = p(
        &source(),
        &req(fq, None, vec![mix(0, 0.0, false), mix(1, 0.0, true)]),
        &caps(),
    );
    assert!(plan.audio.copy);
    assert!(has_pair(&plan.passes[0], "-map", "0:a:0"));
    assert!(has_pair(&plan.passes[0], "-c:a", "copy"));
    // Nothing audible: no audio.
    let plan = p(&source(), &req(fq, None, vec![]), &caps());
    assert_eq!(plan.audio.tracks, 0);
    assert!(!plan.passes[0].iter().any(|x| x.starts_with("0:a")));
}

// ---- trimming ----

#[test]
fn in_point_snapping() {
    let fq = Preset::FullQuality { keep_tracks: true };
    let info = source();
    // Exactly on a keyframe.
    let plan = p(&info, &req(fq, Some((4.0, 9.0)), all_tracks()), &caps());
    assert_eq!(plan.in_s, 4.0);
    assert_eq!(arg_after(&plan.passes[0], "-ss"), Some("4.000000"));
    // Keyframe times with float noise below the exact value still round up onto the keyframe.
    let mut noisy = info.clone();
    noisy.keyframe_times_s = (0..30).map(|i| i as f64 - 1e-10).collect();
    noisy.keyframe_times_s[0] = 0.0;
    let plan = p(&noisy, &req(fq, Some((3.5, 9.0)), all_tracks()), &caps());
    assert_eq!(arg_after(&plan.passes[0], "-ss"), Some("3.000000"));
    // Keyframes that are not on whole microseconds round up.
    let mut odd = info.clone();
    odd.keyframe_times_s = vec![0.0, 1.0000004, 2.0000001];
    let plan = p(&odd, &req(fq, Some((1.5, 9.0)), all_tracks()), &caps());
    assert_eq!(plan.in_s, 1.0000004);
    assert_eq!(arg_after(&plan.passes[0], "-ss"), Some("1.000001"));
    // Before the first keyframe: start of the file, no seek.
    let mut late = info.clone();
    late.keyframe_times_s = vec![0.5, 1.5, 2.5];
    let plan = p(&late, &req(fq, Some((0.2, 9.0)), all_tracks()), &caps());
    assert_eq!(plan.in_s, 0.0);
    assert_eq!(arg_after(&plan.passes[0], "-ss"), None);
    assert_eq!(arg_after(&plan.passes[0], "-t"), Some("9.000000"));
    // No keyframe list at all.
    late.keyframe_times_s.clear();
    assert_eq!(
        p(&late, &req(fq, Some((5.0, 9.0)), all_tracks()), &caps()).in_s,
        0.0
    );
    // A size-targeted encode keeps the exact in-point.
    let plan = p(
        &info,
        &req(size(5), Some((3.3, 8.0)), all_tracks()),
        &caps(),
    );
    assert!(!plan.video.copy);
    assert_eq!(plan.in_s, 3.3);
    assert_eq!(arg_after(&plan.passes[0], "-ss"), Some("3.300000"));
    assert_eq!(arg_after(&plan.passes[1], "-t"), Some("4.700000"));
    assert!((plan.duration_s - 4.7).abs() < 1e-9);
    // A size-targeted copy snaps.
    let plan = p(
        &info,
        &req(size(1000), Some((3.3, 8.0)), all_tracks()),
        &caps(),
    );
    assert!(plan.video.copy);
    assert_eq!(plan.in_s, 3.0);
}

#[test]
fn seek_formatting() {
    assert_eq!(fmt_seek(3.0), "3.000000");
    assert_eq!(fmt_seek(2.999_999_999_9), "3.000000");
    assert_eq!(fmt_seek(3.000_000_000_1), "3.000000");
    assert_eq!(fmt_seek(3.000_000_4), "3.000001");
    assert_eq!(fmt_seek(0.0), "0.000000");
    assert_eq!(fmt_secs(4.7), "4.700000");
    assert_eq!(snap_back(&[0.0, 1.0, 2.0], 1.9999), 1.0);
    assert_eq!(snap_back(&[0.0, 1.0, 2.0], 1.9999999), 2.0); // within 1 us
    assert_eq!(snap_back(&[0.0, 1.0, 2.0], 1.9999995 + 0.0000006), 2.0);
    assert_eq!(snap_back(&[], 5.0), 0.0);
    assert_eq!(even(1279.5), 1280);
    assert_eq!(even(853.33), 854);
    assert_eq!(even(0.0), 2);
}

#[test]
fn trim_validation() {
    let fq = Preset::FullQuality { keep_tracks: true };
    let info = source();
    let bad = |trim: (f64, f64)| {
        let e = crate::plan(&info, &req(fq, Some(trim), all_tracks()), &caps()).unwrap_err();
        assert_eq!(e.code(), "invalid_request", "{trim:?}");
    };
    bad((5.0, 5.05));
    bad((8.0, 3.0));
    bad((f64::NAN, 3.0));
    bad((0.0, f64::INFINITY));
    bad((31.0, 40.0)); // clamps to 30..30
    bad((-5.0, 0.05));
    // Exactly 0.1 s is enough; the out-point is clamped to the end.
    let plan = p(&info, &req(fq, Some((5.0, 5.1)), all_tracks()), &caps());
    assert!((plan.out_s - 5.1).abs() < 1e-12);
    let plan = p(&info, &req(fq, Some((20.5, 99.0)), all_tracks()), &caps());
    assert_eq!((plan.in_s, plan.out_s), (20.0, 30.0));
}

#[test]
fn request_validation() {
    let fq = Preset::FullQuality { keep_tracks: true };
    let info = source();
    let code = |r: ExportRequest| crate::plan(&info, &r, &caps()).unwrap_err().code();
    assert_eq!(
        code(req(fq, None, vec![mix(3, 0.0, false)])),
        "invalid_request"
    );
    assert_eq!(
        code(req(fq, None, vec![mix(1, 0.0, false), mix(1, 0.0, true)])),
        "invalid_request"
    );
    assert_eq!(
        code(req(fq, None, vec![mix(1, f32::NAN, false)])),
        "invalid_request"
    );
    let mut same = req(fq, None, all_tracks());
    same.output = same.input.clone();
    assert_eq!(code(same), "invalid_request");
    let mut novideo = info.clone();
    novideo.tracks.remove(0);
    let e = crate::plan(&novideo, &req(fq, None, vec![]), &caps()).unwrap_err();
    assert_eq!(e.code(), "invalid_request");
    let mut empty_video = info.clone();
    empty_video.tracks[0].sample_count = 0;
    assert!(crate::plan(&empty_video, &req(fq, None, vec![]), &caps()).is_err());
}

#[test]
fn empty_tracks_are_ignored() {
    let mut info = source();
    info.tracks[3].sample_count = 0; // Mic is empty
    info.tracks[3].bytes = 0;
    let fq = Preset::FullQuality { keep_tracks: true };
    // Game and Comms listed unchanged: a file copy, with two audio tracks.
    let plan = p(&info, &req(fq, None, all_tracks()[..2].to_vec()), &caps());
    assert!(plan.file_copy);
    assert_eq!(plan.audio.tracks, 2);
    // Mic listed with a gain changes nothing.
    let plan = p(
        &info,
        &req(
            fq,
            None,
            vec![mix(0, 0.0, false), mix(1, 0.0, false), mix(2, 6.0, false)],
        ),
        &caps(),
    );
    assert!(plan.file_copy);
    // Remux and mix leave it out.
    let plan = p(&info, &req(fq, Some((2.0, 9.0)), all_tracks()), &caps());
    assert_eq!(plan.audio.tracks, 2);
    assert!(!plan.passes[0].iter().any(|a| a.contains("0:a:2")));
    let plan = p(&info, &req(size(20), None, all_tracks()), &caps());
    let f = arg_after(&plan.passes[1], "-filter_complex").unwrap();
    assert!(f.starts_with("[0:a:0][0:a:1]amix=inputs=2"), "{f}");
    // Only the empty track listed: no audio.
    let plan = p(
        &info,
        &req(size(20), None, vec![mix(2, 0.0, false)]),
        &caps(),
    );
    assert_eq!(plan.audio.tracks, 0);
}

#[test]
fn plan_is_fast() {
    let info = source();
    let start = std::time::Instant::now();
    for i in 0..1000 {
        let trim = Some((i as f64 * 0.01, 25.0));
        for mb in [10, 20, 50, 100, 1000] {
            let _ = crate::plan(&info, &req(size(mb), trim, all_tracks()), &caps());
        }
        let _ = crate::plan(
            &info,
            &req(
                Preset::FullQuality { keep_tracks: true },
                trim,
                all_tracks(),
            ),
            &caps(),
        );
    }
    let per_plan = start.elapsed() / 6000;
    println!("plan: {per_plan:?} each");
    assert!(per_plan < std::time::Duration::from_millis(1));
}

// ---- serde ----

#[test]
fn serde_round_trips() {
    let r = req(
        size(20),
        Some((1.5, 9.25)),
        vec![mix(0, -3.5, false), mix(2, 0.0, true)],
    );
    let j = serde_json::to_value(&r).unwrap();
    assert_eq!(
        j["preset"],
        serde_json::json!({"kind": "target_size", "bytes": 20_000_000})
    );
    assert_eq!(j["trim"], serde_json::json!({"in_s": 1.5, "out_s": 9.25}));
    assert_eq!(
        j["tracks"][0],
        serde_json::json!({"index": 0, "gain_db": -3.5, "muted": false})
    );
    let back: ExportRequest = serde_json::from_value(j).unwrap();
    assert_eq!(back, r);
    let fq: Preset = serde_json::from_str(r#"{"kind":"full_quality","keep_tracks":true}"#).unwrap();
    assert_eq!(fq, Preset::FullQuality { keep_tracks: true });

    let plan = p(&source(), &req(size(10), None, all_tracks()), &caps());
    let s = serde_json::to_string(&plan).unwrap();
    assert!(s.contains("\"file_copy\":false") && s.contains("\"estimated_bytes\""));
    let back: ExportPlan = serde_json::from_str(&s).unwrap();
    assert_eq!(back, plan);

    let pr = crate::Progress {
        stage: crate::Stage::Encoding { pass: 1, passes: 2 },
        fraction: 0.5,
    };
    assert_eq!(
        serde_json::to_value(pr).unwrap(),
        serde_json::json!({"stage": {"kind": "encoding", "pass": 1, "passes": 2}, "fraction": 0.5})
    );
    let st = crate::Stage::Retrying {
        attempt: 1,
        over_percent: 3.5,
    };
    let back: crate::Stage = serde_json::from_value(serde_json::to_value(st).unwrap()).unwrap();
    assert_eq!(back, st);
    assert_eq!(
        serde_json::to_value(crate::Stage::Finishing).unwrap(),
        serde_json::json!({"kind": "finishing"})
    );

    let c = caps();
    let j = serde_json::to_value(&c).unwrap();
    assert_eq!(j["source"], serde_json::json!({"kind": "path"}));
    assert_eq!(j["has_libx264"], serde_json::json!(true));
    assert_eq!(serde_json::from_value::<FfmpegCaps>(j).unwrap(), c);

    let res = crate::ExportResult {
        output: PathBuf::from(r"C:\x.mp4"),
        bytes: 5,
        attempts: 1,
        plan,
    };
    let back: crate::ExportResult =
        serde_json::from_str(&serde_json::to_string(&res).unwrap()).unwrap();
    assert_eq!(back, res);
}

#[test]
fn part_path_and_urls() {
    assert_eq!(
        part_path(std::path::Path::new(r"C:\e\clip 20MB.mp4")),
        std::path::Path::new(r"C:\e\clip 20MB.part.mp4")
    );
    assert_eq!(
        file_url(std::path::Path::new(r"C:\a b\c.mp4")).unwrap(),
        r"file:C:\a b\c.mp4"
    );
}

#[test]
fn hardware_first_attempt_below_budget() {
    let r = req(size(20), None, all_tracks());
    let x264 = p(&source(), &r, &caps());
    let budget = x264.video.bitrate_bps;
    assert!((budget as i64 - 5_045_333).abs() <= 1);
    let only = |e: &str| FfmpegCaps {
        has_libx264: false,
        has_nvenc: e == "nvenc",
        has_amf: e == "amf",
        has_qsv: e == "qsv",
        has_mf: e == "mf",
        ..caps()
    };
    for (e, name) in [
        ("nvenc", "h264_nvenc"),
        ("amf", "h264_amf"),
        ("qsv", "h264_qsv"),
        ("mf", "h264_mf"),
    ] {
        let plan = p(&source(), &r, &only(e));
        assert_eq!(plan.video.encoder, name);
        let want = (5_045_333.333_f64 * HW_FIRST_ATTEMPT).round() as u64;
        assert_eq!(plan.video.bitrate_bps, want, "{name}");
        let a = &plan.passes[0];
        assert_eq!(arg_after(a, "-b:v"), Some(want.to_string().as_str()));
        assert_eq!(
            arg_after(a, "-maxrate"),
            Some((want * 3 / 2).to_string().as_str())
        );
        let est = ((want + 128_000) as f64 * 30.0 / 8.0) as u64;
        assert_eq!(plan.estimated_bytes, est, "{name}");
    }
    // Copies are not affected.
    let copy = p(
        &source(),
        &req(size(100), None, all_tracks()),
        &only("nvenc"),
    );
    assert!(copy.video.copy);
    assert_eq!(copy.estimated_bytes, 75_000_000 + 480_000 + 65_536);
    // An explicit override (corrective encode) is used as given.
    let o = PlanOptions {
        video_bps: Some(1_000_000),
        ..PlanOptions::preview()
    };
    let b = build(&source(), &r, &only("nvenc"), &o).unwrap();
    assert_eq!(b.plan.video.bitrate_bps, 1_000_000);
}

#[test]
fn kept_tracks_boosted_get_limiter() {
    let fq = Preset::FullQuality { keep_tracks: true };
    let tracks = vec![mix(0, 6.0, false), mix(1, -6.0, false), mix(2, 0.0, false)];
    let plan = p(&source(), &req(fq, Some((3.3, 8.0)), tracks), &caps());
    let a = &plan.passes[0];
    assert_eq!(
        arg_after(a, "-filter_complex").unwrap(),
        format!("[0:a:0]volume=6dB,{LIMITER}[o0];[0:a:1]volume=-6dB[o1]")
    );
    assert_eq!(LIMITER, "alimiter=limit=0.891:level=false:latency=true");
    let maps: Vec<&str> = a
        .windows(2)
        .filter(|w| w[0] == "-map")
        .map(|w| w[1].as_str())
        .collect();
    assert_eq!(maps, ["0:v:0", "[o0]", "[o1]", "0:a:2"]);
    assert!(has_pair(a, "-c:a:0", "aac"));
    assert!(has_pair(a, "-c:a:1", "aac"));
    assert!(has_pair(a, "-c:a:2", "copy"));
}

// ---------------------------------------------------------------------------------------------
// Crop

#[test]
fn a_crop_is_encoded_at_full_quality() {
    let full = Preset::FullQuality { keep_tracks: true };
    let r = cropped(req(full, Some((3.3, 9.3)), all_tracks()), 656, 0, 608, 1080);
    let plan = p(&source(), &r, &caps());
    assert!(!plan.file_copy && !plan.video.copy);
    assert_eq!((plan.video.width, plan.video.height), (608, 1080));
    assert_eq!(plan.video.fps, 60.0);
    // Less than the 20 Mbps of the whole picture, more than its share of the area.
    let bps = plan.video.bitrate_bps as f64;
    assert!(bps < 20e6 && bps > 20e6 * 608.0 / 1920.0, "{bps}");
    // No keyframe to wait for.
    assert_eq!((plan.in_s, plan.out_s), (3.3, 9.3));
    // The sound is still copied, all three tracks.
    assert!(plan.audio.copy);
    assert_eq!(plan.audio.tracks, 3);
    for args in &plan.passes {
        assert_eq!(arg_after(args, "-vf"), Some("crop=608:1080:656:0"));
        assert_eq!(arg_after(args, "-ss"), Some("3.300000"));
    }
}

#[test]
fn a_crop_comes_before_scaling() {
    let r = cropped(req(size(5), None, all_tracks()), 420, 0, 1080, 1080);
    let plan = p(&source(), &r, &caps());
    assert_eq!(plan.video.width, plan.video.height);
    assert!(plan.video.height < 1080);
    let vf = arg_after(&plan.passes[0], "-vf").unwrap();
    assert!(vf.starts_with("crop=1080:1080:420:0,"), "{vf}");
    // A smaller picture keeps more of its lines in the same size.
    let whole = p(&source(), &req(size(5), None, all_tracks()), &caps());
    assert!(plan.video.height >= whole.video.height);
    // A clip that fits as it is, is still encoded when it is cropped.
    let small = clip(1920, 1080, 60.0, 5.0, 2_000_000);
    let r = req(size(50), None, all_tracks());
    assert!(p(&small, &r, &caps()).video.copy);
    let plan = p(&small, &cropped(r, 0, 0, 960, 540), &caps());
    assert!(!plan.video.copy);
    assert_eq!((plan.video.width, plan.video.height), (960, 540));
}

#[test]
fn crops_that_do_not_fit() {
    let full = Preset::FullQuality { keep_tracks: true };
    let r = req(full, None, all_tracks());
    // The whole picture is no crop.
    assert!(p(&source(), &cropped(r.clone(), 0, 0, 1920, 1080), &caps()).file_copy);
    // Odd edges go to even ones.
    let plan = p(&source(), &cropped(r.clone(), 101, 51, 801, 601), &caps());
    assert_eq!(
        arg_after(&plan.passes[0], "-vf"),
        Some("crop=800:600:100:50")
    );
    for (x, y, w, h) in [
        (0, 0, 1922, 1080),
        (1000, 0, 1000, 1080),
        (0, 1000, 400, 400),
        (0, 0, 100, 1080),
        (0, 0, 0, 0),
        (u32::MAX - 1, 0, 400, 400),
    ] {
        let e = crate::plan(&source(), &cropped(r.clone(), x, y, w, h), &caps()).unwrap_err();
        assert_eq!(e.code(), "invalid_request", "{w}x{h} at {x},{y}");
    }
}
