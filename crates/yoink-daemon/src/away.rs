// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! "Away": the session is locked, disconnected, on the secure desktop or asleep, and the
//! pipeline must not run (architecture 11.4). WGC goes silent without an error on the lock
//! screen and the secure desktop, and the frame clock would fill the ring with a still image.
//!
//! [`Away`] is the pure state machine: it is fed events with a monotonic time and answers, for a
//! time `now`, whether the session is away and why ([`Away::reason`]). [`hold_order`] is the
//! order of the holds in `App::desired_hold`. The wiring on the main thread (session
//! notifications, `WM_POWERBROADCAST`, the input-desktop probe) is in [`crate::away_watch`].
//!
//! Rules:
//! - Locked or disconnected: `Locked` at once. The two flags are independent (after fast user
//!   switching the session is connected again while still locked).
//! - The input-desktop probe failing continuously for more than 10 s: `Locked` (a UAC prompt or
//!   another secure desktop). The first successful probe clears it.
//! - Suspend: `Sleep` at once. It ends 3 s after the first resume event that follows the suspend;
//!   another resume event does not extend it, a suspend during the settle starts over, and a
//!   resume without a suspend before it is ignored (Windows sends `PBT_APMRESUMEAUTOMATIC` and
//!   later, when the user touches the machine, `PBT_APMRESUMESUSPEND`: only one restart).
//! - Sleep wins over locked.

use std::time::{Duration, Instant};

use yoink_proto::status::PausedReason;

use crate::supervisor::Hold;

/// How long the input desktop must stay unreachable before it counts as away.
pub const PROBE_GRACE: Duration = Duration::from_secs(10);
/// How long after a resume the pipeline stays stopped.
pub const RESUME_SETTLE: Duration = Duration::from_secs(3);

/// An input of the state machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AwayEvent {
    /// `WTS_SESSION_LOCK`.
    Lock,
    /// `WTS_SESSION_UNLOCK`.
    Unlock,
    /// `WTS_CONSOLE_DISCONNECT` or `WTS_REMOTE_DISCONNECT`.
    Disconnect,
    /// `WTS_CONSOLE_CONNECT` or `WTS_REMOTE_CONNECT`.
    Connect,
    /// The result of one input-desktop probe (true: reachable).
    Probe(bool),
    /// `PBT_APMSUSPEND`.
    Suspend,
    /// `PBT_APMRESUMEAUTOMATIC` or `PBT_APMRESUMESUSPEND`.
    Resume,
}

/// Sleep phase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sleep {
    Awake,
    /// Between a suspend and the first resume after it.
    Asleep,
    /// Resumed; away until this time.
    Settling(Instant),
}

/// The away state machine. Pure: no system calls.
#[derive(Clone, Debug)]
pub struct Away {
    locked: bool,
    disconnected: bool,
    probe_failing_since: Option<Instant>,
    sleep: Sleep,
    /// The reason last reported by [`update`](Self::update), for transition logging.
    reported: Option<PausedReason>,
}

impl Default for Away {
    fn default() -> Self {
        Self::new()
    }
}

impl Away {
    /// Not away.
    pub const fn new() -> Self {
        Self {
            locked: false,
            disconnected: false,
            probe_failing_since: None,
            sleep: Sleep::Awake,
            reported: None,
        }
    }

    /// Feeds one event at `now`. Returns a log line (without the `away: ` prefix) when the event
    /// changed something worth a line; repeats and no-ops return None.
    pub fn feed(&mut self, ev: AwayEvent, now: Instant) -> Option<String> {
        let before = self.reason(now);
        let what = match ev {
            AwayEvent::Lock => set(&mut self.locked, true).then_some("session locked"),
            AwayEvent::Unlock => set(&mut self.locked, false).then_some("unlocked"),
            AwayEvent::Disconnect => {
                set(&mut self.disconnected, true).then_some("session disconnected")
            }
            AwayEvent::Connect => set(&mut self.disconnected, false).then_some("connected"),
            AwayEvent::Probe(true) => self
                .probe_failing_since
                .take()
                .map(|_| "input desktop reachable again"),
            AwayEvent::Probe(false) => {
                if self.probe_failing_since.is_none() {
                    self.probe_failing_since = Some(now);
                }
                None
            }
            AwayEvent::Suspend => {
                let was = self.sleep;
                self.sleep = Sleep::Asleep;
                (was != Sleep::Asleep).then_some("suspend")
            }
            AwayEvent::Resume => match self.sleep {
                Sleep::Asleep => {
                    self.sleep = Sleep::Settling(now + RESUME_SETTLE);
                    Some("resumed, starting in 3 s")
                }
                Sleep::Settling(_) | Sleep::Awake => None,
            },
        }?;
        let after = self.reason(now);
        self.reported = after;
        // A probe that recovers before it ever counted is no transition.
        if matches!(ev, AwayEvent::Probe(_)) && before == after {
            return None;
        }
        Some(describe(what, before, after))
    }

    /// Why the session is away at `now`, if it is. Sleep wins over locked.
    pub fn reason(&self, now: Instant) -> Option<PausedReason> {
        let asleep = match self.sleep {
            Sleep::Awake => false,
            Sleep::Asleep => true,
            Sleep::Settling(until) => now < until,
        };
        if asleep {
            return Some(PausedReason::Sleep);
        }
        let secure_desktop = self
            .probe_failing_since
            .is_some_and(|t| now.saturating_duration_since(t) > PROBE_GRACE);
        (self.locked || self.disconnected || secure_desktop).then_some(PausedReason::Locked)
    }

    /// Time-driven changes (the probe threshold, the end of the settle): call on every tick.
    /// Returns a log line when the reason changed since the last event or update.
    pub fn update(&mut self, now: Instant) -> Option<String> {
        if let Sleep::Settling(until) = self.sleep
            && now >= until
        {
            self.sleep = Sleep::Awake;
        }
        let r = self.reason(now);
        if r == self.reported {
            return None;
        }
        let before = self.reported;
        self.reported = r;
        let what = match (before, r) {
            (_, Some(PausedReason::Locked)) if !self.locked && !self.disconnected => {
                "input desktop unreachable for more than 10 s (secure desktop)"
            }
            (Some(PausedReason::Sleep), _) => "resume settled",
            _ => "state changed",
        };
        Some(describe(what, before, r))
    }

    /// The last probe failed (a successful probe right after an unlock is worth taking at once,
    /// rather than waiting up to 2 s for the regular one).
    pub fn probe_failing(&self) -> bool {
        self.probe_failing_since.is_some()
    }
}

/// Sets `flag` to `v`; true when it changed.
fn set(flag: &mut bool, v: bool) -> bool {
    std::mem::replace(flag, v) != v
}

/// One log line for a change caused by `what`.
fn describe(what: &str, before: Option<PausedReason>, after: Option<PausedReason>) -> String {
    match (before, after) {
        (Some(_), None) => format!("back ({what})"),
        (b, Some(a)) if b == Some(a) => format!("{what}; still away ({})", name(a)),
        (_, Some(a)) if what == name(a) || what == "suspend" || what == "session locked" => {
            what.to_owned()
        }
        (_, Some(a)) => format!("{what}; away ({})", name(a)),
        (None, None) => what.to_owned(),
    }
}

fn name(r: PausedReason) -> &'static str {
    match r {
        PausedReason::User => "user",
        PausedReason::Locked => "locked",
        PausedReason::Sleep => "sleep",
    }
}

/// The hold the pipeline should be under: the user's pause first, then away (sleep or locked),
/// then the `games_only` hold (`games_wait`: no game, none in grace).
pub fn hold_order(user_paused: bool, away: Option<PausedReason>, games_wait: bool) -> Option<Hold> {
    if user_paused {
        Some(Hold::Paused(PausedReason::User))
    } else if let Some(r) = away {
        Some(Hold::Paused(r))
    } else if games_wait {
        Some(Hold::Waiting)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCKED: Option<PausedReason> = Some(PausedReason::Locked);
    const SLEEP: Option<PausedReason> = Some(PausedReason::Sleep);

    fn s(n: f64) -> Duration {
        Duration::from_secs_f64(n)
    }

    #[test]
    fn lock_and_unlock() {
        let t = Instant::now();
        let mut a = Away::new();
        assert_eq!(a.reason(t), None);
        assert_eq!(
            a.feed(AwayEvent::Lock, t).as_deref(),
            Some("session locked")
        );
        assert_eq!(a.reason(t), LOCKED);
        // A repeat is no change and no line.
        assert_eq!(a.feed(AwayEvent::Lock, t + s(1.0)), None);
        assert_eq!(
            a.feed(AwayEvent::Unlock, t + s(5.0)).as_deref(),
            Some("back (unlocked)")
        );
        assert_eq!(a.reason(t + s(5.0)), None);
        assert_eq!(a.feed(AwayEvent::Unlock, t + s(6.0)), None);
        assert_eq!(a.update(t + s(6.0)), None);
    }

    #[test]
    fn disconnect_is_independent_of_lock() {
        let t = Instant::now();
        let mut a = Away::new();
        a.feed(AwayEvent::Disconnect, t);
        assert_eq!(a.reason(t), LOCKED);
        a.feed(AwayEvent::Connect, t + s(1.0));
        assert_eq!(a.reason(t + s(1.0)), None);
        // Fast user switching: lock, disconnect, then connect while still locked.
        a.feed(AwayEvent::Lock, t + s(2.0));
        a.feed(AwayEvent::Disconnect, t + s(3.0));
        assert_eq!(
            a.feed(AwayEvent::Connect, t + s(4.0)).as_deref(),
            Some("connected; still away (locked)")
        );
        assert_eq!(a.reason(t + s(4.0)), LOCKED);
        assert_eq!(
            a.feed(AwayEvent::Unlock, t + s(5.0)).as_deref(),
            Some("back (unlocked)")
        );
        assert_eq!(a.reason(t + s(5.0)), None);
        // Unlock first, still disconnected.
        a.feed(AwayEvent::Lock, t + s(6.0));
        a.feed(AwayEvent::Disconnect, t + s(6.0));
        a.feed(AwayEvent::Unlock, t + s(7.0));
        assert_eq!(a.reason(t + s(7.0)), LOCKED);
        a.feed(AwayEvent::Connect, t + s(8.0));
        assert_eq!(a.reason(t + s(8.0)), None);
    }

    /// The probe, sampled every 2 s like the daemon does.
    fn probe_for(a: &mut Away, t: Instant, from: f64, to: f64, ok: bool) {
        let mut x = from;
        while x <= to {
            a.feed(AwayEvent::Probe(ok), t + s(x));
            assert_eq!(
                a.update(t + s(x)).is_some(),
                a.reason(t + s(x)).is_some(),
                "{x}"
            );
            x += 2.0;
        }
    }

    #[test]
    fn probe_failing_nine_seconds_is_never_away() {
        let t = Instant::now();
        let mut a = Away::new();
        probe_for(&mut a, t, 0.0, 9.0, false);
        for x in [0.0, 5.0, 9.0, 9.9] {
            assert_eq!(a.reason(t + s(x)), None, "{x}");
            assert_eq!(a.update(t + s(x)), None);
        }
        // Recovering before it counted is no transition: no line.
        assert_eq!(a.feed(AwayEvent::Probe(true), t + s(9.9)), None);
        assert!(!a.probe_failing());
        // Long after: still not away (the failure was cleared).
        assert_eq!(a.reason(t + s(30.0)), None);
        assert_eq!(a.update(t + s(30.0)), None);
    }

    #[test]
    fn probe_failing_eleven_seconds_is_away_until_ok() {
        let t = Instant::now();
        let mut a = Away::new();
        probe_for(&mut a, t, 0.0, 8.0, false);
        a.feed(AwayEvent::Probe(false), t + s(10.0));
        // Exactly 10 s is not "more than 10 s".
        assert_eq!(a.reason(t + s(10.0)), None);
        assert_eq!(a.update(t + s(10.0)), None);
        a.feed(AwayEvent::Probe(false), t + s(11.0));
        assert_eq!(a.reason(t + s(11.0)), LOCKED);
        assert_eq!(
            a.update(t + s(11.0)).as_deref(),
            Some("input desktop unreachable for more than 10 s (secure desktop); away (locked)")
        );
        assert_eq!(a.update(t + s(11.25)), None, "logged once");
        assert_eq!(
            a.feed(AwayEvent::Probe(true), t + s(13.0)).as_deref(),
            Some("back (input desktop reachable again)")
        );
        assert_eq!(a.reason(t + s(13.0)), None);
        assert_eq!(a.update(t + s(13.0)), None);
    }

    #[test]
    fn suspend_and_resume() {
        let t = Instant::now();
        let mut a = Away::new();
        assert_eq!(a.feed(AwayEvent::Suspend, t).as_deref(), Some("suspend"));
        assert_eq!(a.reason(t), SLEEP);
        // Hours later, still asleep until a resume arrives.
        assert_eq!(a.reason(t + s(3600.0)), SLEEP);
        let r = t + s(100.0);
        assert_eq!(
            a.feed(AwayEvent::Resume, r).as_deref(),
            Some("resumed, starting in 3 s; still away (sleep)")
        );
        assert_eq!(a.reason(r + s(2.9)), SLEEP);
        assert_eq!(a.update(r + s(2.9)), None);
        assert_eq!(a.reason(r + s(3.0)), None);
        assert_eq!(
            a.update(r + s(3.0)).as_deref(),
            Some("back (resume settled)")
        );
        assert_eq!(a.update(r + s(3.25)), None);
    }

    #[test]
    fn two_resume_events_do_not_extend_the_settle() {
        let t = Instant::now();
        let mut a = Away::new();
        a.feed(AwayEvent::Suspend, t);
        a.feed(AwayEvent::Resume, t + s(10.0));
        assert_eq!(a.feed(AwayEvent::Resume, t + s(12.0)), None);
        assert_eq!(a.reason(t + s(13.0)), None);
        a.update(t + s(13.0));
        // A resume long after (the user touches the machine): no second restart.
        assert_eq!(a.feed(AwayEvent::Resume, t + s(60.0)), None);
        assert_eq!(a.reason(t + s(60.0)), None);
        // A resume without a suspend before it is ignored.
        let mut b = Away::new();
        assert_eq!(b.feed(AwayEvent::Resume, t), None);
        assert_eq!(b.reason(t), None);
    }

    #[test]
    fn suspend_during_the_settle_starts_over() {
        let t = Instant::now();
        let mut a = Away::new();
        a.feed(AwayEvent::Suspend, t);
        a.feed(AwayEvent::Resume, t + s(10.0));
        assert_eq!(
            a.feed(AwayEvent::Suspend, t + s(11.0)).as_deref(),
            Some("suspend; still away (sleep)")
        );
        // The old settle end passes: still asleep.
        assert_eq!(a.reason(t + s(14.0)), SLEEP);
        assert_eq!(a.update(t + s(14.0)), None);
        a.feed(AwayEvent::Resume, t + s(20.0));
        assert_eq!(a.reason(t + s(22.9)), SLEEP);
        assert_eq!(a.reason(t + s(23.0)), None);
    }

    #[test]
    fn sleep_wins_over_locked_and_unlock_while_asleep() {
        let t = Instant::now();
        let mut a = Away::new();
        a.feed(AwayEvent::Lock, t);
        assert_eq!(a.reason(t), LOCKED);
        assert_eq!(
            a.feed(AwayEvent::Suspend, t + s(1.0)).as_deref(),
            Some("suspend")
        );
        assert_eq!(a.reason(t + s(1.0)), SLEEP);
        // Unlocked while still asleep (or settling): sleep stays the reason.
        a.feed(AwayEvent::Resume, t + s(10.0));
        assert_eq!(
            a.feed(AwayEvent::Unlock, t + s(11.0)).as_deref(),
            Some("unlocked; still away (sleep)")
        );
        assert_eq!(a.reason(t + s(12.0)), SLEEP);
        // After the settle: nothing holds any more.
        assert_eq!(a.reason(t + s(13.0)), None);
        assert_eq!(
            a.update(t + s(13.0)).as_deref(),
            Some("back (resume settled)")
        );
        // Locked through the whole sleep: locked once the settle is over.
        let mut b = Away::new();
        b.feed(AwayEvent::Lock, t);
        b.feed(AwayEvent::Suspend, t + s(1.0));
        b.feed(AwayEvent::Resume, t + s(10.0));
        assert_eq!(b.reason(t + s(12.0)), SLEEP);
        assert_eq!(b.reason(t + s(13.0)), LOCKED);
        assert!(b.update(t + s(13.0)).is_some());
        assert_eq!(b.update(t + s(13.5)), None);
    }

    #[test]
    fn holds_in_order() {
        use PausedReason::*;
        // User first, whatever else holds.
        assert_eq!(
            hold_order(true, Some(Sleep), true),
            Some(Hold::Paused(User))
        );
        assert_eq!(
            hold_order(true, Some(Locked), false),
            Some(Hold::Paused(User))
        );
        // Then away: sleep or locked.
        assert_eq!(
            hold_order(false, Some(Sleep), true),
            Some(Hold::Paused(Sleep))
        );
        assert_eq!(
            hold_order(false, Some(Locked), true),
            Some(Hold::Paused(Locked))
        );
        // Then waiting for a game.
        assert_eq!(hold_order(false, None, true), Some(Hold::Waiting));
        assert_eq!(hold_order(false, None, false), None);
    }
}
