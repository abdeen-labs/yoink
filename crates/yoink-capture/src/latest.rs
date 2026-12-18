// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The latest-frame slot between the WGC callback and the frame clock, as a pure state machine.
//!
//! Measured on the dev machine: WGC stamps a frame with the time its composition is presented
//! (`SystemRelativeTime` is up to 3.5 ms *after* the frame arrives). So the newest frame at a tick
//! often belongs to the next slot, and a single "newest wins" slot would have closed the frame
//! that belonged to this slot, causing a repeat (4 to 12 per second at 60 fps on a high-refresh
//! display). The slot therefore keeps two frames: `ready`, the newest frame usable at the
//! upcoming tick, and `next`, the newest frame that belongs to a later slot. Within each, newest
//! wins. The WGC pool has one buffer more than this slot can hold.

use yoink_media::Hns;

use crate::geometry::usable_for_slot;

/// A frame with a capture timestamp on the pipeline clock.
pub(crate) trait Stamped {
    fn time(&self) -> Hns;
}

/// Result of [`LatestFrames::take`].
pub(crate) enum Take<F> {
    /// Nothing captured since the last take.
    Empty,
    /// Only frames that belong to a later slot are waiting.
    TooNew,
    /// The newest frame usable for the slot.
    Frame(F),
}

pub(crate) struct LatestFrames<F> {
    ready: Option<F>,
    next: Option<F>,
}

impl<F: Stamped> LatestFrames<F> {
    pub(crate) const fn new() -> Self {
        Self {
            ready: None,
            next: None,
        }
    }

    /// Stores a newly arrived frame. `boundary` is the first timestamp that is *not* usable at
    /// the upcoming tick. Returns true if an unread frame was replaced (and dropped).
    pub(crate) fn store(&mut self, f: F, boundary: Hns) -> bool {
        if f.time() < boundary {
            self.ready.replace(f).is_some()
        } else {
            self.next.replace(f).is_some()
        }
    }

    /// True if a frame usable for the slot at `slot_time` is waiting.
    pub(crate) fn has_usable(&self, slot_time: Hns, interval: Hns) -> bool {
        let ok = |f: &F| usable_for_slot(f.time(), slot_time, interval);
        self.ready.as_ref().is_some_and(ok) || self.next.as_ref().is_some_and(ok)
    }

    /// Takes the newest frame usable for the slot at `slot_time`; older usable frames are
    /// dropped (counted in the second value), frames for later slots stay.
    pub(crate) fn take(&mut self, slot_time: Hns, interval: Hns) -> (Take<F>, u64) {
        let ok = |f: &F| usable_for_slot(f.time(), slot_time, interval);
        let ready_ok = self.ready.as_ref().is_some_and(ok);
        let next_ok = self.next.as_ref().is_some_and(ok);
        // Order of the two by time (normally ready is older).
        let next_newer = match (&self.ready, &self.next) {
            (Some(r), Some(n)) => n.time() >= r.time(),
            _ => true,
        };
        let mut dropped = 0;
        let took = match (ready_ok, next_ok) {
            (true, true) => {
                dropped = 1;
                if next_newer {
                    self.ready = None;
                    self.next.take()
                } else {
                    self.next = None;
                    self.ready.take()
                }
            }
            (false, true) => self.next.take(),
            (true, false) => self.ready.take(),
            (false, false) => None,
        };
        // Whatever is left belongs to a later slot; keep it in `ready` position order-free.
        if self.ready.is_none() {
            self.ready = self.next.take();
        }
        let t = match took {
            Some(f) => Take::Frame(f),
            None if self.ready.is_some() => Take::TooNew,
            None => Take::Empty,
        };
        (t, dropped)
    }

    pub(crate) fn clear(&mut self) {
        self.ready = None;
        self.next = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yoink_media::HNS_PER_SEC;

    impl Stamped for Hns {
        fn time(&self) -> Hns {
            *self
        }
    }

    const IV: Hns = HNS_PER_SEC / 60;

    fn boundary(slot_time: Hns) -> Hns {
        slot_time + (IV - IV / 2)
    }

    fn taken(t: (Take<Hns>, u64)) -> Option<Hns> {
        match t.0 {
            Take::Frame(f) => Some(f),
            _ => None,
        }
    }

    #[test]
    fn newest_usable_wins_and_future_frame_waits() {
        let mut l = LatestFrames::new();
        let s0 = 1_000 * IV;
        // Two frames for slot 0, then one stamped after the tick (presentation time).
        assert!(!l.store(s0 - 1000, boundary(s0)));
        assert!(l.store(s0 + 1000, boundary(s0)));
        assert!(!l.store(s0 + IV / 2 + 30_000, boundary(s0)));
        assert!(l.has_usable(s0, IV));
        assert_eq!(taken(l.take(s0, IV)), Some(s0 + 1000));
        // The future frame is used for slot 1.
        assert_eq!(taken(l.take(s0 + IV, IV)), Some(s0 + IV / 2 + 30_000));
        assert!(matches!(l.take(s0 + 2 * IV, IV).0, Take::Empty));
    }

    #[test]
    fn too_new_only() {
        let mut l = LatestFrames::new();
        let s0 = 50 * IV;
        l.store(s0 + IV, boundary(s0));
        assert!(!l.has_usable(s0, IV));
        assert!(matches!(l.take(s0, IV).0, Take::TooNew));
        assert_eq!(taken(l.take(s0 + IV, IV)), Some(s0 + IV));
    }

    #[test]
    fn next_replaced_by_newer_next() {
        let mut l = LatestFrames::new();
        let s0 = 50 * IV;
        l.store(s0, boundary(s0));
        l.store(s0 + IV, boundary(s0));
        assert!(l.store(s0 + IV + 10, boundary(s0)));
        assert_eq!(taken(l.take(s0, IV)), Some(s0));
        assert_eq!(taken(l.take(s0 + IV, IV)), Some(s0 + IV + 10));
    }

    #[test]
    fn skipped_ticks_take_the_newest_and_drop_the_older() {
        let mut l = LatestFrames::new();
        let s0 = 50 * IV;
        l.store(s0, boundary(s0));
        l.store(s0 + IV, boundary(s0));
        // The caller skipped slot 0 (stall); at slot 2 both are usable: newest wins.
        let (t, dropped) = l.take(s0 + 2 * IV, IV);
        assert!(matches!(t, Take::Frame(f) if f == s0 + IV));
        assert_eq!(dropped, 1);
        assert!(matches!(l.take(s0 + 3 * IV, IV).0, Take::Empty));
    }

    #[test]
    fn steady_120_hz_arrivals_at_60_fps_never_repeat() {
        // Frames arrive every 8.33 ms and are stamped 3.5 ms after they arrive (as measured);
        // ticks fire at slot + IV / 2 and set the boundary for the following tick first, as
        // `FrameSource::frame_for_slot` does.
        let period: Hns = 83_333;
        let lead: Hns = 35_000;
        let mut l = LatestFrames::new();
        let mut arrival: Hns = 0;
        let mut b = Hns::MAX;
        let mut repeats = 0;
        for n in 1..600i64 {
            let slot = n * IV;
            let tick = slot + IV / 2;
            while arrival <= tick {
                l.store(arrival + lead, b);
                arrival += period;
            }
            b = boundary(slot + IV);
            if taken(l.take(slot, IV)).is_none() {
                repeats += 1;
            }
        }
        // At most the very first tick: before any tick the boundary is unknown, so frames for a
        // later slot can displace the first usable one.
        assert!(repeats <= 1, "{repeats} repeats");
    }
}
