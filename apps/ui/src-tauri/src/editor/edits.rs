// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

//! The per-clip edit state, `edits\<clip_id>.json` (architecture 14): loaded leniently, saved
//! atomically, and removed when it equals the untouched state.

use yoink_proto::{EditState, Paths};

use super::write_atomic;
use crate::daemon::IpcErrorDto;
use crate::library::{code, err};

/// True if `s` is the untouched state: no trim, no crop, every track at 0 dB, nothing muted or soloed.
pub fn is_default(s: &EditState) -> bool {
    s.trim.is_none()
        && s.crop.is_none()
        && s.tracks
            .iter()
            .all(|t| t.gain_db == 0.0 && !t.muted && !t.solo)
}

/// The saved state of `clip_id`, sanitized. The default when there is no file or it cannot be
/// read or parsed; a damaged file is left where it is (the next save replaces it).
pub fn load(paths: &Paths, clip_id: &str) -> EditState {
    let file = paths.edit_file(clip_id);
    let parsed = match std::fs::read(&file) {
        Ok(bytes) => match serde_json::from_slice::<EditState>(&bytes) {
            Ok(s) => Some(s),
            Err(e) => {
                log::warn!("edits: {} is not an edit state ({e})", file.display());
                None
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            log::warn!("edits: cannot read {} ({e})", file.display());
            None
        }
    };
    let mut s = parsed
        .unwrap_or_else(|| EditState::default_for(clip_id))
        .sanitized();
    s.clip_id = clip_id.to_owned();
    s
}

/// Stores `state` for `clip_id` (sanitized, with that id) and returns what was stored. The
/// untouched state deletes the file instead.
pub fn save(paths: &Paths, clip_id: &str, state: EditState) -> Result<EditState, IpcErrorDto> {
    if clip_id.trim().is_empty() {
        return Err(err("invalid_request", "The clip id is empty."));
    }
    let mut s = state.sanitized();
    s.clip_id = clip_id.to_owned();
    let file = paths.edit_file(clip_id);
    if is_default(&s) {
        match std::fs::remove_file(&file) {
            Ok(()) => log::debug!("edits: {} removed (default state)", file.display()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(err(code::IO, e.to_string())),
        }
        return Ok(s);
    }
    let bytes = serde_json::to_vec_pretty(&s).map_err(|e| err(code::INTERNAL, e.to_string()))?;
    std::fs::create_dir_all(paths.edits_dir()).map_err(|e| err(code::IO, e.to_string()))?;
    write_atomic(&file, &bytes).map_err(|e| err(code::IO, e.to_string()))?;
    Ok(s)
}
