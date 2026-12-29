// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

//! The error type of the crate.

/// Everything that can go wrong while writing or reading a clip.
#[derive(Debug, thiserror::Error)]
pub enum Mp4Error {
    /// The snapshot has no GOPs, or no video sample before `end_pts`.
    #[error("the snapshot contains no video samples to write")]
    EmptySnapshot,
    /// The SPS or PPS is missing or too short to describe the stream.
    #[error("invalid H.264 parameter sets: {0}")]
    InvalidParameterSets(&'static str),
    /// The snapshot breaks its own contract (sample outside its arena, pts going backwards,
    /// unsupported dimensions or sample rate, ...).
    #[error("invalid snapshot: {0}")]
    InvalidSnapshot(String),
    /// The file is a video, but not laid out like a clip Yoink records, so it cannot be cut.
    #[error("not a clip recorded by Yoink: {0}")]
    Unsupported(String),
    /// Reading or writing the underlying file or stream failed.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// A box is structurally invalid (size smaller than its header, impossible field values,
    /// a required box missing).
    #[error("malformed MP4: {0}")]
    Malformed(String),
    /// A box or table runs past the end of the data that holds it.
    #[error("truncated MP4: {0}")]
    Truncated(String),
}
