// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

//! Editor tests. The plain ones write small clips with `yoink-mp4` (synthetic H.264 and AAC
//! bytes that are never decoded) into temporary folders. The `hardware` one generates a real clip
//! with FFmpeg (`testsrc2`, `sine`) and needs `ffmpeg.exe` and `ffprobe.exe` on `PATH`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use yoink_media::{
    AAC_FRAME_SAMPLES, AudioChunk, AudioParams, AudioTrackSnapshot, ClipSnapshot, Gop, HNS_PER_SEC,
    SampleRef, VideoParams, frame_pts, sample_pts,
};
use yoink_mp4::{ClipInfo, TrackInfo, TrackKind};
use yoink_proto::{Crop, EditState, Paths, TrackRole, Trim};

use super::{Editor, Edits, SaveProgress, edits, tracks};
use crate::daemon::IpcErrorDto;
use crate::export::Exporter;
use crate::library::scan::ClipEntry;
use crate::library::{Library, code};

/// A temporary folder under `%TEMP%`, removed on drop.
pub(crate) struct TempDir(PathBuf);

impl TempDir {
    pub(crate) fn new(tag: &str) -> TempDir {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "yoink-ui-editor-test-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }

    pub(crate) fn paths(&self) -> Paths {
        Paths {
            profile: "t35".into(),
            config_dir: self.0.join("config"),
            local_dir: self.0.join("local"),
            default_clips_dir: self.0.join("clips"),
        }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A real 1080p High profile SPS and a PPS (as in yoink-mp4's tests).
const SPS: &[u8] = &[
    0x67, 0x64, 0x00, 0x28, 0xac, 0xd9, 0x40, 0x78, 0x02, 0x27, 0xe5, 0xc0, 0x44, 0x00, 0x00, 0x03,
    0x00, 0x04, 0x00, 0x00, 0x03, 0x00, 0xf0, 0x3c, 0x60, 0xc6, 0x58,
];
const PPS: &[u8] = &[0x68, 0xeb, 0xe3, 0xcb, 0x22, 0xc0];
const FPS: u32 = 30;
/// The clip starts at frame slot 30 (1 s) of the pipeline timeline.
const START_SLOT: i64 = 30;

/// A 2 s clip (two one-second GOPs) with three audio tracks; `empty[k]` leaves track `k`
/// without frames. The bytes are synthetic: the file is read, never decoded.
fn snapshot(empty: [bool; 3]) -> ClipSnapshot {
    let mut gops = Vec::new();
    for g in 0..2i64 {
        let mut samples = Vec::new();
        let mut data = Vec::new();
        for i in 0..i64::from(FPS) {
            let offset = data.len() as u32;
            let len = 24u32;
            data.extend_from_slice(&(len - 4).to_be_bytes());
            data.push(if i == 0 { 0x65 } else { 0x41 });
            data.extend((0..len - 5).map(|b| b as u8));
            samples.push(SampleRef {
                pts: frame_pts(START_SLOT + g * i64::from(FPS) + i, FPS),
                offset,
                len,
            });
        }
        gops.push(Arc::new(Gop { samples, data }));
    }
    let start_pts = frame_pts(START_SLOT, FPS);
    let end_pts = frame_pts(START_SLOT + 2 * i64::from(FPS), FPS);
    let audio = std::array::from_fn(|k| {
        let mut chunk = AudioChunk {
            samples: Vec::new(),
            data: Vec::new(),
        };
        if !empty[k] {
            let first = START_SLOT * 48_000 / i64::from(FPS) - i64::from(AAC_FRAME_SAMPLES);
            let mut j = 0i64;
            loop {
                let pts = sample_pts(first + j * i64::from(AAC_FRAME_SAMPLES));
                if pts >= end_pts {
                    break;
                }
                let offset = chunk.data.len() as u32;
                chunk
                    .data
                    .extend((0..64).map(|b| (b + k + j as usize) as u8));
                chunk.samples.push(SampleRef {
                    pts,
                    offset,
                    len: 64,
                });
                j += 1;
            }
        }
        AudioTrackSnapshot {
            params: AudioParams {
                sample_rate: 48_000,
                channels: 2,
                bitrate_bps: 160_000,
                asc: vec![0x11, 0x90],
            },
            chunks: if chunk.samples.is_empty() {
                Vec::new()
            } else {
                vec![Arc::new(chunk)]
            },
        }
    });
    ClipSnapshot {
        video: VideoParams {
            width: 1920,
            height: 1080,
            fps: FPS,
            sps: SPS.to_vec(),
            pps: PPS.to_vec(),
        },
        gops,
        audio,
        start_pts,
        end_pts,
        frame_duration: HNS_PER_SEC / i64::from(FPS),
    }
}

/// Metadata JSON with the given clip id and track list (`(index, role, name)`).
pub(crate) fn meta(clip_id: &str, tracks: &[(u32, &str, &str)]) -> String {
    let tracks: Vec<serde_json::Value> = tracks
        .iter()
        .map(|(i, r, n)| serde_json::json!({ "index": i, "role": r, "name": n }))
        .collect();
    serde_json::json!({
        "app": "Yoink", "version": "0.1.0", "clip_id": clip_id,
        "created_utc": "2026-12-17T21:04:33Z",
        "game": { "name": "Counter-Strike 2", "exe": "cs2.exe" },
        "requested_seconds": 2,
        "video": { "width": 1920, "height": 1080, "fps": 30, "bitrate_kbps": 20000,
                   "encoder": "test", "hdr_tonemapped": false },
        "tracks": tracks
    })
    .to_string()
}

/// Writes a clip with yoink-mp4.
pub(crate) fn write_clip(path: &Path, meta_json: &str, empty: [bool; 3]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let f = std::fs::File::create(path).unwrap();
    yoink_mp4::write_clip(&snapshot(empty), meta_json, std::io::BufWriter::new(f)).unwrap();
}

pub(crate) const STD_TRACKS: [(u32, &str, &str); 3] = [
    (0, "game", "Game"),
    (1, "comms", "Comms"),
    (2, "mic", "Mic"),
];

pub(crate) fn rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

// ---------------------------------------------------------------------------------------------
// clip_open

/// A clip whose metadata says the picture froze (D-59) is listed and opened with the flag.
#[test]
fn frozen_picture_flag_travels() {
    let t = TempDir::new("frozen");
    let file = t
        .path()
        .join("clips")
        .join("Desktop")
        .join("Desktop 2026-12-17 21-04-33.mp4");
    let mut v: serde_json::Value =
        serde_json::from_str(&meta("5b0c7f2e-1d3a-4c5b-9e8f-0a1b2c3d4e5f", &STD_TRACKS)).unwrap();
    v["video"]["picture_frozen"] = serde_json::json!(true);
    write_clip(&file, &v.to_string(), [false, false, false]);
    let lib = Library::new(t.paths());
    let listed = lib
        .list()
        .clips
        .into_iter()
        .find(|c| Path::new(&c.path) == file)
        .unwrap();
    assert!(listed.picture_frozen);
    let open = Editor::new(Arc::clone(&lib)).open_blocking(&file).unwrap();
    assert!(open.clip.picture_frozen);
}

#[test]
fn open_generated_clip() {
    let t = TempDir::new("open");
    let clips = t.path().join("clips");
    let file = clips
        .join("Counter-Strike 2")
        .join("Counter-Strike 2 2026-12-17 21-04-33.mp4");
    let id = "4b0c7f2e-1d3a-4c5b-9e8f-0a1b2c3d4e5f";
    write_clip(&file, &meta(id, &STD_TRACKS), [false, false, true]);

    let lib = Library::new(t.paths());
    let editor = Editor::new(Arc::clone(&lib));
    let open = editor.open_blocking(&file).unwrap();
    let listed = lib
        .list()
        .clips
        .into_iter()
        .find(|c| Path::new(&c.path) == file)
        .unwrap();
    assert_eq!(open.clip, listed, "the entry differs from the library's");
    assert_eq!(open.clip.clip_id, id);
    assert_eq!(open.clip.title, "Counter-Strike 2");
    assert!(open.in_library);
    assert!((open.duration_s - 2.0).abs() < 0.01, "{}", open.duration_s);
    assert!((open.fps - 30.0).abs() < 0.01);
    assert_eq!((open.width, open.height), (1920, 1080));
    assert_eq!(open.video_codec, "H.264");
    let roles: Vec<&str> = open.tracks.iter().map(|t| t.role.as_str()).collect();
    assert_eq!(roles, ["game", "comms", "mic"]);
    let names: Vec<&str> = open.tracks.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["Game", "Comms", "Mic"]);
    assert_eq!(
        open.tracks.iter().map(|t| t.empty).collect::<Vec<_>>(),
        [false, false, true]
    );
    assert!(
        open.tracks
            .iter()
            .all(|t| t.sample_rate == 48_000 && t.channels == 2)
    );
    assert_eq!(open.edit, EditState::default_for(id));
    assert!(!open.ffmpeg, "open_blocking never looks for FFmpeg");
    assert!(!open.clip.picture_frozen, "a clip without the flag");

    // The same file outside the clips folder opens too, but is not in the library.
    let outside = t.path().join("elsewhere").join("clip.mp4");
    std::fs::create_dir_all(outside.parent().unwrap()).unwrap();
    std::fs::copy(&file, &outside).unwrap();
    let o = editor.open_blocking(&outside).unwrap();
    assert!(!o.in_library);
    assert_eq!(o.clip.clip_id, id);
    assert!(!editor.asset_allowed(&outside));
    // A clip in the exports folder is not in the library either.
    let export = clips.join("Exports").join("clip export.mp4");
    std::fs::create_dir_all(export.parent().unwrap()).unwrap();
    std::fs::copy(&file, &export).unwrap();
    assert!(!editor.open_blocking(&export).unwrap().in_library);
}

#[test]
fn roles_by_metadata_and_by_position() {
    let t = TempDir::new("roles");
    let lib = Library::new(t.paths());
    let editor = Editor::new(Arc::clone(&lib));

    // Metadata decides, whatever the order.
    let a = t.path().join("clips").join("a.mp4");
    write_clip(
        &a,
        &meta(
            "a",
            &[(0, "mic", "Voice"), (1, "game", "Game"), (2, "comms", "")],
        ),
        [false; 3],
    );
    let open = editor.open_blocking(&a).unwrap();
    let got: Vec<(&str, &str)> = open
        .tracks
        .iter()
        .map(|t| (t.role.as_str(), t.name.as_str()))
        .collect();
    assert_eq!(
        got,
        [("mic", "Voice"), ("game", "Game"), ("comms", "Comms")]
    );
    assert_eq!(
        open.tracks.iter().map(|t| t.index).collect::<Vec<_>>(),
        [0, 1, 2]
    );

    // Metadata without a track list (or no metadata at all): by position.
    let b = t.path().join("clips").join("b.mp4");
    write_clip(&b, r#"{"clip_id":"b"}"#, [false; 3]);
    let open = editor.open_blocking(&b).unwrap();
    let got: Vec<&str> = open.tracks.iter().map(|t| t.role.as_str()).collect();
    assert_eq!(got, ["game", "comms", "mic"]);

    // Four tracks without metadata, with muxer handler names: the fourth is `other`.
    let track = |name: &str, samples: u32| TrackInfo {
        kind: TrackKind::Audio,
        codec: "mp4a".into(),
        name: name.into(),
        timescale: 44_100,
        duration_s: 1.0,
        start_offset_s: 0.0,
        width: 0,
        height: 0,
        sample_count: samples,
        enabled: true,
        bytes: 1,
    };
    let info = ClipInfo {
        duration_s: 1.0,
        tracks: vec![
            track("SoundHandler", 10),
            track("SoundHandler", 10),
            track("", 0),
            track("SoundHandler", 10),
            track("Music", 10),
        ],
        meta_json: None,
        fps: 0.0,
        keyframe_times_s: Vec::new(),
    };
    let got: Vec<(String, String, bool, u32)> = tracks::tracks_of(&info)
        .into_iter()
        .map(|t| (t.role, t.name, t.empty, t.sample_rate))
        .collect();
    assert_eq!(
        got,
        [
            ("game".into(), "Game".into(), false, 44_100),
            ("comms".into(), "Comms".into(), false, 44_100),
            ("mic".into(), "Mic".into(), true, 44_100),
            ("other".into(), "Audio 4".into(), false, 44_100),
            ("other".into(), "Music".into(), false, 44_100),
        ]
    );
}

// ---------------------------------------------------------------------------------------------
// Edit state

fn edited(id: &str) -> EditState {
    let mut s = EditState::default_for(id);
    s.trim = Some(Trim {
        in_s: 0.5,
        out_s: 1.75,
    });
    s.tracks[0].gain_db = 9.0;
    s.tracks[1].muted = true;
    s.tracks[2].solo = true;
    s
}

#[test]
fn edit_round_trip_and_default_deletes() {
    let t = TempDir::new("edits");
    let paths = t.paths();
    let file = t.path().join("clips").join("x.mp4");
    write_clip(&file, &meta("clip-1", &STD_TRACKS), [false; 3]);
    let lib = Library::new(paths.clone());
    let editor = Editor::new(lib);

    let stored = editor.save_edit("clip-1", edited("ignored")).unwrap();
    assert_eq!(stored, edited("clip-1"), "the id is the one saved under");
    let on_disk = paths.edit_file("clip-1");
    assert!(on_disk.is_file());
    assert!(!on_disk.with_file_name("clip-1.json.tmp").exists());
    assert_eq!(edits::load(&paths, "clip-1"), stored);
    // Reopening the clip restores it.
    assert_eq!(editor.open_blocking(&file).unwrap().edit, stored);

    // Out-of-range values are sanitized before they are stored.
    let mut wild = edited("clip-1");
    wild.tracks[0].gain_db = 40.0;
    wild.tracks.reverse();
    let stored = editor.save_edit("clip-1", wild).unwrap();
    assert_eq!(stored.tracks[0].role, TrackRole::Game);
    assert_eq!(stored.tracks[0].gain_db, 12.0);
    assert_eq!(edits::load(&paths, "clip-1"), stored);

    // The untouched state deletes the file.
    let d = editor
        .save_edit("clip-1", EditState::default_for("clip-1"))
        .unwrap();
    assert_eq!(d, EditState::default_for("clip-1"));
    assert!(!on_disk.exists());
    // And saving it again when there is no file is fine.
    editor
        .save_edit("clip-1", EditState::default_for("clip-1"))
        .unwrap();
    assert_eq!(
        edits::load(&paths, "clip-1"),
        EditState::default_for("clip-1")
    );
    assert_eq!(
        editor
            .save_edit(" ", EditState::default_for(""))
            .unwrap_err()
            .code,
        "invalid_request"
    );
}

#[test]
fn corrupt_edit_file_loads_as_default_and_stays() {
    let t = TempDir::new("corrupt");
    let paths = t.paths();
    let file = paths.edit_file("clip-2");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, b"{ not json").unwrap();
    assert_eq!(
        edits::load(&paths, "clip-2"),
        EditState::default_for("clip-2")
    );
    assert_eq!(std::fs::read(&file).unwrap(), b"{ not json");
    // A lenient file keeps what it can.
    std::fs::write(
        &file,
        br#"{ "trim": { "in_s": 1, "out_s": "x" }, "tracks": [ { "role": "mic", "muted": true } ] }"#,
    )
    .unwrap();
    let s = edits::load(&paths, "clip-2");
    assert_eq!(s.clip_id, "clip-2");
    assert_eq!(s.trim, None);
    assert!(s.track(TrackRole::Mic).unwrap().muted);
}

// ---------------------------------------------------------------------------------------------
// Cache names and path checks

#[test]
fn cache_names_follow_size_and_time() {
    let t = TempDir::new("cache");
    let file = t.path().join("clips").join("c.mp4");
    write_clip(&file, &meta("clip-3", &STD_TRACKS), [false; 3]);
    let lib = Library::new(t.paths());
    let editor = Editor::new(Arc::clone(&lib));
    let stem = || lib.source(&file, false).unwrap().stem;

    let s1 = stem();
    assert!(s1.starts_with("clip-3-"), "{s1}");
    let a1 = editor.audio_file(&s1, 1);
    assert_eq!(a1.parent().unwrap(), t.paths().audio_cache_dir());
    assert_eq!(
        a1.file_name().unwrap().to_string_lossy(),
        format!("{s1}-a1.m4a")
    );
    assert_eq!(
        editor
            .peaks_file(&s1, 2)
            .file_name()
            .unwrap()
            .to_string_lossy(),
        format!("{s1}-a2.peaks")
    );
    assert_eq!(
        editor.peaks_file(&s1, 2).parent().unwrap(),
        t.paths().peaks_dir()
    );

    // A new modification time gives new names.
    let f = std::fs::OpenOptions::new().write(true).open(&file).unwrap();
    f.set_modified(
        std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_800_000_000),
    )
    .unwrap();
    drop(f);
    let s2 = stem();
    assert_ne!(s1, s2);
    // So does a new size (a `free` box appended; the time is put back).
    let mut bytes = std::fs::read(&file).unwrap();
    bytes.extend_from_slice(&[0, 0, 0, 8, b'f', b'r', b'e', b'e']);
    std::fs::write(&file, &bytes).unwrap();
    let f = std::fs::OpenOptions::new().write(true).open(&file).unwrap();
    f.set_modified(
        std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_800_000_000),
    )
    .unwrap();
    drop(f);
    let s3 = stem();
    assert_ne!(s2, s3);
    assert!(s3.starts_with("clip-3-"));
}

#[test]
fn refuses_paths_that_are_not_absolute_mp4_files() {
    let t = TempDir::new("refuse");
    let lib = Library::new(t.paths());
    let editor = Editor::new(lib);
    let mov = t.path().join("clip.mov");
    std::fs::write(&mov, b"x").unwrap();
    let dir_mp4 = t.path().join("dir.mp4");
    std::fs::create_dir_all(&dir_mp4).unwrap();
    let bad = t.path().join("bad.mp4");
    std::fs::write(&bad, b"not an mp4").unwrap();
    for (p, want) in [
        (PathBuf::from("relative.mp4"), code::INVALID_PATH),
        (PathBuf::from(r"clips\relative.mp4"), code::INVALID_PATH),
        (mov.clone(), code::INVALID_PATH),
        (dir_mp4.clone(), code::INVALID_PATH),
        (bad.clone(), code::INVALID_PATH),
        (t.path().join("gone.mp4"), code::NOT_FOUND),
    ] {
        assert_eq!(
            editor.open_blocking(&p).unwrap_err().code,
            want,
            "{}",
            p.display()
        );
    }
    let rt = rt();
    for p in [PathBuf::from("relative.mp4"), mov] {
        assert_eq!(
            rt.block_on(editor.audio(p.clone(), 0)).unwrap_err().code,
            code::INVALID_PATH
        );
        assert_eq!(
            rt.block_on(editor.peaks(p.clone(), 0)).unwrap_err().code,
            code::INVALID_PATH
        );
    }
    // A track that does not exist, and an empty track (no FFmpeg needed for either).
    let file = t.path().join("clips").join("e.mp4");
    write_clip(&file, &meta("clip-4", &STD_TRACKS), [false, true, false]);
    assert_eq!(
        rt.block_on(editor.audio(file.clone(), 3)).unwrap_err().code,
        "invalid_request"
    );
    assert_eq!(rt.block_on(editor.audio(file.clone(), 1)).unwrap(), None);
    let p = rt.block_on(editor.peaks(file.clone(), 1)).unwrap();
    assert_eq!((p.per_second, p.values.len()), (100, 0));
    assert_eq!(editor.runs(), 0);
}

// ---------------------------------------------------------------------------------------------
// Saving a trim and a crop into the file (D-65)

/// A clip of the library with a trim and a volume set in its saved edit.
fn trimmed_clip(t: &TempDir, id: &str) -> (Arc<Library>, Arc<Editor>, PathBuf) {
    let file = t
        .path()
        .join("clips")
        .join("Counter-Strike 2")
        .join("Counter-Strike 2 2026-12-17 21-04-33.mp4");
    write_clip(&file, &meta(id, &STD_TRACKS), [false, false, true]);
    let lib = Library::new(t.paths());
    let editor = Editor::new(Arc::clone(&lib));
    let mut edit = EditState::default_for(id);
    edit.trim = Some(Trim {
        in_s: 1.2,
        out_s: 1.8,
    });
    edit.tracks[1].gain_db = -6.0;
    editor.save_edit(id, edit).unwrap();
    (lib, editor, file)
}

fn parts_in(dir: &Path) -> usize {
    std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "part"))
        .count()
}

const LAST: Trim = Trim {
    in_s: 1.2,
    out_s: 1.8,
};

fn only_trim(trim: Trim) -> Edits {
    Edits {
        trim: Some(trim),
        crop: None,
    }
}

fn save_trim(
    editor: &Editor,
    exporter: &Exporter,
    path: &Path,
    trim: Trim,
    as_new: bool,
) -> Result<ClipEntry, IpcErrorDto> {
    editor.save_clip(
        exporter,
        None,
        path,
        only_trim(trim),
        as_new,
        &mut |p: SaveProgress| panic!("progress {p:?} of a save that only copies"),
    )
}

#[test]
fn trim_saved_in_place() {
    let t = TempDir::new("trim-in-place");
    let id = "5b0c7f2e-1d3a-4c5b-9e8f-0a1b2c3d4e60";
    let (lib, editor, file) = trimmed_clip(&t, id);
    let exporter = Exporter::new(Arc::clone(&lib));
    let before = editor.open_blocking(&file).unwrap();
    assert!(before.can_save);
    // A cache file of the clip as it was.
    let old_peaks = editor.peaks_file(&lib.source(&file, false).unwrap().stem, 0);
    std::fs::create_dir_all(old_peaks.parent().unwrap()).unwrap();
    std::fs::write(&old_peaks, b"old").unwrap();

    let plan = editor.save_plan(&file, only_trim(LAST)).unwrap();
    assert!((plan.in_s - 1.0).abs() < 1e-6 && plan.out_s == 1.8 && plan.changes);
    assert!(!plan.encodes);
    assert!((plan.duration_s - 2.0).abs() < 1e-6);

    let clip = save_trim(&editor, &exporter, &file, LAST, false).unwrap();
    assert_eq!(Path::new(&clip.path), file);
    assert!((clip.duration_s - 0.8).abs() < 1e-6, "{}", clip.duration_s);
    assert!(clip.bytes < before.clip.bytes);
    assert_eq!(clip.clip_id, id);
    assert_eq!(clip.created_ms, before.clip.created_ms);
    assert_eq!(clip.title, before.clip.title);
    assert!(!old_peaks.exists(), "the old cache files are gone");
    assert_eq!(parts_in(file.parent().unwrap()), 0);
    assert_eq!(exporter.running(), None);

    // Opened again: the trim is gone, the volume stays.
    let after = editor.open_blocking(&file).unwrap();
    assert_eq!(after.clip, clip);
    assert_eq!(after.edit.trim, None);
    assert_eq!(after.edit.tracks[1].gain_db, -6.0);
    assert_eq!(lib.list().clips.len(), 1);
}

#[test]
fn trim_saved_as_a_new_clip() {
    let t = TempDir::new("trim-new");
    let id = "5b0c7f2e-1d3a-4c5b-9e8f-0a1b2c3d4e61";
    let (lib, editor, file) = trimmed_clip(&t, id);
    let exporter = Exporter::new(Arc::clone(&lib));
    let bytes = std::fs::read(&file).unwrap();

    let a = save_trim(&editor, &exporter, &file, LAST, true).unwrap();
    assert!(std::fs::read(&file).unwrap() == bytes, "the clip changed");
    assert_eq!(a.file_name, "Counter-Strike 2 2026-12-17 21-04-33 (2).mp4");
    assert_eq!(a.title, "Counter-Strike 2");
    assert_ne!(a.clip_id, id);
    assert!((a.duration_s - 0.8).abs() < 1e-6);
    let open = editor.open_blocking(Path::new(&a.path)).unwrap();
    assert_eq!(open.edit.trim, None);
    assert_eq!(open.edit.tracks[1].gain_db, -6.0);
    assert!(open.can_save);
    // The clip keeps its own trim.
    assert_eq!(editor.open_blocking(&file).unwrap().edit.trim, Some(LAST));

    // A copy of the copy takes the next number, not a second one.
    let half = Trim {
        in_s: 0.0,
        out_s: 0.5,
    };
    let b = save_trim(&editor, &exporter, Path::new(&a.path), half, true).unwrap();
    assert_eq!(b.file_name, "Counter-Strike 2 2026-12-17 21-04-33 (3).mp4");
    assert_ne!(b.clip_id, a.clip_id);
    assert_eq!(lib.list().clips.len(), 3);
    assert_eq!(parts_in(file.parent().unwrap()), 0);
}

#[test]
fn trims_that_are_not_saved() {
    let t = TempDir::new("trim-refused");
    let id = "5b0c7f2e-1d3a-4c5b-9e8f-0a1b2c3d4e62";
    let (lib, editor, file) = trimmed_clip(&t, id);
    let exporter = Exporter::new(Arc::clone(&lib));
    let bytes = std::fs::read(&file).unwrap();
    let refused = |path: &Path, in_s: f64, out_s: f64| {
        save_trim(&editor, &exporter, path, Trim { in_s, out_s }, false)
            .unwrap_err()
            .code
    };
    // Everything kept, because the picture can only start at 0 or at 1 s.
    assert_eq!(refused(&file, 0.5, 2.0), "invalid_request");
    let whole = Trim {
        in_s: 0.5,
        out_s: 2.0,
    };
    assert!(!editor.save_plan(&file, only_trim(whole)).unwrap().changes);
    for (a, b) in [
        (1.0, 1.0),
        (1.5, 0.5),
        (-1.0, 1.0),
        (3.0, 4.0),
        (0.0, f64::NAN),
    ] {
        assert_eq!(refused(&file, a, b), "invalid_request", "{a}..{b}");
    }
    // Not in the library, and not Yoink's.
    let outside = t.path().join("elsewhere.mp4");
    std::fs::copy(&file, &outside).unwrap();
    assert_eq!(refused(&outside, 1.0, 1.5), code::OUTSIDE_LIBRARY);
    assert!(!editor.open_blocking(&outside).unwrap().can_save);
    let other = t.path().join("clips").join("other.mp4");
    write_clip(&other, "{}", [false; 3]);
    assert_eq!(refused(&other, 1.0, 1.5), "unsupported");
    assert!(!editor.open_blocking(&other).unwrap().can_save);
    // While an export runs.
    let job = exporter.reserve().unwrap();
    assert_eq!(refused(&file, 1.0, 1.5), code::BUSY);
    drop(job);
    // A clip that another program holds open without sharing is left as it was.
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_SHARE_READ: it can be read, but not replaced.
        let _held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&file)
            .unwrap();
        assert_eq!(refused(&file, 1.0, 1.5), code::IO);
    }
    assert!(std::fs::read(&file).unwrap() == bytes, "the clip changed");
    assert_eq!(parts_in(file.parent().unwrap()), 0);
    assert_eq!(editor.open_blocking(&file).unwrap().edit.trim, Some(LAST));
    assert_eq!(exporter.running(), None);
}

const MIDDLE: Crop = Crop {
    x: 656,
    y: 0,
    width: 608,
    height: 1080,
};

#[test]
fn a_crop_is_kept_with_the_edits() {
    let t = TempDir::new("crop-edit");
    let editor = Editor::new(Library::new(t.paths()));
    let mut s = EditState::default_for("clip-1");
    s.crop = Some(MIDDLE);
    editor.save_edit("clip-1", s).unwrap();
    assert_eq!(edits::load(&t.paths(), "clip-1").crop, Some(MIDDLE));
}

#[test]
fn what_saving_a_crop_keeps() {
    let t = TempDir::new("crop-plan");
    let (_lib, editor, file) = trimmed_clip(&t, "5b0c7f2e-1d3a-4c5b-9e8f-0a1b2c3d4e63");
    let plan = |trim, crop| editor.save_plan(&file, Edits { trim, crop });
    // Exactly the trim: the picture is encoded, so it can start anywhere.
    let p = plan(Some(LAST), Some(MIDDLE)).unwrap();
    assert!(p.changes && p.encodes);
    assert_eq!((p.width, p.height), (608, 1080));
    assert!((p.in_s - 1.2).abs() < 1e-6 && p.out_s == 1.8, "{p:?}");
    // No trim.
    let p = plan(None, Some(MIDDLE)).unwrap();
    assert!(p.in_s == 0.0 && (p.out_s - 2.0).abs() < 1e-6, "{p:?}");
    // The whole picture is no crop.
    let whole = Crop {
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
    };
    let p = plan(Some(LAST), Some(whole)).unwrap();
    assert!(!p.encodes && (p.in_s - 1.0).abs() < 1e-6, "{p:?}");
    assert!(!plan(None, Some(whole)).unwrap().changes);
    // Outside the picture.
    let outside = Crop { x: 1400, ..MIDDLE };
    assert_eq!(
        plan(None, Some(outside)).unwrap_err().code,
        "invalid_request"
    );
}

#[test]
fn a_crop_that_fails_leaves_the_clip() {
    let t = TempDir::new("crop-fails");
    let (lib, editor, file) = trimmed_clip(&t, "5b0c7f2e-1d3a-4c5b-9e8f-0a1b2c3d4e64");
    let exporter = Exporter::new(Arc::clone(&lib));
    let bytes = std::fs::read(&file).unwrap();
    let no_ffmpeg = yoink_export::FfmpegCaps {
        path: t.path().join("ffmpeg.exe"),
        source: yoink_export::FfmpegSource::Setting,
        version: "0".into(),
        has_libx264: true,
        has_nvenc: false,
        has_amf: false,
        has_qsv: false,
        has_mf: false,
    };
    for as_new in [false, true] {
        let edits = Edits {
            trim: None,
            crop: Some(MIDDLE),
        };
        editor
            .save_clip(
                &exporter,
                Some(&no_ffmpeg),
                &file,
                edits,
                as_new,
                &mut |_| {},
            )
            .unwrap_err();
    }
    assert!(std::fs::read(&file).unwrap() == bytes, "the clip changed");
    assert_eq!(parts_in(file.parent().unwrap()), 0);
    assert_eq!(lib.list().clips.len(), 1);
    assert_eq!(editor.open_blocking(&file).unwrap().edit.trim, Some(LAST));
    assert_eq!(exporter.running(), None);
}

mod hw;
