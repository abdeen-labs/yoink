// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The current-game tracker: a state machine fed with foreground-window snapshots and a
//! monotonic clock (architecture 11.5). All system access goes through [`ProcessProbe`].

use crate::classify::{GameRules, Reason, Verdict, WindowInfo, classify};
use crate::name::display_name;

/// The current game.
#[derive(Clone, Debug, PartialEq)]
pub struct Game {
    pub pid: u32,
    /// Process creation FILETIME as u64; 0 when it could not be read.
    pub created: u64,
    /// Lower-case file name, e.g. "cs2.exe"; may be empty when it could not be read.
    pub exe: String,
    /// Full exe path; may be empty.
    pub exe_path: String,
    /// Display name, never empty (see [`display_name`]).
    pub name: String,
    /// The game's window that was last seen in the foreground.
    pub hwnd: isize,
    /// HMONITOR of that window's monitor; 0 when unknown.
    pub monitor: isize,
    /// `WindowInfo::elevated` with an unknown answer (`None`) as `false`.
    pub elevated: bool,
    pub reason: Reason,
}

/// What changed.
#[derive(Clone, Debug, PartialEq)]
pub enum GameEvent {
    /// A new current game; replaces any current game. No `Ended` is emitted for a replaced game
    /// that is still running.
    Started(Game),
    /// The same exe as the current game (or as the game that exited less than
    /// [`Tracker::REBIND_MEMORY_HNS`] ago) settled under another pid or creation time.
    Rebound { old_pid: u32, game: Game },
    /// The current game's window, in the foreground, moved to another monitor.
    MonitorChanged(Game),
    /// The current game's process exited (or [`Tracker::reset`] forgot it).
    Ended { pid: u32, exe: String },
}

/// What the tracker needs from the system; the real one is `SystemProbe`, tests use a fake.
pub trait ProcessProbe {
    fn is_alive(&self, pid: u32, created: u64) -> bool;
    /// True when `pid` is one of `own` or has one of them among its ancestors.
    fn is_descendant_of(&self, pid: u32, own: &[u32]) -> bool;
    /// FileDescription of the exe, trimmed; None when missing or unreadable.
    fn file_description(&self, exe_path: &str) -> Option<String>;
}

/// A game candidate waiting to hold the foreground for [`Tracker::SETTLE_HNS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Candidate {
    pid: u32,
    created: u64,
    since: i64,
}

/// The game that exited recently, for rebinding.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Exited {
    pid: u32,
    exe: String,
    at: i64,
}

/// Decides which process is the current game.
///
/// Cost: an `update` that changes nothing makes at most one [`ProcessProbe::is_alive`] call (when
/// there is a current game) and does not allocate. [`ProcessProbe::is_descendant_of`] (a process
/// snapshot) and [`ProcessProbe::file_description`] (a file read) are called only when a
/// candidate settles (which also checks that the candidate's process is still alive, so a stale
/// snapshot of a dead process's window never becomes the game).
#[derive(Debug, Default)]
pub struct Tracker {
    current: Option<Game>,
    candidate: Option<Candidate>,
    exited: Option<Exited>,
    /// Last process found to descend from one of the host's own pids: (pid, created).
    own_child: Option<(u32, u64)>,
}

impl Tracker {
    /// How long a candidate must hold the foreground: 1 s in 100 ns units.
    pub const SETTLE_HNS: i64 = 10_000_000;
    /// How long the exe of an exited game is remembered for rebinding: 30 s.
    pub const REBIND_MEMORY_HNS: i64 = 300_000_000;

    pub fn new() -> Tracker {
        Tracker::default()
    }

    /// Call on every foreground event and every 2 s. `now_hns` is a monotonic time in 100 ns
    /// units (the daemon passes its QPC clock). `foreground` is the foreground window right now,
    /// or None. Returns the events this call produced, in order (usually none; at most a few,
    /// e.g. Ended then Started).
    pub fn update(
        &mut self,
        now_hns: i64,
        foreground: Option<&WindowInfo>,
        rules: &GameRules,
        probe: &dyn ProcessProbe,
    ) -> Vec<GameEvent> {
        let mut events = Vec::new();

        // 1. Has the current game exited?
        if let Some(g) = &self.current
            && !probe.is_alive(g.pid, g.created)
        {
            let g = self.current.take().expect("checked above");
            log::info!("game: {} (pid {}) exited", g.exe, g.pid);
            self.exited = Some(Exited {
                pid: g.pid,
                exe: g.exe.clone(),
                at: now_hns,
            });
            events.push(GameEvent::Ended {
                pid: g.pid,
                exe: g.exe,
            });
        }
        if let Some(x) = &self.exited
            && now_hns.saturating_sub(x.at) > Self::REBIND_MEMORY_HNS
        {
            self.exited = None;
        }

        // 2. The foreground window.
        let Some(w) = foreground else {
            self.candidate = None;
            return events;
        };
        if let Some(g) = &mut self.current
            && g.pid == w.pid
            && g.created == w.created
        {
            self.candidate = None;
            g.hwnd = w.hwnd;
            if w.monitor != 0 && w.monitor != g.monitor {
                g.monitor = w.monitor;
                log::info!("game: {} moved to another monitor", g.exe);
                events.push(GameEvent::MonitorChanged(g.clone()));
            }
            return events;
        }
        if self.own_child == Some((w.pid, w.created)) {
            self.candidate = None;
            return events;
        }
        let reason = match classify(w, rules) {
            Verdict::Game(r) => r,
            Verdict::NotGame(_) => {
                self.candidate = None;
                return events;
            }
        };
        let since = match self.candidate {
            Some(c) if c.pid == w.pid && c.created == w.created => c.since,
            _ => {
                self.candidate = Some(Candidate {
                    pid: w.pid,
                    created: w.created,
                    since: now_hns,
                });
                now_hns
            }
        };
        if now_hns.saturating_sub(since) < Self::SETTLE_HNS {
            return events;
        }

        // 3. The candidate settles.
        self.candidate = None;
        if !probe.is_alive(w.pid, w.created) {
            // A stale snapshot of a window whose process has gone.
            return events;
        }
        if !rules.own_pids.is_empty() && probe.is_descendant_of(w.pid, &rules.own_pids) {
            log::debug!("game: {} (pid {}) is one of ours; ignored", w.exe, w.pid);
            self.own_child = Some((w.pid, w.created));
            return events;
        }
        let game = self.make_game(w, reason, probe);
        let old_pid = match (&self.current, &self.exited) {
            (Some(cur), _) if !cur.exe.is_empty() && cur.exe == game.exe => Some(cur.pid),
            (None, Some(x)) if !x.exe.is_empty() && x.exe == game.exe => Some(x.pid),
            _ => None,
        };
        self.exited = None;
        log::info!(
            "game: {} \"{}\" (pid {}, {:?}{}){}",
            game.exe,
            game.name,
            game.pid,
            game.reason,
            if game.elevated { ", elevated" } else { "" },
            match old_pid {
                Some(p) => format!(", rebound from pid {p}"),
                None => String::new(),
            }
        );
        self.current = Some(game.clone());
        events.push(match old_pid {
            Some(old_pid) => GameEvent::Rebound { old_pid, game },
            None => GameEvent::Started(game),
        });
        events
    }

    fn make_game(&self, w: &WindowInfo, reason: Reason, probe: &dyn ProcessProbe) -> Game {
        let desc = if w.exe_path.is_empty() {
            None
        } else {
            probe.file_description(&w.exe_path)
        };
        Game {
            pid: w.pid,
            created: w.created,
            exe: w.exe.clone(),
            exe_path: w.exe_path.clone(),
            name: display_name(desc.as_deref(), &w.title, &w.exe),
            hwnd: w.hwnd,
            monitor: w.monitor,
            elevated: w.elevated.unwrap_or(false),
            reason,
        }
    }

    pub fn current(&self) -> Option<&Game> {
        self.current.as_ref()
    }

    /// Forget the current game and any candidate (the daemon calls this when the lists change;
    /// the next updates re-evaluate from scratch). Returns Ended if there was a game.
    pub fn reset(&mut self) -> Option<GameEvent> {
        self.candidate = None;
        self.exited = None;
        self.own_child = None;
        self.current.take().map(|g| GameEvent::Ended {
            pid: g.pid,
            exe: g.exe,
        })
    }

    /// When the caller should call `update` again even without a foreground event (a candidate
    /// is waiting to settle): Some(deadline in hns), else None.
    pub fn next_deadline_hns(&self) -> Option<i64> {
        self.candidate
            .map(|c| c.since.saturating_add(Self::SETTLE_HNS))
    }
}
