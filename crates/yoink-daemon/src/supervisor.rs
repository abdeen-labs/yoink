// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Pipeline supervision on the main thread every 250 ms (architecture 11.4): restart with
//! back-off after a video failure (capture failed, device lost, capture item closed) or a failed
//! start, the keyframe guard, the video-loss guard, the holds (user pause, away, waiting for a
//! game) and the audio engine retry ([`crate::audio_retry`]). The decisions about lock, sleep
//! and display changes are in [`crate::away`] and [`crate::display_change`]; they act through
//! [`Supervisor::set_hold`] and [`Supervisor::restart_now`].

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use yoink_media::{HNS_PER_SEC, Hns};
use yoink_proto::clip::ClipVideo;
use yoink_proto::settings::Settings;
use yoink_proto::status::{PausedReason, RecorderState};

use crate::audio_retry::{AudioRetry, FailLog};
use crate::error::{PipelineError, codes};
use crate::pipeline::Pipeline;
use crate::saver::{HdrNow, SaveSource, Saver};

/// Restart delays, in order; the last one repeats.
pub const BACKOFF_S: [u64; 6] = [1, 2, 5, 10, 30, 60];
/// Healthy running time after which the back-off starts again from the first step.
pub const BACKOFF_RESET: Duration = Duration::from_secs(60);
/// Keyframe guard: no new IDR for this long while frames are submitted.
pub const KEYFRAME_TIMEOUT: Duration = Duration::from_secs(5);
/// Test hook: every restart delay is this many seconds (so a test can tell `recorder.restart`
/// from the back-off).
pub const ENV_TEST_BACKOFF: &str = "YOINK_TEST_BACKOFF_S";
/// Video-loss guard: audio this far ahead of video.
pub const VIDEO_LOSS_HNS: Hns = 5 * HNS_PER_SEC;

/// The restart back-off schedule.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Backoff {
    step: usize,
}

impl Backoff {
    /// The next delay; advances the schedule.
    pub fn next_delay(&mut self) -> Duration {
        let s = BACKOFF_S[self.step.min(BACKOFF_S.len() - 1)];
        self.step = (self.step + 1).min(BACKOFF_S.len() - 1);
        Duration::from_secs(s)
    }

    /// Back to the first step.
    pub fn reset(&mut self) {
        self.step = 0;
    }
}

/// Keyframe guard state: trips when the IDR count stays the same for [`KEYFRAME_TIMEOUT`]
/// while the submitted-frame count grows.
#[derive(Clone, Debug)]
pub struct KeyframeGuard {
    keyframes: u64,
    submitted: u64,
    since: Instant,
}

impl KeyframeGuard {
    /// Starts watching at `now`.
    pub fn new(now: Instant) -> Self {
        Self {
            keyframes: 0,
            submitted: 0,
            since: now,
        }
    }

    /// Feeds the current counters; returns true when the guard trips.
    pub fn check(&mut self, now: Instant, keyframes: u64, submitted: u64) -> bool {
        if keyframes != self.keyframes {
            self.keyframes = keyframes;
            self.submitted = submitted;
            self.since = now;
            return false;
        }
        now.duration_since(self.since) >= KEYFRAME_TIMEOUT && submitted > self.submitted
    }
}

/// Video-loss guard: the newest audio end (over tracks that hold data) is more than 5 s ahead
/// of the video end.
pub fn video_lost(video_end: Hns, audio_end: &[Hns]) -> bool {
    let audio = audio_end.iter().copied().filter(|&e| e != 0).max();
    audio.is_some_and(|a| a - video_end > VIDEO_LOSS_HNS)
}

/// Why the pipeline is deliberately not running.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    /// State `paused` with this reason.
    Paused(PausedReason),
    /// State `waiting` (capture mode "games only" and no game).
    Waiting,
}

/// Owns the pipeline and restarts it.
pub struct Supervisor {
    pipeline: Option<Pipeline>,
    hold: Option<Hold>,
    backoff: Backoff,
    next_start: Instant,
    last_error: Option<PipelineError>,
    state: RecorderState,
    healthy_since: Instant,
    keyframes: KeyframeGuard,
    /// Set while the running pipeline has no audio engine.
    audio_retry: Option<AudioRetry>,
    saver: Arc<Saver>,
}

impl Supervisor {
    /// A supervisor whose first tick starts the pipeline.
    pub fn new(saver: Arc<Saver>) -> Self {
        let now = Instant::now();
        Self {
            pipeline: None,
            hold: None,
            backoff: Backoff::default(),
            next_start: now,
            last_error: None,
            state: RecorderState::Starting,
            healthy_since: now,
            keyframes: KeyframeGuard::new(now),
            audio_retry: None,
            saver,
        }
    }

    /// One supervision step. `game_pid` is the current game (audio policy of a pipeline that
    /// starts now); `game_monitor` its monitor (where such a pipeline captures in `auto` mode).
    pub fn tick(
        &mut self,
        settings: &Settings,
        game_pid: Option<u32>,
        game_monitor: Option<isize>,
    ) {
        let now = Instant::now();
        if self.hold.is_some() {
            return;
        }
        let Some(p) = &self.pipeline else {
            if now < self.next_start {
                self.state = RecorderState::Starting;
                return;
            }
            match Pipeline::start(settings, game_pid, game_monitor) {
                Ok(p) => {
                    self.saver.set_source(Some(save_source(&p)));
                    self.audio_retry = p.audio_error().map(|e| AudioRetry::new(now, e.to_owned()));
                    self.pipeline = Some(p);
                    self.state = RecorderState::Starting;
                    self.healthy_since = now;
                    self.keyframes = KeyframeGuard::new(now);
                }
                Err(e) => self.fail(e, now),
            }
            return;
        };
        if let Some(e) = p.failure() {
            self.restart(e, now);
            return;
        }
        let v = p.video();
        if self.keyframes.check(
            now,
            v.keyframes.load(Ordering::Relaxed),
            v.submitted.load(Ordering::Relaxed),
        ) {
            self.restart(
                PipelineError::new(codes::NO_KEYFRAMES, "no keyframe for 5 s while encoding"),
                now,
            );
            return;
        }
        let rs = p.ring().stats();
        if video_lost(rs.video_end_pts, &rs.audio_end_pts) {
            self.restart(
                PipelineError::new(
                    codes::VIDEO_STALLED,
                    format!(
                        "audio is more than 5 s ahead of video (video ends at {:.1} s)",
                        rs.video_end_pts as f64 / HNS_PER_SEC as f64
                    ),
                ),
                now,
            );
            return;
        }
        self.state = p.state();
        if self.state == RecorderState::Buffering && self.last_error.is_some() {
            log::info!("pipeline buffering again");
            self.last_error = None;
        }
        self.retry_audio(settings, game_pid, now);
        if now.duration_since(self.healthy_since) >= BACKOFF_RESET
            && self.backoff != Backoff::default()
        {
            self.backoff.reset();
        }
    }

    /// Starts the audio engine of a running pipeline that has none, when a retry is due. The
    /// policy is built as it is now (settings and current game).
    fn retry_audio(&mut self, settings: &Settings, game_pid: Option<u32>, now: Instant) {
        let (Some(r), Some(p)) = (&mut self.audio_retry, &mut self.pipeline) else {
            return;
        };
        if !r.due(now) {
            return;
        }
        let policy = crate::config::routing_policy(settings, game_pid, std::process::id());
        match p.attach_audio(policy) {
            Ok(()) => {
                log::info!(
                    "audio engine started after {} attempts (video kept running)",
                    r.succeeded()
                );
                self.audio_retry = None;
            }
            Err(e) => {
                let n = r.attempts() + 1;
                match r.failed(now, e.clone()) {
                    FailLog::Error => {
                        log::error!(
                            "audio engine failed to start (attempt {n}): {e}; retrying in 10 s"
                        )
                    }
                    FailLog::Debug => {
                        log::debug!(
                            "audio engine failed to start (attempt {n}): {e}; retrying in 10 s"
                        )
                    }
                }
            }
        }
    }

    fn fail(&mut self, e: PipelineError, now: Instant) {
        let delay = self.backoff.next_delay();
        let delay = crate::daemon::env_seconds(ENV_TEST_BACKOFF).unwrap_or(delay);
        log::error!("pipeline error: {e}; restarting in {} s", delay.as_secs());
        self.state = RecorderState::Error;
        self.last_error = Some(e);
        self.next_start = now + delay;
    }

    fn restart(&mut self, e: PipelineError, now: Instant) {
        self.stop();
        self.fail(e, now);
    }

    /// Holds the pipeline stopped (`Some`) or lets it run again (`None`). Holding stops a
    /// running pipeline and drops its ring; releasing starts it at the next tick, without
    /// back-off. Returns true when the hold changed.
    pub fn set_hold(&mut self, hold: Option<Hold>) -> bool {
        if self.hold == hold {
            return false;
        }
        log::info!("pipeline hold: {:?} -> {hold:?}", self.hold);
        self.hold = hold;
        match hold {
            Some(h) => {
                self.stop();
                self.last_error = None;
                self.state = match h {
                    Hold::Paused(_) => RecorderState::Paused,
                    Hold::Waiting => RecorderState::Waiting,
                };
            }
            None => self.restart_now(),
        }
        true
    }

    /// The current hold.
    pub fn hold(&self) -> Option<Hold> {
        self.hold
    }

    /// Why the pipeline is paused, in state `paused`.
    pub fn paused_reason(&self) -> Option<PausedReason> {
        match self.hold {
            Some(Hold::Paused(r)) => Some(r),
            _ => None,
        }
    }

    /// Stops the pipeline if it runs and starts a new one at the next tick, skipping any
    /// back-off wait (`recorder.restart`, a restart-set setting). The last error stays attached
    /// until the new pipeline buffers. Does nothing to the hold.
    pub fn restart_now(&mut self) {
        self.stop();
        self.backoff.reset();
        let now = Instant::now();
        self.next_start = now;
        self.healthy_since = now;
        if self.hold.is_none() {
            self.state = RecorderState::Starting;
        }
    }

    /// Stops the pipeline (also at shutdown). A save already running keeps its own references
    /// to the ring and the clock and finishes writing its file.
    pub fn stop(&mut self) {
        self.audio_retry = None;
        self.saver.set_source(None);
        if let Some(p) = self.pipeline.take() {
            p.stop();
        }
    }

    /// Current state.
    pub fn state(&self) -> RecorderState {
        self.state
    }

    /// The last error, kept while restarting.
    pub fn last_error(&self) -> Option<&PipelineError> {
        self.last_error.as_ref()
    }

    /// The running pipeline.
    pub fn pipeline(&self) -> Option<&Pipeline> {
        self.pipeline.as_ref()
    }
}

/// What the saver needs from `p`.
pub fn save_source(p: &Pipeline) -> SaveSource {
    let i = p.info();
    SaveSource {
        ring: p.ring().clone(),
        clock: p.clock().clone(),
        video: ClipVideo {
            width: i.width,
            height: i.height,
            fps: i.fps,
            bitrate_kbps: i.bitrate_kbps,
            encoder: i.encoder.clone(),
            hdr_tonemapped: i.source_hdr && i.hdr_tonemap,
            picture_frozen: false,
        },
        seconds: i.seconds,
        hdr: Some(HdrNow {
            source: p.video().hdr.clone(),
            tonemap: i.hdr_tonemap,
        }),
        picture_hidden_at: Some(p.video().picture_hidden_at.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_schedule() {
        let mut b = Backoff::default();
        let got: Vec<u64> = (0..8).map(|_| b.next_delay().as_secs()).collect();
        assert_eq!(got, vec![1, 2, 5, 10, 30, 60, 60, 60]);
        b.reset();
        assert_eq!(b.next_delay().as_secs(), 1);
        assert_eq!(b.next_delay().as_secs(), 2);
    }

    #[test]
    fn keyframe_guard() {
        let t0 = Instant::now();
        let mut g = KeyframeGuard::new(t0);
        assert!(!g.check(t0, 1, 10));
        // Same keyframe count, frames submitted, but not yet 5 s.
        assert!(!g.check(t0 + Duration::from_secs(4), 1, 250));
        // 5 s without a keyframe while submitting: trips.
        assert!(g.check(t0 + Duration::from_secs(5), 1, 310));
        // A new keyframe resets it.
        assert!(!g.check(t0 + Duration::from_secs(6), 2, 370));
        // 5 s with no keyframe but nothing submitted either: no trip.
        let mut g = KeyframeGuard::new(t0);
        assert!(!g.check(t0, 3, 100));
        assert!(!g.check(t0 + Duration::from_secs(9), 3, 100));
    }

    #[test]
    fn hold_without_a_pipeline() {
        let dir = std::env::temp_dir().join(format!("yoinkd-sup-{}", std::process::id()));
        let mut s = Supervisor::new(Saver::new(dir, Box::new(|_| {})));
        assert_eq!(s.state(), RecorderState::Starting);
        assert!(s.set_hold(Some(Hold::Paused(PausedReason::User))));
        assert_eq!(s.state(), RecorderState::Paused);
        assert_eq!(s.paused_reason(), Some(PausedReason::User));
        assert!(!s.set_hold(Some(Hold::Paused(PausedReason::User))));
        // A held supervisor does not start anything.
        s.tick(&Settings::default(), None, None);
        assert!(s.pipeline().is_none());
        assert_eq!(s.state(), RecorderState::Paused);
        // A restart request keeps the hold.
        s.restart_now();
        assert_eq!(s.state(), RecorderState::Paused);
        assert!(s.set_hold(Some(Hold::Waiting)));
        assert_eq!(s.state(), RecorderState::Waiting);
        assert_eq!(s.paused_reason(), None);
        assert!(s.set_hold(None));
        assert_eq!(s.state(), RecorderState::Starting);
        assert_eq!(s.hold(), None);
    }

    #[test]
    fn video_loss_guard() {
        let s = HNS_PER_SEC;
        assert!(!video_lost(10 * s, &[12 * s, 0, 14 * s]));
        assert!(!video_lost(10 * s, &[15 * s, 0, 0])); // exactly 5 s is fine
        assert!(video_lost(10 * s, &[0, 15 * s + 1, 0]));
        assert!(video_lost(0, &[6 * s, 6 * s, 6 * s])); // no video at all after 6 s of audio
        assert!(!video_lost(0, &[0, 0, 0])); // nothing at all yet
    }
}
