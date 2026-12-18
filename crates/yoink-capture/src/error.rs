// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Error type of `yoink-capture`.

use windows::Win32::Foundation::E_ACCESSDENIED;
use windows::Win32::Graphics::Dxgi::{
    DXGI_ERROR_DEVICE_HUNG, DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET,
    DXGI_ERROR_DRIVER_INTERNAL_ERROR,
};
use windows::core::HRESULT;

/// Errors returned by [`FrameSource`](crate::FrameSource).
///
/// [`ItemClosed`](Self::ItemClosed), [`DeviceLost`](Self::DeviceLost) and
/// [`AccessDenied`](Self::AccessDenied) mean the capture is gone: the caller drops the
/// `FrameSource` and starts a new one (with back-off). Once one of them has been returned, every
/// later `frame_for_slot` call returns it again.
#[derive(Debug, Clone, thiserror::Error)]
pub enum CaptureError {
    /// Windows Graphics Capture, or a format the converter needs, is not available.
    #[error("unsupported: {0}")]
    Unsupported(&'static str),
    /// The captured monitor or window went away (WGC `GraphicsCaptureItem::Closed`).
    #[error("the capture item was closed")]
    ItemClosed,
    /// The D3D11 device was removed, reset or hung.
    #[error("the D3D11 device was lost ({0})")]
    DeviceLost(HRESULT),
    /// Windows refused capture access (privacy settings or policy).
    #[error("capture access denied")]
    AccessDenied,
    /// A configuration value is out of range.
    #[error("invalid configuration: {0}")]
    InvalidConfig(&'static str),
    /// A Windows API call failed. `context` names the call.
    #[error("{context} failed: {source}")]
    Windows {
        /// What was being attempted, usually the API name.
        context: &'static str,
        /// The underlying Windows error.
        #[source]
        source: windows::core::Error,
    },
}

/// True for the HRESULTs that mean the D3D device is gone.
pub(crate) fn is_device_lost(hr: HRESULT) -> bool {
    hr == DXGI_ERROR_DEVICE_REMOVED
        || hr == DXGI_ERROR_DEVICE_RESET
        || hr == DXGI_ERROR_DEVICE_HUNG
        || hr == DXGI_ERROR_DRIVER_INTERNAL_ERROR
}

impl CaptureError {
    /// Wraps a Windows error, classifying device loss and access denial.
    pub(crate) fn from_windows(context: &'static str, source: windows::core::Error) -> Self {
        let hr = source.code();
        if is_device_lost(hr) {
            CaptureError::DeviceLost(hr)
        } else if hr == E_ACCESSDENIED {
            CaptureError::AccessDenied
        } else {
            CaptureError::Windows { context, source }
        }
    }

    /// True if the capture cannot continue and must be recreated.
    pub fn is_fatal(&self) -> bool {
        matches!(
            self,
            CaptureError::ItemClosed | CaptureError::DeviceLost(_) | CaptureError::AccessDenied
        )
    }
}

/// `.ctx("Api")?` for `windows::core::Result`.
pub(crate) trait Ctx<T> {
    fn ctx(self, context: &'static str) -> Result<T, CaptureError>;
}

impl<T> Ctx<T> for windows::core::Result<T> {
    #[inline]
    fn ctx(self, context: &'static str) -> Result<T, CaptureError> {
        self.map_err(|e| CaptureError::from_windows(context, e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classification() {
        let e = CaptureError::from_windows("x", DXGI_ERROR_DEVICE_REMOVED.into());
        assert!(matches!(e, CaptureError::DeviceLost(_)));
        assert!(e.is_fatal());
        let e = CaptureError::from_windows("x", E_ACCESSDENIED.into());
        assert!(matches!(e, CaptureError::AccessDenied));
        let e = CaptureError::from_windows("Api", windows::Win32::Foundation::E_FAIL.into());
        assert!(!e.is_fatal());
        assert!(e.to_string().starts_with("Api failed"));
    }
}
