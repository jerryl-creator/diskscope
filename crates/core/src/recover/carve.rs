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

/// Reads a volume through a small cache, byte by byte when needed.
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
    /// First position of `needle` in [from, until).
    fn find(&mut self, from: u64, until: u64, needle: &[u8]) -> Option<u64> {
        let until = until.min(self.end);
        let mut p = from;
        while p + needle.len() as u64 <= until {
            if self.byte(p)? == needle[0] && (1..needle.len()).all(|i| self.byte(p + i as u64) == Some(needle[i])) {
                return Some(p);
            }
            p += 1;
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
}

const KINDS: &[Kind] = &[
    Kind { folder: "Photos (JPEG)", test: |b| b[0] == 0xFF && b[1] == 0xD8 && b[2] == 0xFF && (b[3] & 0xF0 == 0xE0 || b[3] == 0xDB || b[3] == 0xEE), measure: jpeg },
    Kind { folder: "Pictures (PNG)", test: |b| b.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR"[..8].as_ref()), measure: png },
    Kind { folder: "Pictures (GIF)", test: |b| b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a"), measure: gif },
    Kind { folder: "Pictures (BMP)", test: |b| b.starts_with(b"BM") && b[6..10] == [0, 0, 0, 0] && u32::from_le_bytes([b[14], b[15], b[16], b[17]]) >= 12, measure: bmp },
    Kind { folder: "Videos and photos (MP4, MOV, HEIC)", test: |b| &b[4..8] == b"ftyp" && u32::from_be_bytes([b[0], b[1], b[2], b[3]]) >= 16 && b[8..12].iter().all(|c| c.is_ascii_graphic() || *c == b' '), measure: isobmff },
    Kind { folder: "Media (AVI, WAV, WebP)", test: |b| &b[..4] == b"RIFF" && matches!(&b[8..12], b"AVI " | b"WAVE" | b"WEBP"), measure: riff },
    Kind { folder: "Videos (MKV, WebM)", test: |b| b.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]), measure: ebml },
    Kind { folder: "Documents (PDF)", test: |b| b.starts_with(b"%PDF-1.") || b.starts_with(b"%PDF-2."), measure: pdf },
    Kind { folder: "Documents and archives (ZIP, Office)", test: |b| b.starts_with(b"PK\x03\x04") && b[4] < 64, measure: zip },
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
                if p > limit {
                    return None;
                }
                if c.byte(p)? == 0xFF {
                    let n = c.byte(p + 1)?;
                    if n != 0 && !(0xD0..=0xD7).contains(&n) && n != 0xFF {
                        break;
                    }
                    p += 1;
                }
                p += 1;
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
        if size < 8 || p + size - s > (8u64 << 30) {
            break;
        }
        p += size;
        boxes += 1;
    }
    (boxes >= 2).then_some((p - s, ext))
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

fn ebml(c: &mut Cursor<'_, dyn Volume + '_>, s: u64) -> Option<(u64, &'static str)> {
    let (hsize, n) = vint(c, s + 4)?;
    let head_end = s + 4 + n + hsize;
    let doc = c.find(s + 4 + n, head_end, b"webm");
    // Segment element 0x18538067 follows the header.
    if c.bytes::<4>(head_end)? != [0x18, 0x53, 0x80, 0x67] {
        return None;
    }
    let (seg, m) = vint(c, head_end + 4)?;
    if seg == u64::MAX {
        return None;
    }
    Some((head_end + 4 + m + seg - s, if doc.is_some() { "webm" } else { "mkv" }))
}

fn pdf(c: &mut Cursor<'_, dyn Volume + '_>, s: u64) -> Option<(u64, &'static str)> {
    let limit = s + (512 << 20);
    let mut end = c.find(s, limit, b"%%EOF")? + 5;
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
pub fn search(vol: &(impl Volume + ?Sized), total: u64, mut progress: impl FnMut(u64, usize) -> bool) -> io::Result<Listing> {
    let dynvol: &dyn Volume = &DynVol(vol);
    let mut cur = Cursor::new(dynvol, total);
    let mut items: Vec<Item> = Vec::new();
    let mut incomplete = 0usize;
    let mut buf = vec![0u8; CHUNK];
    let mut pos = 0u64;
    // Bytes up to here belong to a file already found: no headers inside.
    let mut skip_to = 0u64;
    while pos < total {
        if !progress(pos, items.len()) {
            break;
        }
        let n = (CHUNK as u64).min(total - pos) as usize;
        if vol.read_at(pos, &mut buf[..n]).is_err() {
            pos += n as u64; // unreadable area: go on
            continue;
        }
        let mut k = 0usize;
        while k + HEAD <= n {
            let at = pos + k as u64;
            if at >= skip_to {
                let head = &buf[k..k + HEAD];
                if let Some(kind) = KINDS.iter().find(|kd| (kd.test)(head)) {
                    match (kind.measure)(&mut cur, at).filter(|(len, _)| at + len <= total) {
                        Some((len, ext)) => {
                            let n = items.len() + 1;
                            items.push(Item {
                                record: n as u64,
                                name: format!("found-{n:06}.{ext}"),
                                folder: kind.folder.to_string(),
                                size: len,
                                modified: 0,
                                deleted: true,
                                condition: Condition::Good,
                                data: Data::Runs(vec![Run { lcn: Some(at / SECTOR), clusters: len.div_ceil(SECTOR) }]),
                            });
                            skip_to = at + len;
                        }
                        None => incomplete += 1,
                    }
                }
            }
            k += SECTOR as usize;
        }
        pos += n as u64;
    }
    progress(pos.min(total), items.len());
    let count = items.len();
    Ok(Listing {
        items,
        cluster: SECTOR,
        base: 0,
        deleted: count,
        note: Some(format!(
            "Found by content, so names and folders are lost; each file is assumed to be stored in one piece (true for most camera and phone files). {incomplete} more start(s) had no readable end and were left out."
        )),
    })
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
        f.extend_from_slice(b"PK\x01\x02 central directory ");
        f.extend_from_slice(name.as_bytes());
        f.extend_from_slice(b"PK\x05\x06\0\0\0\0\x01\0\x01\0\0\0\0\0\0\0\0\0\0\0");
        f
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

    #[test]
    fn noise_alone_finds_nothing_complete() {
        let img: Vec<u8> = (0..4 << 20).map(|i: u32| (i.wrapping_mul(2_246_822_519) >> 11) as u8).collect();
        let l = search(img.as_slice(), img.len() as u64, |_, _| true).unwrap();
        assert!(l.items.is_empty(), "{:?}", l.items.iter().map(|i| &i.name).collect::<Vec<_>>());
    }

    /// Manual check on a real image: DISKSCOPE_CARVE_IMAGE=<image>
    /// DISKSCOPE_CARVE_EXPECT=<folder of the original files>.
    #[test]
    #[ignore]
    fn real_image() {
        let (Some(img), Some(dir)) = (std::env::var_os("DISKSCOPE_CARVE_IMAGE"), std::env::var_os("DISKSCOPE_CARVE_EXPECT")) else { return };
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

