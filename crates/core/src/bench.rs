//! Speed test on a mounted drive: sequential and random 4 KiB reads and
//! writes on one temporary test file, bypassing the OS cache. Only the
//! test file is written, and it is deleted afterwards (also when stopped
//! or on error). Data is random, so drives that compress do not cheat.

use crate::rawio::{AlignedBuf, create_uncached, drop_cache, read_exact_at, write_all_at};
use crate::units::human;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MIB: u64 = 1 << 20;
const SEQ: usize = 1 << 20;
const RND: usize = 4096;
/// Each random test runs this long.
const RND_TIME: Duration = Duration::from_secs(4);
/// Write-speed samples are taken every this many bytes.
const SLICE: u64 = 64 * MIB;
pub const THREADS: usize = 8;

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub name: &'static str,
    /// Bytes per second.
    pub speed: f64,
    /// Operations per second (random tests).
    pub iops: Option<f64>,
    /// Average time per operation (random tests).
    pub latency_us: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct Plan {
    pub dir: PathBuf,
    pub file: PathBuf,
    pub size: u64,
    pub free: u64,
    pub problems: Vec<String>,
    pub warnings: Vec<String>,
}

impl Plan {
    pub fn ok(&self) -> bool {
        self.problems.is_empty()
    }
    pub fn describe(&self) -> String {
        let mut s = crate::tf!("Writes a {} test file in {}, reads it back, then deletes it.\nTests: sequential 1 MiB write and read, random 4 KiB write and read (1 and {THREADS} threads), about 30 seconds in all.",
            human(self.size),
            self.dir.display()
        );
        for w in &self.warnings {
            s.push_str(&format!("\n! {w}"));
        }
        for p in &self.problems {
            s.push_str(&format!("\n✗ {p}"));
        }
        s
    }
}

/// Dry run: checks the folder and free space. Writes nothing.
pub fn plan(dir: &Path, size: u64) -> Plan {
    let size = (size / MIB).max(16) * MIB;
    let mut p = Plan {
        dir: dir.to_path_buf(),
        file: dir.join(format!(".diskscope-speed-{}.tmp", std::process::id())),
        size,
        free: 0,
        problems: vec![],
        warnings: vec![],
    };
    if !dir.is_dir() {
        p.problems.push(crate::tf!("{} is not a folder", dir.display()));
        return p;
    }
    match crate::drives::fs_space(dir) {
        Ok((total, free)) => {
            p.free = free;
            if free < size + crate::prealloc::reserve(total) {
                p.problems.push(crate::tf!("not enough free space: the test needs {} plus a safety margin, {} free", human(size), human(free)));
            }
        }
        Err(e) => p.problems.push(crate::tf!("cannot read free space: {e}")),
    }
    if let Err(e) = crate::verify::writable(dir) {
        p.problems.push(e);
    }
    if crate::rawio::is_ram_fs(dir) {
        p.warnings.push(crate::t!("This folder is on a RAM disk (tmpfs): the test measures memory, not a drive.").into());
    }
    if crate::verify::is_boot_dir(dir) {
        p.warnings.push(crate::t!("This is the boot partition, which is usually small and rarely used for data.").into());
    }
    if p.file.exists() {
        p.problems.push(crate::tf!("{} already exists", p.file.display()));
    }
    p
}

/// A running (or finished) speed test. Poll it from the UI thread.
pub struct Bench {
    pub plan: Plan,
    pub rows: Mutex<Vec<Row>>,
    /// Sequential write speed per 64 MiB slice (shows the SSD cache running out).
    pub curve: Mutex<Vec<f64>>,
    pub phase: Mutex<&'static str>,
    /// The OS cache was bypassed (false on tmpfs and some network drives).
    pub uncached: AtomicBool,
    pub done: AtomicU64,
    pub total: AtomicU64,
    pub cancel: AtomicBool,
    pub finished: AtomicBool,
    pub error: Mutex<Option<String>>,
}

impl Bench {
    pub fn fraction(&self) -> f32 {
        let t = self.total.load(Relaxed).max(1);
        (self.done.load(Relaxed) as f64 / t as f64).min(1.0) as f32
    }
    pub fn is_finished(&self) -> bool {
        self.finished.load(Relaxed)
    }
    pub fn stop(&self) {
        self.cancel.store(true, Relaxed);
    }
    fn cancelled(&self) -> bool {
        self.cancel.load(Relaxed)
    }
    pub fn phase(&self) -> &'static str {
        *self.phase.lock().unwrap()
    }
    /// Lines for the diagnostics report.
    pub fn summary(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .rows
            .lock()
            .unwrap()
            .iter()
            .map(|r| {
                let mut s = format!("{}: {}/s", r.name, human(r.speed as u64));
                if let Some(i) = r.iops {
                    s.push_str(&crate::tf!(" · {i:.0} IOPS"));
                }
                s
            })
            .collect();
        v.insert(0, crate::tf!("{} test file in {}", human(self.plan.size), self.plan.dir.display()));
        v
    }
}

/// Deletes the test file when the run ends, however it ends.
struct Cleanup(PathBuf);
impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub fn start(plan: Plan) -> Arc<Bench> {
    let b = Arc::new(Bench {
        plan,
        rows: Mutex::new(Vec::new()),
        curve: Mutex::new(Vec::new()),
        phase: Mutex::new(crate::t!("Starting")),
        uncached: AtomicBool::new(false),
        done: AtomicU64::new(0),
        total: AtomicU64::new(1),
        cancel: AtomicBool::new(false),
        finished: AtomicBool::new(false),
        error: Mutex::new(None),
    });
    let b2 = b.clone();
    std::thread::spawn(move || {
        if let Err(e) = run(&b2) {
            *b2.error.lock().unwrap() = Some(e.to_string());
        }
        *b2.phase.lock().unwrap() = if b2.cancelled() { crate::t!("Stopped") } else { crate::t!("Done") };
        b2.finished.store(true, Relaxed);
    });
    b
}

/// xorshift64*: fast random offsets.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
}

fn seed() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64) | 1
}

fn run(b: &Bench) -> std::io::Result<()> {
    let size = b.plan.size;
    let rnd_budget = RND_TIME.as_millis() as u64;
    // Progress units: bytes for sequential phases, milliseconds × 1 MiB for timed ones.
    b.total.store(2 * size + 3 * rnd_budget * MIB, Relaxed);
    let (f, uncached) = create_uncached(&b.plan.file)?;
    let _cleanup = Cleanup(b.plan.file.clone());
    b.uncached.store(uncached, Relaxed);
    let mut buf = AlignedBuf::new(SEQ, 4096);
    crate::rawio::pattern(buf.bytes_mut(), 0, seed());

    // Sequential write, with a speed sample per slice.
    *b.phase.lock().unwrap() = crate::t!("Sequential write");
    let t0 = Instant::now();
    let mut slice_t = Instant::now();
    let mut off = 0;
    while off < size {
        if b.cancelled() {
            return Ok(());
        }
        // Change the data a little each time (defeats dedup).
        buf.bytes_mut()[..8].copy_from_slice(&off.to_le_bytes());
        write_all_at(&f, buf.bytes(), off)?;
        off += SEQ as u64;
        b.done.store(off, Relaxed);
        if off % SLICE == 0 {
            let dt = slice_t.elapsed().as_secs_f64().max(1e-6);
            b.curve.lock().unwrap().push(SLICE as f64 / dt);
            slice_t = Instant::now();
        }
    }
    f.sync_all()?;
    let w = size as f64 / t0.elapsed().as_secs_f64().max(1e-6);
    b.rows.lock().unwrap().push(Row { name: crate::t!("Sequential write"), speed: w, iops: None, latency_us: None });

    // Sequential read.
    *b.phase.lock().unwrap() = crate::t!("Sequential read");
    drop_cache(&f);
    let t0 = Instant::now();
    let mut off = 0;
    while off < size {
        if b.cancelled() {
            return Ok(());
        }
        read_exact_at(&f, buf.bytes_mut(), off)?;
        off += SEQ as u64;
        b.done.store(size + off, Relaxed);
    }
    let r = size as f64 / t0.elapsed().as_secs_f64().max(1e-6);
    b.rows.lock().unwrap().push(Row { name: crate::t!("Sequential read"), speed: r, iops: None, latency_us: None });

    // Random 4 KiB: write, read, read with several threads.
    let blocks = size / RND as u64;
    let base = 2 * size;
    let timed = |name: &'static str, k: u64, threads: usize, write: bool, f: &File| -> std::io::Result<()> {
        *b.phase.lock().unwrap() = name;
        if !write {
            drop_cache(f);
        }
        let ops = AtomicU64::new(0);
        let t0 = Instant::now();
        std::thread::scope(|s| -> std::io::Result<()> {
            let mut handles = Vec::new();
            for t in 0..threads {
                let ops = &ops;
                handles.push(s.spawn(move || -> std::io::Result<()> {
                    let mut rng = Rng(seed() ^ ((t as u64 + 1) * 0x9E37));
                    let mut small = AlignedBuf::new(RND, 4096);
                    crate::rawio::pattern(small.bytes_mut(), t as u64, rng.next());
                    while t0.elapsed() < RND_TIME && !b.cancelled() {
                        let at = (rng.next() % blocks) * RND as u64;
                        if write {
                            write_all_at(f, small.bytes(), at)?;
                        } else {
                            read_exact_at(f, small.bytes_mut(), at)?;
                        }
                        let n = ops.fetch_add(1, Relaxed) + 1;
                        if t == 0 && n.is_multiple_of(64) {
                            b.done.store(base + (k * rnd_budget + t0.elapsed().as_millis() as u64) * MIB, Relaxed);
                        }
                    }
                    Ok(())
                }));
            }
            for h in handles {
                h.join().expect("bench thread")?;
            }
            Ok(())
        })?;
        if write {
            f.sync_all()?;
        }
        if b.cancelled() {
            return Ok(());
        }
        let secs = t0.elapsed().as_secs_f64().max(1e-6);
        let n = ops.load(Relaxed) as f64;
        b.rows.lock().unwrap().push(Row {
            name,
            speed: n * RND as f64 / secs,
            iops: Some(n / secs),
            latency_us: Some(secs * 1e6 * threads as f64 / n.max(1.0)),
        });
        Ok(())
    };
    // Reads first: random writes leave an SSD busy with background
    // cleanup that would slow the reads measured after them.
    timed(crate::t!("Random 4K read"), 0, 1, false, &f)?;
    if b.cancelled() {
        return Ok(());
    }
    let name: &'static str = crate::t!("Random 4K read, 8 threads");
    timed(name, 1, THREADS, false, &f)?;
    if b.cancelled() {
        return Ok(());
    }
    timed(crate::t!("Random 4K write"), 2, 1, true, &f)?;
    b.done.store(b.total.load(Relaxed), Relaxed);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_and_cleans_up() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/benchtest-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut p = plan(&dir, 16 * MIB);
        // Small test: ignore the free-space margin of a full dev disk.
        p.problems.retain(|x| !x.starts_with("not enough"));
        assert!(p.ok(), "{:?}", p.problems);
        let b = start(p);
        let t0 = Instant::now();
        while !b.is_finished() {
            std::thread::sleep(Duration::from_millis(20));
            assert!(t0.elapsed() < Duration::from_secs(60));
        }
        assert!(b.error.lock().unwrap().is_none(), "{:?}", b.error.lock().unwrap());
        let rows = b.rows.lock().unwrap();
        assert_eq!(rows.len(), 5);
        assert!(rows.iter().all(|r| r.speed > 0.0));
        assert!(!b.plan.file.exists(), "test file deleted");
        assert!(b.fraction() >= 0.99);
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn plan_refuses_missing_folder() {
        assert!(!plan(Path::new("/definitely/not/here"), 1 << 30).ok());
    }
}
