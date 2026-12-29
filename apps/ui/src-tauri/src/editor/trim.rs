// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

//! Saving a trim into the clip file itself (D-65): in place of the clip, where the parts
//! outside the trim are gone for good, or as a new clip beside it. The picture and the sound
//! are copied, never encoded again, so the result starts at a full picture up to a second before
//! the trim does. No FFmpeg is needed.

use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::Serialize;
use yoink_mp4::{ClipInfo, Mp4Error};
use yoink_proto::{ClipMetadata, Trim, uuid_v4_from_bytes};

use super::{Editor, edits};
use crate::daemon::IpcErrorDto;
use crate::export::{Exporter, free_output};
use crate::library::guard::library_file;
use crate::library::names::{is_generated_stem, strip_collision_suffix};
use crate::library::scan::ClipEntry;
use crate::library::{code, err, shell};

/// A trim that leaves out less than this at both ends changes nothing.
const MIN_CHANGE_S: f64 = 0.001;
/// How far the length of the written file may be from the planned one.
const LENGTH_TOLERANCE_S: f64 = 0.1;
/// Attempts to put the trimmed file in place of the clip while something still reads it.
const REPLACE_TRIES: u32 = 20;
/// Pause between them.
const REPLACE_PAUSE: Duration = Duration::from_millis(200);

/// Result of `clip_trim_plan(path, trim)`: what saving this trim keeps.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct TrimPlan {
    /// Start of the kept part in the clip, in seconds: at or up to a second before the trim's.
    pub in_s: f64,
    /// End of the kept part.
    pub out_s: f64,
    /// Length of the clip now.
    pub duration_s: f64,
    /// False when the kept part is the whole clip.
    pub changes: bool,
}

/// True if a clip with this information can be trimmed for good: it carries Yoink's metadata.
pub(super) fn is_yoink_clip(info: &ClipInfo) -> bool {
    info.meta_json
        .as_deref()
        .and_then(|j| serde_json::from_str::<ClipMetadata>(j).ok())
        .is_some_and(|m| !m.clip_id.trim().is_empty())
}

fn plan_of(info: &ClipInfo, trim: Trim) -> Result<TrimPlan, IpcErrorDto> {
    if !(trim.in_s.is_finite() && trim.out_s.is_finite())
        || trim.in_s < 0.0
        || trim.out_s <= trim.in_s
        || trim.in_s >= info.duration_s
    {
        return Err(err("invalid_request", "This trim does not fit the clip."));
    }
    let (in_s, out_s) = yoink_mp4::cut_range(info, trim.in_s, trim.out_s);
    Ok(TrimPlan {
        in_s,
        out_s,
        duration_s: info.duration_s,
        changes: in_s > MIN_CHANGE_S || out_s < info.duration_s - MIN_CHANGE_S,
    })
}

/// Passes writes on until `cancel` is set (the window is closing).
struct Cancelable<'a, W> {
    inner: W,
    cancel: &'a AtomicBool,
}

impl<W: Write> Write for Cancelable<'_, W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(io::Error::other("the window is closing"));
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
                log::warn!("trim: cannot remove {}: {e}", self.0.display());
            }
            _ => {}
        }
    }
}

fn io_err(e: impl std::fmt::Display) -> IpcErrorDto {
    err(code::IO, e.to_string())
}

/// Writes `trim` of `src` to `part`, flushed to the disk and read back.
fn write_part(
    src: &Path,
    trim: Trim,
    plan: &TrimPlan,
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
    yoink_mp4::cut_clip(src, trim.in_s, trim.out_s, meta_json, &mut out).map_err(|e| match e {
        Mp4Error::Unsupported(_) => err(
            "unsupported",
            "This file is not a clip recorded by Yoink, so it cannot be trimmed.",
        ),
        e => io_err(e),
    })?;
    let file = out.into_inner().map_err(|e| io_err(e.error()))?.inner;
    file.sync_all().map_err(io_err)?;
    drop(file);

    let info = yoink_mp4::read_clip_info(part).map_err(io_err)?;
    if (info.duration_s - (plan.out_s - plan.in_s)).abs() > LENGTH_TOLERANCE_S {
        return Err(err(
            code::INTERNAL,
            format!(
                "The trimmed clip came out {:.2} s long instead of {:.2} s.",
                info.duration_s,
                plan.out_s - plan.in_s
            ),
        ));
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(io_err("the window is closing"));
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
    log::warn!("trim: {} was not replaced: {e}", clip.display());
    Err(err(
        code::IO,
        format!("The clip is in use by another program, so it was left as it was. ({e})"),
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
    /// The clip's path in the library and its information, if it can be trimmed for good.
    fn trimmable(&self, path: &Path) -> Result<(PathBuf, std::sync::Arc<ClipInfo>), IpcErrorDto> {
        let full = library_file(&self.lib.clips_dir(), path)?;
        if !self.in_library(&full) {
            return Err(err(
                code::OUTSIDE_LIBRARY,
                format!("{} is not a clip of the library.", path.display()),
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
                "This file is not a clip recorded by Yoink, so it cannot be trimmed.",
            ));
        }
        Ok((full, info))
    }

    /// `clip_trim_plan(path, trim)` (blocking).
    pub fn trim_plan(&self, path: &Path, trim: Trim) -> Result<TrimPlan, IpcErrorDto> {
        let (_, info) = self.trimmable(path)?;
        plan_of(&info, trim)
    }

    /// `clip_trim_save(path, trim, as_new)`: the entry of the trimmed clip (blocking). With
    /// `as_new` the clip stays as it is and the trimmed one gets an id and a name of its own;
    /// without, it takes the clip's place. Either way the saved volumes stay, and the trimmed
    /// clip has no trim.
    ///
    /// Holds the export slot, so no export reads the file meanwhile and an update does not start.
    pub fn trim_save(
        &self,
        exporter: &Exporter,
        path: &Path,
        trim: Trim,
        as_new: bool,
    ) -> Result<ClipEntry, IpcErrorDto> {
        let job = exporter.reserve()?;
        let (clip, info) = self.trimmable(path)?;
        let plan = plan_of(&info, trim)?;
        if !plan.changes {
            return Err(err(
                "invalid_request",
                "This trim keeps the whole clip, so there is nothing to save.",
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

        // Beside the clip, under a name the library skips and the recorder tidies up.
        let mut name = clip.file_name().unwrap_or_default().to_owned();
        name.push(".part");
        let part = Part(clip.with_file_name(name));
        write_part(
            &clip,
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
            "trim: {} {:.3}..{:.3} s of {:.3} s -> {}",
            clip.display(),
            plan.in_s,
            plan.out_s,
            plan.duration_s,
            if as_new {
                target.display().to_string()
            } else {
                "the same file".into()
            }
        );

        // The file is in place: what follows cannot undo it, so it does not fail the save.
        let mut edit = edits::load(&self.lib.paths, &old_id);
        edit.trim = None;
        if let Err(e) = edits::save(&self.lib.paths, &new_id, edit) {
            log::warn!("trim: the edit state was not saved: {}", e.message);
        }
        if !as_new {
            self.lib.scan.forget(&clip);
            self.lib.remove_cache_files(&[old_id]);
        }
        self.lib.entry_for(&target).map_err(io_err)
    }
}
