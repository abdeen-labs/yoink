// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

//! Tauri commands of the export (architecture 14.2). Errors reach the page as
//! `{ code, message }`.

use std::path::PathBuf;
use std::sync::Arc;

use tauri::{AppHandle, Emitter, State, WebviewWindow};

use super::{
    BATCH_FINISHED_EVENT, BATCH_PROGRESS_EVENT, BatchArgs, BatchFinishedEvent, BatchProgressEvent,
    BatchStarted, Copier, ExportDefaults, ExportEvents, Exporter, FINISHED_EVENT, FinishedEvent,
    PROGRESS_EVENT, PlanRow, PlansArgs, ProgressEvent, StartArgs, Started, ffmpeg_runner,
};
use crate::daemon::IpcErrorDto;
use crate::library::media::join_error;
use crate::library::{code, err, shell};
use crate::settings::commands::show_dialog;
use crate::settings::dialog::{self, DialogKind, DialogRequest};

/// Job events as Tauri events.
struct TauriEvents(AppHandle);

impl ExportEvents for TauriEvents {
    fn progress(&self, event: &ProgressEvent) {
        if let Err(e) = self.0.emit(PROGRESS_EVENT, event) {
            log::debug!("could not emit {PROGRESS_EVENT}: {e}");
        }
    }

    fn finished(&self, event: &FinishedEvent) {
        if let Err(e) = self.0.emit(FINISHED_EVENT, event) {
            log::warn!("could not emit {FINISHED_EVENT}: {e}");
        }
    }

    fn batch_progress(&self, event: &BatchProgressEvent) {
        if let Err(e) = self.0.emit(BATCH_PROGRESS_EVENT, event) {
            log::debug!("could not emit {BATCH_PROGRESS_EVENT}: {e}");
        }
    }

    fn batch_finished(&self, event: &BatchFinishedEvent) {
        if let Err(e) = self.0.emit(BATCH_FINISHED_EVENT, event) {
            log::warn!("could not emit {BATCH_FINISHED_EVENT}: {e}");
        }
    }
}

fn hwnd(window: &WebviewWindow) -> Result<isize, IpcErrorDto> {
    window
        .hwnd()
        .map(|h| h.0 as isize)
        .map_err(|e| err(code::INTERNAL, e.to_string()))
}

/// The export folder, the clipboard choice and the last preset from `settings.json`.
#[tauri::command]
pub async fn export_defaults(
    exporter: State<'_, Arc<Exporter>>,
) -> Result<ExportDefaults, IpcErrorDto> {
    let ex = Arc::clone(&exporter);
    tokio::task::spawn_blocking(move || ex.defaults())
        .await
        .map_err(join_error)
}

/// The plan of every preset for the current trim and mix. Runs no process; fails as a whole
/// only when FFmpeg cannot be used.
#[tauri::command]
pub async fn export_plans(
    exporter: State<'_, Arc<Exporter>>,
    args: PlansArgs,
) -> Result<Vec<PlanRow>, IpcErrorDto> {
    let ex = Arc::clone(&exporter);
    let caps = ex.lib.ffmpeg().await?;
    tokio::task::spawn_blocking(move || ex.plans(&caps, args))
        .await
        .map_err(join_error)?
}

/// The folder dialog (`settings::dialog`, shared with `pick_folder`), owned by the window,
/// opened at the current export folder. The folder returned is allowed as an export folder for
/// the rest of this run; `null` when canceled.
#[tauri::command]
pub async fn export_pick_folder(
    window: WebviewWindow,
    exporter: State<'_, Arc<Exporter>>,
) -> Result<Option<String>, IpcErrorDto> {
    let ex = Arc::clone(&exporter);
    let start = tokio::task::spawn_blocking({
        let ex = Arc::clone(&ex);
        move || ex.dialog_start()
    })
    .await
    .map_err(join_error)?;
    let request = DialogRequest {
        kind: DialogKind::Folder,
        title: "Export folder".to_owned(),
        start: dialog::existing_folder(&start),
    };
    let picked = show_dialog(&window, request).await?;
    Ok(picked.inspect(|dir| {
        log::info!("export folder picked: {dir}");
        ex.allow_dir(&PathBuf::from(dir));
    }))
}

/// Starts an export; answers `{ job, output }` at once. Progress and the end arrive as
/// `export://progress` and `export://finished`.
#[tauri::command]
pub async fn export_start(
    app: AppHandle,
    window: WebviewWindow,
    exporter: State<'_, Arc<Exporter>>,
    args: StartArgs,
) -> Result<Started, IpcErrorDto> {
    let owner = hwnd(&window)?;
    let ex = Arc::clone(&exporter);
    let caps = ex.lib.ffmpeg().await?;
    let copier: Copier = Box::new(move |paths| shell::copy_files(owner, paths));
    let events: Arc<dyn ExportEvents> = Arc::new(TauriEvents(app));
    tokio::task::spawn_blocking(move || ex.start(caps, args, ffmpeg_runner(), Some(copier), events))
        .await
        .map_err(join_error)?
}

/// Starts a batch export of several clips with one preset; answers `{ job, items }` at once.
/// Progress and the end arrive as `export://batch-progress` and `export://batch-finished`. It
/// is a job like a single export: one of either runs at a time, and `export_cancel` stops it.
#[tauri::command]
pub async fn export_start_batch(
    app: AppHandle,
    window: WebviewWindow,
    exporter: State<'_, Arc<Exporter>>,
    args: BatchArgs,
) -> Result<BatchStarted, IpcErrorDto> {
    let owner = hwnd(&window)?;
    let ex = Arc::clone(&exporter);
    let caps = ex.lib.ffmpeg().await?;
    let copier: Copier = Box::new(move |paths| shell::copy_files(owner, paths));
    let events: Arc<dyn ExportEvents> = Arc::new(TauriEvents(app));
    tokio::task::spawn_blocking(move || {
        ex.start_batch(caps, args, ffmpeg_runner(), Some(copier), events)
    })
    .await
    .map_err(join_error)?
}

/// Asks the job (a single export or a batch) to stop; it then ends with `canceled`.
#[tauri::command]
pub fn export_cancel(exporter: State<'_, Arc<Exporter>>, job: u64) {
    exporter.cancel(job);
}
