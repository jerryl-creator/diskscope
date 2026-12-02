//! Read-only surface scan.
//!
//! Reads the whole raw disk in 1 MiB chunks, bypassing the page cache
//! (`O_DIRECT` / `FILE_FLAG_NO_BUFFERING`), and times every read. A chunk
//! that fails is re-read one logical sector at a time to pin down the bad
//! LBAs. Nothing is ever written.

use crate::drives::Disk;
use std::fs::{File, OpenOptions};
use std::io;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const CHUNK: u64 = 1 << 20;
const MAX_BAD_LISTED: usize = 10_000;

/// Classification of one chunk. Stored as `u8` in the block map.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum Cell {
    Unread = 0,
    Fast = 1,
    Ok = 2,
    Slow = 3,
    VerySlow = 4,
    Error = 5,
}

impl Cell {
    pub const ALL: [Cell; 6] = [Cell::Unread, Cell::Fast, Cell::Ok, Cell::Slow, Cell::VerySlow, Cell::Error];

    pub fn from_u8(v: u8) -> Cell {
        Cell::ALL.get(v as usize).copied().unwrap_or(Cell::Unread)
    }

    fn classify(d: Duration) -> Cell {
        match d.as_millis() {
            0..=10 => Cell::Fast,
            11..=50 => Cell::Ok,
            51..=200 => Cell::Slow,
            _ => Cell::VerySlow,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Cell::Unread => "not read",
            Cell::Fast => "≤10 ms",
            Cell::Ok => "≤50 ms",
            Cell::Slow => "≤200 ms",
            Cell::VerySlow => ">200 ms",
            Cell::Error => "read error",
        }
    }
}

/// Shared state of a running scan. Poll it from the UI thread.
pub struct Scan {
    pub disk_name: String,
    pub total: u64,
    pub sector: u32,
    /// One entry per [`CHUNK`]; values are [`Cell`] as `u8`.
    pub map: Vec<AtomicU8>,
    pub done: AtomicU64,
    pub counts: [AtomicU64; 6],
    /// LBAs (in logical sectors) that could not be read.
    pub bad: Mutex<Vec<u64>>,
    pub cancel: AtomicBool,
    pub finished: AtomicBool,
    pub error: Mutex<Option<String>>,
    started: Instant,
    ended: Mutex<Option<Instant>>,
}

impl Scan {
    pub fn chunks(&self) -> usize {
        self.map.len()
    }
    pub fn cell(&self, i: usize) -> Cell {
        Cell::from_u8(self.map[i].load(Relaxed))
    }
    pub fn count(&self, c: Cell) -> u64 {
        self.counts[c as usize].load(Relaxed)
    }
    pub fn fraction(&self) -> f64 {
        if self.total == 0 {
            1.0
        } else {
            self.done.load(Relaxed) as f64 / self.total as f64
        }
    }
    pub fn elapsed(&self) -> Duration {
        self.ended
            .lock()
            .unwrap()
            .unwrap_or_else(Instant::now)
            .duration_since(self.started)
    }
    /// Bytes per second so far.
    pub fn speed(&self) -> f64 {
        self.done.load(Relaxed) as f64 / self.elapsed().as_secs_f64().max(0.001)
    }
    pub fn eta(&self) -> Option<Duration> {
        let s = self.speed();
        let left = self.total.saturating_sub(self.done.load(Relaxed));
        (s > 0.0 && !self.is_finished()).then(|| Duration::from_secs_f64(left as f64 / s))
    }
    pub fn is_finished(&self) -> bool {
        self.finished.load(Relaxed)
    }
    pub fn stop(&self) {
        self.cancel.store(true, Relaxed);
    }
    /// Worst cell in chunk range `[a, b)`: used to draw a scaled-down map.
    pub fn worst(&self, a: usize, b: usize) -> Cell {
        let mut w = Cell::Unread;
        let mut any_read = false;
        for i in a..b.min(self.map.len()) {
            let c = self.cell(i);
            if c != Cell::Unread {
                any_read = true;
                w = w.max(c);
            }
        }
        if any_read { w } else { Cell::Unread }
    }
}

/// Starts a read-only scan of `disk` on a background thread.
pub fn start(disk: &Disk) -> Arc<Scan> {
    let chunks = disk.size.div_ceil(CHUNK) as usize;
    let scan = Arc::new(Scan {
        disk_name: disk.name.clone(),
        total: disk.size,
        sector: disk.logical_sector.max(512),
        map: (0..chunks).map(|_| AtomicU8::new(0)).collect(),
        done: AtomicU64::new(0),
        counts: Default::default(),
        bad: Mutex::new(Vec::new()),
        cancel: AtomicBool::new(false),
        finished: AtomicBool::new(false),
        error: Mutex::new(None),
        started: Instant::now(),
        ended: Mutex::new(None),
    });
    let s = scan.clone();
    let path = disk.path.clone();
    std::thread::spawn(move || {
        if let Err(e) = run(&path, &s) {
            *s.error.lock().unwrap() = Some(if e.kind() == io::ErrorKind::PermissionDenied {
                format!("{e} ({})", crate::ELEVATE_HINT)
            } else {
                e.to_string()
            });
        }
        *s.ended.lock().unwrap() = Some(Instant::now());
        s.finished.store(true, Relaxed);
    });
    scan
}

fn run(path: &str, s: &Scan) -> io::Result<()> {
    let f = open_raw(path)?;
    let mut buf = AlignedBuf::new(CHUNK as usize, 4096);
    for i in 0..s.map.len() {
        if s.cancel.load(Relaxed) {
            break;
        }
        let off = i as u64 * CHUNK;
        let len = CHUNK.min(s.total - off) as usize;
        let t = Instant::now();
        let cell = match read_at(&f, &mut buf.as_mut()[..len], off) {
            Ok(()) => Cell::classify(t.elapsed()),
            Err(_) => {
                locate_bad(&f, s, off, len, &mut buf);
                Cell::Error
            }
        };
        s.map[i].store(cell as u8, Relaxed);
        s.counts[cell as usize].fetch_add(1, Relaxed);
        s.done.fetch_add(len as u64, Relaxed);
    }
    Ok(())
}

/// Re-reads a failed chunk sector by sector, recording unreadable LBAs.
fn locate_bad(f: &File, s: &Scan, off: u64, len: usize, buf: &mut AlignedBuf) {
    let sec = s.sector as usize;
    for k in 0..len / sec {
        if s.cancel.load(Relaxed) {
            return;
        }
        let o = off + (k * sec) as u64;
        if read_at(f, &mut buf.as_mut()[..sec], o).is_err() {
            let mut bad = s.bad.lock().unwrap();
            if bad.len() < MAX_BAD_LISTED {
                bad.push(o / s.sector as u64);
            }
        }
    }
}

#[cfg(unix)]
fn open_raw(path: &str) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECT)
        .open(path)
}

#[cfg(windows)]
fn open_raw(path: &str) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 1;
    const FILE_SHARE_WRITE: u32 = 2;
    const FILE_FLAG_NO_BUFFERING: u32 = 0x2000_0000;
    OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_NO_BUFFERING)
        .open(path)
}

#[cfg(not(any(unix, windows)))]
fn open_raw(_: &str) -> io::Result<File> {
    Err(io::ErrorKind::Unsupported.into())
}

fn read_at(f: &File, buf: &mut [u8], off: u64) -> io::Result<()> {
    let mut done = 0;
    while done < buf.len() {
        #[cfg(unix)]
        let n = std::os::unix::fs::FileExt::read_at(f, &mut buf[done..], off + done as u64)?;
        #[cfg(windows)]
        let n = std::os::windows::fs::FileExt::seek_read(f, &mut buf[done..], off + done as u64)?;
        #[cfg(not(any(unix, windows)))]
        let n: usize = { let _ = (f, off); 0 };
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        done += n;
    }
    Ok(())
}

/// Heap buffer with the alignment unbuffered I/O requires.
struct AlignedBuf {
    ptr: *mut u8,
    layout: std::alloc::Layout,
}

impl AlignedBuf {
    fn new(len: usize, align: usize) -> Self {
        let layout = std::alloc::Layout::from_size_align(len, align).expect("valid layout");
        let ptr = unsafe { std::alloc::alloc_zeroed(layout) };
        if ptr.is_null() {
            std::alloc::handle_alloc_error(layout);
        }
        Self { ptr, layout }
    }
    fn as_mut(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.ptr, self.layout.size()) }
    }
}

impl Drop for AlignedBuf {
    fn drop(&mut self) {
        unsafe { std::alloc::dealloc(self.ptr, self.layout) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_and_worst() {
        assert_eq!(Cell::classify(Duration::from_millis(3)), Cell::Fast);
        assert_eq!(Cell::classify(Duration::from_millis(500)), Cell::VerySlow);
        assert!(Cell::Error > Cell::VerySlow);
    }

    /// Scans a regular file standing in for a disk.
    #[cfg(target_os = "linux")]
    #[test]
    fn scans_a_file() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/diskscope-surface-{}", std::process::id()));
        std::fs::write(&p, vec![7u8; 3 * CHUNK as usize]).unwrap();
        let disk = Disk {
            name: "test".into(),
            path: p.to_string_lossy().into(),
            model: String::new(),
            serial: None,
            bus: crate::drives::Bus::Other,
            size: 3 * CHUNK,
            logical_sector: 512,
            physical_sector: 512,
            rotational: None,
            removable: false,
            is_system: false,
            partitions: vec![],
        };
        let s = start(&disk);
        while !s.is_finished() {
            std::thread::sleep(Duration::from_millis(5));
        }
        // tmpfs does not support O_DIRECT; accept that as a clean error.
        if let Some(e) = s.error.lock().unwrap().clone() {
            eprintln!("skipped: {e}");
        } else {
            assert_eq!(s.done.load(Relaxed), 3 * CHUNK);
            assert_eq!(s.count(Cell::Error), 0);
            assert!((0..3).all(|i| s.cell(i) != Cell::Unread));
        }
        std::fs::remove_file(p).unwrap();
    }
}
