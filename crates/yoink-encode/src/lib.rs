// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Encoders for Yoink: the `VideoEncoder` trait with the Media Foundation H.264 encoder, and the
//! AAC encoder.
//!
//! Video: [`create_video_encoder`] opens a hardware H.264 MFT (NVENC, AMF or Quick Sync through
//! Media Foundation; no software fallback) that takes NV12 D3D11 textures on the capture device
//! and produces Annex B access units. It is driven from one thread without blocking:
//! [`VideoEncoder::try_submit`] then [`VideoEncoder::pump`] once per frame tick.
//!
//! Audio: [`AacEncoder`] turns 48 kHz stereo `i16` PCM into raw AAC-LC frames with timestamps
//! corrected for the encoder delay ([`AAC_ENCODER_DELAY`]).
//!
//! Both need COM initialised (MTA) on the calling thread; Media Foundation is started by the
//! encoders themselves.

mod aac;
pub mod annexb;
mod error;
mod mf;
mod mf_video;
mod stats;
mod video;

pub use aac::{
    AAC_ENCODER_DELAY, AAC_LC_48K_STEREO_ASC, AacEncoder, aac_bytes_per_second, aac_frame_pts,
};
pub use error::{CandidateFailure, EncodeError};
pub use mf::vendor_name;
pub use video::{
    EncodedFrame, EncoderInfo, EncoderPreset, EncoderStats, RateControl, SubmitResult,
    VendorPreference, VideoEncoder, VideoEncoderConfig, create_video_encoder, list_video_encoders,
};
