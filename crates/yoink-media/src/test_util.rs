// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Test helpers: real parameter sets and a synthetic Annex B builder. Shared by the unit tests
//! and (through `#[path]`) the throughput integration test.

#![allow(dead_code)]

// Real SPS/PPS NAL units (header byte included, no start code). Produced once by hand with
// FFmpeg 7 on the dev machine, then dumped with `od -An -tx1`:
//
//   ffmpeg -f lavfi -i testsrc2=s=WxH:r=60 -frames:v 1 -c:v libx264 -profile:v PROFILE \
//          -pix_fmt yuv420p -bsf:v h264_mp4toannexb -f h264 out.h264
//
// and the same with `-c:v h264_nvenc` for the `_NVENC` constants (NVIDIA driver encoder; its
// SPS carries a VUI with timing info and an emulation-prevention byte).

/// libx264, 1920x1080, High, level 4.2 (coded 1088 rows, cropped to 1080).
pub const SPS_1080_HIGH: &[u8] = &[
    0x67, 0x64, 0x00, 0x2a, 0xac, 0xd9, 0x40, 0x78, 0x02, 0x27, 0xe5, 0xc0, 0x44, 0x00, 0x00, 0x03,
    0x00, 0x04, 0x00, 0x00, 0x03, 0x01, 0xe0, 0x3c, 0x60, 0xc6, 0x58,
];
/// libx264 PPS that goes with [`SPS_1080_HIGH`].
pub const PPS_1080_HIGH: &[u8] = &[0x68, 0xeb, 0xe3, 0xcb, 0x22, 0xc0];
/// libx264, 1280x720, High, level 3.2.
pub const SPS_720_HIGH: &[u8] = &[
    0x67, 0x64, 0x00, 0x20, 0xac, 0xd9, 0x40, 0x50, 0x05, 0xbb, 0x01, 0x10, 0x00, 0x00, 0x03, 0x00,
    0x10, 0x00, 0x00, 0x07, 0x80, 0xf1, 0x83, 0x19, 0x60,
];
/// libx264 PPS that goes with [`SPS_720_HIGH`].
pub const PPS_720_HIGH: &[u8] = &[0x68, 0xeb, 0xe3, 0xcb, 0x22, 0xc0];
/// libx264, 2560x1440, Main, level 5.1.
pub const SPS_1440_MAIN: &[u8] = &[
    0x67, 0x4d, 0x40, 0x33, 0xec, 0xa0, 0x14, 0x00, 0x5a, 0xd8, 0x08, 0x80, 0x00, 0x00, 0x03, 0x00,
    0x80, 0x00, 0x00, 0x3c, 0x07, 0x8c, 0x18, 0xcb,
];
/// libx264 PPS that goes with [`SPS_1440_MAIN`].
pub const PPS_1440_MAIN: &[u8] = &[0x68, 0xeb, 0xe3, 0xcb, 0x20];
/// h264_nvenc, 1920x1080, Main, level 4.2.
pub const SPS_1080_MAIN_NVENC: &[u8] = &[
    0x67, 0x4d, 0x40, 0x2a, 0x96, 0x52, 0x80, 0xf0, 0x04, 0x4f, 0xcb, 0x80, 0x88, 0x00, 0x00, 0x1f,
    0x40, 0x00, 0x0e, 0xa6, 0x07, 0x00, 0x00, 0x03, 0x00, 0xb7, 0x1b, 0x00, 0x00, 0x3d, 0x09, 0x05,
    0xde, 0x51, 0x1f, 0x1c, 0x29, 0x96,
];
/// h264_nvenc PPS that goes with [`SPS_1080_MAIN_NVENC`].
pub const PPS_1080_MAIN_NVENC: &[u8] = &[0x68, 0xeb, 0x8f, 0x20];
/// h264_nvenc, 2560x1440, High, level 5.1.
pub const SPS_1440_HIGH_NVENC: &[u8] = &[
    0x67, 0x64, 0x00, 0x33, 0xac, 0x2c, 0xa5, 0x00, 0xa0, 0x02, 0xd6, 0xc0, 0x44, 0x00, 0x00, 0x0f,
    0xa0, 0x00, 0x07, 0x53, 0x03, 0x80, 0x00, 0x00, 0x5b, 0x8d, 0x80, 0x00, 0x1e, 0x84, 0x82, 0xef,
    0x28, 0x8f, 0x8e, 0x14, 0xcb,
];
/// h264_nvenc PPS that goes with [`SPS_1440_HIGH_NVENC`].
pub const PPS_1440_HIGH_NVENC: &[u8] = &[0x68, 0xeb, 0x8f, 0x2c];

/// Deterministic xorshift64 generator.
pub struct XorShift(pub u64);

impl XorShift {
    pub fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    /// Uniform-ish value in `0..n` (`n > 0`).
    pub fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// One NAL unit of type `ty` (nal_ref_idc 3 for slices and parameter sets) followed by
/// `payload_len` bytes that contain no zero byte and do not end in zero, so no emulation
/// prevention is needed.
pub fn nal(ty: u8, payload_len: usize, seed: u8) -> Vec<u8> {
    let ref_idc = match ty {
        6 | 9 | 12 => 0,
        _ => 0x60,
    };
    let mut v = Vec::with_capacity(payload_len + 1);
    v.push(ref_idc | ty);
    let mut x = seed as u32 | 1;
    for _ in 0..payload_len {
        x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        v.push(((x >> 16) % 255) as u8 + 1);
    }
    v
}

/// Annex B stream of `(start_code_len, nal)` pairs; `start_code_len` is 3 or 4.
pub fn annexb(nals: &[(usize, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    for &(sc, n) in nals {
        if sc == 4 {
            out.push(0);
        }
        out.extend_from_slice(&[0, 0, 1]);
        out.extend_from_slice(n);
    }
    out
}

/// IDR access unit: AUD, SPS, PPS, SEI, IDR slice of `payload_len` bytes.
pub fn idr_au_with(sps: &[u8], pps: &[u8], payload_len: usize, seed: u8) -> Vec<u8> {
    annexb(&[
        (4, &[0x09, 0x10]),
        (4, sps),
        (4, pps),
        (4, &nal(6, 20, seed)),
        (4, &nal(5, payload_len, seed)),
    ])
}

/// IDR access unit with the 1080p High parameter sets.
pub fn idr_au(payload_len: usize, seed: u8) -> Vec<u8> {
    idr_au_with(SPS_1080_HIGH, PPS_1080_HIGH, payload_len, seed)
}

/// IDR access unit without parameter sets: AUD, IDR slice.
pub fn bare_idr_au(payload_len: usize, seed: u8) -> Vec<u8> {
    annexb(&[(4, &[0x09, 0x10]), (3, &nal(5, payload_len, seed))])
}

/// Non-IDR access unit: AUD, P slice of `payload_len` bytes.
pub fn p_au(payload_len: usize, seed: u8) -> Vec<u8> {
    annexb(&[(4, &[0x09, 0x30]), (3, &nal(1, payload_len, seed))])
}
