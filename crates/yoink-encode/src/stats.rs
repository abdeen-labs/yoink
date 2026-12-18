// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Sliding-window latency statistics and the QPC helpers they use.

use std::collections::VecDeque;

use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

/// Current raw `QueryPerformanceCounter` value.
#[inline]
pub(crate) fn qpc_now() -> i64 {
    let mut t = 0i64;
    // SAFETY: `t` is a valid, writable i64; QueryPerformanceCounter cannot fail on Windows 11.
    let _ = unsafe { QueryPerformanceCounter(&mut t) };
    t
}

/// `QueryPerformanceFrequency` in ticks per second (never 0).
pub(crate) fn qpc_freq() -> i64 {
    let mut f = 0i64;
    // SAFETY: `f` is a valid, writable i64; the call cannot fail on Windows 11.
    let _ = unsafe { QueryPerformanceFrequency(&mut f) };
    if f > 0 { f } else { 10_000_000 }
}

/// Converts a QPC tick delta to microseconds, saturating at `u32::MAX`.
#[inline]
pub(crate) fn ticks_to_us(ticks: i64, freq: i64) -> u32 {
    let us = (ticks.max(0) as i128 * 1_000_000 / freq as i128).min(u32::MAX as i128);
    us as u32
}

/// Latency samples over a sliding time window.
///
/// Times are in microseconds on any monotonic base. Storage is a ring preallocated for
/// `capacity` samples, so recording never allocates; when more than `capacity` samples fall
/// inside the window the oldest are dropped early.
#[derive(Debug)]
pub(crate) struct LatencyWindow {
    window_us: i64,
    capacity: usize,
    samples: VecDeque<(i64, u32)>,
}

impl LatencyWindow {
    /// A window of `window_us` microseconds holding at most `capacity` samples.
    pub(crate) fn new(window_us: i64, capacity: usize) -> Self {
        Self {
            window_us,
            capacity: capacity.max(1),
            samples: VecDeque::with_capacity(capacity.max(1)),
        }
    }

    fn expire(&mut self, now_us: i64) {
        while let Some(&(t, _)) = self.samples.front() {
            if now_us - t > self.window_us {
                self.samples.pop_front();
            } else {
                break;
            }
        }
    }

    /// Records one latency measured at `now_us`.
    pub(crate) fn record(&mut self, now_us: i64, latency_us: u32) {
        self.expire(now_us);
        if self.samples.len() == self.capacity {
            self.samples.pop_front();
        }
        self.samples.push_back((now_us, latency_us));
    }

    /// `(average, maximum)` of the samples recorded within the window before `now_us`;
    /// `(0, 0)` when there are none.
    pub(crate) fn summary(&self, now_us: i64) -> (u32, u32) {
        let mut sum = 0u64;
        let mut n = 0u64;
        let mut max = 0u32;
        for &(t, l) in self.samples.iter().rev() {
            if now_us - t > self.window_us {
                break;
            }
            sum += l as u64;
            n += 1;
            max = max.max(l);
        }
        sum.checked_div(n).map_or((0, 0), |avg| (avg as u32, max))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_average_and_max() {
        let mut w = LatencyWindow::new(1_000_000, 8);
        assert_eq!(w.summary(0), (0, 0));
        w.record(0, 100);
        w.record(100_000, 300);
        w.record(200_000, 200);
        assert_eq!(w.summary(200_000), (200, 300));
        // At t = 1.05 s the first sample (t = 0) has left the window.
        assert_eq!(w.summary(1_050_000), (250, 300));
        // At t = 1.15 s only the third remains.
        assert_eq!(w.summary(1_150_000), (200, 200));
        assert_eq!(w.summary(5_000_000), (0, 0));
        // Recording expires old samples physically too.
        w.record(5_000_000, 7);
        assert_eq!(w.samples.len(), 1);
        assert_eq!(w.summary(5_000_000), (7, 7));
    }

    #[test]
    fn window_capacity_drops_oldest() {
        let mut w = LatencyWindow::new(1_000_000, 3);
        for (i, l) in [1000u32, 10, 20, 30].into_iter().enumerate() {
            w.record(i as i64, l);
        }
        assert_eq!(w.samples.len(), 3);
        assert_eq!(w.summary(4), (20, 30));
    }

    #[test]
    fn tick_conversion() {
        assert_eq!(ticks_to_us(10_000_000, 10_000_000), 1_000_000);
        assert_eq!(ticks_to_us(24, 24_000_000), 1);
        assert_eq!(ticks_to_us(-5, 10_000_000), 0);
        assert_eq!(ticks_to_us(i64::MAX, 1), u32::MAX);
    }
}
