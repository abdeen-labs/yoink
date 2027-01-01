// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

//! Batch export tests: the order and names of the files, items that fail, cancel, the shared job
//! slot, the clipboard, exactly one finished event, the checks at start and the wire shapes.
//! Stand-ins for FFmpeg and the clipboard (see the parent module).

use std::sync::atomic::AtomicUsize;
use std::time::SystemTime;

use super::*;
use crate::export::{BatchArgs, BatchItem, BatchResult, BatchStarted, shared};

/// A second library clip, in another game's folder.
fn second_clip(t: &TempDir) -> PathBuf {
    let clip = t
        .path()
        .join("clips")
        .join("Desktop")
        .join("Desktop 2026-12-17 21-05-10.mp4");
    write_clip(&clip, &meta("export-test-2", &STD_TRACKS), [false; 3]);
    clip
}

fn item(clip: &Path, stem: &str) -> BatchItem {
    let a = args(clip, stem);
    BatchItem {
        input: a.input,
        trim: a.trim,
        crop: a.crop,
        tracks: a.tracks,
        file_stem: a.file_stem,
    }
}

fn batch(items: Vec<BatchItem>) -> BatchArgs {
    BatchArgs {
        items,
        preset: Preset::TargetSize { bytes: 20_000_000 },
        dir: None,
        copy_to_clipboard: false,
        share: false,
    }
}

/// A stand-in run that records each request, fails like FFmpeg for `fail_input` and writes a
/// file of `bytes` for everything else.
fn recording_runner(
    seen: Arc<Mutex<Vec<ExportRequest>>>,
    bytes: usize,
    fail_input: Option<PathBuf>,
) -> Runner {
    let write = writing_runner(bytes);
    let fail = failing_runner();
    Arc::new(move |info, req, caps, on_progress, cancel| {
        seen.lock().unwrap().push(req.clone());
        if fail_input.as_deref() == Some(req.input.as_path()) {
            fail(info, req, caps, on_progress, cancel)
        } else {
            write(info, req, caps, on_progress, cancel)
        }
    })
}

/// A copier that records every call.
fn recording_copier(calls: Arc<Mutex<Vec<Vec<PathBuf>>>>) -> Copier {
    Box::new(move |paths| {
        calls.lock().unwrap().push(paths.to_vec());
        Ok(())
    })
}

/// The one batch finished event: waits for it, then checks that no second one follows and that
/// no single-export event was sent.
fn one_batch_event(events: &Collect) -> BatchFinishedEvent {
    let fin = events.wait_batch_finished(1, WAIT);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(
        events.batch_finished.lock().unwrap().len(),
        1,
        "exactly one batch finished event"
    );
    assert!(events.finished.lock().unwrap().is_empty());
    assert!(events.progress.lock().unwrap().is_empty());
    fin[0].clone()
}

fn saved(r: &BatchResult) -> (usize, PathBuf, u64) {
    match r {
        BatchResult::Saved {
            item,
            ok: true,
            output,
            bytes,
        } => (*item, PathBuf::from(output), *bytes),
        other => panic!("{other:?}"),
    }
}

fn failed_code(r: &BatchResult) -> (usize, String) {
    match r {
        BatchResult::Failed {
            item,
            ok: false,
            code,
            ..
        } => (*item, code.clone()),
        other => panic!("{other:?}"),
    }
}

#[test]
fn batch_exports_in_order_with_numbered_names() {
    let (t, ex, clip_a) = setup("batch-order");
    let clip_b = second_clip(&t);
    let dir = t.path().join("clips").join("Exports");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("b.mp4"), b"older").unwrap();
    let seen: Arc<Mutex<Vec<ExportRequest>>> = Arc::default();
    let copies: Arc<Mutex<Vec<Vec<PathBuf>>>> = Arc::default();
    let events = Arc::new(Collect::default());
    let mut a = batch(vec![
        item(&clip_a, "a"),
        item(&clip_b, "b"),
        item(&clip_a, "a"),
    ]);
    a.items[1].trim = Some(TrimRange {
        in_s: 0.5,
        out_s: 1.5,
    });
    a.items[2].tracks[1].muted = true;
    a.copy_to_clipboard = true;
    let started: BatchStarted = ex
        .start_batch(
            fake_caps(),
            a,
            recording_runner(Arc::clone(&seen), 300, None),
            Some(recording_copier(Arc::clone(&copies))),
            events.clone(),
        )
        .unwrap();
    assert_eq!(started.items, 3);
    let fin = one_batch_event(&events);
    assert_eq!(fin.job, started.job);
    assert!(!fin.canceled);
    let results: Vec<(usize, PathBuf, u64)> = fin.results.iter().map(saved).collect();
    let outputs = vec![
        dir.join("a.mp4"),
        dir.join("b (2).mp4"),
        dir.join("a (2).mp4"),
    ];
    assert_eq!(
        results,
        vec![
            (0, outputs[0].clone(), 300),
            (1, outputs[1].clone(), 300),
            (2, outputs[2].clone(), 300),
        ]
    );
    assert_eq!(
        files_in(&dir),
        vec!["a (2).mp4", "a.mp4", "b (2).mp4", "b.mp4"]
    );
    assert_eq!(std::fs::read(dir.join("b.mp4")).unwrap(), b"older");
    // All saved files go to the clipboard together, once.
    assert!(fin.copied);
    assert!(fin.copy_error.is_none());
    assert_eq!(*copies.lock().unwrap(), vec![outputs]);
    assert_eq!(ex.running(), None);

    // Each item ran with its own working name, input, trim and mix, and the shared preset.
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 3);
    for (n, (req, stem)) in seen.iter().zip(["a", "b", "a"]).enumerate() {
        assert_eq!(
            req.output,
            dir.join(format!("{stem}.yoink-{}-{n}.mp4", started.job))
        );
        assert_eq!(req.preset, Preset::TargetSize { bytes: 20_000_000 });
    }
    assert_eq!(seen[0].input, clip_a);
    assert_eq!(seen[1].input, clip_b);
    assert_eq!(seen[1].trim.unwrap().in_s, 0.5);
    assert!(seen[2].tracks[1].muted);
    assert!(!seen[0].tracks[1].muted);

    // Progress: every item's, in order, each starting with its first stage.
    let progress = events.batch_progress.lock().unwrap().clone();
    assert!(
        progress
            .iter()
            .all(|p| p.job == started.job && p.items == 3)
    );
    assert!(progress.windows(2).all(|w| w[0].item <= w[1].item));
    for n in 0..3 {
        let first = progress.iter().find(|p| p.item == n).unwrap();
        assert_eq!((first.stage, first.fraction), (Stage::Mixing, 0.0));
        assert!(
            progress
                .iter()
                .any(|p| p.item == n && p.stage == Stage::Finishing)
        );
    }
}

#[test]
fn a_failing_item_does_not_stop_the_others() {
    let (t, ex, clip_a) = setup("batch-fail");
    let clip_b = second_clip(&t);
    let dir = t.path().join("clips").join("Exports");
    let copies: Arc<Mutex<Vec<Vec<PathBuf>>>> = Arc::default();
    let events = Arc::new(Collect::default());
    let mut a = batch(vec![
        item(&t.path().join("clips").join("missing.mp4"), "missing"),
        item(&clip_a, "first"),
        item(&clip_a, " .. "),
        item(&clip_b, "broken"),
        item(&clip_a, "last"),
    ]);
    a.copy_to_clipboard = true;
    ex.start_batch(
        fake_caps(),
        a,
        recording_runner(Arc::default(), 50, Some(clip_b.clone())),
        Some(recording_copier(Arc::clone(&copies))),
        events.clone(),
    )
    .unwrap();
    let fin = one_batch_event(&events);
    assert!(!fin.canceled);
    assert_eq!(fin.results.len(), 5);
    assert_eq!(failed_code(&fin.results[0]), (0, code::NOT_FOUND.into()));
    assert_eq!(saved(&fin.results[1]).1, dir.join("first.mp4"));
    assert_eq!(failed_code(&fin.results[2]), (2, code::INVALID_NAME.into()));
    assert_eq!(failed_code(&fin.results[3]), (3, "ffmpeg_failed".into()));
    assert_eq!(saved(&fin.results[4]).1, dir.join("last.mp4"));
    // A failed item carries FFmpeg's output like the single export's finished event.
    assert_eq!(
        serde_json::to_value(&fin.results[3]).unwrap(),
        serde_json::json!({ "item": 3, "ok": false, "code": "ffmpeg_failed",
                            "message": "FFmpeg failed with exit code 1.",
                            "details": "line 1\nError while opening encoder" })
    );
    assert_eq!(
        *copies.lock().unwrap(),
        vec![vec![dir.join("first.mp4"), dir.join("last.mp4")]]
    );
    assert!(fin.copied);
    assert_eq!(files_in(&dir), vec!["first.mp4", "last.mp4"]);
    assert_eq!(ex.running(), None);

    // A preset none of the clips fits: every item fails with the plan's code, nothing is run
    // and nothing is copied.
    let events = Arc::new(Collect::default());
    let ran: Arc<Mutex<Vec<ExportRequest>>> = Arc::default();
    let copies: Arc<Mutex<Vec<Vec<PathBuf>>>> = Arc::default();
    let mut a = batch(vec![item(&clip_a, "x"), item(&clip_b, "y")]);
    a.preset = Preset::TargetSize { bytes: 1_000 };
    a.copy_to_clipboard = true;
    ex.start_batch(
        fake_caps(),
        a,
        recording_runner(Arc::clone(&ran), 1, None),
        Some(recording_copier(Arc::clone(&copies))),
        events.clone(),
    )
    .unwrap();
    let fin = one_batch_event(&events);
    let codes: Vec<(usize, String)> = fin.results.iter().map(failed_code).collect();
    assert_eq!(codes, vec![(0, "too_long".into()), (1, "too_long".into())]);
    assert!(ran.lock().unwrap().is_empty());
    assert!(copies.lock().unwrap().is_empty());
    assert!(!fin.copied);
    assert!(fin.copy_error.is_none());

    // A clipboard failure is reported; the files stay saved.
    let events = Arc::new(Collect::default());
    let mut a = batch(vec![item(&clip_a, "clip")]);
    a.copy_to_clipboard = true;
    let failing: Copier = Box::new(|_| Err("The clipboard is in use by another program.".into()));
    ex.start_batch(
        fake_caps(),
        a,
        writing_runner(5),
        Some(failing),
        events.clone(),
    )
    .unwrap();
    let fin = one_batch_event(&events);
    assert_eq!(saved(&fin.results[0]).1, dir.join("clip.mp4"));
    assert!(!fin.copied);
    assert!(fin.copy_error.as_deref().unwrap().contains("clipboard"));

    // Without the clipboard choice the copier is not called.
    let events = Arc::new(Collect::default());
    let copies: Arc<Mutex<Vec<Vec<PathBuf>>>> = Arc::default();
    ex.start_batch(
        fake_caps(),
        batch(vec![item(&clip_a, "plain")]),
        writing_runner(5),
        Some(recording_copier(Arc::clone(&copies))),
        events.clone(),
    )
    .unwrap();
    let fin = one_batch_event(&events);
    assert!(!fin.copied && fin.copy_error.is_none());
    assert!(copies.lock().unwrap().is_empty());
}

#[test]
fn cancel_stops_the_batch_after_the_running_item() {
    let (t, ex, clip) = setup("batch-cancel");
    let dir = t.path().join("clips").join("Exports");
    let calls = Arc::new(AtomicUsize::new(0));
    let entered = Arc::new(AtomicBool::new(false));
    let write = writing_runner(10);
    let wait = waiting_runner(Arc::clone(&entered));
    let counted = Arc::clone(&calls);
    let runner: Runner = Arc::new(move |info, req, caps, on_progress, cancel| {
        if counted.fetch_add(1, Ordering::SeqCst) == 0 {
            write(info, req, caps, on_progress, cancel)
        } else {
            wait(info, req, caps, on_progress, cancel)
        }
    });
    let copies: Arc<Mutex<Vec<Vec<PathBuf>>>> = Arc::default();
    let events = Arc::new(Collect::default());
    let mut a = batch(vec![
        item(&clip, "one"),
        item(&clip, "two"),
        item(&clip, "three"),
    ]);
    a.copy_to_clipboard = true;
    let s = ex
        .start_batch(
            fake_caps(),
            a,
            runner,
            Some(recording_copier(Arc::clone(&copies))),
            events.clone(),
        )
        .unwrap();
    assert!(wait_until(WAIT, || entered.load(Ordering::SeqCst)));
    assert_eq!(ex.running(), Some(s.job));
    // A cancel for another job does nothing.
    ex.cancel(s.job + 100);
    std::thread::sleep(Duration::from_millis(30));
    assert!(events.batch_finished.lock().unwrap().is_empty());
    ex.cancel(s.job);
    let fin = one_batch_event(&events);
    assert!(fin.canceled);
    assert_eq!(fin.results.len(), 1, "{:?}", fin.results);
    assert_eq!(saved(&fin.results[0]).1, dir.join("one.mp4"));
    assert!(!fin.copied && fin.copy_error.is_none());
    assert!(copies.lock().unwrap().is_empty());
    assert_eq!(calls.load(Ordering::SeqCst), 2, "the third item never ran");
    assert_eq!(files_in(&dir), vec!["one.mp4"]);
    assert_eq!(ex.running(), None);
    assert_eq!(
        serde_json::to_value(&fin).unwrap()["results"],
        serde_json::json!([{ "item": 0, "ok": true,
                             "output": dir.join("one.mp4").to_string_lossy(), "bytes": 10 }])
    );
}

#[test]
fn batch_and_single_export_share_the_slot() {
    let (t, ex, clip) = setup("batch-slot");
    let events = Arc::new(Collect::default());

    // A single export runs: a batch is refused.
    let entered = Arc::new(AtomicBool::new(false));
    let single = ex
        .start(
            fake_caps(),
            args(&clip, "single"),
            waiting_runner(Arc::clone(&entered)),
            None,
            events.clone(),
        )
        .unwrap();
    assert!(wait_until(WAIT, || entered.load(Ordering::SeqCst)));
    let e = ex
        .start_batch(
            fake_caps(),
            batch(vec![item(&clip, "b")]),
            writing_runner(1),
            None,
            events.clone(),
        )
        .unwrap_err();
    assert_eq!(e.code, code::BUSY);
    assert_eq!(e.message, "An export is already running.");
    assert_eq!(ex.running(), Some(single.job));
    ex.cancel(single.job);
    assert_eq!(events.wait_finished(1, WAIT).len(), 1);
    assert!(events.batch_finished.lock().unwrap().is_empty());

    // A batch runs: a single export and a second batch are refused, and the running job is the
    // batch, also while it moves from one clip to the next.
    let entered = Arc::new(AtomicBool::new(false));
    let s = ex
        .start_batch(
            fake_caps(),
            batch(vec![item(&clip, "x"), item(&clip, "y")]),
            waiting_runner(Arc::clone(&entered)),
            None,
            events.clone(),
        )
        .unwrap();
    assert!(s.job > single.job, "job ids share one counter");
    assert!(wait_until(WAIT, || entered.load(Ordering::SeqCst)));
    assert_eq!(ex.running(), Some(s.job));
    let e = ex
        .start(
            fake_caps(),
            args(&clip, "single"),
            writing_runner(1),
            None,
            events.clone(),
        )
        .unwrap_err();
    assert_eq!(e.code, code::BUSY);
    let e = ex
        .start_batch(
            fake_caps(),
            batch(vec![item(&clip, "z")]),
            writing_runner(1),
            None,
            events.clone(),
        )
        .unwrap_err();
    assert_eq!(e.code, code::BUSY);

    // Closing the window cancels the batch and waits for it.
    let t0 = Instant::now();
    assert!(ex.shutdown(Duration::from_secs(3)));
    assert!(t0.elapsed() < Duration::from_secs(3));
    let fin = events.wait_batch_finished(1, WAIT);
    assert_eq!(fin.len(), 1);
    assert_eq!(fin[0].job, s.job);
    assert!(fin[0].canceled);
    assert!(fin[0].results.is_empty());
    assert!(files_in(&t.path().join("clips").join("Exports")).is_empty());

    // The slot is free again for either kind.
    ex.start(
        fake_caps(),
        args(&clip, "after"),
        writing_runner(1),
        None,
        events.clone(),
    )
    .unwrap();
    assert_eq!(events.wait_finished(2, WAIT).len(), 2);
    assert!(wait_until(WAIT, || ex.running().is_none()));
    ex.start_batch(
        fake_caps(),
        batch(vec![item(&clip, "after batch")]),
        writing_runner(1),
        None,
        events.clone(),
    )
    .unwrap();
    assert_eq!(events.wait_batch_finished(2, WAIT).len(), 2);
}

#[test]
fn a_batch_that_panics_sends_one_event() {
    let (_t, ex, clip) = setup("batch-panic");
    let calls = Arc::new(AtomicUsize::new(0));
    let write = writing_runner(10);
    let counted = Arc::clone(&calls);
    let runner: Runner = Arc::new(move |info, req, caps, on_progress, cancel| {
        if counted.fetch_add(1, Ordering::SeqCst) == 0 {
            write(info, req, caps, on_progress, cancel)
        } else {
            panic!("test panic in a batch export runner")
        }
    });
    let copies: Arc<Mutex<Vec<Vec<PathBuf>>>> = Arc::default();
    let events = Arc::new(Collect::default());
    let mut a = batch(vec![
        item(&clip, "one"),
        item(&clip, "two"),
        item(&clip, "three"),
    ]);
    a.copy_to_clipboard = true;
    ex.start_batch(
        fake_caps(),
        a,
        runner,
        Some(recording_copier(Arc::clone(&copies))),
        events.clone(),
    )
    .unwrap();
    let fin = one_batch_event(&events);
    assert!(!fin.canceled);
    assert_eq!(fin.results.len(), 2);
    assert_eq!(saved(&fin.results[0]).0, 0);
    assert_eq!(failed_code(&fin.results[1]), (1, code::INTERNAL.into()));
    assert!(!fin.copied && fin.copy_error.is_none());
    assert!(copies.lock().unwrap().is_empty());
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert!(wait_until(WAIT, || ex.running().is_none()));
}

#[test]
fn batch_start_checks() {
    let (t, ex, clip) = setup("batch-start");
    let events = Arc::new(Collect::default());
    let start =
        |a: BatchArgs| ex.start_batch(fake_caps(), a, writing_runner(1), None, events.clone());

    let e = start(batch(Vec::new())).unwrap_err();
    assert_eq!(e.code, code::INVALID_PATH);
    assert_eq!(e.message, "No clips to export.");

    // The folder rule, before anything is written.
    let mut a = batch(vec![item(&clip, "x")]);
    a.dir = Some(t.path().join("nope").to_string_lossy().into_owned());
    assert_eq!(start(a).unwrap_err().code, code::DIR_NOT_ALLOWED);
    assert!(!t.path().join("nope").exists());

    // An allowed folder that cannot be created.
    let file = t.path().join("a file");
    std::fs::write(&file, b"x").unwrap();
    let below = file.join("sub");
    ex.allow_dir(&below);
    let mut a = batch(vec![item(&clip, "x")]);
    a.dir = Some(below.to_string_lossy().into_owned());
    assert_eq!(start(a).unwrap_err().code, code::IO);

    // A folder the dialog returned is allowed and created.
    let picked = t.path().join("picked");
    ex.allow_dir(&picked);
    let mut a = batch(vec![item(&clip, "x")]);
    a.dir = Some(picked.to_string_lossy().into_owned());
    start(a).unwrap();
    let fin = events.wait_batch_finished(1, WAIT);
    assert_eq!(saved(&fin[0].results[0]).1, picked.join("x.mp4"));

    // Refused starts sent nothing and left the slot free.
    assert_eq!(fin.len(), 1);
    assert!(wait_until(WAIT, || ex.running().is_none()));
}

/// Copies for sharing (D-61): into the cache, never the export folder, and always onto the
/// clipboard; copies older than a day go away, newer ones and other files stay.
#[test]
fn shared_copies_go_to_the_cache_and_the_clipboard() {
    let (t, ex, clip) = setup("batch-share");
    let dir = t.paths().shared_dir();
    std::fs::create_dir_all(dir.join("folder.mp4")).unwrap();
    let day = Duration::from_secs(24 * 60 * 60);
    let now = SystemTime::now();
    let put = |name: &str, age: Duration| {
        std::fs::write(dir.join(name), b"x").unwrap();
        let f = std::fs::File::options()
            .write(true)
            .open(dir.join(name))
            .unwrap();
        f.set_modified(now - age).unwrap();
    };
    put("old.mp4", day + Duration::from_secs(60));
    put("left.yoink-3-0.part.mp4", 3 * day);
    put("clip.mp4", day / 2);
    put("notes.txt", 3 * day);

    // A run whose file carries the clip's own old time, like a plain file copy.
    let write = writing_runner(300);
    let runner: Runner = Arc::new(move |info, req, caps, on_progress, cancel| {
        let r = write(info, req, caps, on_progress, cancel)?;
        let f = std::fs::File::options().write(true).open(&r.output)?;
        f.set_modified(now - 5 * day)?;
        Ok(r)
    });
    let copies: Arc<Mutex<Vec<Vec<PathBuf>>>> = Arc::default();
    let events = Arc::new(Collect::default());
    let mut a = batch(vec![item(&clip, "clip")]);
    a.share = true;
    // Neither counts for a share: a folder that is not allowed, and no clipboard.
    a.dir = Some(t.path().join("nope").to_string_lossy().into_owned());
    ex.start_batch(
        fake_caps(),
        a,
        runner,
        Some(recording_copier(Arc::clone(&copies))),
        events.clone(),
    )
    .unwrap();
    let fin = one_batch_event(&events);
    let output = dir.join("clip (2).mp4");
    assert_eq!(saved(&fin.results[0]), (0, output.clone(), 300));
    assert!(fin.copied);
    assert_eq!(*copies.lock().unwrap(), vec![vec![output.clone()]]);
    assert!(!ex.settings_dir().exists());
    assert!(!t.path().join("nope").exists());
    assert_eq!(
        files_in(&dir),
        vec!["clip (2).mp4", "clip.mp4", "folder.mp4", "notes.txt"]
    );

    // Kept for a day from when it was made, not from the clip's time.
    assert_eq!(shared::prune(&dir, SystemTime::now()), 0);
    assert_eq!(shared::prune(&dir, now + day * 2), 2);
    assert_eq!(files_in(&dir), vec!["folder.mp4", "notes.txt"]);
    assert_eq!(shared::prune(&dir.join("missing"), now), 0);
}

#[test]
fn batch_wire_shapes() {
    let a: BatchArgs = serde_json::from_value(serde_json::json!({
        "items": [
            { "input": r"C:\a.mp4", "trim": { "in_s": 0.5, "out_s": 1.5 },
              "tracks": [{ "index": 0, "gain_db": 3.5, "muted": true }], "file_stem": "a export" },
            { "input": r"C:\b.mp4", "trim": null, "tracks": [], "file_stem": "b" }
        ],
        "preset": { "kind": "target_size", "bytes": 10_000_000 },
        "dir": null,
        "copy_to_clipboard": true
    }))
    .unwrap();
    assert_eq!(a.items.len(), 2);
    assert_eq!(a.items[0].input, r"C:\a.mp4");
    assert_eq!(a.items[0].trim.unwrap().out_s, 1.5);
    assert!(a.items[0].tracks[0].muted);
    assert_eq!(a.items[0].file_stem, "a export");
    assert!(a.items[1].trim.is_none());
    assert_eq!(a.preset, Preset::TargetSize { bytes: 10_000_000 });
    assert!(a.dir.is_none());
    assert!(a.copy_to_clipboard);
    assert!(!a.share, "left out: an export");

    assert_eq!(
        serde_json::to_value(BatchStarted { job: 7, items: 2 }).unwrap(),
        serde_json::json!({ "job": 7, "items": 2 })
    );
    let p = BatchProgressEvent {
        job: 7,
        item: 1,
        items: 2,
        stage: Stage::Encoding { pass: 1, passes: 2 },
        fraction: 0.5,
    };
    assert_eq!(
        serde_json::to_value(&p).unwrap(),
        serde_json::json!({ "job": 7, "item": 1, "items": 2,
                            "stage": { "kind": "encoding", "pass": 1, "passes": 2 },
                            "fraction": 0.5 })
    );
    let fin = BatchFinishedEvent {
        job: 7,
        canceled: false,
        results: vec![
            BatchResult::Saved {
                item: 0,
                ok: true,
                output: r"C:\x\a export.mp4".into(),
                bytes: 9_600_000,
            },
            BatchResult::Failed {
                item: 1,
                ok: false,
                code: "not_found".into(),
                message: r"C:\b.mp4 does not exist.".into(),
                details: None,
            },
        ],
        copied: true,
        copy_error: None,
    };
    assert_eq!(fin.results[1].item(), 1);
    assert_eq!(
        serde_json::to_value(&fin).unwrap(),
        serde_json::json!({
            "job": 7, "canceled": false,
            "results": [
                { "item": 0, "ok": true, "output": r"C:\x\a export.mp4", "bytes": 9_600_000 },
                { "item": 1, "ok": false, "code": "not_found",
                  "message": r"C:\b.mp4 does not exist.", "details": null }
            ],
            "copied": true, "copy_error": null
        })
    );
}
