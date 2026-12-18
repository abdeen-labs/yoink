// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Unit tests of the classifier.

use crate::classify::*;

pub(crate) const MON: Rect = Rect {
    left: 0,
    top: 0,
    right: 3840,
    bottom: 2160,
};

/// A plain window of a non-game process: visible, windowed, not in a library folder.
pub(crate) fn window() -> WindowInfo {
    WindowInfo {
        hwnd: 0x1234,
        pid: 100,
        created: 1,
        exe_path: r"C:\Apps\Indie\game.exe".into(),
        exe: "game.exe".into(),
        class: "UnityWndClass".into(),
        title: "Some Game".into(),
        visible: true,
        rect: Rect {
            left: 100,
            top: 100,
            right: 1380,
            bottom: 820,
        },
        monitor: 0x77,
        monitor_rect: MON,
        elevated: Some(false),
        ..Default::default()
    }
}

/// A borderless window exactly covering the monitor.
pub(crate) fn fullscreen() -> WindowInfo {
    WindowInfo {
        rect: MON,
        ..window()
    }
}

pub(crate) fn rules() -> GameRules {
    GameRules::default()
}

pub(crate) fn game(r: Reason) -> Verdict {
    Verdict::Game(r)
}

pub(crate) fn not(r: Rejection) -> Verdict {
    Verdict::NotGame(r)
}

#[test]
fn windowed_unknown_is_not_game_like() {
    assert_eq!(classify(&window(), &rules()), not(Rejection::NotGameLike));
}

#[test]
fn no_process() {
    let w = WindowInfo {
        pid: 0,
        ..fullscreen()
    };
    assert_eq!(classify(&w, &rules()), not(Rejection::NoProcess));
}

#[test]
fn own_process() {
    let r = GameRules {
        own_pids: vec![7, 100],
        ..rules()
    };
    assert_eq!(classify(&fullscreen(), &r), not(Rejection::OwnProcess));
    // Own process beats the always list.
    let r = GameRules {
        always: vec!["game.exe".into()],
        own_pids: vec![100],
        ..rules()
    };
    assert_eq!(classify(&fullscreen(), &r), not(Rejection::OwnProcess));
}

#[test]
fn never_list() {
    let r = GameRules {
        never: vec!["game.exe".into()],
        ..rules()
    };
    assert_eq!(classify(&fullscreen(), &r), not(Rejection::NeverList));
}

#[test]
fn never_beats_always() {
    let r = GameRules {
        always: vec!["game".into()],
        never: vec!["GAME.EXE".into()],
        ..rules()
    };
    assert_eq!(classify(&fullscreen(), &r), not(Rejection::NeverList));
}

#[test]
fn built_in_non_game() {
    let w = WindowInfo {
        exe: "chrome.exe".into(),
        exe_path: r"C:\Program Files\Google\Chrome\Application\chrome.exe".into(),
        ..fullscreen()
    };
    // Covering the monitor (a fullscreen video) does not make a browser a game.
    assert_eq!(classify(&w, &rules()), not(Rejection::BuiltInNonGame));
    // Nor a game-library folder (Steam's own helper lives next to games).
    let w = WindowInfo {
        exe: "steamwebhelper.exe".into(),
        exe_path: r"C:\Program Files (x86)\Steam\steamapps\common\x\steamwebhelper.exe".into(),
        ..window()
    };
    assert_eq!(classify(&w, &rules()), not(Rejection::BuiltInNonGame));
}

#[test]
fn always_beats_built_in_list() {
    // The user's explicit choice wins: an always-listed browser that is visible is a game,
    // windowed or fullscreen.
    let r = GameRules {
        always: vec!["msedge".into(), "Moonlight.exe".into()],
        ..rules()
    };
    for exe in ["msedge.exe", "moonlight.exe"] {
        for base in [window(), fullscreen()] {
            let w = WindowInfo {
                exe: exe.into(),
                ..base
            };
            assert_eq!(classify(&w, &r), game(Reason::AlwaysList), "{exe}");
        }
    }
    let browser = WindowInfo {
        exe: "msedge.exe".into(),
        ..fullscreen()
    };
    // The same exe also in `never`: not a game.
    let both = GameRules {
        never: vec!["msedge.exe".into()],
        ..r.clone()
    };
    assert_eq!(classify(&browser, &both), not(Rejection::NeverList));
    // Always-listed but minimised, cloaked, hidden or a tool window: still rejected.
    let cases = [
        (
            WindowInfo {
                minimized: true,
                ..browser.clone()
            },
            Rejection::Minimized,
        ),
        (
            WindowInfo {
                cloaked: true,
                ..browser.clone()
            },
            Rejection::Cloaked,
        ),
        (
            WindowInfo {
                visible: false,
                ..browser.clone()
            },
            Rejection::Hidden,
        ),
        (
            WindowInfo {
                tool_window: true,
                ..browser.clone()
            },
            Rejection::ToolWindow,
        ),
    ];
    for (w, why) in cases {
        assert_eq!(classify(&w, &r), not(why));
    }
    // Own processes beat it too.
    let own = GameRules {
        own_pids: vec![browser.pid],
        ..r
    };
    assert_eq!(classify(&browser, &own), not(Rejection::OwnProcess));
}

#[test]
fn hidden() {
    let w = WindowInfo {
        visible: false,
        ..fullscreen()
    };
    assert_eq!(classify(&w, &rules()), not(Rejection::Hidden));
}

#[test]
fn cloaked() {
    let w = WindowInfo {
        cloaked: true,
        ..fullscreen()
    };
    assert_eq!(classify(&w, &rules()), not(Rejection::Cloaked));
    // Cloaked beats the always list.
    let r = GameRules {
        always: vec!["game.exe".into()],
        ..rules()
    };
    assert_eq!(classify(&w, &r), not(Rejection::Cloaked));
}

#[test]
fn tool_window() {
    let w = WindowInfo {
        tool_window: true,
        ..fullscreen()
    };
    assert_eq!(classify(&w, &rules()), not(Rejection::ToolWindow));
}

#[test]
fn minimized() {
    let w = WindowInfo {
        minimized: true,
        exe_path: r"D:\SteamLibrary\steamapps\common\Game\game.exe".into(),
        ..fullscreen()
    };
    assert_eq!(classify(&w, &rules()), not(Rejection::Minimized));
    let r = GameRules {
        always: vec!["game.exe".into()],
        ..rules()
    };
    assert_eq!(classify(&w, &r), not(Rejection::Minimized));
}

#[test]
fn shell_class() {
    for class in SHELL_CLASSES {
        let w = WindowInfo {
            class: (*class).into(),
            ..fullscreen()
        };
        assert_eq!(
            classify(&w, &rules()),
            not(Rejection::ShellClass),
            "{class}"
        );
    }
    // Case-insensitive like Windows class names.
    let w = WindowInfo {
        class: "progman".into(),
        ..fullscreen()
    };
    assert_eq!(classify(&w, &rules()), not(Rejection::ShellClass));
    // The always list does not beat a shell class.
    let r = GameRules {
        always: vec!["game.exe".into()],
        ..rules()
    };
    let w = WindowInfo {
        class: "WorkerW".into(),
        ..window()
    };
    assert_eq!(classify(&w, &r), not(Rejection::ShellClass));
}

#[test]
fn rejection_order() {
    // Several rejections at once: the first in the documented order wins.
    let w = WindowInfo {
        visible: false,
        cloaked: true,
        tool_window: true,
        minimized: true,
        class: "Progman".into(),
        ..fullscreen()
    };
    assert_eq!(classify(&w, &rules()), not(Rejection::Hidden));
    let w = WindowInfo { visible: true, ..w };
    assert_eq!(classify(&w, &rules()), not(Rejection::Cloaked));
    let w = WindowInfo {
        cloaked: false,
        ..w
    };
    assert_eq!(classify(&w, &rules()), not(Rejection::ToolWindow));
    let w = WindowInfo {
        tool_window: false,
        ..w
    };
    assert_eq!(classify(&w, &rules()), not(Rejection::Minimized));
    let w = WindowInfo {
        minimized: false,
        ..w
    };
    assert_eq!(classify(&w, &rules()), not(Rejection::ShellClass));
}

#[test]
fn always_list() {
    let r = GameRules {
        always: vec!["game.exe".into()],
        ..rules()
    };
    // A small window, not in a library: only the list makes it a game.
    assert_eq!(classify(&window(), &r), game(Reason::AlwaysList));
    // The list beats covering the monitor and library paths as the reported reason.
    assert_eq!(classify(&fullscreen(), &r), game(Reason::AlwaysList));
    // Maximised too.
    let w = WindowInfo {
        maximized: true,
        ..window()
    };
    assert_eq!(classify(&w, &r), game(Reason::AlwaysList));
}

#[test]
fn list_names_with_and_without_exe() {
    let w = window();
    for entry in [
        "game.exe",
        "game",
        "GAME.EXE",
        "Game",
        " game.exe ",
        "game.Exe",
    ] {
        let r = GameRules {
            always: vec![entry.into()],
            ..rules()
        };
        assert_eq!(classify(&w, &r), game(Reason::AlwaysList), "{entry:?}");
        let r = GameRules {
            never: vec![entry.into()],
            ..rules()
        };
        assert_eq!(
            classify(&fullscreen(), &r),
            not(Rejection::NeverList),
            "{entry:?}"
        );
    }
    // An exe field without extension matches entries with one.
    let w = WindowInfo {
        exe: "game".into(),
        ..window()
    };
    let r = GameRules {
        always: vec!["game.exe".into()],
        ..rules()
    };
    assert_eq!(classify(&w, &r), game(Reason::AlwaysList));
    // Near misses do not match.
    for entry in ["gam", "game.ex", "games.exe", "", ".exe"] {
        let r = GameRules {
            always: vec![entry.into()],
            ..rules()
        };
        assert_eq!(
            classify(&window(), &r),
            not(Rejection::NotGameLike),
            "{entry:?}"
        );
    }
    // An unknown exe never matches a list.
    let w = WindowInfo {
        exe: String::new(),
        exe_path: String::new(),
        ..window()
    };
    let r = GameRules {
        always: vec!["".into(), ".exe".into()],
        ..rules()
    };
    assert_eq!(classify(&w, &r), not(Rejection::NotGameLike));
}

#[test]
fn borderless_exactly_covering() {
    assert_eq!(
        classify(&fullscreen(), &rules()),
        game(Reason::CoversMonitor)
    );
}

#[test]
fn one_pixel_tolerance() {
    let w = WindowInfo {
        rect: Rect {
            left: 1,
            top: 1,
            right: 3839,
            bottom: 2159,
        },
        ..window()
    };
    assert_eq!(classify(&w, &rules()), game(Reason::CoversMonitor));
    let w = WindowInfo {
        rect: Rect { left: 2, ..MON },
        ..window()
    };
    assert_eq!(classify(&w, &rules()), not(Rejection::NotGameLike));
    let w = WindowInfo {
        rect: Rect {
            bottom: 2158,
            ..MON
        },
        ..window()
    };
    assert_eq!(classify(&w, &rules()), not(Rejection::NotGameLike));
}

#[test]
fn overshoot_counts() {
    let w = WindowInfo {
        rect: Rect {
            left: -8,
            top: -8,
            right: 3848,
            bottom: 2168,
        },
        ..window()
    };
    assert_eq!(classify(&w, &rules()), game(Reason::CoversMonitor));
}

#[test]
fn second_monitor_coordinates() {
    let m2 = Rect {
        left: 3840,
        top: -200,
        right: 3840 + 2560,
        bottom: 1240,
    };
    let w = WindowInfo {
        rect: m2,
        monitor_rect: m2,
        ..window()
    };
    assert_eq!(classify(&w, &rules()), game(Reason::CoversMonitor));
    // Covering the primary monitor does not cover the second one.
    let w = WindowInfo {
        rect: MON,
        monitor_rect: m2,
        ..window()
    };
    assert_eq!(classify(&w, &rules()), not(Rejection::NotGameLike));
}

#[test]
fn maximised_work_area_is_not_a_game() {
    // A maximised window covers the work area (taskbar excluded) ...
    let w = WindowInfo {
        maximized: true,
        rect: Rect {
            bottom: 2088,
            ..MON
        },
        ..window()
    };
    assert_eq!(classify(&w, &rules()), not(Rejection::NotGameLike));
    // ... and even a maximised window that covers the monitor (auto-hidden taskbar) is not.
    let w = WindowInfo {
        maximized: true,
        rect: MON,
        ..window()
    };
    assert_eq!(classify(&w, &rules()), not(Rejection::NotGameLike));
}

#[test]
fn unknown_monitor_or_rect_does_not_cover() {
    let w = WindowInfo {
        monitor_rect: Rect::default(),
        rect: Rect::default(),
        ..window()
    };
    assert_eq!(classify(&w, &rules()), not(Rejection::NotGameLike));
}

#[test]
fn covering_beats_library_as_reason() {
    let w = WindowInfo {
        exe_path: r"C:\steamapps\common\g\game.exe".into(),
        ..fullscreen()
    };
    assert_eq!(classify(&w, &rules()), game(Reason::CoversMonitor));
}

#[test]
fn unknown_exe_path_but_covering() {
    // Protected or elevated process: no path, no exe.
    let w = WindowInfo {
        exe_path: String::new(),
        exe: String::new(),
        elevated: Some(true),
        ..fullscreen()
    };
    assert_eq!(classify(&w, &rules()), game(Reason::CoversMonitor));
    let w = WindowInfo {
        exe_path: String::new(),
        exe: String::new(),
        ..window()
    };
    assert_eq!(classify(&w, &rules()), not(Rejection::NotGameLike));
}
