//! Disk imaging for recovery: copies a whole disk (or partition) to an
//! image file, getting the readable data first and leaving bad areas for
//! later, in the style of GNU ddrescue.
//!
//! 1. **Copy**: 1 MiB blocks front to back. After a read error the copy
//!    jumps ahead (further after each error in a row) to get away from
//!    the damaged area quickly; skipped areas are copied in a second pass.
//! 2. **Scrape**: failed blocks are re-read one sector at a time, so only
//!    the sectors that really fail are lost.
//! 3. **Retry**: unreadable sectors are tried again a few times.
//!
//! Progress is kept in a map file next to the image, in GNU ddrescue's
//! format, so a stopped job resumes where it left off (and ddrescue can
//! continue it). The source is only ever read. Unreadable areas stay zero
//! in the image.

use crate::drives::{Disk, Partition};
use crate::rawio::{AlignedBuf, Volume};
use crate::units::human;
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const BLOCK: u64 = 1 << 20;
/// Longest jump after consecutive read errors in the first pass.
const MAX_SKIP: u64 = 64 * BLOCK;
const SAVE_EVERY: Duration = Duration::from_secs(10);

// ------------------------------------------------------------------ map

/// State of an area, as in a ddrescue map file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum St {
    Finished,
    NonTried,
    NonTrimmed,
    NonScraped,
    Bad,
}

impl St {
    pub fn ch(self) -> char {
        match self {
            St::NonTried => '?',
            St::NonTrimmed => '*',
            St::NonScraped => '/',
            St::Bad => '-',
            St::Finished => '+',
        }
    }
    fn from_ch(c: char) -> Option<St> {
        Some(match c {
            '?' => St::NonTried,
            '*' => St::NonTrimmed,
            '/' => St::NonScraped,
            '-' => St::Bad,
            '+' => St::Finished,
            _ => return None,
        })
    }
    pub fn label(self) -> &'static str {
        match self {
            St::NonTried => crate::t!("not read yet"),
            St::NonTrimmed | St::NonScraped => crate::t!("failed, to retry per sector"),
            St::Bad => "unreadable",
            St::Finished => "copied",
        }
    }
}

/// Covers `[0, size)` with non-overlapping, merged areas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RangeMap {
    pub size: u64,
    areas: BTreeMap<u64, (u64, St)>,
}

impl RangeMap {
    pub fn new(size: u64) -> RangeMap {
        let mut areas = BTreeMap::new();
        if size > 0 {
            areas.insert(0, (size, St::NonTried));
        }
        RangeMap { size, areas }
    }

    fn split(&mut self, at: u64) {
        if at == 0 || at >= self.size {
            return;
        }
        let Some((&start, &(len, st))) = self.areas.range(..=at).next_back() else { return };
        if start < at && at < start + len {
            self.areas.insert(start, (at - start, st));
            self.areas.insert(at, (start + len - at, st));
        }
    }

    /// Marks `[pos, pos + len)` as `st`.
    pub fn set(&mut self, pos: u64, len: u64, st: St) {
        let end = (pos + len).min(self.size);
        if pos >= end {
            return;
        }
        self.split(pos);
        self.split(end);
        let keys: Vec<u64> = self.areas.range(pos..end).map(|(&k, _)| k).collect();
        for k in keys {
            self.areas.remove(&k);
        }
        self.areas.insert(pos, (end - pos, st));
        // Merge with the neighbours when they have the same state.
        if let Some((&nk, &(nl, ns))) = self.areas.range(end..).next()
            && ns == st
            && nk == end
        {
            self.areas.remove(&nk);
            self.areas.get_mut(&pos).unwrap().0 += nl;
        }
        if let Some((&pk, &(pl, ps))) = self.areas.range(..pos).next_back()
            && ps == st
            && pk + pl == pos
        {
            let (l, _) = self.areas.remove(&pos).unwrap();
            self.areas.get_mut(&pk).unwrap().0 += l;
        }
    }

    pub fn areas(&self) -> impl Iterator<Item = (u64, u64, St)> + '_ {
        self.areas.iter().map(|(&p, &(l, s))| (p, l, s))
    }

    pub fn bytes(&self, st: St) -> u64 {
        self.areas().filter(|a| a.2 == st).map(|a| a.1).sum()
    }

    pub fn count(&self, st: St) -> usize {
        self.areas().filter(|a| a.2 == st).count()
    }

    /// First area in state `st` that ends after `from`, clipped to start
    /// at `from`.
    pub fn next(&self, from: u64, st: St) -> Option<(u64, u64)> {
        if let Some((&p, &(l, s))) = self.areas.range(..=from).next_back()
            && s == st
            && p + l > from
        {
            return Some((from, p + l - from));
        }
        self.areas.range(from..).find(|(_, a)| a.1 == st).map(|(&p, &(l, _))| (p, l))
    }

    /// The worst state in `[a, b)`, for drawing a scaled-down map.
    pub fn worst(&self, a: u64, b: u64) -> St {
        let mut w = St::Finished;
        let start = self.areas.range(..=a).next_back().map_or(a, |(&k, _)| k);
        for (&p, &(l, s)) in self.areas.range(start..b) {
            if p + l > a {
                w = w.max(s);
            }
        }
        w
    }

    /// GNU ddrescue map file text.
    pub fn to_text(&self, pos: u64, status: char, pass: u8) -> String {
        let mut s = crate::tf!("# Mapfile. Created by diskscope {}\n# current_pos  current_status  current_pass\n0x{pos:08X}     {status}               {pass}\n#      pos        size  status\n",
            env!("CARGO_PKG_VERSION")
        );
        for (p, l, st) in self.areas() {
            s.push_str(&format!("0x{p:08X}  0x{l:08X}  {}\n", st.ch()));
        }
        s
    }

    /// Reads a ddrescue map file. Areas beyond the file's last entry stay
    /// not-tried.
    pub fn parse(text: &str, size: u64) -> Result<RangeMap, String> {
        let num = |s: &str| -> Result<u64, String> {
            let s = s.trim();
            let r = if let Some(h) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
                u64::from_str_radix(h, 16)
            } else {
                s.parse()
            };
            r.map_err(|_| crate::tf!("bad number {s:?} in map file"))
        };
        let mut m = RangeMap::new(size);
        let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#'));
        lines.next().ok_or(crate::t!("empty map file"))?; // current_pos line
        for l in lines {
            let f: Vec<&str> = l.split_whitespace().collect();
            if f.len() < 3 {
                return Err(crate::tf!("bad map line {l:?}"));
            }
            let st = f[2].chars().next().and_then(St::from_ch).ok_or_else(|| crate::tf!("bad state in {l:?}"))?;
            let (p, len) = (num(f[0])?, num(f[1])?);
            if p.checked_add(len).is_none_or(|e| e > size) {
                return Err(crate::t!("map file is for a larger source").into());
            }
            m.set(p, len, st);
        }
        Ok(m)
    }
}

// ------------------------------------------------------------------ plan

/// What to image.
#[derive(Debug, Clone)]
pub struct Source {
    pub path: String,
    pub label: String,
    pub size: u64,
    pub sector: u32,
    /// Disk the source lives on (for the "not onto itself" check).
    pub disk: Option<String>,
    pub mounted: Vec<String>,
}

impl Source {
    pub fn disk(d: &Disk) -> Source {
        Source {
            path: d.path.clone(),
            label: format!("{} {} ({})", d.name, d.model, human(d.size)),
            size: d.size,
            sector: d.logical_sector.max(512),
            disk: Some(d.name.clone()),
            mounted: d.partitions.iter().filter_map(|p| p.mount.clone()).collect(),
        }
    }

    pub fn partition(d: &Disk, p: &Partition) -> Source {
        // Windows: a partition with a drive letter opens as \\.\X:
        let path = match p.mount.as_deref().map(str::as_bytes) {
            Some([l, b':', b'\\']) if cfg!(windows) => format!(r"\\.\{}:", *l as char),
            _ => p.path.clone(),
        };
        Source {
            path,
            label: crate::tf!("{} on {} ({})", p.name, d.name, human(p.size)),
            size: p.size,
            sector: d.logical_sector.max(512),
            disk: Some(d.name.clone()),
            mounted: p.mount.iter().cloned().collect(),
        }
    }

    /// Windows partitions have no device path of their own; only whole
    /// disks (and volumes with a letter) can be opened.
    pub fn openable(&self) -> bool {
        !self.path.contains(" #")
    }
}

/// The dry run: what will happen and what blocks it.
#[derive(Debug, Clone)]
pub struct Plan {
    pub source: Source,
    pub dest: PathBuf,
    pub map: PathBuf,
    /// Bytes already copied by an earlier run (resume).
    pub resume: Option<u64>,
    pub retries: u8,
    pub problems: Vec<String>,
    pub warnings: Vec<String>,
}

impl Plan {
    pub fn ok(&self) -> bool {
        self.problems.is_empty()
    }

    pub fn describe(&self) -> String {
        let mut s = crate::tf!("Copy {}\n  from {}\n  to   {}\n", self.source.label, self.source.path, self.dest.display());
        s.push_str(&crate::tf!("Progress map: {}\n", self.map.display()));
        match self.resume {
            Some(done) => s.push_str(&crate::tf!("Resumes an earlier run: {} already copied.\n", human(done))),
            None => s.push_str(&crate::tf!("Needs up to {} of free space.\n", human(self.source.size))),
        }
        s.push_str(crate::t!("The source is only read. Unreadable sectors stay zero in the image."));
        for w in &self.warnings {
            s.push_str(&format!("\n! {w}"));
        }
        for p in &self.problems {
            s.push_str(&format!("\n✗ {p}"));
        }
        s
    }
}

pub fn map_path(dest: &Path) -> PathBuf {
    let mut s = dest.as_os_str().to_owned();
    s.push(".map");
    PathBuf::from(s)
}

/// The disk and mount point holding `path` (longest matching mount).
pub fn disk_of_path<'a>(path: &Path, disks: &'a [Disk]) -> Option<(&'a Disk, String)> {
    let full = crate::scan::clean_path(std::fs::canonicalize(path).ok()?);
    let full = full.to_string_lossy().to_string();
    let norm = |s: &str| if cfg!(windows) { s.to_lowercase().replace('/', "\\") } else { s.to_string() };
    let full_n = norm(&full);
    let mut best: Option<(&Disk, String)> = None;
    for d in disks {
        for p in &d.partitions {
            let Some(m) = &p.mount else { continue };
            let mn = norm(m);
            let sep = if cfg!(windows) { '\\' } else { '/' };
            let inside = full_n == mn || full_n.starts_with(&format!("{}{sep}", mn.trim_end_matches(sep))) || mn == "/";
            if inside && best.as_ref().is_none_or(|b| m.len() > b.1.len()) {
                best = Some((d, m.clone()));
            }
        }
    }
    best
}

/// Builds the dry run for imaging `source` to `dest`.
pub fn plan(source: &Source, dest: &Path, retries: u8, disks: &[Disk]) -> Plan {
    let map = map_path(dest);
    let mut p = Plan { source: source.clone(), dest: dest.to_path_buf(), map: map.clone(), resume: None, retries, problems: vec![], warnings: vec![] };
    if !source.openable() {
        p.problems.push(crate::t!("this partition cannot be opened on its own here; image the whole disk instead").into());
    }
    if dest.as_os_str().is_empty() {
        p.problems.push(crate::t!("choose where to save the image").into());
        return p;
    }
    let parent = dest.parent().filter(|x| !x.as_os_str().is_empty()).unwrap_or(Path::new("."));
    if !parent.is_dir() {
        p.problems.push(crate::tf!("folder {} does not exist", parent.display()));
        return p;
    }
    if dest.is_dir() {
        p.problems.push(crate::t!("the destination is a folder; add a file name (e.g. disk.img)").into());
        return p;
    }
    if Path::new(&source.path) == dest {
        p.problems.push(crate::t!("source and destination are the same").into());
    }
    let dest_disk = disk_of_path(parent, disks);
    if let (Some((dd, _)), Some(sd)) = (&dest_disk, &source.disk)
        && &dd.name == sd
    {
        p.problems.push(crate::tf!("the image would be written to {sd}, the disk being rescued. Save it on a different drive: writing to a failing disk can destroy what you are trying to save."
        ));
    }
    if dest.exists() {
        match std::fs::read_to_string(&map).map_err(|e| e.to_string()).and_then(|t| RangeMap::parse(&t, source.size)) {
            Ok(m) => p.resume = Some(m.bytes(St::Finished)),
            Err(_) => p.problems.push(crate::tf!("{} already exists (and has no progress map to resume from)", dest.display())),
        }
    }
    let need = source.size - p.resume.unwrap_or(0);
    if let Ok((_, free)) = crate::drives::fs_space(parent)
        && free < need
    {
        p.problems.push(crate::tf!("not enough free space: needs up to {}, {} free", human(need), human(free)));
    }
    if let Some((dd, m)) = &dest_disk
        && let Some(fs) = dd.partitions.iter().find(|x| x.mount.as_ref() == Some(m)).and_then(|x| x.fs.clone())
        && matches!(fs.to_lowercase().as_str(), "vfat" | "fat32" | "fat" | "msdos")
        && source.size > u32::MAX as u64
    {
        p.problems.push(crate::t!("the destination is FAT32, which cannot hold files over 4 GiB; use an NTFS, exFAT or ext4 drive").into());
    }
    if !source.mounted.is_empty() {
        p.warnings.push(crate::tf!("{} is in use ({}). Files changing while copying can make the image inconsistent; unmount it first if you can.",
            source.label,
            source.mounted.join(", ")
        ));
    }
    if crate::is_elevated() == Some(false) {
        p.warnings.push(crate::tf!("Reading a disk needs admin rights ({}).", crate::elevate_hint()));
    }
    p
}

// ------------------------------------------------------------------ job

pub const PHASES: [&str; 5] = ["Starting", "Copying", "Copying skipped areas", "Scraping failed blocks", "Retrying bad sectors"];

/// A running (or finished) imaging job. Poll it from the UI thread.
pub struct Job {
    pub plan: Plan,
    pub map: Mutex<RangeMap>,
    pub phase: AtomicU8,
    pub pos: AtomicU64,
    pub read_errors: AtomicU64,
    pub cancel: AtomicBool,
    pub finished: AtomicBool,
    pub error: Mutex<Option<String>>,
    started: Instant,
    ended: Mutex<Option<Instant>>,
    start_bytes: u64,
}

impl Job {
    pub fn phase(&self) -> &'static str {
        PHASES[(self.phase.load(Relaxed) as usize).min(PHASES.len() - 1)]
    }
    pub fn rescued(&self) -> u64 {
        self.map.lock().unwrap().bytes(St::Finished)
    }
    pub fn bad(&self) -> u64 {
        let m = self.map.lock().unwrap();
        m.bytes(St::Bad) + m.bytes(St::NonTrimmed) + m.bytes(St::NonScraped)
    }
    pub fn fraction(&self) -> f64 {
        let m = self.map.lock().unwrap();
        if m.size == 0 { 1.0 } else { 1.0 - m.bytes(St::NonTried) as f64 / m.size as f64 }
    }
    pub fn elapsed(&self) -> Duration {
        self.ended.lock().unwrap().unwrap_or_else(Instant::now).duration_since(self.started)
    }
    pub fn speed(&self) -> f64 {
        self.rescued().saturating_sub(self.start_bytes) as f64 / self.elapsed().as_secs_f64().max(0.001)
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
    /// One-line result.
    pub fn summary(&self) -> String {
        let m = self.map.lock().unwrap();
        let bad = m.bytes(St::Bad);
        let left = m.bytes(St::NonTried) + m.bytes(St::NonTrimmed) + m.bytes(St::NonScraped);
        let mut s = crate::tf!("{} copied", human(m.bytes(St::Finished)));
        if bad > 0 {
            s.push_str(&crate::tf!(", {} unreadable in {} area(s)", human(bad), m.count(St::Bad)));
        }
        if left > 0 {
            s.push_str(&crate::tf!(", {} not finished", human(left)));
        }
        s
    }
    fn save(&self, status: char) {
        let text = self.map.lock().unwrap().to_text(self.pos.load(Relaxed), status, self.phase.load(Relaxed).max(1));
        let tmp = map_path(&self.plan.map.with_extension("tmp"));
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, &self.plan.map);
        }
    }
}

/// Starts imaging on a background thread. Check `plan.ok()` first.
pub fn start(plan: Plan) -> Arc<Job> {
    let map = std::fs::read_to_string(&plan.map)
        .ok()
        .and_then(|t| RangeMap::parse(&t, plan.source.size).ok())
        .unwrap_or_else(|| RangeMap::new(plan.source.size));
    let start_bytes = map.bytes(St::Finished);
    let job = Arc::new(Job {
        plan,
        map: Mutex::new(map),
        phase: AtomicU8::new(0),
        pos: AtomicU64::new(0),
        read_errors: AtomicU64::new(0),
        cancel: AtomicBool::new(false),
        finished: AtomicBool::new(false),
        error: Mutex::new(None),
        started: Instant::now(),
        ended: Mutex::new(None),
        start_bytes,
    });
    let j = job.clone();
    std::thread::spawn(move || {
        let r = open_source(&j.plan.source.path).and_then(|(src, align)| {
            let out = OpenOptions::new().write(true).create(true).truncate(false).open(&j.plan.dest)?;
            if out.metadata()?.len() < j.plan.source.size {
                out.set_len(j.plan.source.size)?; // sparse: bad areas stay holes
            }
            run(&src, &out, &j, align)
        });
        if let Err(e) = r {
            *j.error.lock().unwrap() = Some(crate::rawio::denied(e).to_string());
        }
        j.save(if j.cancelled() { '?' } else { '+' });
        *j.ended.lock().unwrap() = Some(Instant::now());
        j.finished.store(true, Relaxed);
    });
    job
}

/// Unbuffered when the system allows it (needs aligned buffers).
fn open_source(path: &str) -> io::Result<(File, bool)> {
    match crate::rawio::open_direct(path) {
        Ok(f) => Ok((f, true)),
        Err(_) => crate::rawio::open_read(path).map(|f| (f, false)),
    }
}

/// The copy itself, on any readable source (tests use a faulty one).
pub fn run(src: &(impl Volume + ?Sized), out: &File, job: &Job, _aligned: bool) -> io::Result<()> {
    let size = job.plan.source.size;
    let sector = job.plan.source.sector as u64;
    let mut buf = AlignedBuf::new(BLOCK as usize, 4096);
    let mut last_save = Instant::now();
    let mut save = |job: &Job, status: char| {
        if last_save.elapsed() >= SAVE_EVERY {
            job.save(status);
            last_save = Instant::now();
        }
    };

    // Passes 1 and 2: copy not-tried areas in blocks.
    for pass in [1u8, 2] {
        job.phase.store(pass, Relaxed);
        let mut skip = BLOCK;
        let mut pos = 0;
        while let Some((at, len)) = next_area(job, pos, St::NonTried) {
            if job.cancelled() {
                return Ok(());
            }
            // Blocks aligned to BLOCK so passes line up.
            let n = len.min(BLOCK - at % BLOCK).min(size - at);
            job.pos.store(at, Relaxed);
            let b = &mut buf.bytes_mut()[..n as usize];
            match src.read_at(at, b) {
                Ok(()) => {
                    crate::rawio::write_all_at(out, b, at)?;
                    job.map.lock().unwrap().set(at, n, St::Finished);
                    skip = BLOCK;
                    pos = at + n;
                }
                Err(_) => {
                    job.read_errors.fetch_add(1, Relaxed);
                    job.map.lock().unwrap().set(at, n, St::NonTrimmed);
                    pos = at + n;
                    if pass == 1 {
                        // Jump ahead, further after each error in a row.
                        pos = (pos + skip).min(size);
                        skip = (skip * 2).min(MAX_SKIP);
                    }
                }
            }
            save(job, '?');
        }
    }

    // Pass 3: scrape failed blocks one sector at a time.
    job.phase.store(3, Relaxed);
    let mut pos = 0;
    while let Some((at, len)) = next_area(job, pos, St::NonTrimmed) {
        for k in 0..len.div_ceil(sector) {
            if job.cancelled() {
                return Ok(());
            }
            let o = at + k * sector;
            let n = sector.min(at + len - o);
            job.pos.store(o, Relaxed);
            read_one(src, out, job, &mut buf, o, n)?;
        }
        pos = at + len;
        save(job, '/');
    }

    // Pass 4: retry unreadable sectors.
    job.phase.store(4, Relaxed);
    for _ in 0..job.plan.retries {
        let mut pos = 0;
        while let Some((at, len)) = next_area(job, pos, St::Bad) {
            for k in 0..len.div_ceil(sector) {
                if job.cancelled() {
                    return Ok(());
                }
                let o = at + k * sector;
                read_one(src, out, job, &mut buf, o, sector.min(at + len - o))?;
            }
            pos = at + len;
            save(job, '-');
        }
    }
    Ok(())
}

/// Separate function so the map lock is released before the loop body.
fn next_area(job: &Job, pos: u64, st: St) -> Option<(u64, u64)> {
    job.map.lock().unwrap().next(pos, st)
}

fn read_one(src: &(impl Volume + ?Sized), out: &File, job: &Job, buf: &mut AlignedBuf, o: u64, n: u64) -> io::Result<()> {
    let b = &mut buf.bytes_mut()[..n as usize];
    match src.read_at(o, b) {
        Ok(()) => {
            crate::rawio::write_all_at(out, b, o)?;
            job.map.lock().unwrap().set(o, n, St::Finished);
        }
        Err(_) => {
            job.read_errors.fetch_add(1, Relaxed);
            job.map.lock().unwrap().set(o, n, St::Bad);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_map_merges_and_splits() {
        let mut m = RangeMap::new(100);
        m.set(10, 10, St::Finished);
        m.set(20, 10, St::Finished);
        assert_eq!(m.areas().collect::<Vec<_>>(), vec![(0, 10, St::NonTried), (10, 20, St::Finished), (30, 70, St::NonTried)]);
        m.set(15, 2, St::Bad);
        assert_eq!(m.count(St::Bad), 1);
        assert_eq!(m.bytes(St::Finished), 18);
        m.set(15, 2, St::Finished);
        assert_eq!(m.count(St::Finished), 1);
        assert_eq!(m.next(0, St::NonTried), Some((0, 10)));
        assert_eq!(m.next(12, St::NonTried), Some((30, 70)));
        assert_eq!(m.next(40, St::NonTried), Some((40, 60)));
        assert_eq!(m.worst(0, 100), St::NonTried);
        assert_eq!(m.worst(10, 30), St::Finished);
        m.set(0, 100, St::Finished);
        assert_eq!(m.areas().count(), 1);
        assert_eq!(m.bytes(St::Finished), 100);
    }

    #[test]
    fn map_file_round_trip() {
        let mut m = RangeMap::new(1 << 30);
        m.set(0, 4 << 20, St::Finished);
        m.set(4 << 20, 512, St::Bad);
        m.set((4 << 20) + 512, 1 << 20, St::NonTrimmed);
        let text = m.to_text(4 << 20, '/', 3);
        assert!(text.contains("0x00400000  0x00000200  -"));
        assert_eq!(RangeMap::parse(&text, 1 << 30).unwrap(), m);
        assert!(RangeMap::parse(&text, 1 << 20).is_err(), "map for a larger source");
        // ddrescue writes decimal-free hex; plain decimal is accepted too.
        let m2 = RangeMap::parse("0 + 1\n0 1024 +\n1024 512 -\n", 4096).unwrap();
        assert_eq!(m2.bytes(St::Bad), 512);
        assert_eq!(m2.bytes(St::NonTried), 4096 - 1536);
    }

    /// A source with unreadable sectors.
    struct Faulty {
        data: Vec<u8>,
        bad: Vec<u64>,
        /// Sectors that fail only on the first read.
        flaky: Mutex<Vec<u64>>,
    }

    impl Volume for Faulty {
        fn read_at(&self, off: u64, buf: &mut [u8]) -> io::Result<()> {
            let first = off / 512;
            let last = (off + buf.len() as u64 - 1) / 512;
            if self.bad.iter().any(|s| (first..=last).contains(s)) {
                return Err(io::Error::other("medium error"));
            }
            let mut flaky = self.flaky.lock().unwrap();
            if let Some(i) = flaky.iter().position(|s| (first..=last).contains(s)) {
                if buf.len() == 512 {
                    flaky.remove(i); // succeeds on a single-sector re-read
                }
                return Err(io::Error::other("medium error"));
            }
            self.data.as_slice().read_at(off, buf)
        }
    }

    #[test]
    fn copies_around_bad_sectors_and_resumes() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/imgtest");
        std::fs::create_dir_all(&dir).unwrap();
        let dest = dir.join(format!("disk-{}.img", std::process::id()));
        let _ = std::fs::remove_file(&dest);
        let _ = std::fs::remove_file(map_path(&dest));

        let size = 20 * BLOCK;
        let data: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
        let bad = vec![5 * 2048 + 7, 5 * 2048 + 8, 12 * 2048];
        let src = Faulty { data: data.clone(), bad: bad.clone(), flaky: Mutex::new(vec![15 * 2048 + 100]) };
        let source = Source { path: "faulty".into(), label: "test".into(), size, sector: 512, disk: None, mounted: vec![] };
        let p = Plan { source, dest: dest.clone(), map: map_path(&dest), resume: None, retries: 1, problems: vec![], warnings: vec![] };
        let job = Job {
            plan: p,
            map: Mutex::new(RangeMap::new(size)),
            phase: AtomicU8::new(0),
            pos: AtomicU64::new(0),
            read_errors: AtomicU64::new(0),
            cancel: AtomicBool::new(false),
            finished: AtomicBool::new(false),
            error: Mutex::new(None),
            started: Instant::now(),
            ended: Mutex::new(None),
            start_bytes: 0,
        };
        let out = OpenOptions::new().write(true).create(true).truncate(true).open(&dest).unwrap();
        out.set_len(size).unwrap();
        run(&src, &out, &job, false).unwrap();
        job.save('+');

        let m = job.map.lock().unwrap().clone();
        assert_eq!(m.bytes(St::Bad), 3 * 512, "only the bad sectors are lost");
        assert_eq!(m.bytes(St::Finished), size - 3 * 512);
        let img = std::fs::read(&dest).unwrap();
        for (i, (&a, &b)) in img.iter().zip(&data).enumerate() {
            let sec = i as u64 / 512;
            if bad.contains(&sec) {
                assert_eq!(a, 0, "bad sector {sec} stays zero");
            } else {
                assert_eq!(a, b, "byte {i}");
            }
        }
        // Map file reloads to the same state.
        let text = std::fs::read_to_string(map_path(&dest)).unwrap();
        assert_eq!(RangeMap::parse(&text, size).unwrap(), m);

        // A second plan for the same destination resumes.
        let plan2 = plan(&job.plan.source, &dest, 0, &[]);
        assert_eq!(plan2.resume, Some(size - 3 * 512), "{:?}", plan2.problems);
        std::fs::remove_file(&dest).unwrap();
        std::fs::remove_file(map_path(&dest)).unwrap();
    }
}
