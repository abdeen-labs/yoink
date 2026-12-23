// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

//! The copies made for sharing (D-61): `cache\shared\<clip name>.mp4`, put on the clipboard so
//! they can be pasted into a chat. The clipboard holds only the path, and a chat program reads
//! the file when it is pasted or sent, so a copy has to outlive the job that made it. It is kept
//! for a day, then removed: when the window starts (the cache upkeep) and before the next copy is
//! made.

use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::library::guard::has_mp4_extension;
use crate::library::upkeep::{remove_verified_file, verify_real_dir};

/// How long a copy is kept.
pub const KEEP: Duration = Duration::from_secs(24 * 60 * 60);

/// Removes the MP4 files directly in `dir` that are older than [`KEEP`] (finished copies, and
/// what a job that was killed left behind). Folders, links and other files stay. Returns the
/// number removed; a missing folder is fine.
pub fn prune(dir: &Path, now: SystemTime) -> usize {
    if verify_real_dir(dir, dir).is_err() {
        return 0;
    }
    let (Ok(root), Ok(entries)) = (std::fs::canonicalize(dir), std::fs::read_dir(dir)) else {
        return 0;
    };
    let mut n = 0;
    for e in entries.filter_map(Result::ok) {
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| now.duration_since(t).is_ok_and(|age| age > KEEP));
        if !old || !has_mp4_extension(&e.file_name().to_string_lossy()) {
            continue;
        }
        match remove_verified_file(&root, &e.path()) {
            Ok(_) => n += 1,
            // Still being uploaded, for example: the next time.
            Err(err) => log::debug!("shared copy {} not removed: {err}", e.path().display()),
        }
    }
    if n > 0 {
        log::info!("removed {n} shared copies older than a day");
    }
    n
}
