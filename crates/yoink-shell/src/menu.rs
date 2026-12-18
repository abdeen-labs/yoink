// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The tray context menu (ui-spec 9): a pure model and a standard Win32 popup menu built from it.

use std::sync::Once;
use std::sync::atomic::{AtomicU32, Ordering};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, MENU_ITEM_FLAGS, MF_CHECKED, MF_DISABLED, MF_GRAYED,
    MF_SEPARATOR, MF_STRING, PostMessageW, SetForegroundWindow, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    TrackPopupMenuEx, WM_NULL,
};

use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::{PCSTR, PCWSTR, w};

use crate::to_wide;

/// What the menu shows; filled in by the daemon from its status.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MenuModel {
    /// Accelerator text for "Save replay", e.g. `Alt+F8`; empty = none.
    pub hotkey_label: String,
    /// "Save replay" is enabled.
    pub can_save: bool,
    /// The check mark on "Buffering".
    pub buffering: bool,
    /// Disabled status line under "Buffering", e.g. `Counter-Strike 2 · 1080p60 · 30 s`;
    /// empty = omitted.
    pub status_line: String,
}

/// A command chosen from the menu. `Settings` means: launch `yoink.exe --settings`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuCommand {
    /// Save replay.
    SaveReplay,
    /// Open Yoink (the app window).
    OpenApp,
    /// Open the clips folder.
    OpenClipsFolder,
    /// Toggle buffering.
    ToggleBuffering,
    /// Settings… (`yoink.exe --settings`).
    Settings,
    /// Quit Yoink.
    Quit,
}

impl MenuCommand {
    const ALL: [MenuCommand; 6] = [
        MenuCommand::SaveReplay,
        MenuCommand::OpenApp,
        MenuCommand::OpenClipsFolder,
        MenuCommand::ToggleBuffering,
        MenuCommand::Settings,
        MenuCommand::Quit,
    ];

    /// Menu item id (never 0, which `TrackPopupMenuEx` returns for "nothing chosen").
    fn id(self) -> usize {
        Self::ALL.iter().position(|&c| c == self).unwrap_or(0) + 1
    }

    fn from_id(id: usize) -> Option<MenuCommand> {
        id.checked_sub(1).and_then(|i| Self::ALL.get(i).copied())
    }
}

/// Id of the disabled status line (never returned).
const STATUS_ID: usize = 100;

/// One entry of the menu as it will be shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuItem {
    /// A separator line.
    Separator,
    /// A command. `text` may contain a tab followed by the accelerator text.
    Command {
        /// The command.
        command: MenuCommand,
        /// The label.
        text: String,
        /// Enabled.
        enabled: bool,
        /// Shows a check mark.
        checked: bool,
    },
    /// A disabled informational line.
    Status(String),
}

/// The menu entries for `model`, in order. Pure.
pub fn menu_items(model: &MenuModel) -> Vec<MenuItem> {
    let cmd = |command, text: String, enabled, checked| MenuItem::Command {
        command,
        text,
        enabled,
        checked,
    };
    let save = if model.hotkey_label.is_empty() {
        "Save replay".to_owned()
    } else {
        format!("Save replay\t{}", model.hotkey_label)
    };
    let mut v = vec![
        cmd(MenuCommand::SaveReplay, save, model.can_save, false),
        MenuItem::Separator,
        cmd(MenuCommand::OpenApp, "Open Yoink".into(), true, false),
        cmd(
            MenuCommand::OpenClipsFolder,
            "Open clips folder".into(),
            true,
            false,
        ),
        MenuItem::Separator,
        cmd(
            MenuCommand::ToggleBuffering,
            "Buffering".into(),
            true,
            model.buffering,
        ),
    ];
    if !model.status_line.is_empty() {
        v.push(MenuItem::Status(model.status_line.clone()));
    }
    v.push(MenuItem::Separator);
    v.push(cmd(MenuCommand::Settings, "Settings…".into(), true, false));
    v.push(cmd(MenuCommand::Quit, "Quit Yoink".into(), true, false));
    v
}

/// `&` would be taken as a mnemonic marker; double it so names like "Ratchet & Clank" show as is.
fn escape_amp(s: &str) -> String {
    s.replace('&', "&&")
}

/// Shows the menu at screen point (x, y) and returns what was chosen. Blocks in the menu's modal
/// loop until it closes (the host's message loop keeps running inside it). Must be called on the
/// thread that owns `hwnd`, in response to the user's right click on the icon.
pub fn show_menu(hwnd: isize, x: i32, y: i32, model: &MenuModel) -> Option<MenuCommand> {
    let hwnd = HWND(hwnd as *mut _);
    // SAFETY: plain call; the menu is destroyed below.
    let menu = match unsafe { CreatePopupMenu() } {
        Ok(m) => m,
        Err(e) => {
            log::warn!("CreatePopupMenu failed: {e}");
            return None;
        }
    };
    for item in menu_items(model) {
        let (flags, id, text) = match item {
            MenuItem::Separator => (MF_SEPARATOR, 0, None),
            MenuItem::Command {
                command,
                text,
                enabled,
                checked,
            } => {
                let mut f = MF_STRING;
                if !enabled {
                    f |= MF_GRAYED;
                }
                if checked {
                    f |= MF_CHECKED;
                }
                (f, command.id(), Some(text))
            }
            MenuItem::Status(text) => (MF_STRING | MF_GRAYED | MF_DISABLED, STATUS_ID, Some(text)),
        };
        let wide = text.map(|t| to_wide(&escape_amp(&t)));
        let ptr = wide.as_ref().map_or(PCWSTR::null(), |w| PCWSTR(w.as_ptr()));
        // SAFETY: `menu` is valid; `ptr` is null (separator) or a NUL-terminated string that
        // outlives the call (AppendMenuW copies it).
        if let Err(e) = unsafe { AppendMenuW(menu, MENU_ITEM_FLAGS(flags.0), id, ptr) } {
            log::warn!("AppendMenuW failed: {e}");
        }
    }
    // The documented dance for notification-area menus: the owner must be foreground for the
    // menu to close when the user clicks elsewhere, and WM_NULL afterwards makes the next click
    // work. Only ever done after the user right-clicked the icon.
    // SAFETY: plain calls on the owner window of this thread; `menu` is valid.
    let chosen = unsafe {
        let _ = SetForegroundWindow(hwnd);
        let r = TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, x, y, hwnd, None);
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        r.0
    };
    MenuCommand::from_id(chosen.max(0) as usize)
}

/// `SetPreferredAppMode` (uxtheme ordinal 135) argument: follow the system light/dark setting.
const APP_MODE_ALLOW_DARK: i32 = 1;

/// How many times [`enable_dark_menus`] did its work (at most once). For tests.
static DARK_MENUS_APPLIED: AtomicU32 = AtomicU32::new(0);

/// Lets this process's popup menus follow the system dark mode. Call once per process before the
/// first menu; later calls do nothing.
///
/// Uses two `uxtheme.dll` exports that are only available by ordinal and are undocumented:
/// 135 `SetPreferredAppMode` (called with 1, AllowDark, which follows the system setting) and
/// 136 `FlushMenuThemes`. They have been unchanged since Windows 10 1903, and Windows Terminal and
/// PowerToys use them the same way. `uxtheme.dll` is loaded from System32 only. A missing export
/// is skipped without error; it only means the menu stays light.
pub fn enable_dark_menus() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        DARK_MENUS_APPLIED.fetch_add(1, Ordering::Relaxed);
        // SAFETY: loads a system DLL by name from System32 only; it is never freed (uxtheme is
        // loaded in every GUI process anyway), so the resolved function pointers stay valid.
        let module = match unsafe {
            LoadLibraryExW(w!("uxtheme.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
        } {
            Ok(m) => m,
            Err(e) => {
                log::info!("dark menus: uxtheme.dll not loaded ({e}); menus stay light");
                return;
            }
        };
        // SAFETY: a by-ordinal lookup passes the ordinal in the low word of the name pointer.
        let set_mode = unsafe { GetProcAddress(module, PCSTR(135usize as *const u8)) };
        // SAFETY: as above.
        let flush = unsafe { GetProcAddress(module, PCSTR(136usize as *const u8)) };
        let (Some(set_mode), Some(flush)) = (set_mode, flush) else {
            log::info!("dark menus: uxtheme ordinals 135/136 missing; menus stay light");
            return;
        };
        // SAFETY: ordinal 135 is `PreferredAppMode SetPreferredAppMode(PreferredAppMode)` and
        // ordinal 136 is `void FlushMenuThemes(void)`, both stdcall/system ABI; the transmutes
        // only give the pointers those signatures.
        unsafe {
            let set_mode: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(set_mode);
            let flush: unsafe extern "system" fn() = std::mem::transmute(flush);
            set_mode(APP_MODE_ALLOW_DARK);
            flush();
        }
    });
}

/// Number of times [`enable_dark_menus`] did its work. For tests.
#[doc(hidden)]
pub fn dark_menus_applied() -> u32 {
    DARK_MENUS_APPLIED.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(items: &[MenuItem]) -> Vec<String> {
        items
            .iter()
            .map(|i| match i {
                MenuItem::Separator => "-".to_owned(),
                MenuItem::Command { text, .. } => text.clone(),
                MenuItem::Status(s) => format!("({s})"),
            })
            .collect()
    }

    fn find(items: &[MenuItem], c: MenuCommand) -> (bool, bool) {
        items
            .iter()
            .find_map(|i| match i {
                MenuItem::Command {
                    command,
                    enabled,
                    checked,
                    ..
                } if *command == c => Some((*enabled, *checked)),
                _ => None,
            })
            .unwrap()
    }

    #[test]
    fn full_menu() {
        let m = MenuModel {
            hotkey_label: "Alt+F8".into(),
            can_save: true,
            buffering: true,
            status_line: "Counter-Strike 2 · 1080p60 · 30 s".into(),
        };
        let items = menu_items(&m);
        assert_eq!(
            texts(&items),
            [
                "Save replay\tAlt+F8",
                "-",
                "Open Yoink",
                "Open clips folder",
                "-",
                "Buffering",
                "(Counter-Strike 2 · 1080p60 · 30 s)",
                "-",
                "Settings…",
                "Quit Yoink",
            ]
        );
        let order: Vec<MenuCommand> = items
            .iter()
            .filter_map(|i| match i {
                MenuItem::Command { command, .. } => Some(*command),
                _ => None,
            })
            .collect();
        assert_eq!(order, MenuCommand::ALL);
        for c in MenuCommand::ALL {
            assert_eq!(find(&items, c), (true, c == MenuCommand::ToggleBuffering));
        }
    }

    #[test]
    fn disabled_save_unchecked_no_label_no_status() {
        let m = MenuModel {
            hotkey_label: String::new(),
            can_save: false,
            buffering: false,
            status_line: String::new(),
        };
        let items = menu_items(&m);
        assert_eq!(
            texts(&items),
            [
                "Save replay",
                "-",
                "Open Yoink",
                "Open clips folder",
                "-",
                "Buffering",
                "-",
                "Settings…",
                "Quit Yoink",
            ]
        );
        for c in MenuCommand::ALL {
            assert_eq!(find(&items, c), (c != MenuCommand::SaveReplay, false));
        }
    }

    #[test]
    fn ids_round_trip() {
        for c in MenuCommand::ALL {
            assert_ne!(c.id(), 0);
            assert_ne!(c.id(), STATUS_ID);
            assert_eq!(MenuCommand::from_id(c.id()), Some(c));
        }
        assert_eq!(MenuCommand::from_id(0), None);
        assert_eq!(MenuCommand::from_id(STATUS_ID), None);
        assert_eq!(escape_amp("A & B"), "A && B");
    }
}
