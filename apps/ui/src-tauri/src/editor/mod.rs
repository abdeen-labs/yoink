// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

//! The clip editor's backend (ui-spec 6, architecture 14 and 14.1): opening a clip (its library
//! entry, tracks and saved edit state), the per-track preview audio and the waveform peaks
//! (cached under `cache\audio` and `cache\peaks`), saving the edit state, and saving a trim
//! and a crop into the clip file.
//!
//! The FFmpeg jobs share the library's permit limit and FFmpeg detection; requests for a file
//! that is already being made wait for that job.

pub mod commands;
mod edits;
mod save;
mod tracks;

#[cfg(test)]
pub(crate) mod tests;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::Serialize;
use tauri::Manager;
use yoink_export::Peaks;
use yoink_mp4::{ClipInfo, TrackInfo, TrackKind};
use yoink_proto::EditState;

use crate::daemon::IpcErrorDto;
use crate::library::guard::{has_mp4_extension, library_file, relative_to};
use crate::library::media::{InFlight, export_error, join_error};
use crate::library::scan::{ClipEntry, is_clip_name};
use crate::library::upkeep::mark_used;
use crate::library::{Library, code, err};

pub use save::{Edits, SavePlan, SaveProgress};
pub use tracks::TrackDto;

/// Buckets per second of the waveform peaks.
pub const PEAKS_PER_SECOND: u32 = 100;

/// Result of `clip_open(path)`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ClipOpen {
    /// Exactly what the library lists for this file.
    pub clip: ClipEntry,
    /// The file is a clip of the library (rename is offered only then).
    pub in_library: bool,
    /// Edits can be saved into the file: it is a clip of the library that Yoink recorded.
    pub can_save: bool,
    /// Video duration in seconds.
    pub duration_s: f64,
    /// Video frame rate.
    pub fps: f64,
    /// Video width.
    pub width: u32,
    /// Video height.
    pub height: u32,
    /// `H.264`, `H.265`, or the sample entry's fourcc.
    pub video_codec: String,
    /// Audio tracks in file order.
    pub tracks: Vec<TrackDto>,
    /// The saved edit state, sanitized; the default when there is none or it cannot be read.
    pub edit: EditState,
    /// FFmpeg can be used (preview audio, peaks, filmstrip, export).
    pub ffmpeg: bool,
}

/// Result of `clip_peaks(path, track)`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PeaksDto {
    /// Buckets per second (100).
    pub per_second: u32,
    /// One value per bucket, 0..=32767; bucket 0 starts at time 0 of the clip. Empty for an
    /// empty track.
    pub values: Vec<u16>,
}

impl From<Peaks> for PeaksDto {
    fn from(p: Peaks) -> Self {
        PeaksDto {
            per_second: p.per_second,
            values: p.values,
        }
    }
}

/// The editor's state, managed by Tauri for the life of the window.
pub struct Editor {
    lib: Arc<Library>,
    audio: InFlight<PathBuf, Option<PathBuf>>,
    peaks: InFlight<PathBuf, Peaks>,
    /// FFmpeg tool runs since start (tests check that cached files are reused).
    runs: AtomicU64,
}

/// Registers the editor with the app. Call after `library::setup`.
pub fn setup<R: tauri::Runtime>(app: &tauri::App<R>) {
    let lib = Arc::clone(app.state::<Arc<Library>>().inner());
    app.manage(Editor::new(lib));
}

/// The `n`-th audio track of `info`.
fn audio_track(info: &ClipInfo, n: u32) -> Result<&TrackInfo, IpcErrorDto> {
    info.tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Audio)
        .nth(n as usize)
        .ok_or_else(|| {
            err(
                "invalid_request",
                format!("The clip has no audio track {n}."),
            )
        })
}

/// `H.264` for an `avc1`/`avc3` sample entry, `H.265` for `hvc1`/`hev1`, else the fourcc.
fn codec_name(fourcc: &str) -> String {
    match fourcc {
        "avc1" | "avc3" => "H.264".into(),
        "hvc1" | "hev1" => "H.265".into(),
        "av01" => "AV1".into(),
        other => other.to_uppercase(),
    }
}

/// Checks the shape of a clip path the editor accepts: absolute, ending in `.mp4`. Unlike the
/// library's file operations the file may be anywhere (`yoink.exe --clip <path>`).
fn check_clip_path(path: &Path) -> Result<(), IpcErrorDto> {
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
    Ok(())
}

/// Writes `bytes` to a temporary file beside `path` and renames it into place.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = path.with_file_name(format!("{name}.tmp"));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

impl Editor {
    /// An editor over `lib`.
    pub fn new(lib: Arc<Library>) -> Arc<Editor> {
        Arc::new(Editor {
            lib,
            audio: InFlight::default(),
            peaks: InFlight::default(),
            runs: AtomicU64::new(0),
        })
    }

    /// FFmpeg tool runs since start.
    #[cfg(test)]
    pub fn runs(&self) -> u64 {
        self.runs.load(Ordering::Relaxed)
    }

    /// Everything of `clip_open` except the FFmpeg state (blocking).
    fn open_blocking(&self, path: &Path) -> Result<ClipOpen, IpcErrorDto> {
        check_clip_path(path)?;
        match std::fs::metadata(path) {
            Ok(m) if m.is_file() => {}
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
        }
        let clip = self
            .lib
            .entry_for(path)
            .map_err(|e| err(code::IO, e.to_string()))?;
        if !clip.readable {
            return Err(err(
                code::INVALID_PATH,
                format!("{} cannot be read as a clip.", path.display()),
            ));
        }
        let src = self.lib.source(path, true)?;
        let info = src
            .info
            .as_deref()
            .ok_or_else(|| err(code::INTERNAL, "clip information missing"))?;
        let video_codec = info
            .tracks
            .iter()
            .find(|t| t.kind == TrackKind::Video)
            .map(|t| codec_name(&t.codec))
            .unwrap_or_default();
        let edit = edits::load(&self.lib.paths, &clip.clip_id);
        let in_library = self.in_library(path);
        Ok(ClipOpen {
            in_library,
            can_save: in_library && save::is_yoink_clip(info),
            duration_s: clip.duration_s,
            fps: clip.fps,
            width: clip.width,
            height: clip.height,
            video_codec,
            tracks: tracks::tracks_of(info),
            edit,
            ffmpeg: false,
            clip,
        })
    }

    /// True if `path` is a clip the library lists: inside the clips folder at most one folder
    /// deep, not a partial file, not in the exports folder.
    fn in_library(&self, path: &Path) -> bool {
        let settings = self.lib.settings();
        let clips = self.lib.paths.clips_dir(&settings);
        let exports = self.lib.paths.export_dir(&settings);
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        library_file(&clips, path).is_ok()
            && is_clip_name(&name)
            && relative_to(&exports, path).is_none()
    }

    /// True if the asset protocol can already read `path` (it lies in an allowed directory).
    fn asset_allowed(&self, path: &Path) -> bool {
        let allowed = self.lib.allowed.lock().unwrap_or_else(|e| e.into_inner());
        allowed.iter().any(|d| relative_to(d, path).is_some())
    }

    /// `clip_open(path)`: returns without running FFmpeg (detection is cached after its first
    /// use, and runs concurrently with reading the clip on cold start).
    pub async fn open(self: &Arc<Self>, path: PathBuf) -> Result<ClipOpen, IpcErrorDto> {
        let this = Arc::clone(self);
        let open_task = tokio::task::spawn_blocking(move || this.open_blocking(&path));
        let ffmpeg_ok = self.lib.ffmpeg().await.is_ok();
        let mut open = open_task.await.map_err(join_error)??;
        open.ffmpeg = ffmpeg_ok;
        Ok(open)
    }

    /// `cache\audio\<stem>-a<N>.m4a`.
    pub fn audio_file(&self, stem: &str, track: u32) -> PathBuf {
        self.lib
            .paths
            .audio_cache_dir()
            .join(format!("{stem}-a{track}.m4a"))
    }

    /// `cache\peaks\<stem>-a<N>.peaks`.
    pub fn peaks_file(&self, stem: &str, track: u32) -> PathBuf {
        self.lib
            .paths
            .peaks_dir()
            .join(format!("{stem}-a{track}.peaks"))
    }

    /// `clip_audio(path, track)`: the cached `.m4a` of one audio track, made if missing; `None`
    /// for an empty track.
    pub async fn audio(
        self: &Arc<Self>,
        path: PathBuf,
        track: u32,
    ) -> Result<Option<PathBuf>, IpcErrorDto> {
        check_clip_path(&path)?;
        let this = Arc::clone(self);
        let prep = tokio::task::spawn_blocking(move || {
            let src = this.lib.source(&path, true)?;
            let info = src
                .info
                .as_deref()
                .ok_or_else(|| err(code::INTERNAL, "clip information missing"))?;
            if audio_track(info, track)?.sample_count == 0 {
                return Ok::<_, IpcErrorDto>(None);
            }
            let out = this.audio_file(&src.stem, track);
            if out.is_file() {
                mark_used(&out);
                return Ok(Some((src, out, true)));
            }
            Ok(Some((src, out, false)))
        })
        .await
        .map_err(join_error)??;
        let Some((src, out, hit)) = prep else {
            return Ok(None);
        };
        if hit {
            return Ok(Some(out));
        }
        let caps = self.lib.ffmpeg().await?;
        let this = Arc::clone(self);
        self.audio
            .run(out.clone(), || async move {
                let _permit = this.lib.media.permits.acquire_editor().await?;
                let this2 = Arc::clone(&this);
                tokio::task::spawn_blocking(move || {
                    if out.is_file() {
                        return Ok(Some(out));
                    }
                    let Some(info) = src.info.as_deref() else {
                        return Err(err(code::INTERNAL, "clip information missing"));
                    };
                    std::fs::create_dir_all(this2.lib.paths.audio_cache_dir())
                        .map_err(|e| err(code::IO, e.to_string()))?;
                    this2.runs.fetch_add(1, Ordering::Relaxed);
                    let made =
                        yoink_export::extract_audio_track(&caps, info, &src.path, track, &out)
                            .map_err(|e| {
                                log::warn!("audio track {track} of {}: {e}", src.path.display());
                                export_error(&e)
                            })?;
                    Ok(made.then_some(out))
                })
                .await
                .map_err(join_error)?
            })
            .await
    }

    /// `clip_peaks(path, track)`: the cached waveform peaks of one audio track, made if missing.
    pub async fn peaks(self: &Arc<Self>, path: PathBuf, track: u32) -> Result<Peaks, IpcErrorDto> {
        check_clip_path(&path)?;
        let this = Arc::clone(self);
        let prep = tokio::task::spawn_blocking(move || {
            let src = this.lib.source(&path, true)?;
            let info = src
                .info
                .as_deref()
                .ok_or_else(|| err(code::INTERNAL, "clip information missing"))?;
            if audio_track(info, track)?.sample_count == 0 {
                return Ok::<_, IpcErrorDto>(Err(Peaks {
                    per_second: PEAKS_PER_SECOND,
                    values: Vec::new(),
                }));
            }
            let out = this.peaks_file(&src.stem, track);
            if let Some(p) = read_peaks(&out) {
                mark_used(&out);
                return Ok(Err(p));
            }
            Ok(Ok((src, out)))
        })
        .await
        .map_err(join_error)??;
        let (src, out) = match prep {
            Err(ready) => return Ok(ready),
            Ok(miss) => miss,
        };
        let caps = self.lib.ffmpeg().await?;
        let this = Arc::clone(self);
        self.peaks
            .run(out.clone(), || async move {
                let _permit = this.lib.media.permits.acquire_editor().await?;
                let this2 = Arc::clone(&this);
                tokio::task::spawn_blocking(move || {
                    if let Some(p) = read_peaks(&out) {
                        return Ok(p);
                    }
                    let Some(info) = src.info.as_deref() else {
                        return Err(err(code::INTERNAL, "clip information missing"));
                    };
                    this2.runs.fetch_add(1, Ordering::Relaxed);
                    let p = yoink_export::waveform_peaks(&caps, info, &src.path, track).map_err(
                        |e| {
                            log::warn!("peaks of track {track} of {}: {e}", src.path.display());
                            export_error(&e)
                        },
                    )?;
                    std::fs::create_dir_all(this2.lib.paths.peaks_dir())
                        .map_err(|e| err(code::IO, e.to_string()))?;
                    write_atomic(&out, &p.to_bytes()).map_err(|e| err(code::IO, e.to_string()))?;
                    Ok(p)
                })
                .await
                .map_err(join_error)?
            })
            .await
    }

    /// `edit_save(clip_id, state)` (blocking).
    pub fn save_edit(&self, clip_id: &str, state: EditState) -> Result<EditState, IpcErrorDto> {
        edits::save(&self.lib.paths, clip_id, state)
    }
}

/// A cached peaks file, if it exists and is valid.
fn read_peaks(path: &Path) -> Option<Peaks> {
    std::fs::read(path).ok().and_then(|b| Peaks::from_bytes(&b))
}
