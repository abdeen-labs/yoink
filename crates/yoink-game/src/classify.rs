// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The game classifier: a pure function from one window snapshot and the user's lists to a
//! verdict (architecture 11.5). No system calls and no allocation.

use std::fmt;

/// A rectangle in physical pixels (virtual-desktop coordinates).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    /// True when the rectangle has no area.
    pub fn is_empty(&self) -> bool {
        self.right <= self.left || self.bottom <= self.top
    }

    /// True when `self` covers `other` entirely, allowing `tol` pixels short on each edge. A
    /// rectangle larger than `other` (an overshooting borderless window) also covers it.
    pub fn covers(&self, other: &Rect, tol: i32) -> bool {
        !self.is_empty()
            && !other.is_empty()
            && self.left <= other.left + tol
            && self.top <= other.top + tol
            && self.right >= other.right - tol
            && self.bottom >= other.bottom - tol
    }
}

/// Everything the classifier needs to know about one top-level window, read at one moment.
///
/// `Debug` is written by hand so that the window title (private: document and chat names) never
/// reaches a log through `{:?}`; it prints the title's length only.
#[derive(Clone, Default, PartialEq)]
pub struct WindowInfo {
    pub hwnd: isize,
    pub pid: u32,
    /// Process creation FILETIME as u64; 0 when it could not be read.
    pub created: u64,
    /// Full path of the executable; empty when it could not be read.
    pub exe_path: String,
    /// File name only, lower-case, e.g. "cs2.exe"; empty when unknown.
    pub exe: String,
    pub class: String,
    pub title: String,
    pub visible: bool,
    pub cloaked: bool,
    pub tool_window: bool,
    pub minimized: bool,
    pub maximized: bool,
    pub rect: Rect,
    /// HMONITOR of the monitor the window is mostly on; 0 when unknown.
    pub monitor: isize,
    pub monitor_rect: Rect,
    /// From the process token: `Some(true)` when elevated, also when the process or its token
    /// could not be opened because access was denied (from a medium-integrity process that almost
    /// always means a higher-integrity one); `None` for other failures.
    pub elevated: Option<bool>,
}

impl fmt::Debug for WindowInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WindowInfo")
            .field("hwnd", &format_args!("{:#x}", self.hwnd))
            .field("pid", &self.pid)
            .field("created", &self.created)
            .field("exe", &self.exe)
            .field("class", &self.class)
            .field("title_chars", &self.title.chars().count())
            .field("visible", &self.visible)
            .field("cloaked", &self.cloaked)
            .field("tool_window", &self.tool_window)
            .field("minimized", &self.minimized)
            .field("maximized", &self.maximized)
            .field("rect", &self.rect)
            .field("monitor", &format_args!("{:#x}", self.monitor))
            .field("monitor_rect", &self.monitor_rect)
            .field("elevated", &self.elevated)
            .finish_non_exhaustive()
    }
}

/// The user's lists and the host's own processes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GameRules {
    /// Exe names always treated as games (case-insensitive, with or without `.exe`).
    pub always: Vec<String>,
    /// Exe names never treated as games; beats `always`.
    pub never: Vec<String>,
    /// Pids of the host (daemon, UI). Their windows, and windows of their descendants, are
    /// never games.
    pub own_pids: Vec<u32>,
}

/// Why a window is a game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    AlwaysList,
    CoversMonitor,
    GameLibraryPath,
}

/// Why a window is not a game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rejection {
    NoProcess,
    OwnProcess,
    NeverList,
    BuiltInNonGame,
    Hidden,
    Cloaked,
    ToolWindow,
    Minimized,
    ShellClass,
    NotGameLike,
}

/// The classifier's answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Game(Reason),
    NotGame(Rejection),
}

/// Window classes of the shell (desktop, taskbars, Start, task view, Alt+Tab staging).
pub const SHELL_CLASSES: &[&str] = &[
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "Windows.UI.Core.CoreWindow",
    "XamlExplorerHostIslandWindow",
    "MultitaskingViewFrame",
    "ForegroundStaging",
];

/// Path fragments of game-library folders. Matched case-insensitively anywhere in the full exe
/// path, with `\` and `/` equivalent.
pub const GAME_LIBRARY_FOLDERS: &[&str] = &[
    r"\steamapps\common\",
    r"\Epic Games\",
    r"\Riot Games\",
    r"\GOG Galaxy\Games\",
    r"\XboxGames\",
    r"\Ubisoft Game Launchers\",
    r"\Battle.net\",
    r"\EA Games\",
    r"\GOG Games\",
    r"\Rockstar Games\",
    r"\Amazon Games\Library\",
    r"\Roblox\Versions\",
    // A folder named exactly "Games" anywhere: where people who pick their own location
    // usually install.
    r"\Games\",
];

/// Programs that are not games even when they cover a monitor or live in a game-library
/// folder, unless the user lists them in `games.always`: lower-case exe file names with `.exe`,
/// sorted (byte order), no duplicates.
///
/// Groups: browsers; game launchers and stores; chat and voice; the shell and system tools;
/// media players; recorders, overlays and streaming; office programs and editors that go
/// fullscreen.
pub const BUILT_IN_NON_GAMES: &[&str] = &[
    "amazon games ui.exe",
    "amazon games.exe",
    "applicationframehost.exe", // UWP frame whose app could not be resolved
    "arc.exe",
    "battle.net launcher.exe",
    "battle.net.exe",
    "brave.exe",
    "chrome.exe",
    "cmd.exe",
    "code - insiders.exe",
    "code.exe",
    "conhost.exe",
    "cursor.exe",
    "devenv.exe",
    "discord.exe",
    "discordcanary.exe",
    "discordptb.exe",
    "eadesktop.exe",
    "ealauncher.exe",
    "element.exe",
    "epicgameslauncher.exe",
    "excel.exe",
    "explorer.exe",
    "firefox.exe",
    "galaxyclient.exe",
    "gamebar.exe",
    "gamebarftserver.exe",
    "goggalaxy.exe",
    "guilded.exe",
    "heroic.exe",
    "iexplore.exe",
    "itch.exe",
    "launcher.exe", // Rockstar's, and any exe called just "launcher"
    "lockapp.exe",
    "mediaplayer.exe",
    "moonlight.exe",
    "mpc-be.exe",
    "mpc-be64.exe",
    "mpc-hc.exe",
    "mpc-hc64.exe",
    "mpv.exe",
    "ms-teams.exe",
    "msedge.exe",
    "msedgewebview2.exe",
    "mstsc.exe",
    "nvidia app.exe",
    "nvidia overlay.exe",
    "obs32.exe",
    "obs64.exe",
    "onenote.exe",
    "opera.exe",
    "opera_gx.exe",
    "origin.exe",
    "outlook.exe",
    "parsec.exe",
    "parsecd.exe",
    "playnite.desktopapp.exe",
    "playnite.fullscreenapp.exe",
    "potplayer.exe",
    "potplayer64.exe",
    "powerpnt.exe",
    "powershell.exe",
    "powershell_ise.exe",
    "pwsh.exe",
    "rainway.exe",
    "rider64.exe",
    "riotclientservices.exe",
    "riotclientux.exe",
    "riotclientuxrender.exe",
    "searchapp.exe",
    "searchhost.exe",
    "shadowplay.exe",
    "shellexperiencehost.exe",
    "signal.exe",
    "slack.exe",
    "snippingtool.exe",
    "spotify.exe",
    "startmenuexperiencehost.exe",
    "steam.exe",
    "steamwebhelper.exe",
    "streamlabs obs.exe",
    "sunshine.exe",
    "systemsettings.exe",
    "taskmgr.exe",
    "teams.exe",
    "teamspeak.exe",
    "telegram.exe",
    "textinputhost.exe",
    "thunderbird.exe",
    "ts3client_win64.exe",
    "ubisoftconnect.exe",
    "upc.exe",
    "vivaldi.exe",
    "vlc.exe",
    "whatsapp.exe",
    "windowsterminal.exe",
    "winword.exe",
    "wmplayer.exe",
    "xboxpcapp.exe",
    "xsplit.core.exe",
    "yoink.exe",
    "yoinkd.exe",
    "zen.exe",
    "zoom.exe",
];

/// Tolerance in pixels per edge for "covers its monitor".
const COVER_TOLERANCE: i32 = 1;

/// Classifies one window. Pure: no system calls, no allocation.
///
/// Order: no process, own process, `never`, hidden, cloaked, tool window, minimised, shell
/// class, then `always` (the user's explicit choice beats the built-in list), the built-in
/// non-games, covers its monitor (not maximised), game library path, else not game-like.
pub fn classify(w: &WindowInfo, rules: &GameRules) -> Verdict {
    use Rejection::*;
    if w.pid == 0 {
        return Verdict::NotGame(NoProcess);
    }
    if rules.own_pids.contains(&w.pid) {
        return Verdict::NotGame(OwnProcess);
    }
    if in_list(&rules.never, &w.exe) {
        return Verdict::NotGame(NeverList);
    }
    if !w.visible {
        return Verdict::NotGame(Hidden);
    }
    if w.cloaked {
        return Verdict::NotGame(Cloaked);
    }
    if w.tool_window {
        return Verdict::NotGame(ToolWindow);
    }
    if w.minimized {
        return Verdict::NotGame(Minimized);
    }
    if SHELL_CLASSES
        .iter()
        .any(|c| c.eq_ignore_ascii_case(&w.class))
    {
        return Verdict::NotGame(ShellClass);
    }
    if in_list(&rules.always, &w.exe) {
        return Verdict::Game(Reason::AlwaysList);
    }
    if is_built_in_non_game(&w.exe) {
        return Verdict::NotGame(BuiltInNonGame);
    }
    if !w.maximized && w.rect.covers(&w.monitor_rect, COVER_TOLERANCE) {
        return Verdict::Game(Reason::CoversMonitor);
    }
    if is_game_library_path(&w.exe_path) {
        return Verdict::Game(Reason::GameLibraryPath);
    }
    Verdict::NotGame(NotGameLike)
}

/// True when `exe` (a file name) is in [`BUILT_IN_NON_GAMES`]; case-insensitive, with or without
/// `.exe`.
pub fn is_built_in_non_game(exe: &str) -> bool {
    let exe = exe.trim();
    if exe.is_empty() {
        return false;
    }
    let has_ext = strip_exe(exe).len() != exe.len();
    BUILT_IN_NON_GAMES
        .binary_search_by(|entry| {
            let key = fold(exe).chain(fold(if has_ext { "" } else { ".exe" }));
            entry.chars().cmp(key)
        })
        .is_ok()
}

/// True when the full exe path lies in one of [`GAME_LIBRARY_FOLDERS`].
pub fn is_game_library_path(path: &str) -> bool {
    let hay = path.as_bytes();
    GAME_LIBRARY_FOLDERS.iter().any(|needle| {
        let n = needle.as_bytes();
        hay.len() >= n.len()
            && hay.windows(n.len()).any(|win| {
                win.iter().zip(n).all(|(&a, &b)| {
                    let a = if a == b'/' { b'\\' } else { a };
                    a.eq_ignore_ascii_case(&b)
                })
            })
    })
}

/// True when `exe` matches an entry of a user list (trimmed, case-insensitive, `.exe` optional
/// on either side). An empty `exe` matches nothing.
pub fn in_list(list: &[String], exe: &str) -> bool {
    let exe = strip_exe(exe.trim());
    !exe.is_empty()
        && list.iter().any(|e| {
            let e = strip_exe(e.trim());
            !e.is_empty() && fold(e).eq(fold(exe))
        })
}

/// `s` without a trailing `.exe` (any case).
pub(crate) fn strip_exe(s: &str) -> &str {
    let n = s.len();
    if n >= 4 && s.is_char_boundary(n - 4) && s[n - 4..].eq_ignore_ascii_case(".exe") {
        &s[..n - 4]
    } else {
        s
    }
}

/// Lower-cased characters of `s`, without allocating.
fn fold(s: &str) -> impl Iterator<Item = char> + '_ {
    s.chars().flat_map(char::to_lowercase)
}
