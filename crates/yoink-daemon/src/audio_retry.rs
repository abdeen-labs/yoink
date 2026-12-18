// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Starting the audio engine, and retrying it (architecture 11.4). When `AudioEngine::start`
//! fails, the pipeline records video with three empty tracks; the supervisor then tries again
//! every 10 s on its 250 ms tick ([`AudioRetry`]) with the pipeline's clock, the routing policy
//! as it is now and a sink into the same ring, without touching video. The first failure is
//! logged at error level (by the pipeline start), a repeat of the same error at debug level, a
//! different one at error level, and success at info level.
//!
//! Test hook, read only in daemon mode ([`arm_test_hook`] is called by the daemon, never by the
//! self-tests or the bench): `YOINK_TEST_FAIL_AUDIO_START=<n>` makes the first `n` engine starts
//! of this process fail with a made-up error.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use yoink_audio::{AudioEngine, PcmSink, RoutingPolicy};
use yoink_win::QpcClock;

/// How often a missing engine is tried again.
pub const AUDIO_RETRY_EVERY: Duration = Duration::from_secs(10);
/// Test hook: the first `n` engine starts of the process fail.
pub const ENV_TEST_FAIL_AUDIO_START: &str = "YOINK_TEST_FAIL_AUDIO_START";

/// Engine starts still to fail (test hook; 0 outside tests).
static FAIL_STARTS: AtomicU32 = AtomicU32::new(0);

/// Reads [`ENV_TEST_FAIL_AUDIO_START`] (daemon mode only).
pub fn arm_test_hook() {
    let n = std::env::var(ENV_TEST_FAIL_AUDIO_START)
        .ok()
        .and_then(|v| v.trim().parse::<u32>().ok())
        .unwrap_or(0);
    if n > 0 {
        log::info!(
            "test hook {ENV_TEST_FAIL_AUDIO_START} = {n}: the first {n} audio engine starts fail"
        );
    }
    FAIL_STARTS.store(n, Ordering::Relaxed);
}

/// `AudioEngine::start`, or the test hook's failure. The error is a message.
pub fn start_engine(
    clock: Arc<QpcClock>,
    policy: RoutingPolicy,
    sink: Box<dyn PcmSink>,
) -> Result<AudioEngine, String> {
    if FAIL_STARTS
        .try_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_sub(1))
        .is_ok()
    {
        return Err(format!("{ENV_TEST_FAIL_AUDIO_START} test failure"));
    }
    AudioEngine::start(clock, policy, sink).map_err(|e| e.to_string())
}

/// How loudly to log one failed retry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailLog {
    /// A new error: error level.
    Error,
    /// The same error as the last attempt: debug level.
    Debug,
}

/// The retry schedule of one pipeline run without an audio engine. Pure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioRetry {
    /// Attempts so far, the failed start included.
    attempts: u32,
    next: Instant,
    last_error: String,
}

impl AudioRetry {
    /// The engine failed to start with the pipeline at `now` with `error` (attempt 1).
    pub fn new(now: Instant, error: String) -> Self {
        Self {
            attempts: 1,
            next: now + AUDIO_RETRY_EVERY,
            last_error: error,
        }
    }

    /// An attempt is due at `now`.
    pub fn due(&self, now: Instant) -> bool {
        now >= self.next
    }

    /// The attempt at `now` failed with `error`: schedules the next one and says how to log it.
    pub fn failed(&mut self, now: Instant, error: String) -> FailLog {
        self.attempts += 1;
        self.next = now + AUDIO_RETRY_EVERY;
        let level = if error == self.last_error {
            FailLog::Debug
        } else {
            FailLog::Error
        };
        self.last_error = error;
        level
    }

    /// The attempt succeeded: the total number of attempts, this one included.
    pub fn succeeded(&self) -> u32 {
        self.attempts + 1
    }

    /// Attempts so far.
    pub fn attempts(&self) -> u32 {
        self.attempts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_every_ten_seconds() {
        let t = Instant::now();
        let s = |n: u64| t + Duration::from_secs(n);
        let mut r = AudioRetry::new(t, "no timer".into());
        assert_eq!(r.attempts(), 1);
        assert!(!r.due(t));
        assert!(!r.due(t + Duration::from_millis(9_999)));
        assert!(r.due(s(10)));
        // A late tick (the 250 ms tick, or a busy thread): the next one is 10 s after it.
        assert_eq!(
            r.failed(s(10) + Duration::from_millis(200), "no timer".into()),
            FailLog::Debug
        );
        assert!(!r.due(s(20)));
        assert!(r.due(s(20) + Duration::from_millis(200)));
        assert_eq!(r.attempts(), 2);
        assert_eq!(r.succeeded(), 3);
    }

    #[test]
    fn logging_of_failures() {
        let t = Instant::now();
        let mut r = AudioRetry::new(t, "a".into());
        // The same error again: debug, as long as it repeats.
        assert_eq!(r.failed(t, "a".into()), FailLog::Debug);
        assert_eq!(r.failed(t, "a".into()), FailLog::Debug);
        // A different error: error level, once.
        assert_eq!(r.failed(t, "b".into()), FailLog::Error);
        assert_eq!(r.failed(t, "b".into()), FailLog::Debug);
        // Back to the first one: it is different from the last.
        assert_eq!(r.failed(t, "a".into()), FailLog::Error);
        assert_eq!(r.attempts(), 6);
        // Success on the first retry: "after 2 attempts".
        assert_eq!(AudioRetry::new(t, "x".into()).succeeded(), 2);
    }
}
