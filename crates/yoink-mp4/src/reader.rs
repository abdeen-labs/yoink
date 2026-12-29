// SPDX-License-Identifier: MPL-2.0
// Copyright 2026 Abdeen Industries

//! A small MP4 reader: the track summary from `moov` and the Yoink metadata `uuid` box. It
//! seeks over everything else and never reads `mdat`.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::boxes::{Cursor, children, find, fourcc_str};
use crate::{Mp4Error, YOINK_META_UUID};

/// Largest `moov` the reader accepts. Even a 24 h clip at 240 fps has an index of a few hundred
/// megabytes at most.
const MAX_MOOV_BYTES: u64 = 1 << 30;
/// Largest metadata payload the reader accepts.
const MAX_META_BYTES: u64 = 64 << 20;
/// Cap on the number of keyframe times returned for a track without `stss` (every sample is a
/// sync sample there).
const MAX_KEYFRAMES: u64 = 1 << 22;

/// The kind of a track.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackKind {
    /// A `vide` handler track.
    Video,
    /// A `soun` handler track.
    Audio,
}

/// Summary of one video or audio track.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackInfo {
    /// Video or audio.
    pub kind: TrackKind,
    /// Fourcc of the first sample entry, e.g. `"avc1"` or `"mp4a"`.
    pub codec: String,
    /// `udta/name` if present, else the `hdlr` name, else empty.
    pub name: String,
    /// Media timescale (`mdhd`).
    pub timescale: u32,
    /// Presentation duration in seconds (edit list applied).
    pub duration_s: f64,
    /// Start of the track's media on the movie timeline: positive for an initial empty edit,
    /// negative when the edit list skips the start of the media.
    pub start_offset_s: f64,
    /// Width in pixels (0 for audio).
    pub width: u32,
    /// Height in pixels (0 for audio).
    pub height: u32,
    /// Number of samples.
    pub sample_count: u32,
    /// The `tkhd` enabled flag.
    pub enabled: bool,
    /// Sum of the sample sizes in bytes.
    pub bytes: u64,
}

/// Summary of a clip file.
#[derive(Clone, Debug, PartialEq)]
pub struct ClipInfo {
    /// The video track's duration, or the longest track's when there is no video.
    pub duration_s: f64,
    /// Video and audio tracks in file order.
    pub tracks: Vec<TrackInfo>,
    /// Payload of the Yoink metadata `uuid` box.
    pub meta_json: Option<String>,
    /// Video samples per second of video media time (0 without video).
    pub fps: f64,
    /// Presentation times of the video track's sync samples.
    pub keyframe_times_s: Vec<f64>,
}

/// Reads `moov` and the Yoink `uuid` box only. Works on any reasonable MP4, not just ours.
pub fn read_clip_info(path: &Path) -> Result<ClipInfo, Mp4Error> {
    let mut f = File::open(path)?;
    let len = f.metadata()?.len();
    read_clip_info_from(&mut f, len)
}

/// [`read_clip_info`] over any seekable source of `len` bytes.
pub(crate) fn read_clip_info_from<R: Read + Seek>(
    r: &mut R,
    len: u64,
) -> Result<ClipInfo, Mp4Error> {
    let (moov, meta_json) = read_index(r, len)?;
    let mut info = parse_moov(&moov)?;
    info.meta_json = meta_json;
    Ok(info)
}

/// The payload of `moov` and the Yoink metadata of a source of `len` bytes.
pub(crate) fn read_index<R: Read + Seek>(
    r: &mut R,
    len: u64,
) -> Result<(Vec<u8>, Option<String>), Mp4Error> {
    let mut moov: Option<Vec<u8>> = None;
    let mut meta_json = None;
    let mut pos = 0u64;
    let mut cur = 0u64;
    while pos < len {
        let left = len - pos;
        if left < 8 {
            return Err(Mp4Error::Truncated(format!(
                "{left} trailing bytes do not hold a box header"
            )));
        }
        if cur != pos {
            // `SeekFrom::Current` allows `BufReader` to advance within its buffer without
            // discarding it or issuing a syscall on small skipped boxes like `ftyp`.
            let delta = pos.checked_sub(cur).and_then(|d| i64::try_from(d).ok());
            if let Some(d) = delta {
                r.seek(SeekFrom::Current(d))?;
            } else {
                r.seek(SeekFrom::Start(pos))?;
            }
            cur = pos;
        }
        let mut h = [0u8; 8];
        r.read_exact(&mut h)?;
        cur += 8;
        let size32 = u32::from_be_bytes([h[0], h[1], h[2], h[3]]);
        let typ = [h[4], h[5], h[6], h[7]];
        let (header, size) = match size32 {
            0 => (8, left),
            1 => {
                if left < 16 {
                    return Err(Mp4Error::Truncated("64-bit box size cut off".into()));
                }
                let mut s = [0u8; 8];
                r.read_exact(&mut s)?;
                cur += 8;
                (16, u64::from_be_bytes(s))
            }
            n => (8, u64::from(n)),
        };
        if size < header {
            return Err(Mp4Error::Malformed(format!(
                "top-level box `{}` has size {size} smaller than its header",
                fourcc_str(&typ)
            )));
        }
        if size > left {
            return Err(Mp4Error::Truncated(format!(
                "top-level box `{}` of {size} bytes runs past the end of the file ({left} bytes left)",
                fourcc_str(&typ)
            )));
        }
        let payload = size - header;
        match &typ {
            b"moov" if moov.is_none() => {
                if payload > MAX_MOOV_BYTES {
                    return Err(Mp4Error::Malformed(format!("moov of {payload} bytes")));
                }
                let mut buf = vec![0u8; payload as usize];
                r.read_exact(&mut buf)?;
                cur += payload;
                moov = Some(buf);
            }
            b"uuid" if payload >= 16 && meta_json.is_none() => {
                let mut ut = [0u8; 16];
                r.read_exact(&mut ut)?;
                cur += 16;
                if ut == YOINK_META_UUID {
                    let n = payload - 16;
                    if n > MAX_META_BYTES {
                        return Err(Mp4Error::Malformed(format!("metadata of {n} bytes")));
                    }
                    let mut buf = vec![0u8; n as usize];
                    r.read_exact(&mut buf)?;
                    cur += n;
                    meta_json = Some(String::from_utf8_lossy(&buf).into_owned());
                }
            }
            _ => {}
        }
        pos += size;
    }
    let moov = moov.ok_or_else(|| Mp4Error::Malformed("no moov box".into()))?;
    Ok((moov, meta_json))
}

fn malformed(msg: impl Into<String>) -> Mp4Error {
    Mp4Error::Malformed(msg.into())
}

/// One edit list entry: `(segment_duration, media_time)`.
pub(crate) type Edit = (u64, i64);

fn parse_moov(moov: &[u8]) -> Result<ClipInfo, Mp4Error> {
    let mvhd = find(moov, b"mvhd")?.ok_or_else(|| malformed("moov without mvhd"))?;
    let movie_timescale = parse_mvhd(mvhd)?;

    let mut tracks = Vec::new();
    let mut video: Option<(f64, f64, Vec<f64>)> = None;
    for child in children(moov) {
        let (typ, payload) = child?;
        if &typ != b"trak" {
            continue;
        }
        if let Some(t) = parse_trak(payload, movie_timescale)? {
            if t.info.kind == TrackKind::Video && video.is_none() {
                let media_s = t.media_duration as f64 / f64::from(t.info.timescale);
                let fps = if media_s > 0.0 {
                    f64::from(t.info.sample_count) / media_s
                } else {
                    0.0
                };
                video = Some((t.info.duration_s, fps, t.keyframes));
            }
            tracks.push(t.info);
        }
    }
    let (duration_s, fps, keyframe_times_s) = match video {
        Some(v) => v,
        None => (
            tracks.iter().map(|t| t.duration_s).fold(0.0, f64::max),
            0.0,
            Vec::new(),
        ),
    };
    Ok(ClipInfo {
        duration_s,
        tracks,
        meta_json: None,
        fps,
        keyframe_times_s,
    })
}

fn parse_mvhd(data: &[u8]) -> Result<u32, Mp4Error> {
    let mut c = Cursor::new(data, "mvhd");
    let (version, _) = c.version_flags()?;
    c.skip(if version == 1 { 16 } else { 8 })?;
    let timescale = c.u32()?;
    if timescale == 0 {
        return Err(malformed("mvhd timescale is 0"));
    }
    Ok(timescale)
}

struct ParsedTrack {
    info: TrackInfo,
    media_duration: u64,
    keyframes: Vec<f64>,
}

#[derive(Default)]
pub(crate) struct SampleTables {
    codec: String,
    entry_width: u32,
    entry_height: u32,
    pub(crate) stts: Vec<(u32, u32)>,
    pub(crate) ctts: Vec<(u32, i32)>,
    pub(crate) stss: Option<Vec<u32>>,
    sample_count: Option<u32>,
    bytes: u64,
}

fn parse_trak(trak: &[u8], movie_timescale: u32) -> Result<Option<ParsedTrack>, Mp4Error> {
    let tkhd = find(trak, b"tkhd")?.ok_or_else(|| malformed("trak without tkhd"))?;
    let (enabled, tk_width, tk_height) = parse_tkhd(tkhd)?;
    let Some(mdia) = find(trak, b"mdia")? else {
        return Ok(None);
    };
    let Some(hdlr) = find(mdia, b"hdlr")? else {
        return Ok(None);
    };
    let (handler, hdlr_name) = parse_hdlr(hdlr)?;
    let kind = match &handler {
        b"vide" => TrackKind::Video,
        b"soun" => TrackKind::Audio,
        _ => return Ok(None),
    };
    let mdhd = find(mdia, b"mdhd")?.ok_or_else(|| malformed("mdia without mdhd"))?;
    let (timescale, mdhd_duration) = parse_mdhd(mdhd)?;

    let mut tables = SampleTables::default();
    if let Some(minf) = find(mdia, b"minf")?
        && let Some(stbl) = find(minf, b"stbl")?
    {
        tables = parse_stbl(stbl, kind)?;
    }
    let edits = match find(trak, b"edts")? {
        Some(edts) => match find(edts, b"elst")? {
            Some(elst) => parse_elst(elst)?,
            None => Vec::new(),
        },
        None => Vec::new(),
    };
    let name = match find(trak, b"udta")? {
        Some(udta) => find(udta, b"name")?.map(clean_string),
        None => None,
    }
    .unwrap_or(hdlr_name);

    let stts_total: u64 = tables
        .stts
        .iter()
        .map(|&(n, d)| u64::from(n) * u64::from(d))
        .fold(0, u64::saturating_add);
    let media_duration = if mdhd_duration == 0 || mdhd_duration == u64::from(u32::MAX) {
        stts_total
    } else {
        mdhd_duration
    };
    let stts_samples: u64 = tables.stts.iter().map(|&(n, _)| u64::from(n)).sum();
    let sample_count = tables
        .sample_count
        .unwrap_or(stts_samples.min(u64::from(u32::MAX)) as u32);

    // Edit list: leading empty edits shift the media later, the first media_time skips its
    // start.
    let mts = f64::from(movie_timescale);
    let ts = f64::from(timescale);
    let empty_before: u64 = edits
        .iter()
        .take_while(|&&(_, t)| t == -1)
        .map(|&(d, _)| d)
        .fold(0, u64::saturating_add);
    let first_media_time = edits
        .iter()
        .find(|&&(_, t)| t != -1)
        .map_or(0, |&(_, t)| t.max(0));
    let start_offset_s = empty_before as f64 / mts - first_media_time as f64 / ts;
    let edited: u64 = edits
        .iter()
        .filter(|&&(_, t)| t != -1)
        .map(|&(d, _)| d)
        .fold(0, u64::saturating_add);
    let duration_s = if edited > 0 {
        edited as f64 / mts
    } else {
        media_duration.saturating_sub(first_media_time as u64) as f64 / ts
    };

    let keyframes = if kind == TrackKind::Video {
        let targets: Vec<u64> = match &tables.stss {
            Some(s) => {
                let mut v: Vec<u64> = s.iter().map(|&n| u64::from(n)).collect();
                v.sort_unstable();
                v
            }
            None => (1..=u64::from(sample_count).min(MAX_KEYFRAMES)).collect(),
        };
        presentation_times(&tables.stts, &tables.ctts, &targets)
            .into_iter()
            .map(|t| t as f64 / ts + start_offset_s)
            .collect()
    } else {
        Vec::new()
    };

    let (width, height) = match kind {
        TrackKind::Video if tk_width > 0 && tk_height > 0 => (tk_width, tk_height),
        TrackKind::Video => (tables.entry_width, tables.entry_height),
        TrackKind::Audio => (0, 0),
    };
    Ok(Some(ParsedTrack {
        info: TrackInfo {
            kind,
            codec: tables.codec,
            name,
            timescale,
            duration_s,
            start_offset_s,
            width,
            height,
            sample_count,
            enabled,
            bytes: tables.bytes,
        },
        media_duration,
        keyframes,
    }))
}

/// Returns `(enabled, width, height)`.
fn parse_tkhd(data: &[u8]) -> Result<(bool, u32, u32), Mp4Error> {
    let mut c = Cursor::new(data, "tkhd");
    let (version, flags) = c.version_flags()?;
    c.skip(if version == 1 { 32 } else { 20 })?;
    c.skip(8 + 2 + 2 + 2 + 2 + 36)?;
    let width = c.u32()? >> 16;
    let height = c.u32()? >> 16;
    Ok((flags & 1 != 0, width, height))
}

/// Returns `(timescale, duration)`.
pub(crate) fn parse_mdhd(data: &[u8]) -> Result<(u32, u64), Mp4Error> {
    let mut c = Cursor::new(data, "mdhd");
    let (version, _) = c.version_flags()?;
    let (timescale, duration) = if version == 1 {
        c.skip(16)?;
        (c.u32()?, c.u64()?)
    } else {
        c.skip(8)?;
        (c.u32()?, u64::from(c.u32()?))
    };
    if timescale == 0 {
        return Err(malformed("mdhd timescale is 0"));
    }
    Ok((timescale, duration))
}

pub(crate) fn parse_hdlr(data: &[u8]) -> Result<([u8; 4], String), Mp4Error> {
    let mut c = Cursor::new(data, "hdlr");
    c.version_flags()?;
    c.skip(4)?;
    let handler = c.fourcc()?;
    c.skip(12)?;
    let mut name = c.rest();
    // QuickTime writes a counted (Pascal) string.
    if let Some((&n, rest)) = name.split_first()
        && n as usize == rest.len()
        && rest.first().is_some_and(|&b| b >= 0x20)
    {
        name = rest;
    }
    Ok((handler, clean_string(name)))
}

/// UTF-8 (lossy) up to the first NUL.
fn clean_string(b: &[u8]) -> String {
    let end = b.iter().position(|&x| x == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).into_owned()
}

pub(crate) fn parse_elst(data: &[u8]) -> Result<Vec<Edit>, Mp4Error> {
    let mut c = Cursor::new(data, "elst");
    let (version, _) = c.version_flags()?;
    let entry = if version == 1 { 20 } else { 12 };
    let n = c.table_count(entry)?;
    let mut edits = Vec::with_capacity(n);
    for _ in 0..n {
        let e = if version == 1 {
            (c.u64()?, c.i64()?)
        } else {
            (u64::from(c.u32()?), i64::from(c.i32()?))
        };
        c.skip(4)?; // media rate
        edits.push(e);
    }
    Ok(edits)
}

pub(crate) fn parse_stbl(stbl: &[u8], kind: TrackKind) -> Result<SampleTables, Mp4Error> {
    let mut t = SampleTables::default();
    for child in children(stbl) {
        let (typ, data) = child?;
        match &typ {
            b"stsd" => {
                let mut c = Cursor::new(data, "stsd");
                c.version_flags()?;
                let count = c.u32()?;
                if count > 0 {
                    let entries = c.rest();
                    if let Some(entry) = children(entries).next() {
                        let (fourcc, payload) = entry?;
                        t.codec = fourcc_str(&fourcc);
                        if kind == TrackKind::Video {
                            let mut e = Cursor::new(payload, "visual sample entry");
                            e.skip(24)?;
                            t.entry_width = u32::from(e.u16()?);
                            t.entry_height = u32::from(e.u16()?);
                        }
                    }
                }
            }
            b"stts" => {
                let mut c = Cursor::new(data, "stts");
                c.version_flags()?;
                let n = c.table_count(8)?;
                t.stts = (0..n)
                    .map(|_| Ok((c.u32()?, c.u32()?)))
                    .collect::<Result<_, Mp4Error>>()?;
            }
            b"ctts" => {
                let mut c = Cursor::new(data, "ctts");
                c.version_flags()?;
                let n = c.table_count(8)?;
                t.ctts = (0..n)
                    .map(|_| Ok((c.u32()?, c.i32()?)))
                    .collect::<Result<_, Mp4Error>>()?;
            }
            b"stss" => {
                let mut c = Cursor::new(data, "stss");
                c.version_flags()?;
                let n = c.table_count(4)?;
                t.stss = Some((0..n).map(|_| c.u32()).collect::<Result<_, Mp4Error>>()?);
            }
            b"stsz" => {
                let mut c = Cursor::new(data, "stsz");
                c.version_flags()?;
                let size = c.u32()?;
                if size == 0 {
                    let n = c.table_count(4)?;
                    let mut total = 0u64;
                    for _ in 0..n {
                        total += u64::from(c.u32()?);
                    }
                    t.sample_count = Some(n as u32);
                    t.bytes = total;
                } else {
                    let n = c.u32()?;
                    t.sample_count = Some(n);
                    t.bytes = u64::from(size) * u64::from(n);
                }
            }
            b"stz2" => {
                let mut c = Cursor::new(data, "stz2");
                c.version_flags()?;
                c.skip(3)?;
                let field = c.u8()?;
                let n = c.u32()? as usize;
                let bytes_needed = match field {
                    4 => n.div_ceil(2),
                    8 => n,
                    16 => n.saturating_mul(2),
                    _ => return Err(malformed(format!("stz2 field size {field}"))),
                };
                let table = c.take(bytes_needed)?;
                let total: u64 = match field {
                    4 => (0..n)
                        .map(|i| {
                            let b = table[i / 2];
                            u64::from(if i % 2 == 0 { b >> 4 } else { b & 0x0f })
                        })
                        .sum(),
                    8 => table.iter().map(|&b| u64::from(b)).sum(),
                    _ => table
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|&p| u64::from(u16::from_be_bytes(p)))
                        .sum(),
                };
                t.sample_count = Some(n as u32);
                t.bytes = total;
            }
            _ => {}
        }
    }
    Ok(t)
}

/// Media presentation times (decode time plus composition offset) of the 1-based sample
/// numbers in `targets`, which must be sorted. Samples past the end of `stts` are dropped.
fn presentation_times(stts: &[(u32, u32)], ctts: &[(u32, i32)], targets: &[u64]) -> Vec<i64> {
    let mut out = Vec::with_capacity(targets.len());
    let (mut run, mut run_first, mut run_time) = (0usize, 1u64, 0u64);
    let (mut crun, mut crun_first) = (0usize, 1u64);
    for &n in targets {
        while run < stts.len() && n >= run_first + u64::from(stts[run].0) {
            let (count, delta) = stts[run];
            run_time = run_time.saturating_add(u64::from(count) * u64::from(delta));
            run_first += u64::from(count);
            run += 1;
        }
        let Some(&(_, delta)) = stts.get(run) else {
            break;
        };
        let decode = run_time.saturating_add((n - run_first) * u64::from(delta));
        while crun < ctts.len() && n >= crun_first + u64::from(ctts[crun].0) {
            crun_first += u64::from(ctts[crun].0);
            crun += 1;
        }
        let offset = ctts.get(crun).map_or(0, |&(_, o)| i64::from(o));
        out.push((decode.min(i64::MAX as u64) as i64).saturating_add(offset));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boxes::BoxWriter;
    use std::io::Cursor as IoCursor;

    fn read_bytes(b: &[u8]) -> Result<ClipInfo, Mp4Error> {
        read_clip_info_from(&mut IoCursor::new(b), b.len() as u64)
    }

    #[test]
    fn empty_file_is_an_error() {
        assert!(matches!(read_bytes(&[]), Err(Mp4Error::Malformed(_))));
        assert!(matches!(
            read_bytes(&[0, 0, 0]),
            Err(Mp4Error::Truncated(_))
        ));
    }

    #[test]
    fn top_level_box_errors() {
        // Size smaller than its header.
        let d = [0, 0, 0, 4, b'f', b'r', b'e', b'e'];
        assert!(matches!(read_bytes(&d), Err(Mp4Error::Malformed(_))));
        // Size running past the end.
        let d = [0, 0, 1, 0, b'f', b'r', b'e', b'e', 0, 0];
        assert!(matches!(read_bytes(&d), Err(Mp4Error::Truncated(_))));
        // 64-bit size running past the end.
        let mut d = vec![0, 0, 0, 1, b'm', b'd', b'a', b't'];
        d.extend_from_slice(&u64::MAX.to_be_bytes());
        assert!(matches!(read_bytes(&d), Err(Mp4Error::Truncated(_))));
        // A moov claiming a huge size is rejected before allocating.
        let mut d = vec![0, 0, 0, 1, b'm', b'o', b'o', b'v'];
        d.extend_from_slice(&(1u64 << 40).to_be_bytes());
        assert!(read_bytes(&d).is_err());
        // Only a free box: no moov.
        let d = [0, 0, 0, 8, b'f', b'r', b'e', b'e'];
        assert!(matches!(read_bytes(&d), Err(Mp4Error::Malformed(_))));
    }

    #[test]
    fn moov_with_bad_children_errors() {
        // A trak child whose size is smaller than its header.
        let mut w = BoxWriter::new();
        w.bx(b"moov", |w| {
            w.full(b"mvhd", 0, 0, |w| {
                w.zeros(8);
                w.u32(1000);
                w.zeros(84);
            });
            w.u32(3);
            w.bytes(b"trak");
        });
        assert!(read_bytes(&w.buf).is_err());

        // A stsz claiming a billion entries in a few bytes.
        let mut w = BoxWriter::new();
        w.bx(b"moov", |w| {
            w.full(b"mvhd", 0, 0, |w| {
                w.zeros(8);
                w.u32(1000);
                w.zeros(84);
            });
            w.bx(b"trak", |w| {
                w.full(b"tkhd", 0, 1, |w| w.zeros(80));
                w.bx(b"mdia", |w| {
                    w.full(b"mdhd", 0, 0, |w| {
                        w.zeros(8);
                        w.u32(1000);
                        w.u32(0);
                        w.u32(0);
                    });
                    w.full(b"hdlr", 0, 0, |w| {
                        w.u32(0);
                        w.bytes(b"vide");
                        w.zeros(13);
                    });
                    w.bx(b"minf", |w| {
                        w.bx(b"stbl", |w| {
                            w.full(b"stsz", 0, 0, |w| {
                                w.u32(0);
                                w.u32(1_000_000_000);
                                w.u32(5);
                            });
                        });
                    });
                });
            });
        });
        assert!(matches!(read_bytes(&w.buf), Err(Mp4Error::Truncated(_))));
    }

    #[test]
    fn skips_other_handlers_and_reads_pascal_names() {
        let mut w = BoxWriter::new();
        w.bx(b"moov", |w| {
            w.full(b"mvhd", 1, 0, |w| {
                w.zeros(16);
                w.u32(600);
                w.u64(1200);
                w.zeros(80);
            });
            for (handler, name) in [(b"text", &b"\x04Text"[..]), (b"soun", &b"\x05Sound"[..])] {
                w.bx(b"trak", |w| {
                    w.full(b"tkhd", 1, 3, |w| w.zeros(92));
                    w.bx(b"mdia", |w| {
                        w.full(b"mdhd", 1, 0, |w| {
                            w.zeros(16);
                            w.u32(44_100);
                            w.u64(88_200);
                            w.u32(0);
                        });
                        w.full(b"hdlr", 0, 0, |w| {
                            w.u32(0);
                            w.bytes(handler);
                            w.zeros(12);
                            w.bytes(name);
                        });
                    });
                });
            }
        });
        let info = read_bytes(&w.buf).unwrap();
        assert_eq!(info.tracks.len(), 1);
        let t = &info.tracks[0];
        assert_eq!(t.kind, TrackKind::Audio);
        assert_eq!(t.name, "Sound");
        assert_eq!(t.timescale, 44_100);
        assert!((t.duration_s - 2.0).abs() < 1e-9);
        assert!(t.enabled);
        assert_eq!(info.duration_s, t.duration_s);
        assert_eq!(info.fps, 0.0);
    }

    #[test]
    fn presentation_times_walk_runs() {
        let stts = [(3, 10), (2, 20)];
        let ctts = [(1, 5), (4, 0)];
        assert_eq!(
            presentation_times(&stts, &ctts, &[1, 2, 3, 4, 5, 6]),
            vec![5, 10, 20, 30, 50]
        );
        assert_eq!(presentation_times(&[], &[], &[1]), Vec::<i64>::new());
    }

    #[test]
    fn stz2_sizes() {
        let mut w = BoxWriter::new();
        w.full(b"stz2", 0, 0, |w| {
            w.zeros(3);
            w.u8(4);
            w.u32(3);
            w.bytes(&[0x12, 0x30]);
        });
        let t = parse_stbl(&w.buf, TrackKind::Audio).unwrap();
        assert_eq!(t.sample_count, Some(3));
        assert_eq!(t.bytes, 6);
    }
}
