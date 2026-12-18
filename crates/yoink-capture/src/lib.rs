// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Screen capture for Yoink: the Windows Graphics Capture source, HDR tonemap and the
//! BGRA to NV12 converter (architecture 7.1 to 7.3, interfaces in 7.5).
//!
//! [`FrameSource`] owns the WGC session, picks the frame for each slot of the caller's
//! constant-frame-rate clock and converts it on the GPU into one of six NV12 textures. Frames
//! never leave the GPU; the only threads are WGC's callback and the caller's.

mod convert;
mod display;
mod error;
pub mod geometry;
mod latest;
mod slots;
mod source;
#[doc(hidden)]
pub mod testing;
mod tonemap;
mod wgc;

use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;

pub use convert::nv12_desc;
pub use display::DisplayState;
pub use error::CaptureError;
pub use slots::SLOT_COUNT;
pub use source::FrameSource;
pub use tonemap::TonemapParams;

/// What to capture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureTarget {
    /// A whole monitor (an `HMONITOR` as isize).
    Monitor(isize),
    /// One top-level window (an `HWND` as isize). Experimental (D-06).
    Window(isize),
}

/// Capture settings fixed at creation (cursor and target can change later).
#[derive(Clone, Debug)]
pub struct CaptureConfig {
    /// What to capture.
    pub target: CaptureTarget,
    /// Include the mouse cursor.
    pub cursor: bool,
    /// Frame rate of the caller's clock; sets WGC's `MinUpdateInterval` to half the interval.
    pub fps: u32,
    /// Output height limit; `None` = native. Never upscales.
    pub max_height: Option<u32>,
    /// Tonemap HDR monitors to SDR (FP16 capture and the shader pass). When off, an HDR monitor is
    /// captured as BGRA8 by Windows.
    pub hdr_tonemap: bool,
}

/// One slot's picture, handed out by [`FrameSource::frame_for_slot`].
#[derive(Debug)]
pub struct SlotFrame<'a> {
    /// NV12, `out_width x out_height` (see [`nv12_desc`]).
    pub texture: &'a ID3D11Texture2D,
    /// Slot index, passed to the encoder and given back with [`FrameSource::release`].
    pub token: u32,
    /// `false` = a repeat of the previous frame (or the initial black picture).
    pub fresh: bool,
}

/// Counters since the source was created.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CaptureStats {
    /// Frames WGC delivered in the expected format and size.
    pub frames_arrived: u64,
    /// Frames converted into a slot (`fresh = true` hand-outs).
    pub frames_used: u64,
    /// `fresh = false` hand-outs (no new frame, a too-new frame, or starvation).
    pub frames_repeated: u64,
    /// Ticks where a usable frame waited but every slot was in flight.
    pub starved: u64,
    /// Current source width.
    pub source_width: u32,
    /// Current source height.
    pub source_height: u32,
    /// The captured display is in HDR mode.
    pub hdr: bool,
}

/// What the probe writes to `GraphicsCaptureSession::MinUpdateInterval` (decision D-07). Test
/// hook; the product always uses [`Half`](Self::Half).
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MinUpdateInterval {
    /// Half the frame interval (product default).
    Half,
    /// The full frame interval.
    Full,
    /// Not set (Windows default).
    Unset,
}

/// HDR state of a monitor as Windows reports it now.
pub fn display_state(monitor: isize) -> DisplayState {
    display::DisplayProbe::new().query(monitor)
}

/// Diagnostic counters for the probe (not part of the contract).
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default)]
pub struct CaptureDiagnostics {
    /// Frames dropped because the source changed size (pool recreated).
    pub dropped_size: u64,
    /// Frames dropped because they were in the old format after an HDR switch.
    pub dropped_format: u64,
    /// Frames overwritten in the latest-frame slot before a tick took them.
    pub replaced_unread: u64,
    /// Ticks where the waiting frame belonged to a later slot.
    pub too_new: u64,
    /// Largest `arrival - SystemRelativeTime`, in 100 ns.
    pub max_age: i64,
    /// Smallest `arrival - SystemRelativeTime`, in 100 ns (negative: stamped in the future).
    pub min_age: i64,
}
