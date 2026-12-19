// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The video thread: frame clock, capture, encoder submit/pump, ring push (architecture 7.2,
//! 7.5). It creates and owns everything COM/MF-related it uses.

use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::mpsc::SyncSender;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use yoink_capture::{CaptureError, CaptureStats, CaptureTarget, FrameSource};
use yoink_encode::{EncoderStats, SubmitResult, create_video_encoder};
use yoink_media::ReplayRing;
use yoink_proto::settings::Settings;
use yoink_win::perf::{ThreadPriority, set_current_thread_name, set_current_thread_priority};
use yoink_win::{ComGuard, DisplayOwner, GpuDevice, PreciseTimer, QpcClock};

use crate::config;
use crate::error::{PipelineError, codes};
use crate::frameclock::{FrameClock, Wake};
use crate::fullscreen_guard::{self, Action, Guard, HiddenAt, HideHook, Inputs, LOG_PREFIX};

/// Most tokens collected by one `pump` (the slot pool has 6; repeats can hand a token out again,
/// so allow plenty). Fixed-size so the tick does not allocate.
const MAX_RELEASES: usize = 64;
/// How long the stop path waits for the encoder to give back outstanding tokens.
const STOP_DRAIN: Duration = Duration::from_millis(500);
/// Test hook: the video thread fails once, this many seconds after it became ready.
pub const ENV_TEST_FAIL_AFTER: &str = "YOINK_TEST_FAIL_VIDEO_AFTER_S";

/// After a retarget, the report waits at most this long for the loop to be on time again.
const RETARGET_REPORT_MAX: Duration = Duration::from_secs(2);

/// A retarget waiting to be reported (see the loop).
#[derive(Clone, Copy, Debug)]
struct Retargeted {
    from: isize,
    to: isize,
    /// How long `FrameSource::retarget` took.
    took: Duration,
    /// When it finished.
    at: Instant,
    /// `VideoShared::dropped` before it.
    dropped_before: u64,
}

/// The test failure fires only once per process.
static TEST_FAILURE_USED: AtomicBool = AtomicBool::new(false);

/// What the video thread reports when it is ready.
#[derive(Clone, Debug)]
pub struct VideoReady {
    /// Encoded width.
    pub width: u32,
    /// Encoded height.
    pub height: u32,
    /// Encoder friendly name.
    pub encoder: String,
    /// The captured display is HDR.
    pub source_hdr: bool,
}

/// Per-second snapshots of the encoder and capture counters.
#[derive(Clone, Copy, Debug, Default)]
pub struct VideoSnapshot {
    /// Encoder counters and latency.
    pub encoder: EncoderStats,
    /// Capture counters.
    pub capture: CaptureStats,
}

/// State shared between the video thread and the pipeline owner.
#[derive(Default)]
pub struct VideoShared {
    /// Set by the owner to stop the thread.
    pub stop: AtomicBool,
    /// Set by the thread when it has ended (with or without error).
    pub ended: AtomicBool,
    /// Frames accepted by the encoder.
    pub submitted: AtomicU64,
    /// Accepted frames that were repeats (`fresh == false`).
    pub repeated: AtomicU64,
    /// Slots skipped: encoder not ready, or skipped after a stall.
    pub dropped: AtomicU64,
    /// Access units pushed into the ring.
    pub encoded: AtomicU64,
    /// IDR access units among them (decided by the bitstream).
    pub keyframes: AtomicU64,
    /// The error that ended the thread.
    pub error: Mutex<Option<PipelineError>>,
    /// Refreshed about once per second by the thread.
    pub snapshot: Mutex<VideoSnapshot>,
    /// Capture the mouse cursor. Set by the owner (live setting); the thread applies a change
    /// at its next tick.
    pub cursor: AtomicBool,
    /// Retarget request slot: an `HMONITOR` the capture should move to, 0 = none. Written by
    /// the owner (main thread), read once per frame by the thread, which clears it and calls
    /// `FrameSource::retarget` (also when it names the monitor already captured: the main
    /// thread decides whether a move is wanted). A failed retarget is not retried.
    pub want_monitor: AtomicIsize,
    /// The `HMONITOR` actually being captured (set by the thread at start and after a
    /// retarget); the save toast shows there.
    pub monitor: AtomicIsize,
    /// The captured display is in HDR mode now: set by the thread at start, about once per
    /// second (the capture re-reads the display state that often) and after a retarget. Shared
    /// with the saver, so a clip's `hdr_tonemapped` is the state at the time of the save.
    pub hdr: Arc<AtomicBool>,
    /// The fullscreen guard holds the capture released: the picture is hidden and the clip
    /// repeats its last picture (status warning `picture_hidden`). Set by the thread.
    pub picture_hidden: AtomicBool,
    /// The latest frame-slot time spent with the picture hidden. Set by the thread at every
    /// such slot; shared with the saver, which marks a clip `picture_frozen` from it.
    pub picture_hidden_at: Arc<HiddenAt>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl VideoShared {
    /// The error the thread ended with, if any.
    pub fn error(&self) -> Option<PipelineError> {
        lock(&self.error).clone()
    }

    /// The last per-second snapshot.
    pub fn snapshot(&self) -> VideoSnapshot {
        *lock(&self.snapshot)
    }
}

/// Everything the thread needs.
pub struct VideoParams {
    /// The D3D11 device (on the capture monitor's adapter).
    pub gpu: GpuDevice,
    /// The pipeline clock.
    pub clock: Arc<QpcClock>,
    /// The ring.
    pub ring: Arc<ReplayRing>,
    /// Settings of this pipeline run.
    pub settings: Settings,
    /// HMONITOR to capture.
    pub monitor: isize,
}

/// Starts the thread. The result of its setup arrives on `ready`.
pub fn spawn(
    params: VideoParams,
    shared: Arc<VideoShared>,
    ready: SyncSender<Result<VideoReady, PipelineError>>,
) -> std::io::Result<JoinHandle<()>> {
    std::thread::Builder::new()
        .name("yoink-video".into())
        .spawn(move || {
            set_current_thread_name("yoink-video");
            if let Err(e) = set_current_thread_priority(ThreadPriority::Highest) {
                log::warn!("video thread: SetThreadPriority failed: {e}");
            }
            let r = run(params, &shared, &ready);
            if let Err(e) = r {
                log::error!("video thread ended: {e}");
                // If setup failed, the caller learns it from `ready`; otherwise from `error`.
                let _ = ready.try_send(Err(e.clone()));
                *lock(&shared.error) = Some(e);
            }
            shared.ended.store(true, Ordering::Release);
        })
}

fn run(
    p: VideoParams,
    shared: &VideoShared,
    ready: &SyncSender<Result<VideoReady, PipelineError>>,
) -> Result<(), PipelineError> {
    let _com = ComGuard::init_mta()
        .map_err(|e| PipelineError::new(codes::CAPTURE_FAILED, format!("COM: {e}")))?;
    let s = &p.settings;
    let fps = s.video.fps.max(1);
    let mut source = FrameSource::new(
        &p.gpu,
        p.clock.clone(),
        &config::capture_config(s, p.monitor),
    )
    .map_err(|e| PipelineError::new(codes::CAPTURE_FAILED, e.to_string()))?;
    let (width, height) = source.output_size();
    let mut encoder = create_video_encoder(&p.gpu, &config::encoder_config(s, width, height))
        .map_err(|e| {
            let code = match e {
                yoink_encode::EncodeError::NoEncoder { .. } => codes::NO_ENCODER,
                _ => codes::ENCODER_FAILED,
            };
            PipelineError::new(code, e.to_string())
        })?;
    let timer = PreciseTimer::new()
        .map_err(|e| PipelineError::new(codes::INTERNAL, format!("timer: {e}")))?;
    let source_hdr = source.stats().hdr;
    shared.hdr.store(source_hdr, Ordering::Release);
    let _ = ready.try_send(Ok(VideoReady {
        width,
        height,
        encoder: encoder.info().name.clone(),
        source_hdr,
    }));

    let fail_at = test_failure_deadline();
    let started = Instant::now();
    let clock = FrameClock::new(p.clock.now(), fps);
    let interval = clock.interval();
    let ring = &*p.ring;
    let mut releases = [0u32; MAX_RELEASES];
    let mut outstanding: i64 = 0;
    let mut n: i64 = 0;
    let mut ticks_since_snapshot = 0u32;
    let mut cursor = s.capture.cursor;
    let mut moved: Option<Retargeted> = None;
    shared.monitor.store(p.monitor, Ordering::Release);
    // The fullscreen guard, fed about four times per second.
    let guard_every = (fps / 4).max(1);
    let mut ticks_since_guard = 0u32;
    let mut owner = OwnerWatch::new(p.monitor);
    let mut guard = Guard::new();
    let hide_hook = fullscreen_guard::test_hook().map(|d| HideHook {
        until: p.clock.now() + duration_hns(d),
    });

    let result = loop {
        if shared.stop.load(Ordering::Acquire) {
            break Ok(());
        }
        timer.sleep_until(&p.clock, clock.tick_time(n));
        if let Wake::SkipTo(target) = clock.on_wake(n, p.clock.now()) {
            shared
                .dropped
                .fetch_add((target - n) as u64, Ordering::Relaxed);
            n = target;
            continue;
        }
        // After a retarget: report once the loop is on time again (the slots it lost while the
        // capture session was replaced are counted by then), or after 2 s at the latest.
        if let Some(r) = moved
            && (p.clock.now() <= clock.tick_time(n) + interval
                || r.at.elapsed() >= RETARGET_REPORT_MAX)
        {
            moved = None;
            let skipped = shared.dropped.load(Ordering::Relaxed) - r.dropped_before;
            log::info!(
                "video thread: capture retargeted from monitor {:#x} to {:#x} in {} ms, {skipped} \
                 frame slots skipped",
                r.from,
                r.to,
                r.took.as_millis()
            );
        }
        let want_cursor = shared.cursor.load(Ordering::Relaxed);
        if want_cursor != cursor {
            cursor = want_cursor;
            source.set_cursor(cursor);
            log::info!(
                "video thread: cursor capture {}",
                if cursor { "on" } else { "off" }
            );
        }
        // The retarget request slot: one atomic load per frame.
        let want = shared.want_monitor.load(Ordering::Acquire);
        if want != 0 {
            // A newer request that arrived meanwhile stays in the slot for the next frame.
            let _ =
                shared
                    .want_monitor
                    .compare_exchange(want, 0, Ordering::AcqRel, Ordering::Relaxed);
            let dropped_before = shared.dropped.load(Ordering::Relaxed);
            let t = Instant::now();
            let r = retarget(&mut source, shared, want);
            if r.is_ok() {
                // A new session is open (on the new display or the old one): start over.
                if guard.picture_hidden() {
                    log::info!("{LOG_PREFIX} the recording moved; taking the screen back");
                }
                owner = OwnerWatch::new(shared.monitor.load(Ordering::Acquire));
                guard.reset();
                shared.picture_hidden.store(false, Ordering::Release);
            }
            match r {
                Err(e) => break Err(e),
                Ok(Some(from)) => {
                    moved = Some(Retargeted {
                        from,
                        to: want,
                        took: t.elapsed(),
                        at: Instant::now(),
                        dropped_before,
                    });
                }
                Ok(None) => {}
            }
        }
        if fail_at.is_some_and(|d| started.elapsed() >= d)
            && !TEST_FAILURE_USED.swap(true, Ordering::AcqRel)
        {
            break Err(PipelineError::new(
                codes::TEST_FAILURE,
                format!("{ENV_TEST_FAIL_AFTER} test failure"),
            ));
        }

        ticks_since_guard += 1;
        if ticks_since_guard >= guard_every {
            ticks_since_guard = 0;
            if let Err(e) = guard_feed(
                &mut guard,
                &mut source,
                shared,
                p.clock.now(),
                &mut owner,
                hide_hook.as_ref(),
            ) {
                break Err(e);
            }
        }

        // 1. Collect finished access units and released inputs.
        let mut nrel = 0usize;
        let pumped = encoder.pump(
            &mut |f| {
                ring.push_video(f.pts, f.keyframe, f.data);
                shared.encoded.fetch_add(1, Ordering::Relaxed);
                if f.keyframe {
                    shared.keyframes.fetch_add(1, Ordering::Relaxed);
                }
            },
            &mut |t| {
                if nrel < MAX_RELEASES {
                    releases[nrel] = t;
                    nrel += 1;
                } else {
                    // Cannot happen with a 6-slot pool; never grow on this thread.
                    log::warn!("video thread: release overflow, token {t} dropped");
                }
            },
        );
        for &t in &releases[..nrel] {
            source.release(t);
        }
        outstanding -= nrel as i64;
        if let Err(e) = pumped {
            break Err(encode_error(e));
        }

        // 2. The frame for this slot, 3. submit it.
        let pts = clock.slot_time(n);
        let (token, fresh, submitted) = match source.frame_for_slot(pts, interval) {
            Ok(f) => (
                f.token,
                f.fresh,
                encoder.try_submit(f.texture, f.token, pts),
            ),
            Err(e) => break Err(PipelineError::new(codes::CAPTURE_FAILED, e.to_string())),
        };
        if guard.picture_hidden() {
            shared.picture_hidden_at.set(pts);
        }
        match submitted {
            Ok(SubmitResult::Accepted) => {
                outstanding += 1;
                shared.submitted.fetch_add(1, Ordering::Relaxed);
                if !fresh {
                    shared.repeated.fetch_add(1, Ordering::Relaxed);
                }
            }
            Ok(SubmitResult::NotReady) => {
                // The encoder took no reference: give the hand-out back ourselves.
                source.release(token);
                shared.dropped.fetch_add(1, Ordering::Relaxed);
            }
            Err(e) => {
                source.release(token);
                break Err(encode_error(e));
            }
        }

        ticks_since_snapshot += 1;
        if ticks_since_snapshot >= fps {
            ticks_since_snapshot = 0;
            let capture = source.stats();
            shared.hdr.store(capture.hdr, Ordering::Release);
            *lock(&shared.snapshot) = VideoSnapshot {
                encoder: encoder.stats(),
                capture,
            };
        }
        n += 1;
    };

    // Stop: no more submits; pump until outstanding tokens come back or 500 ms pass. Encoded
    // frames that still come out go into the ring (harmless; it is dropped with the pipeline).
    let deadline = Instant::now() + STOP_DRAIN;
    while outstanding > 0 && Instant::now() < deadline {
        let mut nrel = 0usize;
        let r = encoder.pump(&mut |_| {}, &mut |t| {
            if nrel < MAX_RELEASES {
                releases[nrel] = t;
                nrel += 1;
            }
        });
        for &t in &releases[..nrel] {
            source.release(t);
        }
        outstanding -= nrel as i64;
        if r.is_err() {
            break;
        }
        if outstanding > 0 {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    if outstanding > 0 {
        log::warn!("video thread: {outstanding} encoder input(s) not returned at stop");
    }
    drop(encoder);
    drop(source);
    result
}

/// Moves the capture to monitor `to`; returns the monitor it came from (None when it stayed
/// after a failure). The output size, encoder and ring stay (D-06). A lost
/// device ends the thread (the usual restart path); any other failure is logged and the capture
/// goes back to the monitor it had (`FrameSource::retarget` drops the old session before it
/// starts the new one); only if that fails too does the thread end.
fn retarget(
    source: &mut FrameSource,
    shared: &VideoShared,
    to: isize,
) -> Result<Option<isize>, PipelineError> {
    let from = shared.monitor.load(Ordering::Acquire);
    match source.retarget(CaptureTarget::Monitor(to)) {
        Ok(()) => {
            shared.monitor.store(to, Ordering::Release);
            shared.hdr.store(source.stats().hdr, Ordering::Release);
            Ok(Some(from))
        }
        Err(e @ CaptureError::DeviceLost(_)) => Err(PipelineError::new(
            codes::CAPTURE_FAILED,
            format!("retarget to monitor {to:#x}: {e}"),
        )),
        Err(e) => {
            log::warn!(
                "video thread: retarget to monitor {to:#x} failed ({e}); staying on {from:#x}"
            );
            source
                .retarget(CaptureTarget::Monitor(from))
                .map_err(|e2| {
                    PipelineError::new(
                        codes::CAPTURE_FAILED,
                        format!("capture lost after a failed retarget: {e2}"),
                    )
                })
                .map(|()| None)
        }
    }
}

/// How long the fullscreen guard waits before it opens the display again after it could not
/// open or read it.
const OWNER_RETRY: yoink_media::Hns = 5 * yoink_media::HNS_PER_SEC;

/// Whether another program owns the recorded display, for the fullscreen guard. Opens
/// [`DisplayOwner`] on the first reading, and again at most every [`OWNER_RETRY`] after it
/// could not be opened or read; meanwhile the display counts as free.
struct OwnerWatch {
    monitor: isize,
    owner: Option<DisplayOwner>,
    retry_at: yoink_media::Hns,
    said_watching: bool,
    said_unavailable: bool,
}

impl OwnerWatch {
    fn new(monitor: isize) -> OwnerWatch {
        OwnerWatch {
            monitor,
            owner: None,
            retry_at: yoink_media::Hns::MIN,
            said_watching: false,
            said_unavailable: false,
        }
    }

    fn owned(&mut self, now: yoink_media::Hns) -> bool {
        if self.owner.is_none() {
            if now < self.retry_at {
                return false;
            }
            self.owner = DisplayOwner::open(self.monitor);
            if self.owner.is_some() && !self.said_watching {
                self.said_watching = true;
                log::info!("{LOG_PREFIX} watching the recorded display");
            }
        }
        match self.owner.as_ref().and_then(DisplayOwner::owned) {
            Some(owned) => owned,
            None => {
                self.owner = None;
                self.retry_at = now + OWNER_RETRY;
                if !self.said_unavailable {
                    self.said_unavailable = true;
                    log::warn!(
                        "{LOG_PREFIX} cannot tell whether another program owns the recorded \
                         display; trying again every 5 s"
                    );
                }
                false
            }
        }
    }
}

/// One reading of the fullscreen guard (or the test hook's), the action it asks for, one log
/// line per action, and the published state. A lost device on resume ends the thread (the usual
/// restart path); any other resume failure is logged and tried again a second later.
fn guard_feed(
    guard: &mut Guard,
    source: &mut FrameSource,
    shared: &VideoShared,
    now: yoink_media::Hns,
    owner: &mut OwnerWatch,
    hook: Option<&HideHook>,
) -> Result<(), PipelineError> {
    let real = Inputs {
        now,
        owned: owner.owned(now),
    };
    match guard.step(hook.map_or(real, |h| h.apply(real))) {
        Action::None => {}
        Action::Suspend => {
            log::info!(
                "{LOG_PREFIX} another program owns the recorded display; letting go of the screen"
            );
            source.suspend();
        }
        Action::Resume => {
            log::info!("{LOG_PREFIX} the display is free again; taking the screen back");
            match source.resume() {
                Ok(()) => {}
                Err(e @ CaptureError::DeviceLost(_)) => {
                    return Err(PipelineError::new(
                        codes::CAPTURE_FAILED,
                        format!("resume after the fullscreen guard: {e}"),
                    ));
                }
                Err(e) => {
                    guard.resume_failed();
                    log::warn!("{LOG_PREFIX} taking the screen back failed ({e}); trying again");
                }
            }
        }
    }
    shared
        .picture_hidden
        .store(guard.picture_hidden(), Ordering::Release);
    Ok(())
}

/// A duration in 100 ns units.
fn duration_hns(d: Duration) -> yoink_media::Hns {
    i64::try_from(d.as_nanos() / 100).unwrap_or(i64::MAX)
}

fn encode_error(e: yoink_encode::EncodeError) -> PipelineError {
    PipelineError::new(codes::ENCODER_FAILED, e.to_string())
}

fn test_failure_deadline() -> Option<Duration> {
    let v = std::env::var(ENV_TEST_FAIL_AFTER).ok()?;
    let s: f64 = v.trim().parse().ok()?;
    (s.is_finite() && s >= 0.0).then(|| Duration::from_secs_f64(s))
}
