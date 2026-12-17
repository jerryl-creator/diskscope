//! File carving: finding files by their content when the filesystem that
//! listed them is gone (a formatted card, a "RAW" drive, a wiped table).
//!
//! Every 512-byte boundary is checked for the start of a known format
//! (files begin on a cluster, and clusters on sector boundaries). The file's
//! length comes from walking its own structure: JPEG segments, PNG chunks,
//! MP4 boxes, the RIFF size, the ZIP end record… A file is assumed to be
//! stored in one piece, which holds for most photos and videos written by
//! cameras and phones. Found files are returned as a [`Listing`], so the
//! Recover files table, previews and copying work on them unchanged.

use super::{Condition, Data, Item, Listing, Run};
use crate::rawio::Volume;
use std::io;

const SECTOR: u64 = 512;
const CHUNK: usize = 4 << 20;
/// Bytes each format's start test may look at.
const HEAD: usize = 32;

/// Reads a volume through one buffer: the search loads each chunk into it,
/// and the format readers measure files from the same bytes, so a file is
/// read from the disk once (raw device reads on Windows bypass the cache).
struct Cursor<'a, V: Volume + ?Sized> {
    vol: &'a V,
    end: u64,
    cache: Vec<u8>,
    at: u64,
}

impl<'a, V: Volume + ?Sized> Cursor<'a, V> {
    fn new(vol: &'a V, end: u64) -> Self {
        Cursor { vol, end, cache: Vec::new(), at: 0 }
    }
    fn byte(&mut self, pos: u64) -> Option<u8> {
        if pos >= self.end {
            return None;
        }
        if pos < self.at || pos >= self.at + self.cache.len() as u64 {
            let start = pos / SECTOR * SECTOR;
            let len = (1u64 << 20).min(self.end - start) as usize;
            self.cache.resize(len, 0);
            if self.vol.read_at(start, &mut self.cache).is_err() {
                self.cache.clear();
                return None;
            }
            self.at = start;
        }
        self.cache.get((pos - self.at) as usize).copied()
    }
    /// Loads [pos, pos + len) into the buffer; false if it cannot be read.
    fn load(&mut self, pos: u64, len: usize) -> bool {
        self.cache.resize(len, 0);
        if self.vol.read_at(pos, &mut self.cache).is_err() {
            self.cache.clear();
            return false;
        }
        self.at = pos;
        true
    }
    /// Whether the buffer holds [pos, pos + len).
    fn holds(&self, pos: u64, len: usize) -> bool {
        self.at <= pos && pos + len as u64 <= self.at + self.cache.len() as u64
    }
    /// First 0xFF byte in [from, limit): a whole buffer at a time.
    fn next_ff(&mut self, from: u64, limit: u64) -> Option<u64> {
        let mut p = from;
        while p < limit {
            self.byte(p)?; // loads the block holding p
            let lo = (p - self.at) as usize;
            let hi = ((limit - self.at).min(self.cache.len() as u64)) as usize;
            if let Some(k) = self.cache[lo..hi].iter().position(|&b| b == 0xFF) {
                return Some(p + k as u64);
            }
            p = self.at + hi as u64;
        }
        None
    }
    fn bytes<const N: usize>(&mut self, pos: u64) -> Option<[u8; N]> {
        let mut out = [0u8; N];
        for (i, b) in out.iter_mut().enumerate() {
            *b = self.byte(pos + i as u64)?;
        }
        Some(out)
    }
    fn be16(&mut self, pos: u64) -> Option<u64> {
        self.bytes::<2>(pos).map(|b| u16::from_be_bytes(b) as u64)
    }
    fn be32(&mut self, pos: u64) -> Option<u64> {
        self.bytes::<4>(pos).map(|b| u32::from_be_bytes(b) as u64)
    }
    fn le32(&mut self, pos: u64) -> Option<u64> {
        self.bytes::<4>(pos).map(|b| u32::from_le_bytes(b) as u64)
    }
    /// First position of `needle` in [from, until): read a block at a
    /// time (blocks overlap by the needle's length, so no match is missed).
    fn find(&mut self, from: u64, until: u64, needle: &[u8]) -> Option<u64> {
        let until = until.min(self.end);
        let n = needle.len();
        let mut buf = Vec::new();
        let mut p = from;
        while p + n as u64 <= until {
            let len = ((until - p) as usize).min(1 << 20);
            buf.resize(len, 0);
            self.vol.read_at(p, &mut buf).ok()?;
            if let Some(k) = buf.windows(n).position(|w| w == needle) {
                return Some(p + k as u64);
            }
            p += (len - n + 1) as u64;
        }
        None
    }
}

/// One format: name, folder label, test on the first `HEAD` bytes, and a
/// function giving (length, extension) from the start offset.
/// Reads a format's structure from its start: (length, extension).
type Measure = fn(&mut Cursor<'_, dyn Volume + '_>, u64) -> Option<(u64, &'static str)>;

struct Kind {
    folder: &'static str,
    test: fn(&[u8]) -> bool,
    measure: Measure,
    /// The length is checked against the file's own structure, so no other
    /// file starts inside it and the search skips over it. RIFF and BMP only
    /// state a size in the header: if that is wrong, skipping would hide
    /// the files after it.
    walked: bool,
}

const KINDS: &[Kind] = &[
    Kind { folder: "Photos (JPEG)", test: |b| b[0] == 0xFF && b[1] == 0xD8 && b[2] == 0xFF && (b[3] & 0xF0 == 0xE0 || b[3] == 0xDB || b[3] == 0xEE), measure: jpeg, walked: true },
    Kind { folder: "Pictures (PNG)", test: |b| b.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR"[..8].as_ref()), measure: png, walked: true },
    Kind { folder: "Pictures (GIF)", test: |b| b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a"), measure: gif, walked: true },
    Kind { folder: "Pictures (BMP)", test: |b| b.starts_with(b"BM") && b[6..10] == [0, 0, 0, 0] && u32::from_le_bytes([b[14], b[15], b[16], b[17]]) >= 12, measure: bmp, walked: false },
    Kind { folder: "Videos and photos (MP4, MOV, HEIC)", test: |b| &b[4..8] == b"ftyp" && u32::from_be_bytes([b[0], b[1], b[2], b[3]]) >= 16 && b[8..12].iter().all(|c| c.is_ascii_graphic() || *c == b' '), measure: isobmff, walked: true },
    Kind { folder: "Media (AVI, WAV, WebP)", test: |b| &b[..4] == b"RIFF" && matches!(&b[8..12], b"AVI " | b"WAVE" | b"WEBP"), measure: riff, walked: false },
    Kind { folder: "Videos (MKV, WebM)", test: |b| b.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]), measure: ebml, walked: true },
    Kind { folder: "Camera RAW and TIFF (CR2, NEF, ARW, DNG…)", test: |b| tiff_head(b).is_some(), measure: tiff, walked: true },
    Kind { folder: "Camera RAW and TIFF (CR2, NEF, ARW, DNG…)", test: |b| b.starts_with(b"FUJIFILMCCD-RAW "), measure: raf, walked: true },
    Kind { folder: "Documents (PDF)", test: |b| b.starts_with(b"%PDF-1.") || b.starts_with(b"%PDF-2."), measure: pdf, walked: true },
    Kind { folder: "Documents and archives (ZIP, Office)", test: |b| b.starts_with(b"PK\x03\x04") && b[4] < 64, measure: zip, walked: true },
];

fn jpeg(c: &mut Cursor<'_, dyn Volume + '_>, s: u64) -> Option<(u64, &'static str)> {
    let limit = s + (96 << 20);
    let mut p = s + 2;
    loop {
        if c.byte(p)? != 0xFF {
            return None;
        }
        let mut m = c.byte(p + 1)?;
        while m == 0xFF {
            p += 1; // fill bytes
            m = c.byte(p + 1)?;
        }
        p += 2;
        match m {
            0xD9 => return Some((p - s, "jpg")),
            0x01 | 0xD0..=0xD7 => continue,
            _ => {}
        }
        let len = c.be16(p)?;
        if len < 2 {
            return None;
        }
        p += len;
        if m == 0xDA {
            // Entropy-coded data: up to the next marker that is not a
            // stuffed 0xFF00 or a restart marker.
            loop {
                p = c.next_ff(p, limit)?;
                let n = c.byte(p + 1)?;
                if n == 0xFF {
                    p += 1; // fill byte: the marker may follow
                    continue;
                }
                if n != 0 && !(0xD0..=0xD7).contains(&n) {
                    break;
                }
                p += 2;
            }
        }
        if p > limit {
            return None;
        }
    }
}

fn png(c: &mut Cursor<'_, dyn Volume + '_>, s: u64) -> Option<(u64, &'static str)> {
    let mut p = s + 8;
    for _ in 0..1_000_000 {
        let len = c.be32(p)?;
        let ty = c.bytes::<4>(p + 4)?;
        if !ty.iter().all(u8::is_ascii_alphabetic) || len > (256 << 20) {
            return None;
        }
        p += 12 + len;
        if &ty == b"IEND" {
            return Some((p - s, "png"));
        }
    }
    None
}

fn gif(c: &mut Cursor<'_, dyn Volume + '_>, s: u64) -> Option<(u64, &'static str)> {
    let flags = c.byte(s + 10)?;
    let mut p = s + 13 + if flags & 0x80 != 0 { 3 << ((flags & 7) + 1) } else { 0 };
    let sub_blocks = |c: &mut Cursor<'_, dyn Volume + '_>, mut p: u64| -> Option<u64> {
        loop {
            let n = c.byte(p)? as u64;
            p += 1 + n;
            if n == 0 {
                return Some(p);
            }
        }
    };
    for _ in 0..100_000 {
        match c.byte(p)? {
            0x3B => return Some((p + 1 - s, "gif")),
            0x21 => p = sub_blocks(c, p + 2)?,
            0x2C => {
                let f = c.byte(p + 9)?;
                p += 10 + if f & 0x80 != 0 { 3 << ((f & 7) + 1) } else { 0 };
                p = sub_blocks(c, p + 1)?; // after the LZW minimum code size
            }
            _ => return None,
        }
    }
    None
}

fn bmp(c: &mut Cursor<'_, dyn Volume + '_>, s: u64) -> Option<(u64, &'static str)> {
    let size = c.le32(s + 2)?;
    let data = c.le32(s + 10)?;
    ((54..=(256 << 20)).contains(&size) && data < size).then_some((size, "bmp"))
}

fn isobmff(c: &mut Cursor<'_, dyn Volume + '_>, s: u64) -> Option<(u64, &'static str)> {
    let brand = c.bytes::<4>(s + 8)?;
    let ext = match &brand {
        b"qt  " => "mov",
        b"crx " => "cr3",
        b"heic" | b"heix" | b"mif1" | b"msf1" | b"hevc" => "heic",
        b"avif" => "avif",
        b"M4A " | b"M4B " => "m4a",
        b if b.starts_with(b"3g") => "3gp",
        _ => "mp4",
    };
    let mut p = s;
    let mut boxes = 0;
    while let Some(size) = c.be32(p) {
        let Some(ty) = c.bytes::<4>(p + 4) else { break };
        if !ty.iter().all(|b| b.is_ascii_alphanumeric() || *b == b' ' || *b == 0xA9) {
            break;
        }
        let size = match size {
            1 => u64::from_be_bytes(c.bytes::<8>(p + 8)?),
            0 => return None, // "to the end of the file": unknown length
            n => n,
        };
        let Some(end) = p.checked_add(size).filter(|&e| size >= 8 && e - s <= (8u64 << 30)) else { break };
        p = end;
        boxes += 1;
    }
    (boxes >= 2).then_some((p - s, ext))
}

/// TIFF-style header: (little-endian, first IFD offset). Plain TIFF ("II*\0",
/// "MM\0*") and the RAW variants with their own magic number: Olympus ORF
/// ("IIRO", "IIRS", "MMOR") and Panasonic RW2 ("IIU\0").
fn tiff_head(b: &[u8]) -> Option<(bool, u32)> {
    let le = match b.get(..4)? {
        b"II*\0" | b"IIRO" | b"IIRS" | b"IIU\0" => true,
        b"MM\0*" | b"MMOR" => false,
        _ => return None,
    };
    let a = [b[4], b[5], b[6], b[7]];
    let ifd = if le { u32::from_le_bytes(a) } else { u32::from_be_bytes(a) };
    // The first directory follows the header closely in every camera file.
    (8..=(1 << 20)).contains(&ifd).then_some((le, ifd))
}

/// Size of one value of a TIFF field type (0 for unknown types).
fn tiff_type_size(ty: u16) -> u64 {
    match ty {
        1 | 2 | 6 | 7 => 1,
        3 | 8 => 2,
        4 | 9 | 11 | 13 => 4,
        5 | 10 | 12 => 8,
        16..=18 => 8, // BigTIFF types, seen in some maker notes
        _ => 0,
    }
}

/// Camera RAW files built on TIFF (CR2, NEF, ARW, DNG, PEF, ORF, RW2, SRW…)
/// and plain TIFF. They have no end marker: the length is where the last
/// piece of data ends, found by walking every directory (the IFD chain,
/// SubIFDs, Exif) and every block they point to: image strips and tiles,
/// embedded previews, and values too large for their entry.
fn tiff(c: &mut Cursor<'_, dyn Volume + '_>, s: u64) -> Option<(u64, &'static str)> {
    let head = c.bytes::<16>(s)?;
    let (le, first) = tiff_head(&head)?;
    let u16_ = |c: &mut Cursor<'_, dyn Volume + '_>, p: u64| c.bytes::<2>(p).map(|b| if le { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) });
    let u32_ = |c: &mut Cursor<'_, dyn Volume + '_>, p: u64| c.bytes::<4>(p).map(|b| if le { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) } as u64);
    const MAX: u64 = 2 << 30;
    let mut end = 8u64;
    let mut image = false; // some image data is referenced
    let mut make = [0u8; 8];
    let mut dng = false;
    let mut todo = vec![first as u64];
    let mut seen = std::collections::HashSet::new();
    while let Some(off) = todo.pop() {
        if seen.len() >= 64 {
            break; // more directories than any camera writes: a loop
        }
        if !(8..MAX).contains(&off) || !seen.insert(off) {
            continue;
        }
        let n = u16_(c, s + off)? as u64;
        if n == 0 || n > 1000 {
            // The first directory must be real; a bad later link is ignored.
            if off == first as u64 {
                return None;
            }
            continue;
        }
        end = end.max(off + 2 + n * 12 + 4);
        let mut strips: [Vec<u64>; 2] = [Vec::new(), Vec::new()]; // offsets, byte counts
        let mut jpeg = (0u64, 0u64);
        let mut bad = 0;
        for i in 0..n {
            let e = s + off + 2 + i * 12;
            let tag = u16_(c, e)?;
            let ty = u16_(c, e + 2)?;
            let count = u32_(c, e + 4)?;
            let size = tiff_type_size(ty);
            if size == 0 {
                bad += 1;
                continue;
            }
            let bytes = size * count;
            // Values over 4 bytes live elsewhere, at the offset in the entry.
            let value_at = if bytes > 4 {
                let o = u32_(c, e + 8)?;
                if o + bytes > MAX {
                    bad += 1;
                    continue;
                }
                end = end.max(o + bytes);
                o
            } else {
                off + 2 + i * 12 + 8
            };
            // Reads value k of a SHORT/LONG array.
            let nth = |c: &mut Cursor<'_, dyn Volume + '_>, k: u64| match ty {
                3 => u16_(c, s + value_at + k * 2).map(|v| v as u64),
                4 | 13 => u32_(c, s + value_at + k * 4),
                _ => None,
            };
            match tag {
                0x0111 | 0x0144 | 0x0117 | 0x0145 => {
                    let w = usize::from(matches!(tag, 0x0117 | 0x0145));
                    for k in 0..count.min(1 << 16) {
                        strips[w].push(nth(c, k)?);
                    }
                }
                0x0201 => jpeg.0 = nth(c, 0)?,
                0x0202 => jpeg.1 = nth(c, 0)?,
                // SubIFDs, Exif, GPS, interoperability, DNG private data
                // (Sony keeps its SR2 directory there).
                0x014A | 0x8769 | 0x8825 | 0xA005 => {
                    for k in 0..count.min(32) {
                        todo.push(nth(c, k)?);
                    }
                }
                0x010F if ty == 2 => {
                    for (k, b) in make.iter_mut().enumerate().take(count.min(8) as usize) {
                        *b = c.byte(s + value_at + k as u64)?;
                    }
                }
                0xC612 => dng = true,
                _ => {}
            }
        }
        if bad * 2 > n {
            if off == first as u64 {
                return None;
            }
            continue;
        }
        let [offs, counts] = strips;
        if !offs.is_empty() && offs.len() == counts.len() {
            for (o, l) in offs.iter().zip(&counts) {
                let e = o.checked_add(*l).filter(|&e| e <= MAX)?;
                end = end.max(e);
                image |= *l > 0;
            }
        }
        if jpeg.1 > 0 {
            end = end.max(jpeg.0.checked_add(jpeg.1).filter(|&e| e <= MAX)?);
            image = true;
        }
        if let Some(next) = u32_(c, s + off + 2 + n * 12).filter(|&o| o != 0) {
            todo.push(next);
        }
    }
    if !image || end < 1024 {
        return None;
    }
    // TIFF keeps blocks on even offsets: a last block of odd length is
    // followed by one padding byte that ends the file.
    let end = end.next_multiple_of(2);
    let make = String::from_utf8_lossy(&make).to_ascii_uppercase();
    let ext = match &head[..4] {
        b"IIRO" | b"IIRS" | b"MMOR" => "orf",
        b"IIU\0" => "rw2",
        _ if &head[8..10] == b"CR" => "cr2",
        _ if dng => "dng",
        _ if make.starts_with("NIKON") => "nef",
        _ if make.starts_with("SONY") => "arw",
        _ if make.starts_with("PENTAX") || make.starts_with("RICOH") => "pef",
        _ if make.starts_with("SAMSUNG") => "srw",
        _ if make.starts_with("OLYMPUS") || make.starts_with("OM ") => "orf",
        _ if make.starts_with("KODAK") || make.starts_with("EASTMAN") => "dcr",
        _ => "tif",
    };
    Some((end, ext))
}

/// Fujifilm RAF: a header with offset and length of the preview JPEG, the
/// sensor metadata and the raw data, big-endian at byte 84.
fn raf(c: &mut Cursor<'_, dyn Volume + '_>, s: u64) -> Option<(u64, &'static str)> {
    let mut end = 0u64;
    for k in 0..3 {
        let (o, l) = (c.be32(s + 84 + k * 8)?, c.be32(s + 88 + k * 8)?);
        if o == 0 && l == 0 {
            continue;
        }
        if o < 92 || o + l > (2 << 30) {
            return None;
        }
        end = end.max(o + l);
    }
    (end >= 1024).then_some((end, "raf"))
}

fn riff(c: &mut Cursor<'_, dyn Volume + '_>, s: u64) -> Option<(u64, &'static str)> {
    let size = c.le32(s + 4)? + 8;
    let ext = match &c.bytes::<4>(s + 8)? {
        b"AVI " => "avi",
        b"WAVE" => "wav",
        _ => "webp",
    };
    (size > 12).then_some((size, ext))
}

/// EBML variable-length size: (value, bytes used); all-ones means unknown.
fn vint(c: &mut Cursor<'_, dyn Volume + '_>, p: u64) -> Option<(u64, u64)> {
    let first = c.byte(p)?;
    let n = first.leading_zeros() as u64 + 1;
    if n > 8 {
        return None;
    }
    let mut v = (first as u64) & (0xFF >> n);
    for i in 1..n {
        v = v << 8 | c.byte(p + i)? as u64;
    }
    let unknown = v == (1u64 << (7 * n)) - 1;
    Some((if unknown { u64::MAX } else { v }, n))
}

/// EBML element ID (1 to 4 bytes, marker bits kept) and its length.
fn ebml_id(c: &mut Cursor<'_, dyn Volume + '_>, p: u64) -> Option<(u32, u64)> {
    let first = c.byte(p)?;
    let n = first.leading_zeros() as u64 + 1;
    if n > 4 {
        return None;
    }
    let mut id = first as u32;
    for i in 1..n {
        id = id << 8 | c.byte(p + i)? as u32;
    }
    Some((id, n))
}

/// Top-level elements of a Matroska Segment: SeekHead, Info, Tracks,
/// Cluster, Cues, Chapters, Tags, Attachments, Void, CRC-32.
const SEGMENT_CHILDREN: &[u32] = &[0x114D_9B74, 0x1549_A966, 0x1654_AE6B, CLUSTER, 0x1C53_BB6B, 0x1043_A770, 0x1254_C367, 0x1941_A469, 0xEC, 0xBF];
const CLUSTER: u32 = 0x1F43_B675;
/// Inside a Cluster: Timestamp, SimpleBlock, BlockGroup, Position,
/// PrevSize, SilentTracks, Void, CRC-32.
const CLUSTER_CHILDREN: &[u32] = &[0xE7, 0xA3, 0xA0, 0xA7, 0xAB, 0x5854, 0xEC, 0xBF];

/// End of the run of elements from `p` whose IDs are in `ids`. Live
/// recordings (OBS, browsers) write the Segment and Clusters with an
/// unknown size; a Cluster like that is walked through its children.
fn ebml_walk(c: &mut Cursor<'_, dyn Volume + '_>, mut p: u64, limit: u64, ids: &[u32], in_cluster: bool) -> Option<u64> {
    let mut elements = 0u32;
    while p < limit {
        let Some((id, n)) = ebml_id(c, p) else { break };
        if !ids.contains(&id) {
            break;
        }
        let Some((size, m)) = vint(c, p + n) else { break };
        let body = p + n + m;
        p = match size {
            u64::MAX if id == CLUSTER && !in_cluster => ebml_walk(c, body, limit, CLUSTER_CHILDREN, true)?,
            u64::MAX => return None,
            _ => body.checked_add(size)?,
        };
        elements += 1;
    }
    (elements > 0 && p <= limit).then_some(p)
}

fn ebml(c: &mut Cursor<'_, dyn Volume + '_>, s: u64) -> Option<(u64, &'static str)> {
    let (hsize, n) = vint(c, s + 4)?;
    if hsize == u64::MAX {
        return None;
    }
    let head_end = (s + 4 + n).checked_add(hsize)?;
    let doc = c.find(s + 4 + n, head_end, b"webm");
    // Segment element 0x18538067 follows the header.
    if c.bytes::<4>(head_end)? != [0x18, 0x53, 0x80, 0x67] {
        return None;
    }
    let (seg, m) = vint(c, head_end + 4)?;
    let body = head_end + 4 + m;
    let end = if seg == u64::MAX { ebml_walk(c, body, s.saturating_add(16 << 30), SEGMENT_CHILDREN, false)? } else { body.checked_add(seg)? };
    Some((end - s, if doc.is_some() { "webm" } else { "mkv" }))
}

fn pdf(c: &mut Cursor<'_, dyn Volume + '_>, s: u64) -> Option<(u64, &'static str)> {
    let limit = s + (512 << 20);
    let mut end = c.find(s, limit, b"%%EOF")? + 5;
    // Another PDF starting first means this one's end was overwritten: its
    // "%%EOF" belongs to the next file.
    if c.find(s + 5, end, b"%PDF-").is_some() {
        return None;
    }
    // Incremental updates add another %%EOF soon after.
    while let Some(next) = c.find(end, (end + (64 << 10)).min(limit), b"%%EOF") {
        if c.find(end, next, b"%PDF-").is_some() {
            break;
        }
        end = next + 5;
    }
    while matches!(c.byte(end), Some(b'\r' | b'\n')) {
        end += 1;
    }
    Some((end - s, "pdf"))
}

fn zip(c: &mut Cursor<'_, dyn Volume + '_>, s: u64) -> Option<(u64, &'static str)> {
    let eocd = c.find(s, s + (512 << 20), b"PK\x05\x06")?;
    let comment = c.bytes::<2>(eocd + 20).map(u16::from_le_bytes)? as u64;
    // The central directory sits right before the end record, at an
    // offset counted from the archive's start: otherwise this end record
    // belongs to a later archive (the start of this one survived, its end
    // did not). ZIP64 (offset 0xFFFFFFFF) is taken as it is.
    let (cd_size, cd_off) = (c.le32(eocd + 12)?, c.le32(eocd + 16)?);
    if cd_off != 0xFFFF_FFFF && cd_off + cd_size != eocd - s {
        return None;
    }
    let len = eocd + 22 + comment - s;
    let head = (s + 30, (s + len).min(s + (256 << 10)));
    let has = |c: &mut Cursor<'_, dyn Volume + '_>, n: &[u8]| c.find(head.0, head.1, n).is_some();
    let ext = if has(c, b"word/") {
        "docx"
    } else if has(c, b"xl/") {
        "xlsx"
    } else if has(c, b"ppt/") {
        "pptx"
    } else if has(c, b"opendocument.text") {
        "odt"
    } else if has(c, b"opendocument.spreadsheet") {
        "ods"
    } else if has(c, b"epub+zip") {
        "epub"
    } else {
        "zip"
    };
    Some((len, ext))
}

/// Searches `vol` (of `total` bytes) for files by content. `progress`
/// gets the bytes searched and files found, and returns false to stop.
pub fn search(vol: &(impl Volume + ?Sized), total: u64, progress: impl FnMut(u64, usize) -> bool) -> io::Result<Listing> {
    search_free(vol, total, None, progress)
}

/// Like [`search`], but skips space that `used` marks as belonging to
/// existing files: much faster on a full drive, and the files that are
/// still there are not "found" again.
pub fn search_free(vol: &(impl Volume + ?Sized), total: u64, used: Option<&super::Used>, mut progress: impl FnMut(u64, usize) -> bool) -> io::Result<Listing> {
    let dynvol: &dyn Volume = &DynVol(vol);
    let mut cur = Cursor::new(dynvol, total);
    let mut items: Vec<Item> = Vec::new();
    let mut names: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    // One copy of each kind's folder name for all its finds.
    let mut folders: std::collections::HashMap<&'static str, std::sync::Arc<str>> = std::collections::HashMap::new();
    let mut incomplete = 0usize;
    let mut pos = 0u64;
    // Bytes up to here belong to a file already found: no headers inside.
    let mut skip_to = 0u64;
    while pos < total {
        if !progress(pos, items.len()) {
            break;
        }
        let n = (CHUNK as u64).min(total - pos) as usize;
        let end = pos + n as u64;
        // Inside a file already found, or all in use by existing files:
        // nothing to look at, so not even read.
        let start = skip_to.div_ceil(SECTOR) * SECTOR;
        if start >= end || used.is_some_and(|u| u.all_used(pos, n as u64)) {
            pos = end;
            continue;
        }
        let from = pos.max(start);
        let len = (end - from) as usize;
        if !cur.load(from, len) {
            pos = end; // unreadable area: go on
            continue;
        }
        let mut at = from;
        while at + HEAD as u64 <= end {
            if at >= skip_to && !used.is_some_and(|u| u.is_used(at)) {
                // A reader that looked far ahead (a false start) moved the
                // buffer: load the rest of this chunk again.
                if !cur.holds(at, HEAD) && !cur.load(at, (end - at) as usize) {
                    break;
                }
                let mut head = [0u8; HEAD];
                let o = (at - cur.at) as usize;
                head.copy_from_slice(&cur.cache[o..o + HEAD]);
                if let Some(kind) = KINDS.iter().find(|kd| (kd.test)(&head)) {
                    match (kind.measure)(&mut cur, at).filter(|(len, _)| at.checked_add(*len).is_some_and(|e| e <= total)) {
                        Some((len, ext)) => {
                            let n = items.len() + 1;
                            // Photos and videos carry their capture time: name
                            // them by it, so a pile of finds sorts by date.
                            let taken = match ext {
                                "jpg" => exif_date(&mut cur, at),
                                // RAF: the EXIF is in the preview JPEG it starts with.
                                "raf" => cur.be32(at + 84).and_then(|o| exif_date(&mut cur, at + o)),
                                "mp4" | "mov" | "m4a" | "3gp" | "cr3" => movie_date(&mut cur, at, len),
                                "cr2" | "nef" | "arw" | "dng" | "pef" | "srw" | "orf" | "rw2" | "dcr" | "tif" => raw_date(&mut cur, at),
                                _ => None,
                            };
                            let name = match taken {
                                Some(t) => {
                                    let (y, mo, d, h, mi, sec) = super::civil(t);
                                    let base = format!("{y:04}-{mo:02}-{d:02} {h:02}.{mi:02}.{sec:02}");
                                    let k = names.entry(format!("{base}.{ext}")).or_insert(0usize);
                                    *k += 1;
                                    if *k == 1 { format!("{base}.{ext}") } else { format!("{base} ({k}).{ext}") }
                                }
                                None => format!("found-{n:06}.{ext}"),
                            };
                            items.push(Item {
                                record: n as u64,
                                name,
                                folder: folders.entry(kind.folder).or_insert_with(|| kind.folder.into()).clone(),
                                size: len,
                                modified: taken.unwrap_or(0).clamp(0, u32::MAX as i64) as u32,
                                deleted: true,
                                condition: Condition::Good,
                                data: Data::Runs(vec![Run { lcn: Some(at / SECTOR), clusters: len.div_ceil(SECTOR) }]),
                            });
                            if kind.walked {
                                skip_to = at + len;
                            }
                        }
                        None => incomplete += 1,
                    }
                }
            }
            at += SECTOR;
        }
        pos = end;
    }
    progress(pos.min(total), items.len());
    let count = items.len();
    Ok(Listing {
        items,
        cluster: SECTOR,
        base: 0,
        deleted: count,
        note: Some(crate::tf!("Found by content, so names and folders are lost (photos and videos are named by the time they were taken); each file is assumed to be stored in one piece (true for most camera and phone files).{} {incomplete} more start(s) had no readable end and were left out.",
            if used.is_some() { crate::t!(" Only free space was searched: files that still exist were skipped.") } else { "" }
        )),
    })
}

/// A search by content on `vol`. With `free_only`, space used by existing
/// files is skipped (NTFS, FAT, exFAT); if that map cannot be read, the
/// whole source is searched and the listing's note says so.
pub fn search_volume(vol: &(impl Volume + ?Sized), total: u64, free_only: bool, progress: impl FnMut(u64, usize) -> bool) -> io::Result<Listing> {
    let used = if free_only { super::used_space(vol).ok() } else { None };
    let mut l = search_free(vol, total, used.as_ref(), progress)?;
    if free_only && used.is_none() {
        let n = l.note.get_or_insert_with(String::new);
        n.push_str(crate::t!(" The map of used space could not be read, so everything was searched: files that still exist are found too."));
    }
    Ok(l)
}

/// Plausible capture times only: 1990 to 2100.
fn plausible(t: i64) -> Option<i64> {
    (631_152_000..4_102_444_800).contains(&t).then_some(t)
}

/// "YYYY:MM:DD HH:MM:SS" (EXIF) as Unix seconds.
fn exif_text(b: &[u8]) -> Option<i64> {
    let s = std::str::from_utf8(b.get(..19)?).ok()?;
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, mo, d, h, mi, sec) = (n(0..4)?, n(5..7)?, n(8..10)?, n(11..13)?, n(14..16)?, n(17..19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || sec > 60 {
        return None;
    }
    plausible(super::unix_time(y, mo, d, h, mi, sec))
}

/// Capture time from a JPEG's EXIF block: DateTimeOriginal, else DateTime.
fn exif_date(c: &mut Cursor<'_, dyn Volume + '_>, s: u64) -> Option<i64> {
    // APP segments come first; EXIF is APP1 starting "Exif\0\0".
    let mut p = s + 2;
    for _ in 0..16 {
        if c.byte(p)? != 0xFF {
            return None;
        }
        let m = c.byte(p + 1)?;
        let len = c.be16(p + 2)?;
        if m == 0xE1 && c.bytes::<6>(p + 4)? == *b"Exif\0\0" {
            let n = (len.saturating_sub(8)).min(64 << 10) as usize;
            let mut t = vec![0u8; n];
            for (i, b) in t.iter_mut().enumerate() {
                *b = c.byte(p + 10 + i as u64)?;
            }
            return tiff_date(&t);
        }
        if !(0xE0..=0xEF).contains(&m) && m != 0xDB && m != 0xFE {
            return None;
        }
        p += 2 + len;
    }
    None
}

/// Capture time of a TIFF-based file: the same EXIF fields as a JPEG's,
/// with offsets from the start of the file.
fn raw_date(c: &mut Cursor<'_, dyn Volume + '_>, s: u64) -> Option<i64> {
    let n = (64u64 << 10).min(c.end - s) as usize;
    let mut t = vec![0u8; n];
    for (i, b) in t.iter_mut().enumerate() {
        *b = c.byte(s + i as u64)?;
    }
    // ORF and RW2 have their own magic number; the layout is TIFF's.
    let magic = if t[0] == b'I' { b"*\0" } else { b"\0*" };
    t[2..4].copy_from_slice(magic);
    tiff_date(&t)
}

/// DateTimeOriginal (Exif IFD 0x9003) or DateTime (IFD0 0x0132) in a TIFF block.
fn tiff_date(t: &[u8]) -> Option<i64> {
    let le = match t.get(..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let u16_ = |o: usize| t.get(o..o + 2).map(|b| if le { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) });
    let u32_ = |o: usize| t.get(o..o + 4).map(|b| {
        let a = [b[0], b[1], b[2], b[3]];
        if le { u32::from_le_bytes(a) } else { u32::from_be_bytes(a) }
    });
    // Entries of the IFD at `off`: (tag, value or offset).
    let ifd = |off: usize| -> Vec<(u16, u32)> {
        let n = u16_(off).unwrap_or(0).min(512) as usize;
        (0..n).filter_map(|i| Some((u16_(off + 2 + i * 12)?, u32_(off + 2 + i * 12 + 8)?))).collect()
    };
    let text_at = |o: u32| t.get(o as usize..).and_then(exif_text);
    let ifd0 = ifd(u32_(4)? as usize);
    let exif = ifd0.iter().find(|(tag, _)| *tag == 0x8769).map(|&(_, o)| ifd(o as usize)).unwrap_or_default();
    exif.iter()
        .find(|(tag, _)| *tag == 0x9003 || *tag == 0x9004)
        .and_then(|&(_, o)| text_at(o))
        .or_else(|| ifd0.iter().find(|(tag, _)| *tag == 0x0132).and_then(|&(_, o)| text_at(o)))
}

/// Creation time from an MP4/MOV movie header (moov → mvhd), stored as
/// seconds since 1904.
fn movie_date(c: &mut Cursor<'_, dyn Volume + '_>, s: u64, len: u64) -> Option<i64> {
    const FROM_1904: i64 = 2_082_844_800;
    let end = s + len;
    let mut p = s;
    while p + 8 <= end {
        let size = c.be32(p)?;
        let ty = c.bytes::<4>(p + 4)?;
        let size = if size == 1 { u64::from_be_bytes(c.bytes::<8>(p + 8)?) } else { size };
        if size < 8 {
            return None;
        }
        let box_end = p.checked_add(size)?;
        if &ty == b"moov" {
            let mut q = p + 8;
            while q + 8 <= box_end {
                let (n, t) = (c.be32(q)?, c.bytes::<4>(q + 4)?);
                if &t == b"mvhd" {
                    let ct = if c.byte(q + 8)? == 1 { u64::from_be_bytes(c.bytes::<8>(q + 12)?) as i64 } else { c.be32(q + 12)? as i64 };
                    return plausible(ct - FROM_1904);
                }
                if n < 8 {
                    return None;
                }
                q = q.checked_add(n)?;
            }
            return None;
        }
        p = box_end;
    }
    None
}

/// `dyn Volume` for any volume, so the format readers take one type.
struct DynVol<'a, V: Volume + ?Sized>(&'a V);

impl<V: Volume + ?Sized> Volume for DynVol<'_, V> {
    fn read_at(&self, off: u64, buf: &mut [u8]) -> io::Result<()> {
        self.0.read_at(off, buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recover::read_item;


    fn jpeg_file(body: usize) -> Vec<u8> {
        let mut f = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10];
        f.extend_from_slice(b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0");
        f.extend_from_slice(&[0xFF, 0xDB, 0x00, 0x04, 0x00, 0x01]); // tiny DQT
        f.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x04, 0x01, 0x00]); // SOS
        for i in 0..body {
            let b = (i * 31 % 251) as u8;
            f.push(b);
            if b == 0xFF {
                f.push(0x00); // stuffed
            }
        }
        f.extend_from_slice(&[0xFF, 0xD0, 0x12, 0x34]); // a restart marker inside
        f.extend_from_slice(&[0xFF, 0xD9]);
        f
    }

    fn png_file(n: usize) -> Vec<u8> {
        let mut f = b"\x89PNG\r\n\x1a\n".to_vec();
        for (ty, len) in [(&b"IHDR"[..], 13usize), (b"IDAT", n), (b"IEND", 0)] {
            f.extend_from_slice(&(len as u32).to_be_bytes());
            f.extend_from_slice(ty);
            f.extend((0..len).map(|i| (i % 7) as u8));
            f.extend_from_slice(&[1, 2, 3, 4]); // CRC (not checked)
        }
        f
    }

    fn mp4_file(n: usize) -> Vec<u8> {
        let mut f = Vec::new();
        f.extend_from_slice(&24u32.to_be_bytes());
        f.extend_from_slice(b"ftypisom\0\0\x02\0isomiso2");
        f.extend_from_slice(&((n + 8) as u32).to_be_bytes());
        f.extend_from_slice(b"mdat");
        f.extend((0..n).map(|i| (i % 200) as u8));
        f.extend_from_slice(&16u32.to_be_bytes());
        f.extend_from_slice(b"moov\0\0\0\x08mvhd");
        f
    }

    fn zip_file(name: &str) -> Vec<u8> {
        let mut f = b"PK\x03\x04\x14\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0".to_vec();
        f.extend_from_slice(&(name.len() as u16).to_le_bytes());
        f.extend_from_slice(&[0, 0]);
        f.extend_from_slice(name.as_bytes());
        let cd_off = f.len() as u32;
        f.extend_from_slice(b"PK\x01\x02 central directory ");
        f.extend_from_slice(name.as_bytes());
        let cd_size = f.len() as u32 - cd_off;
        f.extend_from_slice(b"PK\x05\x06\0\0\0\0\x01\0\x01\0");
        f.extend_from_slice(&cd_size.to_le_bytes());
        f.extend_from_slice(&cd_off.to_le_bytes());
        f.extend_from_slice(&[0, 0]);
        f
    }

    /// A JPEG whose EXIF (APP1) holds DateTimeOriginal, in either byte order.
    fn jpeg_with_exif(date: &str, le: bool) -> Vec<u8> {
        let w16 = |v: u16| if le { v.to_le_bytes() } else { v.to_be_bytes() };
        let w32 = |v: u32| if le { v.to_le_bytes() } else { v.to_be_bytes() };
        let mut t: Vec<u8> = if le { b"II".to_vec() } else { b"MM".to_vec() };
        t.extend_from_slice(&w16(42));
        t.extend_from_slice(&w32(8)); // IFD0 at 8
        // IFD0: one entry, ExifIFD pointer -> 26
        t.extend_from_slice(&w16(1));
        t.extend_from_slice(&w16(0x8769));
        t.extend_from_slice(&w16(4));
        t.extend_from_slice(&w32(1));
        t.extend_from_slice(&w32(26));
        t.extend_from_slice(&w32(0));
        // Exif IFD at 26: DateTimeOriginal (ASCII, 20) -> 44
        t.extend_from_slice(&w16(1));
        t.extend_from_slice(&w16(0x9003));
        t.extend_from_slice(&w16(2));
        t.extend_from_slice(&w32(20));
        t.extend_from_slice(&w32(44));
        t.extend_from_slice(&w32(0));
        t.extend_from_slice(date.as_bytes());
        t.push(0);
        let mut app1 = b"Exif\0\0".to_vec();
        app1.extend_from_slice(&t);
        let mut f = vec![0xFF, 0xD8, 0xFF, 0xE1];
        f.extend_from_slice(&((app1.len() + 2) as u16).to_be_bytes());
        f.extend_from_slice(&app1);
        f.extend_from_slice(&jpeg_file(5_000)[2..]);
        f
    }

    #[test]
    fn photos_and_videos_are_named_by_capture_time() {
        let mut img = vec![0u8; 4 << 20];
        put(&mut img, 0, &jpeg_with_exif("2025:07:14 18:03:22", true));
        put(&mut img, 512 * 100, &jpeg_with_exif("2025:07:14 18:03:22", false)); // same second
        let mut mp4 = mp4_file(10_000);
        // moov's mvhd (v0) with a creation time: 2024-01-02 03:04:05 UTC.
        let created = (super::super::unix_time(2024, 1, 2, 3, 4, 5) + 2_082_844_800) as u32;
        let mut moov = Vec::new();
        moov.extend_from_slice(&28u32.to_be_bytes());
        moov.extend_from_slice(b"moov");
        moov.extend_from_slice(&20u32.to_be_bytes());
        moov.extend_from_slice(b"mvhd\0\0\0\0");
        moov.extend_from_slice(&created.to_be_bytes());
        moov.extend_from_slice(&created.to_be_bytes());
        let cut = mp4.len() - 16; // replace the plain moov
        mp4.truncate(cut);
        mp4.extend_from_slice(&moov);
        put(&mut img, 512 * 300, &mp4);
        let l = search(img.as_slice(), img.len() as u64, |_, _| true).unwrap();
        let names: Vec<&str> = l.items.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["2025-07-14 18.03.22.jpg", "2025-07-14 18.03.22 (2).jpg", "2024-01-02 03.04.05.mp4"]);
        assert_eq!(l.items[0].modified as i64, super::super::unix_time(2025, 7, 14, 18, 3, 22));
    }

    /// On a FAT32 image with one kept and one deleted JPEG, a free-space
    /// search finds only the deleted one; a full search finds both.
    #[test]
    fn free_space_search_skips_existing_files() {
        use std::process::Command;
        let ok = |c: &str| Command::new(c).arg("--version").output().is_ok() || Command::new(c).arg("-V").output().is_ok();
        if !ok("mkfs.fat") || !ok("mcopy") {
            eprintln!("mkfs.fat / mtools not installed: skipped");
            return;
        }
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/ptest/carvefree-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let img = dir.join("card.img");
        std::fs::File::create(&img).unwrap().set_len(64 << 20).unwrap();
        let run = |c: &str, a: &[&str]| assert!(Command::new(c).args(a).output().unwrap().status.success(), "{c} {a:?}");
        let p = img.to_str().unwrap();
        run("mkfs.fat", &["-F", "32", p]);
        let (keep, gone) = (jpeg_file(150_000), jpeg_file(90_000));
        std::fs::write(dir.join("keep.jpg"), &keep).unwrap();
        std::fs::write(dir.join("gone.jpg"), &gone).unwrap();
        run("mcopy", &["-i", p, dir.join("keep.jpg").to_str().unwrap(), "::/keep.jpg"]);
        run("mcopy", &["-i", p, dir.join("gone.jpg").to_str().unwrap(), "::/gone.jpg"]);
        run("mdel", &["-i", p, "::/gone.jpg"]);
        let vol = std::fs::read(&img).unwrap();
        let used = crate::recover::used_space(vol.as_slice()).unwrap();
        let all = search(vol.as_slice(), vol.len() as u64, |_, _| true).unwrap();
        let free = search_free(vol.as_slice(), vol.len() as u64, Some(&used), |_, _| true).unwrap();
        assert_eq!(all.items.len(), 2, "full search finds both");
        assert_eq!(free.items.len(), 1, "free space only: just the deleted one");
        assert_eq!(read_item(vol.as_slice(), &free, 0, u64::MAX).unwrap().0, gone);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn mkv_live(clusters: usize) -> Vec<u8> {
        // EBML header with DocType "webm", then a Segment and Clusters of
        // unknown size (all ones), as browsers and OBS write while recording.
        let mut f = vec![0x1A, 0x45, 0xDF, 0xA3, 0x87, 0x42, 0x82, 0x84]; // header of 7 bytes: DocType, 4 bytes
        f.extend_from_slice(b"webm");
        f.extend_from_slice(&[0x18, 0x53, 0x80, 0x67, 0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);
        f.extend_from_slice(&[0x15, 0x49, 0xA9, 0x66, 0x83, 1, 2, 3]); // Info, 3 bytes
        for k in 0..clusters {
            f.extend_from_slice(&[0x1F, 0x43, 0xB6, 0x75, 0xFF]); // Cluster, unknown size
            f.extend_from_slice(&[0xE7, 0x81, k as u8]); // Timestamp
            for _ in 0..3 {
                f.extend_from_slice(&[0xA3, 0x40, 0x80]); // SimpleBlock, 128 bytes
                f.extend((0..128).map(|i| (i * 7 + k) as u8));
            }
        }
        f
    }

    #[test]
    fn live_recordings_with_unknown_sizes_are_found() {
        let mut img = vec![0u8; 1 << 20];
        let f = mkv_live(5);
        put(&mut img, 512 * 4, &f);
        let l = search(img.as_slice(), img.len() as u64, |_, _| true).unwrap();
        assert_eq!(l.items.len(), 1);
        assert_eq!(l.items[0].name, "found-000001.webm");
        assert_eq!(l.items[0].size, f.len() as u64);
    }

    /// A start whose end is lost must not swallow the files after it.
    #[test]
    fn a_lost_end_does_not_hide_later_files() {
        let mut img = vec![0u8; 4 << 20];
        // A ZIP start whose end was overwritten, a photo, then a whole ZIP:
        // the first start must not run to the second archive's end record.
        let zip = zip_file("word/document.xml");
        put(&mut img, 0, &zip[..40]);
        let photo = jpeg_file(30_000);
        put(&mut img, 512 * 10, &photo);
        put(&mut img, 512 * 200, &zip);
        // A RIFF header claiming 2 MiB, with a photo inside that range.
        put(&mut img, 512 * 400, b"RIFF\0\0\x20\0AVI LIST");
        put(&mut img, 512 * 410, &photo);
        // A PDF start whose end is gone, then a whole PDF.
        put(&mut img, 512 * 5000, b"%PDF-1.4\nlost");
        put(&mut img, 512 * 5010, b"%PDF-1.7\nbody\n%%EOF\n");
        let l = search(img.as_slice(), img.len() as u64, |_, _| true).unwrap();
        let got: Vec<(u64, &str)> = l.items.iter().map(|i| (match &i.data { Data::Runs(r) => r[0].lcn.unwrap(), _ => 0 }, i.name.rsplit('.').next().unwrap())).collect();
        assert_eq!(got, [(10, "jpg"), (200, "docx"), (400, "avi"), (410, "jpg"), (5010, "pdf")]);
    }

    #[test]
    fn jpeg_end_after_a_fill_byte() {
        let mut f = jpeg_file(1000);
        let n = f.len();
        f.splice(n - 2..n - 2, [0xFF]); // ... FF FF D9
        let mut img = vec![0u8; 1 << 20];
        put(&mut img, 0, &f);
        put(&mut img, 512 * 100, &jpeg_file(2000));
        let l = search(img.as_slice(), img.len() as u64, |_, _| true).unwrap();
        assert_eq!(l.items.len(), 2);
        assert_eq!(l.items[0].size, f.len() as u64);
    }

    /// Hostile sizes: unknown EBML header size, a 64-bit MP4 box size that
    /// wraps around. No panic, no endless loop.
    #[test]
    fn hostile_sizes_are_rejected() {
        let mut img = vec![0u8; 1 << 20];
        put(&mut img, 0, &[0x1A, 0x45, 0xDF, 0xA3, 0xFF, 0x18, 0x53, 0x80, 0x67]);
        let mut mp4 = Vec::new();
        mp4.extend_from_slice(&24u32.to_be_bytes());
        mp4.extend_from_slice(b"ftypisom\0\0\x02\0isomiso2");
        mp4.extend_from_slice(&16u32.to_be_bytes());
        mp4.extend_from_slice(b"free\0\0\0\0\0\0\0\0");
        mp4.extend_from_slice(&1u32.to_be_bytes());
        mp4.extend_from_slice(b"mdat");
        mp4.extend_from_slice(&(u64::MAX - 15).to_be_bytes()); // back 16 bytes
        put(&mut img, 512 * 8, &mp4);
        let l = search(img.as_slice(), img.len() as u64, |_, _| true).unwrap();
        assert!(l.items.iter().all(|i| i.size <= img.len() as u64));
    }

    /// The end record is found when it straddles a read block.
    #[test]
    fn find_across_blocks() {
        let mut img = vec![0u8; 3 << 20];
        let mut zip = zip_file("a.txt");
        let tail = zip.split_off(zip.len() - 22); // the end record
        let gap = (1 << 20) - zip.len() - 2; // "PK" at 1 MiB - 2
        let cd_off = u32::from_le_bytes(tail[16..20].try_into().unwrap());
        let mut f = zip[..cd_off as usize].to_vec();
        let cd = zip[cd_off as usize..].to_vec();
        f.extend(std::iter::repeat_n(0u8, gap)); // file data before the directory
        f[18..22].copy_from_slice(&(gap as u32).to_le_bytes()); // keep it a plausible header
        let new_off = f.len() as u32;
        f.extend_from_slice(&cd);
        let mut t = tail.clone();
        t[16..20].copy_from_slice(&new_off.to_le_bytes());
        f.extend_from_slice(&t);
        put(&mut img, 0, &f);
        let l = search(img.as_slice(), img.len() as u64, |_, _| true).unwrap();
        assert_eq!(l.items.len(), 1);
        assert_eq!(l.items[0].size, f.len() as u64);
    }

    #[test]
    fn free_only_without_a_filesystem_says_so() {
        let mut img = vec![0u8; 1 << 20];
        put(&mut img, 0, &jpeg_file(1000));
        let l = search_volume(img.as_slice(), img.len() as u64, true, |_, _| true).unwrap();
        assert_eq!(l.items.len(), 1);
        assert!(l.note.unwrap().contains("could not be read"));
    }

    #[test]
    fn calendar_round_trip() {
        for t in [0i64, 631_152_000, 951_782_400, 1_709_646_330, 4_102_444_799] {
            let (y, m, d, h, mi, s) = super::super::civil(t);
            assert_eq!(super::super::unix_time(y, m, d, h, mi, s), t, "{t}");
        }
        assert_eq!(super::super::civil(951_782_400), (2000, 2, 29, 0, 0, 0));
    }

    fn put(img: &mut [u8], at: usize, f: &[u8]) {
        img[at..at + f.len()].copy_from_slice(f);
    }

    /// Files at sector boundaries in noise come back whole, in order, and a
    /// JPEG thumbnail inside another JPEG is not reported twice.
    #[test]
    fn finds_files_by_content() {
        let mut img: Vec<u8> = (0..8 << 20).map(|i: u32| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        let files = [
            (512 * 10, jpeg_file(200_000), "jpg"),
            (512 * 1000, png_file(50_000), "png"),
            (512 * 1500, b"%PDF-1.7\nbody\n%%EOF\n".to_vec(), "pdf"),
            (512 * 2000, mp4_file(300_000), "mp4"),
            (512 * 3000, zip_file("word/document.xml"), "docx"),
        ];
        // A camera JPEG: its thumbnail sits in the EXIF (APP1) segment,
        // here placed on a sector boundary, and must not count twice.
        let thumb = jpeg_file(100);
        let pad = 512 - 6;
        let mut outer = vec![0xFF, 0xD8, 0xFF, 0xE1];
        outer.extend_from_slice(&((2 + pad + thumb.len()) as u16).to_be_bytes());
        outer.extend(std::iter::repeat_n(0x45u8, pad));
        outer.extend_from_slice(&thumb);
        outer.extend_from_slice(&files[0].1[2..]);
        let files: Vec<(usize, Vec<u8>, &str)> = files.iter().enumerate().map(|(i, (a, f, e))| (*a, if i == 0 { outer.clone() } else { f.clone() }, *e)).collect();
        for (at, f, _) in &files {
            put(&mut img, *at, f);
        }
        let l = search(img.as_slice(), img.len() as u64, |_, _| true).unwrap();
        let exts: Vec<&str> = l.items.iter().map(|i| i.name.rsplit('.').next().unwrap()).collect();
        assert_eq!(exts, ["jpg", "png", "pdf", "mp4", "docx"], "{:?}", l.items.iter().map(|i| (&i.name, i.size)).collect::<Vec<_>>());
        for (k, (_, f, _)) in files.iter().enumerate() {
            let (got, _) = read_item(img.as_slice(), &l, k, u64::MAX).unwrap();
            assert_eq!(got.len(), f.len(), "{}", l.items[k].name);
            assert_eq!(&got, f, "{}", l.items[k].name);
        }
    }

    /// A TIFF-based RAW file: IFD0 (make, preview strip, Exif with the
    /// capture time) → IFD1 (JPEG thumbnail), and the raw data last, pointed
    /// to from IFD0 itself, a SubIFD, or a third IFD in the chain (CR2).
    fn raw_file(magic: &[u8; 4], make: &str, raw_in: &str, dng: bool) -> Vec<u8> {
        let le = magic[0] == b'I';
        let thumb = jpeg_file(2000);
        let raw_at = (0x400 + thumb.len()).div_ceil(16) * 16 + 4000;
        let raw_len = 300_000;
        let mut f = vec![0u8; raw_at + raw_len];
        let w16 = |f: &mut Vec<u8>, at: usize, v: u16| f[at..at + 2].copy_from_slice(&if le { v.to_le_bytes() } else { v.to_be_bytes() });
        let w32 = |f: &mut Vec<u8>, at: usize, v: u32| f[at..at + 4].copy_from_slice(&if le { v.to_le_bytes() } else { v.to_be_bytes() });
        f[..4].copy_from_slice(magic);
        w32(&mut f, 4, 0x100);
        if raw_in == "ifd3" {
            f[8..12].copy_from_slice(b"CR\x02\0");
        }
        let ifd = |f: &mut Vec<u8>, at: usize, es: &[(u16, u16, u32, u32)], next: u32| {
            w16(f, at, es.len() as u16);
            for (i, &(tag, ty, n, v)) in es.iter().enumerate() {
                let e = at + 2 + i * 12;
                w16(f, e, tag);
                w16(f, e + 2, ty);
                w32(f, e + 4, n);
                if ty == 3 && n == 1 {
                    w16(f, e + 8, v as u16);
                } else {
                    w32(f, e + 8, v);
                }
            }
            w32(f, at + 2 + es.len() * 12, next);
        };
        let preview = (0x400 + thumb.len()).div_ceil(16) * 16;
        let raw_strip = [(0x0111, 4, 1, raw_at as u32), (0x0117, 4, 1, raw_len as u32)];
        let mut ifd0 = vec![(0x010F, 2, make.len() as u32 + 1, 0x380), (0x8769, 4, 1, 0x280)];
        match raw_in {
            "ifd0" => ifd0.extend(raw_strip),
            _ => ifd0.extend([(0x0111, 4, 1, preview as u32), (0x0117, 4, 1, 4000)]),
        }
        if raw_in == "sub" {
            ifd0.push((0x014A, 4, 1, 0x300));
        }
        if dng {
            ifd0.push((0xC612, 1, 4, 0x0000_0401));
        }
        ifd(&mut f, 0x100, &ifd0, 0x200);
        ifd(&mut f, 0x200, &[(0x0201, 4, 1, 0x400), (0x0202, 4, 1, thumb.len() as u32)], if raw_in == "ifd3" { 0x300 } else { 0 });
        ifd(&mut f, 0x280, &[(0x9003, 2, 20, 0x3A0)], 0);
        if raw_in != "ifd0" {
            ifd(&mut f, 0x300, &raw_strip, 0);
        }
        f[0x380..0x380 + make.len()].copy_from_slice(make.as_bytes());
        f[0x3A0..0x3B3].copy_from_slice(b"2024:05:06 07:08:09");
        f[0x400..0x400 + thumb.len()].copy_from_slice(&thumb);
        for (i, b) in f[raw_at..].iter_mut().enumerate() {
            *b = (i * 7 % 253) as u8;
        }
        f
    }

    fn raf_file() -> Vec<u8> {
        let thumb = jpeg_file(3000);
        let mut f = b"FUJIFILMCCD-RAW 0201FF383501".to_vec();
        f.resize(0x200, 0);
        let (j, meta, raw) = (0x200u32, 0x200 + thumb.len() as u32, 0x200 + thumb.len() as u32 + 1000);
        for (k, (o, l)) in [(j, thumb.len() as u32), (meta, 1000), (raw, 200_000)].iter().enumerate() {
            f[84 + k * 8..88 + k * 8].copy_from_slice(&o.to_be_bytes());
            f[88 + k * 8..92 + k * 8].copy_from_slice(&l.to_be_bytes());
        }
        f.extend_from_slice(&thumb);
        f.extend((0..201_000).map(|i| (i % 241) as u8));
        f
    }

    /// Camera RAW files of each family come back whole, with the right
    /// extension, named by their capture time.
    #[test]
    fn camera_raw_files() {
        let mut img: Vec<u8> = (0..8 << 20).map(|i: u32| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        let mut cr3 = mp4_file(100_000);
        cr3[8..12].copy_from_slice(b"crx ");
        let files = [
            (512 * 10, raw_file(b"II*\0", "Canon", "ifd3", false), "cr2"),
            (512 * 1500, raw_file(b"MM\0*", "NIKON CORPORATION", "sub", false), "nef"),
            (512 * 3000, raw_file(b"II*\0", "SONY", "ifd0", false), "arw"),
            (512 * 4500, raw_file(b"II*\0", "Leica Camera AG", "sub", true), "dng"),
            (512 * 6000, raw_file(b"IIRO", "OLYMPUS CORPORATION", "sub", false), "orf"),
            (512 * 7500, raf_file(), "raf"),
            (512 * 9000, cr3, "cr3"),
            (512 * 10_000, raw_file(b"MM\0*", "Unknown", "ifd0", false), "tif"),
        ];
        for (at, f, _) in &files {
            put(&mut img, *at, f);
        }
        let l = search(img.as_slice(), img.len() as u64, |_, _| true).unwrap();
        let names: Vec<&str> = l.items.iter().map(|i| i.name.as_str()).collect();
        let exts: Vec<&str> = names.iter().map(|n| n.rsplit('.').next().unwrap()).collect();
        assert_eq!(exts, files.iter().map(|f| f.2).collect::<Vec<_>>(), "{names:?}");
        assert_eq!(names[0], "2024-05-06 07.08.09.cr2");
        assert_eq!(names[1], "2024-05-06 07.08.09.nef");
        for (k, (_, f, _)) in files.iter().enumerate() {
            let (got, _) = read_item(img.as_slice(), &l, k, u64::MAX).unwrap();
            assert_eq!(got.len(), f.len(), "{}", names[k]);
            assert!(got == *f, "{}", names[k]);
        }
        // The preview JPEG inside is not reported as a file of its own.
        assert_eq!(l.items.len(), files.len());
    }

    /// TIFF magic followed by junk is no file.
    #[test]
    fn tiff_lookalikes_are_rejected() {
        let mut img: Vec<u8> = (0..1 << 20).map(|i: u32| (i.wrapping_mul(2_246_822_519) >> 11) as u8).collect();
        for k in 0..64 {
            put(&mut img, 512 * (k * 8 + 1), b"II*\0\x08\0\0\0");
            put(&mut img, 512 * (k * 8 + 3), b"MM\0*\0\0\0\x08");
        }
        let l = search(img.as_slice(), img.len() as u64, |_, _| true).unwrap();
        assert!(l.items.is_empty(), "{:?}", l.items.iter().map(|i| (&i.name, i.size)).collect::<Vec<_>>());
    }

    #[test]
    fn noise_alone_finds_nothing_complete() {
        let img: Vec<u8> = (0..4 << 20).map(|i: u32| (i.wrapping_mul(2_246_822_519) >> 11) as u8).collect();
        let l = search(img.as_slice(), img.len() as u64, |_, _| true).unwrap();
        assert!(l.items.is_empty(), "{:?}", l.items.iter().map(|i| &i.name).collect::<Vec<_>>());
    }

    /// Manual check on a real image: DISKSIGHT_CARVE_IMAGE=<image>
    /// DISKSIGHT_CARVE_EXPECT=<folder of the original files>.
    #[test]
    #[ignore]
    fn real_image() {
        let (Some(img), Some(dir)) = (std::env::var_os("DISKSIGHT_CARVE_IMAGE"), std::env::var_os("DISKSIGHT_CARVE_EXPECT")) else { return };
        let f = std::fs::File::open(&img).unwrap();
        let len = f.metadata().unwrap().len();
        let l = search(&f, len, |_, _| true).unwrap();
        let mut found = Vec::new();
        for i in 0..l.items.len() {
            found.push(read_item(&f, &l, i, u64::MAX).unwrap().0);
            println!("{} {} at sector {}", l.items[i].name, l.items[i].size, match &l.items[i].data { Data::Runs(r) => r[0].lcn.unwrap(), _ => 0 });
        }
        for e in std::fs::read_dir(&dir).unwrap() {
            let p = e.unwrap().path();
            let want = std::fs::read(&p).unwrap();
            assert!(found.contains(&want), "{} not recovered byte for byte", p.display());
            println!("OK {}", p.display());
        }
    }
}

