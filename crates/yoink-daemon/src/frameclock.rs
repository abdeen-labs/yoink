// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Constant-frame-rate clock arithmetic of the video thread (architecture 7.2, D-08). Pure.

use yoink_media::{HNS_PER_SEC, Hns, frame_pts};

/// The frame clock: slot `n` is at `t0 + n * HNS_PER_SEC / fps` (exact integer maths on `n`)
/// and its tick fires half an interval later.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameClock {
    /// Time of slot 0.
    pub t0: Hns,
    /// Frames per second (at least 1).
    pub fps: u32,
}

/// What the loop does after waking for slot `n`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wake {
    /// Process slot `n`.
    Run,
    /// Stall: skip to `slot` without processing the slots in between (`slot - n` are dropped).
    SkipTo(i64),
}

impl FrameClock {
    /// A clock with slot 0 at `t0`.
    pub fn new(t0: Hns, fps: u32) -> Self {
        Self {
            t0,
            fps: fps.max(1),
        }
    }

    /// Nominal slot length, rounded down.
    pub fn interval(&self) -> Hns {
        HNS_PER_SEC / self.fps as Hns
    }

    /// Time of slot `n` (also its pts).
    pub fn slot_time(&self, n: i64) -> Hns {
        self.t0 + frame_pts(n, self.fps)
    }

    /// When the tick of slot `n` fires: half an interval after the slot.
    pub fn tick_time(&self, n: i64) -> Hns {
        self.slot_time(n) + self.interval() / 2
    }

    /// The slot containing `t`: the largest `n` with `slot_time(n) <= t` (negative before
    /// `t0`). Consistent with the truncated slot times.
    pub fn slot_of(&self, t: Hns) -> i64 {
        // frame_pts(n) = floor(n * 10^7 / fps) <= d  <=>  n < (d + 1) * fps / 10^7.
        let d = (t - self.t0) as i128;
        ((d + 1) * self.fps as i128 - 1).div_euclid(HNS_PER_SEC as i128) as i64
    }

    /// Decides what to do after waking at `now` for slot `n`. Woken more than one interval
    /// after the tick is a stall: skip ahead to `max(n + 1, slot_of(now) - fps)`, never catching
    /// up more than one second. When that target is just `n + 1`, slot `n` is processed late.
    pub fn on_wake(&self, n: i64, now: Hns) -> Wake {
        let late = now - self.tick_time(n);
        if late > self.interval() {
            let target = (n + 1).max(self.slot_of(now) - self.fps as i64);
            if target > n + 1 {
                return Wake::SkipTo(target);
            }
        }
        Wake::Run
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_are_exact() {
        let c = FrameClock::new(1_000, 60);
        assert_eq!(c.interval(), 166_666);
        assert_eq!(c.slot_time(0), 1_000);
        assert_eq!(c.slot_time(1), 1_000 + 166_666);
        assert_eq!(c.slot_time(3), 1_000 + 500_000);
        assert_eq!(c.slot_time(60), 1_000 + HNS_PER_SEC);
        // No accumulated rounding after a day of slots.
        assert_eq!(c.slot_time(60 * 86_400), 1_000 + 86_400 * HNS_PER_SEC);
        assert_eq!(c.tick_time(0), 1_000 + 83_333);
        let c144 = FrameClock::new(0, 144);
        assert_eq!(c144.slot_time(144), HNS_PER_SEC);
        assert_eq!(FrameClock::new(0, 0).fps, 1);
    }

    #[test]
    fn slot_of_inverts_slot_time() {
        for fps in [30u32, 60, 120, 144, 240] {
            let c = FrameClock::new(123_456, fps);
            for n in [0i64, 1, 2, 59, 60, 61, 1000, 123_457] {
                assert_eq!(c.slot_of(c.slot_time(n)), n, "fps {fps} n {n}");
                assert_eq!(c.slot_of(c.slot_time(n + 1) - 1), n, "fps {fps} n {n}");
            }
            assert_eq!(c.slot_of(c.t0 - 1), -1);
        }
    }

    #[test]
    fn on_time_and_slightly_late_runs() {
        let c = FrameClock::new(0, 60);
        let n = 10;
        assert_eq!(c.on_wake(n, c.tick_time(n)), Wake::Run);
        assert_eq!(c.on_wake(n, c.tick_time(n) + c.interval()), Wake::Run);
        // More than one interval late but the target is only n + 1: run slot n late.
        assert_eq!(c.on_wake(n, c.tick_time(n) + c.interval() + 1), Wake::Run);
    }

    #[test]
    fn short_stall_skips_without_catch_up_limit_kicking_in() {
        let c = FrameClock::new(0, 60);
        let n = 600; // 10 s in
        // Woke 0.5 s late: slot_of(now) - fps is far behind n, so the target is n + 1 = run.
        let now = c.tick_time(n) + HNS_PER_SEC / 2;
        assert_eq!(c.on_wake(n, now), Wake::Run);
    }

    #[test]
    fn long_stall_skips_to_one_second_behind_now() {
        let c = FrameClock::new(0, 60);
        let n = 600;
        let now = c.tick_time(n) + 5 * HNS_PER_SEC; // 5 s stall
        let target = c.slot_of(now) - 60;
        assert_eq!(c.on_wake(n, now), Wake::SkipTo(target));
        assert_eq!(target, 600 + 5 * 60 - 60);
        // After the skip, the remaining second is processed slot by slot (no further skips).
        assert_eq!(c.on_wake(target, now), Wake::Run);
        assert_eq!(c.on_wake(target + 30, now), Wake::Run);
    }
}
