// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! The daemon's `PcmSink`: three AAC encoders feeding the ring.
//!
//! `on_block` runs on the audio engine's thread, which initializes COM as MTA for its whole life
//! (`yoink-audio` `engine.rs`, `audio_main`) and drops the sink before uninitializing it. The
//! encoders are therefore created lazily on the first block of each track, so creation, use and
//! release all happen on that thread.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use yoink_audio::PcmSink;
use yoink_encode::AacEncoder;
use yoink_media::{Hns, ReplayRing, TRACK_COUNT, TrackId};

/// Counters of the sink, readable from any thread.
#[derive(Debug, Default)]
pub struct SinkCounters {
    /// Tracks whose encoder failed (creation or encoding); they record nothing more this run.
    pub failed_tracks: AtomicU64,
    /// AAC frames pushed into the ring, all tracks.
    pub frames: AtomicU64,
}

enum Slot {
    /// Not created yet.
    Pending,
    /// Encoding.
    Active(Box<AacEncoder>),
    /// Failed; the track's audio is dropped for the rest of the pipeline run.
    Failed,
}

/// Encodes every PCM block and pushes the AAC frames into the ring.
pub struct RingSink {
    ring: Arc<ReplayRing>,
    bitrate_kbps: u32,
    slots: [Slot; TRACK_COUNT],
    counters: Arc<SinkCounters>,
}

impl RingSink {
    /// A sink for `ring` with `bitrate_kbps` per track (96, 128, 160 or 192).
    pub fn new(ring: Arc<ReplayRing>, bitrate_kbps: u32, counters: Arc<SinkCounters>) -> Self {
        Self {
            ring,
            bitrate_kbps,
            slots: [Slot::Pending, Slot::Pending, Slot::Pending],
            counters,
        }
    }

    fn fail(&mut self, track: TrackId, what: &str, e: &dyn std::fmt::Display) {
        log::error!(
            "{} audio: AAC encoder {what} failed: {e}; the track records nothing until the \
             pipeline restarts",
            track.name()
        );
        self.slots[track.index()] = Slot::Failed;
        self.counters.failed_tracks.fetch_add(1, Ordering::Relaxed);
    }
}

impl PcmSink for RingSink {
    fn on_block(&mut self, track: TrackId, pts: Hns, pcm: &[i16]) {
        let i = track.index();
        if matches!(self.slots[i], Slot::Pending) {
            match AacEncoder::new(self.bitrate_kbps) {
                Ok(enc) => {
                    self.ring.set_audio_params(track, enc.params());
                    self.slots[i] = Slot::Active(Box::new(enc));
                }
                Err(e) => {
                    self.fail(track, "creation", &e);
                    return;
                }
            }
        }
        let Slot::Active(enc) = &mut self.slots[i] else {
            return;
        };
        let ring = &*self.ring;
        let frames = &self.counters.frames;
        let r = enc.encode(pts, pcm, &mut |frame_pts, data| {
            ring.push_audio(track, frame_pts, data);
            frames.fetch_add(1, Ordering::Relaxed);
        });
        if let Err(e) = r {
            self.fail(track, "encode", &e);
        }
    }
}
