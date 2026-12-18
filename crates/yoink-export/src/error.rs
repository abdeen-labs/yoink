// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The error type of `yoink-export`.

use std::path::PathBuf;

/// Everything that can go wrong while finding FFmpeg, planning or running an export.
///
/// The UI shows [`Display`](std::fmt::Display) as a one-sentence message, keys behaviour on
/// [`code`](ExportError::code) and puts [`details`](ExportError::details) behind a "Details"
/// disclosure.
#[derive(Debug, thiserror::Error)]
pub enum ExportError {
    /// No `ffmpeg.exe` in any of the searched places.
    #[error("FFmpeg was not found. Set its location in Settings or put ffmpeg.exe on PATH.")]
    FfmpegNotFound {
        /// Every path that was checked, in search order.
        searched: Vec<PathBuf>,
    },
    /// A file was found but does not behave like FFmpeg (or lacks what an export needs).
    #[error("FFmpeg cannot be used: {0}")]
    FfmpegUnusable(String),
    /// The request does not make sense for this clip.
    #[error("Invalid export request: {0}")]
    InvalidRequest(String),
    /// The range is too long to fit the size target.
    #[error("Too long for this size. Trim the clip to {max_duration_s:.1} s or less.")]
    TooLong {
        /// The longest duration that would still fit, in seconds (rounded down to the millisecond).
        max_duration_s: f64,
    },
    /// After two corrective encodes the file is still larger than the target.
    #[error("The export is {bytes} bytes, over the {target} byte target.")]
    OverTarget {
        /// Size of the last attempt.
        bytes: u64,
        /// The target.
        target: u64,
    },
    /// FFmpeg exited with an error.
    #[error("FFmpeg failed{}.", match .code { Some(c) => format!(" with exit code {c}"), None => String::new() })]
    Ffmpeg {
        /// Exit code, if there was one.
        code: Option<i32>,
        /// The last 4 KiB of FFmpeg's output.
        stderr_tail: String,
    },
    /// FFmpeg made no progress for 30 seconds and was stopped.
    #[error("FFmpeg stopped making progress and was stopped.")]
    Stalled,
    /// A media tool did not finish within its time limit and was stopped.
    #[error("FFmpeg did not finish within {limit_s} s and was stopped.")]
    TimedOut {
        /// The limit in seconds.
        limit_s: u32,
    },
    /// The caller cancelled.
    #[error("Export cancelled.")]
    Cancelled,
    /// A file operation failed.
    #[error("File error: {0}")]
    Io(#[from] std::io::Error),
}

impl ExportError {
    /// A stable snake_case identifier of the variant.
    pub fn code(&self) -> &'static str {
        match self {
            ExportError::FfmpegNotFound { .. } => "ffmpeg_not_found",
            ExportError::FfmpegUnusable(_) => "ffmpeg_unusable",
            ExportError::InvalidRequest(_) => "invalid_request",
            ExportError::TooLong { .. } => "too_long",
            ExportError::OverTarget { .. } => "over_target",
            ExportError::Ffmpeg { .. } => "ffmpeg_failed",
            ExportError::Stalled => "stalled",
            ExportError::TimedOut { .. } => "timed_out",
            ExportError::Cancelled => "cancelled",
            ExportError::Io(_) => "io",
        }
    }

    /// The tail of FFmpeg's output, when the error came from FFmpeg.
    pub fn details(&self) -> Option<&str> {
        match self {
            ExportError::Ffmpeg { stderr_tail, .. } if !stderr_tail.is_empty() => {
                Some(stderr_tail.as_str())
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_and_details() {
        let e = ExportError::Ffmpeg {
            code: Some(1),
            stderr_tail: "Error opening input".into(),
        };
        assert_eq!(e.code(), "ffmpeg_failed");
        assert_eq!(e.details(), Some("Error opening input"));
        assert_eq!(e.to_string(), "FFmpeg failed with exit code 1.");
        let e = ExportError::TooLong {
            max_duration_s: 12.345,
        };
        assert_eq!(e.code(), "too_long");
        assert_eq!(e.details(), None);
        assert!(e.to_string().contains("12.3 s"));
        assert_eq!(ExportError::Cancelled.code(), "cancelled");
        assert_eq!(ExportError::Stalled.code(), "stalled");
        assert_eq!(
            ExportError::FfmpegNotFound { searched: vec![] }.code(),
            "ffmpeg_not_found"
        );
        assert_eq!(ExportError::Io(std::io::Error::other("x")).code(), "io");
    }
}
