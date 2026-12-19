// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Abdeen Industries

//! Box primitives: a big-endian box builder for the writer and a bounds-checked box walker and
//! byte cursor for the reader.

use crate::Mp4Error;

/// Builds boxes into a growable buffer. Box sizes are patched when the box is closed.
#[derive(Default)]
pub(crate) struct BoxWriter {
    pub buf: Vec<u8>,
}

impl BoxWriter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_capacity(cap: usize) -> Self {
        Self {
            buf: Vec::with_capacity(cap),
        }
    }

    pub fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }
    pub fn u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }
    pub fn u24(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_be_bytes()[1..]);
    }
    pub fn u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }
    pub fn u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }
    pub fn i32(&mut self, v: i32) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }
    pub fn i64(&mut self, v: i64) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }
    pub fn bytes(&mut self, v: &[u8]) {
        self.buf.extend_from_slice(v);
    }
    pub fn zeros(&mut self, n: usize) {
        self.buf.resize(self.buf.len() + n, 0);
    }

    /// Writes a box of type `typ` whose payload is produced by `body`.
    pub fn bx(&mut self, typ: &[u8; 4], body: impl FnOnce(&mut Self)) {
        let start = self.buf.len();
        self.u32(0);
        self.bytes(typ);
        body(self);
        self.patch_size(start);
    }

    /// Writes a full box (version and flags) of type `typ`.
    pub fn full(&mut self, typ: &[u8; 4], version: u8, flags: u32, body: impl FnOnce(&mut Self)) {
        self.bx(typ, |w| {
            w.u8(version);
            w.u24(flags);
            body(w);
        });
    }

    fn patch_size(&mut self, start: usize) {
        // The moov of a clip is a few megabytes at most; a 4 GiB index would need more than
        // 500 million samples in RAM. Saturate rather than panic.
        let size = u32::try_from(self.buf.len() - start).unwrap_or(u32::MAX);
        self.buf[start..start + 4].copy_from_slice(&size.to_be_bytes());
    }

    /// Writes an MPEG-4 descriptor (ISO/IEC 14496-1 expandable size) with tag `tag`.
    pub fn descriptor(&mut self, tag: u8, body: impl FnOnce(&mut Self)) {
        let mut inner = BoxWriter::new();
        body(&mut inner);
        self.u8(tag);
        let len = inner.buf.len();
        let mut groups = [0u8; 4];
        let mut n = 0;
        let mut v = len;
        loop {
            groups[n] = (v & 0x7f) as u8;
            n += 1;
            v >>= 7;
            if v == 0 || n == 4 {
                break;
            }
        }
        for i in (0..n).rev() {
            self.u8(groups[i] | if i > 0 { 0x80 } else { 0 });
        }
        self.bytes(&inner.buf);
    }
}

/// A bounds-checked big-endian reader over a byte slice.
pub(crate) struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
    what: &'static str,
}

impl<'a> Cursor<'a> {
    pub fn new(data: &'a [u8], what: &'static str) -> Self {
        Self { data, pos: 0, what }
    }

    pub fn remaining(&self) -> usize {
        self.data.len() - self.pos
    }

    pub fn take(&mut self, n: usize) -> Result<&'a [u8], Mp4Error> {
        if n > self.remaining() {
            return Err(Mp4Error::Truncated(format!(
                "`{}` needs {} more bytes, {} left",
                self.what,
                n,
                self.remaining()
            )));
        }
        let s = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }

    pub fn skip(&mut self, n: usize) -> Result<(), Mp4Error> {
        self.take(n).map(|_| ())
    }

    pub fn rest(&mut self) -> &'a [u8] {
        let s = &self.data[self.pos..];
        self.pos = self.data.len();
        s
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], Mp4Error> {
        let s = self.take(N)?;
        let mut a = [0u8; N];
        a.copy_from_slice(s);
        Ok(a)
    }

    pub fn u8(&mut self) -> Result<u8, Mp4Error> {
        Ok(self.array::<1>()?[0])
    }
    pub fn u16(&mut self) -> Result<u16, Mp4Error> {
        Ok(u16::from_be_bytes(self.array()?))
    }
    pub fn u32(&mut self) -> Result<u32, Mp4Error> {
        Ok(u32::from_be_bytes(self.array()?))
    }
    pub fn i32(&mut self) -> Result<i32, Mp4Error> {
        Ok(i32::from_be_bytes(self.array()?))
    }
    pub fn u64(&mut self) -> Result<u64, Mp4Error> {
        Ok(u64::from_be_bytes(self.array()?))
    }
    pub fn i64(&mut self) -> Result<i64, Mp4Error> {
        Ok(i64::from_be_bytes(self.array()?))
    }
    pub fn fourcc(&mut self) -> Result<[u8; 4], Mp4Error> {
        self.array()
    }

    /// Reads the version byte and the 24-bit flags of a full box.
    pub fn version_flags(&mut self) -> Result<(u8, u32), Mp4Error> {
        let v = self.u32()?;
        Ok(((v >> 24) as u8, v & 0x00ff_ffff))
    }

    /// Reads an entry count and checks that `count * entry_size` bytes are really there, so a
    /// corrupt count can never cause a large allocation.
    pub fn table_count(&mut self, entry_size: usize) -> Result<usize, Mp4Error> {
        let count = self.u32()? as usize;
        match count.checked_mul(entry_size) {
            Some(n) if n <= self.remaining() => Ok(count),
            _ => Err(Mp4Error::Truncated(format!(
                "`{}` declares {} entries of {} bytes, only {} bytes present",
                self.what,
                count,
                entry_size,
                self.remaining()
            ))),
        }
    }
}

/// Parses the header of a box at the start of `data`, which holds the rest of the parent.
/// Returns `(type, header_len, total_len)` with `total_len <= data.len()`.
pub(crate) fn parse_box_header(data: &[u8]) -> Result<([u8; 4], usize, usize), Mp4Error> {
    let mut c = Cursor::new(data, "box header");
    let size32 = c.u32()?;
    let typ = c.fourcc()?;
    let (header, size) = match size32 {
        0 => (8usize, data.len() as u64),
        1 => (16usize, c.u64()?),
        n => (8usize, u64::from(n)),
    };
    if size < header as u64 {
        return Err(Mp4Error::Malformed(format!(
            "box `{}` has size {} smaller than its header",
            fourcc_str(&typ),
            size
        )));
    }
    if size > data.len() as u64 {
        return Err(Mp4Error::Truncated(format!(
            "box `{}` of {} bytes runs past the end of its parent ({} bytes left)",
            fourcc_str(&typ),
            size,
            data.len()
        )));
    }
    Ok((typ, header, size as usize))
}

/// Iterates the child boxes of a container payload, yielding `(type, payload)`.
pub(crate) struct Children<'a> {
    data: &'a [u8],
    failed: bool,
}

pub(crate) fn children(data: &[u8]) -> Children<'_> {
    Children {
        data,
        failed: false,
    }
}

impl<'a> Iterator for Children<'a> {
    type Item = Result<([u8; 4], &'a [u8]), Mp4Error>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.failed || self.data.is_empty() {
            return None;
        }
        match parse_box_header(self.data) {
            Ok((typ, header, total)) => {
                let payload = &self.data[header..total];
                self.data = &self.data[total..];
                Some(Ok((typ, payload)))
            }
            Err(e) => {
                self.failed = true;
                Some(Err(e))
            }
        }
    }
}

/// Finds the first child of type `typ`.
pub(crate) fn find<'a>(data: &'a [u8], typ: &[u8; 4]) -> Result<Option<&'a [u8]>, Mp4Error> {
    for child in children(data) {
        let (t, payload) = child?;
        if &t == typ {
            return Ok(Some(payload));
        }
    }
    Ok(None)
}

/// A printable form of a four-character code.
pub(crate) fn fourcc_str(t: &[u8; 4]) -> String {
    t.iter()
        .map(|&b| {
            if b.is_ascii_graphic() || b == b' ' {
                b as char
            } else {
                '?'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_boxes_get_sizes() {
        let mut w = BoxWriter::new();
        w.bx(b"moov", |w| {
            w.full(b"mvhd", 1, 0x00_0203, |w| w.u32(7));
            w.bx(b"free", |_| {});
        });
        assert_eq!(
            w.buf,
            [
                0, 0, 0, 32, b'm', b'o', b'o', b'v', //
                0, 0, 0, 16, b'm', b'v', b'h', b'd', 1, 0, 2, 3, 0, 0, 0, 7, //
                0, 0, 0, 8, b'f', b'r', b'e', b'e',
            ]
        );
        let (t, h, total) = parse_box_header(&w.buf).unwrap();
        assert_eq!((&t, h, total), (b"moov", 8, 32));
        let kids: Vec<_> = children(&w.buf[8..]).map(|c| c.unwrap()).collect();
        assert_eq!(kids.len(), 2);
        assert_eq!(&kids[0].0, b"mvhd");
        assert_eq!(kids[0].1, &[1, 0, 2, 3, 0, 0, 0, 7]);
        assert_eq!(&kids[1].0, b"free");
        assert!(kids[1].1.is_empty());
        assert_eq!(find(&w.buf[8..], b"free").unwrap(), Some(&[][..]));
        assert_eq!(find(&w.buf[8..], b"trak").unwrap(), None);
    }

    #[test]
    fn integers_are_big_endian() {
        let mut w = BoxWriter::new();
        w.u8(1);
        w.u16(0x0203);
        w.u24(0x040506);
        w.u32(0x0708_090a);
        w.u64(0x0b0c_0d0e_0f10_1112);
        w.i32(-2);
        w.i64(-1);
        w.zeros(2);
        let mut c = Cursor::new(&w.buf, "test");
        assert_eq!(c.u8().unwrap(), 1);
        assert_eq!(c.u16().unwrap(), 0x0203);
        assert_eq!(c.take(3).unwrap(), &[4, 5, 6]);
        assert_eq!(c.u32().unwrap(), 0x0708_090a);
        assert_eq!(c.u64().unwrap(), 0x0b0c_0d0e_0f10_1112);
        assert_eq!(c.i32().unwrap(), -2);
        assert_eq!(c.i64().unwrap(), -1);
        assert_eq!(c.rest(), &[0, 0]);
        assert!(c.u8().is_err());
    }

    #[test]
    fn descriptor_lengths() {
        let mut w = BoxWriter::new();
        w.descriptor(5, |w| w.bytes(&[0x11, 0x90]));
        assert_eq!(w.buf, [5, 2, 0x11, 0x90]);

        let mut w = BoxWriter::new();
        w.descriptor(4, |w| w.zeros(200));
        // 200 = 0b1_1001000 -> 0x81 0x48
        assert_eq!(&w.buf[..3], &[4, 0x81, 0x48]);
        assert_eq!(w.buf.len(), 3 + 200);
    }

    #[test]
    fn header_variants() {
        // 64-bit size.
        let mut d = vec![0, 0, 0, 1, b'm', b'd', b'a', b't'];
        d.extend_from_slice(&20u64.to_be_bytes());
        d.extend_from_slice(&[9, 9, 9, 9]);
        assert_eq!(parse_box_header(&d).unwrap(), (*b"mdat", 16, 20));
        // Size 0: to the end of the parent.
        let d = [0, 0, 0, 0, b'm', b'd', b'a', b't', 1, 2, 3];
        assert_eq!(parse_box_header(&d).unwrap(), (*b"mdat", 8, 11));
        // Smaller than its header.
        let d = [0, 0, 0, 7, b'f', b'r', b'e', b'e'];
        assert!(matches!(parse_box_header(&d), Err(Mp4Error::Malformed(_))));
        let mut d = vec![0, 0, 0, 1, b'f', b'r', b'e', b'e'];
        d.extend_from_slice(&15u64.to_be_bytes());
        assert!(matches!(parse_box_header(&d), Err(Mp4Error::Malformed(_))));
        // Running past the end.
        let d = [0, 0, 0, 9, b'f', b'r', b'e', b'e'];
        assert!(matches!(parse_box_header(&d), Err(Mp4Error::Truncated(_))));
        // Header itself cut.
        assert!(parse_box_header(&[0, 0, 0]).is_err());
        assert!(parse_box_header(&[0, 0, 0, 1, b'a', b'b', b'c', b'd', 0]).is_err());
        // The iterator stops after an error.
        let d = [
            0, 0, 0, 8, b'f', b'r', b'e', b'e', 0, 0, 0, 2, b'x', b'x', b'x', b'x',
        ];
        let items: Vec<_> = children(&d).collect();
        assert_eq!(items.len(), 2);
        assert!(items[0].is_ok());
        assert!(items[1].is_err());
    }

    #[test]
    fn table_count_is_capped_by_bytes() {
        let d = [0, 0, 0, 2, 1, 2, 3, 4, 5, 6, 7, 8];
        assert_eq!(Cursor::new(&d, "t").table_count(4).unwrap(), 2);
        assert!(Cursor::new(&d, "t").table_count(5).is_err());
        let d = [0xff, 0xff, 0xff, 0xff];
        assert!(Cursor::new(&d, "t").table_count(8).is_err());
    }

    #[test]
    fn fourcc_printable() {
        assert_eq!(fourcc_str(b"url "), "url ");
        assert_eq!(fourcc_str(&[0xa9, b'n', b'a', b'm']), "?nam");
    }
}
