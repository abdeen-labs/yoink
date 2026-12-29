// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

//! File operations: rename, delete to the Recycle Bin, reveal in Explorer (one file, or several
//! grouped by folder), copy to the clipboard, open the clips folder.

use std::path::{Path, PathBuf};

use serde::Serialize;
use yoink_proto::sanitize_file_component;

use super::guard::library_file;
use super::names::is_blank_name;
use super::scan::{ClipEntry, FoundFile, mtime_ms, probe};
use super::{Library, code, err, shell, upkeep};
use crate::daemon::IpcErrorDto;
use crate::export::same_dir;

/// One file `clip_delete` could not delete.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DeleteFailure {
    /// The path as given.
    pub path: String,
    /// Why.
    pub message: String,
}

/// Result of `clip_delete`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct DeleteResult {
    /// Paths moved to the Recycle Bin.
    pub deleted: Vec<String>,
    /// Paths that were not.
    pub failed: Vec<DeleteFailure>,
}

/// The new path of a rename, after validation: `new_name` trimmed and sanitized, in the same
/// folder, with the old extension. Does not touch the file system.
pub fn renamed_path(src: &Path, new_name: &str) -> Result<PathBuf, IpcErrorDto> {
    let trimmed = new_name.trim();
    if trimmed.is_empty() || is_blank_name(trimmed) {
        return Err(err(code::INVALID_NAME, "Name cannot be empty."));
    }
    let stem = sanitize_file_component(trimmed);
    // A name ending in `.part` would turn the clip into a partial file the scan skips.
    if stem.to_lowercase().ends_with(".part") {
        return Err(err(code::INVALID_NAME, "This file name is reserved."));
    }
    let ext = src
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_else(|| "mp4".into());
    Ok(src.with_file_name(format!("{stem}.{ext}")))
}

/// Renames `src` to `dst` (both already validated). `name_taken` if another file has that name.
pub fn rename_file(src: &Path, dst: &Path) -> Result<(), IpcErrorDto> {
    if src == dst {
        return Ok(());
    }
    let same_file = src
        .to_string_lossy()
        .to_lowercase()
        .eq(&dst.to_string_lossy().to_lowercase());
    let taken = || err(code::NAME_TAKEN, "A clip with this name already exists.");
    if !same_file && std::fs::symlink_metadata(dst).is_ok() {
        return Err(taken());
    }
    shell::move_no_replace(src, dst).map_err(|e| match e.raw_os_error() {
        // ERROR_FILE_EXISTS, ERROR_ALREADY_EXISTS
        Some(80 | 183) => taken(),
        _ if e.kind() == std::io::ErrorKind::NotFound => err(
            code::NOT_FOUND,
            format!("{} does not exist.", src.display()),
        ),
        _ => err(code::IO, e.to_string()),
    })
}

impl Library {
    /// `clip_rename(path, new_name)`. Blocking.
    pub fn rename(&self, path: &Path, new_name: &str) -> Result<ClipEntry, IpcErrorDto> {
        let src = library_file(&self.clips_dir(), path)?;
        let dst = renamed_path(&src, new_name)?;
        rename_file(&src, &dst)?;
        self.scan.forget(&src);
        log::info!("renamed {} to {}", src.display(), dst.display());
        self.entry_for(&dst)
            .map_err(|e| err(code::IO, e.to_string()))
    }

    /// The clip id of a library file, for removing its cache files.
    fn clip_id_of(&self, path: &Path) -> Option<String> {
        let meta = std::fs::metadata(path).ok()?;
        let file = FoundFile {
            path: path.to_path_buf(),
            size: meta.len(),
            mtime_ms: mtime_ms(&meta),
        };
        Some(self.scan.get(&file).unwrap_or_else(|| probe(&file)).clip_id)
    }

    /// Removes every cache file of `clip_ids` in a single pass across the cache folders (D-44).
    pub(crate) fn remove_cache_files(&self, clip_ids: &[String]) {
        let n = upkeep::remove_clips_files(&self.paths.cache_dir(), clip_ids);
        if n > 0 {
            log::debug!("removed {n} cache files of {} clip(s)", clip_ids.len());
        }
    }

    /// `clip_delete(paths)`: each file to the Recycle Bin, never deleted for good. Blocking.
    pub fn delete(&self, paths: &[PathBuf]) -> DeleteResult {
        let dir = self.clips_dir();
        let mut result = DeleteResult::default();
        let mut checked = Vec::new();
        for p in paths {
            match library_file(&dir, p) {
                Ok(full) => {
                    let id = self.clip_id_of(&full);
                    checked.push((p.clone(), full, id));
                }
                Err(e) => result.failed.push(DeleteFailure {
                    path: p.to_string_lossy().into_owned(),
                    message: e.message,
                }),
            }
        }
        if checked.is_empty() {
            return result;
        }
        let outcomes = shell::on_sta_thread(move || {
            checked
                .into_iter()
                .map(|(given, full, id)| {
                    let r = shell::recycle(&full);
                    (given, full, id, r)
                })
                .collect::<Vec<_>>()
        });
        match outcomes {
            Ok(list) => {
                let mut deleted_ids = Vec::new();
                for (given, full, id, r) in list {
                    let given = given.to_string_lossy().into_owned();
                    match r {
                        Ok(()) => {
                            log::info!("recycled {}", full.display());
                            self.scan.forget(&full);
                            if let Some(id) = id {
                                deleted_ids.push(id);
                            }
                            result.deleted.push(given);
                        }
                        Err(message) => {
                            log::warn!("not recycled {}: {message}", full.display());
                            result.failed.push(DeleteFailure {
                                path: given,
                                message,
                            });
                        }
                    }
                }
                if !deleted_ids.is_empty() {
                    self.remove_cache_files(&deleted_ids);
                }
            }
            Err(message) => {
                for p in paths {
                    let path = p.to_string_lossy().into_owned();
                    if !result.failed.iter().any(|f| f.path == path) {
                        result.failed.push(DeleteFailure {
                            path,
                            message: message.clone(),
                        });
                    }
                }
            }
        }
        result
    }

    /// `clip_copy_to_clipboard(paths)`: every path must be a library file. Blocking.
    pub fn copy_to_clipboard(&self, owner: isize, paths: &[PathBuf]) -> Result<(), IpcErrorDto> {
        let dir = self.clips_dir();
        let files = paths
            .iter()
            .map(|p| library_file(&dir, p))
            .collect::<Result<Vec<_>, _>>()?;
        if files.is_empty() {
            return Ok(());
        }
        shell::copy_files(owner, &files).map_err(|m| err(code::IO, m))
    }

    /// `library_open_folder()`: `missing` when the clips directory does not exist (nothing is
    /// created). Blocking.
    pub fn open_folder(&self) -> Result<(), IpcErrorDto> {
        let dir = self.clips_dir();
        if !dir.is_dir() {
            return Err(err(
                code::MISSING,
                format!("{} does not exist.", dir.display()),
            ));
        }
        shell::on_sta_thread(move || shell::open_folder(&dir))
            .and_then(|r| r)
            .map_err(|m| err(code::IO, m))
    }
}

/// `clip_reveal(path)`: Explorer with the file selected. Any existing file may be shown (the
/// editor reveals exports, which may lie outside the clips folder); nothing is changed. Blocking.
pub fn reveal(path: &Path) -> Result<(), IpcErrorDto> {
    if !path.is_absolute() || !path.is_file() {
        return Err(err(
            code::NOT_FOUND,
            format!("{} does not exist.", path.display()),
        ));
    }
    let p = path.to_path_buf();
    shell::on_sta_thread(move || shell::reveal(&p))
        .and_then(|r| r)
        .map_err(|m| err(code::IO, m))
}

/// `paths` grouped by their folder, the groups in the order each folder first appears and each
/// group's files in the order given. Folders, and files given twice, compare the way Windows
/// does: ignoring case, component by component.
pub(crate) fn group_by_folder(paths: &[PathBuf]) -> Vec<(PathBuf, Vec<PathBuf>)> {
    let mut groups: Vec<(PathBuf, Vec<PathBuf>)> = Vec::new();
    for p in paths {
        let dir = p.parent().unwrap_or(p);
        match groups.iter_mut().find(|(d, _)| same_dir(d, dir)) {
            Some((_, files)) => {
                if !files.iter().any(|f| same_dir(f, p)) {
                    files.push(p.clone());
                }
            }
            None => groups.push((dir.to_path_buf(), vec![p.clone()])),
        }
    }
    groups
}

/// `clip_reveal_many(paths)`: one Explorer window per folder, with all of that folder's files
/// selected. The same rule as `reveal`: every path must be an existing file, which is checked
/// before anything opens; nothing is changed. An empty list does nothing. Blocking.
pub fn reveal_many(paths: &[PathBuf]) -> Result<(), IpcErrorDto> {
    if let Some(p) = paths.iter().find(|p| !p.is_absolute() || !p.is_file()) {
        return Err(err(
            code::NOT_FOUND,
            format!("{} does not exist.", p.display()),
        ));
    }
    if paths.is_empty() {
        return Ok(());
    }
    let groups = group_by_folder(paths);
    shell::on_sta_thread(move || {
        // Every folder is tried; the first failure is reported.
        let mut first_error = None;
        for (dir, files) in &groups {
            if let Err(e) = shell::reveal_in_folder(dir, files) {
                log::warn!("not shown in Explorer: {} ({e})", dir.display());
                first_error.get_or_insert(e);
            }
        }
        first_error.map_or(Ok(()), Err)
    })
    .and_then(|r| r)
    .map_err(|m| err(code::IO, m))
}
