// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

//! A batch export on its own thread: the clips one after another, with the same preset and into
//! the same folder, each checked when its turn comes and with throttled progress of its own. A
//! clip that cannot be exported is reported and the batch goes on with the next one; a cancel
//! stops the batch. The files saved go to the clipboard together at the end, and exactly one
//! finished event is sent (also if the batch panics).

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use yoink_export::{ExportRequest, FfmpegCaps, Preset, Progress};

use super::job::{Throttle, copy_files, not_saved, place_or_remove};
use super::{
    BatchFinishedEvent, BatchItem, BatchProgressEvent, BatchResult, Copier, ExportEvents,
    PROGRESS_INTERVAL, Runner, Slot, clip_info, numbered_name, sanitized_stem,
};
use crate::library::upkeep::mark_used;
use crate::library::{Library, code};

/// Sends the batch's finished event and empties the slot exactly once: by `finish`, or on drop
/// (a panic) with the results so far and an `internal` failure for the clip that was running.
struct BatchFinish {
    job: u64,
    events: Arc<dyn ExportEvents>,
    slot: Arc<Slot>,
    /// One per item tried so far, in item order.
    results: Vec<BatchResult>,
    /// The item being exported, if any.
    current: Option<usize>,
    done: bool,
}

impl BatchFinish {
    fn finish(mut self, canceled: bool, copied: bool, copy_error: Option<String>) {
        self.done = true;
        let event = BatchFinishedEvent {
            job: self.job,
            canceled,
            results: std::mem::take(&mut self.results),
            copied,
            copy_error,
        };
        // The slot is free before the page hears of the end, so it can start again at once.
        self.slot.clear(self.job);
        self.events.batch_finished(&event);
    }
}

impl Drop for BatchFinish {
    fn drop(&mut self) {
        if self.done {
            return;
        }
        log::error!("export {}: the batch ended without a result", self.job);
        let mut results = std::mem::take(&mut self.results);
        if let Some(item) = self.current {
            results.push(BatchResult::failed_with(
                item,
                code::INTERNAL,
                "The export stopped unexpectedly.".into(),
            ));
        }
        self.slot.clear(self.job);
        self.events.batch_finished(&BatchFinishedEvent {
            job: self.job,
            canceled: false,
            results,
            copied: false,
            copy_error: None,
        });
    }
}

/// How one item ended.
enum Outcome {
    /// Saved under this path, with this many bytes.
    Saved(PathBuf, u64),
    Failed(BatchResult),
    /// A cancel interrupted it; it is not listed in the results.
    Canceled,
}

/// Everything a batch needs; `run` consumes it on the job's thread.
pub(crate) struct Batch {
    pub id: u64,
    pub items: Vec<BatchItem>,
    pub preset: Preset,
    pub caps: FfmpegCaps,
    /// The export folder (checked and created at start).
    pub dir: PathBuf,
    /// For the checks `clip_open` makes, done for each clip when its turn comes.
    pub lib: Arc<Library>,
    pub runner: Runner,
    /// Set when the saved files go to the clipboard at the end.
    pub copier: Option<Copier>,
    /// The files are copies for sharing, kept for a day from now (`shared`).
    pub share: bool,
    pub events: Arc<dyn ExportEvents>,
    pub cancel: Arc<AtomicBool>,
    pub slot: Arc<Slot>,
}

impl Batch {
    pub fn run(mut self) {
        let mut finish = BatchFinish {
            job: self.id,
            events: Arc::clone(&self.events),
            slot: Arc::clone(&self.slot),
            results: Vec::new(),
            current: None,
            done: false,
        };
        let id = self.id;
        let started = Instant::now();
        let items = std::mem::take(&mut self.items);
        let count = items.len();
        let mut saved: Vec<PathBuf> = Vec::new();
        let mut canceled = false;
        for (n, item) in items.into_iter().enumerate() {
            if self.cancel.load(Ordering::Relaxed) {
                canceled = true;
                break;
            }
            finish.current = Some(n);
            match self.item(n, count, item) {
                Outcome::Saved(output, bytes) => {
                    finish.results.push(BatchResult::saved(n, &output, bytes));
                    saved.push(output);
                }
                Outcome::Failed(result) => finish.results.push(result),
                Outcome::Canceled => {
                    canceled = true;
                    break;
                }
            }
            finish.current = None;
        }
        finish.current = None;
        let (copied, copy_error) = if canceled || saved.is_empty() {
            (false, None)
        } else {
            copy_files(self.copier.take(), &saved, id)
        };
        log::info!(
            "export {id}: batch {} ({} of {count} saved, {:.1} s)",
            if canceled { "canceled" } else { "done" },
            saved.len(),
            started.elapsed().as_secs_f64()
        );
        finish.finish(canceled, copied, copy_error);
    }

    /// Item `n` of `count`: the checks, the plan, the run and the move to a free name.
    fn item(&self, n: usize, count: usize, item: BatchItem) -> Outcome {
        let id = self.id;
        let input = PathBuf::from(&item.input);
        let checked = clip_info(&self.lib, &input)
            .and_then(|info| Ok((info, sanitized_stem(&item.file_stem)?)));
        let (info, stem) = match checked {
            Ok(x) => x,
            Err(e) => {
                log::warn!("export {id} item {n}: {} ({})", e.code, input.display());
                return Outcome::Failed(BatchResult::failed_with(n, &e.code, e.message));
            }
        };
        // FFmpeg writes `<stem>.yoink-<job>-<item>.part.mp4`, renamed to
        // `<stem>.yoink-<job>-<item>.mp4`, which is then moved to a free name without replacing
        // anything.
        let request = ExportRequest {
            input,
            output: self.dir.join(format!("{stem}.yoink-{id}-{n}.mp4")),
            trim: item.trim,
            crop: item.crop,
            tracks: item.tracks,
            preset: self.preset,
        };
        if let Err(e) = yoink_export::plan(&info, &request, &self.caps) {
            log::warn!(
                "export {id} item {n}: {} ({})",
                e.code(),
                request.input.display()
            );
            return Outcome::Failed(BatchResult::failed(n, &e));
        }
        log::info!(
            "export {id} item {n}: {} -> {}",
            request.input.display(),
            self.dir.join(numbered_name(&stem, 1)).display()
        );
        let item_started = Instant::now();
        // A fresh throttle per item, so every item's first stage passes.
        let mut throttle = Throttle::new(PROGRESS_INTERVAL);
        let events = &self.events;
        let mut on_progress = |p: Progress| {
            if let Some(p) = throttle.pass(p, Instant::now()) {
                events.batch_progress(&BatchProgressEvent {
                    job: id,
                    item: n,
                    items: count,
                    stage: p.stage,
                    fraction: p.fraction,
                });
            }
        };
        let result = (self.runner)(&info, &request, &self.caps, &mut on_progress, &self.cancel);
        match result {
            Ok(r) => match place_or_remove(&r.output, &self.dir, &stem) {
                Ok(output) => {
                    if self.share {
                        // A file copied as it is has the clip's own time.
                        mark_used(&output);
                    }
                    log::info!(
                        "export {id} item {n}: {} ({} bytes, {} attempts, {:.1} s)",
                        output.display(),
                        r.bytes,
                        r.attempts,
                        item_started.elapsed().as_secs_f64()
                    );
                    Outcome::Saved(output, r.bytes)
                }
                Err(e) => {
                    log::warn!("export {id} item {n}: the file could not be named: {e}");
                    Outcome::Failed(BatchResult::failed_with(n, code::IO, not_saved(&e)))
                }
            },
            Err(e) if e.code() == "canceled" || self.cancel.load(Ordering::Relaxed) => {
                log::info!("export {id} item {n}: canceled");
                Outcome::Canceled
            }
            Err(e) => {
                log::warn!("export {id} item {n}: {} ({e})", e.code());
                Outcome::Failed(BatchResult::failed(n, &e))
            }
        }
    }
}
