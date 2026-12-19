// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The pipeline clock: `QueryPerformanceCounter` converted to [`Hns`] since an epoch
//! (architecture section 4).

use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use yoink_media::{HNS_PER_SEC, Hns};

/// Monotonic clock in [`Hns`] since its creation, based on `QueryPerformanceCounter`.
///
/// All conversions are exact integer maths with 128-bit intermediates; the QPC frequency is read
/// from `QueryPerformanceFrequency` and never assumed to be 10 MHz.
#[derive(Clone, Copy, Debug)]
pub struct QpcClock {
    /// QPC frequency in ticks per second.
    freq: i64,
    /// QPC value at creation.
    epoch_qpc: i64,
    /// `epoch_qpc` in 100 ns units since boot, converted with [`ticks_to_hns`].
    epoch_hns: i64,
}

impl QpcClock {
    /// Creates a clock whose epoch is the current QPC value.
    pub fn new() -> Self {
        let freq = qpc_frequency();
        let epoch_qpc = qpc_now();
        Self {
            freq,
            epoch_qpc,
            epoch_hns: ticks_to_hns(epoch_qpc, freq),
        }
    }

    /// Time since the epoch.
    #[inline]
    pub fn now(&self) -> Hns {
        self.qpc_to_hns(qpc_now())
    }

    /// Converts a raw QPC value (for example from `QueryPerformanceCounter` or WASAPI's
    /// `pu64QPCPosition` before scaling) to time since the epoch.
    ///
    /// Defined as `ticks_to_hns(qpc) - ticks_to_hns(epoch_qpc)` so it agrees exactly with
    /// [`boot_hns_to_hns`](Self::boot_hns_to_hns) for timestamps that Windows already converted to
    /// 100 ns units.
    #[inline]
    pub fn qpc_to_hns(&self, qpc_ticks: i64) -> Hns {
        ticks_to_hns(qpc_ticks, self.freq) - self.epoch_hns
    }

    /// Converts a value already in 100 ns units since boot (WGC `SystemRelativeTime`, WASAPI
    /// `pu64QPCPosition`) to time since the epoch.
    #[inline]
    pub fn boot_hns_to_hns(&self, hns_since_boot: i64) -> Hns {
        hns_since_boot - self.epoch_hns
    }

    /// The raw QPC value at the epoch.
    #[inline]
    pub fn epoch_qpc(&self) -> i64 {
        self.epoch_qpc
    }

    /// The QPC frequency in ticks per second.
    #[inline]
    pub fn frequency(&self) -> i64 {
        self.freq
    }
}

impl Default for QpcClock {
    fn default() -> Self {
        Self::new()
    }
}

/// Current raw QPC value.
#[inline]
pub(crate) fn qpc_now() -> i64 {
    let mut t = 0i64;
    // SAFETY: `t` is a valid, writable i64. QueryPerformanceCounter cannot fail on Windows XP and
    // later, so the result is ignored.
    let _ = unsafe { QueryPerformanceCounter(&mut t) };
    t
}

fn qpc_frequency() -> i64 {
    let mut f = 0i64;
    // SAFETY: `f` is a valid, writable i64. The call cannot fail on Windows XP and later.
    let _ = unsafe { QueryPerformanceFrequency(&mut f) };
    // A zero frequency would make every conversion divide by zero; it cannot happen on Windows 11,
    // but never let it reach a division.
    if f > 0 { f } else { HNS_PER_SEC }
}

/// `ticks * HNS_PER_SEC / freq`, rounded towards negative infinity, in 128-bit maths.
#[inline]
pub(crate) fn ticks_to_hns(ticks: i64, freq: i64) -> i64 {
    // On Windows 11 QPC frequency is almost always 10 MHz (identical to HNS_PER_SEC), so skip the
    // 128-bit software division in the common case.
    if freq == HNS_PER_SEC {
        return ticks;
    }
    (ticks as i128 * HNS_PER_SEC as i128).div_euclid(freq as i128) as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clock_with(freq: i64, epoch_qpc: i64) -> QpcClock {
        QpcClock {
            freq,
            epoch_qpc,
            epoch_hns: ticks_to_hns(epoch_qpc, freq),
        }
    }

    #[test]
    fn conversion_exact_for_common_frequencies() {
        for freq in [10_000_000i64, 3_579_545, 24_000_000] {
            assert_eq!(ticks_to_hns(0, freq), 0);
            assert_eq!(ticks_to_hns(freq, freq), HNS_PER_SEC);
            assert_eq!(ticks_to_hns(freq * 3600, freq), 3600 * HNS_PER_SEC);
            // A year of uptime: ticks * 10^7 overflows i64 for every frequency here.
            let year = 365 * 24 * 3600i64;
            let ticks = freq * year;
            assert!(ticks.checked_mul(HNS_PER_SEC).is_none());
            assert_eq!(ticks_to_hns(ticks, freq), year * HNS_PER_SEC);
            // Plus a fraction of a second: exact floor.
            let extra = freq / 7;
            let expected =
                year * HNS_PER_SEC + (extra as i128 * HNS_PER_SEC as i128 / freq as i128) as i64;
            assert_eq!(ticks_to_hns(ticks + extra, freq), expected);
        }
    }

    #[test]
    fn conversion_known_values() {
        assert_eq!(ticks_to_hns(1, 10_000_000), 1);
        // 3.579545 MHz: one tick is 2.79 hns.
        assert_eq!(ticks_to_hns(1, 3_579_545), 2);
        assert_eq!(ticks_to_hns(3_579_545 / 2, 3_579_545), 4_999_998);
        // 24 MHz: 12 ticks = 5 hns.
        assert_eq!(ticks_to_hns(12, 24_000_000), 5);
        assert_eq!(
            ticks_to_hns(i64::MAX, 24_000_000),
            (i64::MAX as i128 * 10 / 24) as i64
        );
        assert_eq!(ticks_to_hns(-1, 24_000_000), -1);
    }

    #[test]
    fn clock_epoch_and_boot_conversion_agree() {
        for freq in [10_000_000i64, 3_579_545, 24_000_000] {
            let epoch = freq * 86_400 * 400; // 400 days of uptime
            let c = clock_with(freq, epoch);
            assert_eq!(c.qpc_to_hns(epoch), 0);
            assert_eq!(c.qpc_to_hns(epoch + freq), HNS_PER_SEC);
            assert_eq!(c.qpc_to_hns(epoch - freq), -HNS_PER_SEC);
            for dt in [0i64, 1, 17, freq / 3, freq * 5 + 11] {
                let q = epoch + dt;
                assert_eq!(c.boot_hns_to_hns(ticks_to_hns(q, freq)), c.qpc_to_hns(q));
            }
        }
    }

    #[test]
    fn clock_is_send_sync() {
        fn check<T: Send + Sync>() {}
        check::<QpcClock>();
    }

    #[test]
    #[ignore = "hardware"]
    fn hw_now_monotonic_and_tracks_sleep() {
        let c = QpcClock::new();
        println!("QPC frequency {} Hz", c.frequency());
        let mut prev = c.now();
        for _ in 0..100_000 {
            let t = c.now();
            assert!(t >= prev);
            prev = t;
        }
        let a = c.now();
        std::thread::sleep(std::time::Duration::from_millis(100));
        let b = c.now();
        let ms = (b - a) as f64 / 10_000.0;
        println!("100 ms sleep measured {ms:.3} ms");
        assert!((99.0..130.0).contains(&ms), "measured {ms} ms");
    }

    #[test]
    #[ignore = "hardware"]
    fn hw_boot_hns_matches_now() {
        let c = QpcClock::new();
        std::thread::sleep(std::time::Duration::from_millis(5));
        let boot = ticks_to_hns(qpc_now(), c.frequency());
        let now = c.now();
        let diff = (c.boot_hns_to_hns(boot) - now).abs();
        println!("boot_hns_to_hns vs now: {diff} hns");
        assert!(diff < 10_000, "diff {diff} hns");
    }
}
