// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The pipeline error: a short machine-readable code plus a message.

use std::fmt;

use yoink_proto::ipc::{ErrorCode, IpcError};

/// Error codes of the pipeline. Every code except `test_failure` has the same wire name in
/// `yoink_proto::ErrorCode`; `test_failure` goes out as `internal`.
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

    /// The IPC form, as published in `RecorderStatus::error`. The message is the plain message
    /// (the code travels separately), except for codes that map to `internal`, whose message
    /// keeps the original code in front.
    pub fn to_ipc(&self) -> IpcError {
        let code = match self.code {
            codes::NO_ENCODER => ErrorCode::NoEncoder,
            codes::ENCODER_FAILED => ErrorCode::EncoderFailed,
            codes::CAPTURE_FAILED => ErrorCode::CaptureFailed,
            codes::NO_KEYFRAMES => ErrorCode::NoKeyframes,
            codes::VIDEO_STALLED => ErrorCode::VideoStalled,
            _ => ErrorCode::Internal,
        };
        let message = if code == ErrorCode::Internal {
            self.to_string()
        } else {
            self.message.clone()
        };
        IpcError::new(code, message)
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
        assert_eq!(e.to_ipc(), IpcError::new(ErrorCode::NoEncoder, "none"));
        assert_eq!(e.to_string(), "no_encoder: none");
        // Every pipeline code keeps its own wire name.
        for code in [
            codes::NO_ENCODER,
            codes::ENCODER_FAILED,
            codes::CAPTURE_FAILED,
            codes::NO_KEYFRAMES,
            codes::VIDEO_STALLED,
            codes::INTERNAL,
        ] {
            let i = PipelineError::new(code, "m").to_ipc();
            assert_eq!(i.code.as_str(), code);
            assert_eq!(ErrorCode::from_wire(code), i.code);
        }
        // The test hook's code is internal on the wire, with the code kept in the message.
        let i = PipelineError::new(codes::TEST_FAILURE, "x").to_ipc();
        assert_eq!(i.code, ErrorCode::Internal);
        assert_eq!(i.message, "test_failure: x");
    }
}
