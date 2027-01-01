// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

//! Export from the editor (architecture 14.2, ui-spec 7): the defaults from the settings, plans
//! for the export panel's presets, the folder dialog, and one export job at a time on its own
//! thread, with throttled progress events and exactly one finished event per job. A job is either
//! one clip (`export_start`) or a batch of clips from the library, exported one after another
//! with the same preset (`export_start_batch`); both share the one job slot. A batch can also be
//! made for sharing: its files go to the cache's `shared` folder instead of the export folder
//! and always to the clipboard (`shared`).
//!
//! The page never passes an output path: the folder must be the settings' export folder or one
//! the folder dialog returned in this run, and the file name goes through the rename rules. An
//! export never overwrites a file: FFmpeg writes under a name of the job's own, which is moved to
//! the first free `<stem>.mp4`, `<stem> (2).mp4`, ... at the end without replacing anything.
//!
//! The job does not take the library's FFmpeg permits (thumbnails, waveforms), so an export
//! never waits behind them. The clipboard and the FFmpeg run are passed in (seams), so the job
//! logic is tested without either.

mod batch;
pub mod commands;
mod job;
pub mod shared;

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use tauri::Manager;
use yoink_export::{
    AudioPlan, CropRect, ExportError, ExportPlan, ExportRequest, ExportResult, FfmpegCaps, Preset,
    Progress, Stage, TrackMix, TrimRange, VideoPlan,
};
use yoink_mp4::ClipInfo;

use crate::daemon::IpcErrorDto;
use crate::library::guard::relative_to;
use crate::library::media::export_error;
use crate::library::ops::renamed_path;
use crate::library::{Library, code, err};

#[cfg(test)]
pub(crate) use job::Throttle;

/// Tauri event of a progress report.
pub const PROGRESS_EVENT: &str = "export://progress";
/// Tauri event of a finished job (sent exactly once per job).
pub const FINISHED_EVENT: &str = "export://finished";
/// Tauri event of a batch's progress report.
pub const BATCH_PROGRESS_EVENT: &str = "export://batch-progress";
/// Tauri event of a finished batch (sent exactly once per batch).
pub const BATCH_FINISHED_EVENT: &str = "export://batch-finished";
/// At most ten progress events a second.
pub const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);
/// How long closing the window waits for a canceled job to clean up.
pub const SHUTDOWN_WAIT: Duration = Duration::from_secs(3);

/// Runs an export (`yoink_export::run`, or a stand-in in tests).
pub type Runner = Arc<
    dyn Fn(
            &ClipInfo,
            &ExportRequest,
            &FfmpegCaps,
            &mut dyn FnMut(Progress),
            &AtomicBool,
        ) -> Result<ExportResult, ExportError>
        + Send
        + Sync,
>;

/// Puts the finished files on the clipboard together (the shell, or a stand-in in tests).
pub type Copier = Box<dyn FnOnce(&[PathBuf]) -> Result<(), String> + Send>;

/// Where a job's events go (Tauri events, or a list in tests).
pub trait ExportEvents: Send + Sync {
    fn progress(&self, event: &ProgressEvent);
    fn finished(&self, event: &FinishedEvent);
    fn batch_progress(&self, event: &BatchProgressEvent);
    fn batch_finished(&self, event: &BatchFinishedEvent);
}

/// The real export.
pub fn ffmpeg_runner() -> Runner {
    Arc::new(|info, req, caps, on_progress, cancel| {
        yoink_export::run(info, req, caps, on_progress, cancel)
    })
}

// ---------------------------------------------------------------------------------------------
// Wire types

/// Result of `export_defaults()`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ExportDefaults {
    /// `Paths::export_dir`: `export.dir`, else `<clips dir>\Exports`.
    pub dir: String,
    pub copy_to_clipboard: bool,
    /// `full`, `10mb`, `20mb`, `50mb`, `100mb`, `1gb` or `custom:<megabytes>`.
    pub last_preset: String,
    /// The size of the copies made for sharing, in the same form.
    pub share_preset: String,
}

/// Arguments of `export_plans`.
#[derive(Clone, Debug, Deserialize)]
pub struct PlansArgs {
    pub input: String,
    pub trim: Option<TrimRange>,
    #[serde(default)]
    pub crop: Option<CropRect>,
    pub tracks: Vec<TrackMix>,
    pub presets: Vec<Preset>,
}

/// An `ExportPlan` without its FFmpeg argument lists.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PlanDto {
    pub file_copy: bool,
    pub video: VideoPlan,
    pub audio: AudioPlan,
    pub in_s: f64,
    pub out_s: f64,
    pub duration_s: f64,
    pub estimated_bytes: u64,
}

impl PlanDto {
    /// `plan` for the page; a file copied as it is shows the file's own size.
    fn new(plan: ExportPlan, file_bytes: u64) -> PlanDto {
        PlanDto {
            file_copy: plan.file_copy,
            estimated_bytes: if plan.file_copy {
                file_bytes
            } else {
                plan.estimated_bytes
            },
            video: plan.video,
            audio: plan.audio,
            in_s: plan.in_s,
            out_s: plan.out_s,
            duration_s: plan.duration_s,
        }
    }
}

/// One row of `export_plans`: `{ ok: true, plan }` or `{ ok: false, code, message }`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PlanRow {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan: Option<PlanDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// Arguments of `export_start`.
#[derive(Clone, Debug, Deserialize)]
pub struct StartArgs {
    pub input: String,
    pub trim: Option<TrimRange>,
    #[serde(default)]
    pub crop: Option<CropRect>,
    pub tracks: Vec<TrackMix>,
    pub preset: Preset,
    pub file_stem: String,
    /// `None`: the settings' export folder.
    pub dir: Option<String>,
    pub copy_to_clipboard: bool,
}

/// Result of `export_start`: the job id and the path the file will have (unless another file
/// takes that name before the job ends; the finished event has the final path).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Started {
    pub job: u64,
    pub output: String,
}

/// `export://progress`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ProgressEvent {
    pub job: u64,
    pub stage: Stage,
    pub fraction: f32,
}

/// `export://finished`: `{ job, ok: true, output, bytes, attempts, copied, copy_error }` or
/// `{ job, ok: false, code, message, details }`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum FinishedEvent {
    Done {
        job: u64,
        ok: bool,
        output: String,
        bytes: u64,
        attempts: u32,
        copied: bool,
        copy_error: Option<String>,
    },
    Failed {
        job: u64,
        ok: bool,
        code: String,
        message: String,
        details: Option<String>,
    },
}

impl FinishedEvent {
    #[cfg(test)]
    pub fn job(&self) -> u64 {
        match self {
            FinishedEvent::Done { job, .. } | FinishedEvent::Failed { job, .. } => *job,
        }
    }

    fn failed(job: u64, e: &ExportError) -> FinishedEvent {
        FinishedEvent::Failed {
            job,
            ok: false,
            code: e.code().to_owned(),
            message: e.to_string(),
            details: e.details().map(str::to_owned),
        }
    }

    fn failed_with(job: u64, code: &str, message: String) -> FinishedEvent {
        FinishedEvent::Failed {
            job,
            ok: false,
            code: code.to_owned(),
            message,
            details: None,
        }
    }
}

/// Arguments of `export_start_batch`: every item is exported with the same preset into the same
/// folder.
#[derive(Clone, Debug, Deserialize)]
pub struct BatchArgs {
    pub items: Vec<BatchItem>,
    pub preset: Preset,
    /// `None`: the settings' export folder.
    pub dir: Option<String>,
    pub copy_to_clipboard: bool,
    /// Copies for sharing: into the `shared` folder of the cache (`dir` is not looked at) and
    /// onto the clipboard, whatever `copy_to_clipboard` says.
    #[serde(default)]
    pub share: bool,
}

/// One clip of a batch.
#[derive(Clone, Debug, Deserialize)]
pub struct BatchItem {
    pub input: String,
    pub trim: Option<TrimRange>,
    #[serde(default)]
    pub crop: Option<CropRect>,
    pub tracks: Vec<TrackMix>,
    pub file_stem: String,
}

/// Result of `export_start_batch`: the job id and the number of items.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BatchStarted {
    pub job: u64,
    pub items: usize,
}

/// `export://batch-progress`: `item` is the index into the batch's items, `items` their count.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BatchProgressEvent {
    pub job: u64,
    pub item: usize,
    pub items: usize,
    pub stage: Stage,
    pub fraction: f32,
}

/// One item's result in `export://batch-finished`: `{ item, ok: true, output, bytes }` or
/// `{ item, ok: false, code, message, details }`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum BatchResult {
    Saved {
        item: usize,
        ok: bool,
        output: String,
        bytes: u64,
    },
    Failed {
        item: usize,
        ok: bool,
        code: String,
        message: String,
        details: Option<String>,
    },
}

impl BatchResult {
    #[cfg(test)]
    pub fn item(&self) -> usize {
        match self {
            BatchResult::Saved { item, .. } | BatchResult::Failed { item, .. } => *item,
        }
    }

    fn saved(item: usize, output: &Path, bytes: u64) -> BatchResult {
        BatchResult::Saved {
            item,
            ok: true,
            output: output.to_string_lossy().into_owned(),
            bytes,
        }
    }

    fn failed(item: usize, e: &ExportError) -> BatchResult {
        BatchResult::Failed {
            item,
            ok: false,
            code: e.code().to_owned(),
            message: e.to_string(),
            details: e.details().map(str::to_owned),
        }
    }

    fn failed_with(item: usize, code: &str, message: String) -> BatchResult {
        BatchResult::Failed {
            item,
            ok: false,
            code: code.to_owned(),
            message,
            details: None,
        }
    }
}

/// `export://batch-finished`, sent exactly once per batch. `results` are in item order, one per
/// item that was tried; an item a cancel interrupted is not listed. `copied` and `copy_error`
/// report the clipboard (all saved files together), which is only tried when the clipboard was
/// asked for, the batch was not canceled and at least one file was saved.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BatchFinishedEvent {
    pub job: u64,
    pub canceled: bool,
    pub results: Vec<BatchResult>,
    pub copied: bool,
    pub copy_error: Option<String>,
}

// ---------------------------------------------------------------------------------------------
// Names

/// `<stem>.mp4` for `n` 1, `<stem> (n).mp4` after that.
pub fn numbered_name(stem: &str, n: u32) -> String {
    if n <= 1 {
        format!("{stem}.mp4")
    } else {
        format!("{stem} ({n}).mp4")
    }
}

/// The file stem after the rename rules (forbidden characters, reserved names, trailing dots
/// and spaces, length); `invalid_name` when nothing usable is left.
pub fn sanitized_stem(file_stem: &str) -> Result<String, IpcErrorDto> {
    let p = renamed_path(Path::new(r"C:\x.mp4"), file_stem)?;
    Ok(p.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default())
}

/// The first `<stem>.mp4`, `<stem> (2).mp4`, ... in `dir` that does not exist.
pub fn free_output(dir: &Path, stem: &str) -> Result<PathBuf, IpcErrorDto> {
    for n in 1..=10_000 {
        let p = dir.join(numbered_name(stem, n));
        match std::fs::symlink_metadata(&p) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(p),
            Err(e) => return Err(err(code::IO, e.to_string())),
            Ok(_) => {}
        }
    }
    Err(err(code::IO, "No available file name found."))
}

/// True if `a` and `b` name the same folder (case-insensitive, component by component).
pub fn same_dir(a: &Path, b: &Path) -> bool {
    relative_to(a, b).is_some_and(|rest| rest.is_empty())
}

// ---------------------------------------------------------------------------------------------
// The exporter

/// The running job, if any.
struct Running {
    id: u64,
    cancel: Arc<AtomicBool>,
}

/// One job at a time; `idle` is signaled when the slot empties.
#[derive(Default)]
pub(crate) struct Slot {
    running: Mutex<Option<Running>>,
    idle: Condvar,
}

impl Slot {
    /// Empties the slot if it still holds `job`.
    pub(crate) fn clear(&self, job: u64) {
        let mut r = self.running.lock().unwrap_or_else(|e| e.into_inner());
        if r.as_ref().is_some_and(|x| x.id == job) {
            *r = None;
            self.idle.notify_all();
        }
    }
}

/// The slot, reserved for a job that is still being checked: emptied again on drop unless
/// `keep` hands it to the started job, which then empties it itself.
pub(crate) struct Reserved<'a> {
    slot: &'a Slot,
    id: u64,
    cancel: Arc<AtomicBool>,
    armed: bool,
}

impl Reserved<'_> {
    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    /// Set when the job should stop.
    pub(crate) fn cancel_flag(&self) -> &AtomicBool {
        &self.cancel
    }

    fn keep(mut self) {
        self.armed = false;
    }
}

impl Drop for Reserved<'_> {
    fn drop(&mut self) {
        if self.armed {
            self.slot.clear(self.id);
        }
    }
}

/// The clip's track info, after the checks `clip_open` makes (blocking).
fn clip_info(lib: &Library, input: &Path) -> Result<Arc<ClipInfo>, IpcErrorDto> {
    let src = lib.source(input, true)?;
    src.info
        .ok_or_else(|| err(code::INTERNAL, "clip information missing"))
}

/// The folder for a job's files, created if missing (`io` when it cannot be).
fn create_dir(dir: &Path) -> Result<(), IpcErrorDto> {
    std::fs::create_dir_all(dir).map_err(|e| {
        err(
            code::IO,
            format!("Could not create folder {}: {e}", dir.display()),
        )
    })
}

/// The export state, managed by Tauri for the life of the window.
pub struct Exporter {
    pub(crate) lib: Arc<Library>,
    /// Folders `export_pick_folder` returned in this run.
    picked: Mutex<Vec<PathBuf>>,
    slot: Arc<Slot>,
    next_job: AtomicU64,
}

/// Registers the exporter with the app and returns it. Call after `library::setup`.
pub fn setup<R: tauri::Runtime>(app: &tauri::App<R>) -> Arc<Exporter> {
    let lib = Arc::clone(app.state::<Arc<Library>>().inner());
    let exporter = Exporter::new(lib);
    app.manage(Arc::clone(&exporter));
    exporter
}

impl Exporter {
    pub fn new(lib: Arc<Library>) -> Arc<Exporter> {
        Arc::new(Exporter {
            lib,
            picked: Mutex::new(Vec::new()),
            slot: Arc::new(Slot::default()),
            next_job: AtomicU64::new(1),
        })
    }

    /// The settings' export folder.
    pub fn settings_dir(&self) -> PathBuf {
        self.lib.paths.export_dir(&self.lib.settings())
    }

    /// `export_defaults()` (blocking: reads `settings.json`).
    pub fn defaults(&self) -> ExportDefaults {
        let s = self.lib.settings();
        ExportDefaults {
            dir: self.lib.paths.export_dir(&s).to_string_lossy().into_owned(),
            copy_to_clipboard: s.export.copy_to_clipboard,
            last_preset: s.export.last_preset,
            share_preset: s.export.share_preset,
        }
    }

    /// Allows `dir` as an export folder for the rest of this run (a folder the dialog returned).
    pub fn allow_dir(&self, dir: &Path) {
        let mut picked = self.picked.lock().unwrap_or_else(|e| e.into_inner());
        if !picked.iter().any(|p| same_dir(p, dir)) {
            picked.push(dir.to_path_buf());
        }
    }

    /// Where the folder dialog starts: the folder picked last in this run, else the settings'
    /// folder.
    pub fn dialog_start(&self) -> PathBuf {
        let picked = self.picked.lock().unwrap_or_else(|e| e.into_inner());
        picked
            .last()
            .cloned()
            .unwrap_or_else(|| self.settings_dir())
    }

    /// The folder rule: `None` is the settings' folder; anything else must be that folder or one
    /// the dialog returned in this run (`dir_not_allowed`).
    pub fn resolve_dir(&self, dir: Option<&str>) -> Result<PathBuf, IpcErrorDto> {
        let settings_dir = self.settings_dir();
        let Some(d) = dir else {
            return Ok(settings_dir);
        };
        let p = PathBuf::from(d);
        let allowed = same_dir(&settings_dir, &p) || {
            let picked = self.picked.lock().unwrap_or_else(|e| e.into_inner());
            picked.iter().any(|x| same_dir(x, &p))
        };
        if allowed {
            Ok(p)
        } else {
            Err(err(
                code::DIR_NOT_ALLOWED,
                format!("{d} is not an allowed export folder. Select it with Change… first."),
            ))
        }
    }

    /// `export_plans(args)`: one row per preset, in order. Runs no process (blocking: reads the
    /// clip's `moov`).
    pub fn plans(&self, caps: &FfmpegCaps, args: PlansArgs) -> Result<Vec<PlanRow>, IpcErrorDto> {
        let input = PathBuf::from(&args.input);
        let info = clip_info(&self.lib, &input)?;
        let file_bytes = std::fs::metadata(&input).map(|m| m.len()).unwrap_or(0);
        // Any absolute path that is not the input will do: planning touches no file.
        let output = self.settings_dir().join("yoink-plan.mp4");
        Ok(args
            .presets
            .iter()
            .map(|preset| {
                let req = ExportRequest {
                    input: input.clone(),
                    output: output.clone(),
                    trim: args.trim,
                    crop: args.crop,
                    tracks: args.tracks.clone(),
                    preset: *preset,
                };
                match yoink_export::plan(&info, &req, caps) {
                    Ok(plan) => PlanRow {
                        ok: true,
                        plan: Some(PlanDto::new(plan, file_bytes)),
                        code: None,
                        message: None,
                    },
                    Err(e) => PlanRow {
                        ok: false,
                        plan: None,
                        code: Some(e.code().to_owned()),
                        message: Some(e.to_string()),
                    },
                }
            })
            .collect())
    }

    /// Reserves the one job slot for a new job id. This comes before any disk I/O so concurrent
    /// starts are serialized without blocking `cancel` / `cancel_all` (called from the UI thread
    /// on close) behind slow I/O. `busy` while a job (single or batch) runs.
    pub(crate) fn reserve(&self) -> Result<Reserved<'_>, IpcErrorDto> {
        let id = self.next_job.fetch_add(1, Ordering::Relaxed);
        let cancel = Arc::new(AtomicBool::new(false));
        let mut running = self.slot.running.lock().unwrap_or_else(|e| e.into_inner());
        if running.is_some() {
            return Err(err(code::BUSY, "An export is already running."));
        }
        *running = Some(Running {
            id,
            cancel: Arc::clone(&cancel),
        });
        Ok(Reserved {
            slot: &self.slot,
            id,
            cancel,
            armed: true,
        })
    }

    /// `export_start(args)`: checks everything, reserves the one job slot and starts the job on
    /// its own thread; returns at once (blocking: file checks and the folder).
    pub fn start(
        &self,
        caps: FfmpegCaps,
        args: StartArgs,
        runner: Runner,
        copier: Option<Copier>,
        events: Arc<dyn ExportEvents>,
    ) -> Result<Started, IpcErrorDto> {
        let reserved = self.reserve()?;
        let id = reserved.id;

        let input = PathBuf::from(&args.input);
        let info = clip_info(&self.lib, &input)?;
        let dir = self.resolve_dir(args.dir.as_deref())?;
        let stem = sanitized_stem(&args.file_stem)?;
        create_dir(&dir)?;
        let output = free_output(&dir, &stem)?;
        // FFmpeg writes `<stem>.yoink-<job>.part.mp4`, renamed to `<stem>.yoink-<job>.mp4`, which
        // the job then moves to a free name without replacing anything.
        let work_output = dir.join(format!("{stem}.yoink-{id}.mp4"));
        let request = ExportRequest {
            input,
            output: work_output,
            trim: args.trim,
            crop: args.crop,
            tracks: args.tracks,
            preset: args.preset,
        };
        // A plan that cannot work is refused here rather than in a finished event.
        yoink_export::plan(&info, &request, &caps).map_err(|e| export_error(&e))?;

        let spec = job::Job {
            id,
            info: (*info).clone(),
            request,
            caps,
            dir,
            stem,
            runner,
            copier: if args.copy_to_clipboard { copier } else { None },
            events,
            cancel: Arc::clone(&reserved.cancel),
            slot: Arc::clone(&self.slot),
        };
        log::info!(
            "export {id}: {} -> {} ({:?})",
            spec.request.input.display(),
            output.display(),
            spec.request.preset
        );
        if let Err(e) = std::thread::Builder::new()
            .name(format!("yoink-export-{id}"))
            .spawn(move || spec.run())
        {
            return Err(err(
                code::INTERNAL,
                format!("The export could not start: {e}"),
            ));
        }
        reserved.keep();
        Ok(Started {
            job: id,
            output: output.to_string_lossy().into_owned(),
        })
    }

    /// `export_start_batch(args)`: checks the list and the folder, reserves the one job slot and
    /// starts the batch on its own thread; returns at once (blocking: the folder). Each clip is
    /// checked when its turn comes, and one that cannot be exported is reported in the finished
    /// event without stopping the others.
    pub fn start_batch(
        &self,
        caps: FfmpegCaps,
        args: BatchArgs,
        runner: Runner,
        copier: Option<Copier>,
        events: Arc<dyn ExportEvents>,
    ) -> Result<BatchStarted, IpcErrorDto> {
        let reserved = self.reserve()?;
        let id = reserved.id;

        if args.items.is_empty() {
            return Err(err(code::INVALID_PATH, "No clips to export."));
        }
        let dir = if args.share {
            let dir = self.lib.paths.shared_dir();
            shared::prune(&dir, SystemTime::now());
            dir
        } else {
            self.resolve_dir(args.dir.as_deref())?
        };
        create_dir(&dir)?;

        let items = args.items.len();
        let spec = batch::Batch {
            id,
            items: args.items,
            preset: args.preset,
            caps,
            dir,
            lib: Arc::clone(&self.lib),
            runner,
            copier: if args.copy_to_clipboard || args.share {
                copier
            } else {
                None
            },
            share: args.share,
            events,
            cancel: Arc::clone(&reserved.cancel),
            slot: Arc::clone(&self.slot),
        };
        log::info!(
            "export {id}: {} of {items} clips -> {} ({:?})",
            if args.share { "share" } else { "batch" },
            spec.dir.display(),
            spec.preset
        );
        if let Err(e) = std::thread::Builder::new()
            .name(format!("yoink-export-{id}"))
            .spawn(move || spec.run())
        {
            return Err(err(
                code::INTERNAL,
                format!("The export could not start: {e}"),
            ));
        }
        reserved.keep();
        Ok(BatchStarted { job: id, items })
    }

    /// `export_cancel(job)`: sets the job's cancel flag (nothing when it is not running).
    pub fn cancel(&self, job: u64) {
        let running = self.slot.running.lock().unwrap_or_else(|e| e.into_inner());
        match running.as_ref() {
            Some(r) if r.id == job => {
                log::info!("export {job}: cancel requested");
                r.cancel.store(true, Ordering::Relaxed);
            }
            _ => log::debug!("export {job}: cancel ignored (not running)"),
        }
    }

    /// The running job's id (a single export or a batch).
    pub fn running(&self) -> Option<u64> {
        let running = self.slot.running.lock().unwrap_or_else(|e| e.into_inner());
        running.as_ref().map(|r| r.id)
    }

    /// The window is closing: cancels the running job.
    pub fn cancel_all(&self) {
        if let Some(id) = self.running() {
            self.cancel(id);
        }
    }

    /// Cancels the running job and waits up to `limit` for it to end (it removes its partial
    /// file first). True if no job is left.
    pub fn shutdown(&self, limit: Duration) -> bool {
        self.cancel_all();
        let running = self.slot.running.lock().unwrap_or_else(|e| e.into_inner());
        let (running, _) = self
            .slot
            .idle
            .wait_timeout_while(running, limit, |r| r.is_some())
            .unwrap_or_else(|e| e.into_inner());
        let idle = running.is_none();
        if !idle {
            log::warn!("export still running after {limit:?}; exiting anyway");
        }
        idle
    }
}
