// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Scanning the clips directory: which files are clips, what each one is, and an in-memory cache
//! keyed by (path, size, modified time) so a rescan only reads new or changed files.

use std::collections::{HashMap, HashSet};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use yoink_mp4::TrackKind;
use yoink_proto::ClipMetadata;

use super::guard::{ATTR_HIDDEN, ATTR_REPARSE_POINT, ATTR_SYSTEM, has_mp4_extension, relative_to};
use super::names::{cache_stem, hashed_clip_id, parse_utc_iso_ms, title_for};
use super::upkeep::{LISTED_TOUCH_AGE, mark_used_if_older};
use super::{FilmstripInfo, Library};

/// Files read in parallel by at most this many threads on a rescan.
const READ_THREADS: usize = 4;

/// One clip of the listing (the wire shape of `library_list`).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ClipEntry {
    /// Absolute path.
    pub path: String,
    /// File name with extension.
    pub file_name: String,
    /// From the Yoink metadata; else a stable hash of path, size and modified time.
    pub clip_id: String,
    /// The title rule of ui-spec 5.2 (the file name for an unreadable file).
    pub title: String,
    /// Game name from the metadata.
    pub game: Option<String>,
    /// The user renamed the file.
    pub custom_name: bool,
    /// Unix ms: the metadata's `created_utc`, else the file's modified time.
    pub created_ms: i64,
    /// Duration in seconds.
    pub duration_s: f64,
    /// File size.
    pub bytes: u64,
    /// Video width.
    pub width: u32,
    /// Video height.
    pub height: u32,
    /// Video frame rate.
    pub fps: f64,
    /// Audio track names in file order.
    pub audio_tracks: Vec<String>,
    /// False when `read_clip_info` failed; the numeric fields are then 0.
    pub readable: bool,
    /// The cached thumbnail, if it already exists.
    pub thumb: Option<String>,
    /// The cached filmstrip, if it already exists (an addition to the brief's shape: the page
    /// needs it to scrub on the first hover of a session).
    pub strip: Option<FilmstripInfo>,
}

/// State of the clips directory.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DirState {
    /// Listed.
    Ok,
    /// Does not exist.
    Missing,
    /// Exists but cannot be listed (or is not a folder).
    Unreadable,
}

/// Result of `library_list`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LibraryListing {
    /// The clips directory, absolute.
    pub dir: String,
    /// Whether it could be listed.
    pub state: DirState,
    /// True when `general.clips_dir` is not set.
    pub default_dir: bool,
    /// The OS message when unreadable.
    pub error: Option<String>,
    /// Newest first.
    pub clips: Vec<ClipEntry>,
    /// Sum of `bytes`.
    pub total_bytes: u64,
}

/// A clip file found by the directory walk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundFile {
    /// Absolute path.
    pub path: PathBuf,
    /// Size in bytes.
    pub size: u64,
    /// Modified time, Unix ms.
    pub mtime_ms: i64,
}

/// True for names the library lists: `*.mp4` in any case, but not the daemon's or FFmpeg's
/// partial files (`*.part.mp4`, `*.mp4.part`).
pub fn is_clip_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    has_mp4_extension(name) && !lower.ends_with(".part.mp4") && !lower.ends_with(".mp4.part")
}

fn skipped_attributes(attrs: u32) -> bool {
    attrs & (ATTR_HIDDEN | ATTR_SYSTEM | ATTR_REPARSE_POINT) != 0
}

/// Modified time of `meta` in Unix ms (0 if unavailable).
pub fn mtime_ms(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as i64)
}

/// The clip files of `dir` and of its direct sub-folders. Hidden and system entries and reparse
/// points (links, junctions) are skipped and never followed; so is `exclude` (the exports
/// folder when it lies inside the clips directory). Errors only when `dir` itself cannot be
/// listed; an unreadable sub-folder is skipped.
pub fn walk(dir: &Path, exclude: Option<&Path>) -> std::io::Result<Vec<FoundFile>> {
    let mut out = Vec::new();
    let mut subdirs = Vec::new();
    collect(dir, &mut out, Some(&mut subdirs))?;
    for sub in subdirs {
        if exclude.is_some_and(|x| relative_to(x, &sub).is_some_and(|r| r.is_empty())) {
            continue;
        }
        if let Err(e) = collect(&sub, &mut out, None) {
            log::warn!("library: cannot list {}: {e}", sub.display());
        }
    }
    Ok(out)
}

fn collect(
    dir: &Path,
    out: &mut Vec<FoundFile>,
    mut subdirs: Option<&mut Vec<PathBuf>>,
) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let Ok(entry) = entry else { continue };
        // DirEntry::metadata does not follow links on Windows.
        let Ok(meta) = entry.metadata() else { continue };
        if skipped_attributes(meta.file_attributes()) {
            continue;
        }
        if meta.is_dir() {
            if let Some(s) = subdirs.as_deref_mut() {
                s.push(entry.path());
            }
            continue;
        }
        if !meta.is_file() {
            continue;
        }
        let name = entry.file_name();
        if !is_clip_name(&name.to_string_lossy()) {
            continue;
        }
        out.push(FoundFile {
            path: entry.path(),
            size: meta.len(),
            mtime_ms: mtime_ms(&meta),
        });
    }
    Ok(())
}

/// Reads one clip file into an entry (without `thumb` and `strip`).
pub fn probe(file: &FoundFile) -> ClipEntry {
    let path_str = file.path.to_string_lossy().into_owned();
    let file_name = file
        .path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stem = file
        .path
        .file_stem()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let hashed = || hashed_clip_id(&file.path, file.size, file.mtime_ms);
    match yoink_mp4::read_clip_info(&file.path) {
        Ok(info) => {
            let meta: Option<ClipMetadata> = info
                .meta_json
                .as_deref()
                .and_then(|j| serde_json::from_str(j).ok());
            let game = meta
                .as_ref()
                .and_then(|m| m.game.as_ref())
                .map(|g| g.name.trim().to_owned())
                .filter(|g| !g.is_empty());
            let clip_id = meta
                .as_ref()
                .map(|m| m.clip_id.trim().to_owned())
                .filter(|id| !id.is_empty())
                .unwrap_or_else(hashed);
            let created_ms = meta
                .as_ref()
                .and_then(|m| parse_utc_iso_ms(&m.created_utc))
                .unwrap_or(file.mtime_ms);
            let video = info.tracks.iter().find(|t| t.kind == TrackKind::Video);
            let audio_tracks = info
                .tracks
                .iter()
                .filter(|t| t.kind == TrackKind::Audio)
                .enumerate()
                .map(|(i, t)| {
                    if t.name.trim().is_empty() {
                        format!("Audio {}", i + 1)
                    } else {
                        t.name.clone()
                    }
                })
                .collect();
            let (title, custom_name) = title_for(&stem, game.as_deref());
            ClipEntry {
                path: path_str,
                file_name,
                clip_id,
                title,
                game,
                custom_name,
                created_ms,
                duration_s: if info.duration_s.is_finite() {
                    info.duration_s
                } else {
                    0.0
                },
                bytes: file.size,
                width: video.map_or(0, |v| v.width),
                height: video.map_or(0, |v| v.height),
                fps: if info.fps.is_finite() { info.fps } else { 0.0 },
                audio_tracks,
                readable: true,
                thumb: None,
                strip: None,
            }
        }
        Err(e) => {
            log::debug!(
                "library: {} is not readable as a clip: {e}",
                file.path.display()
            );
            let (_, custom_name) = title_for(&stem, None);
            ClipEntry {
                path: path_str,
                file_name: file_name.clone(),
                clip_id: hashed(),
                title: file_name,
                game: None,
                custom_name,
                created_ms: file.mtime_ms,
                duration_s: 0.0,
                bytes: file.size,
                width: 0,
                height: 0,
                fps: 0.0,
                audio_tracks: Vec::new(),
                readable: false,
                thumb: None,
                strip: None,
            }
        }
    }
}

/// Probes `files` with up to [`READ_THREADS`] threads; results keep the order of `files`.
fn probe_all(files: &[FoundFile]) -> Vec<ClipEntry> {
    if files.len() < 2 {
        return files.iter().map(probe).collect();
    }
    let next = AtomicUsize::new(0);
    let slots: Vec<Mutex<Option<ClipEntry>>> = files.iter().map(|_| Mutex::new(None)).collect();
    std::thread::scope(|s| {
        for _ in 0..READ_THREADS.min(files.len()) {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(f) = files.get(i) else { break };
                    let e = probe(f);
                    *slots[i].lock().unwrap_or_else(|p| p.into_inner()) = Some(e);
                }
            });
        }
    });
    slots
        .into_iter()
        .zip(files)
        .map(|(m, f)| {
            m.into_inner()
                .unwrap_or_else(|p| p.into_inner())
                .unwrap_or_else(|| probe(f))
        })
        .collect()
}

struct Cached {
    size: u64,
    mtime_ms: i64,
    entry: ClipEntry,
}

/// Entries of the last scan by path.
#[derive(Default)]
pub struct ScanCache {
    entries: Mutex<HashMap<PathBuf, Cached>>,
    /// Serialises scans (focus, `clip.saved` and an explicit refresh can arrive together).
    pub(super) running: tokio::sync::Mutex<()>,
    /// Files read by `read_clip_info` since start (tests check that a rescan reads nothing).
    probes: AtomicUsize,
}

impl ScanCache {
    /// The cached entry of `file` if its size and time still match.
    pub fn get(&self, file: &FoundFile) -> Option<ClipEntry> {
        let map = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        map.get(&file.path)
            .filter(|c| c.size == file.size && c.mtime_ms == file.mtime_ms)
            .map(|c| c.entry.clone())
    }

    /// Files read since start.
    #[cfg(test)]
    pub fn probes(&self) -> usize {
        self.probes.load(Ordering::Relaxed)
    }

    /// Entries for `files`, reading only those that are new or changed, and forgetting every
    /// path not in `files` when `complete` (a full scan).
    pub fn resolve(&self, files: &[FoundFile], complete: bool) -> Vec<ClipEntry> {
        let mut out: Vec<Option<ClipEntry>> = files.iter().map(|f| self.get(f)).collect();
        let misses: Vec<FoundFile> = files
            .iter()
            .zip(&out)
            .filter(|(_, e)| e.is_none())
            .map(|(f, _)| f.clone())
            .collect();
        self.probes.fetch_add(misses.len(), Ordering::Relaxed);
        let mut read = probe_all(&misses).into_iter();
        let mut map = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if complete {
            let keep: HashSet<&PathBuf> = files.iter().map(|f| &f.path).collect();
            map.retain(|p, _| keep.contains(p));
        }
        for (slot, f) in out.iter_mut().zip(files) {
            if slot.is_none()
                && let Some(e) = read.next()
            {
                map.insert(
                    f.path.clone(),
                    Cached {
                        size: f.size,
                        mtime_ms: f.mtime_ms,
                        entry: e.clone(),
                    },
                );
                *slot = Some(e);
            }
        }
        out.into_iter().flatten().collect()
    }

    /// Remembers a filmstrip found for an entry, so later scans need not read its JSON again.
    pub fn set_strip(&self, path: &Path, strip: &FilmstripInfo) {
        let mut map = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(c) = map.get_mut(path) {
            c.entry.strip = Some(strip.clone());
        }
    }

    /// Forgets one path (after a delete or rename).
    pub fn forget(&self, path: &Path) {
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(path);
    }
}

/// File names in `dir` with their modification times (empty if it cannot be listed).
fn names_in(dir: &Path) -> HashMap<String, Option<SystemTime>> {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| {
                    let modified = e.metadata().and_then(|m| m.modified()).ok();
                    (e.file_name().to_string_lossy().into_owned(), modified)
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Reads a cached filmstrip description, if its sprite and JSON both exist.
pub fn read_strip(strips_dir: &Path, stem: &str) -> Option<FilmstripInfo> {
    let json = strips_dir.join(format!("{stem}.json"));
    let jpg = strips_dir.join(format!("{stem}.jpg"));
    if !jpg.is_file() {
        return None;
    }
    let bytes = std::fs::read(&json).ok()?;
    let mut info: FilmstripInfo = serde_json::from_slice(&bytes).ok()?;
    info.path = jpg.to_string_lossy().into_owned();
    (info.tiles > 0 && info.tile_width > 0 && info.tile_height > 0).then_some(info)
}

impl Library {
    /// Lists the clips directory (blocking: call from a worker thread).
    #[cfg(test)]
    pub fn list(&self) -> LibraryListing {
        self.list_keyed().0
    }

    /// Lists the clips directory, with the cache stems of the listed clips (the cache files that
    /// belong to a clip; empty unless the folder was listed). Blocking.
    pub fn list_keyed(&self) -> (LibraryListing, HashSet<String>) {
        let mut keys = HashSet::new();
        let listing = self.list_into(&mut keys);
        (listing, keys)
    }

    fn list_into(&self, keys: &mut HashSet<String>) -> LibraryListing {
        let settings = self.settings();
        let dir = self.paths.clips_dir(&settings);
        let default_dir = settings
            .general
            .clips_dir
            .as_deref()
            .is_none_or(|d| d.trim().is_empty());
        let export = self.paths.export_dir(&settings);
        let mut listing = LibraryListing {
            dir: dir.to_string_lossy().into_owned(),
            state: DirState::Ok,
            default_dir,
            error: None,
            clips: Vec::new(),
            total_bytes: 0,
        };
        match std::fs::metadata(&dir) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                listing.state = DirState::Missing;
                return listing;
            }
            Err(e) => {
                listing.state = DirState::Unreadable;
                listing.error = Some(e.to_string());
                return listing;
            }
            Ok(m) if !m.is_dir() => {
                listing.state = DirState::Unreadable;
                listing.error = Some("The path is not a folder.".into());
                return listing;
            }
            Ok(_) => {}
        }
        let files = match walk(&dir, Some(&export)) {
            Ok(f) => f,
            Err(e) => {
                listing.state = DirState::Unreadable;
                listing.error = Some(e.to_string());
                return listing;
            }
        };
        let mut clips = self.scan.resolve(&files, true);
        self.attach_cache_files(&mut clips, &files);
        let by_path: HashMap<&str, &FoundFile> = files
            .iter()
            .filter_map(|f| f.path.to_str().map(|p| (p, f)))
            .collect();
        keys.extend(clips.iter().filter_map(|c| {
            by_path
                .get(c.path.as_str())
                .map(|f| cache_stem(&c.clip_id, f.size, f.mtime_ms))
        }));
        clips.sort_by(|a, b| {
            b.created_ms
                .cmp(&a.created_ms)
                .then_with(|| a.path.cmp(&b.path))
        });
        listing.total_bytes = clips.iter().map(|c| c.bytes).sum();
        listing.clips = clips;
        listing
    }

    /// Fills `thumb` and `strip` from the cache folders (one directory listing each).
    fn attach_cache_files(&self, clips: &mut [ClipEntry], files: &[FoundFile]) {
        let thumbs_dir = self.paths.thumbs_dir();
        let strips_dir = self.paths.strips_dir();
        let thumbs = names_in(&thumbs_dir);
        let strips = names_in(&strips_dir);
        let by_path: HashMap<&str, &FoundFile> = files
            .iter()
            .filter_map(|f| f.path.to_str().map(|p| (p, f)))
            .collect();
        for c in clips.iter_mut() {
            let Some(f) = by_path.get(c.path.as_str()) else {
                continue;
            };
            if !c.readable {
                continue;
            }
            let stem = cache_stem(&c.clip_id, f.size, f.mtime_ms);
            let jpg = format!("{stem}.jpg");
            let json = format!("{stem}.json");
            // The page shows these files straight from the listing, so being listed is a use
            // (D-44); the time is set at most once per `LISTED_TOUCH_AGE`.
            for (dir, names, name) in [
                (&thumbs_dir, &thumbs, &jpg),
                (&strips_dir, &strips, &jpg),
                (&strips_dir, &strips, &json),
            ] {
                if let Some(modified) = names.get(name) {
                    mark_used_if_older(&dir.join(name), *modified, LISTED_TOUCH_AGE);
                }
            }
            c.thumb = thumbs
                .contains_key(&jpg)
                .then(|| thumbs_dir.join(&jpg).to_string_lossy().into_owned());
            if strips.contains_key(&jpg) && strips.contains_key(&json) {
                if c.strip.is_none() {
                    c.strip = read_strip(&strips_dir, &stem);
                    if let Some(s) = &c.strip {
                        self.scan.set_strip(&f.path, s);
                    }
                }
            } else {
                c.strip = None;
            }
        }
    }

    /// The entry of one file now (after a rename), with its cache files.
    pub fn entry_for(&self, path: &Path) -> std::io::Result<ClipEntry> {
        let meta = std::fs::metadata(path)?;
        let file = FoundFile {
            path: path.to_path_buf(),
            size: meta.len(),
            mtime_ms: mtime_ms(&meta),
        };
        let mut v = self.scan.resolve(std::slice::from_ref(&file), false);
        self.attach_cache_files(&mut v, std::slice::from_ref(&file));
        v.pop()
            .ok_or_else(|| std::io::Error::other("the file could not be read"))
    }
}
