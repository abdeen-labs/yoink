// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The path guard of the file operations: rename, delete and copy accept only clip files inside
//! the clips directory, exactly where the scan finds them. Nothing else can be reached.

use std::os::windows::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

use crate::daemon::IpcErrorDto;
use crate::library::{code, err};

/// `FILE_ATTRIBUTE_REPARSE_POINT`.
pub(crate) const ATTR_REPARSE_POINT: u32 = 0x400;
/// `FILE_ATTRIBUTE_HIDDEN`.
pub(crate) const ATTR_HIDDEN: u32 = 0x2;
/// `FILE_ATTRIBUTE_SYSTEM`.
pub(crate) const ATTR_SYSTEM: u32 = 0x4;

fn outside(path: &Path) -> IpcErrorDto {
    err(
        code::OUTSIDE_LIBRARY,
        format!("{} is not a clip in the clips folder.", path.display()),
    )
}

/// Lower-cased text of a path component, for case-insensitive comparison (Windows paths are
/// case-insensitive).
fn fold(c: &Component<'_>) -> String {
    c.as_os_str().to_string_lossy().to_lowercase()
}

/// True if `name` ends in `.mp4`, ignoring case.
pub(crate) fn has_mp4_extension(name: &str) -> bool {
    name.len() > 4
        && name.is_char_boundary(name.len() - 4)
        && name[name.len() - 4..].eq_ignore_ascii_case(".mp4")
}

/// The part of `path` below `dir`, compared component by component and ignoring case, or `None`
/// if `path` is not below `dir`. Both must be absolute; `.` and `..` anywhere in `path` make it
/// `None`.
pub(crate) fn relative_to(dir: &Path, path: &Path) -> Option<Vec<String>> {
    if !path.is_absolute() || !dir.is_absolute() {
        return None;
    }
    let mut pc = path.components();
    for d in dir.components() {
        if matches!(d, Component::CurDir) {
            continue;
        }
        let p = pc.next()?;
        if matches!(p, Component::CurDir | Component::ParentDir) || fold(&p) != fold(&d) {
            return None;
        }
    }
    let mut rest = Vec::new();
    for c in pc {
        match c {
            Component::Normal(s) => rest.push(s.to_string_lossy().into_owned()),
            _ => return None,
        }
    }
    Some(rest)
}

/// Checks that `path` names a clip file of the library: an absolute path inside `clips_dir`, at
/// most one folder deep (where the scan looks), ending in `.mp4`, without `.`/`..`, alternate
/// data streams or reparse points on the way, and an existing regular file. Returns the path
/// rebuilt under `clips_dir`.
///
/// Errors: `outside_library` for anything that is not such a path (a directory included);
/// `not_found` when the path is well-formed but nothing is there.
pub fn library_file(clips_dir: &Path, path: &Path) -> Result<PathBuf, IpcErrorDto> {
    let rest = relative_to(clips_dir, path).ok_or_else(|| outside(path))?;
    if rest.is_empty() || rest.len() > 2 {
        return Err(outside(path));
    }
    if rest.iter().any(|c| c.contains(':') || c.trim().is_empty()) {
        return Err(outside(path));
    }
    let name = rest.last().map(String::as_str).unwrap_or_default();
    if !has_mp4_extension(name) {
        return Err(outside(path));
    }
    let mut full = clips_dir.to_path_buf();
    for (i, c) in rest.iter().enumerate() {
        full.push(c);
        let meta = match std::fs::symlink_metadata(&full) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(err(
                    code::NOT_FOUND,
                    format!("{} does not exist.", path.display()),
                ));
            }
            Err(e) => return Err(err(code::IO, e.to_string())),
        };
        if meta.file_attributes() & ATTR_REPARSE_POINT != 0 {
            return Err(outside(path));
        }
        let last = i + 1 == rest.len();
        if (last && !meta.is_file()) || (!last && !meta.is_dir()) {
            return Err(outside(path));
        }
    }
    Ok(full)
}
