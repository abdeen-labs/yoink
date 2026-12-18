// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! A high-resolution waitable timer for the frame clock.

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW, INFINITE, SetWaitableTimer,
    TIMER_ALL_ACCESS, WaitForSingleObject,
};
use windows::core::PCWSTR;
use yoink_media::Hns;

use crate::clock::QpcClock;
use crate::error::{Result, ResultExt};

/// Remaining time below which `sleep_until` spins instead of arming the timer again.
///
/// Measured on the dev machine (Windows 11 26300, RTX 4070 Ti box, `hw_sixty_hz_schedule`, 4 runs
/// of 200 ticks): the high-resolution timer alone wakes on average 0.26 to 0.28 ms late, p99
/// 0.52 to 0.75 ms, max 0.60 to 0.97 ms, and never early (one wait per tick, zero re-arms). So no
/// pre-emptive spin is used. This threshold only covers a wait that returns with a sliver of time
/// left, where re-arming the timer would cost more than spinning at most 50 us.
const SPIN_HNS: Hns = 500; // 50 us

/// Owns a high-resolution waitable timer (`CREATE_WAITABLE_TIMER_HIGH_RESOLUTION`).
///
/// Does not call `timeBeginPeriod`. `Send` so it can be moved into the thread that uses it; not
/// `Sync`, because concurrent waits on one timer would re-arm each other.
#[derive(Debug)]
pub struct PreciseTimer {
    handle: HANDLE,
}

// SAFETY: a waitable timer handle is a process-wide kernel object handle and may be used from any
// thread. `PreciseTimer` is not `Sync`, so only one thread arms and waits on it at a time.
unsafe impl Send for PreciseTimer {}

impl PreciseTimer {
    /// Creates the timer.
    pub fn new() -> Result<Self> {
        // SAFETY: no security attributes and no name are passed; the returned handle is owned by
        // the new `PreciseTimer` and closed in `Drop`.
        let handle = unsafe {
            CreateWaitableTimerExW(
                None,
                PCWSTR::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS.0,
            )
        }
        .ctx("CreateWaitableTimerExW")?;
        Ok(Self { handle })
    }

    /// Blocks until `clock.now() >= t`. Returns immediately if `t` is already in the past.
    pub fn sleep_until(&self, clock: &QpcClock, t: Hns) {
        loop {
            let remaining = t.saturating_sub(clock.now());
            if remaining <= 0 {
                return;
            }
            if remaining <= SPIN_HNS {
                while clock.now() < t {
                    std::hint::spin_loop();
                }
                return;
            }
            // Negative due time = relative, in 100 ns units.
            let due = -remaining;
            // SAFETY: `self.handle` is a live waitable timer handle owned by `self`; `due` outlives
            // the call; no completion routine is used.
            let armed = unsafe { SetWaitableTimer(self.handle, &due, 0, None, None, false) };
            if armed.is_err() {
                log::warn!("SetWaitableTimer failed: {armed:?}; falling back to thread::sleep");
                std::thread::sleep(std::time::Duration::from_nanos(remaining as u64 * 100));
                continue;
            }
            // SAFETY: `self.handle` is a live waitable timer handle owned by `self`.
            let r = unsafe { WaitForSingleObject(self.handle, INFINITE) };
            if r != WAIT_OBJECT_0 {
                log::warn!("WaitForSingleObject on timer returned {:#x}", r.0);
                std::thread::sleep(std::time::Duration::from_nanos(remaining as u64 * 100));
            }
        }
    }
}

impl Drop for PreciseTimer {
    fn drop(&mut self) {
        // SAFETY: the handle was created by `new`, is owned by `self` and is closed exactly once.
        let _ = unsafe { CloseHandle(self.handle) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yoink_media::{HNS_PER_SEC, frame_pts};

    #[test]
    fn timer_is_send() {
        fn check<T: Send>() {}
        check::<PreciseTimer>();
    }

    #[test]
    fn past_deadline_returns_immediately() {
        let clock = QpcClock::new();
        let timer = PreciseTimer::new().expect("timer");
        let before = clock.now();
        timer.sleep_until(&clock, before - HNS_PER_SEC);
        timer.sleep_until(&clock, i64::MIN);
        assert!(clock.now() - before < HNS_PER_SEC / 10);
    }

    #[test]
    #[ignore = "hardware"]
    fn hw_sixty_hz_schedule() {
        let clock = QpcClock::new();
        let timer = PreciseTimer::new().expect("timer");
        let start = clock.now() + HNS_PER_SEC / 10;
        let mut late = Vec::with_capacity(200);
        for n in 1..=200i64 {
            let t = start + frame_pts(n, 60);
            timer.sleep_until(&clock, t);
            let woke = clock.now();
            assert!(woke >= t, "early wake by {} hns at tick {n}", t - woke);
            late.push(woke - t);
        }
        late.sort_unstable();
        let mean = late.iter().sum::<i64>() as f64 / late.len() as f64 / 10.0;
        let p99 = late[late.len() * 99 / 100 - 1] as f64 / 10.0;
        let max = *late.last().unwrap() as f64 / 10.0;
        println!(
            "60 Hz schedule lateness over 200 ticks: mean {mean:.1} us, p99 {p99:.1} us, max {max:.1} us"
        );
        assert!(max < 2000.0, "max lateness {max} us");
    }
}
