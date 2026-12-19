// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Minimal Annex B helpers: walking NAL units, checking SPS/PPS/IDR presence, and inserting a
//! sequence header into a keyframe access unit.

/// NAL unit type of a non-IDR slice.
const NAL_SLICE: u8 = 1;
/// NAL unit type of an IDR slice.
pub const NAL_IDR: u8 = 5;
/// NAL unit type of a sequence parameter set.
pub const NAL_SPS: u8 = 7;
/// NAL unit type of a picture parameter set.
pub const NAL_PPS: u8 = 8;
/// NAL unit type of an access unit delimiter.
pub const NAL_AUD: u8 = 9;

#[inline]
fn is_vcl(nal_type: u8) -> bool {
    (NAL_SLICE..=NAL_IDR).contains(&nal_type)
}

const LO: u64 = 0x0101_0101_0101_0101;
const HI: u64 = 0x8080_8080_8080_8080;

/// One NAL unit inside an Annex B buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nal {
    /// Offset of the first start-code byte (`00 00 01` or `00 00 00 01`).
    pub start: usize,
    /// Offset of the NAL header byte (just after the start code).
    pub payload: usize,
    /// Offset one past the last byte of the NAL (the next start code or the end).
    pub end: usize,
    /// `nal_unit_type` (low 5 bits of the header).
    pub nal_type: u8,
}

/// Finds the next start code at or after `from`. Returns `(start_code_offset, payload_offset)`.
///
/// Scans eight bytes at a time for zero bytes and matches four-byte start codes (`00 00 00 01`)
/// whole when present.
fn next_start_code(data: &[u8], from: usize) -> Option<(usize, usize)> {
    let len = data.len();
    if len < 3 {
        return None;
    }
    let last = len - 3;
    let mut i = from;
    while i <= last {
        if let Some(word) = data.get(i..i + 8) {
            let mut bytes = [0u8; 8];
            bytes.copy_from_slice(word);
            let w = u64::from_le_bytes(bytes);
            let z = w.wrapping_sub(LO) & !w & HI;
            if z == 0 {
                i += 8;
                continue;
            }
            let p = i + (z.trailing_zeros() / 8) as usize;
            if p <= last && data[p + 1] == 0 {
                if data[p + 2] == 1 {
                    return Some((p, p + 3));
                }
                if data[p + 2] == 0 && p + 3 < len && data[p + 3] == 1 {
                    return Some((p, p + 4));
                }
            }
            i = p + 1;
        } else {
            if data[i] == 0 && data[i + 1] == 0 {
                if data[i + 2] == 1 {
                    return Some((i, i + 3));
                }
                if data[i + 2] == 0 && i + 3 < len && data[i + 3] == 1 {
                    return Some((i, i + 4));
                }
            }
            i += 1;
        }
    }
    None
}

/// Iterator over the NAL units of an Annex B buffer. Bytes before the first start code are
/// ignored (an Annex B stream has none).
pub struct NalIter<'a> {
    data: &'a [u8],
    next: Option<(usize, usize)>,
}

impl<'a> NalIter<'a> {
    /// Iterates the NAL units of `data`.
    pub fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            next: next_start_code(data, 0),
        }
    }
}

impl Iterator for NalIter<'_> {
    type Item = Nal;

    fn next(&mut self) -> Option<Nal> {
        let (start, payload) = self.next?;
        // The NAL ends at the next start code (four-byte start codes are matched whole).
        let following = next_start_code(self.data, payload);
        let end = following.map_or(self.data.len(), |(s, _)| s);
        self.next = following;
        let nal_type = self.data.get(payload).map_or(0, |b| b & 0x1f);
        Some(Nal {
            start,
            payload,
            end,
            nal_type,
        })
    }
}

/// What an access unit contains, for the keyframe checks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AuSummary {
    /// The buffer starts with a start code (Annex B).
    pub annex_b: bool,
    /// Number of NAL units.
    pub nal_count: usize,
    /// An SPS appears.
    pub has_sps: bool,
    /// A PPS appears.
    pub has_pps: bool,
    /// An IDR slice appears.
    pub has_idr: bool,
    /// SPS and PPS both appear before the first IDR slice, in that order.
    pub sps_pps_before_idr: bool,
}

/// Summarizes the NAL units of one Annex B access unit.
pub fn summarize(au: &[u8]) -> AuSummary {
    let mut s = AuSummary {
        annex_b: next_start_code(au, 0).is_some_and(|(start, _)| start == 0),
        ..AuSummary::default()
    };
    let mut sps_at = None;
    let mut pps_at = None;
    let mut idr_at = None;
    for (i, nal) in NalIter::new(au).enumerate() {
        s.nal_count += 1;
        match nal.nal_type {
            NAL_SPS => {
                s.has_sps = true;
                sps_at.get_or_insert(i);
            }
            NAL_PPS => {
                s.has_pps = true;
                pps_at.get_or_insert(i);
            }
            NAL_IDR => {
                s.has_idr = true;
                idr_at.get_or_insert(i);
            }
            _ => {}
        }
    }
    s.sps_pps_before_idr = match (sps_at, pps_at, idr_at) {
        (Some(a), Some(b), Some(c)) => a < b && b < c,
        _ => false,
    };
    s
}

/// Head-only inspection of one Annex B access unit for the encoder hot path.
///
/// Stops at the first coded slice header byte without scanning the slice payload.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AuHead<'a> {
    /// The first coded slice is an IDR slice.
    pub has_idr: bool,
    /// SPS and PPS both appeared before the first IDR slice, in that order.
    pub sps_pps_before_idr: bool,
    /// The first SPS NAL payload (trailing zero bytes trimmed).
    pub sps: Option<&'a [u8]>,
    /// The first PPS NAL payload (trailing zero bytes trimmed).
    pub pps: Option<&'a [u8]>,
}

/// Inspects only the header NAL units of `au` up to the first coded slice (VCL NAL unit).
///
/// On a normal H.264 access unit, AUD/SPS/PPS/SEI precede the slice, so this inspects a few
/// dozen bytes instead of scanning tens or hundreds of kilobytes of slice data.
pub fn inspect_access_unit(au: &[u8]) -> AuHead<'_> {
    let mut head = AuHead::default();
    let mut next = next_start_code(au, 0);
    let mut sps_at = None;
    let mut pps_at = None;
    let mut idr_at = None;
    let mut idx = 0usize;
    while let Some((_, payload)) = next {
        let Some(&hdr) = au.get(payload) else {
            break;
        };
        let nal_type = hdr & 0x1f;
        if is_vcl(nal_type) {
            if nal_type == NAL_IDR {
                head.has_idr = true;
                idr_at.get_or_insert(idx);
            }
            break;
        }
        let following = next_start_code(au, payload);
        let end = following.map_or(au.len(), |(s, _)| s);
        next = following;
        match nal_type {
            NAL_SPS if head.sps.is_none() => {
                head.sps = Some(trim_trailing_zeros(&au[payload..end]));
                sps_at = Some(idx);
            }
            NAL_PPS if head.pps.is_none() => {
                head.pps = Some(trim_trailing_zeros(&au[payload..end]));
                pps_at = Some(idx);
            }
            _ => {}
        }
        idx += 1;
    }
    head.sps_pps_before_idr = match (sps_at, pps_at, idr_at) {
        (Some(a), Some(b), Some(c)) => a < b && b < c,
        _ => false,
    };
    head
}

/// Writes `sps` and `pps` into `out` normalized with four-byte start codes (`00 00 00 01`).
pub fn write_sequence_header(sps: &[u8], pps: &[u8], out: &mut Vec<u8>) {
    out.clear();
    out.reserve(8 + sps.len() + pps.len());
    out.extend_from_slice(&[0, 0, 0, 1]);
    out.extend_from_slice(sps);
    out.extend_from_slice(&[0, 0, 0, 1]);
    out.extend_from_slice(pps);
}

/// Writes `au` into `out` with `seq_header` (Annex B SPS + PPS) inserted before the first NAL
/// that is not an access unit delimiter. `out` is cleared first and reused, so a buffer kept
/// across calls does not allocate once it is large enough.
pub fn insert_sequence_header(au: &[u8], seq_header: &[u8], out: &mut Vec<u8>) {
    out.clear();
    let mut at = au.len();
    let mut next = next_start_code(au, 0);
    while let Some((start, payload)) = next {
        let nal_type = au.get(payload).map_or(0, |b| b & 0x1f);
        if nal_type != NAL_AUD {
            at = start;
            break;
        }
        next = next_start_code(au, payload);
    }
    out.reserve(au.len() + seq_header.len());
    out.extend_from_slice(&au[..at]);
    out.extend_from_slice(seq_header);
    out.extend_from_slice(&au[at..]);
}

/// Extracts the SPS and PPS NAL units (with their start codes) from an Annex B buffer into
/// `out`, normalized to four-byte start codes. Returns `false` (and leaves `out` empty) unless
/// both are present.
pub fn extract_sequence_header(data: &[u8], out: &mut Vec<u8>) -> bool {
    out.clear();
    let mut sps = false;
    let mut pps = false;
    for nal in NalIter::new(data) {
        if nal.nal_type == NAL_SPS || nal.nal_type == NAL_PPS {
            out.extend_from_slice(&[0, 0, 0, 1]);
            out.extend_from_slice(trim_trailing_zeros(&data[nal.payload..nal.end]));
            sps |= nal.nal_type == NAL_SPS;
            pps |= nal.nal_type == NAL_PPS;
        }
    }
    if !(sps && pps) {
        out.clear();
        return false;
    }
    true
}

fn trim_trailing_zeros(nal: &[u8]) -> &[u8] {
    let mut end = nal.len();
    while end > 1 && nal[end - 1] == 0 {
        end -= 1;
    }
    &nal[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    const AUD: &[u8] = &[0, 0, 0, 1, 0x09, 0xf0];
    const SPS: &[u8] = &[0, 0, 0, 1, 0x67, 0x64, 0x00, 0x28, 0xac];
    const PPS: &[u8] = &[0, 0, 0, 1, 0x68, 0xee, 0x3c, 0x80];
    const IDR: &[u8] = &[0, 0, 1, 0x65, 0x88, 0x84, 0x00, 0x10];
    const SLICE: &[u8] = &[0, 0, 0, 1, 0x41, 0x9a, 0x02];
    const SEI: &[u8] = &[0, 0, 0, 1, 0x06, 0x05, 0x01, 0x80];

    fn cat(parts: &[&[u8]]) -> Vec<u8> {
        parts.concat()
    }

    #[test]
    fn walks_mixed_start_codes() {
        let au = cat(&[AUD, SPS, PPS, IDR]);
        let types: Vec<u8> = NalIter::new(&au).map(|n| n.nal_type).collect();
        assert_eq!(types, vec![9, 7, 8, 5]);
        let nals: Vec<Nal> = NalIter::new(&au).collect();
        assert_eq!(nals[0].start, 0);
        assert_eq!(nals[0].payload, 4);
        assert_eq!(nals[0].end, AUD.len());
        assert_eq!(nals[3].payload, AUD.len() + SPS.len() + PPS.len() + 3);
        assert_eq!(nals[3].end, au.len());
    }

    #[test]
    fn summary_of_keyframe_and_delta() {
        let key = summarize(&cat(&[AUD, SPS, PPS, SEI, IDR]));
        assert!(key.annex_b && key.has_sps && key.has_pps && key.has_idr);
        assert!(key.sps_pps_before_idr);
        assert_eq!(key.nal_count, 5);

        let wrong_order = summarize(&cat(&[PPS, SPS, IDR]));
        assert!(!wrong_order.sps_pps_before_idr);
        let missing = summarize(&cat(&[SPS, IDR]));
        assert!(!missing.sps_pps_before_idr);

        let delta = summarize(&cat(&[AUD, SLICE]));
        assert!(delta.annex_b && !delta.has_idr && !delta.has_sps);

        let avcc = summarize(&[0, 0, 0, 5, 0x65, 1, 2, 3, 4]);
        assert!(!avcc.annex_b);
        assert!(!summarize(&[]).annex_b);
    }

    #[test]
    fn inserts_header_after_aud() {
        let mut out = Vec::new();
        let seq = cat(&[SPS, PPS]);
        insert_sequence_header(&cat(&[AUD, IDR]), &seq, &mut out);
        assert_eq!(out, cat(&[AUD, SPS, PPS, IDR]));
        assert!(summarize(&out).sps_pps_before_idr);

        insert_sequence_header(IDR, &seq, &mut out);
        assert_eq!(out, cat(&[SPS, PPS, IDR]));
    }

    #[test]
    fn extracts_header() {
        let mut out = Vec::new();
        assert!(extract_sequence_header(
            &cat(&[AUD, SPS, PPS, IDR]),
            &mut out
        ));
        assert_eq!(out, cat(&[SPS, PPS]));
        assert!(!extract_sequence_header(&cat(&[AUD, IDR]), &mut out));
        assert!(out.is_empty());
        // Three-byte start codes come out as four-byte ones.
        assert!(extract_sequence_header(
            &[0, 0, 1, 0x67, 1, 0, 0, 1, 0x68, 2],
            &mut out
        ));
        assert_eq!(out, vec![0, 0, 0, 1, 0x67, 1, 0, 0, 0, 1, 0x68, 2]);
    }

    #[test]
    fn inspects_access_unit_head() {
        let key = cat(&[AUD, SPS, PPS, SEI, IDR]);
        let h = inspect_access_unit(&key);
        assert!(h.has_idr && h.sps_pps_before_idr);
        let mut seq = Vec::new();
        write_sequence_header(h.sps.unwrap(), h.pps.unwrap(), &mut seq);
        assert_eq!(seq, cat(&[SPS, PPS]));

        let wrong_buf = cat(&[PPS, SPS, IDR]);
        let wrong_order = inspect_access_unit(&wrong_buf);
        assert!(wrong_order.has_idr && !wrong_order.sps_pps_before_idr);

        let delta_buf = cat(&[AUD, SLICE]);
        let delta = inspect_access_unit(&delta_buf);
        assert!(!delta.has_idr && !delta.sps_pps_before_idr);
        assert!(delta.sps.is_none() && delta.pps.is_none());

        assert!(!inspect_access_unit(&[]).has_idr);
    }
}
