//! Free-space write + verify: fills free space with test files whose
//! contents depend on their position, then reads everything back and
//! checks every byte. Finds fake-capacity USB sticks and SD cards (they
//! wrap around and overwrite earlier data), bad areas, and data that
//! changes after it was written.
//!
//! Existing files are never touched: the test only creates files in a
//! new folder of its own, and deletes them afterwards (also when stopped).
//! Reads bypass the OS cache so the data really comes from the drive.

use crate::rawio::{AlignedBuf, create_uncached, drop_cache, open_uncached, pattern, read_exact_at, write_all_at};
use crate::smart::Status;
use crate::units::human;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Instant;

const MIB: u64 = 1 << 20;
/// Size of each test file.
pub const FILE: u64 = 1 << 30;
const CHUNK: usize = 4 << 20;

/// State of each MiB of test data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum Cell {
    Pending = 0,
    Written = 1,
    Ok = 2,
    Corrupt = 3,
    Unreadable = 4,
    WriteFailed = 5,
}

impl Cell {
    pub const ALL: [Cell; 6] = [Cell::Pending, Cell::Written, Cell::Ok, Cell::Corrupt, Cell::Unreadable, Cell::WriteFailed];
    fn from_u8(v: u8) -> Cell {
        Cell::ALL.get(v as usize).copied().unwrap_or(Cell::Pending)
    }
    pub fn label(self) -> &'static str {
        match self {
            Cell::Pending => crate::t!("not written yet"),
            Cell::Written => "written",
            Cell::Ok => "verified",
            Cell::Corrupt => crate::t!("wrong data"),
            Cell::Unreadable => crate::t!("read error"),
            Cell::WriteFailed => crate::t!("write error"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Plan {
    pub dir: PathBuf,
    /// Folder the test files go in (created by the test).
    pub folder: PathBuf,
    pub bytes: u64,
    pub free: u64,
    pub ssd: bool,
    pub problems: Vec<String>,
    pub warnings: Vec<String>,
}

impl Plan {
    pub fn ok(&self) -> bool {
        self.problems.is_empty()
    }
    pub fn files(&self) -> u64 {
        self.bytes.div_ceil(FILE)
    }
    pub fn describe(&self) -> String {
        let mut s = crate::tf!("Writes {} of test files ({} × up to 1 GiB) into a new folder\n  {}\nthen reads all of it back and checks every byte. The files are deleted at the end.\nExisting files are not touched. {} of {} free space is used.",
            human(self.bytes),
            self.files(),
            self.folder.display(),
            human(self.bytes),
            human(self.free)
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

/// Dry run. `amount` None = all free space except a safety margin.
/// `health` is the drive's SMART status, when known.
pub fn plan(dir: &Path, amount: Option<u64>, disks: &[crate::drives::Disk], health: Option<Status>) -> Plan {
    let stamp = crate::report::utc(crate::report::now_unix()).replace(' ', "-").replace(':', "");
    let mut p = Plan {
        dir: dir.to_path_buf(),
        folder: dir.join(format!("diskscope-verify-{stamp}")),
        bytes: 0,
        free: 0,
        ssd: false,
        problems: vec![],
        warnings: vec![],
    };
    if !dir.is_dir() {
        p.problems.push(crate::tf!("{} is not a folder", dir.display()));
        return p;
    }
    if p.folder.exists() {
        p.problems.push(crate::tf!("{} already exists", p.folder.display()));
    }
    if let Err(e) = writable(dir) {
        p.problems.push(e);
    }
    if crate::rawio::is_ram_fs(dir) {
        p.problems.push(crate::t!("this folder is on a RAM disk (tmpfs), not a drive").into());
    }
    if is_boot_dir(dir) {
        p.problems.push(crate::t!("this is the boot partition; filling it could stop the computer from starting. Test another drive.").into());
    }
    let (total, free) = match crate::drives::fs_space(dir) {
        Ok(x) => x,
        Err(e) => {
            p.problems.push(crate::tf!("cannot read free space: {e}"));
            return p;
        }
    };
    p.free = free;
    let usable = free.saturating_sub(crate::prealloc::reserve(total)) / MIB * MIB;
    p.bytes = match amount {
        Some(a) => (a / MIB * MIB).min(usable),
        None => usable,
    };
    if p.bytes < 16 * MIB {
        p.problems.push(crate::tf!("not enough free space to test ({} free, a safety margin is kept)", human(free)));
    }
    if let Some((d, _)) = crate::imaging::disk_of_path(dir, disks) {
        p.ssd = d.bus == crate::drives::Bus::Nvme || d.rotational == Some(false);
        if d.is_system && amount.is_none() {
            p.warnings.push(crate::t!("This is the system drive: filling it can make programs fail until the test ends. Consider testing a set amount instead.").into());
        }
        if p.ssd {
            p.warnings.push(crate::tf!("Writing {} uses a little of this SSD's write endurance.", human(p.bytes)));
        }
    }
    match health {
        Some(Status::Failing) => p.problems.push(crate::t!("SMART reports this drive as failing: writing to it can make things worse. Copy your data off first.").into()),
        Some(Status::Warning) => p.warnings.push(crate::t!("SMART reports problems with this drive: back up its data before a write test.").into()),
        _ => {}
    }
    p
}

/// A running (or finished) test. Poll it from the UI thread.
pub struct Verify {
    pub plan: Plan,
    /// One entry per MiB; values are [`Cell`] as u8.
    pub map: Vec<AtomicU8>,
    pub written: AtomicU64,
    pub checked: AtomicU64,
    pub write_speed: Mutex<Option<f64>>,
    pub read_speed: Mutex<Option<f64>>,
    pub phase: Mutex<&'static str>,
    pub uncached: AtomicBool,
    pub cancel: AtomicBool,
    pub finished: AtomicBool,
    pub error: Mutex<Option<String>>,
    pub keep_files: bool,
    started: Instant,
}

/// What the test concluded.
#[derive(Debug, Clone, PartialEq)]
pub struct Verdict {
    pub ok: u64,
    pub corrupt: u64,
    pub unreadable: u64,
    pub write_failed: u64,
    /// Data is correct only up to here, and wrong from here on:
    /// the drive is probably smaller than it claims.
    pub fake_capacity: Option<u64>,
    pub text: String,
}

impl Verify {
    pub fn cell(&self, i: usize) -> Cell {
        Cell::from_u8(self.map[i].load(Relaxed))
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
    pub fn elapsed_secs(&self) -> u64 {
        self.started.elapsed().as_secs()
    }
    /// Overall progress: writing is the first half, checking the second.
    pub fn fraction(&self) -> f32 {
        let t = self.plan.bytes.max(1) as f64;
        ((self.written.load(Relaxed) as f64 + self.checked.load(Relaxed) as f64) / (2.0 * t)).min(1.0) as f32
    }
    /// Worst cell in `[a, b)`, for drawing a scaled-down map.
    pub fn worst(&self, a: usize, b: usize) -> Cell {
        (a..b.min(self.map.len())).map(|i| self.cell(i)).max().unwrap_or(Cell::Pending)
    }

    pub fn verdict(&self) -> Verdict {
        let mut count = [0u64; 6];
        for i in 0..self.map.len() {
            count[self.cell(i) as usize] += MIB;
        }
        let bad = |c: Cell| matches!(c, Cell::Corrupt | Cell::Unreadable | Cell::WriteFailed);
        // Fake capacity: good data up to some point, (almost) all bad after it.
        let first_bad = (0..self.map.len()).find(|&i| bad(self.cell(i)));
        let fake = first_bad.filter(|&i| {
            let rest = self.map.len() - i;
            let bad_after = (i..self.map.len()).filter(|&k| bad(self.cell(k))).count();
            i > 0 && rest >= 16 && bad_after * 10 >= rest * 9
        });
        let (ok, corrupt, unreadable, wf) = (count[Cell::Ok as usize], count[Cell::Corrupt as usize], count[Cell::Unreadable as usize], count[Cell::WriteFailed as usize]);
        let text = if let Some(i) = fake {
            crate::tf!("FAKE OR FAILING DRIVE: data is only correct for the first {}. Everything written after that was lost or wrong. The drive is probably much smaller than it claims; do not store anything on it beyond that.",
                human(i as u64 * MIB)
            )
        } else if corrupt + unreadable + wf > 0 {
            crate::tf!("PROBLEMS FOUND: {} verified, {} came back wrong, {} could not be read, {} could not be written. Back up anything on this drive and stop using it.",
                human(ok),
                human(corrupt),
                human(unreadable),
                human(wf)
            )
        } else if self.cancelled() || ok < self.plan.bytes {
            crate::tf!("Stopped: {} verified, no errors so far.", human(ok))
        } else {
            crate::tf!("PASSED: all {} written and read back without a single wrong byte.", human(ok))
        };
        Verdict { ok, corrupt, unreadable, write_failed: wf, fake_capacity: fake.map(|i| i as u64 * MIB), text }
    }
}

pub fn start(plan: Plan, keep_files: bool) -> Arc<Verify> {
    start_with(plan, keep_files, |_| {})
}

/// Like [`start`]; `between` runs after writing and before checking
/// (tests use it to simulate a drive that loses data).
pub fn start_with(plan: Plan, keep_files: bool, between: impl FnOnce(&Path) + Send + 'static) -> Arc<Verify> {
    let cells = plan.bytes.div_ceil(MIB) as usize;
    let v = Arc::new(Verify {
        map: (0..cells).map(|_| AtomicU8::new(0)).collect(),
        plan,
        written: AtomicU64::new(0),
        checked: AtomicU64::new(0),
        write_speed: Mutex::new(None),
        read_speed: Mutex::new(None),
        phase: Mutex::new(crate::t!("Starting")),
        uncached: AtomicBool::new(true),
        cancel: AtomicBool::new(false),
        finished: AtomicBool::new(false),
        error: Mutex::new(None),
        keep_files,
        started: Instant::now(),
    });
    let v2 = v.clone();
    std::thread::spawn(move || {
        let r = run(&v2, between);
        if let Err(e) = r {
            *v2.error.lock().unwrap() = Some(e.to_string());
        }
        if !v2.keep_files {
            *v2.phase.lock().unwrap() = crate::t!("Deleting test files");
            let _ = std::fs::remove_dir_all(&v2.plan.folder);
        }
        *v2.phase.lock().unwrap() = if v2.cancelled() { crate::t!("Stopped") } else { crate::t!("Finished") };
        v2.finished.store(true, Relaxed);
    });
    v
}

/// Where to put test files on the volume mounted at `mount`: the home
/// folder when that is on the system root (`/` or `C:\`), which normal
/// users cannot write to; otherwise the mount point itself.
pub fn test_dir_for(mount: &Path) -> PathBuf {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    let is_root = mount == Path::new("/") || std::env::var("SystemDrive").is_ok_and(|d| mount == Path::new(&format!("{d}\\")));
    match home {
        Some(h) if is_root && h.starts_with(mount) => h,
        _ => mount.to_path_buf(),
    }
}

/// Whether new files can be created in `dir` (tries one and deletes it).
pub fn writable(dir: &Path) -> Result<(), String> {
    let probe = dir.join(format!(".diskscope-probe-{}", std::process::id()));
    match std::fs::OpenOptions::new().write(true).create_new(true).open(&probe) {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => Err(crate::tf!("cannot create files in {} (permission denied); choose a folder you own", dir.display())),
        Err(e) => Err(crate::tf!("cannot create files in {}: {e}", dir.display())),
    }
}

/// Linux boot / EFI partitions (`/boot`, `/boot/efi`, `/efi`).
pub fn is_boot_dir(dir: &Path) -> bool {
    let full = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    cfg!(unix) && (full.starts_with("/boot") || full.starts_with("/efi"))
}

fn file_path(folder: &Path, n: u64) -> PathBuf {
    folder.join(format!("{:04}.dsv", n + 1))
}

fn run(v: &Verify, between: impl FnOnce(&Path)) -> std::io::Result<()> {
    let seed = crate::report::now_unix().wrapping_mul(0x2545_F491_4F6C_DD1D) | 1;
    std::fs::create_dir(&v.plan.folder)?;
    let total = v.plan.bytes;
    let mut buf = AlignedBuf::new(CHUNK, 4096);
    let mut expect = vec![0u8; CHUNK];
    let mark = |from: u64, len: u64, c: Cell| {
        for i in from / MIB..(from + len).div_ceil(MIB) {
            if let Some(x) = v.map.get(i as usize) {
                x.store(c as u8, Relaxed);
            }
        }
    };

    // Write.
    *v.phase.lock().unwrap() = crate::t!("Writing");
    let t0 = Instant::now();
    let mut stop_at = total;
    'files: for n in 0..total.div_ceil(FILE) {
        let start = n * FILE;
        let len = FILE.min(total - start);
        let (f, uncached) = create_uncached(&file_path(&v.plan.folder, n))?;
        if !uncached {
            v.uncached.store(false, Relaxed);
        }
        let mut o = 0;
        while o < len {
            if v.cancelled() {
                stop_at = start + o;
                break 'files;
            }
            let k = (len - o).min(CHUNK as u64) as usize;
            pattern(&mut buf.bytes_mut()[..k], start + o, seed);
            if let Err(e) = write_all_at(&f, &buf.bytes()[..k], o) {
                // Out of space or a write error: what was written still gets checked.
                mark(start + o, total - (start + o), Cell::WriteFailed);
                stop_at = start + o;
                *v.error.lock().unwrap() = Some(crate::tf!("writing stopped at {}: {e}", human(start + o)));
                break 'files;
            }
            mark(start + o, k as u64, Cell::Written);
            o += k as u64;
            v.written.store(start + o, Relaxed);
        }
        f.sync_all()?;
        drop_cache(&f);
    }
    *v.write_speed.lock().unwrap() = Some(stop_at as f64 / t0.elapsed().as_secs_f64().max(1e-6));
    v.written.store(total, Relaxed);
    between(&v.plan.folder);

    // Read back and compare.
    *v.phase.lock().unwrap() = crate::t!("Checking");
    let t0 = Instant::now();
    for n in 0..stop_at.div_ceil(FILE) {
        let start = n * FILE;
        let len = FILE.min(stop_at - start);
        let f = match open_uncached(&file_path(&v.plan.folder, n)) {
            Ok((f, _)) => f,
            Err(_) => {
                mark(start, len, Cell::Unreadable);
                continue;
            }
        };
        let mut o = 0;
        while o < len {
            if v.cancelled() {
                return Ok(());
            }
            let k = (len - o).min(CHUNK as u64) as usize;
            match read_exact_at(&f, &mut buf.bytes_mut()[..k], o) {
                Ok(()) => {
                    pattern(&mut expect[..k], start + o, seed);
                    for (m, (got, want)) in buf.bytes()[..k].chunks(MIB as usize).zip(expect[..k].chunks(MIB as usize)).enumerate() {
                        mark(start + o + m as u64 * MIB, got.len() as u64, if got == want { Cell::Ok } else { Cell::Corrupt });
                    }
                }
                Err(_) => {
                    // Find which MiBs are unreadable.
                    for m in 0..(k as u64).div_ceil(MIB) {
                        let mo = o + m * MIB;
                        let ml = MIB.min(len - mo) as usize;
                        let c = match read_exact_at(&f, &mut buf.bytes_mut()[..ml], mo) {
                            Ok(()) => {
                                pattern(&mut expect[..ml], start + mo, seed);
                                if buf.bytes()[..ml] == expect[..ml] { Cell::Ok } else { Cell::Corrupt }
                            }
                            Err(_) => Cell::Unreadable,
                        };
                        mark(start + mo, ml as u64, c);
                    }
                }
            }
            o += k as u64;
            v.checked.store(start + o, Relaxed);
        }
    }
    *v.read_speed.lock().unwrap() = Some(stop_at as f64 / t0.elapsed().as_secs_f64().max(1e-6));
    v.checked.store(total, Relaxed);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn dir(name: &str) -> PathBuf {
        let d = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/verifytest-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn small_plan(d: &Path, bytes: u64) -> Plan {
        Plan { dir: d.into(), folder: d.join("t"), bytes, free: bytes, ssd: false, problems: vec![], warnings: vec![] }
    }

    fn wait(v: &Verify) {
        let t0 = Instant::now();
        while !v.is_finished() {
            std::thread::sleep(Duration::from_millis(10));
            assert!(t0.elapsed() < Duration::from_secs(60));
        }
    }

    #[test]
    fn passes_on_a_good_drive_and_cleans_up() {
        let d = dir("good");
        let v = start(small_plan(&d, 24 * MIB), false);
        wait(&v);
        assert!(v.error.lock().unwrap().is_none(), "{:?}", v.error.lock().unwrap());
        let r = v.verdict();
        assert_eq!(r.ok, 24 * MIB);
        assert!(r.text.starts_with("PASSED"), "{}", r.text);
        assert!(!d.join("t").exists(), "test files deleted");
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A "fake" drive: after 8 MiB, writes land on top of earlier data.
    #[test]
    fn detects_fake_capacity() {
        let d = dir("fake");
        let v = start_with(small_plan(&d, 40 * MIB), false, |folder| {
            let p = folder.join("0001.dsv");
            let mut data = std::fs::read(&p).unwrap();
            let (head, tail) = data.split_at_mut(8 << 20);
            // Everything after 8 MiB is a copy of the first MiB (wrap-around).
            for c in tail.chunks_mut(1 << 20) {
                c.copy_from_slice(&head[..c.len()]);
            }
            std::fs::write(&p, &data).unwrap();
        });
        wait(&v);
        let r = v.verdict();
        assert_eq!(r.fake_capacity, Some(8 * MIB), "{}", r.text);
        assert_eq!(r.ok, 8 * MIB);
        assert!(r.text.starts_with("FAKE"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn reports_scattered_corruption() {
        let d = dir("flip");
        let v = start_with(small_plan(&d, 32 * MIB), false, |folder| {
            let p = folder.join("0001.dsv");
            let mut data = std::fs::read(&p).unwrap();
            data[(5 << 20) + 123] ^= 1; // one flipped bit
            std::fs::write(&p, &data).unwrap();
        });
        wait(&v);
        let r = v.verdict();
        assert_eq!(r.corrupt, MIB);
        assert_eq!(r.fake_capacity, None);
        assert!(r.text.starts_with("PROBLEMS"));
        assert_eq!(v.cell(5), Cell::Corrupt);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn pattern_depends_on_position() {
        let (mut a, mut b) = (vec![0u8; 64], vec![0u8; 64]);
        pattern(&mut a, 0, 7);
        pattern(&mut b, 64, 7);
        assert_ne!(a, b);
        pattern(&mut b, 0, 7);
        assert_eq!(a, b);
    }
}
