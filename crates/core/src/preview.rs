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
    (&["tif", "tiff", "cr2", "nef", "arw", "dng"], "TIFF / camera RAW", |b| b.starts_with(b"II*\0") || b.starts_with(b"MM\0*")),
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

    #[test]
    fn hex_dump() {
        assert_eq!(hex(b"AB\x00", 16), format!("00000000  {:<47}  AB.\n", "41 42 00"));
        assert_eq!(hex(&[0u8; 40], 32).lines().count(), 2, "stops at max");
    }
}
