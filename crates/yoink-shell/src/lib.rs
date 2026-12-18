// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The daemon's visible surface: the tray icon and its menu, the "Clip saved" toast, the save
//! sound, and the low-level keyboard hook used by `replay.hotkey_mode = "hook"`.
//!
//! Everything here runs on the daemon's main thread (a Win32 message loop) and costs nothing
//! while idle: no threads, no polling, no timers except the toast's one-shot. The host process is
//! expected to be per-monitor-v2 DPI aware; the toast and the icon-size query additionally switch
//! the calling thread to per-monitor-v2 for the duration of their calls, so they are correct
//! either way.

mod dpi;
mod error;
mod hook;
mod hook_thread;
mod icon;
mod menu;
mod paint;
mod sound;
mod toast;
mod tray;

pub use error::ShellError;
pub use hook::{HookHotkey, HookState, Mods, hook_decide};
pub use hook_thread::HookThread;
pub use icon::{TrayState, render_icon};
pub use menu::{
    MenuCommand, MenuItem, MenuModel, dark_menus_applied, enable_dark_menus, menu_items, show_menu,
};
pub use paint::paint_toast;
pub use sound::{play_save_sound, save_sound_wav};
pub use toast::{Toast, ToastContent, ToastOutcome, toast_rect};
pub use tray::{TrayEvent, TrayIcon, taskbar_created_message, tooltip_text};

/// Colours of ui-spec section 2, as `0xRRGGBB`.
pub(crate) mod colors {
    /// `--bg-1`: toast background.
    pub const BG_1: u32 = 0x131518;
    /// `--line-2`: toast border.
    pub const LINE_2: u32 = 0x363C45;
    /// `--fg-0`: primary text.
    pub const FG_0: u32 = 0xE9EBEE;
    /// `--fg-1`: secondary text.
    pub const FG_1: u32 = 0xA4ABB5;
    /// `--fg-2`: the paused / error ring.
    pub const FG_2: u32 = 0x7C838E;
    /// `--accent`.
    pub const ACCENT: u32 = 0xFF5B33;
    /// `--err`.
    pub const ERR: u32 = 0xF0554E;
}

/// `s` as NUL-terminated UTF-16.
pub(crate) fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
