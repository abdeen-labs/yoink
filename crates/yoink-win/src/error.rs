// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Error type of `yoink-win`: a Windows error with the name of the call that failed.

/// Errors returned by `yoink-win`.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A Windows API call failed. `context` names the call (for example `"CreateDXGIFactory1"`).
    #[error("{context} failed: {source}")]
    Windows {
        /// What was being attempted, usually the API name.
        context: &'static str,
        /// The underlying Windows error (HRESULT and message).
        #[source]
        source: windows::core::Error,
    },
    /// A failure that has no Windows error code.
    #[error("{0}")]
    Message(String),
}

/// Result type of `yoink-win`.
pub type Result<T> = std::result::Result<T, Error>;

/// Attaches a static context string to a `windows::core::Result`, so call sites can write
/// `.ctx("CreateDXGIFactory1")?`.
pub trait ResultExt<T> {
    /// Converts the error into [`Error::Windows`] with `context`.
    fn ctx(self, context: &'static str) -> Result<T>;
}

impl<T> ResultExt<T> for windows::core::Result<T> {
    #[inline]
    fn ctx(self, context: &'static str) -> Result<T> {
        self.map_err(|source| Error::Windows { context, source })
    }
}

impl Error {
    /// The HRESULT of a Windows error, `None` for [`Error::Message`].
    pub fn hresult(&self) -> Option<windows::core::HRESULT> {
        match self {
            Error::Windows { source, .. } => Some(source.code()),
            Error::Message(_) => None,
        }
    }
}
