// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The capture pipeline: clock, GPU device, ring, video thread and audio engine (architecture
//! 11.2). One `Pipeline` is one run; a restart builds a new one (new clock, new empty ring).

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{RecvTimeoutError, sync_channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use yoink_audio::sessions::SessionProcess;
use yoink_audio::{AudioEngine, RoutingPolicy, TrackStats};
use yoink_media::{ReplayRing, TRACK_COUNT, TrackId};
use yoink_proto::settings::{GpuPriority, Settings};
use yoink_proto::status::RecorderState;
use yoink_win::{GpuDevice, QpcClock};

use crate::audio_sink::{RingSink, SinkCounters};
use crate::config;
use crate::error::{PipelineError, codes};
use crate::video::{self, VideoParams, VideoReady, VideoShared};

/// How long `start` waits for the video thread to open capture and encoder.
const READY_TIMEOUT: Duration = Duration::from_secs(15);

/// Facts about a running pipeline.
#[derive(Clone, Debug)]
pub struct PipelineInfo {
    /// Encoded width.
    pub width: u32,
    /// Encoded height.
    pub height: u32,
    /// Frame rate.
    pub fps: u32,
    /// Target video bitrate, kbps.
    pub bitrate_kbps: u32,
    /// Encoder friendly name.
    pub encoder: String,
    /// The captured display is HDR.
    pub source_hdr: bool,
    /// HDR is tonemapped to SDR (setting).
    pub hdr_tonemap: bool,
    /// Replay length, seconds.
    pub seconds: u32,
    /// Ring ceiling, bytes.
    pub max_bytes: u64,
    /// The captured monitor (an `HMONITOR`); the save toast shows there.
    pub monitor: isize,
}

/// A running pipeline.
pub struct Pipeline {
    /// A clone of the video thread's device (COM reference), for live GPU priority changes and
    /// encoder listing.
    gpu: GpuDevice,
    clock: Arc<QpcClock>,
    ring: Arc<ReplayRing>,
    video: Arc<VideoShared>,
    video_thread: Option<JoinHandle<()>>,
    audio: Option<AudioEngine>,
    sink: Arc<SinkCounters>,
    info: PipelineInfo,
    started: Instant,
}

impl Pipeline {
    /// Builds and starts everything. `game_pid` is the current game (always None until game
    /// detection exists, task T2.3); it goes into the audio routing policy.
    pub fn start(settings: &Settings, game_pid: Option<u32>) -> Result<Pipeline, PipelineError> {
        let policy = config::routing_policy(settings, game_pid, std::process::id());
        Self::start_with_policy(settings, policy)
    }

    /// [`start`](Self::start) with an explicit audio routing policy. Only `selftest sync` uses
    /// this directly: it records its own child process, so it cannot list its own pid.
    pub fn start_with_policy(
        settings: &Settings,
        policy: RoutingPolicy,
    ) -> Result<Pipeline, PipelineError> {
        let t_start = Instant::now();
        let clock = Arc::new(QpcClock::new());
        let monitor = config::resolve_monitor(&settings.capture.display);
        let gpu = GpuDevice::for_monitor(Some(monitor))
            .map_err(|e| PipelineError::new(codes::CAPTURE_FAILED, format!("GPU device: {e}")))?;
        log::info!(
            "pipeline: adapter \"{}\" (vendor {:#06x}), monitor {monitor:#x}",
            gpu.adapter_name,
            gpu.vendor_id
        );
        if settings.performance.gpu_priority == GpuPriority::Low
            && let Err(e) = gpu.set_gpu_thread_priority(-2)
        {
            log::warn!("SetGPUThreadPriority(-2) failed: {e}");
        }

        let ring_cfg = config::ring_config(settings);
        let max_bytes = ring_cfg.max_bytes;
        let fps = settings.video.fps.max(1);
        let ring = Arc::new(ReplayRing::new(ring_cfg, fps));

        let shared = Arc::new(VideoShared::default());
        shared
            .cursor
            .store(settings.capture.cursor, Ordering::Relaxed);
        let gpu_keep = gpu.clone();
        let (tx, rx) = sync_channel::<Result<VideoReady, PipelineError>>(1);
        let handle = video::spawn(
            VideoParams {
                gpu,
                clock: clock.clone(),
                ring: ring.clone(),
                settings: settings.clone(),
                monitor,
            },
            shared.clone(),
            tx,
        )
        .map_err(|e| PipelineError::new(codes::INTERNAL, format!("video thread: {e}")))?;
        let ready = match rx.recv_timeout(READY_TIMEOUT) {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => {
                let _ = handle.join();
                return Err(e);
            }
            Err(RecvTimeoutError::Timeout) => {
                // Leave the thread to notice the stop flag; do not block on it.
                shared.stop.store(true, Ordering::Release);
                return Err(PipelineError::new(
                    codes::CAPTURE_FAILED,
                    "capture and encoder did not start within 15 s",
                ));
            }
            Err(RecvTimeoutError::Disconnected) => {
                let _ = handle.join();
                return Err(shared.error().unwrap_or_else(|| {
                    PipelineError::new(codes::INTERNAL, "video thread exited during start")
                }));
            }
        };

        let sink = Arc::new(SinkCounters::default());
        let audio = match AudioEngine::start(
            clock.clone(),
            policy,
            Box::new(RingSink::new(
                ring.clone(),
                settings.audio.bitrate_kbps,
                sink.clone(),
            )),
        ) {
            Ok(a) => Some(a),
            Err(e) => {
                // Audio problems never stop recording; the tracks stay empty.
                log::error!("audio engine failed to start: {e}; recording video only");
                None
            }
        };

        let info = PipelineInfo {
            width: ready.width,
            height: ready.height,
            fps,
            bitrate_kbps: settings.video.bitrate_kbps,
            encoder: ready.encoder,
            source_hdr: ready.source_hdr,
            hdr_tonemap: settings.video.hdr_tonemap,
            seconds: settings.replay.seconds,
            max_bytes,
            monitor,
        };
        log::info!(
            "pipeline started in {} ms: {}x{} @ {} fps, {} kbps, encoder \"{}\", ring {} s / {} bytes",
            t_start.elapsed().as_millis(),
            info.width,
            info.height,
            info.fps,
            info.bitrate_kbps,
            info.encoder,
            info.seconds,
            info.max_bytes
        );
        Ok(Pipeline {
            gpu: gpu_keep,
            clock,
            ring,
            video: shared,
            video_thread: Some(handle),
            audio,
            sink,
            info,
            started: Instant::now(),
        })
    }

    /// Stops the video thread and the audio engine (in parallel: the video thread is told to
    /// stop first, the engine is stopped while it drains), then joins the video thread.
    pub fn stop(mut self) {
        let t = Instant::now();
        self.video.stop.store(true, Ordering::Release);
        if let Some(a) = self.audio.take() {
            a.stop();
        }
        let audio_ms = t.elapsed().as_millis();
        if let Some(h) = self.video_thread.take() {
            let _ = h.join();
        }
        log::info!(
            "pipeline stopped in {} ms (audio {audio_ms} ms); {} AAC frames, {} failed audio \
             tracks",
            t.elapsed().as_millis(),
            self.sink.frames.load(Ordering::Relaxed),
            self.sink.failed_tracks.load(Ordering::Relaxed)
        );
    }

    /// The error the video thread ended with, if it has ended.
    pub fn failure(&self) -> Option<PipelineError> {
        if !self.video.ended.load(Ordering::Acquire) {
            return None;
        }
        Some(self.video.error().unwrap_or_else(|| {
            PipelineError::new(codes::INTERNAL, "video thread ended unexpectedly")
        }))
    }

    /// `buffering` once the ring holds a GOP (the audio engine starts with the pipeline),
    /// else `starting`.
    pub fn state(&self) -> RecorderState {
        if self.ring.stats().gops > 0 {
            RecorderState::Buffering
        } else {
            RecorderState::Starting
        }
    }

    /// Audio track statistics. Resets the engine's peak levels: only the stats publisher may
    /// call this.
    pub fn audio_stats_resetting_peaks(&self) -> Option<[TrackStats; TRACK_COUNT]> {
        self.audio.as_ref().map(|a| a.stats())
    }

    /// Which track each audio-playing process goes to, as of the audio supervisor's last scan
    /// (empty without an audio engine).
    pub fn audio_routes(&self) -> Vec<(SessionProcess, Option<TrackId>)> {
        self.audio.as_ref().map(|a| a.routes()).unwrap_or_default()
    }

    /// Replaces the audio routing policy (live; mic device and gain included).
    pub fn set_policy(&self, policy: RoutingPolicy) {
        if let Some(a) = &self.audio {
            a.set_policy(policy);
        }
    }

    /// Shows or hides the cursor in the capture (the video thread applies it at its next tick).
    pub fn set_cursor(&self, visible: bool) {
        self.video.cursor.store(visible, Ordering::Relaxed);
    }

    /// Applies `performance.gpu_priority` to the running device (`SetGPUThreadPriority`,
    /// -2 for low, 0 for normal).
    pub fn set_gpu_priority(&self, p: GpuPriority) {
        let v = match p {
            GpuPriority::Low => -2,
            GpuPriority::Normal => 0,
        };
        match self.gpu.set_gpu_thread_priority(v) {
            Ok(()) => log::info!("GPU thread priority set to {v}"),
            Err(e) => log::warn!("SetGPUThreadPriority({v}) failed: {e}"),
        }
    }

    /// The D3D11 device the pipeline runs on.
    pub fn gpu(&self) -> &GpuDevice {
        &self.gpu
    }

    /// The pipeline clock.
    pub fn clock(&self) -> &Arc<QpcClock> {
        &self.clock
    }

    /// The ring.
    pub fn ring(&self) -> &Arc<ReplayRing> {
        &self.ring
    }

    /// Video thread counters.
    pub fn video(&self) -> &VideoShared {
        &self.video
    }

    /// Facts about this run.
    pub fn info(&self) -> &PipelineInfo {
        &self.info
    }

    /// When the pipeline finished starting.
    pub fn started(&self) -> Instant {
        self.started
    }
}

impl Drop for Pipeline {
    fn drop(&mut self) {
        if self.video_thread.is_some() || self.audio.is_some() {
            self.video.stop.store(true, Ordering::Release);
            drop(self.audio.take());
            if let Some(h) = self.video_thread.take() {
                let _ = h.join();
            }
        }
    }
}
