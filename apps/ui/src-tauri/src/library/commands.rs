// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

//! Tauri commands of the library. Each one moves its work off the UI thread; errors reach the
//! page as `{ code, message }`.

use std::path::PathBuf;
use std::sync::Arc;

use tauri::{AppHandle, Manager, State, WebviewWindow};

use super::ops::{self, DeleteResult};
use super::upkeep::{self, BusyCheck};
use super::{ClipEntry, FfmpegStatus, FilmstripInfo, Library, LibraryListing, code, err};
use crate::daemon::IpcErrorDto;
use crate::export::Exporter;

/// Runs blocking work on Tokio's blocking pool.
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, IpcErrorDto> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| err(code::INTERNAL, format!("a worker thread failed: {e}")))
}

/// Scans the clips directory and its direct sub-folders.
#[tauri::command]
pub async fn library_list(
    app: AppHandle,
    library: State<'_, Arc<Library>>,
) -> Result<LibraryListing, IpcErrorDto> {
    let lib = Arc::clone(&library);
    let _scan = lib.scan.running.lock().await;
    let lib2 = Arc::clone(&lib);
    let (listing, keys) = blocking(move || lib2.list_keyed()).await?;
    // The clips folder may have changed in Settings since start.
    lib.allow_asset_dir(&app, &PathBuf::from(&listing.dir));
    // The first readable listing starts the cache pass on its own thread (D-44).
    let exporter = app
        .try_state::<Arc<Exporter>>()
        .map(|s| Arc::clone(s.inner()));
    let export_busy: BusyCheck =
        Arc::new(move || exporter.as_ref().is_some_and(|e| e.running().is_some()));
    upkeep::after_listing(&lib, listing.state, keys, export_busy);
    log::debug!(
        "library_list: {} clips in {} ({:?})",
        listing.clips.len(),
        listing.dir,
        listing.state
    );
    Ok(listing)
}

/// The cached thumbnail of a clip, made if missing.
#[tauri::command]
pub async fn library_thumbnail(
    library: State<'_, Arc<Library>>,
    path: String,
) -> Result<String, IpcErrorDto> {
    let lib = Arc::clone(&library);
    lib.thumbnail(PathBuf::from(path))
        .await
        .map(|p| p.to_string_lossy().into_owned())
}

/// The cached filmstrip of a clip, made if missing.
#[tauri::command]
pub async fn library_filmstrip(
    library: State<'_, Arc<Library>>,
    path: String,
) -> Result<FilmstripInfo, IpcErrorDto> {
    let lib = Arc::clone(&library);
    lib.filmstrip(PathBuf::from(path)).await
}

/// Renames a clip in its folder (the extension is kept).
#[tauri::command]
pub async fn clip_rename(
    library: State<'_, Arc<Library>>,
    path: String,
    new_name: String,
) -> Result<ClipEntry, IpcErrorDto> {
    let lib = Arc::clone(&library);
    blocking(move || lib.rename(&PathBuf::from(path), &new_name)).await?
}

/// Moves clips to the Recycle Bin.
#[tauri::command]
pub async fn clip_delete(
    library: State<'_, Arc<Library>>,
    paths: Vec<String>,
) -> Result<DeleteResult, IpcErrorDto> {
    let lib = Arc::clone(&library);
    let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    blocking(move || lib.delete(&paths)).await
}

/// Opens Explorer with the file selected.
#[tauri::command]
pub async fn clip_reveal(path: String) -> Result<(), IpcErrorDto> {
    blocking(move || ops::reveal(&PathBuf::from(path))).await?
}

/// Opens Explorer with several files selected: one window per folder.
#[tauri::command]
pub async fn clip_reveal_many(paths: Vec<String>) -> Result<(), IpcErrorDto> {
    let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    blocking(move || ops::reveal_many(&paths)).await?
}

/// Puts clip files on the clipboard (`CF_HDROP`).
#[tauri::command]
pub async fn clip_copy_to_clipboard(
    window: WebviewWindow,
    library: State<'_, Arc<Library>>,
    paths: Vec<String>,
) -> Result<(), IpcErrorDto> {
    let owner = window
        .hwnd()
        .map(|h| h.0 as isize)
        .map_err(|e| err(code::INTERNAL, e.to_string()))?;
    let lib = Arc::clone(&library);
    let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    blocking(move || lib.copy_to_clipboard(owner, &paths)).await?
}

/// Opens the clips directory in Explorer (creates nothing).
#[tauri::command]
pub async fn library_open_folder(library: State<'_, Arc<Library>>) -> Result<(), IpcErrorDto> {
    let lib = Arc::clone(&library);
    blocking(move || lib.open_folder()).await?
}

/// Where FFmpeg was found, its version and encoders.
#[tauri::command]
pub async fn ffmpeg_status(library: State<'_, Arc<Library>>) -> Result<FfmpegStatus, IpcErrorDto> {
    let lib = Arc::clone(&library);
    Ok(lib.ffmpeg_status().await)
}
