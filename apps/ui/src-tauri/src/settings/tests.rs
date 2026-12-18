// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Tests of the settings commands. They use temporary folders and fakes in place of the dialog
//! and of the programs that would open a file: nothing here shows a window or starts a program.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use yoink_proto::settings::RateControl;
use yoink_proto::{Paths, Settings};

use super::commands::open_notices_in;
use super::dialog::{self, DialogKind, DialogRequest, FileFilter};
use super::*;
use crate::library::{Library, code};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "yoink-ui-test-settings-{tag}-{}-{}",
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
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// ---------------------------------------------------------------------------------------------
// settings_estimate

#[test]
fn estimate_uses_the_recorders_formulas() {
    let defaults = Settings::default();
    assert_eq!(
        estimate(defaults.clone()),
        Estimate {
            typical_bytes: defaults.buffer_typical_bytes(),
            limit_bytes: defaults.buffer_limit_bytes(),
        }
    );
    // 30 s at 20 Mbps plus three 160 kbps tracks: (20,000,000 + 480,000) / 8 * 30.
    assert_eq!(estimate(defaults).typical_bytes, 76_800_000);

    let mut big = Settings::default();
    big.replay.seconds = 120;
    big.video.bitrate_kbps = 80_000;
    big.video.rate_control = RateControl::Cbr;
    big.audio.bitrate_kbps = 192;
    let e = estimate(big.clone());
    assert_eq!(e.typical_bytes, big.buffer_typical_bytes());
    assert_eq!(e.limit_bytes, big.buffer_limit_bytes());
    assert!(e.limit_bytes > e.typical_bytes);
}

#[test]
fn estimate_sanitises_first() {
    let mut wild = Settings::default();
    wild.replay.seconds = 10_000;
    wild.video.bitrate_kbps = 1;
    wild.audio.bitrate_kbps = 150;
    let clean = wild.clone().sanitized();
    assert_eq!(clean.replay.seconds, 600);
    assert_eq!(clean.video.bitrate_kbps, 2000);
    assert_eq!(clean.audio.bitrate_kbps, 160);
    let e = estimate(wild.clone());
    assert_eq!(e.typical_bytes, clean.buffer_typical_bytes());
    assert_eq!(e.limit_bytes, clean.buffer_limit_bytes());
    assert_ne!(e.typical_bytes, wild.buffer_typical_bytes());
}

#[test]
fn estimate_reads_the_pages_json() {
    // The page sends the whole settings object; missing fields take their defaults.
    let s: Settings =
        serde_json::from_value(serde_json::json!({"replay": {"seconds": 60}})).unwrap();
    let e = estimate(s);
    let mut d = Settings::default();
    d.replay.seconds = 60;
    assert_eq!(e.typical_bytes, d.buffer_typical_bytes());
}

// ---------------------------------------------------------------------------------------------
// hotkey_check

#[test]
fn hotkey_check_accepts() {
    let ok = |t: &str| check_hotkey(t).unwrap_or_else(|e| panic!("{t}: {e}"));
    assert_eq!(
        ok("Alt+F8"),
        HotkeyChecked {
            canonical: "Alt+F8".into(),
            parts: vec!["Alt".into(), "F8".into()],
        }
    );
    let c = ok("Ctrl+Shift+F9");
    assert_eq!(c.canonical, "Ctrl+Shift+F9");
    assert_eq!(c.parts, ["Ctrl", "Shift", "F9"]);
    // KeyboardEvent.code names, in the order the page builds them.
    let c = ok("Alt+KeyC");
    assert_eq!(c.canonical, "Alt+C");
    assert_eq!(c.parts, ["Alt", "C"]);
    assert_eq!(ok("Ctrl+Alt+Digit5").canonical, "Ctrl+Alt+5");
    assert_eq!(ok("Win+ArrowUp").canonical, "Win+Up");
    // A function key needs no modifier.
    assert_eq!(ok("F10").parts, ["F10"]);
    assert_eq!(ok("Shift+NumpadAdd").canonical, "Shift+NumpadAdd");
}

#[test]
fn hotkey_check_accepts_the_default() {
    // The combination the Settings page puts back on Backspace.
    let want = HotkeyChecked {
        canonical: "Alt+S".into(),
        parts: vec!["Alt".into(), "S".into()],
    };
    assert_eq!(yoink_proto::settings::DEFAULT_HOTKEY, "Alt+S");
    assert_eq!(
        check_hotkey(yoink_proto::settings::DEFAULT_HOTKEY),
        Ok(want.clone())
    );
    assert_eq!(check_hotkey("Alt+KeyS"), Ok(want));
    assert_eq!(
        check_hotkey(&Settings::default().replay.hotkey).map(|c| c.canonical),
        Ok("Alt+S".to_owned())
    );
}

#[test]
fn hotkey_check_refuses_with_a_sentence() {
    let refused = |t: &str| {
        let e = check_hotkey(t).expect_err(t);
        assert_eq!(e.code, INVALID_HOTKEY, "{t}");
        e.message
    };
    assert_eq!(refused("KeyA"), "Add Ctrl, Alt or Win to this key");
    assert_eq!(refused("A"), "Add Ctrl, Alt or Win to this key");
    assert_eq!(refused("Shift+KeyA"), "Add Ctrl, Alt or Win to this key");
    assert_eq!(refused("Escape"), "This key cannot be used");
    assert_eq!(refused("Alt+Escape"), "This key cannot be used");
    assert_eq!(
        refused("Ctrl+Alt"),
        "Press a key besides Ctrl, Alt, Shift and Win"
    );
    assert_eq!(refused("Alt+NumpadEnter"), "This key cannot be used");
    assert_eq!(refused("Alt+IntlBackslash"), "This key cannot be used");
    assert_eq!(refused(""), "This key cannot be used");
}

// ---------------------------------------------------------------------------------------------
// ffmpeg_recheck

fn library(dir: &Path) -> std::sync::Arc<Library> {
    Library::new(Paths {
        profile: "t34".into(),
        config_dir: dir.join("config"),
        local_dir: dir.join("local"),
        default_clips_dir: dir.join("clips"),
    })
}

#[test]
fn recheck_forgets_a_cached_failure() {
    let tmp = TempDir::new("recheck");
    let lib = library(tmp.path());
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let runs = AtomicU32::new(0);
    let detect = |ok: bool| {
        runs.fetch_add(1, Ordering::Relaxed);
        async move {
            if ok {
                Ok(1u32)
            } else {
                Err(crate::library::err("ffmpeg_not_found", "not found"))
            }
        }
    };
    let cell =
        crate::library::media::Detection::<Result<u32, crate::daemon::IpcErrorDto>>::default();
    // A failure is kept: a second use does not detect again.
    assert!(rt.block_on(cell.get_or_init(|| detect(false))).is_err());
    assert!(rt.block_on(cell.get_or_init(|| detect(true))).is_err());
    assert_eq!(runs.load(Ordering::Relaxed), 1);
    // Forgetting it makes the next use detect anew.
    cell.forget();
    assert!(cell.cached().is_none());
    assert_eq!(rt.block_on(cell.get_or_init(|| detect(true))).unwrap(), 1);
    assert_eq!(runs.load(Ordering::Relaxed), 2);

    // The library's own detection: a kept failure is gone after forget_ffmpeg.
    lib.media.ffmpeg.forget();
    let failed = rt.block_on(
        lib.media
            .ffmpeg
            .get_or_init(|| async { Err(crate::library::err("ffmpeg_not_found", "not found")) }),
    );
    assert!(failed.is_err());
    assert!(lib.media.ffmpeg.cached().is_some());
    lib.forget_ffmpeg();
    assert!(lib.media.ffmpeg.cached().is_none());
}

// ---------------------------------------------------------------------------------------------
// open_notices

#[test]
fn notices_lookup() {
    let tmp = TempDir::new("notices");
    let dir = tmp.path();
    assert_eq!(find_notices(dir), None);

    let mut opened = Vec::new();
    let e = open_notices_in(Some(dir), |a| {
        opened.push(a.clone());
        Ok(())
    })
    .unwrap_err();
    assert_eq!(e.code, code::NOT_FOUND);
    assert!(opened.is_empty());
    assert_eq!(
        open_notices_in(None, |_| Ok(())).unwrap_err().code,
        code::NOT_FOUND
    );

    // Only the file without an extension: Notepad.
    std::fs::write(dir.join(NOTICES_PLAIN), b"x").unwrap();
    assert_eq!(
        find_notices(dir),
        Some(OpenAction::Notepad(dir.join(NOTICES_PLAIN)))
    );
    // Both: the .txt with the default program.
    std::fs::write(dir.join(NOTICES_TXT), b"x").unwrap();
    assert_eq!(
        find_notices(dir),
        Some(OpenAction::Shell(dir.join(NOTICES_TXT)))
    );
    open_notices_in(Some(dir), |a| {
        opened.push(a.clone());
        Ok(())
    })
    .unwrap();
    assert_eq!(opened, [OpenAction::Shell(dir.join(NOTICES_TXT))]);

    // A failure to open reaches the page as `io`.
    let e = open_notices_in(Some(dir), |_| Err("no viewer".into())).unwrap_err();
    assert_eq!(
        (e.code.as_str(), e.message.as_str()),
        (code::IO, "no viewer")
    );

    // A folder with the licence name is not the file.
    let tmp2 = TempDir::new("notices-dir");
    std::fs::create_dir(tmp2.path().join(NOTICES_TXT)).unwrap();
    assert_eq!(find_notices(tmp2.path()), None);
}

// ---------------------------------------------------------------------------------------------
// The dialogs, behind their seam

fn request(start: Option<PathBuf>) -> DialogRequest {
    DialogRequest {
        kind: DialogKind::File(vec![FileFilter {
            name: "FFmpeg".into(),
            pattern: "ffmpeg.exe".into(),
        }]),
        title: "Locate FFmpeg".into(),
        start,
    }
}

#[test]
fn dialog_results() {
    let r = request(None);
    // Chosen.
    let got = dialog::pick(&r, |req| {
        assert_eq!(req.title, "Locate FFmpeg");
        Ok(Some(PathBuf::from(r"C:\tools\ffmpeg.exe")))
    })
    .unwrap();
    assert_eq!(got.as_deref(), Some(r"C:\tools\ffmpeg.exe"));
    // Cancelled.
    assert_eq!(dialog::pick(&r, |_| Ok(None)).unwrap(), None);
    // Failed.
    let e = dialog::pick(&r, |_| Err("The dialog is not available.".into())).unwrap_err();
    assert_eq!(e.code, code::IO);
    assert_eq!(e.message, "The dialog is not available.");
    // The cancel HRESULT, and nothing else, counts as cancelled.
    assert!(dialog::is_cancelled(0x8007_04C7_u32 as i32));
    assert!(!dialog::is_cancelled(0x8000_4005_u32 as i32));
    assert!(!dialog::is_cancelled(0));
}

#[test]
fn dialog_start_folder() {
    let tmp = TempDir::new("start");
    let dir = tmp.path();
    let sub = dir.join("clips");
    std::fs::create_dir(&sub).unwrap();
    let file = sub.join("ffmpeg.exe");
    std::fs::write(&file, b"").unwrap();
    let s = |p: &Path| p.to_string_lossy().into_owned();

    // A folder, a file (its folder), a missing folder (its nearest parent).
    assert_eq!(
        dialog::start_folder(Some(&s(&sub)), None),
        Some(sub.clone())
    );
    assert_eq!(
        dialog::start_folder(Some(&s(&file)), None),
        Some(sub.clone())
    );
    assert_eq!(
        dialog::start_folder(Some(&s(&sub.join("a").join("b"))), None),
        Some(sub.clone())
    );
    // Empty or relative: the fallback.
    assert_eq!(
        dialog::start_folder(Some("  "), Some(&sub)),
        Some(sub.clone())
    );
    assert_eq!(dialog::start_folder(None, Some(&sub)), Some(sub.clone()));
    assert_eq!(
        dialog::start_folder(Some("relative"), Some(&sub)),
        Some(sub.clone())
    );
    // Nothing given: the shell chooses.
    assert_eq!(dialog::start_folder(None, None), None);
}
