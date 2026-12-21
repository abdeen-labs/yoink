// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

//! Library tests. The plain ones use temporary folders with empty files (no FFmpeg, no shell).
//! The `hardware` ones generate synthetic clips with FFmpeg (`testsrc2`, `sine`) and need
//! `ffmpeg.exe` on `PATH`.

use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use yoink_proto::Paths;

use super::guard::library_file;
use super::names::*;
use super::ops::{group_by_folder, rename_file, renamed_path, reveal_many};
use super::scan::{DirState, is_clip_name, walk};
use super::shell::drop_files_bytes;
use super::{Library, code};

/// A temporary folder under `%TEMP%`, removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "yoink-ui-test-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn paths(&self) -> Paths {
        Paths {
            profile: "t33".into(),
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

fn touch(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, b"").unwrap();
}

fn touch_hidden(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .attributes(0x2) // FILE_ATTRIBUTE_HIDDEN
        .open(path)
        .unwrap();
}

// ---------------------------------------------------------------------------------------------
// Names

#[test]
fn generated_name_pattern() {
    for yes in [
        "Counter-Strike 2 2026-12-17 21-04-33",
        "Desktop 2026-12-17 21-04-33",
        "Desktop 2026-12-17 21-04-33 (2)",
        "A B 2026-12-17 21-04-33 (13)",
        "原神 2026-01-01 00-00-00",
        "x 2026-12-31 23-59-59",
    ] {
        assert!(is_generated_stem(yes), "{yes}");
    }
    for no in [
        "2026-12-17 21-04-33",
        " 2026-12-17 21-04-33",
        "Ace 2026-12-17 21-04-33 clutch",
        "Ace on 2026-12-17",
        "Desktop 2026-12-17 21:04:33",
        "Desktop 2026-12-17 21-04-33 ()",
        "Desktop 2026-12-17 21-04-33 (x)",
        "Desktop 2026-12-17 21-04-33(2)",
        "Desktop 2026-13-17 21-04-33",
        "Desktop 2026-12-17 24-04-33",
        "Desktop 2026-12-17 21-04-3",
        "My clip",
        "",
    ] {
        assert!(!is_generated_stem(no), "{no}");
    }
}

#[test]
fn title_rule() {
    let stem = "Counter-Strike 2 2026-12-17 21-04-33";
    assert_eq!(
        title_for(stem, Some("Counter-Strike 2")),
        ("Counter-Strike 2".into(), false)
    );
    assert_eq!(title_for(stem, None), ("Desktop".into(), false));
    assert_eq!(title_for(stem, Some("  ")), ("Desktop".into(), false));
    assert_eq!(
        title_for("Desktop 2026-12-17 21-04-33 (3)", None),
        ("Desktop".into(), false)
    );
    assert_eq!(
        title_for("Ace clutch", Some("Counter-Strike 2")),
        ("Ace clutch".into(), true)
    );
    assert_eq!(
        title_for("Ace 2026-12-17 21-04-33 again", None),
        ("Ace 2026-12-17 21-04-33 again".into(), true)
    );
}

#[test]
fn utc_times() {
    assert_eq!(parse_utc_iso_ms("1970-01-01T00:00:00Z"), Some(0));
    assert_eq!(
        parse_utc_iso_ms("2026-12-17T21:04:33Z"),
        Some(1_797_541_473_000)
    );
    assert_eq!(
        parse_utc_iso_ms("2000-02-29T12:00:00.5Z"),
        Some(951_825_600_000)
    );
    for bad in [
        "",
        "2026-12-17",
        "2026-12-17T21:04:33",
        "2026-13-01T00:00:00Z",
        "x",
    ] {
        assert_eq!(parse_utc_iso_ms(bad), None, "{bad}");
    }
}

#[test]
fn clip_ids_and_cache_names() {
    let p = Path::new(r"C:\Clips\Desktop\a.mp4");
    let a = hashed_clip_id(p, 100, 5);
    assert_eq!(
        a,
        hashed_clip_id(Path::new(r"c:\clips\DESKTOP\A.MP4"), 100, 5)
    );
    assert_ne!(a, hashed_clip_id(p, 101, 5));
    assert_ne!(a, hashed_clip_id(p, 100, 6));
    assert!(a.starts_with('h') && a.len() == 17);
    // The same input always gives the same id (FNV-1a, not the std hasher).
    assert_eq!(hashed_clip_id(Path::new("x"), 0, 0), "h8d112b57a14380c7");

    let id = "4b0c7f2e-1d3a-4c5b-9e8f-0a1b2c3d4e5f";
    assert_eq!(
        cache_stem(id, 76_543_210, 1_797_541_473_000),
        "4b0c7f2e-1d3a-4c5b-9e8f-0a1b2c3d4e5f-76543210-1797541473000"
    );
    assert_eq!(cache_stem(r"..\..\evil", 1, 2), "______evil-1-2");
    assert_eq!(cache_stem("", 1, 2), "_-1-2");
    assert_eq!(safe_id(&"x".repeat(100)).len(), 64);

    let stem = cache_stem(id, 7, 9);
    let (thumbs, strips) = (CacheKind::Thumbs, CacheKind::Strips);
    assert!(is_cache_file_of(thumbs, &format!("{stem}.jpg"), id));
    assert!(is_cache_file_of(strips, &format!("{stem}.json"), id));
    assert!(!is_cache_file_of(thumbs, &format!("{stem}.json"), id));
    assert!(is_cache_file_of(
        thumbs,
        &format!("{}.jpg", cache_stem(id, 8, -3)),
        id
    ));
    assert!(!is_cache_file_of(thumbs, &format!("{stem}.part.jpg"), id));
    assert!(!is_cache_file_of(thumbs, &format!("{stem}.png"), id));
    assert!(!is_cache_file_of(
        thumbs,
        "4b0c7f2e-1d3a-4c5b-9e8f-0a1b2c3d4e5f-x-7-9.jpg",
        id
    ));
    assert!(!is_cache_file_of(
        thumbs,
        &format!("{stem}.jpg"),
        "4b0c7f2e"
    ));

    // Per-track files: `-a<N>` after the stem, only in `peaks` and `audio`.
    let (peaks, audio) = (CacheKind::Peaks, CacheKind::Audio);
    assert!(is_cache_file_of(peaks, &format!("{stem}-a2.peaks"), id));
    assert!(is_cache_file_of(audio, &format!("{stem}-a0.m4a"), id));
    assert!(!is_cache_file_of(audio, &format!("{stem}.m4a"), id));
    assert!(!is_cache_file_of(audio, &format!("{stem}-a0.part.m4a"), id));
    assert!(!is_cache_file_of(
        peaks,
        &format!("{stem}-a2.peaks.tmp"),
        id
    ));
    assert!(!is_cache_file_of(thumbs, &format!("{stem}-a0.jpg"), id));
    assert_eq!(
        parse_cache_name(audio, &format!("{stem}-a1.m4a")),
        Some(CacheName { stem: &stem, id })
    );
    let neg = cache_stem("h0123", 5, -7);
    assert_eq!(
        parse_cache_name(peaks, &format!("{neg}-a0.peaks")),
        Some(CacheName {
            stem: &neg,
            id: "h0123"
        })
    );
}

// ---------------------------------------------------------------------------------------------
// Scan

#[test]
fn scan_filter() {
    for (name, yes) in [
        ("a.mp4", true),
        ("B.MP4", true),
        ("c.Mp4", true),
        ("d.part.mp4", false),
        ("e.PART.MP4", false),
        ("f.mp4.part", false),
        ("g.mov", false),
        ("mp4", false),
        (".mp4", false),
    ] {
        assert_eq!(is_clip_name(name), yes, "{name}");
    }

    let t = TempDir::new("scan");
    let clips = t.path().join("clips");
    touch(&clips.join("root.mp4"));
    touch(&clips.join("ROOT2.MP4"));
    touch(&clips.join("partial.part.mp4"));
    touch(&clips.join("partial.mp4.part"));
    touch(&clips.join("notes.txt"));
    touch(&clips.join("Game").join("Game 2026-12-17 21-04-33.mp4"));
    touch(&clips.join("Game").join("deep").join("too deep.mp4"));
    touch(&clips.join("Exports").join("export 20MB.mp4"));
    touch_hidden(&clips.join("hidden.mp4"));
    std::fs::create_dir_all(clips.join("dir.mp4")).unwrap();

    let mut names: Vec<String> = walk(&clips, Some(&clips.join("exports")))
        .unwrap()
        .into_iter()
        .map(|f| {
            f.path
                .strip_prefix(&clips)
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            r"Game\Game 2026-12-17 21-04-33.mp4",
            "ROOT2.MP4",
            "root.mp4"
        ]
    );

    // Through the library: empty files are listed as unreadable, with the file name as title.
    let lib = Library::new(t.paths());
    let listing = lib.list();
    assert_eq!(listing.state, DirState::Ok);
    assert!(listing.default_dir);
    assert_eq!(listing.clips.len(), 3);
    assert_eq!(listing.total_bytes, 0);
    for c in &listing.clips {
        assert!(!c.readable);
        assert_eq!(c.title, c.file_name);
        assert_eq!((c.duration_s, c.width, c.height), (0.0, 0, 0));
        assert!(c.thumb.is_none() && c.strip.is_none());
        assert!(c.clip_id.starts_with('h'));
    }
    let generated = listing
        .clips
        .iter()
        .find(|c| c.file_name.starts_with("Game "))
        .unwrap();
    assert!(!generated.custom_name);
    let custom = listing
        .clips
        .iter()
        .find(|c| c.file_name == "root.mp4")
        .unwrap();
    assert!(custom.custom_name);

    // A rescan reads nothing new.
    let probes = lib.scan.probes();
    assert_eq!(lib.list().clips.len(), 3);
    assert_eq!(lib.scan.probes(), probes);
    // A changed file is read again.
    std::fs::write(clips.join("root.mp4"), b"not an mp4").unwrap();
    let listing = lib.list();
    assert_eq!(lib.scan.probes(), probes + 1);
    assert_eq!(listing.total_bytes, 10);
}

#[test]
fn listing_missing_and_unreadable_dir() {
    let t = TempDir::new("missing");
    let lib = Library::new(t.paths());
    let listing = lib.list();
    assert_eq!(listing.state, DirState::Missing);
    assert!(listing.default_dir);
    assert!(listing.clips.is_empty());
    assert_eq!(listing.dir, t.path().join("clips").to_string_lossy());
    // Listing creates nothing.
    assert!(!t.path().join("clips").exists());

    // A configured folder that does not exist is not the default one.
    let elsewhere = t.path().join("elsewhere");
    std::fs::create_dir_all(t.path().join("config")).unwrap();
    std::fs::write(
        t.path().join("config").join("settings.json"),
        serde_json::json!({ "general": { "clips_dir": elsewhere } }).to_string(),
    )
    .unwrap();
    let listing = lib.list();
    assert_eq!(listing.state, DirState::Missing);
    assert!(!listing.default_dir);
    assert_eq!(listing.dir, elsewhere.to_string_lossy());

    // A file where the folder should be cannot be listed.
    touch(&elsewhere);
    let listing = lib.list();
    assert_eq!(listing.state, DirState::Unreadable);
    assert!(listing.error.is_some());

    // A broken settings file falls back to the defaults and is left alone.
    let settings = t.path().join("config").join("settings.json");
    std::fs::write(&settings, b"{ not json").unwrap();
    assert!(lib.list().default_dir);
    assert_eq!(std::fs::read(&settings).unwrap(), b"{ not json");
}

// ---------------------------------------------------------------------------------------------
// Guard

#[test]
fn path_guard() {
    let t = TempDir::new("guard");
    let clips = t.path().join("clips");
    let file = clips.join("Game").join("a.mp4");
    touch(&file);
    touch(&clips.join("root.mp4"));
    touch(&clips.join("Game").join("deep").join("b.mp4"));
    touch(&t.path().join("outside.mp4"));
    touch(&clips.join("notes.txt"));
    std::fs::create_dir_all(clips.join("dir.mp4")).unwrap();

    assert_eq!(library_file(&clips, &file).unwrap(), file);
    assert!(library_file(&clips, &clips.join("root.mp4")).is_ok());
    // Different letter case is the same place on Windows.
    let upper = PathBuf::from(file.to_string_lossy().to_uppercase());
    assert_eq!(library_file(&clips, &upper).unwrap(), {
        let mut p = clips.clone();
        p.push("GAME");
        p.push("A.MP4");
        p
    });

    let code_of = |p: &Path| library_file(&clips, p).unwrap_err().code;
    assert_eq!(
        code_of(&t.path().join("outside.mp4")),
        code::OUTSIDE_LIBRARY
    );
    assert_eq!(
        code_of(&clips.join("Game").join("..").join("..").join("outside.mp4")),
        code::OUTSIDE_LIBRARY
    );
    assert_eq!(
        code_of(&clips.join("..").join("clips").join("root.mp4")),
        code::OUTSIDE_LIBRARY
    );
    assert_eq!(code_of(&clips.join("dir.mp4")), code::OUTSIDE_LIBRARY);
    assert_eq!(code_of(&clips.join("Game")), code::OUTSIDE_LIBRARY);
    assert_eq!(code_of(&clips), code::OUTSIDE_LIBRARY);
    assert_eq!(code_of(&clips.join("notes.txt")), code::OUTSIDE_LIBRARY);
    assert_eq!(
        code_of(&clips.join("Game").join("deep").join("b.mp4")),
        code::OUTSIDE_LIBRARY
    );
    assert_eq!(code_of(Path::new(r"Game\a.mp4")), code::OUTSIDE_LIBRARY);
    assert_eq!(
        code_of(&clips.join("root.mp4:stream.mp4")),
        code::OUTSIDE_LIBRARY
    );
    assert_eq!(code_of(&clips.join("gone.mp4")), code::NOT_FOUND);
    // A sibling folder that shares the prefix is outside.
    touch(&t.path().join("clips2").join("x.mp4"));
    assert_eq!(
        code_of(&t.path().join("clips2").join("x.mp4")),
        code::OUTSIDE_LIBRARY
    );
}

// ---------------------------------------------------------------------------------------------
// Rename

#[test]
fn rename_validation_and_collisions() {
    let t = TempDir::new("rename");
    let dir = t.path().join("clips").join("Game");
    let src = dir.join("Game 2026-12-17 21-04-33.MP4");
    touch(&src);
    touch(&dir.join("Taken.MP4"));

    for bad in ["", "   ", "<>", " . . ", "...", "*?"] {
        assert_eq!(
            renamed_path(&src, bad).unwrap_err().code,
            code::INVALID_NAME,
            "{bad:?}"
        );
    }
    assert_eq!(
        renamed_path(&src, "clip.part").unwrap_err().code,
        code::INVALID_NAME
    );
    // Trimmed, sanitized, extension kept as it was.
    assert_eq!(
        renamed_path(&src, "  Ace: clutch?  ").unwrap(),
        dir.join("Ace clutch.MP4")
    );

    let taken = renamed_path(&src, "Taken").unwrap();
    assert_eq!(
        rename_file(&src, &taken).unwrap_err().code,
        code::NAME_TAKEN
    );
    let taken_other_case = renamed_path(&src, "taken").unwrap();
    assert_eq!(
        rename_file(&src, &taken_other_case).unwrap_err().code,
        code::NAME_TAKEN
    );
    assert!(src.exists());

    let dst = renamed_path(&src, "Ace clutch").unwrap();
    rename_file(&src, &dst).unwrap();
    assert!(dst.exists() && !src.exists());
    // A change of letter case only is allowed.
    let lower = renamed_path(&dst, "ace clutch").unwrap();
    rename_file(&dst, &lower).unwrap();
    let names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(names.contains(&"ace clutch.MP4".to_owned()), "{names:?}");
    // The same name is a no-op.
    rename_file(&lower, &lower).unwrap();

    // Through the library: the guard applies, and the result is the new entry.
    let lib = Library::new(t.paths());
    let e = lib.rename(&lower, "Final").unwrap();
    assert_eq!(e.file_name, "Final.MP4");
    // An empty file is unreadable: its title is the file name.
    assert_eq!(e.title, "Final.MP4");
    assert!(!e.readable);
    assert!(e.custom_name);
    assert_eq!(
        lib.rename(&dir.join("gone.mp4"), "x").unwrap_err().code,
        code::NOT_FOUND
    );
    touch(&t.path().join("outside.mp4"));
    assert_eq!(
        lib.rename(&t.path().join("outside.mp4"), "x")
            .unwrap_err()
            .code,
        code::OUTSIDE_LIBRARY
    );
    assert!(t.path().join("outside.mp4").exists());
}

#[test]
fn delete_refuses_outside_paths_without_touching_them() {
    let t = TempDir::new("delete");
    touch(&t.path().join("clips").join("keep.mp4"));
    let outside = t.path().join("outside.mp4");
    touch(&outside);
    let lib = Library::new(t.paths());
    // Only paths the guard refuses: the shell is never called.
    let r = lib.delete(&[
        outside.clone(),
        t.path().join("clips").join("..").join("outside.mp4"),
        t.path().join("clips"),
    ]);
    assert!(r.deleted.is_empty());
    assert_eq!(r.failed.len(), 3);
    assert!(outside.exists());
    assert!(t.path().join("clips").join("keep.mp4").exists());
}

/// Several files are shown one Explorer window per folder: folders compare ignoring case and in
/// order of first appearance, a file given twice is selected once, and a folder below another is
/// a folder of its own.
#[test]
fn reveal_groups_files_by_folder() {
    let p = PathBuf::from;
    let groups = group_by_folder(&[
        p(r"C:\Clips\Game A\one.mp4"),
        p(r"C:\Clips\Exports\x.mp4"),
        p(r"c:\clips\GAME A\two.mp4"),
        p(r"C:\Clips\Exports\y.mp4"),
        p(r"C:\CLIPS\game a\ONE.mp4"),
        p(r"C:\Clips\Game A\Sub\three.mp4"),
        p(r"D:\one.mp4"),
    ]);
    assert_eq!(
        groups,
        vec![
            (
                p(r"C:\Clips\Game A"),
                vec![p(r"C:\Clips\Game A\one.mp4"), p(r"c:\clips\GAME A\two.mp4")]
            ),
            (
                p(r"C:\Clips\Exports"),
                vec![p(r"C:\Clips\Exports\x.mp4"), p(r"C:\Clips\Exports\y.mp4")]
            ),
            (
                p(r"C:\Clips\Game A\Sub"),
                vec![p(r"C:\Clips\Game A\Sub\three.mp4")]
            ),
            (p(r"D:\"), vec![p(r"D:\one.mp4")]),
        ]
    );
    assert!(group_by_folder(&[]).is_empty());
}

/// Every path is checked before anything opens: these calls never reach Explorer.
#[test]
fn reveal_many_checks_every_path_first() {
    let t = TempDir::new("reveal-many");
    let file = t.path().join("a.mp4");
    touch(&file);
    let missing = t.path().join("missing.mp4");
    let e = reveal_many(&[file.clone(), missing.clone()]).unwrap_err();
    assert_eq!(e.code, code::NOT_FOUND);
    assert_eq!(e.message, format!("{} does not exist.", missing.display()));
    // A relative path, and a folder, are not files that can be shown.
    let e = reveal_many(&[PathBuf::from("a.mp4"), file.clone()]).unwrap_err();
    assert_eq!(e.code, code::NOT_FOUND);
    let e = reveal_many(&[file, t.path().to_path_buf()]).unwrap_err();
    assert_eq!(e.code, code::NOT_FOUND);
    // An empty list does nothing.
    reveal_many(&[]).unwrap();
}

#[test]
fn clipboard_payload_layout() {
    let paths = [PathBuf::from(r"C:\a.mp4"), PathBuf::from(r"D:\b c.mp4")];
    let b = drop_files_bytes(&paths);
    // DROPFILES: pFiles = 20, pt = (0, 0), fNC = 0, fWide = 1.
    assert_eq!(&b[0..4], &20u32.to_le_bytes());
    assert_eq!(&b[16..20], &1i32.to_le_bytes());
    let list: Vec<u16> = b[20..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .collect();
    let text = String::from_utf16(&list).unwrap();
    assert_eq!(text, "C:\\a.mp4\0D:\\b c.mp4\0\0");
}

// ---------------------------------------------------------------------------------------------
// Hardware: FFmpeg

/// Width and height from a JPEG's first SOFn marker.
fn jpeg_size(path: &Path) -> (u32, u32) {
    let b = std::fs::read(path).unwrap();
    assert_eq!(&b[0..2], &[0xFF, 0xD8], "not a JPEG");
    let mut i = 2;
    while i + 9 < b.len() {
        assert_eq!(b[i], 0xFF);
        let marker = b[i + 1];
        let len = usize::from(u16::from_be_bytes([b[i + 2], b[i + 3]]));
        if (0xC0..=0xCF).contains(&marker) && ![0xC4, 0xC8, 0xCC].contains(&marker) {
            let h = u16::from_be_bytes([b[i + 5], b[i + 6]]);
            let w = u16::from_be_bytes([b[i + 7], b[i + 8]]);
            return (u32::from(w), u32::from(h));
        }
        i += 2 + len;
    }
    panic!("no SOF marker in {}", path.display());
}

/// A 3 s synthetic clip: `testsrc2` 640x360 at 30 fps with a keyframe every 15 frames, and a
/// sine tone.
fn make_clip(out: &Path, freq: u32) {
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    let status = std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .args(["-f", "lavfi", "-i", "testsrc2=size=640x360:rate=30"])
        .args(["-f", "lavfi", "-i"])
        .arg(format!("sine=frequency={freq}:sample_rate=48000"))
        .args([
            "-t", "3", "-c:v", "libx264", "-g", "15", "-pix_fmt", "yuv420p",
        ])
        .args(["-c:a", "aac", "-b:a", "96k"])
        .arg(out)
        .status()
        .expect("ffmpeg on PATH");
    assert!(status.success(), "ffmpeg failed for {}", out.display());
}

#[test]
#[ignore = "hardware"]
fn hw_scan_thumbnail_and_filmstrip() {
    let t = TempDir::new("hw");
    let clips = t.path().join("clips");
    let a = clips
        .join("Desktop")
        .join("Desktop 2026-12-17 21-04-33.mp4");
    let b = clips.join("Game").join("My clip.mp4");
    make_clip(&a, 440);
    make_clip(&b, 660);

    let lib = Library::new(t.paths());
    let listing = lib.list();
    assert_eq!(listing.state, DirState::Ok);
    assert_eq!(listing.clips.len(), 2);
    for c in &listing.clips {
        assert!(c.readable, "{}", c.path);
        assert!((c.duration_s - 3.0).abs() < 0.2, "{}", c.duration_s);
        assert_eq!((c.width, c.height), (640, 360));
        assert!((c.fps - 30.0).abs() < 0.5, "{}", c.fps);
        assert_eq!(c.audio_tracks.len(), 1);
        assert!(c.thumb.is_none());
    }
    let ca = listing
        .clips
        .iter()
        .find(|c| Path::new(&c.path) == a)
        .unwrap();
    assert_eq!((ca.title.as_str(), ca.custom_name), ("Desktop", false));
    let cb = listing
        .clips
        .iter()
        .find(|c| Path::new(&c.path) == b)
        .unwrap();
    assert_eq!((cb.title.as_str(), cb.custom_name), ("My clip", true));
    println!("scan: {} clips", listing.clips.len());

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let status = lib.ffmpeg_status().await;
        println!("ffmpeg: {status:?}");
        assert!(status.found);

        // Thumbnail: made once, 480 px wide, reused.
        let t0 = std::time::Instant::now();
        let thumb = lib.thumbnail(a.clone()).await.unwrap();
        let first = t0.elapsed();
        assert!(thumb.starts_with(lib.paths.thumbs_dir()));
        assert_eq!(jpeg_size(&thumb), (480, 270));
        assert_eq!(lib.media.runs(), 1);
        let t1 = std::time::Instant::now();
        assert_eq!(lib.thumbnail(a.clone()).await.unwrap(), thumb);
        let second = t1.elapsed();
        assert_eq!(lib.media.runs(), 1, "the cached thumbnail was made again");
        println!("thumbnail: first {first:?}, cached {second:?}");

        // Two requests for the same image at once run FFmpeg once.
        let spawn = |p: PathBuf| {
            let l = Arc::clone(&lib);
            tokio::spawn(async move { l.thumbnail(p).await })
        };
        let (hx, hy) = (spawn(b.clone()), spawn(b.clone()));
        let (x, y) = (hx.await.unwrap(), hy.await.unwrap());
        assert_eq!(x.unwrap(), y.unwrap());
        assert_eq!(
            lib.media.runs(),
            2,
            "a request did not wait for the running job"
        );

        // Filmstrip: 72 px tiles side by side, reused.
        let strip = lib.filmstrip(a.clone()).await.unwrap();
        assert_eq!(lib.media.runs(), 3);
        assert_eq!(strip.tile_height, 72);
        assert_eq!(strip.tile_width, 128);
        assert!(strip.tiles >= 2 && strip.tiles <= 30, "{}", strip.tiles);
        assert!(strip.interval_s > 0.0);
        assert_eq!(
            jpeg_size(Path::new(&strip.path)),
            (strip.tiles * strip.tile_width, strip.tile_height)
        );
        assert_eq!(lib.filmstrip(a.clone()).await.unwrap(), strip);
        assert_eq!(lib.media.runs(), 3, "the cached filmstrip was made again");
        println!("filmstrip: {strip:?}");
    });

    // A rescan sees the cache files and reads no clip again.
    let probes = lib.scan.probes();
    let listing = lib.list();
    assert_eq!(lib.scan.probes(), probes);
    let ca = listing
        .clips
        .iter()
        .find(|c| Path::new(&c.path) == a)
        .unwrap();
    assert!(ca.thumb.is_some() && ca.strip.is_some());
    let cb = listing
        .clips
        .iter()
        .find(|c| Path::new(&c.path) == b)
        .unwrap();
    assert!(cb.thumb.is_some() && cb.strip.is_none());

    // A fresh library (a new window) finds the cached images without FFmpeg.
    let lib2 = Library::new(t.paths());
    let listing = lib2.list();
    assert!(listing.clips.iter().all(|c| c.thumb.is_some()));
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        lib2.thumbnail(a.clone()).await.unwrap();
        lib2.filmstrip(a.clone()).await.unwrap();
    });
    assert_eq!(lib2.media.runs(), 0);
    drop(Arc::clone(&lib2));
}

// ---------------------------------------------------------------------------------------------
// Recycle Bin: opt-in, real

/// Moves one generated file to the real Recycle Bin through the normal delete path, so the
/// hand-written progress sink in shell::recycle runs for real. Opt-in twice: --ignored and
/// `YOINK_TEST_RECYCLE=1`. Leaves one small file named
/// `Yoink recycle test (safe to delete).mp4` in the Recycle Bin; never lists, empties or
/// restores anything there.
#[test]
#[ignore = "recycle bin"]
fn recycle_bin_delete_for_real() {
    if std::env::var("YOINK_TEST_RECYCLE").as_deref() != Ok("1") {
        println!("recycle_bin_delete_for_real: skipped (set YOINK_TEST_RECYCLE=1 to run it)");
        return;
    }
    let t = TempDir::new("recycle");
    let clips = t.path().join("clips");
    let file = clips
        .join("Desktop")
        .join("Yoink recycle test (safe to delete).mp4");
    let have_ffmpeg = std::process::Command::new("ffmpeg")
        .arg("-version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if have_ffmpeg {
        make_clip(&file, 440);
    } else {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, b"Yoink recycle test").unwrap();
    }

    let lib = Library::new(t.paths());
    let listing = lib.list();
    let entry = listing
        .clips
        .iter()
        .find(|c| Path::new(&c.path) == file)
        .expect("the test clip is listed")
        .clone();
    let cache_files = |id: &str| -> Vec<PathBuf> {
        CacheKind::ALL
            .iter()
            .filter_map(|k| {
                let dir = lib.paths.cache_dir().join(k.dir_name());
                std::fs::read_dir(dir).ok().map(|rd| (*k, rd))
            })
            .flat_map(|(k, rd)| rd.filter_map(|e| e.ok()).map(move |e| (k, e)))
            .filter(|(k, e)| is_cache_file_of(*k, &e.file_name().to_string_lossy(), id))
            .map(|(_, e)| e.path())
            .collect()
    };
    if have_ffmpeg {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let thumb = rt.block_on(lib.thumbnail(file.clone())).unwrap();
        assert!(thumb.exists());
        assert_eq!(cache_files(&entry.clip_id).len(), 1);
    }

    let r = lib.delete(std::slice::from_ref(&file));
    println!("recycle: {r:?}");
    // Success, so the sink did not have to refuse a permanent delete.
    assert!(r.failed.is_empty(), "{:?}", r.failed);
    assert_eq!(r.deleted, [file.to_string_lossy().into_owned()]);
    assert!(!file.exists(), "the file is still there");
    assert!(
        !lib.list().clips.iter().any(|c| Path::new(&c.path) == file),
        "the scan still lists the file"
    );
    assert!(
        cache_files(&entry.clip_id).is_empty(),
        "cache files were left behind"
    );

    // Deleting it again: refused by the guard as not found, no panic, nothing else touched.
    let again = lib.delete(std::slice::from_ref(&file));
    println!("again: {again:?}");
    assert!(again.deleted.is_empty());
    let expected = library_file(&clips, &file).unwrap_err();
    assert_eq!(expected.code, code::NOT_FOUND);
    assert_eq!(again.failed.len(), 1);
    assert_eq!(again.failed[0].message, expected.message);
}
