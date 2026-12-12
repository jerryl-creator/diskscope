//! Bad-sector repair: makes a drive swap unreadable sectors for spares.
//!
//! A drive only replaces ("reallocates") a sector it can't read when that
//! sector is written. So, for every unreadable sector a surface scan found:
//!
//! 1. Read it again a few times. If it reads now, write the same data back
//!    (nothing is lost) and check it.
//! 2. If it still can't be read, its data is already gone: write zeros to
//!    it (only the unreadable logical sectors; readable neighbours in the
//!    same physical sector keep their data), then read it back to check
//!    the drive now answers.
//!
//! Optionally, very slow but readable 1 MiB blocks are "refreshed": read,
//! written back unchanged and checked, which lets the drive move weak
//! sectors before they fail.
//!
//! Writes are in whole physical sectors (a 4K drive can't write half of
//! one), bypass the OS cache and are synced, and every write is read back.
//! Nothing is written outside the listed sectors.

use crate::drives::Disk;
use crate::rawio::AlignedBuf;
use crate::smart::Status;
use crate::units::human;
use std::fs::File;
use std::io;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Reads tried on an unreadable sector before its data is given up.
const RETRIES: usize = 3;
/// A refreshed block that still takes longer than this is reported.
const SLOW_AFTER: Duration = Duration::from_millis(200);

/// The drive (or image file) to repair.
#[derive(Debug, Clone)]
pub struct Target {
    pub path: String,
    pub name: String,
    pub model: String,
    pub size: u64,
    pub logical: u64,
    pub physical: u64,
    pub disk: Option<Disk>,
    /// A regular file (an image, or a simulated drive), not a device.
    pub file: bool,
}

impl Target {
    pub fn disk(d: &Disk) -> Target {
        let logical = (d.logical_sector as u64).max(512);
        let physical = (d.physical_sector as u64).max(logical);
        Target {
            path: d.path.clone(),
            name: d.name.clone(),
            model: d.model.clone(),
            size: d.size,
            logical,
            // A physical size that isn't a multiple of the logical one is
            // a misreport: fall back to the logical size.
            physical: if physical.is_multiple_of(logical) { physical } else { logical },
            disk: Some(d.clone()),
            file: std::fs::metadata(&d.path).is_ok_and(|m| m.is_file()),
        }
    }

    pub fn image(path: &str, size: u64, logical: u64, physical: u64) -> Target {
        Target {
            path: path.into(),
            name: std::path::Path::new(path).file_name().map_or(path.into(), |n| n.to_string_lossy().into_owned()),
            model: String::new(),
            size,
            logical,
            physical,
            disk: None,
            file: true,
        }
    }
}

/// What will be written, and what stands in the way.
#[derive(Debug, Clone)]
pub struct Plan {
    pub target: Target,
    /// Unreadable logical sectors (LBAs), sorted, no duplicates.
    pub bad: Vec<u64>,
    /// Byte offsets of the 1 MiB blocks to refresh.
    pub slow: Vec<u64>,
    /// The scan stopped listing bad sectors (too many): scan again after.
    pub list_full: bool,
    pub problems: Vec<String>,
    pub warnings: Vec<String>,
}

impl Plan {
    pub fn ok(&self) -> bool {
        self.problems.is_empty() && (!self.bad.is_empty() || !self.slow.is_empty())
    }

    /// What the user types to confirm: the drive's model, or its name.
    pub fn confirm_text(&self) -> String {
        if self.target.model.trim().is_empty() { self.target.name.clone() } else { self.target.model.trim().to_string() }
    }

    /// The plan as text: plain lines, then problems ("✗ ") and warnings ("! ").
    pub fn describe(&self) -> String {
        let mut out = Vec::new();
        if !self.bad.is_empty() {
            out.push(crate::tf!("{} unreadable sector(s) on {} are written, in {} place(s):", self.bad.len(), self.target.name, self.units().len()));
            out.extend(self.places().into_iter().map(|l| format!("  • {l}")));
        }
        if !self.slow.is_empty() {
            out.push(crate::tf!("{} slow block(s) ({}) are read and written back unchanged.", self.slow.len(), human(self.slow.len() as u64 * crate::surface::CHUNK)));
        }
        out.push(crate::tf!("Each write is a whole {} B physical sector, goes straight to the drive and is read back to check it. Nothing else on the drive is touched.", self.target.physical));
        out.extend(self.problems.iter().map(|x| format!("✗ {x}")));
        out.extend(self.warnings.iter().map(|x| format!("! {x}")));
        out.join("\n")
    }

    /// Physical sectors to write: (byte offset, length), sorted.
    pub fn units(&self) -> Vec<(u64, u64)> {
        let (l, ph) = (self.target.logical, self.target.physical);
        let mut v: Vec<u64> = self.bad.iter().map(|lba| lba * l / ph * ph).filter(|o| o + ph <= self.target.size).collect();
        v.dedup();
        v.into_iter().map(|o| (o, ph)).collect()
    }

    /// Where the unreadable sectors are, for the user: one line per
    /// partition (or gap) that holds some.
    pub fn places(&self) -> Vec<String> {
        let l = self.target.logical;
        let parts = self.target.disk.as_ref().map(|d| d.partitions.clone()).unwrap_or_default();
        let mut out: Vec<(String, u64)> = Vec::new();
        for lba in &self.bad {
            let at = lba * l;
            let label = match parts.iter().find(|p| at >= p.start && at < p.start + p.size) {
                Some(p) => {
                    let mut s = p.name.clone();
                    if let Some(fs) = &p.fs {
                        s.push_str(&format!(" ({fs})"));
                    }
                    if let Some(m) = &p.mount {
                        s.push_str(&format!(" {m}"));
                    }
                    s
                }
                None => crate::t!("outside any partition").to_string(),
            };
            match out.iter_mut().find(|(n, _)| *n == label) {
                Some((_, c)) => *c += 1,
                None => out.push((label, 1)),
            }
        }
        out.into_iter().map(|(n, c)| crate::tf!("{n}: {c} sector(s)")).collect()
    }
}

/// Builds the plan from a finished surface scan of `disk`.
pub fn plan(disk: &Disk, scan: &crate::surface::Scan, refresh_slow: bool, health: Option<Status>) -> Plan {
    let slow = if refresh_slow {
        (0..scan.chunks())
            .filter(|&i| scan.cell(i) == crate::surface::Cell::VerySlow)
            .map(|i| i as u64 * crate::surface::CHUNK)
            .collect()
    } else {
        Vec::new()
    };
    let bad = scan.bad.lock().unwrap().clone();
    let list_full = bad.len() >= crate::surface::MAX_BAD_LISTED;
    let mut p = plan_for(Target::disk(disk), bad, slow, health);
    if scan.disk_name != disk.name || scan.total != disk.size {
        p.problems.push(crate::t!("the scan was of a different drive: scan this one first").into());
    }
    if scan.fraction() < 1.0 {
        p.warnings.push(crate::t!("The scan did not finish: only the sectors it found are repaired.").into());
    }
    p.list_full = list_full;
    if list_full {
        p.warnings.push(crate::t!("The scan found more unreadable sectors than it lists. Repair these, then scan again.").into());
    }
    p
}

/// Builds the plan for a target and a list of bad sectors / slow blocks.
pub fn plan_for(target: Target, mut bad: Vec<u64>, mut slow: Vec<u64>, health: Option<Status>) -> Plan {
    bad.sort_unstable();
    bad.dedup();
    slow.sort_unstable();
    slow.dedup();
    let mut p = Plan { target, bad, slow, list_full: false, problems: Vec::new(), warnings: Vec::new() };
    checks(&mut p, health);
    p
}

fn checks(p: &mut Plan, health: Option<Status>) {
    let t = &p.target;
    if p.bad.is_empty() && p.slow.is_empty() {
        p.problems.push(crate::t!("nothing to repair: the scan found no unreadable sectors").into());
    }
    if let Some(&last) = p.bad.last()
        && last * t.logical >= t.size
    {
        p.problems.push(crate::t!("a listed sector lies past the end of the drive: scan it again").into());
    }
    if let Some(d) = &t.disk {
        if d.is_system {
            p.problems.push(crate::tf!("{} holds the running operating system: it can't be repaired while it runs. Start the computer from another drive (a live USB) to repair it.", d.name));
        }
        for x in &d.partitions {
            if let Some(m) = &x.mount {
                if cfg!(windows) {
                    p.warnings.push(crate::tf!("{m} is taken offline during the repair: close any programs using it"));
                } else {
                    p.problems.push(crate::tf!("{} is mounted at {m}: unmount it first", x.name));
                }
            }
        }
        p.problems.extend(crate::partition::safety::in_use(d));
        if !t.file && crate::is_elevated() == Some(false) {
            p.problems.push(crate::tf!("writing to a drive needs admin rights ({})", crate::elevate_hint()));
        }
        if d.rotational == Some(false) {
            p.warnings.push(crate::t!("This is an SSD. It remaps sectors on its own; writing them still helps, but an SSD with unreadable sectors is near the end of its life.").into());
        }
    }
    match health {
        Some(Status::Failing) => p.warnings.push(crate::t!("The drive reports that it is failing. Repairing sectors does not make it reliable again: copy your data off it first (Clone or Image disk), then repair.").into()),
        Some(Status::Warning) => p.warnings.push(crate::t!("The drive reports a health warning: copy anything important off it first.").into()),
        _ => {}
    }
    if p.bad.len() > 1000 {
        p.warnings.push(crate::tf!("{} unreadable sectors is a lot: the drive is likely failing. Repairing them may not last.", p.bad.len()));
    }
    if !p.bad.is_empty() {
        p.warnings.push(crate::t!("Data that can't be read is replaced with zeros. Files using those sectors stay damaged; check the filesystem afterwards (Windows: chkdsk /f; Linux: fsck).").into());
    }
}

/// What happened to one physical sector or block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fate {
    /// It read on a retry; the same data was written back and checked.
    Kept,
    /// Unreadable; zeros written over these logical sectors and checked.
    Zeroed(Vec<u64>),
    /// Writing or checking failed: the drive could not fix it.
    StillBad(String),
    /// A slow block was rewritten unchanged; how long it takes to read now.
    Refreshed(Duration),
}

#[derive(Debug, Clone)]
pub struct Entry {
    /// Byte offset and length.
    pub at: u64,
    pub len: u64,
    pub fate: Fate,
}

/// SMART counters before and after: (name, before, after).
pub type Counters = Vec<(&'static str, Option<u64>, Option<u64>)>;

/// Shared state of a running repair. Poll it from the UI thread.
pub struct Job {
    pub plan: Plan,
    /// Units (physical sectors and blocks) handled so far, out of `total`.
    pub done: AtomicU64,
    pub total: u64,
    pub log: Mutex<Vec<Entry>>,
    pub counters: Mutex<Counters>,
    pub error: Mutex<Option<String>>,
    cancel: AtomicBool,
    finished: AtomicBool,
    started: Instant,
    ended: Mutex<Option<Instant>>,
}

impl Job {
    fn new(plan: Plan) -> Job {
        let total = (plan.units().len() + plan.slow.len()) as u64;
        Job {
            plan,
            done: AtomicU64::new(0),
            total,
            log: Mutex::new(Vec::new()),
            counters: Mutex::new(Vec::new()),
            error: Mutex::new(None),
            cancel: AtomicBool::new(false),
            finished: AtomicBool::new(false),
            started: Instant::now(),
            ended: Mutex::new(None),
        }
    }
    pub fn stop(&self) {
        self.cancel.store(true, Relaxed);
    }
    pub fn stopping(&self) -> bool {
        self.cancel.load(Relaxed)
    }
    pub fn is_finished(&self) -> bool {
        self.finished.load(Relaxed)
    }
    pub fn fraction(&self) -> f64 {
        if self.total == 0 { 1.0 } else { self.done.load(Relaxed) as f64 / self.total as f64 }
    }
    pub fn elapsed(&self) -> Duration {
        self.ended.lock().unwrap().unwrap_or_else(Instant::now).duration_since(self.started)
    }
    /// Counts of each fate: (kept, zeroed logical sectors, still bad, refreshed).
    pub fn summary(&self) -> Summary {
        let mut s = Summary::default();
        for e in self.log.lock().unwrap().iter() {
            match &e.fate {
                Fate::Kept => s.kept += 1,
                Fate::Zeroed(v) => {
                    s.zeroed += v.len() as u64;
                    s.zeroed_lbas.extend(v.iter().copied());
                }
                Fate::StillBad(_) => {
                    s.still_bad += 1;
                    s.still_bad_at.push(e.at);
                }
                Fate::Refreshed(d) => {
                    s.refreshed += 1;
                    if *d > SLOW_AFTER {
                        s.still_slow += 1;
                    }
                }
            }
        }
        s
    }
}

#[derive(Debug, Clone, Default)]
pub struct Summary {
    /// Physical sectors that read again and kept their data.
    pub kept: u64,
    /// Logical sectors whose data was lost and replaced by zeros.
    pub zeroed: u64,
    pub zeroed_lbas: Vec<u64>,
    /// Physical sectors or blocks the drive could not fix.
    pub still_bad: u64,
    pub still_bad_at: Vec<u64>,
    pub refreshed: u64,
    /// Refreshed blocks that are still slow.
    pub still_slow: u64,
}

/// The drive as the repair sees it. Implemented for the real drive and,
/// in tests, for a simulated one with failing sectors.
pub trait Dev: Sync {
    fn read(&self, off: u64, buf: &mut [u8]) -> io::Result<()>;
    fn write(&self, off: u64, buf: &[u8]) -> io::Result<()>;
    fn sync(&self) -> io::Result<()>;
}

struct FileDev {
    f: File,
    path: String,
    #[cfg(windows)]
    _locks: Locks,
}

impl Dev for FileDev {
    fn read(&self, off: u64, buf: &mut [u8]) -> io::Result<()> {
        #[cfg(debug_assertions)]
        crate::fault::read(&self.path, off, buf.len())?;
        crate::rawio::read_exact_at(&self.f, buf, off)
    }
    fn write(&self, off: u64, buf: &[u8]) -> io::Result<()> {
        crate::rawio::write_all_at(&self.f, buf, off)?;
        #[cfg(debug_assertions)]
        crate::fault::wrote(&self.path, off, buf.len());
        let _ = &self.path;
        Ok(())
    }
    fn sync(&self) -> io::Result<()> {
        self.f.sync_all()
    }
}

#[cfg(windows)]
struct Locks(#[allow(dead_code)] Vec<crate::win::Handle>);
// Only held (and closed on drop), never used across threads.
#[cfg(windows)]
unsafe impl Sync for Locks {}
#[cfg(windows)]
unsafe impl Send for Locks {}

/// Starts the repair on a background thread. Check `plan.ok()` first; the
/// drive is checked again before anything is written.
pub fn start(plan: Plan) -> Arc<Job> {
    let job = Arc::new(Job::new(plan));
    let j = job.clone();
    std::thread::spawn(move || {
        let _awake = crate::keep_awake();
        let before = j.plan.target.disk.as_ref().and_then(counters);
        match open(&j.plan) {
            Ok(dev) => {
                if let Err(e) = run(&dev, &j) {
                    *j.error.lock().unwrap() = Some(e);
                }
            }
            Err(e) => *j.error.lock().unwrap() = Some(crate::tf!("{e}. Nothing was written.")),
        }
        if let Some(d) = &j.plan.target.disk {
            let after = counters(d);
            *j.counters.lock().unwrap() = merge_counters(before, after);
        }
        *j.ended.lock().unwrap() = Some(Instant::now());
        j.finished.store(true, Relaxed);
    });
    job
}

fn counters(d: &Disk) -> Option<Vec<(&'static str, u64)>> {
    crate::smart::read(d).ok().map(|h| {
        h.counters
            .into_iter()
            .filter(|(n, _)| matches!(*n, "Reallocated sectors" | "Pending sectors" | "Uncorrectable" | "Reported uncorrectable" | "Media errors"))
            .collect()
    })
}

fn merge_counters(before: Option<Vec<(&'static str, u64)>>, after: Option<Vec<(&'static str, u64)>>) -> Counters {
    let (b, a) = (before.unwrap_or_default(), after.unwrap_or_default());
    let mut out: Counters = Vec::new();
    for (n, v) in &b {
        out.push((n, Some(*v), a.iter().find(|(m, _)| m == n).map(|x| x.1)));
    }
    for (n, v) in &a {
        if !out.iter().any(|(m, _, _)| m == n) {
            out.push((n, None, Some(*v)));
        }
    }
    out
}

/// Opens the drive for writing, after checking it is still the same drive
/// and nothing has started using it.
fn open(plan: &Plan) -> Result<FileDev, String> {
    let t = &plan.target;
    if let Some(d) = &t.disk {
        let now = crate::drives::list().map_err(|e| crate::tf!("drives can't be listed: {e}"))?;
        match now.iter().find(|x| x.path == d.path) {
            None => return Err(crate::tf!("{} is no longer connected", t.name)),
            Some(x) if x.size != d.size || x.model != d.model => return Err(crate::tf!("{} is not the same drive as when it was scanned", d.path)),
            Some(x) if x.is_system => return Err(crate::tf!("{} now holds the running system", x.name)),
            Some(x) if !cfg!(windows) => {
                if let Some(p) = x.partitions.iter().find(|p| p.mount.is_some()) {
                    return Err(crate::tf!("{} was mounted meanwhile: unmount it first", p.name));
                }
            }
            _ => {}
        }
    }
    if t.file {
        let len = std::fs::metadata(&t.path).map_err(|e| e.to_string())?.len() / 512 * 512;
        if len != t.size {
            return Err(crate::t!("the image file changed size").into());
        }
    }
    #[cfg(windows)]
    let locks = match &t.disk {
        Some(d) => Locks(
            crate::win::lock_volumes(&d.partitions.iter().filter_map(|p| p.mount.clone()).collect::<Vec<_>>())
                .map_err(|e| crate::tf!("the drive is in use: {e}. Close programs and windows that use it, then try again"))?,
        ),
        None => Locks(Vec::new()),
    };
    let f = open_rw_direct(&t.path, !t.file).map_err(|e| crate::tf!("{} can't be opened for writing: {e}", t.name))?;
    Ok(FileDev {
        f,
        path: t.path.clone(),
        #[cfg(windows)]
        _locks: locks,
    })
}

/// Read-write, bypassing the OS cache, each write on the medium before it
/// returns. On Linux a block device is opened exclusively (fails if it is
/// mounted or held by LVM / RAID). Image files fall back to cached I/O
/// when their filesystem has no direct I/O (tmpfs).
fn open_rw_direct(path: &str, disk: bool) -> io::Result<File> {
    let mut o = std::fs::OpenOptions::new();
    o.read(true).write(true);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
        let mut flags = libc::O_DIRECT | libc::O_DSYNC;
        if std::fs::metadata(path)?.file_type().is_block_device() {
            flags |= libc::O_EXCL;
        }
        o.custom_flags(flags);
        match o.open(path) {
            Err(e) if e.raw_os_error() == Some(libc::EINVAL) && !disk => {
                let mut o = std::fs::OpenOptions::new();
                return o.read(true).write(true).custom_flags(libc::O_DSYNC).open(path);
            }
            Err(e) if e.raw_os_error() == Some(libc::EBUSY) => {
                return Err(io::Error::other(crate::t!("the disk is busy (in use by a mount, swap, LVM or another program)")));
            }
            r => return r.map_err(crate::rawio::denied),
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_NO_BUFFERING: u32 = 0x2000_0000;
        const FILE_FLAG_WRITE_THROUGH: u32 = 0x8000_0000;
        o.share_mode(crate::rawio::SHARE_READ_WRITE);
        if disk {
            o.custom_flags(FILE_FLAG_NO_BUFFERING | FILE_FLAG_WRITE_THROUGH);
        } else {
            o.custom_flags(FILE_FLAG_WRITE_THROUGH);
        }
        return o.open(path).map_err(crate::rawio::denied);
    }
    #[allow(unreachable_code)]
    {
        let _ = disk;
        o.open(path)
    }
}

/// Repairs every listed sector, then refreshes the slow blocks.
pub fn run(dev: &dyn Dev, job: &Job) -> Result<(), String> {
    let t = &job.plan.target;
    let mut buf = AlignedBuf::new(crate::surface::CHUNK as usize, 4096);
    let mut back = AlignedBuf::new(crate::surface::CHUNK as usize, 4096);
    for (at, len) in job.plan.units() {
        if job.stopping() {
            break;
        }
        let fate = repair(dev, t, at, len as usize, &mut buf, &mut back);
        job.log.lock().unwrap().push(Entry { at, len, fate });
        job.done.fetch_add(1, Relaxed);
    }
    for &at in &job.plan.slow {
        if job.stopping() {
            break;
        }
        let len = crate::surface::CHUNK.min(t.size - at) as usize;
        let fate = refresh(dev, at, len, &mut buf, &mut back);
        job.log.lock().unwrap().push(Entry { at, len: len as u64, fate });
        job.done.fetch_add(1, Relaxed);
    }
    dev.sync().map_err(|e| crate::tf!("the drive did not confirm the writes: {e}"))
}

/// One physical sector: keep its data if it reads at all, else zero the
/// logical sectors that don't.
fn repair(dev: &dyn Dev, t: &Target, at: u64, len: usize, buf: &mut AlignedBuf, back: &mut AlignedBuf) -> Fate {
    let data = &mut buf.bytes_mut()[..len];
    if (0..RETRIES).any(|_| dev.read(at, data).is_ok()) {
        return match write_checked(dev, at, data, &mut back.bytes_mut()[..len]) {
            Ok(()) => Fate::Kept,
            Err(e) => Fate::StillBad(e),
        };
    }
    // Sector by sector: keep what reads, zero the rest.
    // Direct I/O wants aligned memory: each piece is read into its own
    // aligned buffer, then copied in.
    let l = t.logical as usize;
    let mut one = AlignedBuf::new(l, 4096);
    let mut lost = Vec::new();
    for k in 0..len / l {
        let ok = (0..RETRIES).any(|_| dev.read(at + (k * l) as u64, one.bytes_mut()).is_ok());
        let part = &mut data[k * l..(k + 1) * l];
        if ok {
            part.copy_from_slice(one.bytes());
        } else {
            part.fill(0);
            lost.push(at / t.logical + k as u64);
        }
    }
    if lost.is_empty() {
        // Each piece read on its own: rewrite the whole unit unchanged.
        return match write_checked(dev, at, data, &mut back.bytes_mut()[..len]) {
            Ok(()) => Fate::Kept,
            Err(e) => Fate::StillBad(e),
        };
    }
    let mut last = String::new();
    for _ in 0..2 {
        match write_checked(dev, at, data, &mut back.bytes_mut()[..len]) {
            Ok(()) => return Fate::Zeroed(lost),
            Err(e) => last = e,
        }
    }
    Fate::StillBad(last)
}

fn refresh(dev: &dyn Dev, at: u64, len: usize, buf: &mut AlignedBuf, back: &mut AlignedBuf) -> Fate {
    let data = &mut buf.bytes_mut()[..len];
    if let Err(e) = dev.read(at, data) {
        // Unreadable now: leave it for a scan to list sector by sector.
        return Fate::StillBad(crate::tf!("read error: {e}"));
    }
    if let Err(e) = write_checked(dev, at, data, &mut back.bytes_mut()[..len]) {
        return Fate::StillBad(e);
    }
    let t0 = Instant::now();
    match dev.read(at, &mut back.bytes_mut()[..len]) {
        Ok(()) => Fate::Refreshed(t0.elapsed()),
        Err(e) => Fate::StillBad(crate::tf!("read error: {e}")),
    }
}

/// Writes `data` at `at` and reads it back.
fn write_checked(dev: &dyn Dev, at: u64, data: &[u8], back: &mut [u8]) -> Result<(), String> {
    dev.write(at, data).map_err(|e| crate::tf!("write error: {e}"))?;
    dev.read(at, back).map_err(|e| crate::tf!("still unreadable after writing: {e}"))?;
    if back != data {
        return Err(crate::t!("reads back different data").into());
    }
    Ok(())
}

/// Human summary line used by the UI and report.
pub fn describe(s: &Summary, logical: u64) -> String {
    let mut parts = Vec::new();
    if s.kept > 0 {
        parts.push(crate::tf!("{} sector(s) read again and kept their data", s.kept));
    }
    if s.zeroed > 0 {
        parts.push(crate::tf!("{} sector(s) replaced with zeros ({})", s.zeroed, human(s.zeroed * logical)));
    }
    if s.refreshed > 0 {
        parts.push(crate::tf!("{} slow block(s) refreshed", s.refreshed));
    }
    if s.still_bad > 0 {
        parts.push(crate::tf!("{} could not be fixed", s.still_bad));
    }
    parts.join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// A simulated drive: logical sectors in `bad` fail to read until the
    /// physical sector holding them is written; sectors in `dead` never
    /// accept a write.
    struct Sim {
        data: Mutex<Vec<u8>>,
        bad: Mutex<BTreeSet<u64>>,
        flaky: Mutex<BTreeSet<u64>>,
        dead: BTreeSet<u64>,
        logical: u64,
        physical: u64,
        writes: Mutex<Vec<(u64, usize)>>,
    }

    impl Sim {
        fn new(size: usize, logical: u64, physical: u64) -> Sim {
            let data = (0..size).map(|i| (i % 251) as u8).collect();
            Sim { data: Mutex::new(data), bad: Default::default(), flaky: Default::default(), dead: Default::default(), logical, physical, writes: Default::default() }
        }
        fn lbas(&self, off: u64, len: usize) -> std::ops::Range<u64> {
            off / self.logical..(off + len as u64).div_ceil(self.logical)
        }
    }

    impl Dev for Sim {
        fn read(&self, off: u64, buf: &mut [u8]) -> io::Result<()> {
            let bad = self.bad.lock().unwrap();
            let mut flaky = self.flaky.lock().unwrap();
            for lba in self.lbas(off, buf.len()) {
                // A flaky sector fails once, then reads.
                if flaky.remove(&lba) || bad.contains(&lba) || self.dead.contains(&lba) {
                    return Err(io::Error::other("medium error"));
                }
            }
            buf.copy_from_slice(&self.data.lock().unwrap()[off as usize..off as usize + buf.len()]);
            Ok(())
        }
        fn write(&self, off: u64, buf: &[u8]) -> io::Result<()> {
            assert!(off.is_multiple_of(self.physical) && (buf.len() as u64).is_multiple_of(self.physical), "partial physical sector write");
            if self.lbas(off, buf.len()).any(|l| self.dead.contains(&l)) {
                return Err(io::Error::other("write fault"));
            }
            self.writes.lock().unwrap().push((off, buf.len()));
            self.data.lock().unwrap()[off as usize..off as usize + buf.len()].copy_from_slice(buf);
            let mut bad = self.bad.lock().unwrap();
            for l in self.lbas(off, buf.len()) {
                bad.remove(&l); // remapped
            }
            Ok(())
        }
        fn sync(&self) -> io::Result<()> {
            Ok(())
        }
    }

    fn job(sim: &Sim, size: u64, bad: Vec<u64>, slow: Vec<u64>) -> Job {
        let t = Target::image("sim.img", size, sim.logical, sim.physical);
        let p = plan_for(t, bad, slow, None);
        assert!(p.ok(), "{:?}", p.problems);
        Job::new(p)
    }

    #[test]
    fn zeroes_only_the_unreadable_logical_sectors_of_a_4k_sector() {
        let size = 64 * 4096;
        let sim = Sim::new(size, 512, 4096);
        // LBA 81 is inside physical sector 10 (LBAs 80..88).
        sim.bad.lock().unwrap().insert(81);
        let before = sim.data.lock().unwrap().clone();
        let j = job(&sim, size as u64, vec![81], vec![]);
        run(&sim, &j).unwrap();
        let s = j.summary();
        assert_eq!((s.kept, s.zeroed, s.still_bad), (0, 1, 0));
        assert_eq!(s.zeroed_lbas, vec![81]);
        let after = sim.data.lock().unwrap().clone();
        // Only 512 bytes changed, to zeros; the other 7 sectors kept data.
        for (i, (a, b)) in before.iter().zip(&after).enumerate() {
            if (81 * 512..82 * 512).contains(&i) {
                assert_eq!(*b, 0);
            } else {
                assert_eq!(a, b, "byte {i} changed");
            }
        }
        assert_eq!(*sim.writes.lock().unwrap(), vec![(40960, 4096)]);
        assert!(sim.bad.lock().unwrap().is_empty());
    }

    #[test]
    fn a_sector_that_reads_on_retry_keeps_its_data() {
        let size = 16 * 512;
        let sim = Sim::new(size, 512, 512);
        sim.flaky.lock().unwrap().insert(3);
        let before = sim.data.lock().unwrap().clone();
        let j = job(&sim, size as u64, vec![3], vec![]);
        run(&sim, &j).unwrap();
        assert_eq!(j.summary().kept, 1);
        assert_eq!(*sim.data.lock().unwrap(), before);
    }

    #[test]
    fn a_sector_that_wont_take_a_write_is_reported() {
        let size = 16 * 512;
        let mut sim = Sim::new(size, 512, 512);
        sim.dead.insert(5);
        let j = job(&sim, size as u64, vec![5, 5, 6], vec![]);
        sim.bad.lock().unwrap().insert(6);
        run(&sim, &j).unwrap();
        let s = j.summary();
        assert_eq!((s.zeroed, s.still_bad), (1, 1));
        assert_eq!(s.still_bad_at, vec![5 * 512]);
        assert_eq!(j.done.load(Relaxed), 2);
    }

    #[test]
    fn refresh_rewrites_slow_blocks_unchanged() {
        let size = 3 * crate::surface::CHUNK as usize;
        let sim = Sim::new(size, 512, 4096);
        let before = sim.data.lock().unwrap().clone();
        let j = job(&sim, size as u64, vec![], vec![crate::surface::CHUNK]);
        run(&sim, &j).unwrap();
        assert_eq!(j.summary().refreshed, 1);
        assert_eq!(*sim.data.lock().unwrap(), before);
        assert_eq!(*sim.writes.lock().unwrap(), vec![(crate::surface::CHUNK, crate::surface::CHUNK as usize)]);
    }

    #[test]
    fn plan_refuses_nothing_and_out_of_range() {
        let t = Target::image("x.img", 4096, 512, 512);
        assert!(!plan_for(t.clone(), vec![], vec![], None).ok());
        assert!(!plan_for(t, vec![8], vec![], None).ok());
    }

    #[test]
    fn units_round_to_physical_sectors() {
        let t = Target::image("x.img", 1 << 20, 512, 4096);
        let p = plan_for(t, vec![9, 8, 15, 16], vec![], None);
        assert_eq!(p.units(), vec![(4096, 4096), (8192, 4096)]);
    }

    /// The real file path: an image file, with nothing unreadable, comes
    /// back byte for byte the same after a refresh.
    #[test]
    fn refresh_on_an_image_file_changes_nothing() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/diskscope-remap-{}", std::process::id()));
        let data: Vec<u8> = (0..2 * crate::surface::CHUNK as usize).map(|i| (i * 7 % 256) as u8).collect();
        std::fs::write(&p, &data).unwrap();
        let path = p.to_string_lossy().into_owned();
        let plan = plan_for(Target::image(&path, data.len() as u64, 512, 512), vec![], vec![0, crate::surface::CHUNK], None);
        let job = start(plan);
        while !job.is_finished() {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(*job.error.lock().unwrap(), None);
        assert_eq!(job.summary().refreshed, 2);
        assert_eq!(std::fs::read(&p).unwrap(), data);
        std::fs::remove_file(p).unwrap();
    }
}
