// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The daemon's view of the current game (architecture 11.5, D-42): pure decisions, no system
//! calls. [`GameState`] holds the current game and the game in its grace period and answers,
//! for a given time, what the rest of the daemon needs: the game pid for the audio policy, the
//! status facts, the `games_only` hold, the game a clip is named after, and which effects a
//! tracker event has. [`retarget_to`] decides whether the capture moves to another monitor.
//!
//! Times are a monotonic clock in 100 ns units (the same clock the tracker is fed with).

use yoink_game::{Game, GameEvent};
use yoink_proto::clip::ClipGame;
use yoink_proto::status::GameInfo;

/// The grace period after the current game ended (D-42): 15 s in 100 ns units.
pub const GRACE_HNS: i64 = 150_000_000;

/// What the daemon keeps of a game.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GameFacts {
    pub pid: u32,
    /// Display name (never empty: the tracker guarantees it).
    pub name: String,
    /// Lower-case exe file name; may be empty.
    pub exe: String,
    pub elevated: bool,
    /// HMONITOR of the game's window when last seen in the foreground; 0 = unknown.
    pub monitor: isize,
}

impl GameFacts {
    pub fn from_game(g: &Game) -> GameFacts {
        GameFacts {
            pid: g.pid,
            name: g.name.clone(),
            exe: g.exe.clone(),
            elevated: g.elevated,
            monitor: g.monitor,
        }
    }
}

/// What an event asks the daemon to do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Effects {
    /// The game pid changed: `set_policy` with the new one.
    pub policy: bool,
    /// The game's monitor, for a possible retarget (see [`retarget_to`]); None = no change.
    pub monitor: Option<isize>,
    /// The `games_only` hold may have changed: supervise now.
    pub supervise: bool,
    /// Something status shows changed (game, elevation).
    pub status: bool,
}

/// The current game and the game in grace.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GameState {
    current: Option<GameFacts>,
    /// The game that ended and when.
    grace: Option<(GameFacts, i64)>,
}

impl GameState {
    /// Applies one tracker event at `now`. `grace`: whether an `Ended` starts the grace period
    /// (false for a rules reset: the user just said it is not a game).
    pub fn apply(&mut self, ev: &GameEvent, now: i64, grace: bool) -> Effects {
        match ev {
            GameEvent::Started(g) | GameEvent::Rebound { game: g, .. } => {
                let new = GameFacts::from_game(g);
                let policy = self.current.as_ref().map(|c| c.pid) != Some(new.pid);
                let monitor = (new.monitor != 0).then_some(new.monitor);
                self.current = Some(new);
                self.grace = None;
                Effects {
                    policy,
                    monitor,
                    supervise: true,
                    status: true,
                }
            }
            GameEvent::MonitorChanged(g) => match &mut self.current {
                Some(c) if c.pid == g.pid => {
                    c.monitor = g.monitor;
                    Effects {
                        monitor: (g.monitor != 0).then_some(g.monitor),
                        ..Effects::default()
                    }
                }
                _ => Effects::default(),
            },
            GameEvent::Ended { pid, .. } => {
                if self.current.as_ref().is_none_or(|c| c.pid != *pid) {
                    return Effects::default();
                }
                let ended = self.current.take().expect("checked above");
                self.grace = grace.then_some((ended, now));
                Effects {
                    policy: true,
                    monitor: None,
                    supervise: true,
                    status: true,
                }
            }
        }
    }

    /// Drops the game in grace once its 15 s are over. Returns it when it was dropped now.
    pub fn expire(&mut self, now: i64) -> Option<GameFacts> {
        match &self.grace {
            Some((_, at)) if now.saturating_sub(*at) >= GRACE_HNS => self.grace.take().map(|g| g.0),
            _ => None,
        }
    }

    /// The game in grace at `now`, if any.
    pub fn in_grace(&self, now: i64) -> Option<&GameFacts> {
        self.grace
            .as_ref()
            .filter(|(_, at)| now.saturating_sub(*at) < GRACE_HNS)
            .map(|(g, _)| g)
    }

    /// The game pid for the audio policy and the pipeline start (current game only).
    pub fn game_pid(&self) -> Option<u32> {
        self.current.as_ref().map(|g| g.pid)
    }

    /// `status.game`: the current game (not the one in grace).
    pub fn info(&self) -> Option<GameInfo> {
        self.current.as_ref().map(|g| GameInfo {
            name: g.name.clone(),
            exe: g.exe.clone(),
            pid: g.pid,
        })
    }

    /// The `game_elevated` warning.
    pub fn elevated(&self) -> bool {
        self.current.as_ref().is_some_and(|g| g.elevated)
    }

    /// The `games_only` hold applies: no current game and none in grace.
    pub fn hold_applies(&self, now: i64) -> bool {
        self.current.is_none() && self.in_grace(now).is_none()
    }

    /// The game a clip saved at `now` is named after: current, else in grace, else none.
    pub fn clip_game(&self, now: i64) -> Option<ClipGame> {
        self.current
            .as_ref()
            .or_else(|| self.in_grace(now))
            .map(|g| ClipGame {
                name: g.name.clone(),
                exe: g.exe.clone(),
            })
    }

    /// The monitor a pipeline that starts now should capture in `auto` mode: the current
    /// game's, else the game in grace's; None = the primary display.
    pub fn start_monitor(&self, now: i64) -> Option<isize> {
        self.current
            .as_ref()
            .or_else(|| self.in_grace(now))
            .map(|g| g.monitor)
            .filter(|&m| m != 0)
    }
}

/// Whether the `game_elevated` warning applies: the current game runs elevated and the recorder
/// does not (an elevated recorder gets the hotkey over an elevated game). An unknown recorder
/// elevation (`None`) counts as not elevated.
pub fn elevation_warning(game_elevated: bool, recorder_elevated: Option<bool>) -> bool {
    game_elevated && recorder_elevated != Some(true)
}

/// True for `capture.display = "auto"`, trimmed and case-insensitive (the only mode in which a
/// game moves the capture). The one definition: `config::resolve_monitor` uses it too.
pub fn is_auto(display: &str) -> bool {
    display.trim().eq_ignore_ascii_case("auto")
}

/// Whether the capture should move to `wanted` (the game's monitor) while `captured` is being
/// captured: only in `auto` mode, only to a known monitor, only when it differs.
pub fn retarget_to(display: &str, wanted: isize, captured: isize) -> Option<isize> {
    (is_auto(display) && wanted != 0 && wanted != captured).then_some(wanted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elevation_warning_combinations() {
        // Elevated game, normal recorder: the hotkey may not arrive.
        assert!(elevation_warning(true, Some(false)));
        // Elevated game, elevated recorder: the hotkey works.
        assert!(!elevation_warning(true, Some(true)));
        // Normal game: never, whatever the recorder is.
        assert!(!elevation_warning(false, Some(false)));
        assert!(!elevation_warning(false, Some(true)));
        // Unknown recorder elevation counts as not elevated.
        assert!(elevation_warning(true, None));
        assert!(!elevation_warning(false, None));
    }
    use yoink_game::Reason;

    const S: i64 = 10_000_000;

    fn game(pid: u32, exe: &str, name: &str, monitor: isize, elevated: bool) -> Game {
        Game {
            pid,
            created: 1,
            exe: exe.into(),
            exe_path: format!(r"C:\Games\{exe}"),
            name: name.into(),
            hwnd: 0x10,
            monitor,
            elevated,
            reason: Reason::AlwaysList,
        }
    }

    fn ended(pid: u32, exe: &str) -> GameEvent {
        GameEvent::Ended {
            pid,
            exe: exe.into(),
        }
    }

    #[test]
    fn empty_state() {
        let s = GameState::default();
        assert_eq!(s.game_pid(), None);
        assert_eq!(s.info(), None);
        assert!(!s.elevated());
        assert!(s.hold_applies(0));
        assert_eq!(s.clip_game(0), None);
        assert_eq!(s.start_monitor(0), None);
    }

    #[test]
    fn started_sets_everything() {
        let mut s = GameState::default();
        let e = s.apply(
            &GameEvent::Started(game(10, "cs2.exe", "Counter-Strike 2", 7, false)),
            0,
            true,
        );
        assert_eq!(
            e,
            Effects {
                policy: true,
                monitor: Some(7),
                supervise: true,
                status: true
            }
        );
        assert_eq!(s.game_pid(), Some(10));
        assert_eq!(
            s.info(),
            Some(GameInfo {
                name: "Counter-Strike 2".into(),
                exe: "cs2.exe".into(),
                pid: 10
            })
        );
        assert!(!s.hold_applies(0));
        assert_eq!(
            s.clip_game(0),
            Some(ClipGame {
                name: "Counter-Strike 2".into(),
                exe: "cs2.exe".into()
            })
        );
        assert_eq!(s.start_monitor(0), Some(7));
        // An unknown monitor asks for no retarget.
        let mut s = GameState::default();
        let e = s.apply(
            &GameEvent::Started(game(1, "a.exe", "A", 0, false)),
            0,
            true,
        );
        assert_eq!(e.monitor, None);
        assert_eq!(s.start_monitor(0), None);
    }

    #[test]
    fn started_replaces_a_running_game_without_ended() {
        let mut s = GameState::default();
        s.apply(
            &GameEvent::Started(game(10, "a.exe", "A", 1, true)),
            0,
            true,
        );
        assert!(s.elevated());
        let e = s.apply(
            &GameEvent::Started(game(20, "b.exe", "B", 2, false)),
            S,
            true,
        );
        assert!(e.policy && e.supervise && e.status);
        assert_eq!(e.monitor, Some(2));
        assert_eq!(s.game_pid(), Some(20));
        // The replaced game's elevation is gone with it; nothing is in grace.
        assert!(!s.elevated());
        assert_eq!(s.in_grace(S), None);
        assert_eq!(s.clip_game(S).unwrap().name, "B");
        // A late Ended of the replaced game changes nothing.
        assert_eq!(
            s.apply(&ended(10, "a.exe"), 2 * S, true),
            Effects::default()
        );
        assert_eq!(s.game_pid(), Some(20));
    }

    #[test]
    fn rebound_takes_the_new_pid() {
        let mut s = GameState::default();
        s.apply(
            &GameEvent::Started(game(10, "a.exe", "A", 1, false)),
            0,
            true,
        );
        let e = s.apply(
            &GameEvent::Rebound {
                old_pid: 10,
                game: game(11, "a.exe", "A", 1, false),
            },
            S,
            true,
        );
        assert!(e.policy);
        assert_eq!(e.monitor, Some(1));
        assert_eq!(s.game_pid(), Some(11));
        assert_eq!(s.info().unwrap().name, "A");
    }

    #[test]
    fn ended_then_grace_runs_out() {
        let mut s = GameState::default();
        s.apply(
            &GameEvent::Started(game(10, "a.exe", "A", 3, true)),
            0,
            true,
        );
        let t = 100 * S;
        let e = s.apply(&ended(10, "a.exe"), t, true);
        assert_eq!(
            e,
            Effects {
                policy: true,
                monitor: None,
                supervise: true,
                status: true
            }
        );
        // No current game at once: no pid, no status game, no elevation warning.
        assert_eq!(s.game_pid(), None);
        assert_eq!(s.info(), None);
        assert!(!s.elevated());
        // In grace: no hold, clips named after it, a restart would start on its monitor.
        for now in [t, t + 14 * S, t + GRACE_HNS - 1] {
            assert!(!s.hold_applies(now), "{now}");
            assert_eq!(s.clip_game(now).unwrap().name, "A");
            assert_eq!(s.start_monitor(now), Some(3));
            assert_eq!(s.expire(now), None);
        }
        // After 15 s: hold, Desktop clips.
        assert!(s.hold_applies(t + GRACE_HNS));
        assert_eq!(s.clip_game(t + GRACE_HNS), None);
        assert_eq!(s.expire(t + GRACE_HNS).unwrap().name, "A");
        assert_eq!(s.expire(t + GRACE_HNS), None);
        assert!(s.hold_applies(t + GRACE_HNS));
    }

    #[test]
    fn same_exe_back_inside_the_grace() {
        let mut s = GameState::default();
        s.apply(
            &GameEvent::Started(game(10, "a.exe", "A", 1, false)),
            0,
            true,
        );
        s.apply(&ended(10, "a.exe"), 10 * S, true);
        let e = s.apply(
            &GameEvent::Rebound {
                old_pid: 10,
                game: game(12, "a.exe", "A", 1, false),
            },
            15 * S,
            true,
        );
        assert!(e.policy && e.supervise);
        assert_eq!(s.game_pid(), Some(12));
        assert_eq!(s.in_grace(15 * S), None);
        // Long after the old grace would have ended, the game is still current.
        assert!(!s.hold_applies(60 * S));
        assert_eq!(s.expire(60 * S), None);
        assert_eq!(s.clip_game(60 * S).unwrap().name, "A");
    }

    #[test]
    fn another_game_during_the_grace() {
        let mut s = GameState::default();
        s.apply(
            &GameEvent::Started(game(10, "a.exe", "A", 1, false)),
            0,
            true,
        );
        s.apply(&ended(10, "a.exe"), S, true);
        s.apply(
            &GameEvent::Started(game(20, "b.exe", "B", 2, false)),
            2 * S,
            true,
        );
        assert_eq!(s.in_grace(2 * S), None);
        assert_eq!(s.clip_game(2 * S).unwrap().name, "B");
    }

    #[test]
    fn rules_reset_ends_without_grace() {
        let mut s = GameState::default();
        s.apply(
            &GameEvent::Started(game(10, "a.exe", "A", 1, true)),
            0,
            true,
        );
        let e = s.apply(&ended(10, "a.exe"), S, false);
        assert!(e.policy && e.supervise && e.status);
        assert_eq!(s.game_pid(), None);
        assert!(!s.elevated());
        assert!(s.hold_applies(S));
        assert_eq!(s.clip_game(S), None);
        assert_eq!(s.in_grace(S), None);
        // After the reset the tracker looks again; a game it accepts starts as usual.
        let e = s.apply(
            &GameEvent::Started(game(10, "a.exe", "A", 1, false)),
            2 * S,
            true,
        );
        assert!(e.policy && e.supervise);
        assert!(!s.hold_applies(2 * S));
    }

    #[test]
    fn monitor_changed() {
        let mut s = GameState::default();
        // Without a current game: nothing.
        let mc = GameEvent::MonitorChanged(game(10, "a.exe", "A", 5, false));
        assert_eq!(s.apply(&mc, 0, true), Effects::default());
        s.apply(
            &GameEvent::Started(game(10, "a.exe", "A", 1, false)),
            0,
            true,
        );
        let e = s.apply(&mc, S, true);
        assert_eq!(
            e,
            Effects {
                monitor: Some(5),
                ..Effects::default()
            }
        );
        assert_eq!(s.start_monitor(S), Some(5));
        // Another pid's monitor change is ignored.
        let other = GameEvent::MonitorChanged(game(99, "b.exe", "B", 9, false));
        assert_eq!(s.apply(&other, S, true), Effects::default());
        assert_eq!(s.start_monitor(S), Some(5));
    }

    #[test]
    fn elevation_set_and_cleared() {
        let mut s = GameState::default();
        s.apply(&GameEvent::Started(game(1, "a.exe", "A", 1, true)), 0, true);
        assert!(s.elevated());
        s.apply(&ended(1, "a.exe"), S, true);
        assert!(!s.elevated(), "cleared when the game ends");
        s.apply(
            &GameEvent::Started(game(2, "b.exe", "B", 1, true)),
            2 * S,
            true,
        );
        assert!(s.elevated());
        s.apply(
            &GameEvent::Rebound {
                old_pid: 2,
                game: game(3, "b.exe", "B", 1, false),
            },
            3 * S,
            true,
        );
        assert!(
            !s.elevated(),
            "cleared when another process takes its place"
        );
    }

    #[test]
    fn retarget_decision() {
        assert_eq!(retarget_to("auto", 2, 1), Some(2));
        assert_eq!(retarget_to(" AUTO ", 2, 1), Some(2));
        assert_eq!(retarget_to("auto", 1, 1), None, "already captured");
        assert_eq!(retarget_to("auto", 0, 1), None, "unknown monitor");
        assert_eq!(retarget_to(r"\\.\DISPLAY2", 2, 1), None, "fixed display");
        assert_eq!(retarget_to(r"\\.\DISPLAY1", 1, 2), None, "fixed display");
        assert!(is_auto("auto") && !is_auto(r"\\.\DISPLAY1"));
    }
}
