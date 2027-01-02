// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

//! Tauri commands of the editor. Errors reach the page as `{ code, message }`.

use std::path::PathBuf;
use std::sync::Arc;

use tauri::{AppHandle, Emitter, Manager, State};
use yoink_proto::{Crop, EditState, Trim};

use super::save::PROGRESS_EVENT;
use super::{ClipOpen, Editor, Edits, PeaksDto, SavePlan, SaveProgress};
use crate::daemon::IpcErrorDto;
use crate::export::Exporter;
use crate::library::scan::ClipEntry;
use crate::library::{code, err};

/// Longest page log line kept.
const MAX_LOG_CHARS: usize = 2000;
/// Turns on `ui_log` in a release build.
const ENV_UI_LOG: &str = "YOINK_UI_LOG";

/// Opens a clip: its library entry, tracks, saved edit state and whether FFmpeg can be used. A
/// file outside the directories the asset protocol already serves is allowed individually (the
/// file, not its folder).
#[tauri::command]
pub async fn clip_open(
    app: AppHandle,
    editor: State<'_, Arc<Editor>>,
    path: String,
) -> Result<ClipOpen, IpcErrorDto> {
    let ed = Arc::clone(&editor);
    let path = PathBuf::from(path);
    let open = ed.open(path.clone()).await?;
    if !ed.asset_allowed(&path) {
        match app.asset_protocol_scope().allow_file(&path) {
            Ok(()) => log::info!("asset scope: file {}", path.display()),
            Err(e) => log::warn!("asset scope: cannot allow {}: {e}", path.display()),
        }
    }
    log::info!(
        "clip_open: {} ({:.2} s, {}x{} {} fps, {}, {} audio tracks, ffmpeg {}, in library {})",
        path.display(),
        open.duration_s,
        open.width,
        open.height,
        open.fps,
        open.video_codec,
        open.tracks.len(),
        open.ffmpeg,
        open.in_library
    );
    Ok(open)
}

/// The cached `.m4a` of one audio track, made if missing; `null` for an empty track.
#[tauri::command]
pub async fn clip_audio(
    editor: State<'_, Arc<Editor>>,
    path: String,
    track: u32,
) -> Result<Option<String>, IpcErrorDto> {
    let ed = Arc::clone(&editor);
    ed.audio(PathBuf::from(path), track)
        .await
        .map(|p| p.map(|p| p.to_string_lossy().into_owned()))
}

/// The waveform peaks of one audio track (100 per second), made if missing.
#[tauri::command]
pub async fn clip_peaks(
    editor: State<'_, Arc<Editor>>,
    path: String,
    track: u32,
) -> Result<PeaksDto, IpcErrorDto> {
    let ed = Arc::clone(&editor);
    ed.peaks(PathBuf::from(path), track)
        .await
        .map(PeaksDto::from)
}

/// Stores the edit state of a clip; returns what was stored.
#[tauri::command]
pub async fn edit_save(
    editor: State<'_, Arc<Editor>>,
    clip_id: String,
    state: serde_json::Value,
) -> Result<EditState, IpcErrorDto> {
    let state: EditState = serde_json::from_value(state)
        .map_err(|e| err("invalid_request", format!("Invalid edit state: {e}")))?;
    let ed = Arc::clone(&editor);
    tokio::task::spawn_blocking(move || ed.save_edit(&clip_id, state))
        .await
        .map_err(|e| err(code::INTERNAL, format!("a worker thread failed: {e}")))?
}

/// What saving this trim and this crop into the file would keep.
#[tauri::command]
pub async fn clip_save_plan(
    editor: State<'_, Arc<Editor>>,
    path: String,
    trim: Option<Trim>,
    crop: Option<Crop>,
) -> Result<SavePlan, IpcErrorDto> {
    let ed = Arc::clone(&editor);
    tokio::task::spawn_blocking(move || ed.save_plan(&PathBuf::from(path), Edits { trim, crop }))
        .await
        .map_err(|e| err(code::INTERNAL, format!("a worker thread failed: {e}")))?
}

/// Saves this trim and this crop into the clip's file for good, or with `as_new` as a new clip
/// beside it; returns the library entry of the saved clip. A crop reports its progress as
/// `clip://save-progress`, and `export_cancel` stops it.
#[tauri::command]
pub async fn clip_save(
    app: AppHandle,
    editor: State<'_, Arc<Editor>>,
    exporter: State<'_, Arc<Exporter>>,
    path: String,
    trim: Option<Trim>,
    crop: Option<Crop>,
    as_new: bool,
) -> Result<ClipEntry, IpcErrorDto> {
    let ed = Arc::clone(&editor);
    let exporter = Arc::clone(&exporter);
    let caps = match crop {
        Some(_) => Some(ed.lib.ffmpeg().await?),
        None => None,
    };
    tokio::task::spawn_blocking(move || {
        ed.save_clip(
            &exporter,
            caps.as_ref(),
            &PathBuf::from(path),
            Edits { trim, crop },
            as_new,
            &mut |p: SaveProgress| {
                if let Err(e) = app.emit(PROGRESS_EVENT, p) {
                    log::debug!("could not emit {PROGRESS_EVENT}: {e}");
                }
            },
        )
    })
    .await
    .map_err(|e| err(code::INTERNAL, format!("a worker thread failed: {e}")))?
}

/// A line from the page for the UI log. Written only in debug builds or with `YOINK_UI_LOG` set
/// (the editor reports media element events this way so the real window can be checked).
#[tauri::command]
pub fn ui_log(level: String, message: String) {
    if !cfg!(debug_assertions) && std::env::var_os(ENV_UI_LOG).is_none_or(|v| v.is_empty()) {
        return;
    }
    let message: String = message.chars().take(MAX_LOG_CHARS).collect();
    match level.as_str() {
        "error" => log::error!(target: "yoink_ui::page", "{message}"),
        "warn" => log::warn!(target: "yoink_ui::page", "{message}"),
        _ => log::info!(target: "yoink_ui::page", "{message}"),
    }
}
