// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

//! Cross-checks against FFmpeg: a real H.264 + AAC clip is assembled into a `ClipSnapshot`,
//! written with `write_clip` and verified with `ffprobe` and a full `ffmpeg` decode; the reader
//! is run on FFmpeg-written files. Needs `ffmpeg` and `ffprobe` on PATH, so the tests are
//! marked `#[ignore = "hardware"]`; without the tools they print a skip message and pass.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Arc;

use yoink_media::{
    AudioChunk, AudioParams, AudioTrackSnapshot, ClipSnapshot, Gop, HNS_PER_SEC, Hns, SampleRef,
    VideoParams, frame_pts, sample_pts,
};
use yoink_mp4::{TrackKind, cut_clip, read_clip_info, write_clip};

const FPS: u32 = 60;
/// The clip starts at frame slot 600 (10 s) on the pipeline clock.
const START_SLOT: i64 = 600;
const START_SAMPLE: i64 = 10 * 48_000;
/// First-frame offsets of the Game, Comms and Mic tracks relative to the clip start.
const AUDIO_OFFSETS: [i64; 3] = [-1024, 0, 480];
const TONES: [u32; 3] = [440, 880, 1320];
const NAMES: [&str; 3] = ["Game", "Comms", "Mic"];

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!(
            "yoink-mp4-ffmpeg-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn tools_available() -> bool {
    let ok = |tool: &str| {
        Command::new(tool)
            .arg("-version")
            .output()
            .is_ok_and(|o| o.status.success())
    };
    if ok("ffmpeg") && ok("ffprobe") {
        true
    } else {
        println!("SKIPPED: ffmpeg and ffprobe must be on PATH for this test");
        false
    }
}

fn run(cmd: &mut Command) -> Output {
    let out = cmd.output().expect("spawn");
    assert!(
        out.status.success(),
        "{cmd:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

fn ffmpeg(args: &[&str]) -> Output {
    run(Command::new("ffmpeg")
        .args(["-hide_banner", "-v", "error", "-y"])
        .args(args))
}

/// Generates the raw elementary streams: `v.h264` (Annex B with AUDs) and `a{0,1,2}.aac`.
fn make_streams(dir: &Path) -> (PathBuf, [PathBuf; 3]) {
    let video = dir.join("v.h264");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=1280x720:rate=60:duration=5",
        "-pix_fmt",
        "yuv420p",
        "-c:v",
        "libx264",
        "-profile:v",
        "high",
        "-preset",
        "veryfast",
        "-bf",
        "0",
        "-g",
        "60",
        "-keyint_min",
        "60",
        "-sc_threshold",
        "0",
        "-x264-params",
        "aud=1",
        "-bsf:v",
        "h264_mp4toannexb",
        "-f",
        "h264",
        video.to_str().unwrap(),
    ]);
    let audio = std::array::from_fn(|k| {
        let p = dir.join(format!("a{k}.aac"));
        ffmpeg(&[
            "-f",
            "lavfi",
            "-i",
            &format!("sine=frequency={}:sample_rate=48000:duration=6", TONES[k]),
            "-ac",
            "2",
            "-c:a",
            "aac",
            "-b:a",
            "160k",
            "-f",
            "adts",
            p.to_str().unwrap(),
        ]);
        p
    });
    (video, audio)
}

/// Splits an Annex B stream into NAL units (start codes and trailing zero bytes removed).
fn annexb_nals(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            starts.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut nals = Vec::new();
    for (n, &s) in starts.iter().enumerate() {
        let mut end = starts.get(n + 1).map_or(data.len(), |&next| next - 3);
        while end > s && data[end - 1] == 0 {
            end -= 1;
        }
        if end > s {
            nals.push(&data[s..end]);
        }
    }
    nals
}

struct Video {
    sps: Vec<u8>,
    pps: Vec<u8>,
    /// AVCC access units and whether each is an IDR.
    access_units: Vec<(Vec<u8>, bool)>,
}

/// Splits the stream into access units at the AUDs and converts them to AVCC, dropping SPS,
/// PPS and AUD NAL units.
fn parse_video(data: &[u8]) -> Video {
    let mut v = Video {
        sps: Vec::new(),
        pps: Vec::new(),
        access_units: Vec::new(),
    };
    let mut current: Option<(Vec<u8>, bool)> = None;
    for nal in annexb_nals(data) {
        match nal[0] & 0x1f {
            9 => {
                if let Some(au) = current.take() {
                    v.access_units.push(au);
                }
                current = Some((Vec::new(), false));
            }
            7 => {
                if v.sps.is_empty() {
                    v.sps = nal.to_vec();
                }
            }
            8 => {
                if v.pps.is_empty() {
                    v.pps = nal.to_vec();
                }
            }
            t => {
                let au = current.as_mut().expect("stream starts with an AUD");
                au.0.extend_from_slice(&(nal.len() as u32).to_be_bytes());
                au.0.extend_from_slice(nal);
                au.1 |= t == 5;
            }
        }
    }
    if let Some(au) = current {
        v.access_units.push(au);
    }
    v
}

/// Strips ADTS headers; returns the raw AAC frames and the AudioSpecificConfig.
fn parse_adts(data: &[u8]) -> (Vec<Vec<u8>>, Vec<u8>) {
    let mut frames = Vec::new();
    let mut asc = Vec::new();
    let mut i = 0;
    while i + 7 <= data.len() {
        let h = &data[i..];
        assert!(h[0] == 0xff && h[1] & 0xf0 == 0xf0, "ADTS sync at {i}");
        let protection_absent = h[1] & 1 == 1;
        let profile = h[2] >> 6;
        let sfi = (h[2] >> 2) & 0x0f;
        let channels = ((h[2] & 1) << 2) | (h[3] >> 6);
        let len = (usize::from(h[3] & 3) << 11) | (usize::from(h[4]) << 3) | usize::from(h[5] >> 5);
        assert_eq!(h[6] & 3, 0, "one raw data block per ADTS frame");
        let header = if protection_absent { 7 } else { 9 };
        frames.push(h[header..len].to_vec());
        if asc.is_empty() {
            let v =
                (u16::from(profile + 1) << 11) | (u16::from(sfi) << 7) | (u16::from(channels) << 3);
            asc = v.to_be_bytes().to_vec();
        }
        i += len;
    }
    (frames, asc)
}

fn build_snapshot(video: &Video, audio: &[(Vec<Vec<u8>>, Vec<u8>); 3]) -> ClipSnapshot {
    let n = video.access_units.len();
    assert_eq!(n, 300, "5 s at 60 fps");
    let mut gops: Vec<Arc<Gop>> = Vec::new();
    for (g, aus) in video.access_units.chunks(60).enumerate() {
        assert!(aus[0].1, "GOP {g} starts with an IDR");
        let mut data = Vec::new();
        let mut samples = Vec::new();
        for (i, (au, _)) in aus.iter().enumerate() {
            samples.push(SampleRef {
                pts: frame_pts(START_SLOT + (g * 60 + i) as i64, FPS),
                offset: data.len() as u32,
                len: au.len() as u32,
            });
            data.extend_from_slice(au);
        }
        gops.push(Arc::new(Gop { samples, data }));
    }
    let tracks = std::array::from_fn(|k| {
        let (frames, asc) = &audio[k];
        let mut chunks = Vec::new();
        for (c, group) in frames.chunks(47).enumerate() {
            let mut data = Vec::new();
            let mut samples = Vec::new();
            for (i, f) in group.iter().enumerate() {
                let j = (c * 47 + i) as i64;
                samples.push(SampleRef {
                    pts: sample_pts(START_SAMPLE + AUDIO_OFFSETS[k] + 1024 * j),
                    offset: data.len() as u32,
                    len: f.len() as u32,
                });
                data.extend_from_slice(f);
            }
            chunks.push(Arc::new(AudioChunk { samples, data }));
        }
        AudioTrackSnapshot {
            params: AudioParams {
                sample_rate: 48_000,
                channels: 2,
                bitrate_bps: 160_000,
                asc: asc.clone(),
            },
            chunks,
        }
    });
    ClipSnapshot {
        video: VideoParams {
            width: 1280,
            height: 720,
            fps: FPS,
            sps: video.sps.clone(),
            pps: video.pps.clone(),
        },
        gops,
        audio: tracks,
        start_pts: frame_pts(START_SLOT, FPS),
        end_pts: frame_pts(START_SLOT + n as i64, FPS),
        frame_duration: HNS_PER_SEC / FPS as Hns,
    }
}

/// `ffprobe -of flat` output as one key/value map per stream, plus the format section.
fn ffprobe_streams(path: &Path) -> (Vec<BTreeMap<String, String>>, BTreeMap<String, String>) {
    let out = run(Command::new("ffprobe").args([
        "-v",
        "error",
        "-show_format",
        "-show_streams",
        "-of",
        "flat",
        path.to_str().unwrap(),
    ]));
    assert!(
        out.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut streams: Vec<BTreeMap<String, String>> = Vec::new();
    let mut format = BTreeMap::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim_matches('"').to_string();
        if let Some(rest) = key.strip_prefix("streams.stream.") {
            let (idx, field) = rest.split_once('.').unwrap();
            let idx: usize = idx.parse().unwrap();
            if streams.len() <= idx {
                streams.resize_with(idx + 1, BTreeMap::new);
            }
            streams[idx].insert(field.to_string(), value);
        } else if let Some(field) = key.strip_prefix("format.") {
            format.insert(field.to_string(), value);
        }
    }
    (streams, format)
}

/// Top-level box types of a file, in order.
fn top_level_boxes(path: &Path) -> Vec<String> {
    let data = std::fs::read(path).unwrap();
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos + 8 <= data.len() {
        let size32 = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap()) as u64;
        let size = match size32 {
            0 => (data.len() - pos) as u64,
            1 => u64::from_be_bytes(data[pos + 8..pos + 16].try_into().unwrap()),
            n => n,
        };
        out.push(String::from_utf8_lossy(&data[pos + 4..pos + 8]).into_owned());
        pos += size as usize;
    }
    out
}

#[test]
#[ignore = "hardware"]
fn real_clip_plays_in_ffmpeg() {
    if !tools_available() {
        return;
    }
    let dir = TempDir::new("clip");
    let (video_path, audio_paths) = make_streams(&dir.0);
    let video = parse_video(&std::fs::read(&video_path).unwrap());
    assert_eq!(video.sps[1], 100, "High profile SPS");
    let audio = audio_paths
        .each_ref()
        .map(|p| parse_adts(&std::fs::read(p).unwrap()));
    for (frames, asc) in &audio {
        assert_eq!(asc, &[0x11, 0x90], "AAC-LC 48 kHz stereo");
        assert!(frames.len() > 240);
    }
    let snap = build_snapshot(&video, &audio);
    let clip = dir.0.join("clip.mp4");
    let meta = r#"{"app":"Yoink","version":"0.1.0"}"#;
    let t = std::time::Instant::now();
    let report = write_clip(&snap, meta, std::fs::File::create(&clip).unwrap()).unwrap();
    println!(
        "write_clip: {} bytes in {:?}, {} video samples, audio frames {:?}",
        report.bytes,
        t.elapsed(),
        report.video_samples,
        report.audio_frames
    );
    assert_eq!(report.video_samples, 300);
    assert_eq!(std::fs::metadata(&clip).unwrap().len(), report.bytes);

    // ffprobe: stream layout, codec parameters, names, durations and start times.
    let (streams, format) = ffprobe_streams(&clip);
    println!(
        "ffprobe format: duration={} start_time={} nb_streams={}",
        format["duration"], format["start_time"], format["nb_streams"]
    );
    for s in &streams {
        println!(
            "ffprobe stream {}: codec={} profile={} duration={} start_time={} handler={} default={} nb_frames={}",
            s["index"],
            s["codec_name"],
            s.get("profile").map_or("-", |v| v.as_str()),
            s["duration"],
            s["start_time"],
            s.get("tags.handler_name").map_or("-", |v| v.as_str()),
            s.get("disposition.default").map_or("-", |v| v.as_str()),
            s.get("nb_frames").map_or("-", |v| v.as_str()),
        );
    }
    assert_eq!(streams.len(), 4);
    let v = &streams[0];
    assert_eq!(v["codec_type"], "video");
    assert_eq!(v["codec_name"], "h264");
    assert_eq!(v["profile"], "High");
    assert_eq!((v["width"].as_str(), v["height"].as_str()), ("1280", "720"));
    assert_eq!(v["r_frame_rate"], "60/1");
    assert_eq!(v["avg_frame_rate"], "60/1");
    assert_eq!(v["color_primaries"], "bt709");
    assert_eq!(v["color_transfer"], "bt709");
    assert_eq!(v["color_space"], "bt709");
    assert_eq!(v["color_range"], "tv");
    let mut durations = vec![v["duration"].parse::<f64>().unwrap()];
    for k in 0..3 {
        let s = &streams[k + 1];
        assert_eq!(s["codec_type"], "audio");
        assert_eq!(s["codec_name"], "aac");
        assert_eq!(s["profile"], "LC");
        assert_eq!(s["sample_rate"], "48000");
        assert_eq!(s["channels"], "2");
        assert_eq!(s["tags.handler_name"], NAMES[k]);
        assert_eq!(s["disposition.default"], if k == 0 { "1" } else { "0" });
        durations.push(s["duration"].parse::<f64>().unwrap());
        // FFmpeg applies the edit list: the skipped priming part is not presented, an empty
        // edit delays the start.
        let start: f64 = s["start_time"].parse().unwrap();
        let expected = AUDIO_OFFSETS[k].max(0) as f64 / 48_000.0;
        assert!(
            (start - expected).abs() < 0.001,
            "{} start_time {start}, expected {expected}",
            NAMES[k]
        );
    }
    let (lo, hi) = durations
        .iter()
        .fold((f64::MAX, f64::MIN), |(lo, hi), &d| (lo.min(d), hi.max(d)));
    assert!(hi - lo < 0.05, "stream durations {durations:?}");

    // Every sample decodes.
    let out = Command::new("ffmpeg")
        .args(["-hide_banner", "-v", "error", "-xerror", "-i"])
        .arg(&clip)
        .args(["-map", "0", "-f", "null", "-"])
        .output()
        .unwrap();
    println!(
        "ffmpeg decode: exit={:?} stderr={:?}",
        out.status.code(),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success());
    assert!(out.stderr.is_empty());

    // Decoded video frame count equals the samples written.
    let out = run(Command::new("ffprobe").args([
        "-v",
        "error",
        "-select_streams",
        "v:0",
        "-count_frames",
        "-show_entries",
        "stream=nb_read_frames",
        "-of",
        "default=nw=1:nk=1",
        clip.to_str().unwrap(),
    ]));
    let decoded: u32 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap();
    println!("ffprobe nb_read_frames: {decoded}");
    assert_eq!(decoded, report.video_samples);

    // Our own reader on our own file.
    let info = read_clip_info(&clip).unwrap();
    assert_eq!(info.meta_json.as_deref(), Some(meta));
    assert_eq!(info.tracks.len(), 4);
    assert!((info.duration_s - 5.0).abs() < 1e-9);
    assert!((info.fps - 60.0).abs() < 1e-9);
    assert_eq!(info.keyframe_times_s, [0.0, 1.0, 2.0, 3.0, 4.0]);
    for k in 0..3 {
        let t = &info.tracks[k + 1];
        assert_eq!(t.name, NAMES[k]);
        assert!((t.start_offset_s - AUDIO_OFFSETS[k] as f64 / 48_000.0).abs() < 1e-9);
    }
}

/// The MD5 of every decoded picture of a file, in order.
fn frame_hashes(path: &Path) -> Vec<String> {
    let out = ffmpeg(&[
        "-i",
        path.to_str().unwrap(),
        "-map",
        "0:v",
        "-f",
        "framemd5",
        "-",
    ]);
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.rsplit(',').next())
        .map(|h| h.trim().to_owned())
        .collect()
}

/// A part cut out of a clip (D-65) decodes without a complaint, shows exactly the pictures of the
/// clip, and its sound starts with them.
#[test]
#[ignore = "hardware"]
fn a_cut_clip_plays_in_ffmpeg() {
    if !tools_available() {
        return;
    }
    let dir = TempDir::new("cut");
    let (video_path, audio_paths) = make_streams(&dir.0);
    let video = parse_video(&std::fs::read(&video_path).unwrap());
    let audio = audio_paths
        .each_ref()
        .map(|p| parse_adts(&std::fs::read(p).unwrap()));
    let snap = build_snapshot(&video, &audio);
    let clip = dir.0.join("clip.mp4");
    write_clip(&snap, "{}", std::fs::File::create(&clip).unwrap()).unwrap();

    let part = dir.0.join("part.mp4");
    let report = cut_clip(
        &clip,
        1.7,
        4.25,
        "{}",
        std::fs::File::create(&part).unwrap(),
    )
    .unwrap();
    assert!((report.start_s - 1.0).abs() < 1e-6, "{}", report.start_s);
    assert_eq!(report.write.video_samples, 195);
    let out = Command::new("ffmpeg")
        .args(["-hide_banner", "-v", "error", "-xerror", "-i"])
        .arg(&part)
        .args(["-map", "0", "-f", "null", "-"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(
        out.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(frame_hashes(&part), frame_hashes(&clip)[60..255]);
    let (streams, _) = ffprobe_streams(&part);
    assert_eq!(streams.len(), 4);
    for (k, s) in streams[1..].iter().enumerate() {
        assert_eq!(s["tags.handler_name"], NAMES[k]);
        let start: f64 = s["start_time"].parse().unwrap();
        let duration: f64 = s["duration"].parse().unwrap();
        assert!(start.abs() < 0.001, "{} starts at {start}", NAMES[k]);
        assert!(
            (duration - 3.25).abs() < 0.05,
            "{} lasts {duration}",
            NAMES[k]
        );
    }
}

#[test]
#[ignore = "hardware"]
fn reader_handles_ffmpeg_files() {
    if !tools_available() {
        return;
    }
    let dir = TempDir::new("reader");
    let (video_path, audio_paths) = make_streams(&dir.0);
    let plain = dir.0.join("plain.mp4");
    let fast = dir.0.join("fast.mp4");
    let mut args: Vec<String> = vec!["-framerate".into(), "60".into(), "-i".into()];
    args.push(video_path.to_str().unwrap().into());
    for p in &audio_paths {
        args.push("-i".into());
        args.push(p.to_str().unwrap().into());
    }
    for m in ["0", "1", "2", "3"] {
        args.push("-map".into());
        args.push(m.into());
    }
    // No -shortest: with stream copy from raw input it drops the audio streams.
    args.extend(["-c", "copy"].map(String::from));
    args.push(plain.to_str().unwrap().into());
    ffmpeg(&args.iter().map(String::as_str).collect::<Vec<_>>());
    ffmpeg(&[
        "-i",
        plain.to_str().unwrap(),
        "-map",
        "0",
        "-c",
        "copy",
        "-movflags",
        "+faststart",
        fast.to_str().unwrap(),
    ]);
    let plain_boxes = top_level_boxes(&plain);
    let fast_boxes = top_level_boxes(&fast);
    println!("plain.mp4 top level: {plain_boxes:?}");
    println!("fast.mp4 top level: {fast_boxes:?}");
    let pos = |b: &[String], t: &str| b.iter().position(|x| x == t).unwrap();
    assert!(pos(&plain_boxes, "moov") > pos(&plain_boxes, "mdat"));
    assert!(pos(&fast_boxes, "moov") < pos(&fast_boxes, "mdat"));

    for path in [&plain, &fast] {
        let info = read_clip_info(path).unwrap();
        println!(
            "{}: duration {:.4} s, fps {:.3}, keyframes {:?}",
            path.file_name().unwrap().to_string_lossy(),
            info.duration_s,
            info.fps,
            info.keyframe_times_s
        );
        for t in &info.tracks {
            println!(
                "  {:?} {} name={:?} ts={} dur={:.4} start={:.6} samples={} bytes={} enabled={} {}x{}",
                t.kind,
                t.codec,
                t.name,
                t.timescale,
                t.duration_s,
                t.start_offset_s,
                t.sample_count,
                t.bytes,
                t.enabled,
                t.width,
                t.height
            );
        }
        assert_eq!(info.meta_json, None);
        assert_eq!(info.tracks.len(), 4);
        assert_eq!(info.tracks[0].kind, TrackKind::Video);
        assert_eq!(info.tracks[0].codec, "avc1");
        assert_eq!((info.tracks[0].width, info.tracks[0].height), (1280, 720));
        assert_eq!(info.tracks[0].sample_count, 300);
        assert!(info.tracks[1..].iter().all(|t| t.kind == TrackKind::Audio));
        assert!(info.tracks[1..].iter().all(|t| t.codec == "mp4a"));
        assert!((info.duration_s - 5.0).abs() < 0.05, "{}", info.duration_s);
        assert!((info.fps - 60.0).abs() < 0.01, "{}", info.fps);
        assert_eq!(info.keyframe_times_s.len(), 5);
        for (i, &t) in info.keyframe_times_s.iter().enumerate() {
            assert!((t - i as f64).abs() < 0.03, "keyframe {i} at {t}");
        }
        for t in &info.tracks[1..] {
            // 6 s tones; FFmpeg's edit list skips the encoder priming.
            assert!(
                (t.duration_s - 6.0).abs() < 0.1,
                "audio duration {}",
                t.duration_s
            );
            assert!(
                t.start_offset_s.abs() < 0.03,
                "audio start {}",
                t.start_offset_s
            );
            assert!(t.bytes > 0);
        }
    }
}
