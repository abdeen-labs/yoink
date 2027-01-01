// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

//! Pure Rust MP4 writer (moov-first) and minimal reader for Yoink clips (architecture
//! section 10).
//!
//! [`write_clip`] turns a [`yoink_media::ClipSnapshot`] into a progressive MP4 in one pass,
//! streaming sample bytes straight from the snapshot's shared arenas. [`read_clip_info`] reads
//! the track summary and the Yoink metadata of any reasonable MP4 without touching `mdat`.
//! [`cut_clip`] writes a part of a Yoink clip as a clip of its own, without encoding again, and
//! [`replace_video`] does so with other pictures.

mod boxes;
mod cut;
mod error;
mod reader;
mod writer;

#[cfg(test)]
mod test_util;

pub use cut::{CutReport, FrameRange, cut_clip, cut_range, frame_range, replace_video};
pub use error::Mp4Error;
pub use reader::{ClipInfo, TrackInfo, TrackKind, read_clip_info};
pub use writer::{WriteReport, write_clip};

/// Extended type of the top-level `uuid` box carrying the clip metadata JSON:
/// `8f2c5d0e-6b7a-4c11-9e59-594f494e4b31`.
pub const YOINK_META_UUID: [u8; 16] = [
    0x8f, 0x2c, 0x5d, 0x0e, 0x6b, 0x7a, 0x4c, 0x11, 0x9e, 0x59, 0x59, 0x4f, 0x49, 0x4e, 0x4b, 0x31,
];
