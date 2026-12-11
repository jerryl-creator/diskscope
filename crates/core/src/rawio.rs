//! Raw, read-only access to disks, partitions and image files.
//!
//! [`Volume`] is the one interface every reader in this crate uses (NTFS
//! scan, deleted-file recovery, lost-partition scan, imaging), so each can
//! be tested on byte arrays and run on a real disk or an image file alike.

use std::fs::{File, OpenOptions};
use std::io;

/// Random-access source of bytes.
pub trait Volume: Sync {
    fn read_at(&self, off: u64, buf: &mut [u8]) -> io::Result<()>;
}

impl Volume for [u8] {
    fn read_at(&self, off: u64, buf: &mut [u8]) -> io::Result<()> {
        let off = usize::try_from(off).map_err(|_| io::Error::other(crate::t!("offset too large")))?;
        let src = off
            .checked_add(buf.len())
            .and_then(|end| self.get(off..end))
            .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, crate::t!("read past end of volume")))?;
        buf.copy_from_slice(src);
        Ok(())
    }
}

impl Volume for Vec<u8> {
    fn read_at(&self, off: u64, buf: &mut [u8]) -> io::Result<()> {
        self.as_slice().read_at(off, buf)
    }
}

impl Volume for File {
    fn read_at(&self, off: u64, buf: &mut [u8]) -> io::Result<()> {
        // Windows refuses raw disk and volume reads that do not start and
        // end on a sector boundary; round them out through a bounce buffer.
        #[cfg(windows)]
        {
            let read = |o: u64, b: &mut [u8]| std::os::windows::fs::FileExt::seek_read(self, b, o);
            read_aligned(read, off, buf)
        }
        #[cfg(not(windows))]
        read_exact_at(self, buf, off)
    }
}

/// Reads `buf` at `off` through `read` (one positioned read, may return
/// fewer bytes), using only sector-aligned offsets and lengths: 4 KiB first,
/// then 512 bytes for a device whose size is not a multiple of 4 KiB.
/// Short reads at the end of a file are fine as long as `buf` is covered.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn read_aligned(read: impl Fn(u64, &mut [u8]) -> io::Result<usize>, off: u64, buf: &mut [u8]) -> io::Result<()> {
    let len = buf.len() as u64;
    let mut last = None;
    for sector in [4096u64, 512] {
        let start = off / sector * sector;
        let end = (off + len).div_ceil(sector) * sector;
        let mut tmp = AlignedBuf::new((end - start) as usize, 4096);
        let want = (off - start + len) as usize;
        let mut got = 0;
        let res = loop {
            if got >= want {
                break Ok(());
            }
            // Continue from a 512-byte boundary, the smallest sector size.
            let at = got / 512 * 512;
            match read(start + at as u64, &mut tmp.bytes_mut()[at..]) {
                // No new bytes: the end of the device or file.
                Ok(n) if at + n <= got => break Err(io::Error::from(io::ErrorKind::UnexpectedEof)),
                Ok(n) => got = at + n,
                Err(e) => break Err(e),
            }
        };
        match res {
            Ok(()) => {
                let from = (off - start) as usize;
                buf.copy_from_slice(&tmp.bytes()[from..from + buf.len()]);
                return Ok(());
            }
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| io::ErrorKind::UnexpectedEof.into()))
}

/// A window into another volume: a partition inside a disk or disk image.
pub struct Slice<'a, V: Volume + ?Sized> {
    pub inner: &'a V,
    pub offset: u64,
    pub len: u64,
}

impl<V: Volume + ?Sized> Volume for Slice<'_, V> {
    fn read_at(&self, off: u64, buf: &mut [u8]) -> io::Result<()> {
        if off.saturating_add(buf.len() as u64) > self.len {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, crate::t!("read past end of partition")));
        }
        self.inner.read_at(self.offset + off, buf)
    }
}

pub fn read_exact_at(f: &File, buf: &mut [u8], off: u64) -> io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::FileExt::read_exact_at(f, buf, off)
    }
    #[cfg(windows)]
    {
        let mut done = 0;
        while done < buf.len() {
            let n = std::os::windows::fs::FileExt::seek_read(f, &mut buf[done..], off + done as u64)?;
            if n == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            done += n;
        }
        Ok(())
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (f, buf, off);
        Err(io::ErrorKind::Unsupported.into())
    }
}

pub fn write_all_at(f: &File, buf: &[u8], off: u64) -> io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::FileExt::write_all_at(f, buf, off)
    }
    #[cfg(windows)]
    {
        let mut done = 0;
        while done < buf.len() {
            let n = std::os::windows::fs::FileExt::seek_write(f, &buf[done..], off + done as u64)?;
            if n == 0 {
                return Err(io::ErrorKind::WriteZero.into());
            }
            done += n;
        }
        Ok(())
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (f, buf, off);
        Err(io::ErrorKind::Unsupported.into())
    }
}

/// Opens a disk, partition or image read-only, bypassing the OS cache
/// (`O_DIRECT` / `FILE_FLAG_NO_BUFFERING`). Buffers passed to reads must
/// be [`AlignedBuf`]s and lengths a multiple of the sector size.
#[cfg(unix)]
pub fn open_direct(path: &str) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    OpenOptions::new().read(true).custom_flags(libc::O_DIRECT).open(path)
}

#[cfg(windows)]
pub fn open_direct(path: &str) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_FLAG_NO_BUFFERING: u32 = 0x2000_0000;
    OpenOptions::new()
        .read(true)
        .share_mode(SHARE_READ_WRITE)
        .custom_flags(FILE_FLAG_NO_BUFFERING)
        .open(path)
}

#[cfg(not(any(unix, windows)))]
pub fn open_direct(_: &str) -> io::Result<File> {
    Err(io::ErrorKind::Unsupported.into())
}

/// FILE_SHARE_READ | FILE_SHARE_WRITE: lets other programs keep using
/// the disk while it is read.
#[cfg(windows)]
pub const SHARE_READ_WRITE: u32 = 1 | 2;

/// Opens a disk, partition or image read-only with normal caching. Works
/// on any filesystem (tmpfs has no `O_DIRECT`).
pub fn open_read(path: &str) -> io::Result<File> {
    let mut o = OpenOptions::new();
    o.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        o.share_mode(SHARE_READ_WRITE);
    }
    o.open(path).map_err(denied)
}

/// Adds the "run as admin" hint to permission errors.
pub fn denied(e: io::Error) -> io::Error {
    if e.kind() == io::ErrorKind::PermissionDenied {
        io::Error::new(e.kind(), crate::tf!("permission denied ({})", crate::elevate_hint()))
    } else {
        e
    }
}

/// Size in bytes of a disk, partition or regular file.
pub fn size_of_path(path: &str) -> io::Result<u64> {
    let f = open_read(path)?;
    let meta = f.metadata()?;
    if meta.is_file() {
        return Ok(meta.len());
    }
    #[cfg(unix)]
    {
        use std::io::Seek;
        let mut f = f;
        f.seek(io::SeekFrom::End(0))
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        // IOCTL_DISK_GET_LENGTH_INFO
        let out = crate::win::ioctl_raw(f.as_raw_handle() as _, 0x0007_405C, &[], 8)?;
        Ok(crate::win::u64_at(&out, 0))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = meta;
        Err(io::ErrorKind::Unsupported.into())
    }
}

/// Heap buffer with the alignment unbuffered I/O requires.
pub struct AlignedBuf {
    ptr: *mut u8,
    layout: std::alloc::Layout,
}

// The buffer is plain owned memory.
unsafe impl Send for AlignedBuf {}

impl AlignedBuf {
    pub fn new(len: usize, align: usize) -> Self {
        let layout = std::alloc::Layout::from_size_align(len.max(1), align).expect("valid layout");
        let ptr = unsafe { std::alloc::alloc_zeroed(layout) };
        if ptr.is_null() {
            std::alloc::handle_alloc_error(layout);
        }
        Self { ptr, layout }
    }
    pub fn bytes_mut(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.ptr, self.layout.size()) }
    }
    pub fn bytes(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.ptr, self.layout.size()) }
    }
}

impl Drop for AlignedBuf {
    fn drop(&mut self) {
        unsafe { std::alloc::dealloc(self.ptr, self.layout) }
    }
}

pub fn u16_le(b: &[u8], o: usize) -> u16 {
    b.get(o..o + 2).map_or(0, |s| u16::from_le_bytes(s.try_into().unwrap()))
}
pub fn u32_le(b: &[u8], o: usize) -> u32 {
    b.get(o..o + 4).map_or(0, |s| u32::from_le_bytes(s.try_into().unwrap()))
}
pub fn u64_le(b: &[u8], o: usize) -> u64 {
    b.get(o..o + 8).map_or(0, |s| u64::from_le_bytes(s.try_into().unwrap()))
}
pub fn u32_be(b: &[u8], o: usize) -> u32 {
    b.get(o..o + 4).map_or(0, |s| u32::from_be_bytes(s.try_into().unwrap()))
}
pub fn u64_be(b: &[u8], o: usize) -> u64 {
    b.get(o..o + 8).map_or(0, |s| u64::from_be_bytes(s.try_into().unwrap()))
}

/// Printable text from a fixed-size, space- or NUL-padded field.
pub fn text(b: &[u8]) -> Option<String> {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    let s: String = String::from_utf8_lossy(&b[..end]).chars().filter(|c| !c.is_control()).collect();
    let s = s.trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// Lowercase hex, optionally reversed (little-endian serial numbers).
pub fn hex(b: &[u8], reverse: bool) -> String {
    let mut v = b.to_vec();
    if reverse {
        v.reverse();
    }
    v.iter().map(|x| format!("{x:02X}")).collect()
}

/// Standard hyphenated UUID from 16 big-endian bytes.
pub fn uuid_be(b: &[u8]) -> Option<String> {
    let b: [u8; 16] = b.get(..16)?.try_into().ok()?;
    if b.iter().all(|&x| x == 0) {
        return None;
    }
    Some(uuid::Uuid::from_bytes(b).hyphenated().to_string())
}

/// Creates a new file (never replacing one) for write tests, bypassing
/// the OS cache when the filesystem allows it. Returns whether the cache
/// is bypassed; buffers must then be [`AlignedBuf`]s with lengths a
/// multiple of 4 KiB.
pub fn create_uncached(path: &std::path::Path) -> io::Result<(File, bool)> {
    let mut o = OpenOptions::new();
    o.read(true).write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let mut d = o.clone();
        d.custom_flags(libc::O_DIRECT);
        match d.open(path) {
            Ok(f) => return Ok((f, true)),
            // tmpfs and some FUSE filesystems refuse O_DIRECT.
            Err(e) if e.raw_os_error() == Some(libc::EINVAL) => {}
            Err(e) => return Err(e),
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_NO_BUFFERING: u32 = 0x2000_0000;
        const FILE_FLAG_WRITE_THROUGH: u32 = 0x8000_0000;
        let mut d = o.clone();
        d.custom_flags(FILE_FLAG_NO_BUFFERING | FILE_FLAG_WRITE_THROUGH);
        if let Ok(f) = d.open(path) {
            return Ok((f, true));
        }
    }
    o.open(path).map(|f| (f, false))
}

/// Opens an existing file for reading, bypassing the cache when possible.
pub fn open_uncached(path: &std::path::Path) -> io::Result<(File, bool)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        if let Ok(f) = OpenOptions::new().read(true).custom_flags(libc::O_DIRECT).open(path) {
            return Ok((f, true));
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        if let Ok(f) = OpenOptions::new().read(true).share_mode(SHARE_READ_WRITE).custom_flags(0x2000_0000).open(path) {
            return Ok((f, true));
        }
    }
    let f = File::open(path)?;
    drop_cache(&f);
    Ok((f, false))
}

/// Asks the OS to forget cached pages of `f` (Linux), so the next read
/// comes from the drive.
pub fn drop_cache(f: &File) {
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        let _ = f.sync_data();
        unsafe { libc::posix_fadvise(f.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED) };
    }
    #[cfg(not(target_os = "linux"))]
    let _ = f;
}

/// Fast non-repeating test data: SplitMix64 of `seed` and the absolute
/// byte offset, so every 8-byte word is unique to its position. A drive
/// that maps two addresses to the same place (fake capacity) is caught.
pub fn pattern(buf: &mut [u8], abs_off: u64, seed: u64) {
    for (i, w) in buf.as_chunks_mut::<8>().0.iter_mut().enumerate() {
        let mut z = seed ^ (abs_off + 8 * i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        w.copy_from_slice(&z.to_le_bytes());
    }
}

/// True when `dir` is on a RAM filesystem (Linux tmpfs / ramfs), where
/// speed and write tests measure memory, not a drive.
pub fn is_ram_fs(dir: &std::path::Path) -> bool {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::ffi::OsStrExt;
        let Ok(c) = std::ffi::CString::new(dir.as_os_str().as_bytes()) else { return false };
        let mut st: libc::statfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statfs(c.as_ptr(), &mut st) } != 0 {
            return false;
        }
        const TMPFS: i64 = 0x0102_1994;
        const RAMFS: i64 = 0x8584_58f6;
        matches!(st.f_type as i64, TMPFS | RAMFS)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = dir;
        false
    }
}

#[cfg(test)]
mod aligned_tests {
    use super::read_aligned;
    use std::io;

    /// A device like a Windows raw disk: only whole 512-byte sectors, and
    /// a size (19 sectors) that is not a multiple of 4 KiB.
    fn device(data: &[u8]) -> impl Fn(u64, &mut [u8]) -> io::Result<usize> + '_ {
        move |off, buf| {
            if off % 512 != 0 || buf.len() % 512 != 0 {
                return Err(io::Error::from_raw_os_error(87)); // ERROR_INVALID_PARAMETER
            }
            let off = off as usize;
            if off >= data.len() {
                return Ok(0);
            }
            let n = buf.len().min(data.len() - off);
            buf[..n].copy_from_slice(&data[off..off + n]);
            Ok(n)
        }
    }

    #[test]
    fn unaligned_reads_are_rounded_to_sectors() {
        let data: Vec<u8> = (0..19 * 512).map(|i| (i * 7 % 251) as u8).collect();
        let read = device(&data);
        for (off, len) in [(0, 512), (1, 10), (500, 600), (4095, 2), (9000, 728), (9727, 1), (8192, 1536), (3, 9700)] {
            let mut buf = vec![0u8; len];
            read_aligned(&read, off, &mut buf).unwrap_or_else(|e| panic!("{off}+{len}: {e}"));
            assert_eq!(buf, data[off as usize..off as usize + len], "{off}+{len}");
        }
        let mut past = [0u8; 10];
        assert!(read_aligned(&read, 9725, &mut past).is_err(), "past the end");
    }
}

