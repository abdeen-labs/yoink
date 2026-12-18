// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Backend commands of the settings page (architecture 14.3). None of them talks to the
//! recorder: the page reads and writes settings through `daemon_request`. These are the
//! recorder's own formulas and rules run in the window process (the buffer estimate, the hotkey
//! check), the system dialogs, FFmpeg detection again, and opening the logs folder and the
//! licence file.
//!
//! The pure parts live here; `commands.rs` wires them to Tauri and the shell.

pub mod commands;
pub(crate) mod dialog;

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use serde::Serialize;
use yoink_proto::Settings;
use yoink_proto::hotkey::{Hotkey, HotkeyError};

use crate::daemon::IpcErrorDto;
use crate::library::err;

/// Error code of a combination the recorder would not accept.
pub const INVALID_HOTKEY: &str = "invalid_hotkey";

/// Result of `settings_estimate(settings)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Estimate {
    /// Memory of a full replay buffer at the target bitrate.
    pub typical_bytes: u64,
    /// The buffer's hard limit.
    pub limit_bytes: u64,
}

/// The recorder's buffer figures for `settings`, sanitised first exactly as the recorder does
/// before it uses them.
pub fn estimate(settings: Settings) -> Estimate {
    let s = settings.sanitized();
    Estimate {
        typical_bytes: s.buffer_typical_bytes(),
        limit_bytes: s.buffer_limit_bytes(),
    }
}

/// Result of `hotkey_check(text)`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct HotkeyChecked {
    /// Canonical text, such as `Ctrl+Shift+F9`.
    pub canonical: String,
    /// Keycap labels in order, such as `["Ctrl", "Shift", "F9"]`.
    pub parts: Vec<String>,
}

/// The sentence the hotkey field shows for a combination the recorder refuses (ui-spec 8.1).
pub fn hotkey_sentence(e: &HotkeyError) -> &'static str {
    match e {
        HotkeyError::NeedsModifier(_) => "Add Ctrl, Alt or Win to this key",
        HotkeyError::NoKey => "Press a key besides Ctrl, Alt, Shift and Win",
        HotkeyError::Empty
        | HotkeyError::EmptyPart
        | HotkeyError::UnknownKey(_)
        | HotkeyError::TooManyKeys(..)
        | HotkeyError::Escape
        | HotkeyError::UnsupportedVk(_) => "This key cannot be used",
    }
}

/// Parses a captured combination with the recorder's rules. The page sends modifiers plus a
/// `KeyboardEvent.code` name (`Alt+KeyC`).
pub fn check_hotkey(text: &str) -> Result<HotkeyChecked, IpcErrorDto> {
    match Hotkey::parse(text) {
        Ok(hk) => Ok(HotkeyChecked {
            canonical: hk.to_string(),
            parts: hk.parts().into_iter().map(str::to_owned).collect(),
        }),
        Err(e) => Err(err(INVALID_HOTKEY, hotkey_sentence(&e))),
    }
}

/// Licence files the package puts next to `yoink.exe`, in order of preference.
pub const NOTICES_TXT: &str = "THIRD_PARTY_LICENSES.txt";
pub const NOTICES_PLAIN: &str = "THIRD_PARTY_NOTICES";

/// How a licence file is opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpenAction {
    /// With the default program for its type (the `.txt` file).
    Shell(PathBuf),
    /// `notepad.exe <path>`: a file without an extension would bring up "Open with".
    Notepad(PathBuf),
}

/// The licence file in `dir` and how to open it, or `None` (a development build).
pub fn find_notices(dir: &Path) -> Option<OpenAction> {
    let txt = dir.join(NOTICES_TXT);
    if txt.is_file() {
        return Some(OpenAction::Shell(txt));
    }
    let plain = dir.join(NOTICES_PLAIN);
    if plain.is_file() {
        return Some(OpenAction::Notepad(plain));
    }
    None
}

/// The folder of the running program.
pub fn program_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
}

/// Result of `settings_info()`: what the page needs besides the settings themselves.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SettingsInfo {
    /// The clips folder used when `general.clips_dir` is not set.
    pub default_clips_dir: String,
    /// The folder of the window's and recorder's logs.
    pub logs_dir: String,
    /// A licence file is next to the program (`Third-party notices` is enabled).
    pub notices: bool,
}
