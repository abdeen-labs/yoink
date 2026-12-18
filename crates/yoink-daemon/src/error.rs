// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The pipeline error: a short machine-readable code plus a message.

use std::fmt;

use yoink_proto::ipc::{ErrorCode, IpcError};

/// Error codes of the pipeline. Codes that `yoink_proto::ErrorCode` has keep its wire names;
/// the others are carried in the message of an `internal` error over IPC.
pub mod codes {
    /// No hardware encoder opened.
    pub const NO_ENCODER: &str = "no_encoder";
    /// The encoder failed after opening (stall, device lost, MF error).
    pub const ENCODER_FAILED: &str = "encoder_failed";
    /// Capture could not start or failed.
    pub const CAPTURE_FAILED: &str = "capture_failed";
    /// The ring saw no new GOP for 5 s while frames were submitted.
    pub const NO_KEYFRAMES: &str = "no_keyframes";
    /// Audio ran more than 5 s ahead of video.
    pub const VIDEO_STALLED: &str = "video_stalled";
    /// The test hook made the video thread fail.
    pub const TEST_FAILURE: &str = "test_failure";
    /// Anything else.
    pub const INTERNAL: &str = "internal";
}

/// Why the pipeline is not running.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PipelineError {
    /// One of [`codes`].
    pub code: &'static str,
    /// Human-readable details.
    pub message: String,
}

impl PipelineError {
    /// Builds an error.
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    /// The IPC form (task T2.1 publishes it in the status).
    #[allow(dead_code)] // Seam for the IPC server (task T2.1).
    pub fn to_ipc(&self) -> IpcError {
        let code = match self.code {
            codes::NO_ENCODER => ErrorCode::NoEncoder,
            codes::CAPTURE_FAILED => ErrorCode::CaptureFailed,
            _ => ErrorCode::Internal,
        };
        IpcError::new(code, self.to_string())
    }
}

impl fmt::Display for PipelineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for PipelineError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipc_mapping() {
        let e = PipelineError::new(codes::NO_ENCODER, "none");
        assert_eq!(e.to_ipc().code, ErrorCode::NoEncoder);
        assert_eq!(e.to_string(), "no_encoder: none");
        let e = PipelineError::new(codes::NO_KEYFRAMES, "x");
        let i = e.to_ipc();
        assert_eq!(i.code, ErrorCode::Internal);
        assert!(i.message.starts_with("no_keyframes"));
        assert_eq!(
            PipelineError::new(codes::CAPTURE_FAILED, "").to_ipc().code,
            ErrorCode::CaptureFailed
        );
    }
}
