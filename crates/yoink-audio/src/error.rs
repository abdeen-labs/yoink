// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Error type of `yoink-audio`.

/// Errors returned by `yoink-audio`.
#[derive(Debug, thiserror::Error)]
pub enum AudioError {
    /// A Windows API call failed. `context` names the call.
    #[error("{context} failed: {source}")]
    Windows {
        /// What was being attempted, usually the API name.
        context: &'static str,
        /// The underlying Windows error.
        #[source]
        source: windows::core::Error,
    },
    /// An error from `yoink-win` (COM initialization, process table, timer).
    #[error(transparent)]
    Win(#[from] yoink_win::Error),
    /// Process-loopback activation did not complete within 5 seconds.
    #[error("audio interface activation timed out")]
    ActivationTimeout,
    /// A thread could not be started.
    #[error("could not start the {0} thread: {1}")]
    Thread(&'static str, #[source] std::io::Error),
}

impl AudioError {
    /// The HRESULT of a Windows error, if there is one.
    pub fn hresult(&self) -> Option<windows::core::HRESULT> {
        match self {
            AudioError::Windows { source, .. } => Some(source.code()),
            AudioError::Win(e) => e.hresult(),
            _ => None,
        }
    }
}

/// Attaches a static context to a `windows::core::Result`.
pub(crate) trait Ctx<T> {
    fn ctx(self, context: &'static str) -> Result<T, AudioError>;
}

impl<T> Ctx<T> for windows::core::Result<T> {
    #[inline]
    fn ctx(self, context: &'static str) -> Result<T, AudioError> {
        self.map_err(|source| AudioError::Windows { context, source })
    }
}
