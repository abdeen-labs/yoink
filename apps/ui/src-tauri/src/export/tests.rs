// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

//! Export tests. The plain ones use small synthetic clips (written with `yoink-mp4`, never
//! decoded), a stand-in for FFmpeg's run and a stand-in for the clipboard: no process is
//! started and the clipboard is never touched. The `hardware` ones (tests/hw.rs) run FFmpeg.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use yoink_export::{
    ExportError, ExportRequest, ExportResult, FfmpegCaps, FfmpegSource, Preset, Progress, Stage,
    TrackMix, TrimRange,
};

use super::{
    BatchFinishedEvent, BatchProgressEvent, Copier, ExportEvents, Exporter, FinishedEvent, PlanRow,
    PlansArgs, ProgressEvent, Runner, StartArgs, Throttle, free_output, job, numbered_name,
    same_dir, sanitized_stem,
};
use crate::editor::tests::{STD_TRACKS, TempDir, meta, write_clip};
use crate::library::{Library, code};

// ---------------------------------------------------------------------------------------------
// Helpers

/// Collects a job's events.
#[derive(Default)]
pub(crate) struct Collect {
    pub progress: Mutex<Vec<ProgressEvent>>,
    pub finished: Mutex<Vec<FinishedEvent>>,
    pub batch_progress: Mutex<Vec<BatchProgressEvent>>,
    pub batch_finished: Mutex<Vec<BatchFinishedEvent>>,
    cv: Condvar,
}

impl ExportEvents for Collect {
    fn progress(&self, event: &ProgressEvent) {
        self.progress.lock().unwrap().push(event.clone());
    }

    fn finished(&self, event: &FinishedEvent) {
        self.finished.lock().unwrap().push(event.clone());
        self.cv.notify_all();
    }

    fn batch_progress(&self, event: &BatchProgressEvent) {
        self.batch_progress.lock().unwrap().push(event.clone());
    }

    fn batch_finished(&self, event: &BatchFinishedEvent) {
        // Under the lock of `finished`, which the condition variable waits with.
        let _guard = self.finished.lock().unwrap();
        self.batch_finished.lock().unwrap().push(event.clone());
        self.cv.notify_all();
    }
}

impl Collect {
    /// Waits until `n` finished events have arrived; returns them all.
    pub(crate) fn wait_finished(&self, n: usize, limit: Duration) -> Vec<FinishedEvent> {
        let guard = self.finished.lock().unwrap();
        let (guard, _) = self
            .cv
            .wait_timeout_while(guard, limit, |f| f.len() < n)
            .unwrap();
        guard.clone()
    }

    /// Waits until `n` batch finished events have arrived; returns them all.
    pub(crate) fn wait_batch_finished(&self, n: usize, limit: Duration) -> Vec<BatchFinishedEvent> {
        let guard = self.finished.lock().unwrap();
        let _ = self
            .cv
            .wait_timeout_while(guard, limit, |_| {
                self.batch_finished.lock().unwrap().len() < n
            })
            .unwrap();
        self.batch_finished.lock().unwrap().clone()
    }
}

pub(crate) fn fake_caps() -> FfmpegCaps {
    FfmpegCaps {
        path: PathBuf::from(r"C:\nowhere\ffmpeg.exe"),
        source: FfmpegSource::Path,
        version: "test".into(),
        has_libx264: true,
        has_nvenc: false,
        has_amf: false,
        has_qsv: false,
        has_mf: false,
    }
}

/// A library clip of 2 s with three tracks; returns the test folder, the exporter and the clip.
fn setup(tag: &str) -> (TempDir, Arc<Exporter>, PathBuf) {
    let t = TempDir::new(tag);
    let clip = t
        .path()
        .join("clips")
        .join("Counter-Strike 2")
        .join("Counter-Strike 2 2026-12-17 21-04-33.mp4");
    write_clip(&clip, &meta("export-test", &STD_TRACKS), [false; 3]);
    let ex = Exporter::new(Library::new(t.paths()));
    (t, ex, clip)
}

fn args(clip: &Path, stem: &str) -> StartArgs {
    StartArgs {
        input: clip.to_string_lossy().into_owned(),
        trim: None,
        crop: None,
        tracks: (0..3)
            .map(|index| TrackMix {
                index,
                gain_db: 0.0,
                muted: false,
            })
            .collect(),
        preset: Preset::TargetSize { bytes: 20_000_000 },
        file_stem: stem.into(),
        dir: None,
        copy_to_clipboard: false,
    }
}

/// A stand-in run: reports a few stages and writes `bytes` to the request's output.
fn writing_runner(bytes: usize) -> Runner {
    Arc::new(move |_info, req, _caps, on_progress, _cancel| {
        let stages = [
            Stage::Mixing,
            Stage::Encoding { pass: 1, passes: 2 },
            Stage::Encoding { pass: 2, passes: 2 },
        ];
        for s in stages {
            for i in 0..=4 {
                on_progress(Progress {
                    stage: s,
                    fraction: i as f32 / 4.0,
                });
            }
        }
        on_progress(Progress {
            stage: Stage::Finishing,
            fraction: 1.0,
        });
        std::fs::write(&req.output, vec![7u8; bytes])?;
        Ok(ExportResult {
            output: req.output.clone(),
            bytes: bytes as u64,
            attempts: 1,
            plan: yoink_export::plan(
                &yoink_mp4::read_clip_info(&req.input).unwrap(),
                req,
                &fake_caps(),
            )
            .unwrap(),
        })
    })
}

/// A stand-in run that waits for the cancel flag (at most 10 s), then ends like `run` does.
fn waiting_runner(entered: Arc<AtomicBool>) -> Runner {
    Arc::new(move |_info, req, _caps, on_progress, cancel| {
        let part = req.output.with_extension("part.mp4");
        std::fs::write(&part, b"partial")?;
        entered.store(true, Ordering::SeqCst);
        on_progress(Progress {
            stage: Stage::Encoding { pass: 1, passes: 1 },
            fraction: 0.1,
        });
        let t0 = Instant::now();
        while !cancel.load(Ordering::Relaxed) && t0.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = std::fs::remove_file(&part);
        Err(ExportError::Canceled)
    })
}

fn failing_runner() -> Runner {
    Arc::new(|_info, _req, _caps, _on_progress, _cancel| {
        Err(ExportError::Ffmpeg {
            code: Some(1),
            stderr_tail: "line 1\nError while opening encoder".into(),
        })
    })
}

fn wait_until(limit: Duration, f: impl Fn() -> bool) -> bool {
    let t0 = Instant::now();
    while t0.elapsed() < limit {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    f()
}

fn files_in(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

const WAIT: Duration = Duration::from_secs(10);

// ---------------------------------------------------------------------------------------------
// Names and folders

#[test]
fn stem_follows_the_rename_rules() {
    assert_eq!(sanitized_stem("Clutch 20MB").unwrap(), "Clutch 20MB");
    assert_eq!(sanitized_stem("  a<b>:c|d?  ").unwrap(), "a b c d");
    assert_eq!(sanitized_stem("CON").unwrap(), "_CON");
    assert_eq!(sanitized_stem("name. . ").unwrap(), "name");
    assert_eq!(sanitized_stem("..\\..\\evil").unwrap(), ".. .. evil");
    let long = "x".repeat(300);
    assert_eq!(sanitized_stem(&long).unwrap().chars().count(), 80);
    for bad in ["", "   ", "...", "<>:\"/\\|?*"] {
        assert_eq!(
            sanitized_stem(bad).unwrap_err().code,
            code::INVALID_NAME,
            "{bad:?}"
        );
    }
    assert_eq!(
        sanitized_stem("clip.part").unwrap_err().code,
        code::INVALID_NAME
    );
}

#[test]
fn collisions_take_the_next_number() {
    let t = TempDir::new("names");
    let dir = t.path();
    assert_eq!(numbered_name("a", 1), "a.mp4");
    assert_eq!(numbered_name("a", 2), "a (2).mp4");
    assert_eq!(free_output(dir, "a").unwrap(), dir.join("a.mp4"));
    std::fs::write(dir.join("a.mp4"), b"x").unwrap();
    assert_eq!(free_output(dir, "a").unwrap(), dir.join("a (2).mp4"));
    std::fs::write(dir.join("a (2).mp4"), b"x").unwrap();
    assert_eq!(free_output(dir, "a").unwrap(), dir.join("a (3).mp4"));
    // Moving a result in never replaces a file.
    let from = dir.join("a.yoink-1.mp4");
    std::fs::write(&from, b"new").unwrap();
    let placed = job::place(&from, dir, "a").unwrap();
    assert_eq!(placed, dir.join("a (3).mp4"));
    assert_eq!(std::fs::read(dir.join("a.mp4")).unwrap(), b"x");
    assert_eq!(std::fs::read(&placed).unwrap(), b"new");
    assert!(!from.exists());
}

#[test]
fn folder_rule() {
    let (t, ex, _clip) = setup("dirs");
    let settings_dir = t.path().join("clips").join("Exports");
    assert_eq!(ex.resolve_dir(None).unwrap(), settings_dir);
    // The settings' folder may also be named, in any letter case.
    let upper = PathBuf::from(settings_dir.to_string_lossy().to_uppercase());
    assert!(same_dir(&settings_dir, &upper));
    assert!(ex.resolve_dir(Some(&upper.to_string_lossy())).is_ok());
    // Anything else only after the folder dialog returned it.
    let other = t.path().join("elsewhere");
    let e = ex.resolve_dir(Some(&other.to_string_lossy())).unwrap_err();
    assert_eq!(e.code, code::DIR_NOT_ALLOWED);
    let below = settings_dir.join("sub");
    assert_eq!(
        ex.resolve_dir(Some(&below.to_string_lossy()))
            .unwrap_err()
            .code,
        code::DIR_NOT_ALLOWED
    );
    assert_eq!(
        ex.resolve_dir(Some("relative\\dir")).unwrap_err().code,
        code::DIR_NOT_ALLOWED
    );
    assert_eq!(ex.dialog_start(), settings_dir);
    ex.allow_dir(&other);
    assert_eq!(
        ex.resolve_dir(Some(&other.to_string_lossy())).unwrap(),
        other
    );
    assert_eq!(ex.dialog_start(), other);

    // export_start refuses the folder before anything is written.
    let (t2, ex2, clip2) = setup("dirs2");
    let mut a = args(&clip2, "x");
    a.dir = Some(t2.path().join("nope").to_string_lossy().into_owned());
    let events = Arc::new(Collect::default());
    let e = ex2
        .start(fake_caps(), a, writing_runner(10), None, events.clone())
        .unwrap_err();
    assert_eq!(e.code, code::DIR_NOT_ALLOWED);
    assert!(!t2.path().join("nope").exists());
    assert_eq!(ex2.running(), None);
}

#[test]
fn defaults_come_from_the_settings() {
    let (t, ex, _clip) = setup("defaults");
    let d = ex.defaults();
    assert_eq!(
        PathBuf::from(&d.dir),
        t.path().join("clips").join("Exports")
    );
    assert!(d.copy_to_clipboard);
    assert_eq!(d.last_preset, "20mb");
    let custom = t.path().join("my exports");
    std::fs::create_dir_all(t.paths().config_dir).unwrap();
    std::fs::write(
        t.paths().settings_file(),
        serde_json::json!({ "export": { "dir": custom, "copy_to_clipboard": false,
                                        "last_preset": "custom:25" } })
        .to_string(),
    )
    .unwrap();
    let d = ex.defaults();
    assert_eq!(PathBuf::from(&d.dir), custom);
    assert!(!d.copy_to_clipboard);
    assert_eq!(d.last_preset, "custom:25");
    assert_eq!(ex.resolve_dir(None).unwrap(), custom);
}

// ---------------------------------------------------------------------------------------------
// Plans

#[test]
fn plans_one_row_per_preset() {
    let (_t, ex, clip) = setup("plans");
    let bytes = std::fs::metadata(&clip).unwrap().len();
    let rows = ex
        .plans(
            &fake_caps(),
            PlansArgs {
                input: clip.to_string_lossy().into_owned(),
                trim: None,
                crop: None,
                tracks: args(&clip, "x").tracks,
                presets: vec![
                    Preset::FullQuality { keep_tracks: true },
                    Preset::TargetSize { bytes: 10_000_000 },
                    Preset::TargetSize { bytes: 1_000 },
                ],
            },
        )
        .unwrap();
    assert_eq!(rows.len(), 3);
    let full = rows[0].plan.as_ref().unwrap();
    assert!(full.file_copy);
    assert_eq!(
        full.estimated_bytes, bytes,
        "a copied file shows its own size"
    );
    assert!(rows[1].ok);
    let small = rows[1].plan.as_ref().unwrap();
    assert!(small.video.copy, "a tiny clip fits 10 MB as it is");
    assert_eq!(small.audio.tracks, 1);
    assert!(!rows[2].ok);
    assert_eq!(rows[2].code.as_deref(), Some("too_long"));
    assert!(
        rows[2]
            .message
            .as_deref()
            .unwrap()
            .starts_with("Too long for this size.")
    );

    // The wire shape: no `passes`; failed rows have no plan.
    let v = serde_json::to_value(&rows).unwrap();
    assert_eq!(v[0]["ok"], true);
    assert!(v[0]["plan"].get("passes").is_none());
    assert!(v[0]["plan"]["video"]["width"].is_number());
    assert_eq!(
        v[2],
        serde_json::json!({ "ok": false, "code": "too_long", "message": rows[2].message })
    );

    // A file that is not a clip fails as a whole.
    let e = ex
        .plans(
            &fake_caps(),
            PlansArgs {
                input: r"C:\does\not\exist.mp4".into(),
                trim: Some(TrimRange {
                    in_s: 0.5,
                    out_s: 1.5,
                }),
                crop: None,
                tracks: Vec::new(),
                presets: vec![Preset::FullQuality { keep_tracks: true }],
            },
        )
        .unwrap_err();
    assert_eq!(e.code, code::NOT_FOUND);
}

#[test]
fn wire_shapes() {
    let done = FinishedEvent::Done {
        job: 3,
        ok: true,
        output: r"C:\x\a (2).mp4".into(),
        bytes: 19_200_000,
        attempts: 1,
        copied: false,
        copy_error: Some("The clipboard is in use by another program.".into()),
    };
    assert_eq!(
        serde_json::to_value(&done).unwrap(),
        serde_json::json!({ "job": 3, "ok": true, "output": r"C:\x\a (2).mp4", "bytes": 19_200_000,
                            "attempts": 1, "copied": false,
                            "copy_error": "The clipboard is in use by another program." })
    );
    let failed = FinishedEvent::failed(4, &ExportError::Canceled);
    assert_eq!(
        serde_json::to_value(&failed).unwrap(),
        serde_json::json!({ "job": 4, "ok": false, "code": "canceled",
                            "message": "Export canceled.", "details": null })
    );
    let p = ProgressEvent {
        job: 4,
        stage: Stage::Retrying {
            attempt: 1,
            over_percent: 3.0,
        },
        fraction: 0.5,
    };
    assert_eq!(
        serde_json::to_value(&p).unwrap(),
        serde_json::json!({ "job": 4, "stage": { "kind": "retrying", "attempt": 1,
                            "over_percent": 3.0 }, "fraction": 0.5 })
    );
    let a: StartArgs = serde_json::from_value(serde_json::json!({
        "input": r"C:\c.mp4", "trim": null, "tracks": [{ "index": 0, "gain_db": 3.5, "muted": false }],
        "preset": { "kind": "full_quality", "keep_tracks": false }, "file_stem": "c export",
        "dir": null, "copy_to_clipboard": true
    }))
    .unwrap();
    assert_eq!(a.preset, Preset::FullQuality { keep_tracks: false });
    let _: PlanRow = PlanRow {
        ok: true,
        plan: None,
        code: None,
        message: None,
    };
}

// ---------------------------------------------------------------------------------------------
// Progress

#[test]
fn throttle_keeps_stage_changes() {
    let t0 = Instant::now();
    let ms = |n: u64| t0 + Duration::from_millis(n);
    let p = |stage: Stage, fraction: f32| Progress { stage, fraction };
    let enc1 = Stage::Encoding { pass: 1, passes: 2 };
    let enc2 = Stage::Encoding { pass: 2, passes: 2 };
    let mut th = Throttle::new(Duration::from_millis(100));
    let mut out = Vec::new();
    let mut feed = |pr: Progress, at: Instant| {
        if let Some(x) = th.pass(pr, at) {
            out.push(x);
        }
    };
    feed(p(Stage::Mixing, 0.0), ms(0));
    feed(p(Stage::Mixing, 0.2), ms(30)); // dropped: too soon
    feed(p(Stage::Mixing, 0.3), ms(60)); // dropped
    feed(p(enc1, 0.0), ms(70)); // a new stage always passes
    feed(p(enc1, 0.1), ms(80)); // dropped
    feed(p(enc1, 0.3), ms(171)); // 101 ms later
    feed(p(enc1, 0.2), ms(300)); // backwards: held at 0.3
    feed(p(enc2, 1.7), ms(301)); // clamped
    feed(p(Stage::Finishing, f32::NAN), ms(302));
    let got: Vec<(Stage, f32)> = out.iter().map(|x| (x.stage, x.fraction)).collect();
    assert_eq!(
        got,
        vec![
            (Stage::Mixing, 0.0),
            (enc1, 0.0),
            (enc1, 0.3),
            (enc1, 0.3),
            (enc2, 1.0),
            (Stage::Finishing, 0.0),
        ]
    );
    // At most ten a second within a stage.
    let mut th = Throttle::new(Duration::from_millis(100));
    let n = (0..1000)
        .filter(|i| {
            th.pass(p(Stage::Copying, *i as f32 / 1000.0), ms(*i))
                .is_some()
        })
        .count();
    assert_eq!(n, 10);
}

#[cfg(test)]
mod batch;
#[cfg(test)]
mod hw;
#[cfg(test)]
mod jobs;
