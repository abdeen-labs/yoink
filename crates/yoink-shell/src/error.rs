// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Error type of `yoink-shell`.

/// Errors returned by `yoink-shell`.
#[derive(Debug, thiserror::Error)]
pub enum ShellError {
    /// A Windows API call failed. `context` names the call.
    #[error("{context} failed: {source}")]
    Windows {
        /// What was being attempted, usually the API name.
        context: &'static str,
        /// The underlying Windows error.
        #[source]
        source: windows::core::Error,
    },
    /// A Windows call that reports failure without an error code (for example
    /// `Shell_NotifyIconW`, which returns only `FALSE`).
    #[error("{0} failed")]
    Failed(&'static str),
    /// Something did not answer in time (for example the hook thread reporting its install).
    #[error("{0} did not answer in time")]
    Timeout(&'static str),
    /// [`crate::HookHotkey::install`] was called while a hook is already installed.
    #[error("a keyboard hook is already installed in this process")]
    HookAlreadyInstalled,
}

/// Attaches a static context string to a `windows::core::Result`.
pub(crate) trait ResultExt<T> {
    fn ctx(self, context: &'static str) -> Result<T, ShellError>;
}

impl<T> ResultExt<T> for windows::core::Result<T> {
    #[inline]
    fn ctx(self, context: &'static str) -> Result<T, ShellError> {
        self.map_err(|source| ShellError::Windows { context, source })
    }
}
