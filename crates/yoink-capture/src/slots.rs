// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Reference counting of the NV12 slot pool, as a pure state machine.
//!
//! Token rule (architecture 7.5): every `frame_for_slot` hands out one reference to a token,
//! fresh or repeat; each reference comes back through exactly one `release(token)`. A slot is
//! written with a new picture only when it has no outstanding references and is not the current
//! repeat source.

/// Number of NV12 textures in the pool.
pub const SLOT_COUNT: usize = 6;

/// What a `release` call did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Release {
    /// One reference returned.
    Ok,
    /// The token is not a slot index.
    UnknownToken,
    /// The slot had no outstanding references (a double release).
    NotHeld,
}

#[derive(Debug)]
pub(crate) struct SlotPool {
    refs: [u32; SLOT_COUNT],
    /// The slot that holds the newest picture; repeats hand it out again. Slot 0 starts black.
    current: usize,
}

impl SlotPool {
    pub(crate) fn new() -> Self {
        Self {
            refs: [0; SLOT_COUNT],
            current: 0,
        }
    }

    /// A slot that may be overwritten: no references and not the repeat source. Searched round
    /// robin from the slot after `current`, so pictures rotate through the pool.
    pub(crate) fn free_slot(&self) -> Option<usize> {
        (1..SLOT_COUNT)
            .map(|d| (self.current + d) % SLOT_COUNT)
            .find(|&i| self.refs[i] == 0)
    }

    /// Hands out a reference to slot `i`, which has just received a new picture and becomes the
    /// repeat source.
    pub(crate) fn hand_out_fresh(&mut self, i: usize) -> u32 {
        debug_assert!(i != self.current && self.refs[i] == 0);
        self.current = i;
        self.refs[i] += 1;
        i as u32
    }

    /// Hands out another reference to the repeat source.
    pub(crate) fn hand_out_repeat(&mut self) -> u32 {
        self.refs[self.current] += 1;
        self.current as u32
    }

    pub(crate) fn release(&mut self, token: u32) -> Release {
        let Some(r) = self.refs.get_mut(token as usize) else {
            return Release::UnknownToken;
        };
        if *r == 0 {
            return Release::NotHeld;
        }
        *r -= 1;
        Release::Ok
    }

    #[cfg(test)]
    pub(crate) fn current(&self) -> usize {
        self.current
    }

    #[cfg(test)]
    pub(crate) fn refs(&self, i: usize) -> u32 {
        self.refs[i]
    }

    /// Total outstanding references.
    pub(crate) fn outstanding(&self) -> u32 {
        self.refs.iter().sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_black_and_repeats() {
        let mut p = SlotPool::new();
        assert_eq!(p.current(), 0);
        assert_eq!(p.hand_out_repeat(), 0);
        assert_eq!(p.hand_out_repeat(), 0);
        assert_eq!(p.refs(0), 2);
        assert_eq!(p.release(0), Release::Ok);
        assert_eq!(p.release(0), Release::Ok);
        assert_eq!(p.release(0), Release::NotHeld);
        assert_eq!(p.release(6), Release::UnknownToken);
        assert_eq!(p.release(u32::MAX), Release::UnknownToken);
        assert_eq!(p.outstanding(), 0);
    }

    #[test]
    fn fresh_rotates_and_never_picks_current() {
        let mut p = SlotPool::new();
        let mut seen = Vec::new();
        for _ in 0..12 {
            let i = p.free_slot().unwrap();
            assert_ne!(i, p.current());
            let t = p.hand_out_fresh(i);
            seen.push(t);
            p.release(t);
        }
        assert_eq!(seen, vec![1, 2, 3, 4, 5, 0, 1, 2, 3, 4, 5, 0]);
    }

    #[test]
    fn held_slots_are_skipped() {
        let mut p = SlotPool::new();
        let a = p.hand_out_fresh(p.free_slot().unwrap()); // 1, held
        let b = p.hand_out_fresh(p.free_slot().unwrap()); // 2, held
        assert_eq!((a, b), (1, 2));
        p.release(a);
        // 3 is next in rotation.
        assert_eq!(p.free_slot(), Some(3));
        let c = p.hand_out_fresh(3);
        p.release(c);
        // Slot 3 is the repeat source: not free even with zero references.
        assert_eq!(p.refs(3), 0);
        assert_ne!(p.free_slot(), Some(3));
        // b is still held.
        assert_eq!(p.free_slot(), Some(4));
    }

    #[test]
    fn starvation_when_everything_is_held() {
        let mut p = SlotPool::new();
        let mut held = Vec::new();
        // Current = 0 (black). Fill 1..=5, each held.
        for _ in 0..5 {
            let i = p.free_slot().unwrap();
            held.push(p.hand_out_fresh(i));
        }
        // Current is 5 and held; slots 0..=4: 0 is free (black slot released by nobody).
        assert_eq!(p.free_slot(), Some(0));
        held.push(p.hand_out_fresh(0));
        // Now all six held: starve; the caller repeats.
        assert_eq!(p.free_slot(), None);
        let r = p.hand_out_repeat();
        assert_eq!(r, 0);
        assert_eq!(p.refs(0), 2);
        // Releasing the oldest frees exactly it.
        p.release(held[0]);
        assert_eq!(p.free_slot(), Some(1));
        // Releasing the current's references never makes it free.
        p.release(r);
        p.release(held[5]);
        assert_eq!(p.refs(0), 0);
        assert_eq!(p.free_slot(), Some(1));
    }

    #[test]
    fn release_order_does_not_matter() {
        let mut p = SlotPool::new();
        let toks: Vec<u32> = (0..4)
            .map(|_| {
                let i = p.free_slot().unwrap();
                p.hand_out_fresh(i)
            })
            .collect();
        let rep = p.hand_out_repeat();
        assert_eq!(rep, *toks.last().unwrap());
        assert_eq!(p.outstanding(), 5);
        for &t in toks.iter().rev() {
            assert_eq!(p.release(t), Release::Ok);
        }
        assert_eq!(p.release(rep), Release::Ok);
        assert_eq!(p.outstanding(), 0);
        // All but the current are free.
        let mut free = 0;
        let mut q = SlotPool {
            refs: p.refs,
            current: p.current(),
        };
        while let Some(i) = q.free_slot() {
            q.refs[i] = 1;
            free += 1;
        }
        assert_eq!(free, SLOT_COUNT - 1);
    }

    #[test]
    fn simulated_hold_never_writes_a_held_slot() {
        // Encoder holding each token for `hold` ticks, a fresh frame every tick.
        for hold in 0..=5usize {
            let mut p = SlotPool::new();
            let mut queue: std::collections::VecDeque<(usize, u32)> = Default::default();
            let mut starved = 0;
            for tick in 0..1000usize {
                while let Some(&(due, t)) = queue.front() {
                    if due > tick {
                        break;
                    }
                    assert_eq!(p.release(t), Release::Ok);
                    queue.pop_front();
                }
                let t = match p.free_slot() {
                    Some(i) => {
                        assert_eq!(p.refs(i), 0);
                        assert!(queue.iter().all(|&(_, h)| h as usize != i));
                        p.hand_out_fresh(i)
                    }
                    None => {
                        starved += 1;
                        p.hand_out_repeat()
                    }
                };
                queue.push_back((tick + hold.max(1), t));
            }
            // Six slots: one is the repeat source, `hold` are in flight.
            if hold <= 4 {
                assert_eq!(starved, 0, "hold {hold}");
            }
        }
    }
}
