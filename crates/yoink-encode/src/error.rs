// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Error type of `yoink-encode`.

use windows::Win32::Graphics::Dxgi::{
    DXGI_ERROR_DEVICE_HUNG, DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET,
    DXGI_ERROR_DRIVER_INTERNAL_ERROR,
};
use windows::core::HRESULT;

/// One hardware encoder that could not be opened, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CandidateFailure {
    /// Friendly name of the MFT.
    pub name: String,
    /// What failed.
    pub reason: String,
}

impl std::fmt::Display for CandidateFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.name, self.reason)
    }
}

/// Errors returned by `yoink-encode`.
#[derive(Debug, thiserror::Error)]
pub enum EncodeError {
    /// No hardware H.264 encoder could be opened. `failures` holds one entry per candidate that
    /// was tried (empty when none was enumerated at all).
    #[error("no hardware H.264 encoder could be opened{}", fmt_failures(.failures))]
    NoEncoder {
        /// Per-candidate failure reasons, in the order they were tried.
        failures: Vec<CandidateFailure>,
    },
    /// The video encoder asked for no input for 2 s while frames were being offered.
    #[error("the video encoder stalled: no input requested for {ms} ms")]
    Stalled {
        /// Time since the last input request, in milliseconds.
        ms: u64,
    },
    /// The GPU was removed, reset or hung (a `DXGI_ERROR_DEVICE_*` HRESULT).
    #[error("GPU device lost during {context}: {source}")]
    DeviceLost {
        /// The call that reported it.
        context: &'static str,
        /// The underlying error.
        #[source]
        source: windows::core::Error,
    },
    /// A Windows / Media Foundation call failed.
    #[error("{context} failed: {source}")]
    Windows {
        /// The call that failed.
        context: &'static str,
        /// The underlying error.
        #[source]
        source: windows::core::Error,
    },
    /// The configuration cannot be encoded (zero size, odd size, unsupported AAC bitrate, ...).
    #[error("invalid encoder configuration: {0}")]
    InvalidConfig(String),
    /// Any other failure without a Windows error code.
    #[error("{0}")]
    Message(String),
}

fn fmt_failures(failures: &[CandidateFailure]) -> String {
    if failures.is_empty() {
        return " (none enumerated)".into();
    }
    let parts: Vec<String> = failures.iter().map(|f| f.to_string()).collect();
    format!(": {}", parts.join("; "))
}

/// Whether `hr` means the GPU is gone (removed, reset, hung or a driver internal error).
pub(crate) fn is_device_lost(hr: HRESULT) -> bool {
    hr == DXGI_ERROR_DEVICE_REMOVED
        || hr == DXGI_ERROR_DEVICE_RESET
        || hr == DXGI_ERROR_DEVICE_HUNG
        || hr == DXGI_ERROR_DRIVER_INTERNAL_ERROR
}

impl EncodeError {
    /// Wraps a Windows error, mapping device-loss HRESULTs to [`EncodeError::DeviceLost`].
    pub(crate) fn win(context: &'static str, source: windows::core::Error) -> Self {
        if is_device_lost(source.code()) {
            EncodeError::DeviceLost { context, source }
        } else {
            EncodeError::Windows { context, source }
        }
    }

    /// The HRESULT, for Windows errors.
    pub fn hresult(&self) -> Option<HRESULT> {
        match self {
            EncodeError::DeviceLost { source, .. } | EncodeError::Windows { source, .. } => {
                Some(source.code())
            }
            _ => None,
        }
    }
}

impl From<yoink_win::Error> for EncodeError {
    fn from(e: yoink_win::Error) -> Self {
        match e {
            yoink_win::Error::Windows { context, source } => EncodeError::win(context, source),
            yoink_win::Error::Message(m) => EncodeError::Message(m),
        }
    }
}

/// `.ctx("Call")?` for `windows::core::Result`.
pub(crate) trait Ctx<T> {
    fn ctx(self, context: &'static str) -> Result<T, EncodeError>;
}

impl<T> Ctx<T> for windows::core::Result<T> {
    #[inline]
    fn ctx(self, context: &'static str) -> Result<T, EncodeError> {
        self.map_err(|e| EncodeError::win(context, e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_lost_mapping() {
        let e = EncodeError::win("x", DXGI_ERROR_DEVICE_REMOVED.into());
        assert!(matches!(e, EncodeError::DeviceLost { .. }));
        let e = EncodeError::win("x", windows::Win32::Foundation::E_FAIL.into());
        assert!(matches!(e, EncodeError::Windows { .. }));
    }

    #[test]
    fn no_encoder_lists_reasons() {
        let e = EncodeError::NoEncoder {
            failures: vec![
                CandidateFailure {
                    name: "A".into(),
                    reason: "r1".into(),
                },
                CandidateFailure {
                    name: "B".into(),
                    reason: "r2".into(),
                },
            ],
        };
        assert_eq!(
            e.to_string(),
            "no hardware H.264 encoder could be opened: A: r1; B: r2"
        );
        let e = EncodeError::NoEncoder { failures: vec![] };
        assert!(e.to_string().ends_with("(none enumerated)"));
    }
}
