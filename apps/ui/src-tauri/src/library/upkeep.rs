// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

//! Cache upkeep (architecture 14.1, D-44). Everything under `cache\` can be made again from the
//! clips, so it is pruned, never backed up:
//!
//! - once per start of the window, after the first listing in which the clips folder was
//!   readable, a pass on a background thread at background priority deletes the files that
//!   belong to no listed clip and are older than a day, then, while the cache is above 1 GiB,
//!   the least recently used files until it is below 800 MiB;
//! - the same pass first removes the copies made for sharing that are older than a day
//!   ([`crate::export::shared`]), which belong to no cache kind and do not count toward the cap;
//! - deleting a clip in the library removes its cache files at once ([`remove_clip_files`]).
//!
//! "Used" is the file's modification time: every place that serves a cached file calls
//! [`mark_used`], which sets the time without rewriting the file. The pass waits while an FFmpeg
//! child of the window runs (the thumbnail, filmstrip, preview-audio and peaks jobs hold the
//! library's FFmpeg permits; an export has its own slot) and checks again before every deletion.
//!
//! Only files inside the profile's cache directory are ever deleted, and only names that
//! [`parse_cache_name`] recognizes; every path is checked by [`remove_in_cache`] first. `edits\`,
//! `logs\`, `settings.json`, the clips and the exports are outside that directory.

use std::collections::HashSet;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use super::Library;
use super::guard::{ATTR_REPARSE_POINT, relative_to};
use super::names::{CacheKind, parse_cache_name, safe_id};
use super::scan::DirState;
use crate::export::shared;

/// The pass's limits (D-44).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// A file of no listed clip is deleted once it is older than this.
    pub orphan_age: Duration,
    /// Above this many bytes the least recently used files go ...
    pub cap: u64,
    /// ... until the cache is below this.
    pub target: u64,
}

/// One day, 1 GiB, 800 MiB.
pub const LIMITS: Limits = Limits {
    orphan_age: Duration::from_secs(24 * 60 * 60),
    cap: 1 << 30,
    target: 800 << 20,
};

/// How long the pass waits before looking again while FFmpeg is busy.
const BUSY_RETRY: Duration = Duration::from_secs(30);

/// A listed file uses its cache files; their time is set again at most this often by listings.
pub const LISTED_TOUCH_AGE: Duration = Duration::from_secs(60 * 60);

/// `FILE_WRITE_ATTRIBUTES`: enough to set a file's times, without read or write access to it.
const FILE_WRITE_ATTRIBUTES: u32 = 0x100;

/// One entry of a cache folder, as the pass found it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CacheFile {
    /// Relative to the cache directory (`thumbs\<name>`).
    pub rel: PathBuf,
    /// Size in bytes.
    pub size: u64,
    /// Modification time (the last use).
    pub modified: SystemTime,
    /// A folder (or a link): never deleted.
    pub is_dir: bool,
}

/// What [`decide`] chose.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Decision {
    /// Files to delete, relative to the cache directory: orphans first, then by last use.
    pub delete: Vec<PathBuf>,
    /// Their bytes.
    pub bytes: u64,
    /// Bytes of the cache files that stay.
    pub left: u64,
}

/// The stem of a cache file given relative to the cache directory (`<kind>\<name>`), or `None`
/// for anything that is not a cache file.
fn cache_stem_of(rel: &Path) -> Option<String> {
    let mut parts = rel.components();
    let (Some(dir), Some(name), None) = (parts.next(), parts.next(), parts.next()) else {
        return None;
    };
    let kind = CacheKind::from_dir_name(&dir.as_os_str().to_string_lossy())?;
    let name = name.as_os_str().to_string_lossy();
    parse_cache_name(kind, &name).map(|n| n.stem.to_owned())
}

/// The decision of the pass, without touching the disk: `files` is what the cache folders hold,
/// `live` the cache stems of the clips of the listing. Folders and names that are not cache
/// files (unknown names, the `*.part.*` and `*.tmp` files of a job in progress) stay.
pub fn decide(
    files: &[CacheFile],
    live: &HashSet<String>,
    now: SystemTime,
    limits: Limits,
) -> Decision {
    let mut out = Decision::default();
    let mut kept: Vec<&CacheFile> = Vec::new();
    for f in files.iter().filter(|f| !f.is_dir) {
        let Some(stem) = cache_stem_of(&f.rel) else {
            continue;
        };
        let old = now
            .duration_since(f.modified)
            .is_ok_and(|age| age > limits.orphan_age);
        if old && !live.contains(&stem) {
            out.delete.push(f.rel.clone());
            out.bytes += f.size;
        } else {
            kept.push(f);
        }
    }
    let mut total: u64 = kept.iter().map(|f| f.size).sum();
    if total > limits.cap {
        kept.sort_by(|a, b| a.modified.cmp(&b.modified).then_with(|| a.rel.cmp(&b.rel)));
        for f in kept {
            if total < limits.target {
                break;
            }
            out.delete.push(f.rel.clone());
            out.bytes += f.size;
            total -= f.size;
        }
    }
    out.left = total;
    out
}

/// Once-per-process state of the pass, plus stale listed cache paths waiting to be touched off
/// the `library_list` critical path.
#[derive(Default)]
pub struct Upkeep {
    claimed: AtomicBool,
    pending_touches: Mutex<Vec<PathBuf>>,
}

impl Upkeep {
    /// True exactly once per process, for the first listing in which the clips folder was read:
    /// a missing or unreadable folder says nothing about which cache files are orphans.
    pub fn claim(&self, state: DirState) -> bool {
        state == DirState::Ok && !self.claimed.swap(true, Ordering::SeqCst)
    }

    /// Queues stale cache files seen during `library_list` to have their mtime updated off the
    /// listing critical path (guaranteed to finish before `upkeep::prune` runs).
    pub fn queue_touches(&self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let mut q = self
            .pending_touches
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        q.extend(paths);
    }

    fn take_touches(&self) -> Vec<PathBuf> {
        let mut q = self
            .pending_touches
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *q)
    }
}

/// Is any FFmpeg child of the window running? Checked before the pass and before each deletion.
pub type BusyCheck = Arc<dyn Fn() -> bool + Send + Sync>;

/// Called after every `library_list`: starts the pass on its own thread the first time the
/// clips folder was readable. Never blocks. Returns whether a pass was started.
pub fn after_listing(
    lib: &Arc<Library>,
    state: DirState,
    live: HashSet<String>,
    export_busy: BusyCheck,
) -> bool {
    let touches = lib.upkeep.take_touches();
    if !lib.upkeep.claim(state) {
        if !touches.is_empty() {
            let _ = std::thread::Builder::new()
                .name("yoink-cache-touch".into())
                .spawn(move || {
                    background_priority();
                    for p in touches {
                        mark_used(&p);
                    }
                });
        }
        return false;
    }
    let lib = Arc::clone(lib);
    let busy: BusyCheck = {
        let lib = Arc::clone(&lib);
        Arc::new(move || lib.media.ffmpeg_jobs_running() || export_busy())
    };
    let spawned = std::thread::Builder::new()
        .name("yoink-cache-upkeep".into())
        .spawn(move || {
            background_priority();
            // Touch listed cache files before pruning so LRU order reflects the current listing.
            for p in touches {
                mark_used(&p);
            }
            shared::prune(&lib.paths.shared_dir(), SystemTime::now());
            run_pass(&lib.paths.cache_dir(), &live, &busy, BUSY_RETRY);
        });
    if let Err(e) = spawned {
        log::warn!("cache upkeep: cannot start its thread: {e}");
    }
    true
}

/// Lowers the calling thread to background mode (lower CPU, I/O and memory priority).
fn background_priority() {
    use windows::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN,
    };
    // SAFETY: the pseudo handle of the calling thread is always valid.
    if let Err(e) = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) } {
        log::debug!("cache upkeep: background mode not set: {e}");
    }
}

/// Totals of a pass.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Files deleted.
    pub files: u64,
    /// Their bytes.
    pub bytes: u64,
    /// Bytes still in the cache folders (cache files and anything else there).
    pub left: u64,
}

/// The pass, blocking: waits while `busy`, prunes, and starts again from a fresh look at the
/// folders when FFmpeg starts in the middle. Logs one line.
pub fn run_pass(cache_dir: &Path, live: &HashSet<String>, busy: &BusyCheck, retry: Duration) {
    let mut total = Report::default();
    loop {
        if busy() {
            std::thread::sleep(retry);
            continue;
        }
        let (r, finished) = prune(cache_dir, live, SystemTime::now(), LIMITS, busy);
        total.files += r.files;
        total.bytes += r.bytes;
        total.left = r.left;
        if finished {
            break;
        }
        std::thread::sleep(retry);
    }
    log::info!(
        "cache upkeep: {} files removed, {} bytes removed, {} bytes left",
        total.files,
        total.bytes,
        total.left
    );
}

/// One look at the cache: lists it, decides and deletes. Returns the totals and `false` when it
/// stopped early because FFmpeg started.
pub fn prune(
    cache_dir: &Path,
    live: &HashSet<String>,
    now: SystemTime,
    limits: Limits,
    busy: &BusyCheck,
) -> (Report, bool) {
    let files = list_cache(cache_dir);
    let all: u64 = files.iter().filter(|f| !f.is_dir).map(|f| f.size).sum();
    let decision = decide(&files, live, now, limits);
    let mut report = Report {
        left: all,
        ..Report::default()
    };
    for rel in &decision.delete {
        if busy() {
            return (report, false);
        }
        match remove_in_cache(cache_dir, &cache_dir.join(rel)) {
            Ok(n) => {
                report.files += 1;
                report.bytes += n;
                report.left = report.left.saturating_sub(n);
            }
            Err(e) => log::debug!("cache upkeep: {} not removed: {e}", rel.display()),
        }
    }
    (report, true)
}

/// The entries of the four cache folders (not their sub-folders). Links and reparse points are
/// listed as folders, so they are never deleted.
pub fn list_cache(cache_dir: &Path) -> Vec<CacheFile> {
    let mut out = Vec::new();
    for kind in CacheKind::ALL {
        let Ok(rd) = std::fs::read_dir(cache_dir.join(kind.dir_name())) else {
            continue;
        };
        for e in rd.filter_map(Result::ok) {
            // DirEntry::metadata does not follow links on Windows.
            let Ok(meta) = e.metadata() else { continue };
            let link = meta.file_attributes() & ATTR_REPARSE_POINT != 0 || meta.is_symlink();
            out.push(CacheFile {
                rel: Path::new(kind.dir_name()).join(e.file_name()),
                size: if meta.is_file() { meta.len() } else { 0 },
                modified: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                is_dir: link || !meta.is_file(),
            });
        }
    }
    out
}

fn refused(path: &Path, why: &str) -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::PermissionDenied,
        format!("{} is not a cache file ({why})", path.display()),
    )
}

/// Verifies that `dir` is a real directory (not a symlink or reparse point).
pub(crate) fn verify_real_dir(dir: &Path, target: &Path) -> std::io::Result<()> {
    let m = std::fs::symlink_metadata(dir)?;
    if m.file_attributes() & ATTR_REPARSE_POINT != 0 || !m.is_dir() {
        return Err(refused(target, "a link on the way"));
    }
    Ok(())
}

/// Deletes `file` after checking it is a regular non-reparse file whose canonical path lies under
/// the already-canonicalized `root`.
pub(crate) fn remove_verified_file(root: &Path, file: &Path) -> std::io::Result<u64> {
    let meta = std::fs::symlink_metadata(file)?;
    if meta.file_attributes() & ATTR_REPARSE_POINT != 0 || !meta.is_file() {
        return Err(refused(file, "not a regular file"));
    }
    let real = std::fs::canonicalize(file)?;
    if !real.starts_with(root) {
        return Err(refused(file, "resolves outside the cache"));
    }
    std::fs::remove_file(file)?;
    Ok(meta.len())
}

/// Deletes one cache file and returns its size, after checking that `path` is
/// `<cache_dir>\<kind>\<cache file name>` with no `.`/`..`, no link or reparse point on the way
/// and the same place once resolved. Anything else is refused.
pub fn remove_in_cache(cache_dir: &Path, path: &Path) -> std::io::Result<u64> {
    let rest = relative_to(cache_dir, path).ok_or_else(|| refused(path, "outside the cache"))?;
    let [dir, name] = rest.as_slice() else {
        return Err(refused(path, "not in a cache folder"));
    };
    let kind = CacheKind::from_dir_name(dir).ok_or_else(|| refused(path, "unknown folder"))?;
    if parse_cache_name(kind, name).is_none() || name.contains(':') {
        return Err(refused(path, "not a cache file name"));
    }
    let kind_dir = cache_dir.join(kind.dir_name());
    verify_real_dir(cache_dir, path)?;
    verify_real_dir(&kind_dir, path)?;
    let root = std::fs::canonicalize(cache_dir)?;
    remove_verified_file(&root, &kind_dir.join(name))
}

/// Removes every cache file belonging to any of `clip_ids` in a single pass over the four cache
/// folders, hoisting directory and `canonicalize(cache_dir)` checks out of the per-file loop.
pub fn remove_clips_files<S: AsRef<str>>(cache_dir: &Path, clip_ids: &[S]) -> usize {
    if clip_ids.is_empty() {
        return 0;
    }
    let wanted: HashSet<String> = clip_ids.iter().map(|id| safe_id(id.as_ref())).collect();
    if verify_real_dir(cache_dir, cache_dir).is_err() {
        return 0;
    }
    let Ok(root) = std::fs::canonicalize(cache_dir) else {
        return 0;
    };
    let mut n = 0;
    for kind in CacheKind::ALL {
        let kind_dir = cache_dir.join(kind.dir_name());
        if verify_real_dir(&kind_dir, &kind_dir).is_err() {
            continue;
        }
        let Ok(rd) = std::fs::read_dir(&kind_dir) else {
            continue;
        };
        for e in rd.filter_map(Result::ok) {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.contains(':') {
                continue;
            }
            let Some(parsed) = parse_cache_name(kind, &name) else {
                continue;
            };
            if !wanted.contains(parsed.id) {
                continue;
            }
            match remove_verified_file(&root, &kind_dir.join(&name)) {
                Ok(_) => n += 1,
                Err(err) => log::debug!("cache file {name} not removed: {err}"),
            }
        }
    }
    n
}

/// Removes every cache file of `clip_id` (all four kinds, any size and time). Returns the number
/// removed.
#[cfg(test)]
pub fn remove_clip_files(cache_dir: &Path, clip_id: &str) -> usize {
    remove_clips_files(cache_dir, &[clip_id])
}

/// Marks a cached file as used now by setting its modification time (the file is opened for
/// attribute access only, never rewritten). Best effort.
pub fn mark_used(path: &Path) {
    let r = std::fs::OpenOptions::new()
        .access_mode(FILE_WRITE_ATTRIBUTES)
        .open(path)
        .and_then(|f| f.set_modified(SystemTime::now()));
    if let Err(e) = r {
        log::trace!("cache: time of {} not set: {e}", path.display());
    }
}

/// [`mark_used`] when the file was last used longer than `age` ago (listings, which run on every
/// focus of the window, touch each file at most that often).
pub fn mark_used_if_older(path: &Path, modified: Option<SystemTime>, age: Duration) {
    let stale = modified.is_none_or(|m| SystemTime::now().duration_since(m).is_ok_and(|d| d > age));
    if stale {
        mark_used(path);
    }
}

#[cfg(test)]
mod tests;
