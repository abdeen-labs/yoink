// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Test helpers: synthetic snapshots and a parser for the sample tables of our own output.

use std::path::PathBuf;
use std::sync::Arc;

use yoink_media::{
    AAC_FRAME_SAMPLES, AudioChunk, AudioParams, AudioTrackSnapshot, ClipSnapshot, Gop, Hns,
    SampleRef, VideoParams, frame_pts, pts_to_sample, sample_pts,
};

use crate::boxes::{children, find, parse_box_header};

/// A real 1080p High profile SPS (level 4.0) and a PPS.
pub const SPS: &[u8] = &[
    0x67, 0x64, 0x00, 0x28, 0xac, 0xd9, 0x40, 0x78, 0x02, 0x27, 0xe5, 0xc0, 0x44, 0x00, 0x00, 0x03,
    0x00, 0x04, 0x00, 0x00, 0x03, 0x00, 0xf0, 0x3c, 0x60, 0xc6, 0x58,
];
pub const PPS: &[u8] = &[0x68, 0xeb, 0xe3, 0xcb, 0x22, 0xc0];

pub const FPS: u32 = 60;
/// Frame slot of the clip start: 5 s.
pub const START_SLOT: i64 = 300;
/// 48 kHz sample index of the clip start.
pub const START_SAMPLE: i64 = 5 * 48_000;

pub struct Synth {
    pub gop_len: usize,
    pub gops: usize,
    /// First included frame of each audio track relative to the clip start, in samples;
    /// `None` for a track without frames.
    pub audio_offsets: [Option<i64>; 3],
    /// Video frame slots (relative to the clip start) to leave out.
    pub skip_slots: Vec<i64>,
    pub frames_per_chunk: usize,
}

impl Default for Synth {
    fn default() -> Self {
        Self {
            gop_len: 60,
            gops: 3,
            audio_offsets: [Some(-1000), Some(0), Some(480)],
            skip_slots: Vec::new(),
            frames_per_chunk: 47,
        }
    }
}

pub fn video_pts(slot: i64) -> Hns {
    frame_pts(START_SLOT + slot, FPS)
}

impl Synth {
    pub fn build(&self) -> ClipSnapshot {
        let mut gops = Vec::new();
        let mut counter = 0u32;
        for g in 0..self.gops {
            let mut samples = Vec::new();
            let mut data = Vec::new();
            for i in 0..self.gop_len {
                let slot = (g * self.gop_len + i) as i64;
                if self.skip_slots.contains(&slot) && i != 0 {
                    continue;
                }
                let nal_len = 20 + (counter as usize * 7) % 50;
                let offset = data.len() as u32;
                data.extend_from_slice(&(nal_len as u32).to_be_bytes());
                data.push(if i == 0 { 0x65 } else { 0x41 });
                data.extend((1..nal_len).map(|b| (b as u32 + counter) as u8));
                samples.push(SampleRef {
                    pts: video_pts(slot),
                    offset,
                    len: data.len() as u32 - offset,
                });
                counter += 1;
            }
            gops.push(Arc::new(Gop { samples, data }));
        }
        let start_pts = video_pts(0);
        let end_pts = video_pts((self.gops * self.gop_len) as i64);
        let audio = std::array::from_fn(|k| {
            let mut chunks = Vec::new();
            if let Some(off) = self.audio_offsets[k] {
                // For a track starting before the clip, two frames before the window; a track
                // starting at or after the clip start begins there. Then until a little past
                // end_pts.
                let pre = if off < 0 { 2 } else { 0 };
                let first = START_SAMPLE + off - pre * AAC_FRAME_SAMPLES as i64;
                let mut j = 0i64;
                let mut chunk = AudioChunk {
                    samples: Vec::new(),
                    data: Vec::new(),
                };
                loop {
                    let pts = sample_pts(first + j * AAC_FRAME_SAMPLES as i64);
                    if pts > end_pts + 2 * yoink_media::HNS_PER_SEC / 10 {
                        break;
                    }
                    let len = 100 + (j as usize * 13) % 200;
                    let offset = chunk.data.len() as u32;
                    chunk
                        .data
                        .extend((0..len).map(|b| (b + k * 31 + j as usize) as u8));
                    chunk.samples.push(SampleRef {
                        pts,
                        offset,
                        len: len as u32,
                    });
                    j += 1;
                    if chunk.samples.len() == self.frames_per_chunk {
                        chunks.push(Arc::new(std::mem::replace(
                            &mut chunk,
                            AudioChunk {
                                samples: Vec::new(),
                                data: Vec::new(),
                            },
                        )));
                    }
                }
                if !chunk.samples.is_empty() {
                    chunks.push(Arc::new(chunk));
                }
            }
            AudioTrackSnapshot {
                params: AudioParams {
                    sample_rate: 48_000,
                    channels: 2,
                    bitrate_bps: 160_000,
                    asc: vec![0x11, 0x90],
                },
                chunks,
            }
        });
        ClipSnapshot {
            video: VideoParams {
                width: 1920,
                height: 1080,
                fps: FPS,
                sps: SPS.to_vec(),
                pps: PPS.to_vec(),
            },
            gops,
            audio,
            start_pts,
            end_pts,
            frame_duration: yoink_media::HNS_PER_SEC / FPS as Hns,
        }
    }
}

/// The bytes of every video sample the writer should include, in order.
pub fn expected_video(snap: &ClipSnapshot) -> Vec<Vec<u8>> {
    snap.gops
        .iter()
        .flat_map(|g| {
            g.samples
                .iter()
                .filter(|s| s.pts < snap.end_pts)
                .map(|s| g.bytes(s).to_vec())
        })
        .collect()
}

/// The bytes of every audio frame the writer should include for track `k`, in order.
pub fn expected_audio(snap: &ClipSnapshot, k: usize) -> Vec<(Hns, Vec<u8>)> {
    let frames: Vec<(Hns, Vec<u8>)> = snap.audio[k]
        .chunks
        .iter()
        .flat_map(|c| {
            c.samples
                .iter()
                // start - 1024 samples <= pts (rounded to samples), pts < end
                .filter(|s| {
                    pts_to_sample(s.pts - snap.start_pts) >= -(AAC_FRAME_SAMPLES as i64)
                        && s.pts < snap.end_pts
                })
                .map(|s| (s.pts, c.bytes(s).to_vec()))
        })
        .collect();
    // A track the edit list would cut entirely is written empty.
    match frames.first() {
        Some(f)
            if -pts_to_sample(f.0 - snap.start_pts)
                >= frames.len() as i64 * AAC_FRAME_SAMPLES as i64 =>
        {
            Vec::new()
        }
        _ => frames,
    }
}

/// A unique temporary directory, deleted on drop.
pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new(tag: &str) -> Self {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let p = std::env::temp_dir().join(format!(
            "yoink-mp4-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The raw tables of one `trak`.
#[derive(Debug, Default)]
pub struct Trak {
    pub tkhd_flags: u32,
    pub alternate_group: u16,
    pub volume: u16,
    pub handler: [u8; 4],
    pub sizes: Vec<u32>,
    pub stsc: Vec<(u32, u32, u32)>,
    pub offsets: Vec<u64>,
    pub co64: bool,
    pub stts: Vec<(u32, u32)>,
    pub stss: Vec<u32>,
    pub elst: Vec<(u64, i64)>,
    pub stsd: Vec<u8>,
    pub udta_name: Option<Vec<u8>>,
}

impl Trak {
    /// File offset of every sample, in sample order.
    pub fn sample_positions(&self) -> Vec<u64> {
        let mut out = Vec::new();
        let mut sample = 0usize;
        for (c, &off) in self.offsets.iter().enumerate() {
            let chunk = c as u32 + 1;
            let per = self
                .stsc
                .iter()
                .rev()
                .find(|e| e.0 <= chunk)
                .map(|e| e.1)
                .unwrap();
            let mut pos = off;
            for _ in 0..per {
                out.push(pos);
                pos += u64::from(self.sizes[sample]);
                sample += 1;
            }
        }
        assert_eq!(sample, self.sizes.len());
        out
    }
}

fn be32(b: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(b[at..at + 4].try_into().unwrap())
}

/// Top-level boxes `(type, start, header_len, size)` and the parsed `trak`s.
/// A top-level box: `(type, start, header_len, size)`.
pub type TopBox = ([u8; 4], usize, usize, usize);

pub fn inspect(file: &[u8]) -> (Vec<TopBox>, Vec<Trak>) {
    let mut top = Vec::new();
    let mut pos = 0;
    while pos < file.len() {
        let (t, h, size) = parse_box_header(&file[pos..]).unwrap();
        top.push((t, pos, h, size));
        pos += size;
    }
    let (_, ms, mh, msz) = *top.iter().find(|b| &b.0 == b"moov").unwrap();
    let moov = &file[ms + mh..ms + msz];
    let mut traks = Vec::new();
    for c in children(moov) {
        let (t, p) = c.unwrap();
        if &t != b"trak" {
            continue;
        }
        let mut tr = Trak::default();
        let tkhd = find(p, b"tkhd").unwrap().unwrap();
        tr.tkhd_flags = be32(tkhd, 0) & 0xff_ffff;
        assert_eq!(tkhd[0], 0, "tkhd version");
        tr.alternate_group = u16::from_be_bytes([tkhd[34], tkhd[35]]);
        tr.volume = u16::from_be_bytes([tkhd[36], tkhd[37]]);
        if let Some(edts) = find(p, b"edts").unwrap() {
            let elst = find(edts, b"elst").unwrap().unwrap();
            assert_eq!(elst[0], 0, "elst version");
            let n = be32(elst, 4) as usize;
            for i in 0..n {
                let e = 8 + i * 12;
                tr.elst.push((
                    u64::from(be32(elst, e)),
                    i64::from(be32(elst, e + 4) as i32),
                ));
                assert_eq!(be32(elst, e + 8), 0x0001_0000);
            }
        }
        if let Some(udta) = find(p, b"udta").unwrap() {
            tr.udta_name = find(udta, b"name").unwrap().map(|n| n.to_vec());
        }
        let mdia = find(p, b"mdia").unwrap().unwrap();
        let hdlr = find(mdia, b"hdlr").unwrap().unwrap();
        tr.handler.copy_from_slice(&hdlr[8..12]);
        let minf = find(mdia, b"minf").unwrap().unwrap();
        let stbl = find(minf, b"stbl").unwrap().unwrap();
        for c in children(stbl) {
            let (t, d) = c.unwrap();
            match &t {
                b"stsd" => tr.stsd = d.to_vec(),
                b"stsz" => {
                    assert_eq!(be32(d, 4), 0);
                    let n = be32(d, 8) as usize;
                    tr.sizes = (0..n).map(|i| be32(d, 12 + 4 * i)).collect();
                }
                b"stsc" => {
                    let n = be32(d, 4) as usize;
                    tr.stsc = (0..n)
                        .map(|i| {
                            let e = 8 + 12 * i;
                            (be32(d, e), be32(d, e + 4), be32(d, e + 8))
                        })
                        .collect();
                }
                b"stco" => {
                    let n = be32(d, 4) as usize;
                    tr.offsets = (0..n).map(|i| u64::from(be32(d, 8 + 4 * i))).collect();
                }
                b"co64" => {
                    tr.co64 = true;
                    let n = be32(d, 4) as usize;
                    tr.offsets = (0..n)
                        .map(|i| u64::from_be_bytes(d[8 + 8 * i..16 + 8 * i].try_into().unwrap()))
                        .collect();
                }
                b"stts" => {
                    let n = be32(d, 4) as usize;
                    tr.stts = (0..n)
                        .map(|i| (be32(d, 8 + 8 * i), be32(d, 12 + 8 * i)))
                        .collect();
                }
                b"stss" => {
                    let n = be32(d, 4) as usize;
                    tr.stss = (0..n).map(|i| be32(d, 8 + 4 * i)).collect();
                }
                _ => {}
            }
        }
        traks.push(tr);
    }
    (top, traks)
}
