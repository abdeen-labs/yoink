// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Thumbnails and filmstrips made with FFmpeg, cached under `cache\thumbs` and `cache\strips`.
//!
//! FFmpeg is detected once and the result (also a failure) is kept until `ffmpeg_recheck` asks
//! for a new detection. At most two FFmpeg children run at a time for thumbnails and
//! filmstrips together, and a request for an image that is already being made waits for that job
//! instead of starting another.

use std::collections::HashMap;
use std::hash::Hash;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tokio::sync::{OnceCell, Semaphore, SemaphorePermit};
use yoink_export::{ExportError, FfmpegCaps, FfmpegSource};

use super::guard::has_mp4_extension;
use super::names::cache_stem;
use super::scan::{FoundFile, mtime_ms, probe_with_info, read_strip};
use super::upkeep::mark_used;
use super::{FilmstripInfo, Library, code, err};
use crate::daemon::IpcErrorDto;

/// Maximum FFmpeg children across all media tools (editor audio/peaks/filmstrip + thumbnails).
const MAX_FFMPEG: usize = 4;
/// Maximum concurrent FFmpeg children for background library thumbnails, keeping at least two
/// uncontended slots immediately available for interactive editor operations.
const MAX_THUMB_FFMPEG: usize = 2;
/// Thumbnail: the frame at 1 s, 480 px wide (architecture 14).
const THUMB_AT_S: f64 = 1.0;
const THUMB_WIDTH: u32 = 480;
/// Filmstrip: at most 30 tiles, 72 px high.
const STRIP_MAX_TILES: u32 = 30;
const STRIP_TILE_HEIGHT: u32 = 72;

/// Result of `ffmpeg_status()`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FfmpegStatus {
    /// A usable FFmpeg was found.
    pub found: bool,
    /// Its full path.
    pub path: Option<String>,
    /// Version string from `-version`.
    pub version: Option<String>,
    /// `setting`, `bundled` or `path`.
    pub source: Option<String>,
    /// The H.264 encoders the export can use, in preference order.
    pub encoders: Vec<String>,
    /// Why none was found, or why the one found cannot be used.
    pub error: Option<String>,
}

type Shared<T> = Arc<OnceCell<Result<T, IpcErrorDto>>>;

/// Jobs in flight by output path; each runs once and every waiter gets its result.
pub(crate) struct InFlight<K, T> {
    jobs: Mutex<HashMap<K, Shared<T>>>,
}

impl<K, T> Default for InFlight<K, T> {
    fn default() -> Self {
        InFlight {
            jobs: Mutex::new(HashMap::new()),
        }
    }
}

impl<K: Eq + Hash + Clone, T: Clone> InFlight<K, T> {
    /// Runs `make` for `key` unless a job for `key` is already running, in which case its result
    /// is awaited instead.
    pub(crate) async fn run<F, Fut>(&self, key: K, make: F) -> Result<T, IpcErrorDto>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<T, IpcErrorDto>>,
    {
        let cell: Shared<T> = {
            let mut jobs = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
            jobs.entry(key.clone()).or_default().clone()
        };
        let result = cell.get_or_init(make).await.clone();
        let mut jobs = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        if jobs.get(&key).is_some_and(|c| Arc::ptr_eq(c, &cell)) {
            jobs.remove(&key);
        }
        result
    }
}

/// A value made once on first use and kept until [`Detection::forget`]. Callers that were
/// already waiting for a detection when it was forgotten still get that detection's result.
pub(crate) struct Detection<T> {
    cell: Mutex<Arc<OnceCell<T>>>,
}

impl<T> Default for Detection<T> {
    fn default() -> Self {
        Detection {
            cell: Mutex::new(Arc::new(OnceCell::new())),
        }
    }
}

impl<T: Clone> Detection<T> {
    fn current(&self) -> Arc<OnceCell<T>> {
        Arc::clone(&self.cell.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// The kept value, made by `make` if there is none.
    pub(crate) async fn get_or_init<F, Fut>(&self, make: F) -> T
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = T>,
    {
        self.current().get_or_init(make).await.clone()
    }

    /// The kept value, if one was made.
    #[cfg(test)]
    pub(crate) fn cached(&self) -> Option<T> {
        self.current().get().cloned()
    }

    /// Drops the kept value; the next use makes a new one.
    pub(crate) fn forget(&self) {
        *self.cell.lock().unwrap_or_else(|e| e.into_inner()) = Arc::new(OnceCell::new());
    }
}

/// FFmpeg state of the library.
#[derive(Default)]
pub struct Media {
    pub(crate) permits: FfmpegPermits,
    pub(crate) ffmpeg: Detection<Result<FfmpegCaps, IpcErrorDto>>,
    thumbs: InFlight<PathBuf, PathBuf>,
    strips: InFlight<PathBuf, FilmstripInfo>,
    /// FFmpeg tool runs since start (tests check that cached images are reused).
    runs: AtomicU64,
}

pub(crate) struct FfmpegPermits {
    all: Semaphore,
    thumbs: Semaphore,
    active: AtomicUsize,
}

impl Default for FfmpegPermits {
    fn default() -> Self {
        FfmpegPermits {
            all: Semaphore::new(MAX_FFMPEG),
            thumbs: Semaphore::new(MAX_THUMB_FFMPEG),
            active: AtomicUsize::new(0),
        }
    }
}

pub(crate) struct FfmpegPermit<'a> {
    _all: SemaphorePermit<'a>,
    _thumb: Option<SemaphorePermit<'a>>,
    active: &'a AtomicUsize,
}

impl Drop for FfmpegPermit<'_> {
    fn drop(&mut self) {
        self.active.fetch_sub(1, Ordering::Release);
    }
}

impl FfmpegPermits {
    /// Acquires a permit for an interactive editor/filmstrip job (up to `MAX_FFMPEG` concurrent).
    pub(crate) async fn acquire_editor(&self) -> Result<FfmpegPermit<'_>, IpcErrorDto> {
        let all = self
            .all
            .acquire()
            .await
            .map_err(|e| err(code::INTERNAL, e.to_string()))?;
        self.active.fetch_add(1, Ordering::AcqRel);
        Ok(FfmpegPermit {
            _all: all,
            _thumb: None,
            active: &self.active,
        })
    }

    /// Acquires a permit for a background thumbnail job (capped at `MAX_THUMB_FFMPEG` so editor
    /// work always has immediate permits).
    pub(crate) async fn acquire_thumb(&self) -> Result<FfmpegPermit<'_>, IpcErrorDto> {
        let thumb = self
            .thumbs
            .acquire()
            .await
            .map_err(|e| err(code::INTERNAL, e.to_string()))?;
        let all = self
            .all
            .acquire()
            .await
            .map_err(|e| err(code::INTERNAL, e.to_string()))?;
        self.active.fetch_add(1, Ordering::AcqRel);
        Ok(FfmpegPermit {
            _all: all,
            _thumb: Some(thumb),
            active: &self.active,
        })
    }
}

pub(crate) fn export_error(e: &ExportError) -> IpcErrorDto {
    err(e.code(), e.to_string())
}

pub(crate) fn join_error(e: tokio::task::JoinError) -> IpcErrorDto {
    err(code::INTERNAL, format!("a worker thread failed: {e}"))
}

/// What a cache request needs to know about its clip.
pub(crate) struct Source {
    pub(crate) path: PathBuf,
    pub(crate) stem: String,
    pub(crate) duration_s: f64,
    pub(crate) info: Option<Arc<yoink_mp4::ClipInfo>>,
}

impl Media {
    /// True while a thumbnail, filmstrip, preview-audio or peaks job holds an FFmpeg permit
    /// (the cache pass waits for these).
    pub(crate) fn ffmpeg_jobs_running(&self) -> bool {
        self.permits.active.load(Ordering::Acquire) > 0
    }

    /// FFmpeg tool runs since start.
    #[cfg(test)]
    pub fn runs(&self) -> u64 {
        self.runs.load(Ordering::Relaxed)
    }
}

impl Library {
    /// The detected FFmpeg (detected on first use, then kept until [`Library::forget_ffmpeg`]).
    pub(crate) async fn ffmpeg(&self) -> Result<FfmpegCaps, IpcErrorDto> {
        self.media
            .ffmpeg
            .get_or_init(|| async {
                let hint = self
                    .settings()
                    .export
                    .ffmpeg_path
                    .filter(|p| !p.trim().is_empty())
                    .map(PathBuf::from);
                let r = tokio::task::spawn_blocking(move || {
                    yoink_export::detect_ffmpeg(hint.as_deref()).map_err(|e| export_error(&e))
                })
                .await
                .map_err(join_error)
                .and_then(|r| r);
                match &r {
                    Ok(c) => log::info!("ffmpeg {} at {}", c.version, c.path.display()),
                    Err(e) => log::warn!("ffmpeg: {}", e.message),
                }
                r
            })
            .await
    }

    /// Forgets the detected FFmpeg, also a failed detection: the next use reads the settings
    /// again and searches anew (`ffmpeg_recheck`, after `Locate…` or installing FFmpeg).
    pub(crate) fn forget_ffmpeg(&self) {
        self.media.ffmpeg.forget();
        log::info!("ffmpeg: detection forgotten");
    }

    /// `ffmpeg_status()`.
    pub async fn ffmpeg_status(&self) -> FfmpegStatus {
        match self.ffmpeg().await {
            Ok(c) => {
                let mut encoders = Vec::new();
                for (has, name) in [
                    (c.has_libx264, "libx264"),
                    (c.has_nvenc, "h264_nvenc"),
                    (c.has_amf, "h264_amf"),
                    (c.has_qsv, "h264_qsv"),
                    (c.has_mf, "h264_mf"),
                ] {
                    if has {
                        encoders.push(name.to_owned());
                    }
                }
                FfmpegStatus {
                    found: true,
                    path: Some(c.path.to_string_lossy().into_owned()),
                    version: Some(c.version.clone()),
                    source: Some(
                        match c.source {
                            FfmpegSource::Setting => "setting",
                            FfmpegSource::Bundled => "bundled",
                            FfmpegSource::Path => "path",
                        }
                        .to_owned(),
                    ),
                    encoders,
                    error: None,
                }
            }
            Err(e) => FfmpegStatus {
                found: false,
                path: None,
                version: None,
                source: None,
                encoders: Vec::new(),
                error: Some(e.message),
            },
        }
    }

    /// Identifies a clip for its cache names: the clip id (from the scan cache when the file is
    /// unchanged, else read from the file), size and time. Blocking.
    pub(crate) fn source(&self, path: &Path, need_info: bool) -> Result<Source, IpcErrorDto> {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !path.is_absolute() || !has_mp4_extension(&name) {
            return Err(err(
                code::INVALID_PATH,
                format!("{} is not a clip file.", path.display()),
            ));
        }
        let meta = match std::fs::metadata(path) {
            Ok(m) if m.is_file() => m,
            Ok(_) => {
                return Err(err(
                    code::INVALID_PATH,
                    format!("{} is not a file.", path.display()),
                ));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(err(
                    code::NOT_FOUND,
                    format!("{} does not exist.", path.display()),
                ));
            }
            Err(e) => return Err(err(code::IO, e.to_string())),
        };
        let file = FoundFile {
            path: path.to_path_buf(),
            size: meta.len(),
            mtime_ms: mtime_ms(&meta),
        };
        let (entry, mut probed_info) = match self.scan.get(&file) {
            Some(e) => (e, None),
            None => {
                let (e, info) = probe_with_info(&file);
                if let Some(ref i) = info {
                    self.scan.put_info(&file, Arc::clone(i));
                }
                (e, info)
            }
        };
        if !entry.readable {
            return Err(err(
                code::INVALID_PATH,
                format!("{} cannot be read as a clip.", path.display()),
            ));
        }
        let info = if need_info {
            let cached = probed_info.take().or_else(|| self.scan.get_info(&file));
            let info = match cached {
                Some(i) => i,
                None => {
                    let parsed = Arc::new(
                        yoink_mp4::read_clip_info(path)
                            .map_err(|e| err(code::INVALID_PATH, e.to_string()))?,
                    );
                    self.scan.put_info(&file, Arc::clone(&parsed));
                    parsed
                }
            };
            Some(info)
        } else {
            None
        };
        Ok(Source {
            path: file.path,
            stem: cache_stem(&entry.clip_id, file.size, file.mtime_ms),
            duration_s: entry.duration_s,
            info,
        })
    }

    /// `library_thumbnail(path)`: the cached JPEG, made if missing.
    pub async fn thumbnail(self: &Arc<Self>, path: PathBuf) -> Result<PathBuf, IpcErrorDto> {
        let this = Arc::clone(self);
        let (src, out, hit) = tokio::task::spawn_blocking(move || {
            let src = this.source(&path, false)?;
            let out = this.paths.thumbs_dir().join(format!("{}.jpg", src.stem));
            let hit = out.is_file();
            if hit {
                mark_used(&out);
            }
            Ok::<_, IpcErrorDto>((src, out, hit))
        })
        .await
        .map_err(join_error)??;
        if hit {
            return Ok(out);
        }
        let caps = self.ffmpeg().await?;
        let this = Arc::clone(self);
        self.media
            .thumbs
            .run(out.clone(), || async move {
                let _permit = this.media.permits.acquire_thumb().await?;
                let this2 = Arc::clone(&this);
                tokio::task::spawn_blocking(move || {
                    if out.is_file() {
                        return Ok(out);
                    }
                    let dir = this2.paths.thumbs_dir();
                    std::fs::create_dir_all(&dir).map_err(|e| err(code::IO, e.to_string()))?;
                    this2.media.runs.fetch_add(1, Ordering::Relaxed);
                    // Avoid a guaranteed failed-and-retried FFmpeg spawn on clips <= 1 s.
                    let at_s = if src.duration_s > 0.0 && src.duration_s <= THUMB_AT_S {
                        0.0
                    } else {
                        THUMB_AT_S
                    };
                    yoink_export::thumbnail(&caps, &src.path, at_s, THUMB_WIDTH, &out).map_err(
                        |e| {
                            log::warn!("thumbnail of {}: {e}", src.path.display());
                            export_error(&e)
                        },
                    )?;
                    Ok(out)
                })
                .await
                .map_err(join_error)?
            })
            .await
    }

    /// `library_filmstrip(path)`: the cached sprite and its geometry, made if missing.
    pub async fn filmstrip(self: &Arc<Self>, path: PathBuf) -> Result<FilmstripInfo, IpcErrorDto> {
        let this = Arc::clone(self);
        let probe_path = path.clone();
        let (src, cached) = tokio::task::spawn_blocking(move || {
            let src = this.source(&probe_path, false)?;
            let strips_dir = this.paths.strips_dir();
            if let Some(info) = read_strip(&strips_dir, &src.stem) {
                mark_used(Path::new(&info.path));
                mark_used(&strips_dir.join(format!("{}.json", src.stem)));
                return Ok::<_, IpcErrorDto>((src, Some(info)));
            }
            Ok((src, None))
        })
        .await
        .map_err(join_error)??;
        if let Some(info) = cached {
            return Ok(info);
        }
        let caps = self.ffmpeg().await?;
        let this = Arc::clone(self);
        let key = self.paths.strips_dir().join(format!("{}.jpg", src.stem));
        let stem = src.stem.clone();
        let result = self
            .media
            .strips
            .run(key, || async move {
                let _permit = this.media.permits.acquire_editor().await?;
                let this2 = Arc::clone(&this);
                tokio::task::spawn_blocking(move || {
                    let dir = this2.paths.strips_dir();
                    if let Some(info) = read_strip(&dir, &stem) {
                        return Ok(info);
                    }
                    let src = this2.source(&path, true)?;
                    let Some(info) = src.info.as_deref() else {
                        return Err(err(code::INTERNAL, "clip information missing"));
                    };
                    std::fs::create_dir_all(&dir).map_err(|e| err(code::IO, e.to_string()))?;
                    let jpg = dir.join(format!("{}.jpg", src.stem));
                    this2.media.runs.fetch_add(1, Ordering::Relaxed);
                    let f = yoink_export::filmstrip(
                        &caps,
                        info,
                        &src.path,
                        STRIP_MAX_TILES,
                        STRIP_TILE_HEIGHT,
                        &jpg,
                    )
                    .map_err(|e| {
                        log::warn!("filmstrip of {}: {e}", src.path.display());
                        export_error(&e)
                    })?;
                    let strip = FilmstripInfo {
                        path: jpg.to_string_lossy().into_owned(),
                        tiles: f.tiles,
                        tile_width: f.tile_width,
                        tile_height: f.tile_height,
                        interval_s: f.interval_s,
                    };
                    write_json_atomic(&dir.join(format!("{}.json", src.stem)), &strip)
                        .map_err(|e| err(code::IO, e.to_string()))?;
                    Ok(strip)
                })
                .await
                .map_err(join_error)?
            })
            .await?;
        self.scan.set_strip(&src.path, &result);
        Ok(result)
    }
}

/// Writes `value` as JSON to a temporary name beside `path` and renames it into place (the
/// sprite itself is already written that way by `yoink_export::filmstrip`).
fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> std::io::Result<()> {
    let tmp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec(value).map_err(std::io::Error::other)?;
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}
