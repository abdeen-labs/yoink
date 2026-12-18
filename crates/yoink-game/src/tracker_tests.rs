// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Unit tests of the tracker with a fake probe and hand-fed times.

use std::cell::{Cell, RefCell};

use crate::classify::{GameRules, Reason, Rect, WindowInfo};
use crate::tracker::{Game, GameEvent, ProcessProbe, Tracker};

const S: i64 = 10_000_000; // 1 s in hns
const MON1: isize = 0x101;
const MON2: isize = 0x202;
const R1: Rect = Rect {
    left: 0,
    top: 0,
    right: 3840,
    bottom: 2160,
};
const R2: Rect = Rect {
    left: 3840,
    top: 0,
    right: 3840 + 2560,
    bottom: 1440,
};

#[derive(Default)]
struct Fake {
    alive: RefCell<Vec<(u32, u64)>>,
    /// (pid, ancestor pids)
    parents: RefCell<Vec<(u32, Vec<u32>)>>,
    descendant_calls: Cell<u32>,
    description_calls: Cell<u32>,
    alive_calls: Cell<u32>,
    description: RefCell<Option<String>>,
}

impl Fake {
    fn spawn(&self, pid: u32, created: u64) {
        self.alive.borrow_mut().push((pid, created));
    }
    fn kill(&self, pid: u32) {
        self.alive.borrow_mut().retain(|&(p, _)| p != pid);
    }
}

impl ProcessProbe for Fake {
    fn is_alive(&self, pid: u32, created: u64) -> bool {
        self.alive_calls.set(self.alive_calls.get() + 1);
        self.alive.borrow().contains(&(pid, created))
    }
    fn is_descendant_of(&self, pid: u32, own: &[u32]) -> bool {
        self.descendant_calls.set(self.descendant_calls.get() + 1);
        own.contains(&pid)
            || self
                .parents
                .borrow()
                .iter()
                .any(|(p, anc)| *p == pid && anc.iter().any(|a| own.contains(a)))
    }
    fn file_description(&self, _exe_path: &str) -> Option<String> {
        self.description_calls.set(self.description_calls.get() + 1);
        self.description.borrow().clone()
    }
}

/// A borderless fullscreen game window.
fn game_win(pid: u32, exe: &str) -> WindowInfo {
    WindowInfo {
        hwnd: 0x1000 + pid as isize,
        pid,
        created: pid as u64 * 10,
        exe_path: format!(r"C:\Games\{exe}"),
        exe: exe.into(),
        class: "GameWnd".into(),
        title: format!("{exe} title"),
        visible: true,
        rect: R1,
        monitor: MON1,
        monitor_rect: R1,
        elevated: Some(false),
        ..Default::default()
    }
}

fn browser() -> WindowInfo {
    WindowInfo {
        rect: Rect {
            left: 10,
            top: 10,
            right: 800,
            bottom: 600,
        },
        ..game_win(900, "chrome.exe")
    }
}

/// A tracker with fake processes `wins` alive.
fn setup(wins: &[&WindowInfo]) -> (Tracker, Fake, GameRules) {
    let fake = Fake::default();
    for w in wins {
        fake.spawn(w.pid, w.created);
    }
    (Tracker::new(), fake, GameRules::default())
}

/// Feeds `w` in the foreground at 0 and at 1 s; returns the events of the second call.
fn settle(t: &mut Tracker, at: i64, w: &WindowInfo, r: &GameRules, p: &Fake) -> Vec<GameEvent> {
    assert_eq!(t.update(at, Some(w), r, p), vec![]);
    t.update(at + S, Some(w), r, p)
}

fn started(ev: &[GameEvent]) -> &Game {
    match ev {
        [GameEvent::Started(g)] => g,
        other => panic!("expected one Started, got {other:?}"),
    }
}

#[test]
fn settles_after_one_second() {
    let g = game_win(10, "cs2.exe");
    let (mut t, p, r) = setup(&[&g]);
    assert_eq!(t.update(0, Some(&g), &r, &p), vec![]);
    assert_eq!(t.next_deadline_hns(), Some(S));
    assert_eq!(t.update(S - 1, Some(&g), &r, &p), vec![]);
    assert!(t.current().is_none());
    let ev = t.update(S, Some(&g), &r, &p);
    let game = started(&ev);
    assert_eq!(game.pid, 10);
    assert_eq!(game.created, 100);
    assert_eq!(game.exe, "cs2.exe");
    assert_eq!(game.exe_path, r"C:\Games\cs2.exe");
    assert_eq!(game.name, "cs2.exe title"); // no description: title
    assert_eq!(game.hwnd, g.hwnd);
    assert_eq!(game.monitor, MON1);
    assert!(!game.elevated);
    assert_eq!(game.reason, Reason::CoversMonitor);
    assert_eq!(t.current(), Some(game));
    assert_eq!(t.next_deadline_hns(), None);
}

#[test]
fn interruption_restarts_the_wait() {
    let g = game_win(10, "cs2.exe");
    let (mut t, p, r) = setup(&[&g]);
    t.update(0, Some(&g), &r, &p);
    t.update(S / 2, Some(&browser()), &r, &p);
    assert_eq!(t.next_deadline_hns(), None);
    assert_eq!(t.update(S * 6 / 10, Some(&g), &r, &p), vec![]);
    assert_eq!(t.next_deadline_hns(), Some(S * 16 / 10));
    assert_eq!(t.update(S * 15 / 10, Some(&g), &r, &p), vec![]);
    assert!(t.current().is_none());
    started(&t.update(S * 16 / 10, Some(&g), &r, &p));
    // No foreground at all also restarts the wait.
    let h = game_win(11, "other.exe");
    p.spawn(11, 110);
    t.update(10 * S, Some(&h), &r, &p);
    t.update(10 * S + S / 2, None, &r, &p);
    assert_eq!(t.update(11 * S, Some(&h), &r, &p), vec![]);
    assert_eq!(t.current().unwrap().pid, 10);
}

#[test]
fn another_game_in_between_restarts_the_wait() {
    let a = game_win(10, "a.exe");
    let b = game_win(11, "b.exe");
    let (mut t, p, r) = setup(&[&a, &b]);
    t.update(0, Some(&a), &r, &p);
    t.update(S / 2, Some(&b), &r, &p);
    assert_eq!(t.update(S, Some(&a), &r, &p), vec![]);
    assert_eq!(t.update(S + S / 2, Some(&b), &r, &p), vec![]);
    let ev = t.update(S * 5 / 2, Some(&b), &r, &p);
    assert_eq!(started(&ev).pid, 11);
}

#[test]
fn stays_current_through_alt_tab() {
    let g = game_win(10, "cs2.exe");
    let (mut t, p, r) = setup(&[&g]);
    started(&settle(&mut t, 0, &g, &r, &p));
    for i in 0..10 {
        assert_eq!(
            t.update(2 * S + i * 2 * S, Some(&browser()), &r, &p),
            vec![]
        );
    }
    assert_eq!(t.update(30 * S, None, &r, &p), vec![]);
    assert_eq!(t.current().unwrap().pid, 10);
    // Back in the game: nothing to report.
    assert_eq!(t.update(31 * S, Some(&g), &r, &p), vec![]);
}

#[test]
fn replaced_when_another_settles() {
    let a = game_win(10, "a.exe");
    let b = game_win(11, "b.exe");
    let (mut t, p, r) = setup(&[&a, &b]);
    settle(&mut t, 0, &a, &r, &p);
    let ev = settle(&mut t, 5 * S, &b, &r, &p);
    assert_eq!(started(&ev).pid, 11);
    assert_eq!(t.current().unwrap().exe, "b.exe");
}

#[test]
fn ended_when_process_dies_in_background() {
    let g = game_win(10, "cs2.exe");
    let (mut t, p, r) = setup(&[&g]);
    settle(&mut t, 0, &g, &r, &p);
    t.update(2 * S, Some(&browser()), &r, &p);
    p.kill(10);
    let ev = t.update(4 * S, Some(&browser()), &r, &p);
    assert_eq!(
        ev,
        vec![GameEvent::Ended {
            pid: 10,
            exe: "cs2.exe".into()
        }]
    );
    assert!(t.current().is_none());
    assert_eq!(t.update(6 * S, Some(&browser()), &r, &p), vec![]);
}

#[test]
fn ended_when_process_dies_in_foreground() {
    let g = game_win(10, "cs2.exe");
    let (mut t, p, r) = setup(&[&g]);
    settle(&mut t, 0, &g, &r, &p);
    p.kill(10);
    // The dead process's window is still reported once (a stale snapshot): Ended, and the
    // stale window becomes a candidate that can never settle because it is dead.
    let ev = t.update(2 * S, Some(&g), &r, &p);
    assert_eq!(ev.len(), 1);
    assert!(matches!(ev[0], GameEvent::Ended { pid: 10, .. }));
    assert_eq!(t.update(3 * S, Some(&g), &r, &p), vec![]);
    assert_eq!(t.update(9 * S, Some(&g), &r, &p), vec![]);
    assert!(t.current().is_none());
}

#[test]
fn same_pid_new_creation_time_is_not_the_current_game() {
    let g = game_win(10, "cs2.exe");
    let (mut t, p, r) = setup(&[&g]);
    settle(&mut t, 0, &g, &r, &p);
    // pid 10 reused by another process of the same exe.
    p.kill(10);
    let g2 = WindowInfo {
        created: 999,
        ..g.clone()
    };
    p.spawn(10, 999);
    let ev = t.update(3 * S, Some(&g2), &r, &p);
    assert!(matches!(ev[..], [GameEvent::Ended { pid: 10, .. }]));
    let ev = t.update(4 * S, Some(&g2), &r, &p);
    match &ev[..] {
        [GameEvent::Rebound { old_pid: 10, game }] => assert_eq!(game.created, 999),
        other => panic!("{other:?}"),
    }
}

#[test]
fn rebind_while_old_pid_alive() {
    let a = game_win(10, "game.exe");
    let a2 = game_win(20, "game.exe");
    let (mut t, p, r) = setup(&[&a, &a2]);
    settle(&mut t, 0, &a, &r, &p);
    let ev = settle(&mut t, 3 * S, &a2, &r, &p);
    match &ev[..] {
        [GameEvent::Rebound { old_pid: 10, game }] => {
            assert_eq!(game.pid, 20);
            assert_eq!(game.exe, "game.exe");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(t.current().unwrap().pid, 20);
    // The old pid dying later does not end the rebound game.
    p.kill(10);
    assert_eq!(t.update(10 * S, Some(&a2), &r, &p), vec![]);
}

#[test]
fn rebind_within_30_s_after_exit() {
    let a = game_win(10, "game.exe");
    let a2 = game_win(20, "game.exe");
    let (mut t, p, r) = setup(&[&a]);
    settle(&mut t, 0, &a, &r, &p);
    p.kill(10);
    let ev = t.update(5 * S, None, &r, &p);
    assert!(matches!(ev[..], [GameEvent::Ended { pid: 10, .. }]));
    p.spawn(20, 200);
    // Settles at 5 s + 29 s = 34 s, within 30 s of the exit.
    t.update(33 * S, Some(&a2), &r, &p);
    let ev = t.update(34 * S, Some(&a2), &r, &p);
    assert!(
        matches!(&ev[..], [GameEvent::Rebound { old_pid: 10, game }] if game.pid == 20),
        "{ev:?}"
    );
}

#[test]
fn rebind_memory_expires_after_30_s() {
    let a = game_win(10, "game.exe");
    let a2 = game_win(20, "game.exe");
    let (mut t, p, r) = setup(&[&a]);
    settle(&mut t, 0, &a, &r, &p);
    p.kill(10);
    t.update(5 * S, None, &r, &p);
    p.spawn(20, 200);
    // Settles 31 s after the exit.
    t.update(35 * S, Some(&a2), &r, &p);
    let ev = t.update(36 * S, Some(&a2), &r, &p);
    assert_eq!(started(&ev).pid, 20);
}

#[test]
fn different_game_after_exit_is_started() {
    let a = game_win(10, "a.exe");
    let b = game_win(11, "b.exe");
    let (mut t, p, r) = setup(&[&a, &b]);
    settle(&mut t, 0, &a, &r, &p);
    p.kill(10);
    t.update(3 * S, Some(&b), &r, &p);
    let ev = t.update(4 * S, Some(&b), &r, &p);
    assert_eq!(started(&ev).pid, 11);
}

#[test]
fn ended_then_started_in_one_update() {
    let a = game_win(10, "a.exe");
    let b = game_win(11, "b.exe");
    let (mut t, p, r) = setup(&[&a, &b]);
    settle(&mut t, 0, &a, &r, &p);
    t.update(3 * S, Some(&b), &r, &p);
    p.kill(10);
    let ev = t.update(4 * S, Some(&b), &r, &p);
    assert!(matches!(
        &ev[..],
        [GameEvent::Ended { pid: 10, .. }, GameEvent::Started(g)] if g.pid == 11
    ));
}

#[test]
fn monitor_changed_only_in_foreground() {
    let g = game_win(10, "cs2.exe");
    let (mut t, p, r) = setup(&[&g]);
    settle(&mut t, 0, &g, &r, &p);
    let moved = WindowInfo {
        monitor: MON2,
        monitor_rect: R2,
        rect: R2,
        ..g.clone()
    };
    let ev = t.update(3 * S, Some(&moved), &r, &p);
    match &ev[..] {
        [GameEvent::MonitorChanged(game)] => assert_eq!(game.monitor, MON2),
        other => panic!("{other:?}"),
    }
    assert_eq!(t.current().unwrap().monitor, MON2);
    // Again on the same monitor: nothing.
    assert_eq!(t.update(5 * S, Some(&moved), &r, &p), vec![]);
    // A windowed (non-covering) game window still counts: it is the current game's process.
    let back = WindowInfo {
        rect: Rect {
            left: 10,
            top: 10,
            right: 500,
            bottom: 500,
        },
        ..g.clone()
    };
    assert_eq!(t.update(7 * S, Some(&back), &r, &p).len(), 1);
    // Unknown monitor: no event.
    let unknown = WindowInfo { monitor: 0, ..g };
    assert_eq!(t.update(9 * S, Some(&unknown), &r, &p), vec![]);
    assert_eq!(t.current().unwrap().monitor, MON1);
}

#[test]
fn own_process_rejected() {
    let g = game_win(10, "cs2.exe");
    let (mut t, p, mut r) = setup(&[&g]);
    r.own_pids = vec![10];
    t.update(0, Some(&g), &r, &p);
    assert_eq!(t.update(5 * S, Some(&g), &r, &p), vec![]);
    assert!(t.current().is_none());
    assert_eq!(p.descendant_calls.get(), 0); // rejected by classify already
}

#[test]
fn own_descendant_rejected_and_walk_only_at_settle() {
    let g = game_win(10, "child.exe");
    let (mut t, p, mut r) = setup(&[&g]);
    r.own_pids = vec![1];
    p.parents.borrow_mut().push((10, vec![5, 1]));
    for i in 0..4 {
        t.update(i * S / 4, Some(&g), &r, &p);
    }
    assert_eq!(p.descendant_calls.get(), 0, "no walk before settling");
    assert_eq!(t.update(S, Some(&g), &r, &p), vec![]);
    assert_eq!(p.descendant_calls.get(), 1);
    // Remembered: no new walk, no candidate.
    for i in 2..50 {
        assert_eq!(t.update(i * S, Some(&g), &r, &p), vec![]);
    }
    assert_eq!(p.descendant_calls.get(), 1);
    assert_eq!(t.next_deadline_hns(), None);
    assert!(t.current().is_none());
    // A non-descendant settles normally; one walk.
    let h = game_win(11, "game.exe");
    p.spawn(11, 110);
    started(&settle(&mut t, 60 * S, &h, &r, &p));
    assert_eq!(p.descendant_calls.get(), 2);
}

#[test]
fn reset_forgets_everything() {
    let g = game_win(10, "cs2.exe");
    let (mut t, p, r) = setup(&[&g]);
    assert_eq!(t.reset(), None);
    settle(&mut t, 0, &g, &r, &p);
    assert_eq!(
        t.reset(),
        Some(GameEvent::Ended {
            pid: 10,
            exe: "cs2.exe".into()
        })
    );
    assert!(t.current().is_none());
    assert_eq!(t.reset(), None);
    // Re-evaluated from scratch: settles again as Started (not a rebind).
    started(&settle(&mut t, 5 * S, &g, &r, &p));
    // A pending candidate is forgotten too.
    let h = game_win(11, "h.exe");
    p.spawn(11, 110);
    t.update(10 * S, Some(&h), &r, &p);
    assert!(t.next_deadline_hns().is_some());
    t.reset();
    assert_eq!(t.next_deadline_hns(), None);
}

#[test]
fn rules_change_after_reset() {
    let g = game_win(10, "cs2.exe");
    let (mut t, p, mut r) = setup(&[&g]);
    settle(&mut t, 0, &g, &r, &p);
    r.never = vec!["cs2".into()];
    t.reset();
    assert_eq!(t.update(3 * S, Some(&g), &r, &p), vec![]);
    assert_eq!(t.update(9 * S, Some(&g), &r, &p), vec![]);
    assert!(t.current().is_none());
}

#[test]
fn elevated_game() {
    let g = WindowInfo {
        elevated: Some(true),
        ..game_win(10, "admin.exe")
    };
    let (mut t, p, r) = setup(&[&g]);
    assert!(started(&settle(&mut t, 0, &g, &r, &p)).elevated);
    // Unknown elevation counts as not elevated.
    let h = WindowInfo {
        elevated: None,
        ..game_win(11, "h.exe")
    };
    p.spawn(11, 110);
    assert!(!started(&settle(&mut t, 5 * S, &h, &r, &p)).elevated);
}

#[test]
fn name_from_description_then_title_then_stem() {
    let g = game_win(10, "cs2.exe");
    let (mut t, p, r) = setup(&[&g]);
    *p.description.borrow_mut() = Some("Counter-Strike 2".into());
    assert_eq!(
        started(&settle(&mut t, 0, &g, &r, &p)).name,
        "Counter-Strike 2"
    );
    // No path: the description is not asked for; title.
    let h = WindowInfo {
        exe_path: String::new(),
        ..game_win(11, "h.exe")
    };
    p.spawn(11, 110);
    let calls = p.description_calls.get();
    assert_eq!(
        started(&settle(&mut t, 5 * S, &h, &r, &p)).name,
        "h.exe title"
    );
    assert_eq!(p.description_calls.get(), calls);
    // No path, no title: the stem.
    let k = WindowInfo {
        exe_path: String::new(),
        title: String::new(),
        ..game_win(12, "kgame.exe")
    };
    p.spawn(12, 120);
    assert_eq!(started(&settle(&mut t, 10 * S, &k, &r, &p)).name, "kgame");
}

#[test]
fn nothing_changes_without_allocation() {
    let g = game_win(10, "cs2.exe");
    let (mut t, p, r) = setup(&[&g]);
    settle(&mut t, 0, &g, &r, &p);
    let snapshot = format!("{t:?}");
    let b = browser();
    let before = crate::alloc_count::allocations();
    let desc_before = p.description_calls.get();
    for i in 0..1000 {
        let fg = match i % 3 {
            0 => Some(&g),
            1 => Some(&b),
            _ => None,
        };
        let ev = t.update(2 * S + i * 2 * S, fg, &r, &p);
        assert!(ev.is_empty());
    }
    assert_eq!(
        crate::alloc_count::allocations(),
        before,
        "update allocated"
    );
    assert_eq!(format!("{t:?}"), snapshot);
    assert_eq!(p.description_calls.get(), desc_before);
    assert_eq!(p.descendant_calls.get(), 0);
    // One at settling, then one per update while a game is current.
    assert_eq!(p.alive_calls.get(), 1 + 1000);
}

#[test]
fn waiting_candidate_does_not_allocate() {
    let g = game_win(10, "cs2.exe");
    let (mut t, p, r) = setup(&[&g]);
    let before = crate::alloc_count::allocations();
    for i in 0..1000 {
        assert!(t.update(i, Some(&g), &r, &p).is_empty());
    }
    assert_eq!(crate::alloc_count::allocations(), before);
    assert_eq!(t.next_deadline_hns(), Some(S));
}
