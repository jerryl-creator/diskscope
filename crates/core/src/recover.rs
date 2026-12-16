//! File recovery from NTFS volumes, read-only (FAT and exFAT in `fat`,
//! ext2/3/4 in `ext`).
//!
//! Deleting a file on NTFS only marks its MFT record as free and its
//! clusters as unused; the record keeps the name, folder, size and the
//! list of clusters (data runs) until something reuses it. This module:
//!
//! * lists every file the MFT still describes, deleted or not (copying
//!   existing files off a volume that no longer mounts is useful too);
//! * rates each deleted file by checking its clusters against the volume
//!   bitmap: clusters now in use by something else are overwritten;
//! * copies chosen files to a folder on a *different* drive, filling
//!   unreadable or overwritten parts with zeros and reporting them.
//!
//! The source volume is never written. On SSDs with TRIM, freed clusters
//! read back as zeros soon after deletion; the UI warns about that.

use crate::drives::Disk;
use crate::fsprobe::{self, Fs};
use crate::ntfs::{self, REF_MASK, ROOT, attributes, filetime, fixup, resident_value, u16_at, u64_at};
use crate::rawio::{Slice, Volume};
use crate::units::human;
use std::io;
use std::path::{Path, PathBuf};

pub mod carve;
mod ext;
mod fat;

/// Seconds since 1970 for a calendar date and time (UTC; Howard Hinnant's
/// days-from-civil).
pub(crate) fn unix_time(y: i64, m: i64, d: i64, h: i64, mi: i64, s: i64) -> i64 {
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    (era * 146_097 + doe - 719_468) * 86_400 + h * 3600 + mi * 60 + s
}

/// Calendar date and time (UTC) of `t` seconds since 1970.
pub(crate) fn civil(t: i64) -> (i64, i64, i64, i64, i64, i64) {
    let (days, secs) = (t.div_euclid(86_400), t.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d, secs / 3600, secs / 60 % 60, secs % 60)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Condition {
    /// All data is still where the record says.
    Good,
    /// Some clusters were reused; the percentage is overwritten.
    Partial(u8),
    Overwritten,
    Empty,
    /// The cluster list is incomplete (heavily fragmented file).
    Incomplete,
    Unsupported(&'static str),
}

impl Condition {
    pub fn label(self) -> String {
        match self {
            Condition::Good => crate::t!("Good").into(),
            Condition::Partial(p) => crate::tf!("Partly overwritten ({p}%)"),
            Condition::Overwritten => crate::t!("Overwritten").into(),
            Condition::Empty => crate::t!("Empty").into(),
            Condition::Incomplete => crate::t!("Incomplete").into(),
            Condition::Unsupported(w) => crate::tf!("Not supported ({w})"),
        }
    }
    pub fn recoverable(self) -> bool {
        matches!(self, Condition::Good | Condition::Partial(_) | Condition::Empty)
    }
    /// 0 best … 4 worst, for sorting.
    pub fn rank(self) -> u8 {
        match self {
            Condition::Good => 0,
            Condition::Empty => 1,
            Condition::Partial(_) => 2,
            Condition::Incomplete | Condition::Unsupported(_) => 3,
            Condition::Overwritten => 4,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Run {
    /// None = sparse (reads as zeros).
    lcn: Option<u64>,
    clusters: u64,
}

#[derive(Debug, Clone)]
enum Data {
    Resident(Vec<u8>),
    Runs(Vec<Run>),
    Missing,
}

#[derive(Debug, Clone)]
pub struct Item {
    pub record: u64,
    pub name: String,
    /// Folder path from the volume root, `/`-separated.
    pub folder: std::sync::Arc<str>,
    pub size: u64,
    pub modified: u32,
    pub deleted: bool,
    pub condition: Condition,
    data: Data,
}

impl Item {
    pub fn path(&self) -> String {
        let sep = std::path::MAIN_SEPARATOR.to_string();
        if self.folder.is_empty() { self.name.clone() } else { format!("{}{sep}{}", self.folder.replace('/', &sep), self.name) }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Listing {
    pub items: Vec<Item>,
    pub cluster: u64,
    /// Byte offset where cluster (`Run::lcn`) 0 starts: 0 for NTFS, the
    /// data area for FAT and exFAT.
    pub base: u64,
    pub deleted: usize,
    /// Why the bitmap could not be read (conditions are then unknown).
    pub note: Option<String>,
}

#[derive(Debug, Clone)]
struct DataAttr {
    start_vcn: u64,
    last_vcn: u64,
    size: Option<u64>,
    resident: Option<Vec<u8>>,
    runs: Vec<Run>,
    flags: u16,
}

#[derive(Debug, Clone, Default)]
struct Rec {
    used: bool,
    in_use: bool,
    is_dir: bool,
    seq: u16,
    name: Option<String>,
    dos: bool,
    parent: u64,
    modified: u32,
    data: Vec<DataAttr>,
}

/// Data runs including sparse ones.
fn runs_with_holes(a: &[u8]) -> io::Result<Vec<Run>> {
    Ok(ntfs::runs(a)?.into_iter().map(|(lcn, clusters)| Run { lcn, clusters }).collect())
}

fn parse_record(rec: &mut [u8], recno: u64, sector: usize, recs: &mut Vec<Rec>) {
    if !fixup(rec, sector) {
        return;
    }
    let flags = u16_at(rec, 0x16).unwrap_or(0);
    let base = u64_at(rec, 0x20).unwrap_or(0) & REF_MASK;
    let target = if base != 0 { base } else { recno } as usize;
    if target > recno as usize + (1 << 24) {
        return;
    }
    if target >= recs.len() {
        recs.resize(target + 1, Rec::default());
    }
    let r = &mut recs[target];
    if base == 0 {
        r.used = true;
        r.in_use = flags & 1 != 0;
        r.is_dir = flags & 2 != 0;
        r.seq = u16_at(rec, 0x10).unwrap_or(0);
    }
    for (ty, nonres, name_len, a) in attributes(rec) {
        match ty {
            0x10 if !nonres && base == 0 => {
                if let Some(t) = resident_value(a).and_then(|v| u64_at(v, 0x08)) {
                    r.modified = filetime(t);
                }
            }
            0x30 if !nonres => {
                let Some(v) = resident_value(a) else { continue };
                let (Some(parent), Some(&n), Some(&ns)) = (u64_at(v, 0), v.get(0x40), v.get(0x41)) else { continue };
                let is_dos = ns == 2;
                if r.name.is_some() && (is_dos || !r.dos) {
                    continue;
                }
                let Some(raw) = v.get(0x42..0x42 + 2 * n as usize) else { continue };
                let units: Vec<u16> = raw.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
                r.name = Some(String::from_utf16_lossy(&units));
                r.dos = is_dos;
                r.parent = parent;
            }
            0x80 if name_len == 0 => {
                let aflags = u16_at(a, 0x0C).unwrap_or(0);
                if nonres {
                    let Ok(runs) = runs_with_holes(a) else { continue };
                    let start_vcn = u64_at(a, 0x10).unwrap_or(0);
                    r.data.push(DataAttr {
                        start_vcn,
                        last_vcn: u64_at(a, 0x18).unwrap_or(0),
                        size: (start_vcn == 0).then(|| u64_at(a, 0x30).unwrap_or(0)),
                        resident: None,
                        runs,
                        flags: aflags,
                    });
                } else if let Some(v) = resident_value(a) {
                    r.data.push(DataAttr { start_vcn: 0, last_vcn: 0, size: Some(v.len() as u64), resident: Some(v.to_vec()), runs: Vec::new(), flags: aflags });
                }
            }
            _ => {}
        }
    }
}

/// Combines the $DATA pieces of a file into one cluster list.
fn assemble(r: &Rec, cluster: u64) -> (u64, Data, Option<&'static str>) {
    let mut parts = r.data.clone();
    if let Some(res) = parts.iter().find(|d| d.resident.is_some()) {
        return (res.size.unwrap_or(0), Data::Resident(res.resident.clone().unwrap()), None);
    }
    parts.sort_by_key(|d| d.start_vcn);
    let Some(first) = parts.first().filter(|d| d.start_vcn == 0) else {
        return (0, Data::Missing, None);
    };
    let size = first.size.unwrap_or(0);
    let unsupported = if parts.iter().any(|d| d.flags & 0x4000 != 0) {
        Some("encrypted")
    } else if parts.iter().any(|d| d.flags & 0x00FF != 0) {
        Some("compressed")
    } else {
        None
    };
    let mut runs = Vec::new();
    let mut next_vcn = 0;
    for d in &parts {
        if d.start_vcn != next_vcn {
            break; // a piece is missing
        }
        runs.extend(d.runs.iter().copied());
        next_vcn = d.last_vcn + 1;
    }
    let have: u64 = runs.iter().map(|r| r.clusters).sum();
    if have < size.div_ceil(cluster) {
        return (size, Data::Missing, unsupported);
    }
    (size, Data::Runs(runs), unsupported)
}

fn bit(bitmap: &[u8], c: u64) -> Option<bool> {
    bitmap.get((c / 8) as usize).map(|b| b & (1 << (c % 8)) != 0)
}

/// Folder path of `parent_ref`, following parents up to the root.
fn folder_of(recs: &[Rec], mut parent_ref: u64) -> String {
    let mut parts: Vec<String> = Vec::new();
    for _ in 0..64 {
        let idx = parent_ref & REF_MASK;
        if idx == ROOT {
            break;
        }
        let seq = (parent_ref >> 48) as u16;
        let Some(r) = recs.get(idx as usize).filter(|r| r.used && r.is_dir && r.name.is_some()) else {
            parts.push(crate::tf!("(lost folder {idx})"));
            break;
        };
        // A reused record no longer belongs to this file's folder.
        let same = r.seq == 0 || seq == 0 || r.seq == seq || (!r.in_use && r.seq == seq.wrapping_add(1));
        if !same {
            parts.push(crate::tf!("(lost folder {idx})"));
            break;
        }
        parts.push(r.name.clone().unwrap());
        parent_ref = r.parent;
    }
    parts.reverse();
    parts.join("/")
}

/// Lists the files described by the MFT. `progress(done, total)` returns
/// false to cancel.
/// Every file the volume still describes, deleted or not: NTFS, FAT12/16/32,
/// exFAT or ext2/3/4, chosen from the boot sector or superblock.
pub fn list(vol: &(impl Volume + ?Sized), progress: impl FnMut(u64, u64) -> bool) -> io::Result<Listing> {
    match fsprobe::probe(vol, 0).map(|p| p.fs) {
        Some(Fs::Fat12 | Fs::Fat16 | Fs::Fat32) => fat::list_fat(vol),
        Some(Fs::ExFat) => fat::list_exfat(vol),
        Some(Fs::Ext2 | Fs::Ext3 | Fs::Ext4) => ext::list_ext(vol, progress),
        _ => list_ntfs(vol, progress),
    }
}

/// Which parts of a volume are in use by existing files (and metadata),
/// so a search by content can look only at free space.
#[derive(Debug, Clone)]
pub struct Used {
    /// Byte offset of the first cluster the map covers; everything before
    /// it (boot sectors, FATs) counts as used.
    start: u64,
    cluster: u64,
    /// One bit per cluster from `start`.
    bits: Vec<u8>,
}

impl Used {
    pub fn is_used(&self, off: u64) -> bool {
        if off < self.start {
            return true;
        }
        let i = (off - self.start) / self.cluster;
        self.bits.get((i / 8) as usize).is_some_and(|b| b & (1 << (i % 8)) != 0)
    }
    /// Whether every sector in [off, off + len) is in use.
    pub fn all_used(&self, off: u64, len: u64) -> bool {
        let mut p = off;
        while p < off + len {
            if !self.is_used(p) {
                return false;
            }
            p += self.cluster.clamp(1, 512);
        }
        true
    }
    /// Merged byte ranges in use within `[0, len)`. Everything before the
    /// map and past its end counts as used (cloning must never skip
    /// something it cannot account for).
    pub fn ranges(&self, len: u64) -> Vec<(u64, u64)> {
        let mut out: Vec<(u64, u64)> = Vec::new();
        let mut push = |a: u64, b: u64| {
            let (a, b) = (a.min(len), b.min(len));
            if a >= b {
                return;
            }
            match out.last_mut() {
                Some(l) if l.0 + l.1 >= a => l.1 = l.1.max(b - l.0),
                _ => out.push((a, b - a)),
            }
        };
        push(0, self.start);
        let c = self.cluster.max(1);
        let mut run: Option<u64> = None; // first used cluster of the current run
        let clusters = self.bits.len() as u64 * 8;
        let mut i = 0u64;
        while i < clusters {
            let byte = self.bits[(i / 8) as usize];
            if i.is_multiple_of(8) && (byte == 0 || byte == 0xFF) {
                // Whole byte at once.
                if byte == 0xFF {
                    run.get_or_insert(i);
                } else if let Some(r) = run.take() {
                    push(self.start + r * c, self.start + i * c);
                }
                i += 8;
                continue;
            }
            if byte & (1 << (i % 8)) != 0 {
                run.get_or_insert(i);
            } else if let Some(r) = run.take() {
                push(self.start + r * c, self.start + i * c);
            }
            i += 1;
        }
        let end = self.start + clusters * c;
        match run {
            Some(r) => push(self.start + r * c, len.max(end)),
            None => push(end, len),
        }
        out
    }

    /// Bytes in use, for the summary.
    pub fn used_bytes(&self) -> u64 {
        self.start + self.bits.iter().map(|b| b.count_ones() as u64).sum::<u64>() * self.cluster
    }
}

/// The used-space map of an NTFS, FAT, exFAT or ext4 volume.
pub fn used_space(vol: &(impl Volume + ?Sized)) -> io::Result<Used> {
    match fsprobe::probe(vol, 0).map(|p| p.fs) {
        Some(Fs::Fat12 | Fs::Fat16 | Fs::Fat32) => fat::used_fat(vol),
        Some(Fs::ExFat) => fat::used_exfat(vol),
        Some(Fs::Ext2 | Fs::Ext3 | Fs::Ext4) => ext::used_ext(vol),
        Some(Fs::Ntfs) => {
            let (b, recs) = read_records(vol, &[])?;
            let bits = ntfs_bitmap(vol, &b, &recs).ok_or_else(|| ntfs::bad(crate::t!("the volume bitmap could not be read")))?;
            Ok(Used { start: 0, cluster: b.cluster, bits })
        }
        _ => Err(io::Error::new(io::ErrorKind::Unsupported, crate::t!("no NTFS, FAT, exFAT or ext4 filesystem here"))),
    }
}

/// Filesystems file recovery can read.
pub fn supported(fs: Fs) -> bool {
    matches!(fs, Fs::Ntfs | Fs::Fat12 | Fs::Fat16 | Fs::Fat32 | Fs::ExFat | Fs::Ext2 | Fs::Ext3 | Fs::Ext4)
}

/// Where the time of an NTFS file list went, for the self-test report: is
/// a slow list waiting on the disk, or on parsing?
#[derive(Debug, Clone, Default)]
pub struct ListTiming {
    /// Bytes of MFT read and records walked.
    pub mft_bytes: u64,
    pub records: u64,
    /// Reading the whole MFT, start to end.
    pub read_mft: std::time::Duration,
    /// Parsing records, done while the next reads are on their way.
    pub parse: std::time::Duration,
    pub bitmap: std::time::Duration,
    pub build: std::time::Duration,
}

impl ListTiming {
    pub fn summary(&self) -> String {
        let rate = |bytes: u64, d: std::time::Duration| human((bytes as f64 / d.as_secs_f64().max(1e-6)) as u64);
        crate::tf!("time: MFT read {:.1} s ({} at {}/s), {} records parsed {:.1} s alongside, volume bitmap {:.1} s, list built {:.1} s",
            self.read_mft.as_secs_f64(),
            human(self.mft_bytes),
            rate(self.mft_bytes, self.read_mft),
            self.records,
            self.parse.as_secs_f64(),
            self.bitmap.as_secs_f64(),
            self.build.as_secs_f64()
        )
    }
}

/// A volume that counts the bytes read through it.
struct CountedReads<'a, V: Volume + ?Sized> {
    inner: &'a V,
    bytes: std::sync::atomic::AtomicU64,
}

impl<V: Volume + ?Sized> Volume for CountedReads<'_, V> {
    fn read_at(&self, off: u64, buf: &mut [u8]) -> io::Result<()> {
        self.bytes.fetch_add(buf.len() as u64, std::sync::atomic::Ordering::Relaxed);
        self.inner.read_at(off, buf)
    }
}

impl<V: Volume + ?Sized> CountedReads<'_, V> {
    /// Bytes so far, starting the count again.
    fn take(&self) -> u64 {
        self.bytes.swap(0, std::sync::atomic::Ordering::Relaxed)
    }
}

/// [`list`] that also says where the time went (NTFS only; `None` for
/// FAT and exFAT, which are quick).
pub fn list_timed(vol: &(impl Volume + ?Sized)) -> io::Result<(Listing, Option<ListTiming>)> {
    match fsprobe::probe(vol, 0).map(|p| p.fs) {
        Some(Fs::Ntfs) => list_ntfs_timed(vol, |_, _| true).map(|(l, t)| (l, Some(t))),
        _ => list(vol, |_, _| true).map(|l| (l, None)),
    }
}

fn list_ntfs(vol: &(impl Volume + ?Sized), progress: impl FnMut(u64, u64) -> bool) -> io::Result<Listing> {
    list_ntfs_timed(vol, progress).map(|(l, _)| l)
}

fn list_ntfs_timed(vol: &(impl Volume + ?Sized), mut progress: impl FnMut(u64, u64) -> bool) -> io::Result<(Listing, ListTiming)> {
    let vol = &CountedReads { inner: vol, bytes: Default::default() };
    let mut boot = [0u8; 512];
    vol.read_at(0, &mut boot)?;
    let b = ntfs::parse_boot(&boot)?;
    let total_records = {
        // Estimate for progress: the MFT record count is in record 0.
        let mut rec0 = vec![0u8; b.record];
        vol.read_at(b.mft_lcn * b.cluster, &mut rec0)?;
        if fixup(&mut rec0, b.sector) {
            attributes(&rec0)
                .find(|(ty, nonres, nl, _)| *ty == 0x80 && *nonres && *nl == 0)
                .and_then(|(_, _, _, a)| u64_at(a, 0x30))
                .map_or(0, |bytes| bytes / b.record as u64)
        } else {
            0
        }
    };
    let mut recs: Vec<Rec> = Vec::new();
    let mut timing = ListTiming::default();
    vol.take();
    let t = std::time::Instant::now();
    let mut parse_ns = 0u64;
    ntfs::walk_mft(vol, |n| progress(n, total_records), |recno, rec| {
        let p = std::time::Instant::now();
        timing.records += 1;
        parse_record(rec, recno, b.sector, &mut recs);
        parse_ns += p.elapsed().as_nanos() as u64;
    })?;
    timing.read_mft = t.elapsed();
    timing.mft_bytes = vol.take();
    timing.parse = std::time::Duration::from_nanos(parse_ns);
    let t = std::time::Instant::now();
    let bitmap = ntfs_bitmap(vol, &b, &recs);
    timing.bitmap = t.elapsed();
    let t = std::time::Instant::now();
    let note = bitmap.is_none().then(|| crate::t!("The volume bitmap could not be read, so it is unknown whether deleted files were overwritten.").to_string());
    let listing = build_items(&b, &recs, bitmap, note);
    timing.build = t.elapsed();
    Ok((listing, timing))
}

/// Only the given MFT records of an NTFS volume (plus the volume bitmap),
/// in milliseconds instead of a whole-MFT scan. Folders are not resolved.
/// The self-test uses it: on a busy system drive Windows reuses a freed
/// record within seconds, faster than a full scan reaches it.
pub fn list_records(vol: &(impl Volume + ?Sized), records: &[u64]) -> io::Result<Listing> {
    let (b, recs) = read_records(vol, records)?;
    Ok(build_ntfs(vol, &b, &recs))
}

/// Boot geometry and the given MFT records (plus record 6, $Bitmap).
fn read_records(vol: &(impl Volume + ?Sized), records: &[u64]) -> io::Result<(ntfs::Boot, Vec<Rec>)> {
    let mut boot = [0u8; 512];
    vol.read_at(0, &mut boot)?;
    let b = ntfs::parse_boot(&boot)?;
    let mut rec0 = vec![0u8; b.record];
    vol.read_at(b.mft_lcn * b.cluster, &mut rec0)?;
    if !fixup(&mut rec0, b.sector) {
        return Err(ntfs::bad(crate::t!("$MFT record is damaged")));
    }
    let data = attributes(&rec0)
        .find(|(ty, nonres, nl, _)| *ty == 0x80 && *nonres && *nl == 0)
        .map(|(_, _, _, a)| a.to_vec())
        .ok_or_else(|| ntfs::bad(crate::t!("$MFT has no data runs")))?;
    let runs = ntfs::data_runs(&data)?;
    let mut recs: Vec<Rec> = Vec::new();
    for &n in records.iter().chain(&[6u64]) {
        // Byte offset of record n inside the MFT, mapped through its runs.
        let mut off = n.saturating_mul(b.record as u64);
        let mut at = None;
        for &(lcn, clusters) in &runs {
            let len = clusters * b.cluster;
            if off < len {
                at = Some(lcn * b.cluster + off);
                break;
            }
            off -= len;
        }
        let Some(at) = at else { continue };
        let mut rec = vec![0u8; b.record];
        if vol.read_at(at, &mut rec).is_ok() {
            parse_record(&mut rec, n, b.sector, &mut recs);
        }
    }
    Ok((b, recs))
}

/// The listing from parsed records: rates deleted files against the bitmap.
fn build_ntfs(vol: &(impl Volume + ?Sized), b: &ntfs::Boot, recs: &[Rec]) -> Listing {
    let mut note = None;
    let bitmap = ntfs_bitmap(vol, b, recs);
    if bitmap.is_none() {
        note = Some(crate::t!("The volume bitmap could not be read, so it is unknown whether deleted files were overwritten.").into());
    }
    build_items(b, recs, bitmap, note)
}

/// Volume bitmap ($Bitmap, record 6): which clusters are in use.
fn ntfs_bitmap(vol: &(impl Volume + ?Sized), b: &ntfs::Boot, recs: &[Rec]) -> Option<Vec<u8>> {
    recs.get(6).map(|r| assemble(r, b.cluster)).and_then(|(size, data, _)| match data {
        // One bit per cluster: never more than MAX_CLUSTERS / 8 (512 MiB).
        // A larger size means the record is damaged; don't allocate it.
        Data::Runs(_) if size > ntfs::MAX_CLUSTERS / 8 => None,
        Data::Runs(runs) => {
            let mut out = Vec::with_capacity(size as usize);
            for run in runs {
                if out.len() as u64 >= size {
                    break;
                }
                let len = (run.clusters * b.cluster).min(size - out.len() as u64) as usize;
                let mut buf = vec![0u8; len];
                if let Some(lcn) = run.lcn
                    && vol.read_at(lcn * b.cluster, &mut buf).is_err()
                {
                    return None;
                }
                out.extend_from_slice(&buf);
            }
            out.truncate(size as usize);
            Some(out)
        }
        Data::Resident(v) => Some(v),
        Data::Missing => None,
    })
}

fn build_items(b: &ntfs::Boot, recs: &[Rec], bitmap: Option<Vec<u8>>, note: Option<String>) -> Listing {
    let mut items = Vec::new();
    // Folder paths by parent reference: worked out once per folder, and
    // one copy shared by all its files.
    let mut folders: std::collections::HashMap<u64, std::sync::Arc<str>> = std::collections::HashMap::new();
    for (recno, r) in recs.iter().enumerate() {
        let recno = recno as u64;
        if !r.used || r.is_dir || recno < 16 {
            continue;
        }
        let Some(name) = &r.name else { continue };
        let parent = r.parent & REF_MASK;
        if name.starts_with('$') && (parent == ROOT || parent == 11) {
            continue; // NTFS metadata files
        }
        let (size, data, unsupported) = assemble(r, b.cluster);
        let condition = if let Some(u) = unsupported {
            Condition::Unsupported(u)
        } else if size == 0 {
            Condition::Empty
        } else {
            match &data {
                Data::Missing => Condition::Incomplete,
                Data::Resident(_) => Condition::Good,
                Data::Runs(runs) if !r.in_use => match &bitmap {
                    None => Condition::Good,
                    Some(bm) => {
                        let (mut used, mut all) = (0u64, 0u64);
                        let mut left = size.div_ceil(b.cluster);
                        for run in runs {
                            let n = run.clusters.min(left);
                            left -= n;
                            if let Some(lcn) = run.lcn {
                                all += n;
                                used += (lcn..lcn + n).filter(|&c| bit(bm, c).unwrap_or(true)).count() as u64;
                            }
                        }
                        if used == 0 {
                            Condition::Good
                        } else if used >= all {
                            Condition::Overwritten
                        } else {
                            Condition::Partial(((used * 100 / all) as u8).max(1))
                        }
                    }
                },
                Data::Runs(_) => Condition::Good,
            }
        };
        items.push(Item {
            record: recno,
            name: name.clone(),
            folder: folders.entry(r.parent).or_insert_with(|| folder_of(recs, r.parent).into()).clone(),
            size,
            modified: r.modified,
            deleted: !r.in_use,
            condition,
            data,
        });
    }
    let deleted = items.iter().filter(|i| i.deleted).count();
    Listing { items, cluster: b.cluster, base: 0, deleted, note }
}

// ------------------------------------------------------------------ recovery

/// Replaces characters Windows does not allow and reserved names.
pub fn safe_name(s: &str) -> String {
    let mut out: String = s
        .chars()
        .map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c })
        .collect();
    while out.ends_with('.') || out.ends_with(' ') {
        out.pop();
    }
    let stem = out.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str())
        || ((stem.starts_with("COM") || stem.starts_with("LPT")) && stem.len() == 4 && stem.as_bytes()[3].is_ascii_digit());
    if reserved {
        out.insert(0, '_');
    }
    if out.is_empty() || out == ".." {
        out = "_".into();
    }
    out
}

/// `path`, or `path (2)`, `path (3)`… if it exists.
fn unique(path: PathBuf) -> PathBuf {
    if !path.exists() {
        return path;
    }
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    for n in 2.. {
        let p = path.with_file_name(format!("{stem} ({n}){ext}"));
        if !p.exists() {
            return p;
        }
    }
    unreachable!()
}

#[derive(Debug, Clone, Default)]
pub struct Outcome {
    pub saved: usize,
    pub bytes: u64,
    /// Files with parts that could not be read (filled with zeros).
    pub partial: Vec<String>,
    pub failed: Vec<String>,
    pub dest: PathBuf,
}

impl Outcome {
    pub fn summary(&self) -> String {
        let mut s = crate::tf!("Recovered {} file(s), {}, to {}", self.saved, human(self.bytes), self.dest.display());
        if !self.partial.is_empty() {
            s.push_str(&crate::tf!(" · {} with damaged parts", self.partial.len()));
        }
        if !self.failed.is_empty() {
            s.push_str(&crate::tf!(" · {} failed", self.failed.len()));
        }
        s
    }
}

/// Copies `picks` (indices into `listing.items`) below `dest`, keeping
/// their folders. `progress(bytes done)` returns false to cancel.
pub fn recover(
    vol: &(impl Volume + ?Sized),
    listing: &Listing,
    picks: &[usize],
    dest: &Path,
    mut progress: impl FnMut(u64) -> bool,
) -> io::Result<Outcome> {
    std::fs::create_dir_all(dest)?;
    let mut out = Outcome { dest: dest.to_path_buf(), ..Default::default() };
    let c = listing.cluster;
    let mut buf = vec![0u8; 4 << 20];
    for &i in picks {
        let Some(item) = listing.items.get(i) else { continue };
        let mut dir = dest.to_path_buf();
        for part in item.folder.split('/').filter(|p| !p.is_empty()) {
            dir.push(safe_name(part));
        }
        let r = (|| -> io::Result<bool> {
            std::fs::create_dir_all(&dir)?;
            let path = unique(dir.join(safe_name(&item.name)));
            let f = std::fs::File::create(&path)?;
            let mut damaged = false;
            match &item.data {
                Data::Resident(v) => crate::rawio::write_all_at(&f, &v[..v.len().min(item.size as usize)], 0)?,
                Data::Missing => return Err(io::Error::other(crate::t!("its cluster list is incomplete"))),
                Data::Runs(runs) => {
                    let mut pos = 0u64;
                    for run in runs {
                        if pos >= item.size {
                            break;
                        }
                        let run_bytes = (run.clusters * c).min(item.size - pos);
                        let Some(lcn) = run.lcn else {
                            pos += run_bytes;
                            continue;
                        };
                        let mut done = 0;
                        while done < run_bytes {
                            if !progress(out.bytes + pos + done) {
                                return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
                            }
                            let n = (run_bytes - done).min(buf.len() as u64) as usize;
                            let src = listing.base + lcn * c + done;
                            // Read whole clusters; keep only what belongs to the file.
                            let whole = (n as u64).div_ceil(c) * c;
                            let chunk = &mut buf[..whole as usize];
                            if vol.read_at(src, chunk).is_err() {
                                // Cluster by cluster, zeros where unreadable.
                                for k in 0..whole / c {
                                    let part = &mut chunk[(k * c) as usize..((k + 1) * c) as usize];
                                    if vol.read_at(src + k * c, part).is_err() {
                                        part.fill(0);
                                        damaged = true;
                                    }
                                }
                            }
                            crate::rawio::write_all_at(&f, &chunk[..n], pos + done)?;
                            done += n as u64;
                        }
                        pos += run_bytes;
                    }
                }
            }
            f.set_len(item.size)?;
            if item.modified != 0 {
                let _ = f.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(item.modified as u64));
            }
            Ok(damaged || matches!(item.condition, Condition::Partial(_)))
        })();
        match r {
            Ok(damaged) => {
                out.saved += 1;
                out.bytes += item.size;
                if damaged {
                    out.partial.push(item.path());
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => return Ok(out),
            Err(e) => out.failed.push(format!("{}: {e}", item.path())),
        }
    }
    Ok(out)
}

/// Reads the first 4 KiB of each file in `order` and says whether it still
/// looks like the file its name says ([`crate::preview::verdict`]): a
/// deleted file the filesystem rates Good may already be zeros (TRIM) or
/// another file's data. `f(index, verdict)` returns false to stop.
pub fn check_items(vol: &(impl Volume + ?Sized), listing: &Listing, order: &[usize], mut f: impl FnMut(usize, crate::preview::Verdict) -> bool) {
    use crate::preview::{self, Verdict};
    for &i in order {
        let Some(it) = listing.items.get(i) else { continue };
        let v = match read_item(vol, listing, i, 4096) {
            Ok((b, _)) if !b.is_empty() => preview::verdict(&it.name, &b),
            _ => Verdict::Unknown,
        };
        if !f(i, v) {
            break;
        }
    }
}

/// Reads a file's data into memory (at most `max` bytes): for previews
/// and checks. Unreadable clusters become zeros; the flag says if any did.
pub fn read_item(vol: &(impl Volume + ?Sized), listing: &Listing, i: usize, max: u64) -> io::Result<(Vec<u8>, bool)> {
    let item = listing.items.get(i).ok_or_else(|| io::Error::other(crate::t!("no such file")))?;
    let want = item.size.min(max) as usize;
    let c = listing.cluster;
    match &item.data {
        Data::Resident(v) => Ok((v[..want.min(v.len())].to_vec(), false)),
        Data::Missing => Err(io::Error::other(crate::t!("its cluster list is incomplete"))),
        Data::Runs(runs) => {
            let mut out = Vec::with_capacity(want);
            let mut damaged = false;
            for run in runs {
                if out.len() >= want {
                    break;
                }
                let n = ((run.clusters * c) as usize).min(want - out.len());
                match run.lcn {
                    None => out.resize(out.len() + n, 0),
                    Some(lcn) => {
                        let mut buf = vec![0u8; (n as u64).div_ceil(c) as usize * c as usize];
                        if vol.read_at(listing.base + lcn * c, &mut buf).is_err() {
                            for (k, part) in buf.chunks_mut(c as usize).enumerate() {
                                if vol.read_at(listing.base + (lcn + k as u64) * c, part).is_err() {
                                    part.fill(0);
                                    damaged = true;
                                }
                            }
                        }
                        out.extend_from_slice(&buf[..n]);
                    }
                }
            }
            Ok((out, damaged))
        }
    }
}

// ------------------------------------------------------------------ sources

/// An NTFS volume to recover from: a partition of a disk or disk image.
#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    /// Disk or image file to open.
    pub path: String,
    pub offset: u64,
    pub len: u64,
    pub label: String,
    /// Disk name, for the "not onto the same disk" check.
    pub disk: Option<String>,
    /// Solid-state disk (TRIM makes deleted data unrecoverable).
    pub ssd: bool,
    /// Where the volume is mounted, if it is.
    pub mount: Option<String>,
    /// A whole disk or image with no readable filesystem: only a search by
    /// content (carving) works on it.
    pub raw: bool,
}

impl Source {
    /// Opens the volume for reading.
    pub fn open(&self) -> io::Result<std::fs::File> {
        crate::rawio::open_read(&self.path)
    }
}

/// Runs `f` on the source volume.
pub fn with_volume<T>(src: &Source, f: impl FnOnce(&Slice<'_, std::fs::File>) -> io::Result<T>) -> io::Result<T> {
    let file = src.open()?;
    let vol = Slice { inner: &file, offset: src.offset, len: src.len };
    f(&vol)
}

/// NTFS, FAT and exFAT partitions on the listed disks. Unmounted partitions are probed,
/// which needs admin rights; mounted ones are known from the OS.
pub fn sources(disks: &[Disk]) -> Vec<Source> {
    let mut out = Vec::new();
    for d in disks {
        let file = crate::rawio::open_read(&d.path).ok();
        for p in &d.partitions {
            let os_fs = p.fs.as_deref().map(str::to_lowercase).unwrap_or_default();
            let os_known = matches!(os_fs.as_str(), "ntfs" | "ntfs3" | "fat" | "fat12" | "fat16" | "fat32" | "vfat" | "exfat" | "ext2" | "ext3" | "ext4");
            let probed = file.as_ref().and_then(|f| fsprobe::probe(f, p.start)).map(|x| x.fs);
            let at = p.mount.as_ref().map_or(String::new(), |m| format!(" ({m})"));
            // Windows: a BitLocker partition that is unlocked and has a
            // drive letter reads as plain NTFS through its volume device.
            if probed == Some(Fs::BitLocker)
                && let Some(vol) = unlocked_volume(p.mount.as_deref())
            {
                out.push(Source {
                    path: vol,
                    offset: 0,
                    len: p.size,
                    label: crate::tf!("{} · {} · {} · BitLocker, unlocked", format!("{}{at}", p.name), human(p.size), d.model),
                    disk: Some(d.name.clone()),
                    ssd: d.rotational == Some(false) || d.bus == crate::drives::Bus::Nvme,
                    mount: p.mount.clone(),
                    raw: false,
                });
                continue;
            }
            // Probed when readable (admin); else what the OS says it is.
            let fs = match probed {
                Some(f) if supported(f) => f.label().to_string(),
                None if os_known && os_fs.starts_with("ext") => os_fs.clone(),
                None if os_known => os_fs.to_uppercase().replace("VFAT", "FAT").replace("NTFS3", "NTFS"),
                _ => continue,
            };
            out.push(Source {
                path: d.path.clone(),
                offset: p.start,
                len: p.size,
                label: format!("{}{at} · {fs} · {} · {}", p.name, human(p.size), d.model),
                disk: Some(d.name.clone()),
                ssd: d.rotational == Some(false) || d.bus == crate::drives::Bus::Nvme,
                mount: p.mount.clone(),
                raw: false,
            });
        }
    }
    out
}

/// Every disk as a whole, for a search by content when its filesystem or
/// partition table is gone.
pub fn disk_sources(disks: &[Disk]) -> Vec<Source> {
    disks
        .iter()
        .map(|d| Source {
            path: d.path.clone(),
            offset: 0,
            len: d.size,
            label: crate::tf!("Whole disk {} · {} · {} (search by content)", d.name, d.model, human(d.size)),
            disk: Some(d.name.clone()),
            ssd: d.rotational == Some(false) || d.bus == crate::drives::Bus::Nvme,
            mount: None,
            raw: true,
        })
        .collect()
}

/// `\\.\C:` for a drive letter whose volume reads as NTFS (an unlocked
/// BitLocker volume shows its decrypted contents there). Windows only.
fn unlocked_volume(mount: Option<&str>) -> Option<String> {
    let [l, b':', b'\\'] = mount?.as_bytes() else { return None };
    if !cfg!(windows) {
        return None;
    }
    let path = format!(r"\\.\{}:", *l as char);
    let f = crate::rawio::open_read(&path).ok()?;
    (fsprobe::probe(&f, 0)?.fs == Fs::Ntfs).then_some(path)
}

/// NTFS, FAT and exFAT volumes inside a disk image (or a partition image).
pub fn sources_in_image(path: &Path) -> io::Result<Vec<Source>> {
    let file = crate::rawio::open_read(&path.to_string_lossy())?;
    let len = file.metadata()?.len();
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut out = Vec::new();
    let mk = |offset: u64, size: u64, what: String| Source {
        path: path.to_string_lossy().into_owned(),
        offset,
        len: size,
        label: format!("{name} · {what} · {}", human(size)),
        disk: None,
        ssd: false,
        mount: None,
        raw: false,
    };
    if let Some(p) = fsprobe::probe(&file, 0).filter(|p| supported(p.fs)) {
        out.push(mk(0, len, crate::tf!("whole image, {}", p.fs.label())));
        return Ok(out);
    }
    if let Ok(t) = crate::partition::Target::image(path)
        && let Ok(table) = crate::partition::io::read_table(&t)
    {
        for e in &table.entries {
            let start = e.start * table.sector;
            if let Some(p) = fsprobe::probe(&file, start).filter(|p| supported(p.fs)) {
                out.push(mk(start, e.sectors() * table.sector, crate::tf!("partition {}, {}", e.number, p.fs.label())));
            }
        }
    }
    // Nothing readable (or as well): the whole image, searched by content.
    out.push(Source { raw: true, ..mk(0, len, crate::t!("whole image (search by content)").into()) });
    Ok(out)
}

/// Reasons not to recover into `dest`.
pub fn dest_problems(dest: &Path, src: &Source, need: u64, disks: &[Disk]) -> Vec<String> {
    let mut out = Vec::new();
    if dest.as_os_str().is_empty() {
        out.push(crate::t!("choose a folder to save the recovered files in").into());
        return out;
    }
    let existing = dest.ancestors().find(|a| a.is_dir());
    let Some(existing) = existing else {
        out.push(crate::t!("that folder's drive does not exist").into());
        return out;
    };
    if let (Some((d, _)), Some(sd)) = (crate::imaging::disk_of_path(existing, disks), &src.disk)
        && &d.name == sd
    {
        out.push(crate::tf!("{} is on {sd}, the disk you are recovering from. Saving there can overwrite the very files you want back: choose another drive (a USB stick or external disk).",
            dest.display()
        ));
    }
    if let Ok((_, free)) = crate::drives::fs_space(existing)
        && free < need
    {
        out.push(crate::tf!("not enough free space: {} needed, {} free", human(need), human(free)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ntfs::tests::{CLUSTER, DIR, FILE, RECORD, file_name, nonresident_data, put16, put64, record, resident, std_info};

    /// Sparse data attribute: a hole of one cluster, then one cluster.
    fn sparse_data(real: u64, lcn: u8) -> Vec<u8> {
        let enc = [0x01u8, 0x01, 0x11, 0x01, lcn, 0x00];
        let len = (0x40 + enc.len()).div_ceil(8) * 8;
        let mut a = vec![0u8; len];
        a[0..4].copy_from_slice(&0x80u32.to_le_bytes());
        a[4..8].copy_from_slice(&(len as u32).to_le_bytes());
        a[8] = 1;
        put64(&mut a, 0x18, 1); // last VCN
        put16(&mut a, 0x20, 0x40);
        put64(&mut a, 0x28, 2 * CLUSTER as u64);
        put64(&mut a, 0x30, real);
        put64(&mut a, 0x38, real);
        a[0x40..0x40 + enc.len()].copy_from_slice(&enc);
        a
    }

    fn volume() -> Vec<u8> {
        let records = 32;
        let mut recs: Vec<Vec<u8>> = vec![vec![0u8; RECORD]; records];
        recs[0] = record(FILE, 0, &[file_name(5, "$MFT", 3), nonresident_data(0, (records * RECORD) as u64, &[(4, 8)])]);
        recs[5] = record(DIR, 0, &[file_name(5, ".", 3)]);
        recs[6] = record(FILE, 0, &[file_name(5, "$Bitmap", 3), nonresident_data(0, 8, &[(12, 1)])]);
        recs[16] = record(DIR, 0, &[file_name(5, "Docs", 1)]);
        // Deleted, clusters 40-41 free: fully recoverable.
        recs[17] = record(0, 0, &[std_info(1_700_000_000), file_name(16, "report.txt", 1), nonresident_data(0, 6000, &[(40, 2)])]);
        // Deleted, cluster 44 reused by another file.
        recs[18] = record(0, 0, &[file_name(16, "old.jpg", 1), nonresident_data(0, 4096, &[(44, 1)])]);
        // Deleted folder with a deleted file inside.
        recs[19] = record(2, 0, &[file_name(5, "Trip", 1)]);
        recs[20] = record(0, 0, &[file_name(19, "pic.png", 1), resident(0x80, b"PNGDATA")]);
        // Existing file.
        recs[21] = record(FILE, 0, &[file_name(5, "keep.txt", 1), resident(0x80, b"kept")]);
        // Deleted file whose folder record is gone.
        recs[22] = record(0, 0, &[file_name(30, "orphan.bin", 1), resident(0x80, b"o")]);
        // Deleted sparse file: hole, then cluster 46.
        recs[23] = record(0, 0, &[file_name(5, "sparse.dat", 1), sparse_data(2 * CLUSTER as u64, 46)]);
        // Deleted, one of two clusters reused.
        recs[24] = record(0, 0, &[file_name(5, "half.mp4", 1), nonresident_data(0, 8192, &[(48, 2)])]);

        let mut vol = vec![0u8; 64 * CLUSTER];
        vol[3..11].copy_from_slice(b"NTFS    ");
        put16(&mut vol, 0x0B, 512);
        vol[0x0D] = (CLUSTER / 512) as u8;
        put64(&mut vol, 0x28, (64 * CLUSTER / 512) as u64 - 1);
        put64(&mut vol, 0x30, 4);
        vol[0x40] = (-10i8) as u8;
        vol[510] = 0x55;
        vol[511] = 0xAA;
        for (i, r) in recs.iter().enumerate() {
            let at = 4 * CLUSTER + i * RECORD;
            vol[at..at + RECORD].copy_from_slice(r);
        }
        // Bitmap: clusters 0-12 in use, 44 and 49 reused.
        let bm = 12 * CLUSTER;
        vol[bm] = 0xFF;
        vol[bm + 1] = 0x1F;
        vol[bm + 5] = 1 << (44 - 40);
        vol[bm + 6] = 1 << (49 - 48);
        // File contents.
        for (k, b) in vol[40 * CLUSTER..40 * CLUSTER + 6000].iter_mut().enumerate() {
            *b = (k % 200) as u8 + 1;
        }
        vol[46 * CLUSTER..47 * CLUSTER].fill(0xAB);
        vol
    }

    #[test]
    fn timed_list_matches_and_counts_the_mft() {
        let vol = volume();
        let plain = list(vol.as_slice(), |_, _| true).unwrap();
        let (l, t) = list_timed(vol.as_slice()).unwrap();
        let t = t.expect("NTFS gives a breakdown");
        assert_eq!(l.items.len(), plain.items.len());
        assert!(t.records > 0 && t.mft_bytes >= t.records * 1024, "{t:?}");
        assert!(t.summary().starts_with("time: MFT read"));
    }

    #[test]
    fn content_check_visits_each_file_and_can_stop() {
        let vol = volume();
        let l = list(vol.as_slice(), |_, _| true).unwrap();
        let order: Vec<usize> = (0..l.items.len()).collect();
        let mut seen = Vec::new();
        check_items(vol.as_slice(), &l, &order, |i, _| {
            seen.push(i);
            true
        });
        assert_eq!(seen, order);
        let mut n = 0;
        check_items(vol.as_slice(), &l, &order, |_, _| {
            n += 1;
            n < 2
        });
        assert_eq!(n, 2.min(order.len()), "stops when asked");
    }

    #[test]
    fn ntfs_used_space_follows_the_bitmap() {
        let vol = volume();
        let u = used_space(vol.as_slice()).unwrap();
        let c = CLUSTER as u64;
        assert!(!u.is_used(40 * c) && !u.is_used(41 * c), "the deleted report's clusters are free");
        assert!(u.is_used(44 * c), "cluster 44 was reused");
    }

    #[test]
    fn selected_records_match_the_full_scan() {
        let vol = volume();
        let full = list(vol.as_slice(), |_, _| true).unwrap();
        let some = list_records(vol.as_slice(), &[17, 18]).unwrap();
        assert_eq!(some.items.len(), 2);
        for it in &some.items {
            let f = full.items.iter().find(|i| i.record == it.record).unwrap();
            assert_eq!((&it.name, it.size, it.deleted, it.condition), (&f.name, f.size, f.deleted, f.condition));
            let i = some.items.iter().position(|x| x.record == it.record).unwrap();
            let j = full.items.iter().position(|x| x.record == it.record).unwrap();
            assert_eq!(read_item(vol.as_slice(), &some, i, u64::MAX).unwrap(), read_item(vol.as_slice(), &full, j, u64::MAX).unwrap());
        }
        assert!(some.note.is_none(), "bitmap read too");
    }
    #[test]
    fn lists_deleted_files_with_condition_and_folder() {
        let vol = volume();
        let l = list(vol.as_slice(), |_, _| true).unwrap();
        let get = |n: &str| l.items.iter().find(|i| i.name == n).unwrap_or_else(|| panic!("{n} missing"));
        assert_eq!(get("report.txt").condition, Condition::Good);
        assert_eq!(&*get("report.txt").folder, "Docs");
        assert!(get("report.txt").deleted);
        assert_eq!(get("report.txt").size, 6000);
        assert_eq!(get("old.jpg").condition, Condition::Overwritten);
        assert_eq!(&*get("pic.png").folder, "Trip", "deleted folders keep their name");
        assert!(!get("keep.txt").deleted);
        assert_eq!(&*get("orphan.bin").folder, "(lost folder 30)");
        assert_eq!(get("sparse.dat").condition, Condition::Good);
        assert_eq!(get("half.mp4").condition, Condition::Partial(50));
        assert!(!l.items.iter().any(|i| i.name.starts_with('$')));
        assert_eq!(l.deleted, l.items.iter().filter(|i| i.deleted).count());
        assert!(l.note.is_none());
    }

    #[test]
    fn recovers_files_byte_exact() {
        let vol = volume();
        let l = list(vol.as_slice(), |_, _| true).unwrap();
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/rectest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let picks: Vec<usize> = l.items.iter().enumerate().filter(|(_, i)| i.condition.recoverable()).map(|(k, _)| k).collect();
        let out = recover(vol.as_slice(), &l, &picks, &dir, |_| true).unwrap();
        assert!(out.failed.is_empty(), "{:?}", out.failed);
        let report = std::fs::read(dir.join("Docs").join("report.txt")).unwrap();
        assert_eq!(report.len(), 6000);
        assert_eq!(&report[..], &vol[40 * CLUSTER..40 * CLUSTER + 6000]);
        assert_eq!(std::fs::read(dir.join("Trip").join("pic.png")).unwrap(), b"PNGDATA");
        let sparse = std::fs::read(dir.join("sparse.dat")).unwrap();
        assert!(sparse[..CLUSTER].iter().all(|&b| b == 0) && sparse[CLUSTER..].iter().all(|&b| b == 0xAB));
        assert!(out.partial.iter().any(|p| p.ends_with("half.mp4")));
        let modified = std::fs::metadata(dir.join("Docs").join("report.txt")).unwrap().modified().unwrap();
        assert_eq!(modified.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs(), 1_700_000_000);
        // A second run does not overwrite: it adds " (2)".
        recover(vol.as_slice(), &l, &picks[..1], &dir, |_| true).unwrap();
        let first = &l.items[picks[0]];
        let again = dir.join(first.folder.replace('/', std::path::MAIN_SEPARATOR_STR)).join(format!(
            "{} (2){}",
            Path::new(&first.name).file_stem().unwrap().to_string_lossy(),
            Path::new(&first.name).extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default()
        ));
        assert!(again.exists(), "{}", again.display());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn reads_items_into_memory() {
        let vol = volume();
        let l = list(vol.as_slice(), |_, _| true).unwrap();
        let i = l.items.iter().position(|x| x.name == "report.txt").unwrap();
        let (data, damaged) = read_item(vol.as_slice(), &l, i, u64::MAX).unwrap();
        assert!(!damaged);
        assert_eq!(&data[..], &vol[40 * CLUSTER..40 * CLUSTER + 6000]);
        assert_eq!(read_item(vol.as_slice(), &l, i, 100).unwrap().0.len(), 100);
        let j = l.items.iter().position(|x| x.name == "pic.png").unwrap();
        assert_eq!(read_item(vol.as_slice(), &l, j, u64::MAX).unwrap().0, b"PNGDATA");
    }

    #[test]
    fn names_are_made_safe() {
        assert_eq!(safe_name("a:b?.txt"), "a_b_.txt");
        assert_eq!(safe_name("CON.txt"), "_CON.txt");
        assert_eq!(safe_name("trail. "), "trail");
        assert_eq!(safe_name(".."), "_");
        assert_eq!(safe_name("COM1"), "_COM1");
        assert_eq!(safe_name("COMPUTER"), "COMPUTER");
    }
}
