// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! H.264 bitstream utilities: an Annex B scanner, NAL unit classification, Annex B to AVCC
//! conversion and a small sequence parameter set parser (architecture section 9).
//!
//! Nothing in here allocates except [`annexb_to_avcc`], which appends to the caller's buffer.
//! No function panics on arbitrary input.

use std::fmt;

/// Coded slice of a non-IDR picture.
pub const NAL_SLICE: u8 = 1;
/// Coded slice of an IDR picture.
pub const NAL_IDR: u8 = 5;
/// Supplemental enhancement information.
pub const NAL_SEI: u8 = 6;
/// Sequence parameter set.
pub const NAL_SPS: u8 = 7;
/// Picture parameter set.
pub const NAL_PPS: u8 = 8;
/// Access unit delimiter.
pub const NAL_AUD: u8 = 9;
/// Filler data.
pub const NAL_FILLER: u8 = 12;

/// The `nal_unit_type` of a NAL unit, from its first (header) byte.
#[inline]
pub fn nal_type(first_byte: u8) -> u8 {
    first_byte & 0x1f
}

/// Whether `nal_type` is a VCL (coded slice) NAL unit type (1 to 5).
#[inline]
fn is_vcl(nal_type: u8) -> bool {
    (NAL_SLICE..=NAL_IDR).contains(&nal_type)
}

const LO: u64 = 0x0101_0101_0101_0101;
const HI: u64 = 0x8080_8080_8080_8080;

/// Index of the first byte of the next `00 00 01` start code prefix at or after `from`.
///
/// Scans eight bytes at a time for a zero byte (the start of any start code) and only looks at
/// individual bytes in words that contain one.
pub fn find_start_code(data: &[u8], from: usize) -> Option<usize> {
    let len = data.len();
    if len < 3 {
        return None;
    }
    let last = len - 3; // last index at which a start code can begin
    let mut i = from;
    while i <= last {
        if let Some(word) = data.get(i..i + 8) {
            let mut bytes = [0u8; 8];
            bytes.copy_from_slice(word);
            let w = u64::from_le_bytes(bytes);
            // Classic "has zero byte": the lowest flagged byte is always a real zero byte
            // (false positives only appear above a real zero, because of the borrow).
            let z = w.wrapping_sub(LO) & !w & HI;
            if z == 0 {
                i += 8;
                continue;
            }
            let p = i + (z.trailing_zeros() / 8) as usize;
            if p <= last && data[p + 1] == 0 && data[p + 2] == 1 {
                return Some(p);
            }
            i = p + 1;
        } else {
            if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
                return Some(i);
            }
            i += 1;
        }
    }
    None
}

/// Iterator over the NAL units of an Annex B byte stream. See [`nal_units`].
#[derive(Clone, Debug)]
pub struct NalUnits<'a> {
    data: &'a [u8],
    /// Index of the first byte after the current start code, if any.
    next: Option<usize>,
}

/// Iterates the NAL units of `data`, delimited by 3-byte (`00 00 01`) or 4-byte
/// (`00 00 00 01`) start codes. Each item is one NAL unit without its start code and without
/// trailing zero bytes (`trailing_zero_8bits` and the leading zero of a 4-byte start code).
/// Bytes before the first start code and empty NAL units are skipped.
pub fn nal_units(data: &[u8]) -> NalUnits<'_> {
    NalUnits {
        data,
        next: find_start_code(data, 0).map(|p| p + 3),
    }
}

impl<'a> Iterator for NalUnits<'a> {
    type Item = &'a [u8];

    fn next(&mut self) -> Option<&'a [u8]> {
        loop {
            let start = self.next?;
            let end = match find_start_code(self.data, start) {
                Some(p) => {
                    self.next = Some(p + 3);
                    p
                }
                None => {
                    self.next = None;
                    self.data.len()
                }
            };
            let nal = self.data.get(start..end).unwrap_or(&[]);
            if let Some(last) = nal.iter().rposition(|&b| b != 0) {
                return Some(&nal[..=last]);
            }
        }
    }
}

/// What [`annexb_to_avcc`] and [`peek_access_unit`] saw in an access unit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AccessUnitInfo<'a> {
    /// The access unit contains an IDR slice (`nal_unit_type` 5).
    pub has_idr: bool,
    /// The first SPS NAL unit (with its header byte), pointing into the input.
    pub sps: Option<&'a [u8]>,
    /// The first PPS NAL unit (with its header byte), pointing into the input.
    pub pps: Option<&'a [u8]>,
    /// Number of NAL units seen, including the ones that were skipped.
    pub nal_count: u32,
}

impl<'a> AccessUnitInfo<'a> {
    #[inline]
    fn see(&mut self, nal: &'a [u8]) -> u8 {
        self.nal_count = self.nal_count.saturating_add(1);
        let t = nal_type(nal[0]);
        match t {
            NAL_IDR => self.has_idr = true,
            NAL_SPS if self.sps.is_none() => self.sps = Some(nal),
            NAL_PPS if self.pps.is_none() => self.pps = Some(nal),
            _ => {}
        }
        t
    }
}

/// Appends every NAL of `annexb` to `out` as 4-byte big-endian length + payload, skipping SPS,
/// PPS, AUD and filler NAL units. Returns what it saw. SPS/PPS slices point into `annexb`.
///
/// Exactly one copy of each payload is made. If the input has no start code at all, nothing is
/// appended.
pub fn annexb_to_avcc<'a>(annexb: &'a [u8], out: &mut Vec<u8>) -> AccessUnitInfo<'a> {
    let mut info = AccessUnitInfo::default();
    for nal in nal_units(annexb) {
        match info.see(nal) {
            NAL_SPS | NAL_PPS | NAL_AUD | NAL_FILLER => {}
            _ => {
                // A NAL unit longer than 4 GiB cannot be expressed in AVCC; such input is not
                // a real access unit, so it is skipped rather than truncated.
                let Ok(len) = u32::try_from(nal.len()) else {
                    continue;
                };
                out.extend_from_slice(&len.to_be_bytes());
                out.extend_from_slice(nal);
            }
        }
    }
    info
}

/// Looks at the NAL units of `annexb` up to and including the first coded slice and reports
/// whether the access unit is an IDR picture and which SPS/PPS precede the slice data. Cheap:
/// parameter sets, delimiters and SEI come before the slices, and the scan stops at the first
/// VCL NAL header byte without scanning the slice payload.
pub fn peek_access_unit(annexb: &[u8]) -> AccessUnitInfo<'_> {
    let mut info = AccessUnitInfo::default();
    let mut next = find_start_code(annexb, 0).map(|p| p + 3);
    while let Some(start) = next {
        if let Some(&first) = annexb.get(start)
            && first != 0
        {
            let t = nal_type(first);
            if is_vcl(t) {
                info.nal_count = info.nal_count.saturating_add(1);
                if t == NAL_IDR {
                    info.has_idr = true;
                }
                break;
            }
        }
        let end = match find_start_code(annexb, start) {
            Some(p) => {
                next = Some(p + 3);
                p
            }
            None => {
                next = None;
                annexb.len()
            }
        };
        let nal = annexb.get(start..end).unwrap_or(&[]);
        if let Some(last) = nal.iter().rposition(|&b| b != 0)
            && is_vcl(info.see(&nal[..=last]))
        {
            break;
        }
    }
    info
}

/// Errors from [`parse_sps`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum H264Error {
    /// The NAL unit is not a sequence parameter set.
    NotSps,
    /// The data ended before the parser was done.
    Truncated,
    /// A syntax element has a value the standard does not allow.
    Invalid(&'static str),
}

impl fmt::Display for H264Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            H264Error::NotSps => f.write_str("NAL unit is not an SPS"),
            H264Error::Truncated => f.write_str("SPS is truncated"),
            H264Error::Invalid(what) => write!(f, "invalid SPS: {what}"),
        }
    }
}

impl std::error::Error for H264Error {}

/// The fields of a sequence parameter set Yoink needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpsInfo {
    /// `profile_idc` (66 Baseline, 77 Main, 100 High, ...).
    pub profile_idc: u8,
    /// The byte holding `constraint_set0_flag` to `constraint_set5_flag` and the reserved bits.
    pub constraint_flags: u8,
    /// `level_idc` (10 x the level number).
    pub level_idc: u8,
    /// Display width in pixels, after frame cropping.
    pub width: u32,
    /// Display height in pixels, after frame cropping.
    pub height: u32,
}

/// Bit reader over the RBSP of a NAL unit: removes emulation-prevention bytes on the fly.
struct Rbsp<'a> {
    data: &'a [u8],
    pos: usize,
    zeros: u8,
    byte: u8,
    bits_left: u8,
}

impl<'a> Rbsp<'a> {
    fn new(data: &'a [u8]) -> Self {
        Rbsp {
            data,
            pos: 0,
            zeros: 0,
            byte: 0,
            bits_left: 0,
        }
    }

    fn next_byte(&mut self) -> Result<u8, H264Error> {
        loop {
            let b = *self.data.get(self.pos).ok_or(H264Error::Truncated)?;
            self.pos += 1;
            if self.zeros >= 2 && b == 3 {
                self.zeros = 0;
                continue;
            }
            self.zeros = if b == 0 {
                self.zeros.saturating_add(1)
            } else {
                0
            };
            return Ok(b);
        }
    }

    fn bit(&mut self) -> Result<u32, H264Error> {
        if self.bits_left == 0 {
            self.byte = self.next_byte()?;
            self.bits_left = 8;
        }
        self.bits_left -= 1;
        Ok(u32::from((self.byte >> self.bits_left) & 1))
    }

    fn flag(&mut self) -> Result<bool, H264Error> {
        Ok(self.bit()? == 1)
    }

    /// Reads `n <= 32` bits, most significant first.
    fn bits(&mut self, n: u32) -> Result<u32, H264Error> {
        let mut v: u64 = 0;
        for _ in 0..n {
            v = (v << 1) | u64::from(self.bit()?);
        }
        Ok(v as u32)
    }

    /// Unsigned Exp-Golomb code `ue(v)`.
    fn ue(&mut self) -> Result<u32, H264Error> {
        let mut lz = 0u32;
        while self.bit()? == 0 {
            lz += 1;
            if lz > 31 {
                return Err(H264Error::Invalid("Exp-Golomb code too long"));
            }
        }
        let v = (1u64 << lz) - 1 + u64::from(self.bits(lz)?);
        u32::try_from(v).map_err(|_| H264Error::Invalid("Exp-Golomb value out of range"))
    }

    /// Signed Exp-Golomb code `se(v)`.
    fn se(&mut self) -> Result<i64, H264Error> {
        let k = i64::from(self.ue()?);
        Ok(if k & 1 == 1 { (k + 1) / 2 } else { -(k / 2) })
    }

    /// `ue(v)` that must not exceed `max`.
    fn ue_max(&mut self, max: u32, what: &'static str) -> Result<u32, H264Error> {
        let v = self.ue()?;
        if v > max {
            return Err(H264Error::Invalid(what));
        }
        Ok(v)
    }
}

/// Skips one `scaling_list()` of `size` coefficients (7.3.2.1.1.1).
fn skip_scaling_list(r: &mut Rbsp<'_>, size: usize) -> Result<(), H264Error> {
    let mut last: i64 = 8;
    let mut next: i64 = 8;
    for _ in 0..size {
        if next != 0 {
            let delta = r.se()?;
            if !(-128..=127).contains(&delta) {
                return Err(H264Error::Invalid("delta_scale out of range"));
            }
            next = (last + delta + 256) % 256;
        }
        if next != 0 {
            last = next;
        }
    }
    Ok(())
}

/// Profiles whose SPS carries `chroma_format_idc`, bit depths and scaling matrices.
fn has_chroma_info(profile_idc: u8) -> bool {
    matches!(
        profile_idc,
        100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135
    )
}

/// Largest picture dimension accepted, in macroblocks (65 536 pixels).
const MAX_MBS: u32 = 4096;

/// Parses a sequence parameter set. `nal` includes the 1-byte NAL header and may contain
/// emulation-prevention bytes. VUI parameters are not read.
pub fn parse_sps(nal: &[u8]) -> Result<SpsInfo, H264Error> {
    let header = *nal.first().ok_or(H264Error::Truncated)?;
    if nal_type(header) != NAL_SPS {
        return Err(H264Error::NotSps);
    }
    let mut r = Rbsp::new(&nal[1..]);
    let profile_idc = r.bits(8)? as u8;
    let constraint_flags = r.bits(8)? as u8;
    let level_idc = r.bits(8)? as u8;
    r.ue_max(31, "seq_parameter_set_id")?;

    let mut chroma_format_idc = 1;
    let mut separate_colour_plane = false;
    if has_chroma_info(profile_idc) {
        chroma_format_idc = r.ue_max(3, "chroma_format_idc")?;
        if chroma_format_idc == 3 {
            separate_colour_plane = r.flag()?;
        }
        r.ue_max(6, "bit_depth_luma_minus8")?;
        r.ue_max(6, "bit_depth_chroma_minus8")?;
        r.flag()?; // qpprime_y_zero_transform_bypass_flag
        if r.flag()? {
            // seq_scaling_matrix_present_flag
            let lists = if chroma_format_idc != 3 { 8 } else { 12 };
            for i in 0..lists {
                if r.flag()? {
                    skip_scaling_list(&mut r, if i < 6 { 16 } else { 64 })?;
                }
            }
        }
    }

    r.ue_max(12, "log2_max_frame_num_minus4")?;
    match r.ue_max(2, "pic_order_cnt_type")? {
        0 => {
            r.ue_max(12, "log2_max_pic_order_cnt_lsb_minus4")?;
        }
        1 => {
            r.flag()?; // delta_pic_order_always_zero_flag
            r.se()?; // offset_for_non_ref_pic
            r.se()?; // offset_for_top_to_bottom_field
            let n = r.ue_max(255, "num_ref_frames_in_pic_order_cnt_cycle")?;
            for _ in 0..n {
                r.se()?; // offset_for_ref_frame[i]
            }
        }
        _ => {}
    }
    r.ue()?; // max_num_ref_frames
    r.flag()?; // gaps_in_frame_num_value_allowed_flag
    let width_mbs = r.ue_max(MAX_MBS - 1, "pic_width_in_mbs_minus1")? + 1;
    let height_map_units = r.ue_max(MAX_MBS - 1, "pic_height_in_map_units_minus1")? + 1;
    let frame_mbs_only = r.flag()?;
    if !frame_mbs_only {
        r.flag()?; // mb_adaptive_frame_field_flag
    }
    r.flag()?; // direct_8x8_inference_flag

    let field_factor = if frame_mbs_only { 1 } else { 2 };
    let width = width_mbs * 16;
    let height = height_map_units * 16 * field_factor;

    let (mut crop_w, mut crop_h) = (0u64, 0u64);
    if r.flag()? {
        // frame_cropping_flag
        let left = u64::from(r.ue()?);
        let right = u64::from(r.ue()?);
        let top = u64::from(r.ue()?);
        let bottom = u64::from(r.ue()?);
        let chroma_array_type = if separate_colour_plane {
            0
        } else {
            chroma_format_idc
        };
        let (unit_x, unit_y) = match chroma_array_type {
            0 => (1, u64::from(field_factor)),
            1 => (2, 2 * u64::from(field_factor)),
            2 => (2, u64::from(field_factor)),
            _ => (1, u64::from(field_factor)),
        };
        crop_w = (left + right) * unit_x;
        crop_h = (top + bottom) * unit_y;
    }
    if crop_w >= u64::from(width) || crop_h >= u64::from(height) {
        return Err(H264Error::Invalid("frame cropping larger than the picture"));
    }
    Ok(SpsInfo {
        profile_idc,
        constraint_flags,
        level_idc,
        width: width - crop_w as u32,
        height: height - crop_h as u32,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::*;

    fn collect(data: &[u8]) -> Vec<Vec<u8>> {
        nal_units(data).map(|n| n.to_vec()).collect()
    }

    /// Byte-by-byte reference implementation of the scanner.
    fn reference(data: &[u8]) -> Vec<Vec<u8>> {
        let mut starts = Vec::new();
        let mut i = 0;
        while i + 3 <= data.len() {
            if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
                starts.push(i);
                i += 3;
            } else {
                i += 1;
            }
        }
        let mut out = Vec::new();
        for (k, &s) in starts.iter().enumerate() {
            let end = starts.get(k + 1).copied().unwrap_or(data.len());
            let mut nal = data[s + 3..end].to_vec();
            while nal.last() == Some(&0) {
                nal.pop();
            }
            if !nal.is_empty() {
                out.push(nal);
            }
        }
        out
    }

    #[test]
    fn mixed_start_codes_and_trailing_zeros() {
        let a = [0x09, 0xf0];
        let b = [0x67, 0x64, 0x00, 0x2a, 0xac];
        let c = [0x65, 0x88, 0x84, 0x00, 0x00, 0x03, 0x01, 0x22];
        let mut data = vec![0, 0, 0, 1];
        data.extend_from_slice(&a);
        data.extend_from_slice(&[0, 0, 1]);
        data.extend_from_slice(&b);
        data.extend_from_slice(&[0, 0, 0, 0, 0, 1]); // trailing_zero_8bits + 4-byte start code
        data.extend_from_slice(&c);
        data.extend_from_slice(&[0, 0]); // trailing zeros at the end
        let nals = collect(&data);
        assert_eq!(nals, vec![a.to_vec(), b.to_vec(), c.to_vec()]);
        assert_eq!(nals, reference(&data));
    }

    #[test]
    fn emulation_prevention_is_not_a_start_code() {
        let payload = [0x41, 0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x03, 0x00, 0x05];
        let mut data = vec![0, 0, 1];
        data.extend_from_slice(&payload);
        assert_eq!(collect(&data), vec![payload.to_vec()]);
    }

    #[test]
    fn degenerate_inputs() {
        assert!(collect(&[]).is_empty());
        assert!(collect(&[0]).is_empty());
        assert!(collect(&[0, 0]).is_empty());
        assert!(collect(&[0, 0, 1]).is_empty());
        assert!(collect(&[0, 0, 0, 1]).is_empty());
        assert!(collect(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]).is_empty());
        assert!(collect(&[0; 100]).is_empty());
        // Garbage before the first start code is ignored; a start code at the very end yields
        // nothing.
        let data = [7, 7, 7, 0, 0, 1, 0x41, 0x99, 0, 0, 0, 1];
        assert_eq!(collect(&data), vec![vec![0x41, 0x99]]);
        // Back-to-back start codes (empty NAL units) are skipped.
        let data = [0, 0, 1, 0, 0, 1, 0x41, 0, 0, 1];
        assert_eq!(collect(&data), vec![vec![0x41]]);
        let mut out = Vec::new();
        let info = annexb_to_avcc(&[1, 2, 3, 4, 5, 6, 7, 8, 9], &mut out);
        assert!(out.is_empty());
        assert_eq!(info, AccessUnitInfo::default());
    }

    #[test]
    fn start_code_at_every_alignment() {
        for pre in 0..20 {
            for post in 1..20 {
                let mut data = vec![0x55u8; pre];
                data.extend_from_slice(&[0, 0, 1]);
                data.extend(std::iter::repeat_n(0x66u8, post));
                assert_eq!(
                    collect(&data),
                    vec![vec![0x66u8; post]],
                    "pre {pre} post {post}"
                );
            }
        }
    }

    #[test]
    fn random_bytes_match_reference_and_never_panic() {
        let mut rng = XorShift(0x1234_5678_9abc_def0);
        for round in 0..3000 {
            let len = (rng.next() % 300) as usize;
            // Bias towards zeros and ones so start codes are frequent.
            let data: Vec<u8> = (0..len)
                .map(|_| match rng.next() % 4 {
                    0 => 0,
                    1 => 1,
                    _ => rng.next() as u8,
                })
                .collect();
            assert_eq!(collect(&data), reference(&data), "round {round}");
            let mut out = Vec::new();
            let _ = annexb_to_avcc(&data, &mut out);
            let _ = peek_access_unit(&data);
            let _ = parse_sps(&data);
            if !data.is_empty() {
                let mut sps = data.clone();
                sps[0] = 0x67;
                let _ = parse_sps(&sps);
            }
        }
    }

    #[test]
    fn avcc_conversion() {
        let sei = nal(NAL_SEI, 30, 3);
        let idr1 = nal(NAL_IDR, 1000, 5);
        let idr2 = nal(NAL_IDR, 77, 9);
        let au = annexb(&[
            (4, &[0x09, 0xf0]),
            (4, SPS_1080_HIGH),
            (3, PPS_1080_HIGH),
            (3, &sei),
            (4, &nal(NAL_FILLER, 10, 1)),
            (4, &idr1),
            (3, &idr2),
        ]);
        let mut out = vec![0xaa]; // existing content is kept
        let info = annexb_to_avcc(&au, &mut out);
        assert!(info.has_idr);
        assert_eq!(info.sps, Some(SPS_1080_HIGH));
        assert_eq!(info.pps, Some(PPS_1080_HIGH));
        assert_eq!(info.nal_count, 7);
        let mut expect = vec![0xaa];
        for n in [&sei, &idr1, &idr2] {
            expect.extend_from_slice(&(n.len() as u32).to_be_bytes());
            expect.extend_from_slice(n);
        }
        assert_eq!(out, expect);

        let peek = peek_access_unit(&au);
        assert!(peek.has_idr);
        assert_eq!(peek.sps, Some(SPS_1080_HIGH));
        assert_eq!(peek.pps, Some(PPS_1080_HIGH));
        assert_eq!(peek.nal_count, 6);

        let p = p_au(500, 1);
        let mut out = Vec::new();
        let info = annexb_to_avcc(&p, &mut out);
        assert!(!info.has_idr);
        assert_eq!(info.sps, None);
        assert_eq!(info.nal_count, 2);
        assert_eq!(out.len(), 4 + 1 + 500); // length, NAL header, payload
        assert_eq!(nal_type(out[4]), NAL_SLICE);
        assert!(!peek_access_unit(&p).has_idr);
    }

    #[test]
    fn real_sps_values() {
        let cases: [(&[u8], u8, u8, u32, u32); 5] = [
            (SPS_1080_HIGH, 100, 42, 1920, 1080),
            (SPS_720_HIGH, 100, 32, 1280, 720),
            (SPS_1440_MAIN, 77, 51, 2560, 1440),
            (SPS_1080_MAIN_NVENC, 77, 42, 1920, 1080),
            (SPS_1440_HIGH_NVENC, 100, 51, 2560, 1440),
        ];
        for (sps, profile, level, w, h) in cases {
            let info = parse_sps(sps).unwrap();
            assert_eq!(info.profile_idc, profile);
            assert_eq!(info.level_idc, level);
            assert_eq!(info.constraint_flags, sps[2]);
            assert_eq!((info.width, info.height), (w, h));
        }
    }

    #[test]
    fn truncated_sps_is_an_error() {
        for sps in [
            SPS_1080_HIGH,
            SPS_720_HIGH,
            SPS_1440_MAIN,
            SPS_1080_MAIN_NVENC,
            SPS_1440_HIGH_NVENC,
        ] {
            // The parser stops before the VUI, so only cuts inside the fields it reads fail;
            // find the shortest prefix that parses and check that every shorter one fails.
            let full = parse_sps(sps).unwrap();
            let mut min_ok = sps.len();
            for len in (0..sps.len()).rev() {
                match parse_sps(&sps[..len]) {
                    Ok(info) => {
                        assert_eq!(info, full);
                        min_ok = len;
                    }
                    Err(_) => break,
                }
            }
            for len in 0..min_ok {
                assert!(parse_sps(&sps[..len]).is_err(), "len {len}");
            }
            assert!(min_ok > 4);
        }
        assert_eq!(parse_sps(&[]), Err(H264Error::Truncated));
        assert_eq!(parse_sps(PPS_1080_HIGH), Err(H264Error::NotSps));
    }

    #[test]
    fn garbage_sps_is_an_error() {
        // All-zero payload: an Exp-Golomb code that never ends.
        let mut bad = vec![0x67, 100, 0, 40];
        bad.extend_from_slice(&[0u8; 16]);
        assert!(parse_sps(&bad).is_err());
        // Cropping larger than the picture.
        let mut w = BitWriter::default();
        w.bits(66, 8);
        w.bits(0, 8);
        w.bits(30, 8);
        w.ue(0); // sps id
        w.ue(0); // log2_max_frame_num_minus4
        w.ue(2); // poc type 2
        w.ue(1); // max_num_ref_frames
        w.bits(0, 1);
        w.ue(0); // 16 px wide
        w.ue(0); // 16 px high
        w.bits(1, 1); // frame_mbs_only
        w.bits(1, 1); // direct_8x8
        w.bits(1, 1); // cropping
        w.ue(8);
        w.ue(0);
        w.ue(0);
        w.ue(0);
        let mut sps = vec![0x67];
        sps.extend(w.finish());
        assert!(matches!(parse_sps(&sps), Err(H264Error::Invalid(_))));
    }

    #[test]
    fn synthetic_sps_variants() {
        // High 4:2:2 profile with scaling lists, poc type 1, interlaced, cropping.
        let mut w = BitWriter::default();
        w.bits(122, 8);
        w.bits(0, 8);
        w.bits(41, 8);
        w.ue(0); // sps id
        w.ue(2); // chroma_format_idc 4:2:2
        w.ue(2); // bit depth luma 10
        w.ue(2); // bit depth chroma 10
        w.bits(0, 1); // qpprime
        w.bits(1, 1); // scaling matrix present
        for i in 0..8 {
            match i {
                // Full 4x4 and 8x8 lists: every coefficient coded.
                0 | 6 => {
                    w.bits(1, 1);
                    for _ in 0..(if i == 0 { 16 } else { 64 }) {
                        w.se(0);
                    }
                }
                // Early end: 8 -> 11 -> 6 -> 0 (useDefaultScalingMatrixFlag-style stop).
                2 => {
                    w.bits(1, 1);
                    w.se(3);
                    w.se(-5);
                    w.se(-6);
                }
                _ => w.bits(0, 1),
            }
        }
        w.ue(4); // log2_max_frame_num_minus4
        w.ue(1); // poc type 1
        w.bits(0, 1);
        w.se(-3);
        w.se(2);
        w.ue(3);
        w.se(1);
        w.se(-1);
        w.se(7);
        w.ue(4); // max_num_ref_frames
        w.bits(0, 1);
        w.ue(119); // 1920
        w.ue(33); // 34 map units -> 1088 rows interlaced
        w.bits(0, 1); // frame_mbs_only = 0
        w.bits(1, 1); // mbaff
        w.bits(1, 1); // direct_8x8
        w.bits(1, 1); // cropping
        w.ue(0);
        w.ue(4); // 4 * 2 = 8 px right
        w.ue(0);
        w.ue(2); // 2 * (1 * 2) = 4 rows bottom
        w.bits(0, 1); // no VUI
        let mut sps = vec![0x67];
        sps.extend(w.finish());
        let info = parse_sps(&sps).unwrap();
        assert_eq!(info.profile_idc, 122);
        assert_eq!((info.width, info.height), (1912, 1084));
    }

    /// Minimal MSB-first bit writer with emulation prevention, for synthetic SPS tests.
    #[derive(Default)]
    struct BitWriter {
        bits: Vec<bool>,
    }

    impl BitWriter {
        fn bits(&mut self, v: u32, n: u32) {
            for i in (0..n).rev() {
                self.bits.push((v >> i) & 1 == 1);
            }
        }
        fn ue(&mut self, v: u32) {
            let x = v as u64 + 1;
            let n = 64 - x.leading_zeros();
            for _ in 0..n - 1 {
                self.bits.push(false);
            }
            for i in (0..n).rev() {
                self.bits.push((x >> i) & 1 == 1);
            }
        }
        fn se(&mut self, v: i32) {
            self.ue(if v > 0 {
                2 * v as u32 - 1
            } else {
                2 * (-v) as u32
            });
        }
        fn finish(mut self) -> Vec<u8> {
            self.bits.push(true); // rbsp_stop_one_bit
            while !self.bits.len().is_multiple_of(8) {
                self.bits.push(false);
            }
            let raw: Vec<u8> = self
                .bits
                .chunks(8)
                .map(|c| c.iter().fold(0u8, |a, &b| (a << 1) | b as u8))
                .collect();
            let mut out = Vec::new();
            let mut zeros = 0;
            for b in raw {
                if zeros >= 2 && b <= 3 {
                    out.push(3);
                    zeros = 0;
                }
                out.push(b);
                zeros = if b == 0 { zeros + 1 } else { 0 };
            }
            out
        }
    }
}
