// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

//! The clip writer: `ftyp`, `moov`, metadata `uuid`, `mdat`, written front to back in one pass.
//! The sample bytes come from a [`SampleData`]: the snapshot's own arenas, or the file a clip is
//! cut from.

use std::io::{BufWriter, Write};

use yoink_media::{AAC_FRAME_SAMPLES, ClipSnapshot, HNS_PER_SEC, Hns, SampleRef};

use crate::boxes::BoxWriter;
use crate::{Mp4Error, YOINK_META_UUID};

/// Timescale of the movie header and of every audio track (one tick per 48 kHz sample, so edit
/// lists are exact).
const MOVIE_TIMESCALE: u32 = 48_000;
/// Ticks of one nominal video frame in the video timescale (`fps * 1000`).
const VIDEO_FRAME_TICKS: u32 = 1000;
/// Capacity of the `BufWriter` the output is wrapped in.
const BUF_CAPACITY: usize = 1 << 20;
/// Above this file size, chunk offsets go into `co64` and `mdat` gets a 64-bit size.
pub(crate) const LARGE_FILE_THRESHOLD: u64 = u32::MAX as u64;
/// Track handler and `udta/name` names of the audio tracks, in track order.
const AUDIO_TRACK_COUNT: usize = yoink_media::TRACK_COUNT;
/// `und` packed as ISO-639-2/T in three 5-bit letters.
const LANGUAGE_UND: u16 =
    ((b'u' - 0x60) as u16) << 10 | ((b'n' - 0x60) as u16) << 5 | (b'd' - 0x60) as u16;
/// The identity matrix of `mvhd` and `tkhd`.
const MATRIX: [u32; 9] = [0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000];

/// What [`write_clip`] wrote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WriteReport {
    /// Total bytes written to `out`.
    pub bytes: u64,
    /// Presentation duration of the movie (its longest track).
    pub duration: Hns,
    /// Number of video samples written.
    pub video_samples: u32,
    /// Number of AAC frames written per audio track, indexed by `TrackId`.
    pub audio_frames: [u32; 3],
}

/// The bytes a [`SampleRef`] points into.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Arena {
    /// The GOP with this index.
    Gop(usize),
    /// Chunk `chunk` of audio track `track`.
    Audio { track: usize, chunk: usize },
}

/// Where the sample bytes of a snapshot are.
pub(crate) trait SampleData {
    /// Bytes in `arena`.
    fn len(&self, arena: Arena) -> u64;
    /// Writes the bytes `start..end` of `arena`, which lie inside it.
    fn copy<W: Write>(
        &self,
        arena: Arena,
        start: usize,
        end: usize,
        w: &mut W,
    ) -> Result<(), Mp4Error>;
}

/// The arenas in memory.
impl SampleData for ClipSnapshot {
    fn len(&self, arena: Arena) -> u64 {
        match arena {
            Arena::Gop(g) => self.gops[g].data.len() as u64,
            Arena::Audio { track, chunk } => self.audio[track].chunks[chunk].data.len() as u64,
        }
    }

    fn copy<W: Write>(
        &self,
        arena: Arena,
        start: usize,
        end: usize,
        w: &mut W,
    ) -> Result<(), Mp4Error> {
        let data = match arena {
            Arena::Gop(g) => &self.gops[g].data,
            Arena::Audio { track, chunk } => &self.audio[track].chunks[chunk].data,
        };
        let bytes = data.get(start..end).ok_or_else(|| {
            Mp4Error::InvalidSnapshot(format!(
                "sample run {start}..{end} lies outside its {}-byte arena",
                data.len()
            ))
        })?;
        w.write_all(bytes)?;
        Ok(())
    }
}

/// Writes the clip. `meta_json` is stored verbatim in the Yoink metadata box (it is an opaque
/// UTF-8 string here).
///
/// The output is written front to back through a 1 MiB `BufWriter`; sample bytes are copied
/// straight from the snapshot's arenas, so no second copy of the clip exists in memory.
pub fn write_clip<W: Write>(
    snapshot: &ClipSnapshot,
    meta_json: &str,
    out: W,
) -> Result<WriteReport, Mp4Error> {
    write_clip_with_threshold(snapshot, meta_json, out, LARGE_FILE_THRESHOLD)
}

/// [`write_clip`] with the file size above which 64-bit offsets are used as a parameter, so
/// tests can force the `co64` path on a small file.
pub(crate) fn write_clip_with_threshold<W: Write>(
    snapshot: &ClipSnapshot,
    meta_json: &str,
    out: W,
    large_threshold: u64,
) -> Result<WriteReport, Mp4Error> {
    write_clip_from(snapshot, snapshot, meta_json, out, large_threshold)
}

/// Writes `snapshot` with the sample bytes taken from `data`; the snapshot's own arenas are not
/// looked at.
pub(crate) fn write_clip_from<D: SampleData, W: Write>(
    snapshot: &ClipSnapshot,
    data: &D,
    meta_json: &str,
    out: W,
    large_threshold: u64,
) -> Result<WriteReport, Mp4Error> {
    let mut plan = Plan::build(snapshot, data)?;
    let header = plan.header(meta_json, large_threshold)?;
    let mut w = BufWriter::with_capacity(BUF_CAPACITY, out);
    w.write_all(&header)?;
    drop(header);
    plan.write_payload(data, &mut w)?;
    w.flush()?;
    let mut audio_frames = [0u32; 3];
    for (k, t) in plan.audio.iter().enumerate() {
        audio_frames[k] = t.frames.len() as u32;
    }
    Ok(WriteReport {
        bytes: plan.header_len + plan.payload_len,
        duration: (plan.movie_duration as i128 * HNS_PER_SEC as i128 / MOVIE_TIMESCALE as i128)
            as Hns,
        video_samples: plan.video.sizes.len() as u32,
        audio_frames,
    })
}

/// `round(delta * timescale / HNS_PER_SEC)` with halves rounding up, exact in `i128`.
fn to_ticks(delta: i128, timescale: u32) -> i128 {
    let hns = HNS_PER_SEC as i128;
    (2 * delta * timescale as i128 + hns).div_euclid(2 * hns)
}

/// An error when `s` lies outside its arena of `arena_len` bytes.
fn check_sample(arena_len: u64, s: &SampleRef) -> Result<(), Mp4Error> {
    if u64::from(s.offset) + u64::from(s.len) <= arena_len {
        return Ok(());
    }
    Err(Mp4Error::InvalidSnapshot(format!(
        "sample at offset {} with length {} lies outside its {arena_len}-byte arena",
        s.offset, s.len,
    )))
}

fn invalid(msg: impl Into<String>) -> Mp4Error {
    Mp4Error::InvalidSnapshot(msg.into())
}

struct VideoTrack {
    timescale: u32,
    /// Sample sizes in file order.
    sizes: Vec<u32>,
    /// Sample durations in the video timescale.
    durations: Vec<u32>,
    /// 1-based sample numbers of the sync samples.
    sync: Vec<u32>,
    /// Samples per chunk.
    chunk_counts: Vec<u32>,
    /// Chunk offsets relative to the start of the `mdat` payload.
    chunk_offsets: Vec<u64>,
    /// Sum of the sample durations, in the video timescale.
    media_duration: u64,
    /// Presentation duration in the movie timescale.
    presentation: u64,
}

struct AudioTrack {
    name: &'static str,
    /// Index of the chunk that holds the frame, and the frame.
    frames: Vec<(usize, SampleRef)>,
    chunk_counts: Vec<u32>,
    chunk_offsets: Vec<u64>,
    /// First frame's offset from the clip start, in 48 kHz samples.
    offset: i64,
    /// Frames times 1024.
    media_duration: u64,
    /// Media duration adjusted by the edit list.
    presentation: u64,
}

impl AudioTrack {
    /// Edit list entries `(segment_duration, media_time)`, empty when none is needed.
    fn edits(&self) -> Vec<(u64, i64)> {
        if self.frames.is_empty() || self.offset == 0 {
            Vec::new()
        } else if self.offset < 0 {
            vec![(self.presentation, -self.offset)]
        } else {
            vec![(self.offset as u64, -1), (self.media_duration, 0)]
        }
    }
}

enum Segment {
    /// `count` samples of GOP `gop`, starting at its first sample.
    Video { gop: usize, count: usize },
    /// Frames `start..end` of audio track `track`.
    Audio {
        track: usize,
        start: usize,
        end: usize,
    },
}

struct Plan<'a> {
    snap: &'a ClipSnapshot,
    video: VideoTrack,
    audio: Vec<AudioTrack>,
    /// `mdat` payload layout in file order.
    segments: Vec<Segment>,
    payload_len: u64,
    movie_duration: u64,
    /// Bytes before the `mdat` payload; set by [`Plan::header`].
    header_len: u64,
}

impl<'a> Plan<'a> {
    fn build<D: SampleData>(snap: &'a ClipSnapshot, data: &D) -> Result<Self, Mp4Error> {
        let v = &snap.video;
        if v.sps.len() < 4 {
            return Err(Mp4Error::InvalidParameterSets(
                "SPS missing or shorter than 4 bytes",
            ));
        }
        if v.pps.len() < 4 {
            return Err(Mp4Error::InvalidParameterSets(
                "PPS missing or shorter than 4 bytes",
            ));
        }
        if v.sps[0] & 0x1f != 7 {
            return Err(Mp4Error::InvalidParameterSets("SPS is not an SPS NAL unit"));
        }
        if v.pps[0] & 0x1f != 8 {
            return Err(Mp4Error::InvalidParameterSets("PPS is not a PPS NAL unit"));
        }
        if v.sps.len() > u16::MAX as usize || v.pps.len() > u16::MAX as usize {
            return Err(Mp4Error::InvalidParameterSets(
                "SPS or PPS longer than 65535 bytes",
            ));
        }
        if v.width == 0 || v.height == 0 || v.width > 0xffff || v.height > 0xffff {
            return Err(invalid(format!(
                "unsupported video size {}x{}",
                v.width, v.height
            )));
        }
        let timescale = match v.fps.checked_mul(VIDEO_FRAME_TICKS) {
            Some(t) if v.fps > 0 => t,
            _ => return Err(invalid(format!("unsupported frame rate {}", v.fps))),
        };
        if snap.gops.is_empty() {
            return Err(Mp4Error::EmptySnapshot);
        }
        if snap.gops.iter().any(|g| g.samples.is_empty()) {
            return Err(invalid("a GOP has no samples"));
        }
        if snap.start_pts != snap.gops[0].samples[0].pts {
            return Err(invalid("start_pts is not the pts of the first GOP"));
        }
        let start = snap.start_pts as i128;
        let end = snap.end_pts;

        // Video samples: every sample of every GOP with pts < end_pts.
        let mut included: Vec<(usize, usize)> = Vec::new();
        let mut sizes = Vec::new();
        let mut times: Vec<i128> = Vec::new();
        let mut sync = Vec::new();
        for (g, gop) in snap.gops.iter().enumerate() {
            let n = gop.samples.iter().take_while(|s| s.pts < end).count();
            if n == 0 {
                break;
            }
            included.push((g, n));
            sync.push(sizes.len() as u32 + 1);
            let arena_len = data.len(Arena::Gop(g));
            for s in &gop.samples[..n] {
                check_sample(arena_len, s)?;
                sizes.push(s.len);
                times.push(to_ticks(s.pts as i128 - start, timescale));
            }
        }
        if sizes.is_empty() {
            return Err(Mp4Error::EmptySnapshot);
        }
        if sizes.len() > u32::MAX as usize - 1 {
            return Err(invalid("too many video samples"));
        }
        let mut durations = Vec::with_capacity(sizes.len());
        for pair in times.windows(2) {
            let d = pair[1] - pair[0];
            if d <= 0 {
                return Err(invalid("video pts not strictly increasing"));
            }
            durations.push(u32::try_from(d).map_err(|_| invalid("video pts gap too large"))?);
        }
        durations.push(VIDEO_FRAME_TICKS);
        let media_duration: u64 = durations.iter().map(|&d| u64::from(d)).sum();
        // round(media_duration * 48000 / timescale)
        let video_presentation = ((2 * media_duration as u128 * u128::from(MOVIE_TIMESCALE)
            + u128::from(timescale))
            / (2 * u128::from(timescale))) as u64;

        // Audio frames: start_pts - one frame <= pts < end_pts. The lower bound is compared in
        // 48 kHz samples (pts rounded to the nearest sample, as for the edit list): a frame's
        // pts is a truncated `sample_pts`, so a frame exactly one frame before the start lies a
        // fraction of a 100 ns unit below the exact boundary in `Hns`.
        let one_frame = -i128::from(AAC_FRAME_SAMPLES);
        let mut audio = Vec::with_capacity(AUDIO_TRACK_COUNT);
        for (k, t) in snap.audio.iter().enumerate() {
            if t.params.sample_rate != MOVIE_TIMESCALE {
                return Err(invalid(format!(
                    "audio track {k} has sample rate {} (only 48000 is supported)",
                    t.params.sample_rate
                )));
            }
            if t.params.asc.len() >= 1 << 20 {
                return Err(invalid("AudioSpecificConfig too long"));
            }
            let mut frames = Vec::new();
            for (c, chunk) in t.chunks.iter().enumerate() {
                let arena_len = data.len(Arena::Audio { track: k, chunk: c });
                for s in &chunk.samples {
                    let d = s.pts as i128 - start;
                    if to_ticks(d, MOVIE_TIMESCALE) >= one_frame && s.pts < end {
                        check_sample(arena_len, s)?;
                        frames.push((c, *s));
                    }
                }
            }
            if frames.len() > (u32::MAX / AAC_FRAME_SAMPLES) as usize {
                return Err(invalid("too many audio frames"));
            }
            let mut offset = match frames.first() {
                Some((_, s)) => i64::try_from(to_ticks(s.pts as i128 - start, MOVIE_TIMESCALE))
                    .map_err(|_| invalid("audio pts out of range"))?,
                None => 0,
            };
            let mut media_duration = frames.len() as u64 * u64::from(AAC_FRAME_SAMPLES);
            if offset < 0 && media_duration <= offset.unsigned_abs() {
                // Everything would be cut by the edit list: nothing of this track is audible.
                frames.clear();
                offset = 0;
                media_duration = 0;
            }
            let presentation = if offset < 0 {
                media_duration - offset.unsigned_abs()
            } else {
                media_duration + offset as u64
            };
            audio.push(AudioTrack {
                name: yoink_media::TrackId::ALL[k].name(),
                frames,
                chunk_counts: Vec::new(),
                chunk_offsets: Vec::new(),
                offset,
                media_duration,
                presentation,
            });
        }

        let mut video = VideoTrack {
            timescale,
            sizes,
            durations,
            sync,
            chunk_counts: Vec::with_capacity(included.len()),
            chunk_offsets: Vec::with_capacity(included.len()),
            media_duration,
            presentation: video_presentation,
        };

        // Interleave: per GOP one video chunk, then one chunk per audio track with the frames
        // whose pts falls in the GOP's span (open-ended for the first and last GOP).
        let mut segments = Vec::new();
        let mut pos: u64 = 0;
        let mut video_cursor = 0usize;
        let mut audio_cursor = [0usize; AUDIO_TRACK_COUNT];
        for (i, &(g, n)) in included.iter().enumerate() {
            video.chunk_offsets.push(pos);
            video.chunk_counts.push(n as u32);
            pos += video.sizes[video_cursor..video_cursor + n]
                .iter()
                .map(|&s| u64::from(s))
                .sum::<u64>();
            video_cursor += n;
            segments.push(Segment::Video { gop: g, count: n });
            let upper = included
                .get(i + 1)
                .map(|&(next, _)| snap.gops[next].samples[0].pts);
            for (k, track) in audio.iter_mut().enumerate() {
                let first = audio_cursor[k];
                let mut p = first;
                while p < track.frames.len() && upper.is_none_or(|u| track.frames[p].1.pts < u) {
                    p += 1;
                }
                if p > first {
                    track.chunk_offsets.push(pos);
                    track.chunk_counts.push((p - first) as u32);
                    pos += track.frames[first..p]
                        .iter()
                        .map(|(_, s)| u64::from(s.len))
                        .sum::<u64>();
                    segments.push(Segment::Audio {
                        track: k,
                        start: first,
                        end: p,
                    });
                }
                audio_cursor[k] = p;
            }
        }

        let movie_duration = audio
            .iter()
            .map(|t| t.presentation)
            .fold(video.presentation, u64::max);

        Ok(Plan {
            snap,
            video,
            audio,
            segments,
            payload_len: pos,
            movie_duration,
            header_len: 0,
        })
    }

    /// Builds everything before the `mdat` payload: `ftyp`, `moov`, `uuid` and the `mdat`
    /// header. Sets `header_len`.
    ///
    /// Writes `moov` once into a single pre-sized buffer and patches the chunk-offset entries
    /// (`stco` / `co64`) in place once `header_len` is known, only rebuilding if the file crosses
    /// `large_threshold` into 64-bit offsets.
    fn header(&mut self, meta_json: &str, large_threshold: u64) -> Result<Vec<u8>, Mp4Error> {
        if meta_json.len() > (u32::MAX as usize) - 64 {
            return Err(invalid("metadata JSON too large"));
        }
        let est_samples =
            self.video.sizes.len() + self.audio.iter().map(|t| t.frames.len()).sum::<usize>();
        let est_chunks = self.video.chunk_offsets.len()
            + self
                .audio
                .iter()
                .map(|t| t.chunk_offsets.len())
                .sum::<usize>();
        let est_cap = 2048 + meta_json.len() + est_samples * 4 + est_chunks * 8;

        let mut large = false;
        loop {
            let mut w = BoxWriter::with_capacity(est_cap);
            write_ftyp(&mut w);
            let mut patches = [(0usize, 0usize); 1 + AUDIO_TRACK_COUNT];
            w.bx(b"moov", |w| {
                mvhd(w, self.movie_duration);
                patches[0] = self.video_trak(w, large);
                for (k, t) in self.audio.iter().enumerate() {
                    patches[1 + k] = self.audio_trak(w, k, t, large);
                }
            });
            w.bx(b"uuid", |w| {
                w.bytes(&YOINK_META_UUID);
                w.bytes(meta_json.as_bytes());
            });
            let mdat_header = if large { 16u64 } else { 8u64 };
            let header_len = w.buf.len() as u64 + mdat_header;
            if !large && header_len + self.payload_len > large_threshold {
                large = true;
                continue;
            }
            if large {
                w.u32(1);
                w.bytes(b"mdat");
                w.u64(16 + self.payload_len);
            } else {
                w.u32((8 + self.payload_len) as u32);
                w.bytes(b"mdat");
            }
            debug_assert_eq!(w.buf.len() as u64, header_len);
            patch_chunk_offsets(
                &mut w.buf,
                patches[0],
                &self.video.chunk_offsets,
                header_len,
                large,
            );
            for (k, t) in self.audio.iter().enumerate() {
                patch_chunk_offsets(
                    &mut w.buf,
                    patches[1 + k],
                    &t.chunk_offsets,
                    header_len,
                    large,
                );
            }
            self.header_len = header_len;
            return Ok(w.buf);
        }
    }

    fn video_trak(&self, w: &mut BoxWriter, large: bool) -> (usize, usize) {
        let v = &self.video;
        let p = &self.snap.video;
        let mut patch = (0, 0);
        w.bx(b"trak", |w| {
            tkhd(w, 3, 1, v.presentation, 0, 0, p.width, p.height);
            w.bx(b"mdia", |w| {
                mdhd(w, v.timescale, v.media_duration);
                hdlr(w, b"vide", "Video");
                w.bx(b"minf", |w| {
                    w.full(b"vmhd", 0, 1, |w| w.zeros(8));
                    dinf(w);
                    w.bx(b"stbl", |w| {
                        w.full(b"stsd", 0, 0, |w| {
                            w.u32(1);
                            avc1(w, p);
                        });
                        stts(w, &run_lengths(&v.durations));
                        w.full(b"stss", 0, 0, |w| {
                            w.u32(v.sync.len() as u32);
                            for &s in &v.sync {
                                w.u32(s);
                            }
                        });
                        stsc(w, &v.chunk_counts);
                        stsz(w, v.sizes.iter().copied(), v.sizes.len());
                        patch = chunk_offsets_placeholder(w, v.chunk_offsets.len(), large);
                    });
                });
            });
        });
        patch
    }

    fn audio_trak(
        &self,
        w: &mut BoxWriter,
        k: usize,
        t: &AudioTrack,
        large: bool,
    ) -> (usize, usize) {
        let params = &self.snap.audio[k].params;
        let flags = if k == 0 { 3 } else { 2 };
        let mut patch = (0, 0);
        w.bx(b"trak", |w| {
            tkhd(w, flags, 2 + k as u32, t.presentation, 1, 0x0100, 0, 0);
            let edits = t.edits();
            if !edits.is_empty() {
                w.bx(b"edts", |w| elst(w, &edits));
            }
            w.bx(b"mdia", |w| {
                mdhd(w, MOVIE_TIMESCALE, t.media_duration);
                hdlr(w, b"soun", t.name);
                w.bx(b"minf", |w| {
                    w.full(b"smhd", 0, 0, |w| w.zeros(4));
                    dinf(w);
                    w.bx(b"stbl", |w| {
                        w.full(b"stsd", 0, 0, |w| {
                            w.u32(1);
                            mp4a(w, params);
                        });
                        let runs = if t.frames.is_empty() {
                            Vec::new()
                        } else {
                            vec![(t.frames.len() as u32, AAC_FRAME_SAMPLES)]
                        };
                        stts(w, &runs);
                        stsc(w, &t.chunk_counts);
                        stsz(w, t.frames.iter().map(|(_, s)| s.len), t.frames.len());
                        patch = chunk_offsets_placeholder(w, t.chunk_offsets.len(), large);
                    });
                });
            });
            w.bx(b"udta", |w| w.bx(b"name", |w| w.bytes(t.name.as_bytes())));
        });
        patch
    }

    /// Streams the sample bytes in chunk order straight from `data`, coalescing contiguous
    /// samples within each arena into a single copy.
    fn write_payload<D: SampleData, W: Write>(&self, data: &D, w: &mut W) -> Result<(), Mp4Error> {
        for seg in &self.segments {
            match *seg {
                Segment::Video { gop, count } => {
                    let samples = &self.snap.gops[gop].samples[..count];
                    let mut i = 0;
                    while i < samples.len() {
                        let first = &samples[i];
                        let run_start = first.offset as usize;
                        let mut run_end = run_start
                            .checked_add(first.len as usize)
                            .ok_or_else(|| invalid("sample offset overflow"))?;
                        i += 1;
                        while i < samples.len() && samples[i].offset as usize == run_end {
                            run_end = run_end
                                .checked_add(samples[i].len as usize)
                                .ok_or_else(|| invalid("sample offset overflow"))?;
                            i += 1;
                        }
                        data.copy(Arena::Gop(gop), run_start, run_end, w)?;
                    }
                }
                Segment::Audio { track, start, end } => {
                    let frames = &self.audio[track].frames[start..end];
                    let mut i = 0;
                    while i < frames.len() {
                        let (chunk, first) = frames[i];
                        let run_start = first.offset as usize;
                        let mut run_end = run_start
                            .checked_add(first.len as usize)
                            .ok_or_else(|| invalid("sample offset overflow"))?;
                        i += 1;
                        while i < frames.len()
                            && frames[i].0 == chunk
                            && frames[i].1.offset as usize == run_end
                        {
                            run_end = run_end
                                .checked_add(frames[i].1.len as usize)
                                .ok_or_else(|| invalid("sample offset overflow"))?;
                            i += 1;
                        }
                        data.copy(Arena::Audio { track, chunk }, run_start, run_end, w)?;
                    }
                }
            }
        }
        Ok(())
    }
}

fn write_ftyp(w: &mut BoxWriter) {
    w.bx(b"ftyp", |w| {
        w.bytes(b"isom");
        w.u32(512);
        for b in [b"isom", b"iso2", b"avc1", b"mp41"] {
            w.bytes(b);
        }
    });
}

fn matrix(w: &mut BoxWriter) {
    for m in MATRIX {
        w.u32(m);
    }
}

fn mvhd(w: &mut BoxWriter, duration: u64) {
    let v1 = duration > u64::from(u32::MAX);
    w.full(b"mvhd", u8::from(v1), 0, |w| {
        if v1 {
            w.zeros(16);
            w.u32(MOVIE_TIMESCALE);
            w.u64(duration);
        } else {
            w.zeros(8);
            w.u32(MOVIE_TIMESCALE);
            w.u32(duration as u32);
        }
        w.u32(0x0001_0000); // rate 1.0
        w.u16(0x0100); // volume 1.0
        w.zeros(10);
        matrix(w);
        w.zeros(24);
        w.u32(5); // next_track_ID
    });
}

#[allow(clippy::too_many_arguments)]
fn tkhd(
    w: &mut BoxWriter,
    flags: u32,
    track_id: u32,
    duration: u64,
    alternate_group: u16,
    volume: u16,
    width: u32,
    height: u32,
) {
    let v1 = duration > u64::from(u32::MAX);
    w.full(b"tkhd", u8::from(v1), flags, |w| {
        if v1 {
            w.zeros(16);
            w.u32(track_id);
            w.u32(0);
            w.u64(duration);
        } else {
            w.zeros(8);
            w.u32(track_id);
            w.u32(0);
            w.u32(duration as u32);
        }
        w.zeros(8);
        w.u16(0); // layer
        w.u16(alternate_group);
        w.u16(volume);
        w.u16(0);
        matrix(w);
        w.u32(width << 16);
        w.u32(height << 16);
    });
}

fn mdhd(w: &mut BoxWriter, timescale: u32, duration: u64) {
    let v1 = duration > u64::from(u32::MAX);
    w.full(b"mdhd", u8::from(v1), 0, |w| {
        if v1 {
            w.zeros(16);
            w.u32(timescale);
            w.u64(duration);
        } else {
            w.zeros(8);
            w.u32(timescale);
            w.u32(duration as u32);
        }
        w.u16(LANGUAGE_UND);
        w.u16(0);
    });
}

fn hdlr(w: &mut BoxWriter, handler: &[u8; 4], name: &str) {
    w.full(b"hdlr", 0, 0, |w| {
        w.u32(0);
        w.bytes(handler);
        w.zeros(12);
        w.bytes(name.as_bytes());
        w.u8(0);
    });
}

fn dinf(w: &mut BoxWriter) {
    w.bx(b"dinf", |w| {
        w.full(b"dref", 0, 0, |w| {
            w.u32(1);
            w.full(b"url ", 0, 1, |_| {}); // self-contained
        });
    });
}

fn avc1(w: &mut BoxWriter, p: &yoink_media::VideoParams) {
    w.bx(b"avc1", |w| {
        w.zeros(6);
        w.u16(1); // data_reference_index
        w.zeros(16);
        w.u16(p.width as u16);
        w.u16(p.height as u16);
        w.u32(0x0048_0000); // 72 dpi
        w.u32(0x0048_0000);
        w.u32(0);
        w.u16(1); // frame_count
        w.zeros(32); // compressorname
        w.u16(0x0018); // depth
        w.u16(0xffff); // pre_defined = -1
        w.bx(b"avcC", |w| {
            w.u8(1);
            w.bytes(&p.sps[1..4]);
            w.u8(0xfc | 3); // lengthSizeMinusOne = 3
            w.u8(0xe0 | 1); // one SPS
            w.u16(p.sps.len() as u16);
            w.bytes(&p.sps);
            w.u8(1); // one PPS
            w.u16(p.pps.len() as u16);
            w.bytes(&p.pps);
            if matches!(p.sps[1], 100 | 110 | 122 | 144) {
                w.u8(0xfc | 1); // chroma_format 4:2:0
                w.u8(0xf8); // bit_depth_luma_minus8 = 0
                w.u8(0xf8); // bit_depth_chroma_minus8 = 0
                w.u8(0); // numOfSequenceParameterSetExt
            }
        });
        w.bx(b"colr", |w| {
            w.bytes(b"nclx");
            w.u16(1); // BT.709 primaries
            w.u16(1); // BT.709 transfer
            w.u16(1); // BT.709 matrix
            w.u8(0); // limited range
        });
    });
}

fn mp4a(w: &mut BoxWriter, p: &yoink_media::AudioParams) {
    w.bx(b"mp4a", |w| {
        w.zeros(6);
        w.u16(1); // data_reference_index
        w.zeros(8);
        w.u16(p.channels);
        w.u16(16); // sample size
        w.u16(0);
        w.u16(0);
        w.u32(MOVIE_TIMESCALE << 16);
        w.full(b"esds", 0, 0, |w| {
            w.descriptor(3, |w| {
                w.u16(0); // ES_ID
                w.u8(0); // no stream dependence, URL or OCR
                w.descriptor(4, |w| {
                    w.u8(0x40); // MPEG-4 Audio
                    w.u8(0x05 << 2 | 1); // AudioStream, upstream 0, reserved 1
                    w.u24((p.bitrate_bps / 8).min(0x00ff_ffff));
                    w.u32(p.bitrate_bps);
                    w.u32(p.bitrate_bps);
                    w.descriptor(5, |w| w.bytes(&p.asc));
                });
                w.descriptor(6, |w| w.u8(2)); // SLConfig predefined = MP4
            });
        });
    });
}

fn run_lengths(values: &[u32]) -> Vec<(u32, u32)> {
    let mut runs: Vec<(u32, u32)> = Vec::new();
    for &v in values {
        match runs.last_mut() {
            Some((count, delta)) if *delta == v => *count += 1,
            _ => runs.push((1, v)),
        }
    }
    runs
}

fn stts(w: &mut BoxWriter, runs: &[(u32, u32)]) {
    w.full(b"stts", 0, 0, |w| {
        w.u32(runs.len() as u32);
        for &(count, delta) in runs {
            w.u32(count);
            w.u32(delta);
        }
    });
}

fn stsc(w: &mut BoxWriter, chunk_counts: &[u32]) {
    let mut entries: Vec<(u32, u32)> = Vec::new();
    for (i, &n) in chunk_counts.iter().enumerate() {
        if entries.last().is_none_or(|&(_, last)| last != n) {
            entries.push((i as u32 + 1, n));
        }
    }
    w.full(b"stsc", 0, 0, |w| {
        w.u32(entries.len() as u32);
        for (first_chunk, n) in entries {
            w.u32(first_chunk);
            w.u32(n);
            w.u32(1); // sample_description_index
        }
    });
}

fn stsz(w: &mut BoxWriter, sizes: impl Iterator<Item = u32>, count: usize) {
    w.full(b"stsz", 0, 0, |w| {
        w.u32(0); // sizes follow
        w.u32(count as u32);
        for s in sizes {
            w.u32(s);
        }
    });
}

fn chunk_offsets_placeholder(w: &mut BoxWriter, count: usize, large: bool) -> (usize, usize) {
    let mut start = 0usize;
    let tag = if large { b"co64" } else { b"stco" };
    let entry_bytes = if large { 8 } else { 4 };
    w.full(tag, 0, 0, |w| {
        w.u32(count as u32);
        start = w.buf.len();
        w.zeros(count * entry_bytes);
    });
    (start, count)
}

fn patch_chunk_offsets(
    buf: &mut [u8],
    (start, count): (usize, usize),
    offsets: &[u64],
    base: u64,
    large: bool,
) {
    debug_assert_eq!(count, offsets.len());
    if large {
        for (i, &o) in offsets.iter().enumerate() {
            let p = start + i * 8;
            buf[p..p + 8].copy_from_slice(&(base + o).to_be_bytes());
        }
    } else {
        for (i, &o) in offsets.iter().enumerate() {
            let p = start + i * 4;
            buf[p..p + 4].copy_from_slice(&((base + o) as u32).to_be_bytes());
        }
    }
}

fn elst(w: &mut BoxWriter, edits: &[(u64, i64)]) {
    let v1 = edits
        .iter()
        .any(|&(d, t)| d > u64::from(u32::MAX) || i32::try_from(t).is_err());
    w.full(b"elst", u8::from(v1), 0, |w| {
        w.u32(edits.len() as u32);
        for &(duration, media_time) in edits {
            if v1 {
                w.u64(duration);
                w.i64(media_time);
            } else {
                w.u32(duration as u32);
                w.i32(media_time as i32);
            }
            w.u16(1); // media_rate_integer
            w.u16(0); // media_rate_fraction
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::read_clip_info;
    use crate::reader::read_clip_info_from;
    use crate::test_util::*;
    use crate::{ClipInfo, TrackKind};
    use std::sync::Arc;
    use yoink_media::{AudioChunk, Gop, sample_pts};

    const META: &str = r#"{"app":"Yoink","game":{"name":"Café ☕"},"n":1}"#;

    fn write(snap: &ClipSnapshot) -> (Vec<u8>, WriteReport) {
        let mut buf = Vec::new();
        let report = write_clip(snap, META, &mut buf).unwrap();
        assert_eq!(report.bytes, buf.len() as u64);
        (buf, report)
    }

    fn read(buf: &[u8]) -> ClipInfo {
        read_clip_info_from(&mut std::io::Cursor::new(buf), buf.len() as u64).unwrap()
    }

    fn approx(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    /// Every sample of every track is where the tables say, the chunks tile `mdat` exactly in
    /// the interleaving order, and the bytes are the snapshot's.
    fn check_bytes(snap: &ClipSnapshot, file: &[u8]) {
        let (top, traks) = inspect(file);
        let names: Vec<[u8; 4]> = top.iter().map(|b| b.0).collect();
        assert_eq!(names, [*b"ftyp", *b"moov", *b"uuid", *b"mdat"]);
        let (_, mstart, mh, msize) = top[3];
        assert_eq!(mstart + msize, file.len());
        assert_eq!(traks.len(), 4);

        let mut expected: Vec<Vec<Vec<u8>>> = vec![expected_video(snap)];
        for k in 0..3 {
            expected.push(expected_audio(snap, k).into_iter().map(|f| f.1).collect());
        }
        // (offset, len, track) of every chunk.
        let mut chunks = Vec::new();
        for (t, trak) in traks.iter().enumerate() {
            assert_eq!(
                trak.sizes.len(),
                expected[t].len(),
                "track {t} sample count"
            );
            let pos = trak.sample_positions();
            for (i, sample) in expected[t].iter().enumerate() {
                assert_eq!(trak.sizes[i] as usize, sample.len());
                let p = pos[i] as usize;
                assert_eq!(
                    &file[p..p + sample.len()],
                    &sample[..],
                    "track {t} sample {i}"
                );
            }
            let mut s = 0usize;
            for (c, &off) in trak.offsets.iter().enumerate() {
                let per = trak
                    .stsc
                    .iter()
                    .rev()
                    .find(|e| e.0 <= c as u32 + 1)
                    .unwrap()
                    .1 as usize;
                let len: u64 = trak.sizes[s..s + per].iter().map(|&x| u64::from(x)).sum();
                chunks.push((off, len, t));
                s += per;
            }
        }
        chunks.sort();
        let mut pos = (mstart + mh) as u64;
        for &(off, len, _) in &chunks {
            assert_eq!(off, pos, "chunks tile mdat");
            pos += len;
        }
        assert_eq!(pos as usize, file.len());
        // Concatenation of the samples in chunk order is the mdat payload.
        let mut concat = Vec::new();
        let mut cursors = [0usize; 4];
        for &(_, _, t) in &chunks {
            let mut len = 0u64;
            let target = chunks
                .iter()
                .find(|c| c.2 == t && c.0 as usize == mh + mstart + concat.len())
                .unwrap()
                .1;
            while len < target {
                let sample = &expected[t][cursors[t]];
                concat.extend_from_slice(sample);
                len += sample.len() as u64;
                cursors[t] += 1;
            }
        }
        assert_eq!(&file[mstart + mh..], &concat[..]);
        // Interleaving: each video chunk is followed by the audio chunks of its GOP.
        let order: Vec<usize> = chunks.iter().map(|c| c.2).collect();
        assert_eq!(order[0], 0);
        for w in order.windows(2) {
            assert!(w[1] == 0 || w[1] > w[0], "chunk order {order:?}");
        }
    }

    #[test]
    fn synthetic_round_trip() {
        let snap = Synth::default().build();
        let (buf, report) = write(&snap);
        check_bytes(&snap, &buf);

        // The same bytes through a file, then the reader on the file.
        let dir = TempDir::new("rt");
        let path = dir.0.join("clip.mp4");
        let f = std::fs::File::create(&path).unwrap();
        let file_report = write_clip(&snap, META, f).unwrap();
        assert_eq!(file_report, report);
        assert_eq!(std::fs::read(&path).unwrap(), buf);
        let info = read_clip_info(&path).unwrap();
        assert_eq!(info, read(&buf));

        assert_eq!(info.meta_json.as_deref(), Some(META));
        assert!(approx(info.fps, 60.0), "fps {}", info.fps);
        assert!(approx(info.duration_s, 3.0));
        assert_eq!(info.keyframe_times_s.len(), 3);
        for (i, &t) in info.keyframe_times_s.iter().enumerate() {
            assert!(approx(t, i as f64), "keyframe {i} at {t}");
        }

        let video_bytes: u64 = expected_video(&snap).iter().map(|s| s.len() as u64).sum();
        let v = &info.tracks[0];
        assert_eq!(v.kind, TrackKind::Video);
        assert_eq!(v.codec, "avc1");
        assert_eq!(v.name, "Video");
        assert_eq!(v.timescale, 60_000);
        assert_eq!((v.width, v.height), (1920, 1080));
        assert_eq!(v.sample_count, 180);
        assert_eq!(v.bytes, video_bytes);
        assert!(v.enabled);
        assert!(approx(v.duration_s, 3.0));
        assert!(approx(v.start_offset_s, 0.0));
        assert_eq!(report.video_samples, 180);

        let names = ["Game", "Comms", "Mic"];
        let offsets = [-1000i64, 0, 480];
        let frames = [142u32, 141, 141];
        for k in 0..3 {
            let t = &info.tracks[k + 1];
            let exp = expected_audio(&snap, k);
            assert_eq!(exp.len() as u32, frames[k]);
            assert_eq!(
                yoink_media::pts_to_sample(exp[0].0 - snap.start_pts),
                offsets[k],
                "synthetic first frame"
            );
            assert_eq!(t.kind, TrackKind::Audio);
            assert_eq!(t.codec, "mp4a");
            assert_eq!(t.name, names[k]);
            assert_eq!(t.timescale, 48_000);
            assert_eq!((t.width, t.height), (0, 0));
            assert_eq!(t.sample_count, frames[k]);
            assert_eq!(report.audio_frames[k], frames[k]);
            assert_eq!(t.bytes, exp.iter().map(|f| f.1.len() as u64).sum::<u64>());
            assert_eq!(t.enabled, k == 0);
            assert!(
                approx(t.start_offset_s, offsets[k] as f64 / 48_000.0),
                "{} start {}",
                names[k],
                t.start_offset_s
            );
            let media = i64::from(frames[k]) * 1024;
            let shown = if offsets[k] < 0 {
                media + offsets[k]
            } else {
                media
            };
            assert!(approx(t.duration_s, shown as f64 / 48_000.0));
        }
        // Movie duration: the Mic track ends latest (480 + 141 * 1024 samples).
        assert_eq!(report.duration, (480 + 141 * 1024) * HNS_PER_SEC / 48_000);

        // Raw structure.
        let (_, traks) = inspect(&buf);
        assert_eq!(
            traks.iter().map(|t| t.tkhd_flags).collect::<Vec<_>>(),
            [3, 3, 2, 2]
        );
        assert_eq!(
            traks.iter().map(|t| t.alternate_group).collect::<Vec<_>>(),
            [0, 1, 1, 1]
        );
        assert_eq!(
            traks.iter().map(|t| t.volume).collect::<Vec<_>>(),
            [0, 0x100, 0x100, 0x100]
        );
        assert_eq!(
            traks.iter().map(|t| t.handler).collect::<Vec<_>>(),
            [*b"vide", *b"soun", *b"soun", *b"soun"]
        );
        assert_eq!(traks[0].udta_name, None);
        for k in 0..3 {
            assert_eq!(traks[k + 1].udta_name.as_deref(), Some(names[k].as_bytes()));
            assert_eq!(traks[k + 1].stts, [(frames[k], 1024)]);
            assert!(traks[k + 1].stss.is_empty());
        }
        assert_eq!(traks[0].stts, [(180, 1000)]);
        assert_eq!(traks[0].stss, [1, 61, 121]);
        assert_eq!(traks[0].stsc, [(1, 60, 1)]);
        assert!(traks.iter().all(|t| !t.co64));
        assert_eq!(traks[1].elst, [(142 * 1024 - 1000, 1000)]);
        assert!(traks[2].elst.is_empty());
        assert_eq!(traks[3].elst, [(480, -1), (141 * 1024, 0)]);
        // Audio chunks follow the GOP spans: Comms frames at 0..=58 fall in the first second.
        assert_eq!(traks[2].stsc[0], (1, 47, 1));
        assert_eq!(traks[2].offsets.len(), 3);
    }

    #[test]
    fn sample_entries() {
        let snap = Synth::default().build();
        let (buf, _) = write(&snap);
        let (top, traks) = inspect(&buf);
        assert_eq!(&buf[..32], b"\0\0\0\x20ftypisom\0\0\x02\0isomiso2avc1mp41");
        let _ = top;
        let mut avcc = vec![1, 0x64, 0x00, 0x28, 0xff, 0xe1, 0, SPS.len() as u8];
        avcc.extend_from_slice(SPS);
        avcc.extend_from_slice(&[1, 0, PPS.len() as u8]);
        avcc.extend_from_slice(PPS);
        avcc.extend_from_slice(&[0xfd, 0xf8, 0xf8, 0]);
        let stsd = &traks[0].stsd;
        assert_eq!(&stsd[..8], &[0, 0, 0, 0, 0, 0, 0, 1]);
        let avc1 = crate::boxes::find(&stsd[8..], b"avc1").unwrap().unwrap();
        assert_eq!(u16::from_be_bytes([avc1[24], avc1[25]]), 1920);
        assert_eq!(u16::from_be_bytes([avc1[26], avc1[27]]), 1080);
        assert_eq!(&avc1[74..78], &[0, 0x18, 0xff, 0xff]);
        let inner = &avc1[78..];
        assert_eq!(
            crate::boxes::find(inner, b"avcC").unwrap().unwrap(),
            &avcc[..]
        );
        assert_eq!(
            crate::boxes::find(inner, b"colr").unwrap().unwrap(),
            b"nclx\0\x01\0\x01\0\x01\0"
        );
        let mp4a = crate::boxes::find(&traks[1].stsd[8..], b"mp4a")
            .unwrap()
            .unwrap();
        assert_eq!(u16::from_be_bytes([mp4a[16], mp4a[17]]), 2);
        assert_eq!(u16::from_be_bytes([mp4a[18], mp4a[19]]), 16);
        assert_eq!(&mp4a[24..28], &[0xbb, 0x80, 0, 0]);
        let esds = crate::boxes::find(&mp4a[28..], b"esds").unwrap().unwrap();
        let mut expected = vec![0, 0, 0, 0, 3, 25, 0, 0, 0, 4, 17, 0x40, 0x15];
        expected.extend_from_slice(&[0, 0x4e, 0x20]); // 20000 bytes
        expected.extend_from_slice(&160_000u32.to_be_bytes());
        expected.extend_from_slice(&160_000u32.to_be_bytes());
        expected.extend_from_slice(&[5, 2, 0x11, 0x90, 6, 1, 2]);
        assert_eq!(esds, &expected[..]);
    }

    #[test]
    fn end_pts_inside_last_gop() {
        let mut snap = Synth::default().build();
        snap.end_pts = video_pts(150);
        let (buf, report) = write(&snap);
        check_bytes(&snap, &buf);
        assert_eq!(report.video_samples, 150);
        let info = read(&buf);
        assert!(approx(info.duration_s, 2.5));
        assert_eq!(info.tracks[0].sample_count, 150);
        assert_eq!(info.keyframe_times_s, [0.0, 1.0, 2.0]);
        let (_, traks) = inspect(&buf);
        assert_eq!(traks[0].stsc, [(1, 60, 1), (3, 30, 1)]);
        for k in 0..3 {
            assert_eq!(
                report.audio_frames[k] as usize,
                expected_audio(&snap, k).len()
            );
            assert!(info.tracks[k + 1].duration_s < 2.53);
            assert!(info.tracks[k + 1].duration_s > 2.47);
        }
    }

    #[test]
    fn skipped_slot_is_a_longer_sample() {
        let snap = Synth {
            skip_slots: vec![10],
            ..Synth::default()
        }
        .build();
        let (buf, report) = write(&snap);
        check_bytes(&snap, &buf);
        assert_eq!(report.video_samples, 179);
        let (_, traks) = inspect(&buf);
        assert_eq!(traks[0].stts, [(9, 1000), (1, 2000), (169, 1000)]);
        let info = read(&buf);
        assert!(approx(info.duration_s, 3.0));
        assert_eq!(info.tracks[0].sample_count, 179);
        assert!(approx(info.fps, 179.0 / 3.0));
    }

    #[test]
    fn audio_track_without_frames() {
        let mut snap = Synth {
            audio_offsets: [Some(0), None, Some(0)],
            ..Synth::default()
        }
        .build();
        // Mic: a single frame ending exactly at the clip start is nothing to play.
        let one = sample_pts(1024);
        snap.audio[2].chunks = vec![Arc::new(AudioChunk {
            samples: vec![SampleRef {
                pts: snap.start_pts - one,
                offset: 0,
                len: 3,
            }],
            data: vec![1, 2, 3],
        })];
        let (buf, report) = write(&snap);
        check_bytes(&snap, &buf);
        assert_eq!(report.audio_frames, [141, 0, 0]);
        let info = read(&buf);
        assert_eq!(info.tracks.len(), 4);
        for k in [2, 3] {
            let t = &info.tracks[k];
            assert_eq!(t.codec, "mp4a");
            assert_eq!(t.sample_count, 0);
            assert_eq!(t.bytes, 0);
            assert_eq!(t.duration_s, 0.0);
            assert_eq!(t.start_offset_s, 0.0);
        }
        let (_, traks) = inspect(&buf);
        for t in &traks[2..] {
            assert!(t.elst.is_empty() && t.stts.is_empty() && t.offsets.is_empty());
            assert!(t.stsc.is_empty() && t.sizes.is_empty());
        }
    }

    #[test]
    fn single_gop() {
        let snap = Synth {
            gops: 1,
            ..Synth::default()
        }
        .build();
        let (buf, report) = write(&snap);
        check_bytes(&snap, &buf);
        assert_eq!(report.video_samples, 60);
        let (_, traks) = inspect(&buf);
        for t in &traks {
            assert_eq!(t.offsets.len(), 1);
        }
        assert_eq!(traks[0].stss, [1]);
        let info = read(&buf);
        assert!(approx(info.duration_s, 1.0));
        assert_eq!(info.keyframe_times_s, [0.0]);
    }

    #[test]
    fn forced_64_bit_offsets() {
        let snap = Synth::default().build();
        let (small, _) = write(&snap);
        let mut big = Vec::new();
        let report = write_clip_with_threshold(&snap, META, &mut big, 0).unwrap();
        assert_eq!(report.bytes, big.len() as u64);
        check_bytes(&snap, &big);
        let (top, traks) = inspect(&big);
        assert_eq!(&top[3].0, b"mdat");
        assert_eq!(top[3].2, 16);
        assert_eq!(&big[top[3].1..top[3].1 + 4], &[0, 0, 0, 1]);
        assert!(traks.iter().all(|t| t.co64 || t.offsets.is_empty()));
        assert_eq!(read(&big), read(&small));
        // The threshold is inclusive of the file size.
        let mut exact = Vec::new();
        write_clip_with_threshold(&snap, META, &mut exact, small.len() as u64).unwrap();
        assert_eq!(exact, small);
    }

    #[test]
    fn reader_survives_truncation_and_corruption() {
        let snap = Synth::default().build();
        let (buf, _) = write(&snap);
        let (top, _) = inspect(&buf);
        let boundaries = [top[1].1 + top[1].3, top[2].1 + top[2].3];
        let header_end = top[3].1 + 16;
        let mut len = 0;
        while len < buf.len() {
            let r = read_clip_info_from(&mut std::io::Cursor::new(&buf[..len]), len as u64);
            if boundaries.contains(&len) {
                assert!(r.is_ok(), "cut at box boundary {len}");
            } else {
                assert!(r.is_err(), "cut at {len} should fail");
            }
            len += if len < header_end { 1 } else { 97 };
        }
        // Deterministic byte corruption inside moov: errors or values, never panics.
        let (_, ms, _, msz) = top[1];
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        for _ in 0..3000 {
            let mut bad = buf[..ms + msz].to_vec();
            for _ in 0..4 {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let at = ms + (seed as usize % msz);
                bad[at] = (seed >> 32) as u8;
            }
            let _ = read_clip_info_from(&mut std::io::Cursor::new(&bad), bad.len() as u64);
        }
    }

    #[test]
    fn invalid_snapshots_are_errors() {
        let good = Synth::default().build();
        let fails = |snap: &ClipSnapshot| {
            let mut buf = Vec::new();
            let r = write_clip(snap, META, &mut buf);
            assert!(buf.is_empty(), "nothing is written on error");
            r.unwrap_err()
        };
        let mut s = good.clone();
        s.gops.clear();
        assert!(matches!(fails(&s), Mp4Error::EmptySnapshot));
        let mut s = good.clone();
        s.end_pts = s.start_pts;
        assert!(matches!(fails(&s), Mp4Error::EmptySnapshot));
        let mut s = good.clone();
        s.video.sps.truncate(3);
        assert!(matches!(fails(&s), Mp4Error::InvalidParameterSets(_)));
        let mut s = good.clone();
        s.video.pps.clear();
        assert!(matches!(fails(&s), Mp4Error::InvalidParameterSets(_)));
        let mut s = good.clone();
        s.video.fps = 0;
        assert!(matches!(fails(&s), Mp4Error::InvalidSnapshot(_)));
        let mut s = good.clone();
        s.gops.push(Arc::new(Gop {
            samples: vec![],
            data: vec![],
        }));
        assert!(matches!(fails(&s), Mp4Error::InvalidSnapshot(_)));
        // A sample outside its arena.
        let mut s = good.clone();
        let mut samples = s.gops[1].samples.clone();
        samples[3].len = 1 << 30;
        let data = s.gops[1].data.clone();
        s.gops[1] = Arc::new(Gop { samples, data });
        assert!(matches!(fails(&s), Mp4Error::InvalidSnapshot(_)));
        // An audio frame outside its arena.
        let mut s = good.clone();
        let c = &s.audio[1].chunks[0];
        let mut samples = c.samples.clone();
        samples[5].offset = u32::MAX;
        s.audio[1].chunks[0] = Arc::new(AudioChunk {
            samples,
            data: c.data.clone(),
        });
        assert!(matches!(fails(&s), Mp4Error::InvalidSnapshot(_)));
        // Video pts going backwards.
        let mut s = good.clone();
        let mut samples = s.gops[0].samples.clone();
        samples[5].pts = samples[4].pts;
        let data = s.gops[0].data.clone();
        s.gops[0] = Arc::new(Gop { samples, data });
        assert!(matches!(fails(&s), Mp4Error::InvalidSnapshot(_)));
        // start_pts not on the first IDR.
        let mut s = good.clone();
        s.start_pts += 1;
        assert!(matches!(fails(&s), Mp4Error::InvalidSnapshot(_)));
    }

    #[test]
    fn io_errors_propagate() {
        struct Broken;
        impl Write for Broken {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("disk full"))
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let snap = Synth::default().build();
        assert!(matches!(
            write_clip(&snap, META, Broken),
            Err(Mp4Error::Io(_))
        ));
    }
}

#[cfg(test)]
mod window_tests {
    use super::*;
    use crate::test_util::*;

    /// A frame exactly one frame before the clip start (its pts truncated to 100 ns, so a
    /// fraction below the exact boundary) is kept and skipped by the edit list.
    #[test]
    fn frame_one_before_start_is_kept() {
        let snap = Synth {
            audio_offsets: [Some(-1024), Some(-1), Some(1)],
            ..Synth::default()
        }
        .build();
        let first = &snap.audio[0].chunks[0].samples[2];
        assert!((first.pts - snap.start_pts) as i128 * 48_000 < -1024 * HNS_PER_SEC as i128);
        let mut buf = Vec::new();
        let report = write_clip(&snap, "{}", &mut buf).unwrap();
        assert_eq!(report.audio_frames, [142, 141, 141]);
        let (_, traks) = inspect(&buf);
        assert_eq!(traks[1].elst, [(142 * 1024 - 1024, 1024)]);
        assert_eq!(traks[2].elst, [(141 * 1024 - 1, 1)]);
        assert_eq!(traks[3].elst, [(1, -1), (141 * 1024, 0)]);
    }
}
