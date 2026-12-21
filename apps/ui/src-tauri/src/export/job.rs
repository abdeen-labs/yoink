// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

//! One export job on its own thread: the run with throttled progress, moving the result to a
//! free name, the clipboard, and exactly one finished event (also if the job panics).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use yoink_export::{ExportRequest, FfmpegCaps, Progress, Stage};
use yoink_mp4::ClipInfo;

use super::{
    Copier, ExportEvents, FinishedEvent, PROGRESS_INTERVAL, ProgressEvent, Runner, Slot,
    numbered_name,
};
use crate::library::{code, shell};

/// Lets through at most one progress report per `interval`; a change of stage always passes.
/// Within a stage the fraction never goes backwards, and it stays within 0..=1.
pub struct Throttle {
    interval: Duration,
    last: Option<(Instant, Stage, f32)>,
}

impl Throttle {
    pub fn new(interval: Duration) -> Throttle {
        Throttle {
            interval,
            last: None,
        }
    }

    /// The report to send for `p` at `now`, or `None` to drop it.
    pub fn pass(&mut self, p: Progress, now: Instant) -> Option<Progress> {
        let mut fraction = if p.fraction.is_finite() {
            p.fraction.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if let Some((at, stage, last)) = self.last
            && stage == p.stage
        {
            if now.saturating_duration_since(at) < self.interval {
                return None;
            }
            fraction = fraction.max(last);
        }
        self.last = Some((now, p.stage, fraction));
        Some(Progress {
            stage: p.stage,
            fraction,
        })
    }
}

/// Sends the finished event and empties the slot exactly once: by `finish`, or on drop (a
/// panic) with an `internal` error.
struct Finish {
    job: u64,
    events: Arc<dyn ExportEvents>,
    slot: Arc<Slot>,
    done: bool,
}

impl Finish {
    fn finish(mut self, event: FinishedEvent) {
        self.done = true;
        // The slot is free before the page hears of the end, so it can start again at once.
        self.slot.clear(self.job);
        self.events.finished(&event);
    }
}

impl Drop for Finish {
    fn drop(&mut self) {
        if !self.done {
            log::error!("export {}: the job ended without a result", self.job);
            self.slot.clear(self.job);
            self.events.finished(&FinishedEvent::failed_with(
                self.job,
                code::INTERNAL,
                "The export stopped unexpectedly.".into(),
            ));
        }
    }
}

/// Everything a job needs; `run` consumes it on the job's thread.
pub(crate) struct Job {
    pub id: u64,
    pub info: ClipInfo,
    /// `output` is the job's own working name.
    pub request: ExportRequest,
    pub caps: FfmpegCaps,
    pub dir: PathBuf,
    pub stem: String,
    pub runner: Runner,
    /// Set when the file goes to the clipboard after a successful export.
    pub copier: Option<Copier>,
    pub events: Arc<dyn ExportEvents>,
    pub cancel: Arc<AtomicBool>,
    pub slot: Arc<Slot>,
}

impl Job {
    pub fn run(self) {
        let finish = Finish {
            job: self.id,
            events: Arc::clone(&self.events),
            slot: Arc::clone(&self.slot),
            done: false,
        };
        let id = self.id;
        let started = Instant::now();
        let mut throttle = Throttle::new(PROGRESS_INTERVAL);
        let events = Arc::clone(&self.events);
        let mut on_progress = |p: Progress| {
            if let Some(p) = throttle.pass(p, Instant::now()) {
                events.progress(&ProgressEvent {
                    job: id,
                    stage: p.stage,
                    fraction: p.fraction,
                });
            }
        };
        let result = (self.runner)(
            &self.info,
            &self.request,
            &self.caps,
            &mut on_progress,
            &self.cancel,
        );
        let event = match result {
            Ok(r) => match place_or_remove(&r.output, &self.dir, &self.stem) {
                Ok(output) => {
                    let (copied, copy_error) =
                        copy_files(self.copier, std::slice::from_ref(&output), id);
                    log::info!(
                        "export {id}: {} ({} bytes, {} attempts, {:.1} s)",
                        output.display(),
                        r.bytes,
                        r.attempts,
                        started.elapsed().as_secs_f64()
                    );
                    FinishedEvent::Done {
                        job: id,
                        ok: true,
                        output: output.to_string_lossy().into_owned(),
                        bytes: r.bytes,
                        attempts: r.attempts,
                        copied,
                        copy_error,
                    }
                }
                Err(e) => {
                    log::warn!("export {id}: the file could not be named: {e}");
                    FinishedEvent::failed_with(id, code::IO, not_saved(&e))
                }
            },
            Err(e) => {
                if e.code() == "canceled" {
                    log::info!("export {id}: canceled");
                } else {
                    log::warn!("export {id}: {} ({e})", e.code());
                }
                FinishedEvent::failed(id, &e)
            }
        };
        finish.finish(event);
    }
}

/// Puts `files` on the clipboard together when a copier was given: `(copied, copy_error)`.
pub(crate) fn copy_files(
    copier: Option<Copier>,
    files: &[PathBuf],
    job: u64,
) -> (bool, Option<String>) {
    match copier {
        Some(copy) => match copy(files) {
            Ok(()) => (true, None),
            Err(e) => {
                log::warn!("export {job}: not copied to the clipboard: {e}");
                (false, Some(e))
            }
        },
        None => (false, None),
    }
}

/// `place`, and when that fails, removes `from`: an export never leaves behind a working
/// file it could not name.
pub(crate) fn place_or_remove(from: &Path, dir: &Path, stem: &str) -> std::io::Result<PathBuf> {
    place(from, dir, stem).inspect_err(|_| {
        let _ = std::fs::remove_file(from);
    })
}

/// The page's message when `place_or_remove` failed.
pub(crate) fn not_saved(e: &std::io::Error) -> String {
    format!("The exported file could not be saved: {e}")
}

/// Moves the finished file `from` to the first free `<stem>.mp4`, `<stem> (2).mp4`, ... in
/// `dir`, never replacing a file.
pub(crate) fn place(from: &Path, dir: &Path, stem: &str) -> std::io::Result<PathBuf> {
    for n in 1..=10_000 {
        let to = dir.join(numbered_name(stem, n));
        if std::fs::symlink_metadata(&to).is_ok() {
            continue;
        }
        match shell::move_no_replace(from, &to) {
            Ok(()) => return Ok(to),
            // ERROR_FILE_EXISTS, ERROR_ALREADY_EXISTS: taken in the meantime.
            Err(e) if matches!(e.raw_os_error(), Some(80 | 183)) => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("no free file name"))
}
