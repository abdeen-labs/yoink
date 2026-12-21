// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

//! The clip library (ui-spec 5, architecture 14): scanning the clips directory, cached
//! thumbnails and filmstrips made with FFmpeg, and the file operations (rename, Recycle Bin,
//! reveal, clipboard).
//!
//! The UI only reads `settings.json`, and only for the clips directory, the export directory and
//! `export.ffmpeg_path`; the daemon owns the file. Every command runs its work off the UI thread.

pub mod commands;
pub(crate) mod guard;
pub(crate) mod media;
pub(crate) mod names;
pub(crate) mod ops;
pub(crate) mod scan;
pub(crate) mod shell;
pub(crate) mod upkeep;

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use tauri::Manager;
use yoink_proto::{Paths, Settings};

use crate::daemon::IpcErrorDto;

pub use media::FfmpegStatus;
pub use scan::{ClipEntry, LibraryListing};

/// Error codes of the library commands. FFmpeg failures use `ExportError::code()`
/// (`ffmpeg_not_found`, `ffmpeg_unusable`, `ffmpeg_failed`, `timed_out`, ...).
pub mod code {
    /// The path is not a clip file inside the clips directory.
    pub const OUTSIDE_LIBRARY: &str = "outside_library";
    /// The file (or folder) does not exist.
    pub const NOT_FOUND: &str = "not_found";
    /// The new name is empty after trimming and sanitizing.
    pub const INVALID_NAME: &str = "invalid_name";
    /// A file with the new name already exists.
    pub const NAME_TAKEN: &str = "name_taken";
    /// The clips directory does not exist.
    pub const MISSING: &str = "missing";
    /// The path is not an `.mp4` file (or a batch export was given no clips).
    pub const INVALID_PATH: &str = "invalid_path";
    /// A file system or shell call failed.
    pub const IO: &str = "io";
    /// Something that should not happen (a worker thread failed).
    pub const INTERNAL: &str = "internal";
    /// An export is already running (one at a time; architecture 14.2).
    pub const BUSY: &str = "busy";
    /// The export folder is neither the settings' folder nor one picked in this run.
    pub const DIR_NOT_ALLOWED: &str = "dir_not_allowed";
}

/// Shorthand for an error of the library commands.
pub(crate) fn err(code: &str, message: impl Into<String>) -> IpcErrorDto {
    IpcErrorDto::new(code, message)
}

/// A filmstrip sprite and its geometry (`yoink_export::Filmstrip` plus the image path).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FilmstripInfo {
    /// Absolute path of the JPEG sprite.
    pub path: String,
    /// Tiles, side by side in one row.
    pub tiles: u32,
    /// Width of one tile in pixels.
    pub tile_width: u32,
    /// Height of one tile in pixels.
    pub tile_height: u32,
    /// Tile `i` shows the frame at `i * interval_s`.
    pub interval_s: f64,
}

/// Reads `settings.json` without ever writing, moving or backing it up: on any error the
/// defaults are used. (`settings::store::load` is not used because it copies a corrupt file
/// aside, and the file belongs to the daemon.)
pub fn read_settings(file: &Path) -> Settings {
    match std::fs::read(file) {
        Ok(bytes) => match serde_json::from_slice::<Settings>(&bytes) {
            Ok(s) => s.sanitized(),
            Err(e) => {
                log::warn!(
                    "library: {} is not valid settings ({e}); using defaults",
                    file.display()
                );
                Settings::default()
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Settings::default(),
        Err(e) => {
            log::warn!(
                "library: cannot read {} ({e}); using defaults",
                file.display()
            );
            Settings::default()
        }
    }
}

struct CachedSettings {
    size: u64,
    mtime: Option<SystemTime>,
    settings: Settings,
}

/// The library's state, managed by Tauri for the life of the window.
pub struct Library {
    pub(crate) paths: Paths,
    pub(crate) scan: scan::ScanCache,
    pub(crate) media: media::Media,
    /// The once-per-start cache pass (D-44).
    pub(crate) upkeep: upkeep::Upkeep,
    /// Directories already added to the asset protocol scope.
    pub(crate) allowed: Mutex<Vec<PathBuf>>,
    /// Cached `settings.json`, validated cheaply by file size and modification time.
    settings_cache: Mutex<Option<CachedSettings>>,
}

impl Library {
    /// A library over the directories of `paths`.
    pub fn new(paths: Paths) -> Arc<Library> {
        Arc::new(Library {
            paths,
            scan: scan::ScanCache::default(),
            media: media::Media::default(),
            upkeep: upkeep::Upkeep::default(),
            allowed: Mutex::new(Vec::new()),
            settings_cache: Mutex::new(None),
        })
    }

    /// The settings as the daemon last wrote them.
    pub(crate) fn settings(&self) -> Settings {
        let file = self.paths.settings_file();
        let meta = std::fs::metadata(&file).ok();
        let key = meta.as_ref().map(|m| (m.len(), m.modified().ok()));
        if let Some((size, mtime)) = key {
            let guard = self
                .settings_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(c) = guard.as_ref()
                && c.size == size
                && c.mtime == mtime
            {
                return c.settings.clone();
            }
        }
        let s = read_settings(&file);
        let mut guard = self
            .settings_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *guard = key.map(|(size, mtime)| CachedSettings {
            size,
            mtime,
            settings: s.clone(),
        });
        s
    }

    /// The current clips directory.
    pub(crate) fn clips_dir(&self) -> PathBuf {
        self.paths.clips_dir(&self.settings())
    }

    /// Adds `dir` (recursively) to the asset protocol scope once, so the page can show its
    /// images. The static scope in `tauri.conf.json` stays empty.
    pub(crate) fn allow_asset_dir<R: tauri::Runtime>(&self, app: &tauri::AppHandle<R>, dir: &Path) {
        let mut allowed = self.allowed.lock().unwrap_or_else(|e| e.into_inner());
        if allowed.iter().any(|d| d == dir) {
            return;
        }
        match app.asset_protocol_scope().allow_directory(dir, true) {
            Ok(()) => {
                log::info!("asset scope: {}", dir.display());
                allowed.push(dir.to_path_buf());
            }
            Err(e) => log::warn!("asset scope: cannot allow {}: {e}", dir.display()),
        }
    }
}

/// Registers the library with the app at start: its state, and the clips, cache and export
/// directories in the asset protocol scope.
pub fn setup<R: tauri::Runtime>(app: &tauri::App<R>, paths: Paths) {
    let library = Library::new(paths);
    let settings = library.settings();
    let handle = app.handle();
    library.allow_asset_dir(handle, &library.paths.clips_dir(&settings));
    library.allow_asset_dir(handle, &library.paths.cache_dir());
    library.allow_asset_dir(handle, &library.paths.export_dir(&settings));
    app.manage(library);
}
