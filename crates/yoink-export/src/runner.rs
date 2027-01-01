// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

//! Running an export: passes, progress, size check with corrective encodes, hardware fallback,
//! cancellation and cleanup.

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use yoink_mp4::ClipInfo;

use crate::planner::{self, Built, PlanOptions};
use crate::process::{Limits, StdoutMode, Tick, run_ffmpeg};
use crate::{ExportError, ExportRequest, ExportResult, FfmpegCaps, Preset, Progress, Stage};

/// No `out_time_us` increase for this long stops the job.
const STALL: Duration = Duration::from_secs(30);
/// Minimum spacing of progress callbacks (about ten a second).
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);
/// Share of the progress bar given to the first of two passes.
const FIRST_PASS_SHARE: f32 = 0.35;
/// Corrective encodes after an oversized result.
const MAX_CORRECTIVE: u32 = 2;
/// Factor applied on top of the measured overshoot in a corrective encode.
const CORRECTIVE_MARGIN: f64 = 0.97;

#[cfg(test)]
pub(crate) mod test_hooks {
    use std::cell::Cell;

    thread_local! {
        /// Multiplies the video bitrate of the first encode attempt (to force an overshoot).
        pub(crate) static FIRST_ATTEMPT_SCALE: Cell<Option<f64>> = const { Cell::new(None) };
    }
}

/// Runs an export. Plans with the same function as [`plan`](crate::plan), writes
/// `<output stem>.part.mp4` beside the output and renames it over `req.output` at the end.
///
/// `on_progress` is called at most about ten times a second; `cancel` is polled at least every
/// 100 ms. The partial file and all temporary files are removed on any failure.
pub fn run(
    info: &ClipInfo,
    req: &ExportRequest,
    caps: &FfmpegCaps,
    on_progress: &mut dyn FnMut(Progress),
    cancel: &AtomicBool,
) -> Result<ExportResult, ExportError> {
    let work = WorkDir::create()?;
    let mut opts = PlanOptions {
        passlog: work.path.join("x264"),
        video_bps: None,
        encoder: None,
        force_encode: false,
    };
    let mut built = planner::build(info, req, caps, &opts)?;
    if let Some(parent) = req.output.parent()
        && !parent.as_os_str().is_empty()
        && !parent.is_dir()
    {
        return Err(ExportError::InvalidRequest(format!(
            "the output folder {} does not exist",
            parent.display()
        )));
    }
    let part = PartFile(Some(built.part.clone()));
    remove_with_retries(&built.part);
    let mut rep = Reporter::new(on_progress);
    if cancel.load(Ordering::Relaxed) {
        return Err(ExportError::Canceled);
    }

    let mut attempts = 0u32;
    if built.plan.file_copy {
        attempts = 1;
        copy_file(&req.input, &built.part, &mut rep, cancel)?;
    } else {
        #[cfg(test)]
        if let Some(scale) = test_hooks::FIRST_ATTEMPT_SCALE.with(|c| c.get())
            && built.encoder.is_some()
        {
            opts.video_bps = Some((built.plan.video.bitrate_bps as f64 * scale) as u64);
            built = planner::build(info, req, caps, &opts)?;
        }
        let mut hw_fallback_used = false;
        let mut corrective = 0u32;
        let mut retry_stage: Option<Stage> = None;
        let mut only_last_pass = false;
        loop {
            attempts += 1;
            if let Err((e, saw_progress)) =
                execute(&built, caps, only_last_pass, retry_stage, &mut rep, cancel)
            {
                let next = built
                    .encoder
                    .filter(|e| *e != planner::Encoder::X264)
                    .and_then(|e| e.next_hardware(caps));
                if matches!(e, ExportError::Ffmpeg { .. })
                    && !saw_progress
                    && !hw_fallback_used
                    && let Some(next) = next
                {
                    log::warn!(
                        "{} failed before any progress, retrying with {}: {e}",
                        built.plan.video.encoder,
                        next.name()
                    );
                    hw_fallback_used = true;
                    attempts -= 1;
                    opts.encoder = Some(next);
                    built = planner::build(info, req, caps, &opts)?;
                    only_last_pass = false;
                    continue;
                }
                return Err(e);
            }
            let size = std::fs::metadata(&built.part)?.len();
            let Preset::TargetSize { bytes: target } = req.preset else {
                break;
            };
            if size <= target {
                break;
            }
            if built.plan.video.copy {
                log::info!("video copy came out at {size} bytes over {target}, encoding instead");
                opts.force_encode = true;
                built = planner::build(info, req, caps, &opts)?;
                retry_stage = None;
                only_last_pass = false;
                continue;
            }
            if corrective == MAX_CORRECTIVE {
                return Err(ExportError::OverTarget {
                    bytes: size,
                    target,
                });
            }
            corrective += 1;
            let over = (size as f64 / target as f64 - 1.0) * 100.0;
            let bps = built.plan.video.bitrate_bps as f64 * target as f64 / size as f64
                * CORRECTIVE_MARGIN;
            log::info!(
                "export is {size} bytes, {over:.1} % over {target}; re-encoding at {bps:.0} bps"
            );
            opts.video_bps = Some((bps.floor() as u64).max(1));
            built = planner::build(info, req, caps, &opts)?;
            only_last_pass = built.plan.video.two_pass;
            retry_stage = Some(Stage::Retrying {
                attempt: corrective,
                over_percent: over as f32,
            });
        }
    }

    rep.emit(Stage::Finishing, 1.0, true);
    rename_with_retries(&built.part, &req.output)?;
    part.disarm();
    let bytes = std::fs::metadata(&req.output)?.len();
    drop(work);
    Ok(ExportResult {
        output: req.output.clone(),
        bytes,
        attempts,
        plan: built.plan,
    })
}

/// Runs the passes of one attempt. The error carries whether any progress was seen.
pub(crate) fn execute(
    built: &Built,
    caps: &FfmpegCaps,
    only_last_pass: bool,
    retry_stage: Option<Stage>,
    rep: &mut Reporter,
    cancel: &AtomicBool,
) -> Result<(), (ExportError, bool)> {
    let plan = &built.plan;
    let n = plan.passes.len();
    let first = if only_last_pass {
        n.saturating_sub(1)
    } else {
        0
    };
    let range_us = ((plan.out_s - plan.in_s) * 1e6).max(1.0);
    for (i, args) in plan.passes.iter().enumerate().skip(first) {
        let (stage, lo, hi) = if let Some(s) = retry_stage {
            (s, 0.0, 1.0)
        } else if plan.video.copy {
            let s = if plan.audio.copy || plan.audio.tracks == 0 {
                Stage::Copying
            } else {
                Stage::Mixing
            };
            (s, 0.0, 1.0)
        } else if n == 2 {
            let pass = i as u32 + 1;
            let (lo, hi) = if pass == 1 {
                (0.0, FIRST_PASS_SHARE)
            } else {
                (FIRST_PASS_SHARE, 1.0)
            };
            (Stage::Encoding { pass, passes: 2 }, lo, hi)
        } else {
            (Stage::Encoding { pass: 1, passes: 1 }, 0.0, 1.0)
        };
        rep.emit(stage, lo, true);
        let mut saw = false;
        let r = run_ffmpeg(
            &caps.path,
            args,
            StdoutMode::Progress,
            Limits {
                timeout: None,
                stall: Some(STALL),
            },
            Some(cancel),
            &mut |tick| match tick {
                // Audio can advance `out_time` while a video encoder fails to open, so only
                // written video frames count as the encoder having made progress.
                Tick::Frames(n) => saw |= n > 0,
                Tick::Time(t) => {
                    let f = (t as f64 / range_us).clamp(0.0, 1.0) as f32;
                    rep.emit(stage, lo + (hi - lo) * f, false);
                }
            },
        );
        if let Err(e) = r {
            return Err((e, saw || i > first));
        }
    }
    Ok(())
}

/// Throttles progress callbacks.
pub(crate) struct Reporter<'a> {
    f: &'a mut dyn FnMut(Progress),
    last: Option<(Instant, Stage)>,
}

impl<'a> Reporter<'a> {
    pub(crate) fn new(f: &'a mut dyn FnMut(Progress)) -> Self {
        Reporter { f, last: None }
    }

    fn emit(&mut self, stage: Stage, fraction: f32, force: bool) {
        let due = match self.last {
            None => true,
            Some((t, s)) => force || s != stage || t.elapsed() >= PROGRESS_INTERVAL,
        };
        if due {
            self.last = Some((Instant::now(), stage));
            (self.f)(Progress {
                stage,
                fraction: fraction.clamp(0.0, 1.0),
            });
        }
    }
}

/// Copies the whole file with progress and cancellation.
fn copy_file(
    from: &Path,
    to: &Path,
    rep: &mut Reporter,
    cancel: &AtomicBool,
) -> Result<(), ExportError> {
    let mut src = File::open(from)?;
    let total = src.metadata()?.len().max(1);
    let mut dst = File::create(to)?;
    let mut buf = vec![0u8; 1 << 20];
    let mut done = 0u64;
    rep.emit(Stage::Copying, 0.0, true);
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(ExportError::Canceled);
        }
        let n = src.read(&mut buf)?;
        if n == 0 {
            break;
        }
        dst.write_all(&buf[..n])?;
        done += n as u64;
        rep.emit(Stage::Copying, done as f32 / total as f32, false);
    }
    dst.sync_all()?;
    Ok(())
}

/// Deletes the partial output on drop unless disarmed.
pub(crate) struct PartFile(pub(crate) Option<PathBuf>);

impl PartFile {
    pub(crate) fn disarm(mut self) {
        self.0 = None;
    }
}

impl Drop for PartFile {
    fn drop(&mut self) {
        if let Some(p) = self.0.take() {
            remove_with_retries(&p);
        }
    }
}

/// Removes a file, retrying briefly (a just-killed FFmpeg or a scanner may still hold it).
pub(crate) fn remove_with_retries(p: &Path) {
    for i in 0..10 {
        match std::fs::remove_file(p) {
            Ok(()) => return,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
            Err(e) => {
                if i == 9 {
                    log::warn!("could not remove {}: {e}", p.display());
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

/// Renames `from` over `to`, retrying while antivirus or indexers hold the new file.
pub(crate) fn rename_with_retries(from: &Path, to: &Path) -> Result<(), ExportError> {
    let mut last = None;
    for _ in 0..20 {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last = Some(e);
                std::thread::sleep(Duration::from_millis(150));
            }
        }
    }
    Err(ExportError::Io(
        last.unwrap_or_else(|| std::io::Error::other("rename failed")),
    ))
}

/// A uniquely named folder under the temp directory, removed on drop.
pub(crate) struct WorkDir {
    pub(crate) path: PathBuf,
}

impl WorkDir {
    pub(crate) fn create() -> Result<Self, ExportError> {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        for _ in 0..100 {
            let seq = SEQ.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "yoink-export-{}-{nanos:x}-{seq}",
                std::process::id()
            ));
            match std::fs::create_dir(&path) {
                Ok(()) => return Ok(WorkDir { path }),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
            }
        }
        Err(ExportError::Io(std::io::Error::other(
            "could not create a temporary folder",
        )))
    }
}

impl Drop for WorkDir {
    fn drop(&mut self) {
        for _ in 0..10 {
            match std::fs::remove_dir_all(&self.path) {
                Ok(()) => return,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
                Err(_) => std::thread::sleep(Duration::from_millis(50)),
            }
        }
        log::warn!("could not remove {}", self.path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reporter_throttles() {
        let mut got = Vec::new();
        {
            let mut f = |p: Progress| got.push(p);
            let mut r = Reporter::new(&mut f);
            r.emit(Stage::Copying, 0.0, false);
            for i in 0..100 {
                r.emit(Stage::Copying, i as f32 / 100.0, false);
            }
            r.emit(Stage::Finishing, 1.0, false);
            r.emit(Stage::Finishing, 1.5, true);
        }
        assert_eq!(got.len(), 3);
        assert_eq!(got[1].stage, Stage::Finishing);
        assert_eq!(got[2].fraction, 1.0);
    }

    #[test]
    fn work_dir_is_unique_and_removed() {
        let a = WorkDir::create().unwrap();
        let b = WorkDir::create().unwrap();
        assert_ne!(a.path, b.path);
        std::fs::write(a.path.join("x264-0.log"), b"stats").unwrap();
        let (pa, pb) = (a.path.clone(), b.path.clone());
        drop(a);
        drop(b);
        assert!(!pa.exists() && !pb.exists());
    }

    #[test]
    fn part_file_cleanup() {
        let w = WorkDir::create().unwrap();
        let p = w.path.join("x.part.mp4");
        std::fs::write(&p, b"partial").unwrap();
        drop(PartFile(Some(p.clone())));
        assert!(!p.exists());
        let q = w.path.join("y.part.mp4");
        std::fs::write(&q, b"done").unwrap();
        PartFile(Some(q.clone())).disarm();
        assert!(q.exists());
        let out = w.path.join("y.mp4");
        std::fs::write(&out, b"old").unwrap();
        rename_with_retries(&q, &out).unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), b"done");
    }
}
