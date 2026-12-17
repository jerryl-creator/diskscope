//! A quick look at a file's bytes before recovering it: text, a hex dump,
//! and whether the data still looks like what the name says. That last
//! check is the useful one: a deleted `.jpg` whose bytes no longer start
//! like a JPEG was overwritten or erased, whatever the cluster map says
//! (an SSD's TRIM reads back as zeros, or as noise on BitLocker).

/// What the bytes look like, compared with the file name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Every byte read is zero: the data is gone.
    Zeros,
    /// Starts like the type its extension names.
    Matches(&'static str),
    /// The extension names a type the start does not match.
    Mismatch(&'static str),
    /// Readable text.
    Text,
    /// Nothing to compare with.
    Unknown,
}

impl Verdict {
    pub fn message(self) -> String {
        match self {
            Verdict::Zeros => crate::t!("Reads as zeros: the data is gone (erased by the SSD's TRIM, or wiped). Recovering it gives an empty file.").into(),
            Verdict::Matches(t) => crate::tf!("Starts like a real {t} file: very likely intact."),
            Verdict::Mismatch(t) => crate::tf!("Does not start like a {t} file: its clusters were reused or erased (on BitLocker, erased data reads as noise). Recovering it probably gives a damaged file."
            ),
            Verdict::Text => crate::t!("Readable text.").into(),
            Verdict::Unknown => crate::t!("No way to tell from the content whether it is intact.").into(),
        }
    }
    /// Good news, bad news, or neither.
    pub fn good(self) -> Option<bool> {
        match self {
            Verdict::Matches(_) | Verdict::Text => Some(true),
            Verdict::Zeros | Verdict::Mismatch(_) => Some(false),
            Verdict::Unknown => None,
        }
    }
}

/// Known file starts: (extensions, type name, test on the first bytes).
type Sig = (&'static [&'static str], &'static str, fn(&[u8]) -> bool);

const SIGS: &[Sig] = &[
    (&["jpg", "jpeg", "jpe", "jfif"], "JPEG", |b| b.starts_with(&[0xFF, 0xD8, 0xFF])),
    (&["png"], "PNG", |b| b.starts_with(b"\x89PNG\r\n\x1a\n")),
    (&["gif"], "GIF", |b| b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a")),
    (&["bmp"], "BMP", |b| b.starts_with(b"BM")),
    (&["webp"], "WebP", |b| b.len() >= 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP"),
    (&["tif", "tiff", "cr2", "nef", "nrw", "arw", "srf", "sr2", "dng", "pef", "srw", "dcr", "orf", "rw2"], "TIFF / camera RAW", |b| {
        [&b"II*\0"[..], b"MM\0*", b"IIRO", b"IIRS", b"MMOR", b"IIU\0"].iter().any(|m| b.starts_with(m))
    }),
    (&["raf"], "Fujifilm RAW", |b| b.starts_with(b"FUJIFILMCCD-RAW ")),
    (&["cr3"], "Canon CR3", |b| b.len() >= 12 && &b[4..12] == b"ftypcrx "),
    (&["heic", "heif", "avif"], "HEIF", |b| b.len() >= 12 && &b[4..8] == b"ftyp"),
    (&["mp4", "m4v", "m4a", "mov", "3gp"], "MP4 / QuickTime", |b| b.len() >= 12 && (&b[4..8] == b"ftyp" || &b[4..8] == b"moov" || &b[4..8] == b"mdat" || &b[4..8] == b"wide")),
    (&["avi", "wav"], "RIFF (AVI / WAV)", |b| b.starts_with(b"RIFF")),
    (&["mkv", "webm"], "Matroska", |b| b.starts_with(&[0x1A, 0x45, 0xDF, 0xA3])),
    (&["mp3"], "MP3", |b| b.starts_with(b"ID3") || (b.len() > 1 && b[0] == 0xFF && b[1] & 0xE0 == 0xE0)),
    (&["flac"], "FLAC", |b| b.starts_with(b"fLaC")),
    (&["pdf"], "PDF", |b| b.starts_with(b"%PDF-")),
    (&["zip", "docx", "xlsx", "pptx", "odt", "ods", "odp", "epub", "jar", "apk"], "ZIP / Office", |b| b.starts_with(b"PK\x03\x04") || b.starts_with(b"PK\x05\x06")),
    (&["doc", "xls", "ppt", "msg"], "old Office", |b| b.starts_with(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1])),
    (&["7z"], "7-Zip", |b| b.starts_with(&[b'7', b'z', 0xBC, 0xAF, 0x27, 0x1C])),
    (&["rar"], "RAR", |b| b.starts_with(b"Rar!\x1a\x07")),
    (&["gz", "tgz"], "gzip", |b| b.starts_with(&[0x1F, 0x8B])),
    (&["exe", "dll", "sys"], "Windows program", |b| b.starts_with(b"MZ")),
    (&["sqlite", "db"], "SQLite", |b| b.starts_with(b"SQLite format 3\0")),
];

fn ext(name: &str) -> String {
    name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default()
}

/// Whether the name is a picture the GUI can decode for a thumbnail.
pub fn is_image(name: &str) -> bool {
    matches!(ext(name).as_str(), "jpg" | "jpeg" | "jpe" | "jfif" | "png" | "gif" | "bmp" | "webp")
}

/// Whether the name is a camera RAW file, shown by its embedded preview.
pub fn is_raw(name: &str) -> bool {
    matches!(ext(name).as_str(), "cr2" | "cr3" | "nef" | "nrw" | "arw" | "srf" | "sr2" | "dng" | "pef" | "srw" | "dcr" | "orf" | "rw2" | "raf")
}

/// Whether a thumbnail can be shown: a picture, or a RAW file's preview.
pub fn shows_picture(name: &str) -> bool {
    is_image(name) || is_raw(name)
}

/// Bytes of a RAW file to read for its preview: cameras put it near the start.
pub const RAW_READ: u64 = 16 << 20;

/// The bytes to decode for a picture: the file itself, or for a RAW file
/// the JPEG preview the camera embedded (the raw sensor data is not
/// decoded). None if there is none in `b`.
pub fn picture<'a>(name: &str, b: &'a [u8]) -> Option<&'a [u8]> {
    if is_image(name) {
        return Some(b);
    }
    if !is_raw(name) {
        return None;
    }
    let mut jpegs = Vec::new();
    if b.starts_with(b"FUJIFILMCCD-RAW ") {
        let be = |o: usize| b.get(o..o + 4).map(|x| u32::from_be_bytes([x[0], x[1], x[2], x[3]]) as usize);
        jpegs.push((be(84)?, be(88)?));
    } else if b.len() >= 12 && &b[4..12] == b"ftypcrx " {
        // CR3: the preview is in a "PRVW" box (in a uuid box), after a
        // short header.
        let k = b.windows(4).take(4 << 20).position(|w| w == b"PRVW")?;
        let size = u32::from_be_bytes(b.get(k.checked_sub(4)?..k)?.try_into().ok()?) as usize;
        let start = k + b.get(k..(k + 64).min(b.len()))?.windows(3).position(|w| w == [0xFF, 0xD8, 0xFF])?;
        jpegs.push((start, (k - 4 + size).saturating_sub(start)));
    } else {
        tiff_jpegs(b, &mut jpegs);
    }
    // The smallest that is not a tiny thumbnail: big enough for the
    // preview pane, and quicker to decode than a full-size one.
    let ok: Vec<&[u8]> = jpegs
        .into_iter()
        .filter_map(|(o, l)| b.get(o..o.checked_add(l)?))
        .filter(|j| j.starts_with(&[0xFF, 0xD8, 0xFF]) && !lossless(j))
        .collect();
    ok.iter().filter(|j| j.len() >= 100 << 10).min_by_key(|j| j.len()).or_else(|| ok.iter().max_by_key(|j| j.len())).copied()
}

/// Lossless JPEG (SOF3): how CR2 and DNG store the sensor data itself, not
/// a picture to show.
fn lossless(j: &[u8]) -> bool {
    let mut p = 2;
    while let (Some(&0xFF), Some(&m)) = (j.get(p), j.get(p + 1)) {
        if (0xC0..=0xCF).contains(&m) && !matches!(m, 0xC4 | 0xC8 | 0xCC) {
            return m == 0xC3;
        }
        let Some(len) = j.get(p + 2..p + 4).map(|x| u16::from_be_bytes([x[0], x[1]]) as usize) else { break };
        p += 2 + len;
    }
    false
}

/// (offset, length) of the JPEGs a TIFF-based RAW file points to: the
/// JPEGInterchangeFormat pair, or a single JPEG-compressed strip, in the
/// IFD chain and SubIFDs.
fn tiff_jpegs(b: &[u8], out: &mut Vec<(usize, usize)>) {
    let le = b.first() == Some(&b'I');
    let u16_ = |o: usize| b.get(o..o + 2).map(|x| if le { u16::from_le_bytes([x[0], x[1]]) } else { u16::from_be_bytes([x[0], x[1]]) } as usize);
    let u32_ = |o: usize| b.get(o..o + 4).map(|x| {
        let a = [x[0], x[1], x[2], x[3]];
        (if le { u32::from_le_bytes(a) } else { u32::from_be_bytes(a) }) as usize
    });
    let mut todo: Vec<usize> = u32_(4).into_iter().collect();
    let mut seen = std::collections::HashSet::new();
    while let Some(off) = todo.pop() {
        if off < 8 || !seen.insert(off) || seen.len() > 32 {
            continue;
        }
        let Some(n) = u16_(off).filter(|&n| n > 0 && n <= 1000) else { continue };
        let (mut jif, mut strip, mut compression) = ((0, 0), (0, 0, 0), 0);
        for i in 0..n {
            let e = off + 2 + i * 12;
            let (Some(tag), Some(ty), Some(count)) = (u16_(e), u16_(e + 2), u32_(e + 4)) else { break };
            let val = if ty == 3 { u16_(e + 8) } else { u32_(e + 8) }.unwrap_or(0);
            match tag {
                0x0103 => compression = val,
                0x0111 => strip = (val, strip.1, count),
                0x0117 => strip.1 = val,
                0x0201 => jif.0 = val,
                0x0202 => jif.1 = val,
                0x014A => {
                    if count == 1 {
                        todo.push(val);
                    } else {
                        todo.extend((0..count.min(8)).filter_map(|k| u32_(val + k * 4)));
                    }
                }
                _ => {}
            }
        }
        if jif.1 > 0 {
            out.push(jif);
        }
        // Compression 6 or 7 is JPEG; a single strip holding a whole JPEG is
        // a preview (CR2 puts its large one in IFD0 that way). Old-style
        // Canon files say 6 without a length in 0x0202.
        if strip.2 == 1 && strip.1 > 0 && (compression == 6 || compression == 7 || compression == 0) {
            out.push((strip.0, strip.1));
        }
        if let Some(next) = u32_(off + 2 + n * 12).filter(|&o| o != 0) {
            todo.push(next);
        }
    }
}

/// Mostly printable UTF-8 (or Latin-1) text.
fn looks_like_text(b: &[u8]) -> bool {
    if b.is_empty() {
        return false;
    }
    let s = &b[..b.len().min(4096)];
    let bad = s.iter().filter(|&&c| c < 0x09 || (0x0E..0x20).contains(&c) || c == 0x7F).count();
    bad * 100 < s.len() && (std::str::from_utf8(s).is_ok() || bad == 0)
}

pub fn verdict(name: &str, b: &[u8]) -> Verdict {
    if !b.is_empty() && b.iter().all(|&x| x == 0) {
        return Verdict::Zeros;
    }
    let e = ext(name);
    if let Some((_, t, test)) = SIGS.iter().find(|(exts, _, _)| exts.contains(&e.as_str())) {
        return if test(b) { Verdict::Matches(t) } else { Verdict::Mismatch(t) };
    }
    if looks_like_text(b) { Verdict::Text } else { Verdict::Unknown }
}

/// The first lines of text, at most `max_lines`.
pub fn text(b: &[u8], max_lines: usize) -> String {
    let s = String::from_utf8_lossy(&b[..b.len().min(64 << 10)]);
    s.lines().take(max_lines).map(|l| l.chars().take(200).collect::<String>()).collect::<Vec<_>>().join("\n")
}

/// A classic hex dump of the first `max` bytes.
pub fn hex(b: &[u8], max: usize) -> String {
    let mut out = String::new();
    for (row, chunk) in b[..b.len().min(max)].chunks(16).enumerate() {
        let hexes: Vec<String> = chunk.iter().map(|x| format!("{x:02x}")).collect();
        let ascii: String = chunk.iter().map(|&c| if (0x20..0x7F).contains(&c) { c as char } else { '.' }).collect();
        out.push_str(&format!("{:08x}  {:<47}  {ascii}\n", row * 16, hexes.join(" ")));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verdicts() {
        assert_eq!(verdict("a.jpg", &[0xFF, 0xD8, 0xFF, 0xE0, 1, 2]), Verdict::Matches("JPEG"));
        assert_eq!(verdict("a.JPG", &[0x12, 0x34, 0x56]), Verdict::Mismatch("JPEG"));
        assert_eq!(verdict("a.jpg", &[0, 0, 0, 0]), Verdict::Zeros);
        assert_eq!(verdict("notes.txt", b"hello\nworld\n"), Verdict::Text);
        assert_eq!(verdict("blob.bin", &[0x00, 0x01, 0x02, 0xFF, 0x80, 0x03]), Verdict::Unknown);
        assert_eq!(verdict("report.docx", b"PK\x03\x04rest"), Verdict::Matches("ZIP / Office"));
        assert_eq!(verdict("clip.mp4", b"\0\0\0\x18ftypmp42"), Verdict::Matches("MP4 / QuickTime"));
        assert!(Verdict::Zeros.good() == Some(false) && Verdict::Matches("x").good() == Some(true));
    }

    /// A RAW file is shown by its embedded JPEG preview: not the tiny
    /// thumbnail, and never the lossless-JPEG sensor data.
    #[test]
    fn raw_previews() {
        let jpeg = |sof: u8, n: usize| {
            let mut j = vec![0xFF, 0xD8, 0xFF, 0xDB, 0, 4, 0, 0, 0xFF, sof, 0, 4, 0, 0];
            j.resize(n, 0x55);
            j
        };
        let (thumb, big, raw) = (jpeg(0xC0, 8 << 10), jpeg(0xC0, 300 << 10), jpeg(0xC3, 900 << 10));
        let mut f = b"II*\0\x08\0\0\0".to_vec();
        let at = [128usize, 128 + thumb.len(), 128 + thumb.len() + big.len()];
        // IFD0: compression 6, one strip = the big preview; JPEG pair = thumb;
        // next IFD: one strip = the raw data.
        let ifd = |f: &mut Vec<u8>, es: &[(u16, u16, u32)], next: u32| {
            f.extend_from_slice(&(es.len() as u16).to_le_bytes());
            for &(tag, ty, v) in es {
                f.extend_from_slice(&tag.to_le_bytes());
                f.extend_from_slice(&ty.to_le_bytes());
                f.extend_from_slice(&1u32.to_le_bytes());
                f.extend_from_slice(&v.to_le_bytes());
            }
            f.extend_from_slice(&next.to_le_bytes());
        };
        ifd(&mut f, &[(0x0103, 3, 6), (0x0111, 4, at[1] as u32), (0x0117, 4, big.len() as u32), (0x0201, 4, at[0] as u32), (0x0202, 4, thumb.len() as u32)], 8 + 2 + 5 * 12 + 4);
        ifd(&mut f, &[(0x0111, 4, at[2] as u32), (0x0117, 4, raw.len() as u32)], 0);
        f.resize(128, 0);
        for j in [&thumb, &big, &raw] {
            f.extend_from_slice(j);
        }
        assert_eq!(verdict("IMG_1.CR2", &f), Verdict::Matches("TIFF / camera RAW"));
        assert_eq!(picture("IMG_1.CR2", &f).map(|p| p.len()), Some(big.len()));
        // Read only partly (the big preview cut off): the thumbnail will do.
        assert_eq!(picture("IMG_1.CR2", &f[..at[1] + 1000]).map(|p| p.len()), Some(thumb.len()));
        assert_eq!(picture("notes.txt", &f), None);

        let mut raf = b"FUJIFILMCCD-RAW 0201FF383501".to_vec();
        raf.resize(100, 0);
        raf[84..88].copy_from_slice(&100u32.to_be_bytes());
        raf[88..92].copy_from_slice(&(big.len() as u32).to_be_bytes());
        raf.extend_from_slice(&big);
        assert_eq!(picture("DSCF0001.RAF", &raf), Some(&big[..]));
        assert!(shows_picture("a.nef") && shows_picture("b.jpg") && !shows_picture("c.pdf"));
    }

    #[test]
    fn hex_dump() {
        assert_eq!(hex(b"AB\x00", 16), format!("00000000  {:<47}  AB.\n", "41 42 00"));
        assert_eq!(hex(&[0u8; 40], 32).lines().count(), 2, "stops at max");
    }
}
