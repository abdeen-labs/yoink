// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The daemon's visible surface: the tray icon (the mark) and its menu, the "Yoinked!" toast, the
//! save sound, and the low-level keyboard hook used by `replay.hotkey_mode = "hook"`.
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

/// Colours of ui-spec section 2.1, as `0xRRGGBB`.
pub(crate) mod colors {
    /// `--bg-1`: toast background.
    pub const BG_1: u32 = 0x1C1929;
    /// `--line-2`: toast border.
    pub const LINE_2: u32 = 0x3F3960;
    /// `--fg-0`: primary text.
    pub const FG_0: u32 = 0xF7F3FF;
    /// `--fg-1`: secondary text.
    pub const FG_1: u32 = 0xBDB6D6;
    /// `--fg-2`: the paused / error mark.
    pub const FG_2: u32 = 0x8E87AB;
    /// `--accent`: the mark.
    pub const ACCENT: u32 = 0xFFD23F;
    /// `--err`: the error dot, the failed toast's mark.
    pub const ERR: u32 = 0xFF6B7A;
}

/// `s` as NUL-terminated UTF-16.
pub(crate) fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
