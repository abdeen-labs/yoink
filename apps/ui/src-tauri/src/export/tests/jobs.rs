// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Export job tests: the finished event, one job at a time, cancel, shutdown, the request a
//! job runs with. Stand-ins for FFmpeg and the clipboard (see the parent module).

use super::*;

#[test]
fn success_sends_one_finished_event() {
    let (t, ex, clip) = setup("ok");
    let events = Arc::new(Collect::default());
    let copied: Arc<Mutex<Vec<PathBuf>>> = Arc::default();
    let sink = Arc::clone(&copied);
    let copier: Copier = Box::new(move |p| {
        sink.lock().unwrap().push(p.to_path_buf());
        Ok(())
    });
    let mut a = args(&clip, "Clutch 20MB");
    a.copy_to_clipboard = true;
    let started = ex
        .start(
            fake_caps(),
            a,
            writing_runner(1234),
            Some(copier),
            events.clone(),
        )
        .unwrap();
    let dir = t.path().join("clips").join("Exports");
    assert_eq!(PathBuf::from(&started.output), dir.join("Clutch 20MB.mp4"));
    let fin = events.wait_finished(1, WAIT);
    std::thread::sleep(Duration::from_millis(50));
    let fin2 = events.finished.lock().unwrap().clone();
    assert_eq!(fin.len(), 1);
    assert_eq!(fin2.len(), 1, "exactly one finished event");
    match &fin[0] {
        FinishedEvent::Done {
            job,
            ok,
            output,
            bytes,
            copied: was_copied,
            copy_error,
            ..
        } => {
            assert_eq!(*job, started.job);
            assert!(*ok);
            assert_eq!(output, &started.output);
            assert_eq!(*bytes, 1234);
            assert!(*was_copied);
            assert!(copy_error.is_none());
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(*copied.lock().unwrap(), vec![dir.join("Clutch 20MB.mp4")]);
    assert_eq!(files_in(&dir), vec!["Clutch 20MB.mp4"]);
    assert_eq!(ex.running(), None);
    // Progress arrived, in order, every stage change included.
    let progress = events.progress.lock().unwrap().clone();
    let stages: Vec<Stage> = progress
        .iter()
        .map(|p| p.stage)
        .fold(Vec::new(), |mut v, s| {
            if v.last() != Some(&s) {
                v.push(s);
            }
            v
        });
    assert_eq!(
        stages,
        vec![
            Stage::Mixing,
            Stage::Encoding { pass: 1, passes: 2 },
            Stage::Encoding { pass: 2, passes: 2 },
            Stage::Finishing
        ]
    );
    assert!(progress.iter().all(|p| p.job == started.job));

    // The same name again: ` (2)`, nothing overwritten; a clipboard failure still counts as done.
    let mut a = args(&clip, "Clutch 20MB");
    a.copy_to_clipboard = true;
    let failing: Copier = Box::new(|_| Err("The clipboard is in use by another program.".into()));
    let s2 = ex
        .start(
            fake_caps(),
            a,
            writing_runner(99),
            Some(failing),
            events.clone(),
        )
        .unwrap();
    assert_eq!(PathBuf::from(&s2.output), dir.join("Clutch 20MB (2).mp4"));
    let fin = events.wait_finished(2, WAIT);
    match &fin[1] {
        FinishedEvent::Done {
            ok,
            output,
            copied,
            copy_error,
            ..
        } => {
            assert!(*ok);
            assert_eq!(PathBuf::from(output), dir.join("Clutch 20MB (2).mp4"));
            assert!(!*copied);
            assert!(copy_error.as_deref().unwrap().contains("clipboard"));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        std::fs::metadata(dir.join("Clutch 20MB.mp4"))
            .unwrap()
            .len(),
        1234
    );
    assert_eq!(
        files_in(&dir),
        vec!["Clutch 20MB (2).mp4", "Clutch 20MB.mp4"]
    );

    // Without the clipboard choice the copier is not called.
    let called = Arc::new(AtomicBool::new(false));
    let c = Arc::clone(&called);
    let copier: Copier = Box::new(move |_| {
        c.store(true, Ordering::SeqCst);
        Ok(())
    });
    ex.start(
        fake_caps(),
        args(&clip, "plain"),
        writing_runner(1),
        Some(copier),
        events.clone(),
    )
    .unwrap();
    let fin = events.wait_finished(3, WAIT);
    assert!(matches!(
        &fin[2],
        FinishedEvent::Done {
            copied: false,
            copy_error: None,
            ..
        }
    ));
    assert!(!called.load(Ordering::SeqCst));
}

#[test]
fn failure_sends_one_finished_event_with_details() {
    let (t, ex, clip) = setup("fail");
    let events = Arc::new(Collect::default());
    let s = ex
        .start(
            fake_caps(),
            args(&clip, "f"),
            failing_runner(),
            None,
            events.clone(),
        )
        .unwrap();
    let fin = events.wait_finished(1, WAIT);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(events.finished.lock().unwrap().len(), 1);
    assert_eq!(fin[0].job(), s.job);
    assert_eq!(
        serde_json::to_value(&fin[0]).unwrap(),
        serde_json::json!({ "job": s.job, "ok": false, "code": "ffmpeg_failed",
                            "message": "FFmpeg failed with exit code 1.",
                            "details": "line 1\nError while opening encoder" })
    );
    assert!(files_in(&t.path().join("clips").join("Exports")).is_empty());
    assert_eq!(ex.running(), None);

    // A job that panics still ends with one event and frees the slot.
    let panicking: Runner = Arc::new(|_, _, _, _, _| panic!("test panic in an export runner"));
    ex.start(
        fake_caps(),
        args(&clip, "p"),
        panicking,
        None,
        events.clone(),
    )
    .unwrap();
    let fin = events.wait_finished(2, WAIT);
    assert!(
        matches!(&fin[1], FinishedEvent::Failed { code, .. } if code == "internal"),
        "{:?}",
        fin[1]
    );
    assert!(wait_until(WAIT, || ex.running().is_none()));
}

#[test]
fn one_job_at_a_time_and_cancel() {
    let (t, ex, clip) = setup("busy");
    let events = Arc::new(Collect::default());
    let entered = Arc::new(AtomicBool::new(false));
    let s = ex
        .start(
            fake_caps(),
            args(&clip, "long"),
            waiting_runner(Arc::clone(&entered)),
            None,
            events.clone(),
        )
        .unwrap();
    assert!(wait_until(WAIT, || entered.load(Ordering::SeqCst)));
    assert_eq!(ex.running(), Some(s.job));
    let e = ex
        .start(
            fake_caps(),
            args(&clip, "second"),
            writing_runner(1),
            None,
            events.clone(),
        )
        .unwrap_err();
    assert_eq!(e.code, code::BUSY);
    // A cancel for another job does nothing.
    ex.cancel(s.job + 100);
    std::thread::sleep(Duration::from_millis(30));
    assert!(events.finished.lock().unwrap().is_empty());
    ex.cancel(s.job);
    let fin = events.wait_finished(1, WAIT);
    assert!(
        matches!(&fin[0], FinishedEvent::Failed { code, details: None, .. } if code == "cancelled")
    );
    let dir = t.path().join("clips").join("Exports");
    assert!(files_in(&dir).is_empty(), "{:?}", files_in(&dir));
    // The next export can start right away.
    ex.start(
        fake_caps(),
        args(&clip, "next"),
        writing_runner(5),
        None,
        events.clone(),
    )
    .unwrap();
    let fin = events.wait_finished(2, WAIT);
    assert!(matches!(&fin[1], FinishedEvent::Done { .. }));
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(events.finished.lock().unwrap().len(), 2);
}

#[test]
fn shutdown_cancels_and_waits() {
    let (t, ex, clip) = setup("shutdown");
    let events = Arc::new(Collect::default());
    let entered = Arc::new(AtomicBool::new(false));
    ex.start(
        fake_caps(),
        args(&clip, "closing"),
        waiting_runner(Arc::clone(&entered)),
        None,
        events.clone(),
    )
    .unwrap();
    assert!(wait_until(WAIT, || entered.load(Ordering::SeqCst)));
    let t0 = Instant::now();
    assert!(ex.shutdown(Duration::from_secs(3)));
    assert!(t0.elapsed() < Duration::from_secs(3));
    assert!(files_in(&t.path().join("clips").join("Exports")).is_empty());
    assert_eq!(events.wait_finished(1, WAIT).len(), 1);
    // Nothing running: returns at once.
    assert!(ex.shutdown(Duration::from_secs(3)));
}

#[test]
fn start_checks_its_input() {
    let (t, ex, clip) = setup("input");
    let events = Arc::new(Collect::default());
    let mut a = args(&clip, "x");
    a.input = t.path().join("missing.mp4").to_string_lossy().into_owned();
    assert_eq!(
        ex.start(fake_caps(), a, writing_runner(1), None, events.clone())
            .unwrap_err()
            .code,
        code::NOT_FOUND
    );
    let mut a = args(&clip, "x");
    a.file_stem = " .. ".into();
    assert_eq!(
        ex.start(fake_caps(), a, writing_runner(1), None, events.clone())
            .unwrap_err()
            .code,
        code::INVALID_NAME
    );
    // A preset that cannot work is refused at once.
    let mut a = args(&clip, "x");
    a.preset = Preset::TargetSize { bytes: 1_000 };
    assert_eq!(
        ex.start(fake_caps(), a, writing_runner(1), None, events.clone())
            .unwrap_err()
            .code,
        "too_long"
    );
    assert_eq!(ex.running(), None);
    assert!(events.finished.lock().unwrap().is_empty());
}

/// The request a job runs with: the job's own working name in the export folder, the page's
/// trim, mix and preset.
#[test]
fn job_request() {
    let (t, ex, clip) = setup("request");
    let seen: Arc<Mutex<Option<ExportRequest>>> = Arc::default();
    let s2 = Arc::clone(&seen);
    let inner = writing_runner(3);
    let runner: Runner = Arc::new(move |info, req, caps, p, c| {
        *s2.lock().unwrap() = Some(req.clone());
        inner(info, req, caps, p, c)
    });
    let events = Arc::new(Collect::default());
    let mut a = args(&clip, "named");
    a.trim = Some(TrimRange {
        in_s: 0.5,
        out_s: 1.5,
    });
    a.tracks[1].muted = true;
    a.preset = Preset::FullQuality { keep_tracks: true };
    let s = ex
        .start(fake_caps(), a, runner, None, events.clone())
        .unwrap();
    events.wait_finished(1, WAIT);
    let req = seen.lock().unwrap().clone().unwrap();
    let dir = t.path().join("clips").join("Exports");
    assert_eq!(req.output, dir.join(format!("named.yoink-{}.mp4", s.job)));
    assert_eq!(req.input, clip);
    assert_eq!(req.trim.unwrap().in_s, 0.5);
    assert!(req.tracks[1].muted);
    assert_eq!(files_in(&dir), vec!["named.mp4"]);
}
