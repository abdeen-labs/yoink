// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

//! Saving a trim and a crop into the clip file itself (D-65): in place of the clip, where what
//! they leave out is gone for good, or as a new clip beside it.
//!
//! For a trim alone the picture and the sound are copied, never encoded again, so the result
//! starts at a full picture up to a second before the trim does, and no FFmpeg is needed. For a
//! crop FFmpeg encodes the picture again; the sound is still copied, and the result starts
//! where the trim does.

use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::Serialize;
use yoink_export::{CropRect, CropVideo, ExportError, FfmpegCaps};
use yoink_mp4::{ClipInfo, FrameRange, Mp4Error, TrackKind};
use yoink_proto::{ClipMetadata, Crop, Trim, uuid_v4_from_bytes};

use super::{Editor, edits};
use crate::daemon::IpcErrorDto;
use crate::export::{Exporter, free_output};
use crate::library::guard::library_file;
use crate::library::media::export_error;
use crate::library::names::{is_generated_stem, strip_collision_suffix};
use crate::library::scan::ClipEntry;
use crate::library::{code, err, shell};

/// A trim that leaves out less than this at both ends changes nothing.
const MIN_CHANGE_S: f64 = 0.001;
/// How far the length of the written file may be from the planned one.
const LENGTH_TOLERANCE_S: f64 = 0.1;
/// Share of the progress given to encoding the picture; writing the clip is the rest.
const ENCODE_SHARE: f32 = 0.97;
/// Attempts to put the new file in place of the clip while something still reads it.
const REPLACE_TRIES: u32 = 20;
/// Pause between them.
const REPLACE_PAUSE: Duration = Duration::from_millis(200);

/// Tauri event of the progress of a save that encodes the picture.
pub const PROGRESS_EVENT: &str = "clip://save-progress";

/// `clip://save-progress`. `job` is what `export_cancel` takes.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct SaveProgress {
    pub job: u64,
    pub fraction: f32,
}

/// What to save: the edits of a clip that change its file.
#[derive(Clone, Copy, Debug)]
pub struct Edits {
    pub trim: Option<Trim>,
    pub crop: Option<Crop>,
}

/// Result of `clip_save_plan(path, trim, crop)`: what saving these edits keeps.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct SavePlan {
    /// Start of the kept part in the clip, in seconds: where the trim starts with a crop, else
    /// there or up to a second before.
    pub in_s: f64,
    /// End of the kept part.
    pub out_s: f64,
    /// Length of the clip now.
    pub duration_s: f64,
    /// Size of the picture after the save.
    pub width: u32,
    pub height: u32,
    /// The picture is encoded again, for a crop.
    pub encodes: bool,
    /// False when the whole clip is kept.
    pub changes: bool,
}

/// True if edits can be saved into a clip with this information: it carries Yoink's metadata.
pub(super) fn is_yoink_clip(info: &ClipInfo) -> bool {
    info.meta_json
        .as_deref()
        .and_then(|j| serde_json::from_str::<ClipMetadata>(j).ok())
        .is_some_and(|m| !m.clip_id.trim().is_empty())
}

/// A crop to make and the pictures it is made of.
struct Recode {
    crop: CropRect,
    frames: FrameRange,
}

/// The size of the clip's picture.
fn picture_size(info: &ClipInfo) -> (u32, u32) {
    info.tracks
        .iter()
        .find(|t| t.kind == TrackKind::Video)
        .map_or((0, 0), |t| (t.width, t.height))
}

/// The plan for `edits` of the clip at `path`, the trim to make, and the crop if it changes the
/// picture.
fn plan_of(
    path: &Path,
    info: &ClipInfo,
    edits: Edits,
) -> Result<(SavePlan, Trim, Option<Recode>), IpcErrorDto> {
    let trim = edits.trim.unwrap_or(Trim {
        in_s: 0.0,
        out_s: info.duration_s,
    });
    if !(trim.in_s.is_finite() && trim.out_s.is_finite())
        || trim.in_s < 0.0
        || trim.out_s <= trim.in_s
        || trim.in_s >= info.duration_s
    {
        return Err(err(
            "invalid_request",
            "Trim range is outside the clip duration.",
        ));
    }
    let crop = match edits.crop {
        Some(c) => {
            let c = CropRect {
                x: c.x,
                y: c.y,
                width: c.width,
                height: c.height,
            };
            yoink_export::checked_crop(info, c).map_err(|e| export_error(&e))?
        }
        None => None,
    };
    if let Some(crop) = crop {
        let frames = yoink_mp4::frame_range(path, trim.in_s, trim.out_s).map_err(mp4_err)?;
        let plan = SavePlan {
            in_s: frames.start_s,
            out_s: frames.end_s,
            duration_s: info.duration_s,
            width: crop.width,
            height: crop.height,
            encodes: true,
            changes: true,
        };
        return Ok((plan, trim, Some(Recode { crop, frames })));
    }
    let (in_s, out_s) = yoink_mp4::cut_range(info, trim.in_s, trim.out_s);
    let (width, height) = picture_size(info);
    let plan = SavePlan {
        in_s,
        out_s,
        duration_s: info.duration_s,
        width,
        height,
        encodes: false,
        changes: in_s > MIN_CHANGE_S || out_s < info.duration_s - MIN_CHANGE_S,
    };
    Ok((plan, trim, None))
}

/// Passes writes on until `cancel` is set.
struct Cancelable<'a, W> {
    inner: W,
    cancel: &'a AtomicBool,
}

impl<W: Write> Write for Cancelable<'_, W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(io::Error::other("canceled"));
        }
        self.inner.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Removes the partial file on drop, unless it was moved away.
struct Part(PathBuf);

impl Drop for Part {
    fn drop(&mut self) {
        match fs::remove_file(&self.0) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                log::warn!("save: cannot remove {}: {e}", self.0.display());
            }
            _ => {}
        }
    }
}

fn io_err(e: impl std::fmt::Display) -> IpcErrorDto {
    err(code::IO, e.to_string())
}

fn mp4_err(e: Mp4Error) -> IpcErrorDto {
    match e {
        Mp4Error::Unsupported(_) => err(
            "unsupported",
            "Only clips recorded by Yoink can be saved here.",
        ),
        e => io_err(e),
    }
}

fn canceled() -> IpcErrorDto {
    export_error(&ExportError::Canceled)
}

/// Writes `trim` of `src` to `part`, with the pictures of the file `pictures` if there is one,
/// flushed to the disk and read back.
fn write_part(
    src: &Path,
    pictures: Option<&Path>,
    trim: Trim,
    plan: &SavePlan,
    meta_json: &str,
    part: &Path,
    cancel: &AtomicBool,
) -> Result<(), IpcErrorDto> {
    let file = File::create(part).map_err(io_err)?;
    let mut out = BufWriter::with_capacity(
        1 << 20,
        Cancelable {
            inner: file,
            cancel,
        },
    );
    let (in_s, out_s) = (trim.in_s, trim.out_s);
    let written = match pictures {
        Some(p) => yoink_mp4::replace_video(src, p, in_s, out_s, meta_json, &mut out),
        None => yoink_mp4::cut_clip(src, in_s, out_s, meta_json, &mut out),
    };
    if cancel.load(Ordering::Relaxed) {
        // What is still in the buffer is not worth an error of its own.
        let _ = out.into_parts();
        return Err(canceled());
    }
    written.map_err(mp4_err)?;
    let file = out.into_inner().map_err(|e| io_err(e.error()))?.inner;
    file.sync_all().map_err(io_err)?;
    drop(file);

    let info = yoink_mp4::read_clip_info(part).map_err(io_err)?;
    let actual = picture_size(&info);
    if actual != (plan.width, plan.height) {
        return Err(err(
            code::INTERNAL,
            format!(
                "Saved clip dimensions ({}x{}) did not match expected ({}x{}).",
                actual.0, actual.1, plan.width, plan.height
            ),
        ));
    }
    if (info.duration_s - (plan.out_s - plan.in_s)).abs() > LENGTH_TOLERANCE_S {
        return Err(err(
            code::INTERNAL,
            format!(
                "Saved clip duration ({:.2} s) did not match expected ({:.2} s).",
                info.duration_s,
                plan.out_s - plan.in_s
            ),
        ));
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(canceled());
    }
    Ok(())
}

/// Puts `part` in place of `clip`, waiting a little for whoever reads the clip at the moment.
fn replace(part: &Path, clip: &Path) -> Result<(), IpcErrorDto> {
    let mut last = None;
    for i in 0..REPLACE_TRIES {
        if i > 0 {
            std::thread::sleep(REPLACE_PAUSE);
        }
        match fs::rename(part, clip) {
            Ok(()) => return Ok(()),
            Err(e) => last = Some(e),
        }
    }
    let e = last.map(|e| e.to_string()).unwrap_or_default();
    log::warn!("save: {} was not replaced: {e}", clip.display());
    Err(err(
        code::IO,
        format!("Clip is in use by another program and was left unchanged. ({e})"),
    ))
}

/// Moves `part` to a free name for a copy of `clip` in the same folder.
fn move_beside(part: &Path, clip: &Path) -> Result<PathBuf, IpcErrorDto> {
    let dir = clip.parent().unwrap_or(clip);
    let stem = clip
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    // `<game> <time> (2)` becomes `<game> <time> (3)`, which still counts as a generated name.
    let stem = if is_generated_stem(&stem) {
        strip_collision_suffix(&stem)
    } else {
        &stem
    };
    loop {
        let to = free_output(dir, stem)?;
        match shell::move_no_replace(part, &to) {
            Ok(()) => return Ok(to),
            // ERROR_FILE_EXISTS, ERROR_ALREADY_EXISTS: taken in the meantime.
            Err(e) if matches!(e.raw_os_error(), Some(80 | 183)) => {}
            Err(e) => return Err(io_err(e)),
        }
    }
}

impl Editor {
    /// The clip's path in the library and its information, if edits can be saved into it.
    fn savable(&self, path: &Path) -> Result<(PathBuf, std::sync::Arc<ClipInfo>), IpcErrorDto> {
        let full = library_file(&self.lib.clips_dir(), path)?;
        if !self.in_library(&full) {
            return Err(err(
                code::OUTSIDE_LIBRARY,
                format!("{} is outside the clips folder.", path.display()),
            ));
        }
        let info = self
            .lib
            .source(&full, true)?
            .info
            .ok_or_else(|| err(code::INTERNAL, "clip information missing"))?;
        if !is_yoink_clip(&info) {
            return Err(err(
                "unsupported",
                "Only clips recorded by Yoink can be saved here.",
            ));
        }
        Ok((full, info))
    }

    /// `clip_save_plan(path, trim, crop)` (blocking).
    pub fn save_plan(&self, path: &Path, edits: Edits) -> Result<SavePlan, IpcErrorDto> {
        let (clip, info) = self.savable(path)?;
        Ok(plan_of(&clip, &info, edits)?.0)
    }

    /// `clip_save(path, trim, crop, as_new)`: the entry of the saved clip (blocking). With
    /// `as_new` the clip stays as it is and the saved one gets an id and a name of its own;
    /// without, it takes the clip's place. Either way the saved volumes stay, and the saved clip
    /// has no trim and no crop. A crop needs `caps` and reports to `on_progress`.
    ///
    /// Holds the export slot, so no export reads the file meanwhile and an update does not
    /// start, and `export_cancel` stops the save.
    pub fn save_clip(
        &self,
        exporter: &Exporter,
        caps: Option<&FfmpegCaps>,
        path: &Path,
        edits: Edits,
        as_new: bool,
        on_progress: &mut dyn FnMut(SaveProgress),
    ) -> Result<ClipEntry, IpcErrorDto> {
        let job = exporter.reserve()?;
        let (clip, info) = self.savable(path)?;
        let (plan, trim, recode) = plan_of(&clip, &info, edits)?;
        if !plan.changes {
            return Err(err(
                "invalid_request",
                "These edits leave the clip unchanged; nothing to save.",
            ));
        }
        let mut meta: serde_json::Value =
            serde_json::from_str(info.meta_json.as_deref().unwrap_or_default()).map_err(io_err)?;
        let old_id = self.lib.entry_for(&clip).map_err(io_err)?.clip_id;
        let new_id = if as_new {
            let mut b = [0u8; 16];
            yoink_win::util::random_bytes(&mut b)
                .map_err(|e| err(code::INTERNAL, e.to_string()))?;
            let id = uuid_v4_from_bytes(b);
            meta["clip_id"] = serde_json::Value::String(id.clone());
            id
        } else {
            old_id.clone()
        };

        // Beside the clip, under names the library skips and the recorder tidies up.
        let beside = |ending: &str| {
            let mut name = clip.file_stem().unwrap_or_default().to_owned();
            name.push(ending);
            Part(clip.with_file_name(name))
        };
        let pictures = match &recode {
            Some(Recode { crop, frames }) => {
                let caps =
                    caps.ok_or_else(|| err(code::INTERNAL, "FFmpeg capabilities unavailable."))?;
                let pictures = beside(".picture.mp4.part");
                meta["video"]["width"] = crop.width.into();
                meta["video"]["height"] = crop.height.into();
                yoink_export::crop_video(
                    &info,
                    &CropVideo {
                        input: &clip,
                        output: &pictures.0,
                        crop: *crop,
                        frames: *frames,
                    },
                    caps,
                    &mut |p| {
                        on_progress(SaveProgress {
                            job: job.id(),
                            fraction: p.fraction * ENCODE_SHARE,
                        });
                    },
                    job.cancel_flag(),
                )
                .map_err(|e| {
                    log::warn!("save: {e} {}", e.details().unwrap_or_default());
                    export_error(&e)
                })?;
                Some(pictures)
            }
            None => None,
        };
        let part = beside(".mp4.part");
        write_part(
            &clip,
            pictures.as_ref().map(|p| p.0.as_path()),
            trim,
            &plan,
            &meta.to_string(),
            &part.0,
            job.cancel_flag(),
        )?;
        let target = if as_new {
            move_beside(&part.0, &clip)?
        } else {
            replace(&part.0, &clip)?;
            clip.clone()
        };
        log::info!(
            "save: {} {:.3}..{:.3} s of {:.3} s, {}x{}{} -> {}",
            clip.display(),
            plan.in_s,
            plan.out_s,
            plan.duration_s,
            plan.width,
            plan.height,
            if plan.encodes { " (cropped)" } else { "" },
            if as_new {
                target.display().to_string()
            } else {
                "the same file".into()
            }
        );

        // The file is in place: what follows cannot undo it, so it does not fail the save.
        let mut edit = edits::load(&self.lib.paths, &old_id);
        edit.trim = None;
        edit.crop = None;
        if let Err(e) = edits::save(&self.lib.paths, &new_id, edit) {
            log::warn!("save: the edit state was not saved: {}", e.message);
        }
        if !as_new {
            self.lib.scan.forget(&clip);
            self.lib.remove_cache_files(&[old_id]);
        }
        self.lib.entry_for(&target).map_err(io_err)
    }
}
