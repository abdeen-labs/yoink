// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Error type of `yoink-game`.

/// Errors returned by `yoink-game`.
#[derive(Debug, thiserror::Error)]
pub enum GameError {
    /// `SetWinEventHook` returned no hook for `event` (it sets no error code).
    #[error("SetWinEventHook for event {event:#x} failed")]
    Hook {
        /// The WinEvent constant, e.g. `EVENT_SYSTEM_FOREGROUND`.
        event: u32,
    },
}
