// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

//! The replay ring buffer: the last N seconds of encoded video and audio, in RAM
//! (architecture section 9, decision D-14).

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::h264;
use crate::types::{
    AAC_FRAME_SAMPLES, AUDIO_CHANNELS, AUDIO_SAMPLE_RATE, AudioChunk, AudioParams,
    AudioTrackSnapshot, ClipSnapshot, Gop, HNS_PER_SEC, Hns, SampleRef, TRACK_COUNT, TrackId,
    VideoParams,
};

/// AAC frames per audio chunk (about one second at 48 kHz).
pub const AUDIO_CHUNK_FRAMES: usize = 48;
/// Duration of one AAC frame (1024 samples at 48 kHz), rounded down.
pub const AAC_FRAME_DURATION: Hns =
    AAC_FRAME_SAMPLES as Hns * HNS_PER_SEC / AUDIO_SAMPLE_RATE as Hns;
/// Audio kept (and put in a snapshot) before the start of the oldest GOP.
const AUDIO_LEAD: Hns = HNS_PER_SEC;
/// Initial capacity of the first GOP arena.
const MIN_GOP_ARENA: usize = 256 * 1024;
/// Initial capacity of the first audio chunk arena.
const MIN_AUDIO_ARENA: usize = 8 * 1024;

/// Ring configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RingConfig {
    /// Replay length the ring must be able to serve, in seconds.
    pub seconds: u32,
    /// Ceiling on stored payload bytes (video and audio). The newest closed GOP is kept even if
    /// it alone exceeds this.
    pub max_bytes: u64,
}

/// A point-in-time view of the ring for the stats readout.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct RingStats {
    /// Payload bytes of everything stored: closed and open, video and audio.
    pub bytes: u64,
    /// The configured ceiling.
    pub max_bytes: u64,
    /// Stored GOPs, including the open one.
    pub gops: u32,
    /// Span from the oldest stored GOP start to the newest video pts plus one frame.
    pub seconds_filled: f32,
    /// Newest stored video pts plus one frame duration; 0 when no video is stored.
    pub video_end_pts: Hns,
    /// Per track: newest stored frame pts plus one AAC frame; 0 when the track holds nothing.
    pub audio_end_pts: [Hns; TRACK_COUNT],
    /// GOPs dropped by the `max_bytes` rule since creation.
    pub evicted_for_size: u64,
    /// Video access units dropped because no usable IDR preceded them.
    pub dropped_before_key: u64,
}

/// Parameters used for a track whose encoder parameters were never set.
fn default_audio_params() -> AudioParams {
    AudioParams {
        sample_rate: AUDIO_SAMPLE_RATE,
        channels: AUDIO_CHANNELS,
        bitrate_bps: 160_000,
        asc: vec![0x11, 0x90],
    }
}

/// End of an audio chunk: last frame pts plus one AAC frame.
#[inline]
fn chunk_end(c: &AudioChunk) -> Hns {
    c.samples
        .last()
        .map_or(Hns::MIN, |s| s.pts + AAC_FRAME_DURATION)
}

#[inline]
fn chunk_start(c: &AudioChunk) -> Hns {
    c.samples.first().map_or(Hns::MAX, |s| s.pts)
}

/// Shrinks an arena that ended up less than two-thirds full, so committed memory tracks stored
/// data without reallocating on normal GOP size swings around [`next_capacity`]'s 1.25x headroom.
#[inline]
fn shrink_if_sparse(v: &mut Vec<u8>) {
    if (v.len() as u64) * 3 < (v.capacity() as u64) * 2 {
        v.shrink_to_fit();
    }
}

/// Evicted arenas held until the ring mutex is released, so large deallocations never stall
/// other threads waiting on the lock. Zero heap allocations in the common case.
#[derive(Default)]
struct Dropped {
    gop: Option<Arc<Gop>>,
    more_gops: Vec<Arc<Gop>>,
    audio: [Option<Arc<AudioChunk>>; TRACK_COUNT],
    more_audio: Vec<Arc<AudioChunk>>,
}

impl Dropped {
    #[inline]
    fn push_gop(&mut self, g: Arc<Gop>) {
        if self.gop.is_none() {
            self.gop = Some(g);
        } else {
            self.more_gops.push(g);
        }
    }

    #[inline]
    fn push_audio(&mut self, track: usize, c: Arc<AudioChunk>) {
        if self.audio[track].is_none() {
            self.audio[track] = Some(c);
        } else {
            self.more_audio.push(c);
        }
    }
}

#[inline]
fn next_capacity(prev: usize, min: usize) -> usize {
    if prev == 0 { min } else { prev + prev / 4 }
}

struct Track {
    params: Option<AudioParams>,
    chunks: VecDeque<Arc<AudioChunk>>,
    open: AudioChunk,
    last_pts: Option<Hns>,
    last_chunk_bytes: usize,
}

impl Track {
    fn new() -> Self {
        Track {
            params: None,
            chunks: VecDeque::new(),
            open: AudioChunk {
                samples: Vec::new(),
                data: Vec::new(),
            },
            last_pts: None,
            last_chunk_bytes: 0,
        }
    }

    fn fresh_chunk(&self) -> AudioChunk {
        AudioChunk {
            samples: Vec::with_capacity(AUDIO_CHUNK_FRAMES),
            data: Vec::with_capacity(next_capacity(self.last_chunk_bytes, MIN_AUDIO_ARENA)),
        }
    }

    /// Newest stored frame pts, if any.
    fn newest_pts(&self) -> Option<Hns> {
        self.open
            .samples
            .last()
            .or_else(|| self.chunks.back().and_then(|c| c.samples.last()))
            .map(|s| s.pts)
    }

    /// Drops everything stored; returns the number of payload bytes dropped.
    fn clear(&mut self) -> u64 {
        let mut bytes = self.open.data.len() as u64;
        bytes += self.chunks.iter().map(|c| c.data.len() as u64).sum::<u64>();
        self.chunks.clear();
        self.open.samples.clear();
        self.open.data.clear();
        self.last_pts = None;
        bytes
    }
}

struct Inner {
    cfg: RingConfig,
    fps: u32,
    frame_duration: Hns,
    video: Option<VideoParams>,
    /// Closed GOPs, oldest first.
    gops: VecDeque<Arc<Gop>>,
    /// The GOP being filled. `None` until the first accepted IDR and after a break in the
    /// stream (then video waits for the next IDR). Never empty when `Some`.
    open: Option<Gop>,
    /// pts of the newest accepted video access unit, for the ordering check.
    last_video_pts: Option<Hns>,
    last_gop_bytes: usize,
    tracks: [Track; TRACK_COUNT],
    bytes: u64,
    evicted_for_size: u64,
    dropped_before_key: u64,
    dropped_out_of_order: u64,
    keyframe_hint_mismatches: u64,
}

impl Inner {
    fn new_gop(&self) -> Gop {
        Gop {
            samples: Vec::with_capacity(self.fps as usize + 4),
            data: Vec::with_capacity(next_capacity(self.last_gop_bytes, MIN_GOP_ARENA)),
        }
    }

    /// Drops all stored video and audio and the video parameters. Keeps the configuration,
    /// audio parameters, counters and the arena size hints.
    fn clear(&mut self) {
        self.gops.clear();
        self.open = None;
        self.video = None;
        self.last_video_pts = None;
        for t in &mut self.tracks {
            t.clear();
        }
        self.bytes = 0;
    }

    /// Moves the open GOP (if any) to the closed list.
    fn close_open_gop(&mut self) -> bool {
        let Some(mut gop) = self.open.take() else {
            return false;
        };
        shrink_if_sparse(&mut gop.data);
        self.last_gop_bytes = gop.data.len();
        self.gops.push_back(Arc::new(gop));
        true
    }

    /// The stream is broken (lost or unusable access unit): close the open GOP and drop video
    /// until the next usable IDR, so no stored GOP references a picture that is not stored.
    fn break_gop(&mut self, dropped: &mut Dropped) {
        if self.close_open_gop() {
            let newest = self.last_video_pts.unwrap_or(Hns::MIN);
            self.evict(newest, dropped);
        }
    }

    fn oldest_gop_start(&self) -> Option<Hns> {
        self.gops
            .front()
            .map(|g| g.start_pts())
            .or_else(|| self.open.as_ref().map(|g| g.start_pts()))
    }

    /// Eviction after a GOP close (D-14). `newest` is the newest video pts.
    fn evict(&mut self, newest: Hns, dropped: &mut Dropped) {
        let window = Hns::from(self.cfg.seconds) * HNS_PER_SEC;
        let cutoff = newest.saturating_sub(window);
        while self.gops.len() >= 2 && self.gops[1].start_pts() <= cutoff {
            self.pop_gop(dropped);
        }
        while self.bytes > self.cfg.max_bytes && self.gops.len() >= 2 {
            self.pop_gop(dropped);
            self.evicted_for_size += 1;
        }
        for t in 0..TRACK_COUNT {
            self.evict_audio(t, dropped);
        }
    }

    fn pop_gop(&mut self, dropped: &mut Dropped) {
        if let Some(g) = self.gops.pop_front() {
            self.bytes -= g.data.len() as u64;
            dropped.push_gop(g);
        }
    }

    /// Drops closed audio chunks of track `t` that end before `oldest_gop_start - 1 s`, or with
    /// no GOP stored, that end more than `seconds + 2` s before the track's newest frame.
    fn evict_audio(&mut self, t: usize, dropped: &mut Dropped) {
        let floor = match self.oldest_gop_start() {
            Some(start) => start.saturating_sub(AUDIO_LEAD),
            None => match self.tracks[t].newest_pts() {
                Some(p) => (p + AAC_FRAME_DURATION)
                    .saturating_sub((Hns::from(self.cfg.seconds) + 2) * HNS_PER_SEC),
                None => return,
            },
        };
        let track = &mut self.tracks[t];
        while track.chunks.front().is_some_and(|c| chunk_end(c) < floor) {
            if let Some(c) = track.chunks.pop_front() {
                self.bytes -= c.data.len() as u64;
                dropped.push_audio(t, c);
            }
        }
    }

    /// Checks the SPS/PPS of an IDR access unit against the stored parameters. Stores new ones
    /// (clearing the ring first if parameters were already known). Returns `false` when the
    /// access unit cannot be used: no parameters known, or an SPS that does not parse.
    fn accept_params(&mut self, sps: Option<&[u8]>, pps: Option<&[u8]>) -> bool {
        let stored = self.video.as_ref();
        let (Some(sps), Some(pps)) = (
            sps.or(stored.map(|v| v.sps.as_slice())),
            pps.or(stored.map(|v| v.pps.as_slice())),
        ) else {
            return false;
        };
        if let Some(v) = stored
            && v.sps == sps
            && v.pps == pps
        {
            return true;
        }
        let Ok(info) = h264::parse_sps(sps) else {
            return false;
        };
        let params = VideoParams {
            width: info.width,
            height: info.height,
            fps: self.fps,
            sps: sps.to_vec(),
            pps: pps.to_vec(),
        };
        if self.video.is_some() {
            self.clear();
        }
        self.video = Some(params);
        true
    }

    #[cfg(test)]
    fn stored_bytes(&self) -> u64 {
        let mut n: u64 = self.gops.iter().map(|g| g.data.len() as u64).sum();
        n += self.open.as_ref().map_or(0, |g| g.data.len() as u64);
        for t in &self.tracks {
            n += t.open.data.len() as u64;
            n += t.chunks.iter().map(|c| c.data.len() as u64).sum::<u64>();
        }
        n
    }
}

/// The in-memory replay buffer: encoded H.264 access units grouped in GOPs and AAC frames of
/// three tracks, enough to cut a clip of the configured length at any moment.
///
/// # Threads
///
/// The ring is shared by `Arc` (it is `Send + Sync`):
///
/// - the **video thread** calls [`push_video`](Self::push_video) once per encoded access unit
///   (60 to 240 per second);
/// - the **audio thread** calls [`set_audio_params`](Self::set_audio_params) when an AAC
///   encoder starts and [`push_audio`](Self::push_audio) once per AAC frame per track (about
///   141 per second for three tracks);
/// - **saver threads** call [`snapshot`](Self::snapshot); the **main thread** calls
///   [`stats`](Self::stats) once per second and [`clear`](Self::clear) on pipeline restarts.
///
/// # Lock discipline
///
/// All state lives behind one `Mutex`. Every method takes it once and never calls out while
/// holding it (no logging, no callbacks, no I/O). Hold times are short and bounded:
///
/// - `push_video` scans the head of the access unit for its type *before* locking, then under
///   the lock converts the access unit from Annex B to AVCC straight into the open GOP's arena
///   (the one copy of the payload). Allocation happens only when an arena grows and when a GOP
///   closes (once per GOP: a new arena, its sample index and the `Arc`).
/// - `push_audio` appends one frame (a few hundred bytes); a chunk closes every 48 frames.
/// - `snapshot` clones the `Arc`s of the closed GOPs and chunks it needs and copies the open
///   GOP and open chunks (at most about one second of data); nothing proportional to the
///   whole buffer is copied. The returned [`ClipSnapshot`] shares the closed arenas, which are
///   immutable, so it stays valid however long the muxer takes while the ring keeps evicting.
/// - A poisoned lock is recovered (the state is consistent between statements that can
///   panic), so a panicking saver cannot stop recording.
pub struct ReplayRing {
    inner: Mutex<Inner>,
}

impl ReplayRing {
    /// A ring for `cfg.seconds` of replay at `fps` frames per second (used for the frame
    /// duration, `VideoParams::fps` and the sample index reservation). `fps` 0 is treated as 1.
    pub fn new(cfg: RingConfig, fps: u32) -> Self {
        let fps = fps.max(1);
        ReplayRing {
            inner: Mutex::new(Inner {
                cfg,
                fps,
                frame_duration: HNS_PER_SEC / Hns::from(fps),
                video: None,
                gops: VecDeque::new(),
                open: None,
                last_video_pts: None,
                last_gop_bytes: 0,
                tracks: [Track::new(), Track::new(), Track::new()],
                bytes: 0,
                evicted_for_size: 0,
                dropped_before_key: 0,
                dropped_out_of_order: 0,
                keyframe_hint_mismatches: 0,
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sets the encoder parameters of `track`. Frames are accepted for a track only once its
    /// parameters are set. If different parameters were set before, the track's stored audio
    /// is dropped (a snapshot carries one set of parameters per track).
    pub fn set_audio_params(&self, track: TrackId, params: AudioParams) {
        let mut g = self.lock();
        let inner = &mut *g;
        let t = &mut inner.tracks[track.index()];
        if t.params.as_ref() == Some(&params) {
            return;
        }
        if t.params.is_some() {
            let dropped = t.clear();
            inner.bytes -= dropped;
        }
        t.params = Some(params);
    }

    /// Stores one encoded video access unit (Annex B, as the encoder produced it).
    ///
    /// Whether it starts a GOP is decided by the bitstream (an IDR slice); `keyframe` is only a
    /// hint, and disagreements are counted ([`keyframe_hint_mismatches`](Self::keyframe_hint_mismatches)).
    /// SPS/PPS in an IDR access unit become the video parameters; different ones clear the
    /// ring first. Access units before the first usable IDR are dropped and counted. An access
    /// unit whose pts is not greater than the previous one is dropped, and because the
    /// following pictures may reference it, video then waits for the next IDR.
    pub fn push_video(&self, pts: Hns, keyframe: bool, annexb: &[u8]) {
        let head = h264::peek_access_unit(annexb);
        let mut dropped = Dropped::default();
        {
            let mut g = self.lock();
            let inner = &mut *g;
            if head.has_idr != keyframe {
                inner.keyframe_hint_mismatches += 1;
            }
            if inner.last_video_pts.is_some_and(|last| pts <= last) {
                inner.dropped_out_of_order += 1;
                inner.break_gop(&mut dropped);
                return;
            }
            let mut closed = false;
            if head.has_idr {
                if !inner.accept_params(head.sps, head.pps) {
                    inner.dropped_before_key += 1;
                    inner.break_gop(&mut dropped);
                    return;
                }
                closed = inner.close_open_gop();
                inner.open = Some(inner.new_gop());
            }
            let Some(gop) = inner.open.as_mut() else {
                inner.dropped_before_key += 1;
                return;
            };
            let before = gop.data.len();
            h264::annexb_to_avcc(annexb, &mut gop.data);
            let after = gop.data.len();
            if after == before || u32::try_from(after).is_err() {
                // Nothing to store, or the GOP arena would outgrow 32-bit offsets.
                gop.data.truncate(before);
                if gop.samples.is_empty() {
                    inner.open = None;
                }
                inner.dropped_before_key += 1;
                if closed {
                    inner.evict(pts, &mut dropped);
                }
                return;
            }
            gop.samples.push(SampleRef {
                pts,
                offset: before as u32,
                len: (after - before) as u32,
            });
            inner.bytes += (after - before) as u64;
            inner.last_video_pts = Some(pts);
            if closed {
                inner.evict(pts, &mut dropped);
            }
        }
        drop(dropped);
    }

    /// Stores one raw AAC frame (no ADTS header) of `track`. Dropped when the track has no
    /// parameters yet, when `frame` is empty, or when `pts` is not greater than the track's
    /// previous frame.
    pub fn push_audio(&self, track: TrackId, pts: Hns, frame: &[u8]) {
        let mut dropped = Dropped::default();
        {
            let mut g = self.lock();
            let inner = &mut *g;
            let i = track.index();
            let t = &mut inner.tracks[i];
            if t.params.is_none() || frame.is_empty() || t.last_pts.is_some_and(|l| pts <= l) {
                return;
            }
            let offset = t.open.data.len();
            let Ok(end) = u32::try_from(offset + frame.len()) else {
                return;
            };
            if t.open.samples.capacity() == 0 {
                t.open = t.fresh_chunk();
            }
            t.open.data.extend_from_slice(frame);
            t.open.samples.push(SampleRef {
                pts,
                offset: offset as u32,
                len: end - offset as u32,
            });
            t.last_pts = Some(pts);
            inner.bytes += frame.len() as u64;
            if t.open.samples.len() >= AUDIO_CHUNK_FRAMES {
                let fresh = t.fresh_chunk();
                let mut chunk = std::mem::replace(&mut t.open, fresh);
                shrink_if_sparse(&mut chunk.data);
                t.last_chunk_bytes = chunk.data.len();
                t.chunks.push_back(Arc::new(chunk));
                inner.evict_audio(i, &mut dropped);
            }
        }
        drop(dropped);
    }

    /// Everything needed to write a clip of at least `seconds` ending at `end_pts` (exclusive),
    /// or `None` when no video (or no video parameters) is stored, or no stored video sample
    /// lies before `end_pts`.
    ///
    /// The clip starts at the last GOP that starts at or before `end_pts - seconds`, or the
    /// oldest one if the buffer holds less. GOPs starting at or after `end_pts` are left out;
    /// samples at or after `end_pts` inside the last GOP are left in (the muxer cuts them).
    /// Audio chunks overlapping `[start_pts - 1 s, end_pts)` are included.
    pub fn snapshot(&self, seconds: u32, end_pts: Hns) -> Option<ClipSnapshot> {
        self.snapshot_from(
            end_pts.saturating_sub(Hns::from(seconds) * HNS_PER_SEC),
            end_pts,
        )
    }

    /// [`snapshot`](Self::snapshot) of the time from `from` to `end_pts`: the clip starts at the
    /// last GOP that starts at or before `from`, or the oldest one if the buffer starts later.
    pub fn snapshot_from(&self, from: Hns, end_pts: Hns) -> Option<ClipSnapshot> {
        let g = self.lock();
        let video = g.video.as_ref()?;
        let cutoff = from;
        let n_closed = g.gops.len();
        let open = g.open.as_ref().filter(|o| !o.samples.is_empty());
        // Starts are strictly increasing: closed GOPs, then the open one.
        let first = if open.is_some_and(|o| o.start_pts() <= cutoff) {
            n_closed
        } else {
            g.gops
                .partition_point(|gop| gop.start_pts() <= cutoff)
                .saturating_sub(1)
        };
        let mut gops = Vec::with_capacity(n_closed + 1 - first.min(n_closed));
        for gop in g.gops.range(first.min(n_closed)..) {
            if gop.start_pts() >= end_pts {
                break;
            }
            gops.push(Arc::clone(gop));
        }
        if let Some(o) = open
            && o.start_pts() < end_pts
        {
            gops.push(Arc::new(Gop {
                samples: o.samples.clone(),
                data: o.data.clone(),
            }));
        }
        let start_pts = gops.first()?.start_pts();
        let audio_from = start_pts.saturating_sub(AUDIO_LEAD);
        let wanted = |c: &AudioChunk| chunk_end(c) > audio_from && chunk_start(c) < end_pts;
        let audio = std::array::from_fn(|i| {
            let t = &g.tracks[i];
            let Some(params) = t.params.clone() else {
                return AudioTrackSnapshot {
                    params: default_audio_params(),
                    chunks: Vec::new(),
                };
            };
            let mut chunks: Vec<Arc<AudioChunk>> =
                t.chunks.iter().filter(|c| wanted(c)).cloned().collect();
            if !t.open.samples.is_empty() && wanted(&t.open) {
                chunks.push(Arc::new(AudioChunk {
                    samples: t.open.samples.clone(),
                    data: t.open.data.clone(),
                }));
            }
            AudioTrackSnapshot { params, chunks }
        });
        Some(ClipSnapshot {
            video: video.clone(),
            gops,
            audio,
            start_pts,
            end_pts,
            frame_duration: g.frame_duration,
        })
    }

    /// Current fill level and counters.
    pub fn stats(&self) -> RingStats {
        let g = self.lock();
        let newest_video = g
            .open
            .as_ref()
            .and_then(|o| o.samples.last())
            .or_else(|| g.gops.back().and_then(|o| o.samples.last()))
            .map(|s| s.pts);
        let video_end_pts = newest_video.map_or(0, |p| p + g.frame_duration);
        let seconds_filled = match (g.oldest_gop_start(), newest_video) {
            (Some(start), Some(_)) => (video_end_pts - start) as f64 / HNS_PER_SEC as f64,
            _ => 0.0,
        } as f32;
        let audio_end_pts = std::array::from_fn(|i| {
            g.tracks[i]
                .newest_pts()
                .map_or(0, |p| p + AAC_FRAME_DURATION)
        });
        RingStats {
            bytes: g.bytes,
            max_bytes: g.cfg.max_bytes,
            gops: (g.gops.len() + usize::from(g.open.is_some())) as u32,
            seconds_filled,
            video_end_pts,
            audio_end_pts,
            evicted_for_size: g.evicted_for_size,
            dropped_before_key: g.dropped_before_key,
        }
    }

    /// Drops everything stored, including the video parameters (the next IDR must carry an
    /// SPS and PPS) and the pts ordering state (a restarted pipeline may restart its clock).
    /// Keeps the configuration, audio parameters and counters.
    pub fn clear(&self) {
        self.lock().clear();
    }

    /// Number of video access units whose `keyframe` hint disagreed with the bitstream.
    pub fn keyframe_hint_mismatches(&self) -> u64 {
        self.lock().keyframe_hint_mismatches
    }

    /// Number of video access units dropped because their pts was not greater than the
    /// previous one.
    pub fn dropped_out_of_order(&self) -> u64 {
        self.lock().dropped_out_of_order
    }
}

#[cfg(test)]
mod tests;
