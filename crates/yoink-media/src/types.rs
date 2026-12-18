// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Time base and the packet/snapshot types shared by every crate (architecture section 5).

use std::sync::Arc;

/// A time or duration in 100 ns units. All pipeline timestamps are `Hns` since the epoch of the
/// pipeline's `QpcClock`.
pub type Hns = i64;
/// Number of [`Hns`] units in one second.
pub const HNS_PER_SEC: Hns = 10_000_000;
/// Sample rate of every audio track and of the audio timeline.
pub const AUDIO_SAMPLE_RATE: u32 = 48_000;
/// Channel count of every audio track.
pub const AUDIO_CHANNELS: u16 = 2;
/// PCM frames per AAC-LC access unit.
pub const AAC_FRAME_SAMPLES: u32 = 1024;
/// Number of audio tracks in a clip.
pub const TRACK_COUNT: usize = 3;

/// Audio tracks, in MP4 track order.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TrackId {
    /// Game (and other desktop) audio.
    Game = 0,
    /// Voice chat applications.
    Comms = 1,
    /// The user's microphone.
    Mic = 2,
}

impl TrackId {
    /// All tracks, in MP4 track order.
    pub const ALL: [TrackId; TRACK_COUNT] = [TrackId::Game, TrackId::Comms, TrackId::Mic];

    /// Position of the track in arrays indexed by track (and in the MP4 audio track order).
    #[inline]
    pub fn index(self) -> usize {
        self as usize
    }

    /// MP4 handler name: `"Game"`, `"Comms"` or `"Mic"`.
    pub fn name(self) -> &'static str {
        match self {
            TrackId::Game => "Game",
            TrackId::Comms => "Comms",
            TrackId::Mic => "Mic",
        }
    }

    /// Role string used in JSON: `"game"`, `"comms"` or `"mic"`.
    pub fn role(self) -> &'static str {
        match self {
            TrackId::Game => "game",
            TrackId::Comms => "comms",
            TrackId::Mic => "mic",
        }
    }
}

/// Parameters of the encoded H.264 video stream.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoParams {
    /// Coded width in pixels.
    pub width: u32,
    /// Coded height in pixels.
    pub height: u32,
    /// Integer frames per second.
    pub fps: u32,
    /// One SPS NAL unit, no start code, no length prefix.
    pub sps: Vec<u8>,
    /// One PPS NAL unit, no start code, no length prefix.
    pub pps: Vec<u8>,
}

/// Parameters of one encoded AAC audio track.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioParams {
    /// Sample rate in Hz (48 000).
    pub sample_rate: u32,
    /// Channel count (2).
    pub channels: u16,
    /// Target bitrate in bits per second.
    pub bitrate_bps: u32,
    /// AudioSpecificConfig (2 bytes for AAC-LC 48 kHz stereo).
    pub asc: Vec<u8>,
}

/// One sample inside the byte arena of its owning chunk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SampleRef {
    /// Presentation time on the pipeline timeline.
    pub pts: Hns,
    /// Byte offset of the sample in the owning chunk's `data`.
    pub offset: u32,
    /// Byte length of the sample.
    pub len: u32,
}

impl SampleRef {
    #[inline]
    fn range(&self) -> std::ops::Range<usize> {
        let start = self.offset as usize;
        start..start + self.len as usize
    }
}

/// One closed group of pictures. `samples[0]` is always an IDR access unit.
/// `data` holds AVCC samples: 4-byte big-endian length-prefixed NAL units with SPS, PPS and
/// AUD NAL units removed.
#[derive(Debug)]
pub struct Gop {
    /// Access units in decode (= presentation) order.
    pub samples: Vec<SampleRef>,
    /// Byte arena the samples point into.
    pub data: Vec<u8>,
}

impl Gop {
    /// Presentation time of the IDR access unit that opens the GOP.
    ///
    /// # Panics
    /// If the GOP has no samples (a GOP is never empty by construction).
    #[inline]
    pub fn start_pts(&self) -> Hns {
        self.samples[0].pts
    }

    /// The bytes of `s`, which must belong to this GOP.
    ///
    /// # Panics
    /// If `s` lies outside `data`.
    #[inline]
    pub fn bytes(&self, s: &SampleRef) -> &[u8] {
        &self.data[s.range()]
    }
}

/// About one second of raw AAC frames (no ADTS) of one track.
#[derive(Debug)]
pub struct AudioChunk {
    /// AAC access units in order.
    pub samples: Vec<SampleRef>,
    /// Byte arena the samples point into.
    pub data: Vec<u8>,
}

impl AudioChunk {
    /// The bytes of `s`, which must belong to this chunk.
    ///
    /// # Panics
    /// If `s` lies outside `data`.
    #[inline]
    pub fn bytes(&self, s: &SampleRef) -> &[u8] {
        &self.data[s.range()]
    }
}

/// The buffered audio of one track at snapshot time.
#[derive(Clone, Debug)]
pub struct AudioTrackSnapshot {
    /// Encoder parameters of the track.
    pub params: AudioParams,
    /// Chunks in pts order.
    pub chunks: Vec<Arc<AudioChunk>>,
}

/// Everything the muxer needs. Produced by `ReplayRing::snapshot`.
#[derive(Clone, Debug)]
pub struct ClipSnapshot {
    /// Parameters of the video stream.
    pub video: VideoParams,
    /// Non-empty; in pts order.
    pub gops: Vec<Arc<Gop>>,
    /// Indexed by [`TrackId::index`].
    pub audio: [AudioTrackSnapshot; TRACK_COUNT],
    /// Equal to `gops[0].start_pts()`.
    pub start_pts: Hns,
    /// Exclusive cut point.
    pub end_pts: Hns,
    /// `HNS_PER_SEC / fps`.
    pub frame_duration: Hns,
}

/// pts of video frame slot `n` at `fps`: `n * HNS_PER_SEC / fps`, computed in `i128` so there is
/// no overflow and no accumulated rounding.
///
/// # Panics
/// If `fps` is 0.
#[inline]
pub fn frame_pts(n: i64, fps: u32) -> Hns {
    (n as i128 * HNS_PER_SEC as i128 / fps as i128) as Hns
}

/// pts of audio sample index `i` on the 48 kHz timeline: `i * HNS_PER_SEC / 48_000`.
#[inline]
pub fn sample_pts(i: i64) -> Hns {
    (i as i128 * HNS_PER_SEC as i128 / AUDIO_SAMPLE_RATE as i128) as Hns
}

/// Inverse of [`sample_pts`]: the 48 kHz sample index nearest to `pts` (halves round up).
#[inline]
pub fn pts_to_sample(pts: Hns) -> i64 {
    let num = 2 * pts as i128 * AUDIO_SAMPLE_RATE as i128 + HNS_PER_SEC as i128;
    num.div_euclid(2 * HNS_PER_SEC as i128) as i64
}
