// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Which window is "the game" (architecture 11.5, D-34).
//!
//! - [`classify`]: a pure classifier from a window snapshot ([`WindowInfo`]) and the user's
//!   lists ([`GameRules`]) to a [`Verdict`].
//! - [`Tracker`]: the current-game state machine (settle time, alt-tab, exit, PID rebinding,
//!   monitor changes), fed with snapshots and a monotonic clock; system access goes through
//!   [`ProcessProbe`].
//! - System side: [`foreground_window`] / [`window_info`] read snapshots, [`SystemProbe`] is the
//!   real probe, [`ForegroundHook`] posts a message on foreground changes.
//!
//! Privacy: window titles are private. This crate never logs a title; [`WindowInfo`]'s `Debug`
//! prints only its length. The only title that may surface is an accepted game's display name.

mod classify;
mod error;
mod hook;
mod name;
mod probe;
mod tracker;
mod window;

#[cfg(test)]
mod alloc_count;
#[cfg(test)]
mod classify_tests;
#[cfg(test)]
mod list_tests;
#[cfg(test)]
mod tracker_tests;

pub use classify::{
    BUILT_IN_NON_GAMES, GAME_LIBRARY_FOLDERS, GameRules, Reason, Rect, Rejection, SHELL_CLASSES,
    Verdict, WindowInfo, classify, in_list, is_built_in_non_game, is_game_library_path,
};
pub use error::GameError;
pub use hook::ForegroundHook;
pub use name::{
    GENERIC_DESCRIPTIONS, MAX_NAME_CHARS, UNKNOWN_GAME_NAME, display_name, is_generic_description,
};
pub use probe::{SystemProbe, file_description};
pub use tracker::{Game, GameEvent, ProcessProbe, Tracker};
pub use window::{current_process_elevated, foreground_window, window_info};
