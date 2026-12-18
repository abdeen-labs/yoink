// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Game detection in the daemon (architecture 11.5): the `yoink-game` tracker, how it is fed on
//! the main thread, and what its events do. The decisions themselves are pure and live in
//! [`crate::game_state`].
//!
//! Feeding, all on the main thread and none of it a timer of its own: the foreground hook's
//! message ([`crate::daemon::WM_APP_GAME`]), every eighth 250 ms tick (the 2 s poll), and the
//! first tick at or after `Tracker::next_deadline_hns` (a candidate about to settle). One feed
//! reads the foreground window once (about 21 us) and runs one tracker update; a process
//! snapshot (about 6 ms) happens only when a candidate settles. The hook's callback only posts
//! a message.
//!
//! Test hooks (daemon mode only, like the other `YOINK_TEST_*` variables):
//! - `YOINK_TEST_FOREGROUND_FILE=<path>`: the tracker is fed not with the real foreground window
//!   but with `yoink_game::window_info` of the window whose handle (decimal) is the content of
//!   that file, re-read at every feed, with `tool_window` forced to false (the test helper's
//!   window is a tool window so that it never takes focus). An empty or missing file, content
//!   that is not a number, or a window that is gone means "no foreground window". An empty
//!   variable counts as unset. The real foreground window is then never read.
//! - `YOINK_TEST_RETARGET_AFTER_S=<seconds>`: once, that long after start (or as soon as a
//!   pipeline runs after that), the capture is asked to retarget to the display it already
//!   captures, through the same request slot a game uses, so the video thread's retarget path
//!   can be exercised on a one-display machine.
//!
//! Privacy: window titles are never logged. Game names (an accepted game's display name), exe
//! names and pids are.

use std::path::{Path, PathBuf};
use std::time::Instant;

use windows::Win32::Foundation::HWND;
use yoink_game::{ForegroundHook, GameEvent, GameRules, SystemProbe, Tracker, WindowInfo};
use yoink_proto::settings::Settings;

use crate::app::App;
use crate::daemon::{deadline, env_seconds};
use crate::game_state::{GameState, elevation_warning, retarget_to};

/// Test hook: feed the tracker from a window handle in this file.
pub const ENV_TEST_FOREGROUND_FILE: &str = "YOINK_TEST_FOREGROUND_FILE";
/// Test hook: ask once for a retarget to the captured display this many seconds after start.
pub const ENV_TEST_RETARGET_AFTER: &str = "YOINK_TEST_RETARGET_AFTER_S";
/// The poll runs every this many 250 ms ticks (2 s).
const POLL_EVERY: u32 = 8;

/// The tracker, its inputs and the daemon's game state.
pub struct GameWatch {
    tracker: Tracker,
    rules: GameRules,
    /// Dropped (unhooked) with the app, on the main thread.
    _hook: Option<ForegroundHook>,
    /// Origin of the monotonic clock the tracker and the grace period run on.
    t0: Instant,
    ticks: u32,
    test_file: Option<PathBuf>,
    test_retarget_at: Option<Instant>,
    /// This process runs elevated (read once at start; None: unknown).
    recorder_elevated: Option<bool>,
    /// Current game and game in grace.
    pub(crate) state: GameState,
}

impl GameWatch {
    /// Installs the foreground hook (posting `msg` to `hwnd`); a failure is logged and the 2 s
    /// poll still works.
    pub fn new(hwnd: HWND, msg: u32, settings: &Settings) -> GameWatch {
        let hook = match ForegroundHook::install(hwnd.0 as isize, msg) {
            Ok(h) => {
                log::info!("game detection: foreground hook installed");
                Some(h)
            }
            Err(e) => {
                log::warn!("game detection: foreground hook not installed ({e}); polling only");
                None
            }
        };
        let recorder_elevated = yoink_game::current_process_elevated();
        log::info!(
            "recorder elevated: {}",
            match recorder_elevated {
                Some(true) => "yes (an elevated game gets no warning)",
                Some(false) => "no",
                None => "unknown (treated as no)",
            }
        );
        let test_file = std::env::var_os(ENV_TEST_FOREGROUND_FILE)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        if let Some(p) = &test_file {
            log::info!(
                "game detection: test hook {ENV_TEST_FOREGROUND_FILE} = {}; the real foreground \
                 window is not read",
                p.display()
            );
        }
        GameWatch {
            tracker: Tracker::new(),
            rules: rules(settings),
            _hook: hook,
            t0: Instant::now(),
            ticks: 0,
            test_file,
            test_retarget_at: deadline(env_seconds(ENV_TEST_RETARGET_AFTER)),
            recorder_elevated,
            state: GameState::default(),
        }
    }

    /// The monotonic clock in 100 ns units.
    pub fn now_hns(&self) -> i64 {
        i64::try_from(self.t0.elapsed().as_nanos() / 100).unwrap_or(i64::MAX)
    }

    /// One tracker update with the foreground window as it is now.
    fn feed(&mut self) -> Vec<GameEvent> {
        let now = self.now_hns();
        let fg = match &self.test_file {
            None => yoink_game::foreground_window(),
            Some(p) => test_foreground(p),
        };
        self.tracker
            .update(now, fg.as_ref(), &self.rules, &SystemProbe)
    }

    /// Counts one 250 ms tick; true when the tracker should be fed on it.
    fn tick_due(&mut self) -> bool {
        self.ticks = self.ticks.wrapping_add(1);
        self.ticks.is_multiple_of(POLL_EVERY)
            || self
                .tracker
                .next_deadline_hns()
                .is_some_and(|d| self.now_hns() >= d)
    }
}

/// The tracker's rules: the settings' lists plus this process. The IPC server does not know
/// its clients' process ids, so the window program is not listed; `yoink.exe` is on the
/// built-in list of non-games anyway.
fn rules(settings: &Settings) -> GameRules {
    GameRules {
        always: settings.games.always.clone(),
        never: settings.games.never.clone(),
        own_pids: vec![std::process::id()],
    }
}

/// The handle in the test hook file: a non-zero decimal number, surrounding white space
/// allowed. None for a missing file, an empty one or anything else.
pub fn parse_hwnd(text: Option<&str>) -> Option<isize> {
    let v: isize = text?.trim().parse().ok()?;
    (v != 0).then_some(v)
}

/// The "foreground window" of the test hook (see the module documentation).
fn test_foreground(path: &Path) -> Option<WindowInfo> {
    let text = std::fs::read_to_string(path).ok();
    let mut w = yoink_game::window_info(parse_hwnd(text.as_deref())?)?;
    w.tool_window = false;
    Some(w)
}

impl App {
    /// The foreground hook's message: look again now.
    pub fn on_foreground(&mut self) {
        let events = self.games.feed();
        self.apply_game_events(&events, true);
    }

    /// Game work of the 250 ms tick, before supervision: the end of a grace period (the hold
    /// follows in `desired_hold`), the poll or a settling candidate, the retarget test hook.
    pub(crate) fn game_tick(&mut self) {
        let now = self.games.now_hns();
        if let Some(g) = self.games.state.expire(now) {
            log::info!("game: grace period over for {} ({})", g.name, g.exe);
        }
        if self.games.tick_due() {
            let events = self.games.feed();
            self.apply_game_events(&events, true);
        }
        if self
            .games
            .test_retarget_at
            .is_some_and(|t| Instant::now() >= t)
            && let Some(p) = self.sup.pipeline()
        {
            self.games.test_retarget_at = None;
            let m = p.captured_monitor();
            log::info!(
                "test hook {ENV_TEST_RETARGET_AFTER}: retarget to the captured monitor {m:#x} \
                 requested"
            );
            p.request_monitor(m);
        }
    }

    /// `games.always` / `games.never` changed: reset the tracker with the new rules (a game it
    /// forgets ends at once, without grace) and look again immediately.
    pub(crate) fn reset_game_rules(&mut self) {
        self.games.rules = rules(&self.settings);
        if let Some(ev) = self.games.tracker.reset() {
            self.apply_game_events(&[ev], false);
        }
        let events = self.games.feed();
        self.apply_game_events(&events, true);
    }

    /// Carries out tracker events: game state, audio policy, capture, hold, status.
    fn apply_game_events(&mut self, events: &[GameEvent], grace: bool) {
        let mut status = false;
        for ev in events {
            log_event(ev, grace);
            let now = self.games.now_hns();
            let fx = self.games.state.apply(ev, now, grace);
            self.game_pid = self.games.state.game_pid();
            self.game = self.games.state.info();
            self.game_elevated =
                elevation_warning(self.games.state.elevated(), self.games.recorder_elevated);
            if fx.policy
                && let Some(p) = self.sup.pipeline()
            {
                let own = std::process::id();
                p.set_policy(crate::config::routing_policy(
                    &self.settings,
                    self.game_pid,
                    own,
                ));
                log::info!(
                    "audio policy updated live: game pid {:?} (no pipeline restart)",
                    self.game_pid
                );
            }
            if let Some(m) = fx.monitor
                && let Some(p) = self.sup.pipeline()
                && let Some(to) =
                    retarget_to(&self.settings.capture.display, m, p.captured_monitor())
            {
                log::info!("capture: following the game to monitor {to:#x}");
                p.request_monitor(to);
            }
            if fx.supervise && self.sup.set_hold(self.desired_hold()) {
                self.shared.lock().state = self.sup.state();
                // A lifted hold starts the pipeline from the queue, after this message.
                self.kick();
            }
            status |= fx.status;
        }
        if status {
            self.check_status();
        }
    }
}

fn log_event(ev: &GameEvent, grace: bool) {
    match ev {
        GameEvent::Started(g) => log::info!(
            "game started: {} ({}, pid {}){}",
            g.name,
            g.exe,
            g.pid,
            if g.elevated { ", elevated" } else { "" }
        ),
        GameEvent::Rebound { old_pid, game: g } => log::info!(
            "game rebound: {} ({}), pid {old_pid} -> {}{}",
            g.name,
            g.exe,
            g.pid,
            if g.elevated { ", elevated" } else { "" }
        ),
        GameEvent::MonitorChanged(g) => log::info!(
            "game moved: {} ({}, pid {}) to monitor {:#x}",
            g.name,
            g.exe,
            g.pid,
            g.monitor
        ),
        GameEvent::Ended { pid, exe } => log::info!(
            "game ended: {exe} (pid {pid}){}",
            if grace {
                "; grace period 15 s"
            } else {
                "; game lists changed, no grace period"
            }
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hook_file_contents() {
        assert_eq!(parse_hwnd(None), None, "missing file");
        assert_eq!(parse_hwnd(Some("")), None, "empty file");
        assert_eq!(parse_hwnd(Some("  \r\n")), None, "white space only");
        assert_eq!(parse_hwnd(Some("garbage")), None);
        assert_eq!(parse_hwnd(Some("0x1234")), None, "decimal only");
        assert_eq!(parse_hwnd(Some("12.5")), None);
        assert_eq!(parse_hwnd(Some("0")), None, "no window");
        assert_eq!(parse_hwnd(Some("1312")), Some(1312));
        assert_eq!(parse_hwnd(Some(" 4198 \r\n")), Some(4198));
        assert_eq!(
            parse_hwnd(Some("-5")),
            Some(-5),
            "handles are sign-extended"
        );
    }

    #[test]
    fn hook_file_on_disk() {
        let dir = std::env::temp_dir().join(format!("yoinkd-fg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("foreground.txt");
        // Missing, empty, garbage: no foreground window and no system call on a bogus handle.
        assert!(test_foreground(&f).is_none());
        std::fs::write(&f, "").unwrap();
        assert!(test_foreground(&f).is_none());
        std::fs::write(&f, "not a handle").unwrap();
        assert!(test_foreground(&f).is_none());
        // A number that is no window (handles are multiples of 2; 1 never is a window).
        std::fs::write(&f, "1").unwrap();
        assert!(test_foreground(&f).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rules_from_settings() {
        let mut s = Settings::default();
        s.games.always = vec!["a.exe".into()];
        s.games.never = vec!["b".into()];
        let r = rules(&s);
        assert_eq!(r.always, ["a.exe"]);
        assert_eq!(r.never, ["b"]);
        assert_eq!(r.own_pids, [std::process::id()]);
    }
}
