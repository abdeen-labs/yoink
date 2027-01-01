// SPDX-License-Identifier: MPL-2.0
// Copyright Abdeen Industries

//! Cutting a clip (architecture 10.1, D-65): a part of a Yoink clip becomes a clip of its own
//! with the same pictures and the same sound, copied and not encoded again.
//!
//! A picture of H.264 video can only be the first one when it is a sync sample, and a clip has
//! one about every second. The cut therefore starts at the last sync sample at or before the
//! time asked for, up to a second early. It ends exactly where it was asked to.
//!
//! A clip whose picture changes (a crop) gets a picture encoded again from the frames
//! [`frame_range`] names, which [`replace_video`] puts with the clip's own sound. Such a cut
//! starts exactly at the frame asked for.
//!
//! The clip's index is turned back into a [`ClipSnapshot`] without bytes, and [`crate::writer`]
//! writes that snapshot with the samples read straight from the source file, so memory use does
//! not grow with the clip.

use std::cell::RefCell;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::Arc;

use yoink_media::{
    AAC_FRAME_SAMPLES, AUDIO_SAMPLE_RATE, AudioChunk, AudioParams, AudioTrackSnapshot,
    ClipSnapshot, Gop, HNS_PER_SEC, Hns, SampleRef, TRACK_COUNT, VideoParams, sample_pts,
};

use crate::boxes::{Cursor, children, find};
use crate::reader::{parse_elst, parse_hdlr, parse_mdhd, parse_stbl, read_index};
use crate::writer::{Arena, LARGE_FILE_THRESHOLD, SampleData, write_clip_from};
use crate::{ClipInfo, Mp4Error, TrackKind, WriteReport};

/// Ticks of one video frame in a Yoink clip's video timescale (`fps * 1000`).
const VIDEO_FRAME_TICKS: u32 = 1000;
/// Times this close are the same: the page passes seconds as floating point, and times are
/// rounded to 100 ns.
const SAME_TIME: Hns = 10;
/// An end this close to the end of the clip is the end of the clip.
const END_TOLERANCE_S: f64 = 0.001;
/// Bytes read at once.
const COPY_BUF: usize = 1 << 20;

/// What [`cut_clip`] wrote.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CutReport {
    /// Where the cut starts in the source clip, in seconds: at or before the time asked for.
    pub start_s: f64,
    /// The new file.
    pub write: WriteReport,
}

/// The pictures of a part of a clip, for whoever encodes them again.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameRange {
    /// Pictures in the part.
    pub frames: usize,
    /// Time of the first picture, in seconds.
    pub start_s: f64,
    /// End of the part, in seconds.
    pub end_s: f64,
    /// Pictures per second of the clip.
    pub fps: u32,
}

/// The pictures in `in_s..out_s` of the Yoink clip at `input`, from the one on screen at `in_s`.
pub fn frame_range(input: &Path, in_s: f64, out_s: f64) -> Result<FrameRange, Mp4Error> {
    check_range(in_s, out_s)?;
    let source = Source::open(&mut File::open(input)?)?;
    let f = source.frames(in_s, out_s)?;
    let s = |t: Hns| t as f64 / HNS_PER_SEC as f64;
    Ok(FrameRange {
        frames: f.times.len(),
        start_s: s(f.times[0]),
        end_s: if f.end == Hns::MAX {
            source.duration_s
        } else {
            out_s
        },
        fps: source.video.fps,
    })
}

/// Writes the part `in_s..out_s` of the Yoink clip at `input` to `out` with the pictures of the
/// MP4 file `video` in place of its own, and the metadata `meta_json`. `video` holds one picture
/// for each of [`frame_range`]'s, in the same order; each gets the time of the one it replaces.
pub fn replace_video<W: Write>(
    input: &Path,
    video: &Path,
    in_s: f64,
    out_s: f64,
    meta_json: &str,
    out: W,
) -> Result<CutReport, Mp4Error> {
    replace_from(
        &mut File::open(input)?,
        &mut File::open(video)?,
        in_s,
        out_s,
        meta_json,
        out,
    )
}

fn replace_from<R: Read + Seek, W: Write>(
    r: &mut R,
    video: &mut R,
    in_s: f64,
    out_s: f64,
    meta_json: &str,
    out: W,
) -> Result<CutReport, Mp4Error> {
    check_range(in_s, out_s)?;
    let mut source = Source::open(r)?;
    let Frames { times, end } = source.frames(in_s, out_s)?;
    let (params, mut gops) = pictures(video)?;
    let count: usize = gops.iter().map(|g| g.samples.len()).sum();
    if count != times.len() {
        return Err(Mp4Error::InvalidSnapshot(format!(
            "{count} pictures to replace {}",
            times.len()
        )));
    }
    for (s, &t) in gops.iter_mut().flat_map(|g| &mut g.samples).zip(&times) {
        s.pts = t;
    }
    source.video = VideoParams {
        fps: source.video.fps,
        ..params
    };
    source.gops = gops;
    let (snapshot, mut data) = source.part(0, times[0], end, r);
    data.files.get_mut().pictures = Some(video);
    let write = write_clip_from(&snapshot, &data, meta_json, out, LARGE_FILE_THRESHOLD)?;
    Ok(CutReport {
        start_s: times[0] as f64 / HNS_PER_SEC as f64,
        write,
    })
}

fn check_range(in_s: f64, out_s: f64) -> Result<(), Mp4Error> {
    if in_s.is_finite() && out_s.is_finite() && in_s >= 0.0 && out_s > in_s {
        return Ok(());
    }
    Err(Mp4Error::InvalidSnapshot(format!(
        "bad range {in_s}..{out_s}"
    )))
}

fn to_hns(s: f64) -> Hns {
    (s * HNS_PER_SEC as f64).round() as Hns
}

/// The last of `keyframes` at or before `at`, else the first.
fn start_at(keyframes: impl Iterator<Item = Hns>, at: Hns) -> Option<(usize, Hns)> {
    let mut found = None;
    for (i, k) in keyframes.enumerate() {
        if found.is_some() && k > at.saturating_add(SAME_TIME) {
            break;
        }
        found = Some((i, k));
    }
    found
}

/// The part `[start, end)` in seconds that [`cut_clip`] keeps when asked for `in_s..out_s` of the
/// clip `info` describes.
pub fn cut_range(info: &ClipInfo, in_s: f64, out_s: f64) -> (f64, f64) {
    let start = start_at(
        info.keyframe_times_s.iter().map(|&k| to_hns(k)),
        to_hns(in_s),
    )
    .map_or(0.0, |(i, _)| info.keyframe_times_s[i]);
    let end = if out_s >= info.duration_s - END_TOLERANCE_S {
        info.duration_s
    } else {
        out_s
    };
    (start, end)
}

/// Writes the part `in_s..out_s` of the Yoink clip at `input` to `out` as a clip with the metadata
/// `meta_json`. `input` is only read.
///
/// `Unsupported` for a file that is not laid out like a clip Yoink records (one H.264 track
/// without reordered pictures and three 48 kHz AAC tracks).
pub fn cut_clip<W: Write>(
    input: &Path,
    in_s: f64,
    out_s: f64,
    meta_json: &str,
    out: W,
) -> Result<CutReport, Mp4Error> {
    cut_from(&mut File::open(input)?, in_s, out_s, meta_json, out)
}

fn cut_from<R: Read + Seek, W: Write>(
    r: &mut R,
    in_s: f64,
    out_s: f64,
    meta_json: &str,
    out: W,
) -> Result<CutReport, Mp4Error> {
    check_range(in_s, out_s)?;
    let source = Source::open(r)?;

    let (first, start) = start_at(source.gops.iter().map(|g| g.samples[0].pts), to_hns(in_s))
        .ok_or(Mp4Error::EmptySnapshot)?;
    let end = source.end_at(out_s);
    let (snapshot, data) = source.part(first, start, end, r);
    let write = write_clip_from(&snapshot, &data, meta_json, out, LARGE_FILE_THRESHOLD)?;
    Ok(CutReport {
        start_s: start as f64 / HNS_PER_SEC as f64,
        write,
    })
}

/// Samples that lie together in the file.
struct Span {
    /// File offset the sample offsets count from.
    base: u64,
    /// Bytes from `base` to the end of the last sample.
    len: u64,
    samples: Vec<SampleRef>,
}

/// The index of a Yoink clip.
struct Source {
    video: VideoParams,
    /// Seconds of video.
    duration_s: f64,
    gops: Vec<Span>,
    audio: [(AudioParams, Vec<Span>); TRACK_COUNT],
}

/// The pictures of a part of a clip.
struct Frames {
    /// When each picture of the part is shown; never empty.
    times: Vec<Hns>,
    /// End of the part.
    end: Hns,
}

/// The files a cut reads, and the buffer it copies through.
struct Files<'a, R> {
    source: &'a mut R,
    /// The file that holds the pictures, when it is not `source`.
    pictures: Option<&'a mut R>,
    buf: Vec<u8>,
}

/// The bytes of a cut, in the files they are read from.
struct FileData<'a, R> {
    files: RefCell<Files<'a, R>>,
    gops: Vec<(u64, u64)>,
    audio: [Vec<(u64, u64)>; TRACK_COUNT],
}

impl<R> FileData<'_, R> {
    fn span(&self, arena: Arena) -> (u64, u64) {
        match arena {
            Arena::Gop(g) => self.gops[g],
            Arena::Audio { track, chunk } => self.audio[track][chunk],
        }
    }
}

impl<R: Read + Seek> SampleData for FileData<'_, R> {
    fn len(&self, arena: Arena) -> u64 {
        self.span(arena).1
    }

    fn copy<W: Write>(
        &self,
        arena: Arena,
        start: usize,
        end: usize,
        w: &mut W,
    ) -> Result<(), Mp4Error> {
        let mut guard = self.files.borrow_mut();
        let Files {
            source,
            pictures,
            buf,
        } = &mut *guard;
        let file = match (arena, pictures) {
            (Arena::Gop(_), Some(p)) => p,
            _ => source,
        };
        file.seek(SeekFrom::Start(self.span(arena).0 + start as u64))?;
        let mut left = end - start;
        while left > 0 {
            let n = left.min(buf.len());
            file.read_exact(&mut buf[..n])?;
            w.write_all(&buf[..n])?;
            left -= n;
        }
        Ok(())
    }
}

fn unsupported(msg: impl Into<String>) -> Mp4Error {
    Mp4Error::Unsupported(msg.into())
}

fn malformed(msg: impl Into<String>) -> Mp4Error {
    Mp4Error::Malformed(msg.into())
}

/// The length of a file, leaving it at its start.
fn len_of<R: Seek>(r: &mut R) -> Result<u64, Mp4Error> {
    let len = r.seek(SeekFrom::End(0))?;
    r.rewind()?;
    Ok(len)
}

/// The parameters and the GOPs of the video track of an MP4 file, whatever else is in it.
fn pictures<R: Read + Seek>(r: &mut R) -> Result<(VideoParams, Vec<Span>), Mp4Error> {
    let len = len_of(r)?;
    let (moov, _) = read_index(r, len)?;
    for child in children(&moov) {
        let (typ, trak) = child?;
        if &typ != b"trak" {
            continue;
        }
        let t = Track::parse(trak, len)?;
        if t.kind == TrackKind::Video {
            let (params, _, gops) = t.video()?;
            return Ok((params, gops));
        }
    }
    Err(unsupported("no video track"))
}

impl Source {
    fn open<R: Read + Seek>(r: &mut R) -> Result<Source, Mp4Error> {
        let len = len_of(r)?;
        let (moov, _) = read_index(r, len)?;
        Source::parse(&moov, len)
    }

    /// Where a part that ends at `out_s` ends; `Hns::MAX` for the end of the clip.
    fn end_at(&self, out_s: f64) -> Hns {
        if out_s >= self.duration_s - END_TOLERANCE_S {
            Hns::MAX
        } else {
            // A picture that starts right at the end is not part of the cut.
            to_hns(out_s) - SAME_TIME
        }
    }

    /// The pictures in `in_s..out_s`, from the one on screen at `in_s`.
    fn frames(&self, in_s: f64, out_s: f64) -> Result<Frames, Mp4Error> {
        let at = to_hns(in_s);
        let all = || self.gops.iter().flat_map(|g| &g.samples).map(|s| s.pts);
        let (first, _) = start_at(all(), at).ok_or(Mp4Error::EmptySnapshot)?;
        let end = self.end_at(out_s);
        let times: Vec<Hns> = all().skip(first).take_while(|&t| t < end).collect();
        if times.is_empty() {
            return Err(Mp4Error::EmptySnapshot);
        }
        Ok(Frames { times, end })
    }

    fn parse(moov: &[u8], file_len: u64) -> Result<Source, Mp4Error> {
        let mut video = None;
        let mut audio = Vec::new();
        for child in children(moov) {
            let (typ, trak) = child?;
            if &typ != b"trak" {
                continue;
            }
            let t = Track::parse(trak, file_len)?;
            match t.kind {
                TrackKind::Video if video.is_none() => video = Some(t.video()?),
                TrackKind::Video => return Err(unsupported("more than one video track")),
                TrackKind::Audio => audio.push(t.audio()?),
            }
        }
        let (video, duration_s, gops) = video.ok_or_else(|| unsupported("no video track"))?;
        let audio = audio
            .try_into()
            .map_err(|a: Vec<_>| unsupported(format!("{} audio tracks", a.len())))?;
        Ok(Source {
            video,
            duration_s,
            gops,
            audio,
        })
    }

    /// The part from GOP `first`, which starts at `start`, to `end`: a snapshot whose arenas are
    /// empty, and where in `file` their bytes are.
    fn part<'a, R>(
        self,
        first: usize,
        start: Hns,
        end: Hns,
        file: &'a mut R,
    ) -> (ClipSnapshot, FileData<'a, R>) {
        let mut data = FileData {
            files: RefCell::new(Files {
                source: file,
                pictures: None,
                buf: vec![0; COPY_BUF],
            }),
            gops: Vec::new(),
            audio: Default::default(),
        };
        let mut gops = Vec::new();
        for g in self.gops.into_iter().skip(first) {
            if g.samples[0].pts >= end {
                break;
            }
            data.gops.push((g.base, g.len));
            gops.push(Arc::new(Gop {
                samples: g.samples,
                data: Vec::new(),
            }));
        }
        let mut k = 0;
        let audio = self.audio.map(|(params, spans)| {
            let mut chunks = Vec::new();
            for s in spans {
                data.audio[k].push((s.base, s.len));
                chunks.push(Arc::new(AudioChunk {
                    samples: s.samples,
                    data: Vec::new(),
                }));
            }
            k += 1;
            AudioTrackSnapshot { params, chunks }
        });
        let frame_duration = HNS_PER_SEC / Hns::from(self.video.fps);
        let snapshot = ClipSnapshot {
            video: self.video,
            gops,
            audio,
            start_pts: start,
            end_pts: end,
            frame_duration,
        };
        (snapshot, data)
    }
}

/// One `trak`, with where each of its samples is.
struct Track<'a> {
    kind: TrackKind,
    timescale: u32,
    /// The first sample entry.
    entry: ([u8; 4], &'a [u8]),
    stts: Vec<(u32, u32)>,
    ctts: Vec<(u32, i32)>,
    stss: Option<Vec<u32>>,
    edits: Vec<(u64, i64)>,
    /// `(file offset, size)` of every sample.
    samples: Vec<(u64, u32)>,
    /// Samples in each chunk.
    chunks: Vec<u32>,
}

impl<'a> Track<'a> {
    fn parse(trak: &'a [u8], file_len: u64) -> Result<Track<'a>, Mp4Error> {
        let need = |parent: &'a [u8], typ: &[u8; 4]| -> Result<&'a [u8], Mp4Error> {
            find(parent, typ)?
                .ok_or_else(|| malformed(format!("no `{}` box", String::from_utf8_lossy(typ))))
        };
        let mdia = need(trak, b"mdia")?;
        let kind = match &parse_hdlr(need(mdia, b"hdlr")?)?.0 {
            b"vide" => TrackKind::Video,
            b"soun" => TrackKind::Audio,
            _ => return Err(unsupported("a track that is neither video nor audio")),
        };
        let (timescale, _) = parse_mdhd(need(mdia, b"mdhd")?)?;
        let stbl = need(need(mdia, b"minf")?, b"stbl")?;
        let tables = parse_stbl(stbl, kind)?;
        let edits = match find(trak, b"edts")? {
            Some(e) => find(e, b"elst")?
                .map(parse_elst)
                .transpose()?
                .unwrap_or_default(),
            None => Vec::new(),
        };

        let mut c = Cursor::new(need(stbl, b"stsd")?, "stsd");
        c.version_flags()?;
        c.u32()?;
        let entry = children(c.rest())
            .next()
            .ok_or_else(|| malformed("no sample entry"))??;

        let sizes = parse_sizes(need(stbl, b"stsz")?)?;
        let offsets = match find(stbl, b"stco")? {
            Some(d) => parse_offsets(d, false)?,
            None => parse_offsets(need(stbl, b"co64")?, true)?,
        };
        let chunks = parse_chunks(need(stbl, b"stsc")?, offsets.len())?;
        let mut samples = Vec::with_capacity(sizes.len());
        for (&n, &offset) in chunks.iter().zip(&offsets) {
            let mut pos = offset;
            for _ in 0..n {
                let &size = sizes
                    .get(samples.len())
                    .ok_or_else(|| malformed("more samples in chunks than sizes"))?;
                samples.push((pos, size));
                pos = pos.saturating_add(u64::from(size));
            }
            if pos > file_len {
                return Err(Mp4Error::Truncated(
                    "a sample runs past the end of the file".into(),
                ));
            }
        }
        if samples.len() != sizes.len() {
            return Err(malformed("fewer samples in chunks than sizes"));
        }
        Ok(Track {
            kind,
            timescale,
            entry,
            stts: tables.stts,
            ctts: tables.ctts,
            stss: tables.stss,
            edits,
            samples,
            chunks,
        })
    }

    /// The parameters, the duration in seconds and the GOPs of the video track.
    fn video(self) -> Result<(VideoParams, f64, Vec<Span>), Mp4Error> {
        if &self.entry.0 != b"avc1" {
            return Err(unsupported("the video is not H.264"));
        }
        if !self.edits.is_empty() || self.ctts.iter().any(|&(_, o)| o != 0) {
            return Err(unsupported(
                "the video has an edit list or reordered pictures",
            ));
        }
        if !self.timescale.is_multiple_of(VIDEO_FRAME_TICKS) {
            return Err(unsupported(format!("video timescale {}", self.timescale)));
        }
        let sync = self.stss.as_deref().unwrap_or_default();
        if sync.first() != Some(&1) || !sync.is_sorted_by(|a, b| a < b) {
            return Err(unsupported("the video does not start with a sync sample"));
        }

        let mut e = Cursor::new(self.entry.1, "avc1");
        e.skip(24)?;
        let (width, height) = (u32::from(e.u16()?), u32::from(e.u16()?));
        e.skip(50)?;
        let avcc = find(e.rest(), b"avcC")?.ok_or_else(|| malformed("avc1 without avcC"))?;
        let mut c = Cursor::new(avcc, "avcC");
        c.skip(4)?;
        if c.u8()? & 3 != 3 || c.u8()? & 0x1f != 1 {
            return Err(unsupported("an avcC box of another form"));
        }
        let n = c.u16()?;
        let sps = c.take(usize::from(n))?.to_vec();
        if c.u8()? != 1 {
            return Err(unsupported("more than one PPS"));
        }
        let n = c.u16()?;
        let pps = c.take(usize::from(n))?.to_vec();

        // Every sample's time, and after the last one the end of the track.
        let mut times = Vec::with_capacity(self.samples.len());
        let mut t = 0u64;
        for &(count, delta) in &self.stts {
            for _ in 0..count {
                if times.len() == self.samples.len() {
                    return Err(malformed("more sample times than samples"));
                }
                times.push(t);
                t = t.saturating_add(u64::from(delta));
            }
        }
        if times.len() != self.samples.len() {
            return Err(malformed("fewer sample times than samples"));
        }
        let ts = i128::from(self.timescale);
        let hns = |t: u64| {
            ((2 * i128::from(t) * i128::from(HNS_PER_SEC) + ts) / (2 * ts))
                .min(i128::from(Hns::MAX)) as Hns
        };
        let mut gops = Vec::with_capacity(sync.len());
        for (i, &s) in sync.iter().enumerate() {
            let from = s as usize - 1;
            let to = sync.get(i + 1).map_or(times.len(), |&n| n as usize - 1);
            if to > times.len() || from >= to {
                return Err(malformed("a sync sample that does not exist"));
            }
            gops.push(span((from..to).map(|k| (hns(times[k]), self.samples[k])))?);
        }
        let video = VideoParams {
            width,
            height,
            fps: self.timescale / VIDEO_FRAME_TICKS,
            sps,
            pps,
        };
        Ok((video, t as f64 / f64::from(self.timescale), gops))
    }

    /// The parameters and the chunks of an audio track.
    fn audio(self) -> Result<(AudioParams, Vec<Span>), Mp4Error> {
        if &self.entry.0 != b"mp4a" || self.timescale != AUDIO_SAMPLE_RATE {
            return Err(unsupported("an audio track that is not 48 kHz AAC"));
        }
        if self.stts.iter().any(|&(_, d)| d != AAC_FRAME_SAMPLES) {
            return Err(unsupported("audio frames of another length"));
        }
        // Where the first frame is on the clip's timeline, in 48 kHz samples: the forms the
        // writer makes (the movie timescale is the same).
        let first = match self.edits[..] {
            [] => 0,
            [(_, skip)] if skip >= 0 => -skip,
            [(gap, -1), (_, 0)] => i64::try_from(gap).map_err(|_| malformed("audio edit list"))?,
            _ => return Err(unsupported("an audio edit list of another form")),
        };

        let mut e = Cursor::new(self.entry.1, "mp4a");
        e.skip(16)?;
        let channels = e.u16()?;
        e.skip(10)?;
        let esds = find(e.rest(), b"esds")?.ok_or_else(|| malformed("mp4a without esds"))?;
        let (bitrate_bps, asc) = parse_esds(esds)?;

        let mut spans = Vec::with_capacity(self.chunks.len());
        let mut k = 0usize;
        for &n in &self.chunks {
            let to = k + n as usize;
            if n > 0 {
                spans.push(span((k..to).map(|i| {
                    let pts = sample_pts(first + i as i64 * i64::from(AAC_FRAME_SAMPLES));
                    (pts, self.samples[i])
                }))?);
            }
            k = to;
        }
        let params = AudioParams {
            sample_rate: AUDIO_SAMPLE_RATE,
            channels,
            bitrate_bps,
            asc,
        };
        Ok((params, spans))
    }
}

/// Gathers samples `(pts, (file offset, size))` whose places are near each other.
fn span(samples: impl Iterator<Item = (Hns, (u64, u32))> + Clone) -> Result<Span, Mp4Error> {
    let base = samples.clone().map(|(_, (o, _))| o).min().unwrap_or(0);
    let mut len = 0u64;
    let refs = samples
        .map(|(pts, (offset, size))| {
            let at = offset - base;
            len = len.max(at + u64::from(size));
            Ok(SampleRef {
                pts,
                offset: u32::try_from(at).map_err(|_| unsupported("samples too far apart"))?,
                len: size,
            })
        })
        .collect::<Result<Vec<_>, Mp4Error>>()?;
    Ok(Span {
        base,
        len,
        samples: refs,
    })
}

fn parse_sizes(data: &[u8]) -> Result<Vec<u32>, Mp4Error> {
    let mut c = Cursor::new(data, "stsz");
    c.version_flags()?;
    if c.u32()? != 0 {
        return Err(unsupported("samples of one fixed size"));
    }
    let n = c.table_count(4)?;
    (0..n).map(|_| c.u32()).collect()
}

fn parse_offsets(data: &[u8], large: bool) -> Result<Vec<u64>, Mp4Error> {
    let mut c = Cursor::new(data, "chunk offsets");
    c.version_flags()?;
    let n = c.table_count(if large { 8 } else { 4 })?;
    (0..n)
        .map(|_| {
            if large {
                c.u64()
            } else {
                c.u32().map(u64::from)
            }
        })
        .collect()
}

/// The number of samples in each of `count` chunks.
fn parse_chunks(data: &[u8], count: usize) -> Result<Vec<u32>, Mp4Error> {
    let mut c = Cursor::new(data, "stsc");
    c.version_flags()?;
    let n = c.table_count(12)?;
    let mut out: Vec<u32> = Vec::with_capacity(count);
    let mut per = 0;
    for _ in 0..n {
        let first = c.u32()? as usize;
        if first == 0 || first > count || first <= out.len() && !out.is_empty() {
            return Err(malformed("stsc out of order"));
        }
        out.resize(first - 1, per);
        per = c.u32()?;
        out.push(per);
        c.skip(4)?;
    }
    if out.is_empty() && count > 0 {
        return Err(malformed("chunks without stsc"));
    }
    out.resize(count, per);
    Ok(out)
}

/// The bitrate and the AudioSpecificConfig of an `esds` box.
fn parse_esds(data: &[u8]) -> Result<(u32, Vec<u8>), Mp4Error> {
    /// The payload of the descriptor at the cursor, which must have tag `tag`.
    fn descriptor<'a>(c: &mut Cursor<'a>, tag: u8) -> Result<&'a [u8], Mp4Error> {
        if c.u8()? != tag {
            return Err(unsupported("an esds box of another form"));
        }
        let mut len = 0usize;
        for _ in 0..4 {
            let b = c.u8()?;
            len = len << 7 | usize::from(b & 0x7f);
            if b & 0x80 == 0 {
                break;
            }
        }
        c.take(len)
    }
    let mut c = Cursor::new(data, "esds");
    c.version_flags()?;
    let mut es = Cursor::new(descriptor(&mut c, 3)?, "ES descriptor");
    es.skip(2)?;
    if es.u8()? != 0 {
        return Err(unsupported("an esds box of another form"));
    }
    let mut config = Cursor::new(descriptor(&mut es, 4)?, "decoder config");
    config.skip(9)?;
    let bitrate = config.u32()?;
    let asc = descriptor(&mut config, 5)?.to_vec();
    Ok((bitrate, asc))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reader::read_clip_info_from;
    use crate::test_util::{FPS, Synth, Trak, inspect};
    use crate::write_clip;
    use std::io::Cursor as IoCursor;

    fn clip(s: &Synth) -> Vec<u8> {
        let mut out = Vec::new();
        write_clip(&s.build(), r#"{"clip_id":"a"}"#, &mut out).unwrap();
        out
    }

    fn cut(file: &[u8], in_s: f64, out_s: f64) -> Result<(Vec<u8>, CutReport), Mp4Error> {
        let mut out = Vec::new();
        let r = cut_from(
            &mut IoCursor::new(file),
            in_s,
            out_s,
            r#"{"clip_id":"b"}"#,
            &mut out,
        )?;
        assert_eq!(r.write.bytes, out.len() as u64);
        Ok((out, r))
    }

    fn info(file: &[u8]) -> ClipInfo {
        read_clip_info_from(&mut IoCursor::new(file), file.len() as u64).unwrap()
    }

    /// The bytes of every sample of a track.
    fn samples(file: &[u8], t: &Trak) -> Vec<Vec<u8>> {
        t.sample_positions()
            .iter()
            .zip(&t.sizes)
            .map(|(&p, &n)| file[p as usize..p as usize + n as usize].to_vec())
            .collect()
    }

    /// First audio sample on the clip's timeline, from the edit list.
    fn first_audio(t: &Trak) -> i64 {
        match t.elst[..] {
            [] => 0,
            [(_, skip)] => -skip,
            [(gap, _), _] => gap as i64,
            _ => panic!("{:?}", t.elst),
        }
    }

    #[test]
    fn the_whole_clip_comes_out_the_same() {
        // Tracks that start before, at and after the clip, a dropped frame, and an empty track.
        for s in [
            Synth::default(),
            Synth {
                skip_slots: vec![7, 100],
                audio_offsets: [None, Some(-1024), Some(4800)],
                ..Default::default()
            },
        ] {
            let mut whole = Vec::new();
            write_clip(&s.build(), "same", &mut whole).unwrap();
            let mut out = Vec::new();
            let r = cut_from(
                &mut IoCursor::new(&whole),
                0.0,
                info(&whole).duration_s,
                "same",
                &mut out,
            )
            .unwrap();
            assert_eq!(r.start_s, 0.0);
            assert!(out == whole, "the files differ");
        }
    }

    #[test]
    fn a_part_keeps_its_samples_and_its_sync() {
        // Six one-second GOPs; 2.4..4.5 s starts at the sync sample at 2 s.
        let whole = clip(&Synth {
            gops: 6,
            ..Default::default()
        });
        let (part, r) = cut(&whole, 2.4, 4.5).unwrap();
        assert!((r.start_s - 2.0).abs() < 1e-6, "{}", r.start_s);
        assert_eq!(cut_range(&info(&whole), 2.4, 4.5), (2.0, 4.5));
        let i = info(&part);
        assert!((i.duration_s - 2.5).abs() < 1e-6, "{}", i.duration_s);
        assert_eq!(i.meta_json.as_deref(), Some(r#"{"clip_id":"b"}"#));
        assert_eq!(i.keyframe_times_s.len(), 3);
        assert!((i.fps - f64::from(FPS)).abs() < 1e-6);

        let (_, a) = inspect(&whole);
        let (_, b) = inspect(&part);
        assert_eq!(a.len(), b.len());
        assert_eq!(samples(&part, &b[0]), samples(&whole, &a[0])[120..270]);
        assert_eq!(a[0].stsd, b[0].stsd);
        for k in 1..4 {
            assert_eq!(a[k].stsd, b[k].stsd, "track {k}");
            assert_eq!(a[k].udta_name, b[k].udta_name);
            let (from, to) = (samples(&whole, &a[k]), samples(&part, &b[k]));
            // The first frame kept, and its place: 2 s earlier on the new timeline.
            let skipped = from.iter().position(|s| *s == to[0]).unwrap();
            assert_eq!(to[..], from[skipped..skipped + to.len()]);
            assert_eq!(
                first_audio(&b[k]),
                first_audio(&a[k]) + skipped as i64 * 1024 - 2 * 48_000,
                "track {k}"
            );
            let first = first_audio(&b[k]);
            assert!((-1024..=0).contains(&first), "track {k}: {first}");
        }
    }

    #[test]
    fn the_end_is_exact_and_a_cut_can_be_cut_again() {
        let whole = clip(&Synth {
            gops: 6,
            ..Default::default()
        });
        let frame = 1.0 / f64::from(FPS);
        for frames in [1u32, 59, 60, 61, 200] {
            let (part, r) = cut(&whole, 0.0, f64::from(frames) * frame).unwrap();
            assert_eq!(r.write.video_samples, frames);
            assert_eq!(info(&part).tracks[0].sample_count, frames);
        }
        // Starting right at a sync sample does not go back to the one before.
        let (part, r) = cut(&whole, 3.0, 6.0).unwrap();
        assert!((r.start_s - 3.0).abs() < 1e-6);
        assert_eq!(r.write.video_samples, 180);
        let (again, r) = cut(&part, 1.0, 2.0).unwrap();
        assert!((r.start_s - 1.0).abs() < 1e-6);
        let (direct, _) = cut(&whole, 4.0, 5.0).unwrap();
        assert!(again == direct, "cutting twice is cutting once");
    }

    #[test]
    fn new_pictures_take_the_times_of_the_old_ones() {
        // A dropped frame at slot 130; 2.1..4.5 s is slots 126 to 269.
        let whole = clip(&Synth {
            gops: 6,
            skip_slots: vec![130],
            ..Default::default()
        });
        let source = Source::open(&mut IoCursor::new(&whole)).unwrap();
        let f = source.frames(2.1, 4.5).unwrap();
        assert!((f.times[0] - 21 * HNS_PER_SEC / 10).abs() <= 1);
        assert_eq!(f.times.len(), 143);

        // Pictures with other sync samples and no gap, from a file whose sound is not looked at.
        let pictures = clip(&Synth {
            gop_len: 143,
            gops: 1,
            ..Default::default()
        });
        let replace = |pictures: &[u8]| {
            let mut out = Vec::new();
            replace_from(
                &mut IoCursor::new(&whole[..]),
                &mut IoCursor::new(pictures),
                2.1,
                4.5,
                r#"{"clip_id":"b"}"#,
                &mut out,
            )
            .map(|r| (out, r))
        };
        let (new, r) = replace(&pictures).unwrap();
        assert!((r.start_s - 2.1).abs() < 1e-6, "{}", r.start_s);
        assert_eq!(r.write.bytes, new.len() as u64);
        let i = info(&new);
        assert!((i.duration_s - 2.4).abs() < 1e-3, "{}", i.duration_s);
        assert_eq!(i.meta_json.as_deref(), Some(r#"{"clip_id":"b"}"#));

        let (_, a) = inspect(&whole);
        let (_, b) = inspect(&new);
        let (_, v) = inspect(&pictures);
        assert_eq!(samples(&new, &b[0]), samples(&pictures, &v[0]));
        assert_eq!(b[0].stss, [1]);
        // The fourth picture stays on screen for the dropped one too.
        assert_eq!(b[0].stts, [(3, 1000), (1, 2000), (139, 1000)]);
        for k in 1..4 {
            let (from, to) = (samples(&whole, &a[k]), samples(&new, &b[k]));
            let skipped = from.iter().position(|s| *s == to[0]).unwrap();
            assert_eq!(to[..], from[skipped..skipped + to.len()], "track {k}");
            assert_eq!(
                first_audio(&b[k]),
                first_audio(&a[k]) + skipped as i64 * 1024 - 21 * 4_800,
                "track {k}"
            );
        }

        // One picture too few.
        let short = clip(&Synth {
            gop_len: 142,
            gops: 1,
            ..Default::default()
        });
        assert!(matches!(replace(&short), Err(Mp4Error::InvalidSnapshot(_))));
    }

    #[test]
    fn what_cannot_be_cut_is_refused() {
        let whole = clip(&Synth::default());
        for (a, b) in [(1.0, 1.0), (2.0, 1.0), (f64::NAN, 1.0), (-1.0, 1.0)] {
            assert!(cut(&whole, a, b).is_err(), "{a}..{b}");
        }
        assert!(cut(&whole[..whole.len() - 100], 0.0, 2.0).is_err());
        // A moov without tracks.
        let mut w = crate::boxes::BoxWriter::new();
        w.bx(b"moov", |w| w.full(b"mvhd", 0, 0, |w| w.zeros(96)));
        assert!(matches!(
            cut(&w.buf, 0.0, 1.0),
            Err(Mp4Error::Unsupported(_))
        ));
        // Another codec's sample entry.
        let mut other = whole.clone();
        let at = other.windows(4).position(|x| x == b"avc1").unwrap();
        // The first is ftyp's brand; the sample entry comes after it.
        let entry = at
            + 4
            + other[at + 4..]
                .windows(4)
                .position(|x| x == b"avc1")
                .unwrap();
        other[entry..entry + 4].copy_from_slice(b"hvc1");
        assert!(matches!(
            cut(&other, 0.0, 1.0),
            Err(Mp4Error::Unsupported(_))
        ));
    }
}
