// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Export from the editor (architecture 14.2, ui-spec 7): the defaults from the settings, plans
//! for the export panel's presets, the folder dialog, and one export job at a time on its own
//! thread, with throttled progress events and exactly one finished event per job.
//!
//! The page never passes an output path: the folder must be the settings' export folder or one
//! the folder dialog returned in this run, and the file name goes through the rename rules. An
//! export never overwrites a file: FFmpeg writes under a name of the job's own, which is moved to
//! the first free `<stem>.mp4`, `<stem> (2).mp4`, ... at the end without replacing anything.
//!
//! The job does not take the library's FFmpeg permits (thumbnails, waveforms), so an export
//! never waits behind them. The clipboard and the FFmpeg run are passed in (seams), so the job
//! logic is tested without either.

pub mod commands;
mod job;

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::Manager;
use yoink_export::{
    AudioPlan, ExportError, ExportPlan, ExportRequest, ExportResult, FfmpegCaps, Preset, Progress,
    Stage, TrackMix, TrimRange, VideoPlan,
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

/// Puts the finished file on the clipboard (the shell, or a stand-in in tests).
pub type Copier = Box<dyn FnOnce(&Path) -> Result<(), String> + Send>;

/// Where a job's events go (Tauri events, or a list in tests).
pub trait ExportEvents: Send + Sync {
    fn progress(&self, event: &ProgressEvent);
    fn finished(&self, event: &FinishedEvent);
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
}

/// Arguments of `export_plans`.
#[derive(Clone, Debug, Deserialize)]
pub struct PlansArgs {
    pub input: String,
    pub trim: Option<TrimRange>,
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
    Err(err(code::IO, "No free file name was found."))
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
                format!("{d} is not an export folder. Choose it with Change… first."),
            ))
        }
    }

    /// The clip's track info, after the checks `clip_open` makes (blocking).
    fn clip_info(&self, input: &Path) -> Result<Arc<ClipInfo>, IpcErrorDto> {
        let src = self.lib.source(input, true)?;
        src.info
            .ok_or_else(|| err(code::INTERNAL, "clip information missing"))
    }

    /// `export_plans(args)`: one row per preset, in order. Runs no process (blocking: reads the
    /// clip's `moov`).
    pub fn plans(&self, caps: &FfmpegCaps, args: PlansArgs) -> Result<Vec<PlanRow>, IpcErrorDto> {
        let input = PathBuf::from(&args.input);
        let info = self.clip_info(&input)?;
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
        let id = self.next_job.fetch_add(1, Ordering::Relaxed);
        let cancel = Arc::new(AtomicBool::new(false));
        // Reserve the slot before doing disk I/O so concurrent starts are serialized without
        // blocking `cancel` / `cancel_all` (called from the UI thread on close) behind slow I/O.
        {
            let mut running = self.slot.running.lock().unwrap_or_else(|e| e.into_inner());
            if running.is_some() {
                return Err(err(code::BUSY, "An export is already running."));
            }
            *running = Some(Running {
                id,
                cancel: Arc::clone(&cancel),
            });
        }
        struct SlotGuard<'a> {
            slot: &'a Slot,
            id: u64,
            armed: bool,
        }
        impl Drop for SlotGuard<'_> {
            fn drop(&mut self) {
                if self.armed {
                    self.slot.clear(self.id);
                }
            }
        }
        let mut guard = SlotGuard {
            slot: &self.slot,
            id,
            armed: true,
        };

        let input = PathBuf::from(&args.input);
        let info = self.clip_info(&input)?;
        let dir = self.resolve_dir(args.dir.as_deref())?;
        let stem = sanitized_stem(&args.file_stem)?;
        std::fs::create_dir_all(&dir).map_err(|e| {
            err(
                code::IO,
                format!("The folder {} cannot be created: {e}", dir.display()),
            )
        })?;
        let output = free_output(&dir, &stem)?;
        // FFmpeg writes `<stem>.yoink-<job>.part.mp4`, renamed to `<stem>.yoink-<job>.mp4`, which
        // the job then moves to a free name without replacing anything.
        let work_output = dir.join(format!("{stem}.yoink-{id}.mp4"));
        let request = ExportRequest {
            input,
            output: work_output,
            trim: args.trim,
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
            cancel,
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
        guard.armed = false;
        Ok(Started {
            job: id,
            output: output.to_string_lossy().into_owned(),
        })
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

    /// The running job's id.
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
