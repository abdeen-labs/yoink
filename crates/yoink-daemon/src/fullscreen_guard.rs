// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The fullscreen guard (D-59): a game in true exclusive fullscreen owns its display and sends
//! its picture straight to it, around the desktop compositor. Windows Graphics Capture then
//! receives no game picture, and while a capture session is open Windows has the compositor draw
//! the mouse cursor, so the game's cursor disappears. While another program owns the recorded
//! display, the guard lets go of the capture so the cursor comes back; when the display is free
//! again it takes the capture back. Sound and the replay keep recording meanwhile: the video
//! thread encodes the last picture again.
//!
//! This module is the decision only, a pure state machine without Windows calls. The video
//! thread reads `yoink_win::DisplayOwner` about four times per second, feeds the answer in and
//! carries out the [`Action`]: let go after the display has been owned for [`HIDE_AFTER`]
//! without a break, take it back after it has been free for [`SHOW_AFTER`] without a break.
//! Shorter flickers either way change nothing.
//!
//! Test hook, honored only in daemon mode and only when the profile is not the default one
//! ([`arm_test_hook`]): `YOINK_TEST_HIDE_PICTURE_S=<seconds>` makes the guard see the display as
//! owned from the start of each pipeline until that many seconds have passed ([`HideHook`]),
//! then the real answer again.

use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::time::Duration;

use yoink_media::{HNS_PER_SEC, Hns};

/// How long the display must be owned without a break before the capture is let go.
pub const HIDE_AFTER: Hns = HNS_PER_SEC;
/// How long the display must be free without a break before the capture is taken back.
pub const SHOW_AFTER: Hns = HNS_PER_SEC;
/// The test hook's environment variable.
pub const ENV_TEST_HIDE_PICTURE: &str = "YOINK_TEST_HIDE_PICTURE_S";
/// Every log line of the guard starts with this.
pub const LOG_PREFIX: &str = "fullscreen guard:";

/// One reading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Inputs {
    /// Pipeline-clock time.
    pub now: Hns,
    /// Another program owns the recorded display exclusively (an unreadable answer is false).
    pub owned: bool,
}

/// What the video thread does after a reading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    None,
    /// Let go of the capture (`FrameSource::suspend`).
    Suspend,
    /// Take the capture back (`FrameSource::resume`).
    Resume,
}

/// The guard's state for one recorded display.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Guard {
    /// The capture is let go.
    hidden: bool,
    /// Since when the readings disagree with `hidden` without a break.
    since: Option<Hns>,
}

impl Guard {
    /// A guard with the capture open.
    pub fn new() -> Guard {
        Guard::default()
    }

    /// The capture is let go: the picture is hidden and the clip repeats its last picture.
    pub fn picture_hidden(&self) -> bool {
        self.hidden
    }

    /// Starts over with the capture open (after a retarget, which opens a new session).
    pub fn reset(&mut self) {
        *self = Guard::new();
    }

    /// Taking the capture back failed: it is still let go, and the next [`SHOW_AFTER`] of a
    /// free display tries again.
    pub fn resume_failed(&mut self) {
        *self = Guard {
            hidden: true,
            since: None,
        };
    }

    /// Takes one reading and returns what to do.
    pub fn step(&mut self, i: Inputs) -> Action {
        if i.owned == self.hidden {
            self.since = None;
            return Action::None;
        }
        let since = *self.since.get_or_insert(i.now);
        let wait = if i.owned { HIDE_AFTER } else { SHOW_AFTER };
        if i.now - since < wait {
            return Action::None;
        }
        self.since = None;
        self.hidden = i.owned;
        if i.owned {
            Action::Suspend
        } else {
            Action::Resume
        }
    }
}

/// The test hook's override of the readings for one pipeline run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HideHook {
    /// Pipeline-clock time the hook ends.
    pub until: Hns,
}

impl HideHook {
    /// `real` as the guard should see it: owned while the hook lasts.
    pub fn apply(&self, real: Inputs) -> Inputs {
        Inputs {
            owned: real.owned || real.now < self.until,
            ..real
        }
    }
}

/// The test hook's length in milliseconds (0: off), set by [`arm_test_hook`].
static HIDE_PICTURE_MS: AtomicU64 = AtomicU64::new(0);

/// Reads [`ENV_TEST_HIDE_PICTURE`] (daemon mode only); ignored in the default profile.
pub fn arm_test_hook(profile: &str) {
    let Some(d) = crate::daemon::env_seconds(ENV_TEST_HIDE_PICTURE) else {
        return;
    };
    if !hook_allowed(profile) {
        log::warn!("test hook {ENV_TEST_HIDE_PICTURE} ignored in the default profile");
        return;
    }
    log::info!(
        "test hook {ENV_TEST_HIDE_PICTURE} = {:.1} s: the fullscreen guard sees the recorded \
         display as owned for that long after each pipeline start",
        d.as_secs_f64()
    );
    HIDE_PICTURE_MS.store(d.as_millis().max(1) as u64, Ordering::Relaxed);
}

/// Test hooks of the guard are honored only outside the default profile.
pub fn hook_allowed(profile: &str) -> bool {
    profile != yoink_proto::paths::DEFAULT_PROFILE_RELEASE
}

/// The armed test hook's length, if any.
pub fn test_hook() -> Option<Duration> {
    match HIDE_PICTURE_MS.load(Ordering::Relaxed) {
        0 => None,
        ms => Some(Duration::from_millis(ms)),
    }
}

/// A clip shows a frozen picture when the capture was released at some moment of its time
/// range: `hidden_at` is the latest frame-slot time spent with the picture hidden as read when
/// the save was asked for (`None`: never), `clip_start` the clip's first video sample. Pure.
pub fn picture_frozen(hidden_at: Option<Hns>, clip_start: Hns) -> bool {
    hidden_at.is_some_and(|t| t >= clip_start)
}

/// The value of [`HiddenAt`] before the picture was ever hidden.
pub const NEVER_HIDDEN: Hns = Hns::MIN;

/// The latest frame-slot time (pipeline clock) spent with the picture hidden, shared between
/// the video thread (writer) and the saver (reader). Starts at [`NEVER_HIDDEN`].
#[derive(Debug)]
pub struct HiddenAt(AtomicI64);

impl Default for HiddenAt {
    fn default() -> Self {
        HiddenAt(AtomicI64::new(NEVER_HIDDEN))
    }
}

impl HiddenAt {
    /// The latest time stored, or `None` when the picture was never hidden.
    pub fn get(&self) -> Option<Hns> {
        Some(self.0.load(Ordering::Acquire)).filter(|&t| t != NEVER_HIDDEN)
    }

    /// Records slot time `t` as spent hidden.
    pub fn set(&self, t: Hns) {
        self.0.store(t, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: Hns = HNS_PER_SEC;
    const MS: Hns = HNS_PER_SEC / 1000;
    /// The reading period of the video thread.
    const FEED: Hns = 250 * MS;

    /// Reads every 250 ms from `from` (inclusive) to `to` (exclusive) with `owned(now)`, and
    /// returns the actions with their times.
    fn run(g: &mut Guard, from: Hns, to: Hns, owned: impl Fn(Hns) -> bool) -> Vec<(Hns, Action)> {
        let mut out = Vec::new();
        let mut now = from;
        while now < to {
            let a = g.step(Inputs {
                now,
                owned: owned(now),
            });
            if a != Action::None {
                out.push((now, a));
            }
            now += FEED;
        }
        out
    }

    #[test]
    fn lets_go_after_a_second_owned_and_takes_back_after_a_second_free() {
        let mut g = Guard::new();
        let acts = run(&mut g, 0, 10 * S, |t| (2 * S..6 * S).contains(&t));
        assert_eq!(
            acts,
            [(3 * S, Action::Suspend), (7 * S, Action::Resume)],
            "owned from 2 s to 6 s"
        );
        assert!(!g.picture_hidden());
    }

    #[test]
    fn a_short_ownership_changes_nothing() {
        let mut g = Guard::new();
        // Owned for 750 ms (three readings), twice, with a free reading between.
        let acts = run(&mut g, 0, 5 * S, |t| {
            (S..S + 3 * FEED).contains(&t) || (2 * S..2 * S + 3 * FEED).contains(&t)
        });
        assert_eq!(acts, []);
        assert!(!g.picture_hidden());
    }

    #[test]
    fn a_short_free_moment_keeps_the_screen_let_go() {
        let mut g = Guard::new();
        // Owned throughout except for 750 ms at 4 s.
        let acts = run(&mut g, 0, 8 * S, |t| {
            !(4 * S..4 * S + 3 * FEED).contains(&t)
        });
        assert_eq!(acts, [(S, Action::Suspend)]);
        assert!(g.picture_hidden());
    }

    #[test]
    fn a_break_starts_the_second_over() {
        let mut g = Guard::new();
        // Owned at 0..750 ms, free at 750 ms, owned again from 1 s: let go at 2 s.
        let acts = run(&mut g, 0, 3 * S, |t| t != 3 * FEED);
        assert_eq!(acts, [(2 * S, Action::Suspend)]);
    }

    #[test]
    fn reset_and_failed_resume() {
        let mut g = Guard::new();
        run(&mut g, 0, 2 * S, |_| true);
        assert!(g.picture_hidden());
        g.reset();
        assert!(!g.picture_hidden(), "a retarget opens the capture");
        assert_eq!(run(&mut g, 2 * S, 3 * S, |_| true), []);
        assert_eq!(
            run(&mut g, 3 * S, 4 * S, |_| true),
            [(3 * S, Action::Suspend)]
        );

        // Taking it back fails: still let go, tried again a second later.
        assert_eq!(
            run(&mut g, 4 * S, 5 * S + FEED, |_| false),
            [(5 * S, Action::Resume)]
        );
        g.resume_failed();
        assert!(g.picture_hidden());
        assert_eq!(
            run(&mut g, 5 * S + FEED, 7 * S, |_| false),
            [(6 * S + FEED, Action::Resume)]
        );
    }

    #[test]
    fn test_hook_owns_the_display_then_hands_over() {
        let hook = HideHook { until: 8 * S };
        let at = |now, owned| Inputs { now, owned };
        assert!(hook.apply(at(S, false)).owned);
        assert_eq!(hook.apply(at(8 * S, false)), at(8 * S, false));
        assert_eq!(hook.apply(at(9 * S, true)), at(9 * S, true));

        // Driven like the video thread on a free display: let go 1 s after the start, taken
        // back 1 s after the hook ends.
        let mut g = Guard::new();
        let mut acts = Vec::new();
        let mut now = 0;
        while now < 12 * S {
            let a = g.step(hook.apply(at(now, false)));
            if a != Action::None {
                acts.push((now, a));
            }
            now += FEED;
        }
        assert_eq!(acts, [(S, Action::Suspend), (9 * S, Action::Resume)]);
    }

    #[test]
    fn hook_only_outside_the_default_profile() {
        assert!(!hook_allowed("default"));
        assert!(hook_allowed("dev"));
        assert!(hook_allowed("smoke"));
    }

    #[test]
    fn clip_frozen_decision() {
        assert!(!picture_frozen(None, 100));
        let h = HiddenAt::default();
        assert_eq!(h.get(), None, "never hidden");
        assert!(
            !picture_frozen(h.get(), 0),
            "a clip from the very start is not marked"
        );
        h.set(250);
        assert!(picture_frozen(h.get(), 0));
        assert!(!picture_frozen(h.get(), 251));
        assert!(!picture_frozen(Some(99), 100), "hidden before the clip");
        assert!(picture_frozen(Some(100), 100));
        assert!(picture_frozen(Some(5_000), 100));
    }
}
