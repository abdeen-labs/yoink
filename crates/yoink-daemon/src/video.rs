// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The video thread: frame clock, capture, encoder submit/pump, ring push (architecture 7.2,
//! 7.5). It creates and owns everything COM/MF-related it uses.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::SyncSender;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use yoink_capture::{CaptureStats, FrameSource};
use yoink_encode::{EncoderStats, SubmitResult, create_video_encoder};
use yoink_media::ReplayRing;
use yoink_proto::settings::Settings;
use yoink_win::perf::{ThreadPriority, set_current_thread_name, set_current_thread_priority};
use yoink_win::{ComGuard, GpuDevice, PreciseTimer, QpcClock};

use crate::config;
use crate::error::{PipelineError, codes};
use crate::frameclock::{FrameClock, Wake};

/// Most tokens collected by one `pump` (the slot pool has 6; repeats can hand a token out again,
/// so allow plenty). Fixed-size so the tick does not allocate.
const MAX_RELEASES: usize = 64;
/// How long the stop path waits for the encoder to give back outstanding tokens.
const STOP_DRAIN: Duration = Duration::from_millis(500);
/// Test hook: the video thread fails once, this many seconds after it became ready.
pub const ENV_TEST_FAIL_AFTER: &str = "YOINK_TEST_FAIL_VIDEO_AFTER_S";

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
        let want_cursor = shared.cursor.load(Ordering::Relaxed);
        if want_cursor != cursor {
            cursor = want_cursor;
            source.set_cursor(cursor);
            log::info!(
                "video thread: cursor capture {}",
                if cursor { "on" } else { "off" }
            );
        }
        if fail_at.is_some_and(|d| started.elapsed() >= d)
            && !TEST_FAILURE_USED.swap(true, Ordering::AcqRel)
        {
            break Err(PipelineError::new(
                codes::TEST_FAILURE,
                format!("{ENV_TEST_FAIL_AFTER} test failure"),
            ));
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
            *lock(&shared.snapshot) = VideoSnapshot {
                encoder: encoder.stats(),
                capture: source.stats(),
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

fn encode_error(e: yoink_encode::EncodeError) -> PipelineError {
    PipelineError::new(codes::ENCODER_FAILED, e.to_string())
}

fn test_failure_deadline() -> Option<Duration> {
    let v = std::env::var(ENV_TEST_FAIL_AFTER).ok()?;
    let s: f64 = v.trim().parse().ok()?;
    (s.is_finite() && s >= 0.0).then(|| Duration::from_secs_f64(s))
}
