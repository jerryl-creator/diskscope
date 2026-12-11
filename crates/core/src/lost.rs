//! Finds partitions that are missing from the partition table.
//!
//! Partitions disappear when a table is wiped, overwritten or damaged,
//! but the filesystems themselves usually survive. This scan:
//!
//! * reads the table, including the backup GPT at the end of the disk
//!   (gptman falls back to it when the primary copy is damaged);
//! * looks for filesystem headers at every 1 MiB boundary (modern
//!   layout) and at the cylinder boundaries old tools used (sector 63);
//! * spots NTFS backup boot sectors just before a boundary, which find a
//!   partition whose first sector was overwritten;
//! * skips over each filesystem it finds, using the size the filesystem
//!   records, so a full disk is scanned quickly.
//!
//! Results become partition-editor operations (see [`propose`]); writing
//! them goes through the usual dry run, safety checks and table backup.
//! The scan itself only reads.

use crate::fsprobe::{self, Fs, Probe};
use crate::partition::{self, KINDS, Op, PartType, Style, Table, Target};
use crate::rawio::Volume;
use crate::units::human;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Instant;

const MIB: u64 = 1 << 20;
/// Old DOS/XP layout: 255 heads × 63 sectors per cylinder.
const CYL: u64 = 255 * 63;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoundBy {
    /// Listed in the current table.
    Table,
    /// Listed in the backup GPT (the primary copy is damaged).
    BackupGpt,
    /// A filesystem header at the partition's start.
    Header,
    /// An NTFS backup boot sector at the partition's end.
    NtfsBackup,
}

impl FoundBy {
    pub fn label(self) -> &'static str {
        match self {
            FoundBy::Table => crate::t!("in the partition table"),
            FoundBy::BackupGpt => crate::t!("in the backup GPT"),
            FoundBy::Header => crate::t!("filesystem header"),
            FoundBy::NtfsBackup => crate::t!("NTFS backup boot sector"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Found {
    /// Bytes from the start of the disk.
    pub start: u64,
    pub size: u64,
    pub probe: Option<Probe>,
    pub by: FoundBy,
    /// The size was not recorded by the filesystem and was estimated
    /// (up to the next partition or the end of the disk).
    pub size_guessed: bool,
    /// Already listed in the current, readable table.
    pub listed: bool,
    /// Original table entry (type, name, GUID), when known.
    pub entry: Option<partition::Entry>,
}

impl Found {
    pub fn end(&self) -> u64 {
        self.start + self.size
    }
    pub fn describe(&self) -> String {
        let fs = self.probe.as_ref().map_or(crate::t!("unknown contents").to_string(), |p| {
            let mut s = p.fs.label().to_string();
            if let Some(l) = &p.label {
                s.push_str(&format!(" \"{l}\""));
            }
            s
        });
        crate::tf!("{} {fs} at {} ({})",
            format!("{}{}", if self.size_guessed { "≈" } else { "" }, human(self.size)),
            human(self.start),
            self.by.label()
        )
    }
}

/// Shared state of a running scan. Poll it from the UI thread.
pub struct Scan {
    pub target: Target,
    pub total: u64,
    pub done: AtomicU64,
    pub found: Mutex<Vec<Found>>,
    /// The table as read before scanning.
    pub table: Mutex<Option<Table>>,
    pub cancel: AtomicBool,
    pub finished: AtomicBool,
    pub error: Mutex<Option<String>>,
    started: Instant,
}

impl Scan {
    pub fn fraction(&self) -> f64 {
        if self.total == 0 { 1.0 } else { self.done.load(Relaxed) as f64 / self.total as f64 }
    }
    pub fn is_finished(&self) -> bool {
        self.finished.load(Relaxed)
    }
    pub fn stop(&self) {
        self.cancel.store(true, Relaxed);
    }
    pub fn elapsed_secs(&self) -> u64 {
        self.started.elapsed().as_secs()
    }
}

/// Starts a read-only scan of a disk or disk image.
pub fn start(target: Target, skip_inside: bool) -> Arc<Scan> {
    let scan = Arc::new(Scan {
        total: target.size,
        target,
        done: AtomicU64::new(0),
        found: Mutex::new(Vec::new()),
        table: Mutex::new(None),
        cancel: AtomicBool::new(false),
        finished: AtomicBool::new(false),
        error: Mutex::new(None),
        started: Instant::now(),
    });
    let s = scan.clone();
    std::thread::spawn(move || {
        let r = (|| -> std::io::Result<()> {
            let table = partition::io::read_table(&s.target)?;
            *s.table.lock().unwrap() = Some(table.clone());
            let f = crate::rawio::open_read(&s.target.path)?;
            let found = search(&f, s.target.size, &table, skip_inside, &s.done, &s.cancel, |x| s.found.lock().unwrap().push(x.clone()));
            *s.found.lock().unwrap() = found;
            Ok(())
        })();
        if let Err(e) = r {
            *s.error.lock().unwrap() = Some(crate::rawio::denied(e).to_string());
        }
        s.finished.store(true, Relaxed);
    });
    scan
}

/// Candidate start offsets in ascending order: every MiB, plus the old
/// cylinder layout (sector 63 and cylinder starts) on 512-byte disks.
fn candidates(total: u64, sector: u64) -> impl Iterator<Item = u64> {
    let legacy = sector == 512 && total <= (2u64 << 40);
    let mut mib = (0..total / MIB).map(|i| i * MIB).peekable();
    let mut cyl = (0..if legacy { total / (CYL * 512) + 1 } else { 0 })
        .flat_map(|k| [k * CYL * 512, (k * CYL + 63) * 512])
        .filter(|&o| o > 0 && o % MIB != 0)
        .peekable();
    std::iter::from_fn(move || match (mib.peek(), cyl.peek()) {
        (Some(&a), Some(&b)) => {
            if a <= b { mib.next() } else { cyl.next() }
        }
        (Some(_), None) => mib.next(),
        (None, Some(_)) => cyl.next(),
        (None, None) => None,
    })
}

/// The scan itself, on any readable volume. `on_found` is called as
/// results appear; the full, cleaned-up list is returned.
pub fn search(
    vol: &(impl Volume + ?Sized),
    total: u64,
    table: &Table,
    skip_inside: bool,
    done: &AtomicU64,
    cancel: &AtomicBool,
    mut on_found: impl FnMut(&Found),
) -> Vec<Found> {
    let ss = table.sector;
    let mut found: Vec<Found> = Vec::new();
    // Partitions the table (or its backup) already lists.
    let damaged = table.read_only.is_some();
    for e in &table.entries {
        let start = e.start * ss;
        let f = Found {
            start,
            size: e.sectors() * ss,
            probe: fsprobe::probe(vol, start),
            by: if damaged && table.style == Some(Style::Gpt) { FoundBy::BackupGpt } else { FoundBy::Table },
            size_guessed: false,
            listed: !damaged,
            entry: Some(e.clone()),
        };
        on_found(&f);
        found.push(f);
    }

    // Partitions a readable table lists are intact: their insides hold
    // files (disk images, backups) whose headers would be false finds.
    let listed: Vec<(u64, u64)> = if damaged || !skip_inside {
        Vec::new()
    } else {
        table.entries.iter().map(|e| (e.start * ss, (e.end + 1) * ss)).collect()
    };
    let overlaps_listed = |a: u64, b: u64| listed.iter().any(|&(s, e)| a < e && s < b);
    let mut skip_until = 0u64;
    let mut sec = vec![0u8; ss as usize];
    for pos in candidates(total, ss) {
        if cancel.load(Relaxed) {
            break;
        }
        done.store(pos, Relaxed);
        if listed.iter().any(|&(s, e)| pos > s && pos < e) {
            continue;
        }
        // An NTFS backup boot sector right before this boundary means a
        // partition ended here; find its start from the recorded size.
        if pos >= ss && vol.read_at(pos - ss, &mut sec).is_ok() {
            let mut head = vec![0u8; fsprobe::HEAD];
            head[..sec.len()].copy_from_slice(&sec);
            if let Some(p) = fsprobe::probe_head(&head).filter(|p| p.fs == Fs::Ntfs)
                && let Some(size) = p.size
                && size <= pos
            {
                let start = pos - size;
                if !found.iter().any(|f| f.start == start) && !overlaps_listed(start, pos) && fsprobe::probe(vol, start).is_none_or(|q| q.fs != Fs::Ntfs) {
                    let f = Found { start, size, probe: Some(p), by: FoundBy::NtfsBackup, size_guessed: false, listed: false, entry: None };
                    on_found(&f);
                    found.push(f);
                }
            }
        }
        if pos < skip_until || found.iter().any(|f| f.start == pos) {
            continue;
        }
        let Some(p) = fsprobe::probe(vol, pos) else { continue };
        // A size that runs past the end of the disk means a stale or
        // foreign header; ignore it.
        if p.size.is_some_and(|s| s == 0 || pos + s > total + ss) {
            continue;
        }
        // A stale header overlapping a listed partition (e.g. left by an
        // older install just before the current one).
        if overlaps_listed(pos, pos + p.size.unwrap_or(ss)) {
            continue;
        }
        let f = Found { start: pos, size: p.size.unwrap_or(0), probe: Some(p), by: FoundBy::Header, size_guessed: false, listed: false, entry: None };
        if skip_inside && f.size > 0 {
            skip_until = pos + f.size;
        }
        on_found(&f);
        found.push(f);
    }
    done.store(total, Relaxed);

    // Whole-disk filesystem at 0 is not a lost partition.
    found.retain(|f| f.start > 0 || f.entry.is_some());
    found.sort_by_key(|f| (f.start, !f.listed));
    found.dedup_by_key(|f| f.start);
    // Sizes not recorded (LUKS, BitLocker…): up to the next find or the end.
    let last = table.last_usable.max(1) * ss + ss;
    for i in 0..found.len() {
        if found[i].size == 0 {
            let next = found.get(i + 1).map_or(last.min(total), |n| n.start);
            found[i].size = next.saturating_sub(found[i].start) / ss * ss;
            found[i].size_guessed = true;
        }
    }
    found.retain(|f| f.size > 0);
    // Filesystems often end a little before their partition did (FAT
    // rounds to clusters). A find on a 1 MiB boundary most likely had a
    // whole number of MiB: round up, never into the next find.
    for i in 0..found.len() {
        let f = &found[i];
        if f.start.is_multiple_of(MIB) && f.entry.is_none() && !f.size_guessed {
            let limit = found.get(i + 1).map_or(last.min(total), |n| n.start);
            let rounded = f.size.div_ceil(MIB) * MIB;
            if f.start + rounded <= limit {
                found[i].size = rounded;
            }
        }
    }
    found
}

/// Indices of a non-overlapping selection: listed partitions first, then
/// the others by start.
pub fn default_selection(found: &[Found]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..found.len()).collect();
    order.sort_by_key(|&i| (!found[i].listed, found[i].by == FoundBy::NtfsBackup, found[i].start));
    let mut chosen: Vec<usize> = Vec::new();
    for i in order {
        let f = &found[i];
        if chosen.iter().all(|&c| f.end() <= found[c].start || found[c].end() <= f.start) {
            chosen.push(i);
        }
    }
    chosen.sort_by_key(|&i| found[i].start);
    chosen
}

fn gpt_kind(label: &str) -> PartType {
    let k = KINDS.iter().find(|k| k.label == label).copied().expect("known kind");
    PartType::of(k, Style::Gpt).expect("GPT kind")
}

/// Partition type for a found filesystem on a table of `style`.
fn ptype_for(f: &Found, style: Style, first: bool) -> PartType {
    if let Some(e) = &f.entry {
        match (style, e.ptype) {
            (Style::Gpt, PartType::Gpt(_)) | (Style::Mbr, PartType::Mbr(_)) => return e.ptype,
            _ => {}
        }
    }
    let fs = f.probe.as_ref().map(|p| p.fs);
    match style {
        Style::Gpt => {
            // A small FAT partition at the start of a GPT disk is almost
            // always the EFI System Partition.
            if first && matches!(fs, Some(Fs::Fat32 | Fs::Fat16 | Fs::Fat12)) && f.size <= 1 << 30 {
                return gpt_kind(crate::t!("EFI System"));
            }
            gpt_kind(fs.map_or(crate::t!("Linux filesystem"), Fs::kind_label))
        }
        Style::Mbr => PartType::Mbr(match fs {
            Some(Fs::Ntfs | Fs::ExFat | Fs::BitLocker | Fs::Refs) => 0x07,
            Some(Fs::Fat32) => 0x0C,
            Some(Fs::Fat16) => 0x0E,
            Some(Fs::Fat12) => 0x01,
            Some(Fs::Swap) => 0x82,
            Some(Fs::Lvm) => 0x8E,
            _ => 0x83,
        }),
    }
}

/// The table style to rebuild with when the current one is unusable.
pub fn suggested_style(table: &Table, found: &[Found], chosen: &[usize]) -> Style {
    if let Some(s) = table.style {
        return s;
    }
    let legacy = chosen.iter().any(|&i| !found[i].start.is_multiple_of(MIB));
    let small = table.total_sectors <= u32::MAX as u64;
    if legacy && small { Style::Mbr } else { Style::Gpt }
}

/// Partition-editor operations that put the chosen finds back.
/// `mbr_sig` is the old MBR disk signature (kept when rebuilding MBR).
pub fn propose(table: &Table, found: &[Found], chosen: &[usize], style: Style, mbr_sig: [u8; 4]) -> Result<Vec<Op>, String> {
    let ss = table.sector;
    let usable = table.style == Some(style) && table.read_only.is_none();
    let mut ops = Vec::new();
    if !usable {
        let mut id = [0u8; 16];
        if table.style == Some(style) {
            id = table.disk_id;
        } else if style == Style::Mbr {
            id[..4].copy_from_slice(&mbr_sig);
        }
        ops.push(Op::RebuildTable { style, disk_id: id });
    }
    let first_start = chosen.iter().map(|&i| found[i].start).min();
    for &i in chosen {
        let f = found.get(i).ok_or(crate::t!("bad selection"))?;
        if usable && f.listed {
            continue;
        }
        if f.start % ss != 0 || f.size % ss != 0 {
            return Err(crate::tf!("{} is not on a sector boundary", f.describe()));
        }
        let (name, guid) = match (&f.entry, style) {
            (Some(e), Style::Gpt) => (e.name.clone(), e.guid),
            (None, Style::Gpt) => (f.probe.as_ref().and_then(|p| p.label.clone()).unwrap_or_default(), [0; 16]),
            _ => (String::new(), [0; 16]),
        };
        ops.push(Op::Recover {
            start: f.start / ss,
            end: f.end() / ss - 1,
            ptype: ptype_for(f, style, Some(f.start) == first_start),
            name,
            guid,
            label: f.probe.as_ref().map_or("unknown".into(), |p| p.fs.label().to_string()),
        });
    }
    if ops.iter().all(|o| matches!(o, Op::RebuildTable { .. })) && usable {
        return Err(crate::t!("nothing to restore: every chosen partition is already in the table").into());
    }
    Ok(ops)
}

/// Operations to restore the chosen finds on the disk or image at
/// `path`, after checking that a new table destroys nothing at sector 0.
/// Keeps the old MBR disk signature when rebuilding MBR.
pub fn restore_ops(path: &str, table: &Table, found: &[Found], chosen: &[usize], style: Style) -> Result<Vec<Op>, String> {
    let f = crate::rawio::open_read(path).map_err(|e| e.to_string())?;
    let rebuild = table.style != Some(style) || table.read_only.is_some();
    if rebuild && table.style.is_none() && !sector0_free(&f) {
        return Err(crate::t!("a filesystem starts at the very beginning of this disk; writing a partition table there would damage it").into());
    }
    let overlap = chosen.iter().enumerate().any(|(k, &a)| {
        chosen[k + 1..].iter().any(|&b| found[a].start < found[b].end() && found[b].start < found[a].end())
    });
    if overlap {
        return Err(crate::t!("the chosen partitions overlap: untick one of each overlapping pair").into());
    }
    let mut s0 = vec![0u8; 512];
    crate::rawio::read_exact_at(&f, &mut s0, 0).map_err(|e| e.to_string())?;
    propose(table, found, chosen, style, [s0[440], s0[441], s0[442], s0[443]])
}

/// True when nothing that looks like a filesystem starts at sector 0, so
/// a new table there destroys nothing.
pub fn sector0_free(vol: &(impl Volume + ?Sized)) -> bool {
    fsprobe::probe(vol, 0).is_none()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsprobe::tests::make;
    use crate::partition::{Editor, io};
    use std::path::PathBuf;

    fn image(name: &str, size: u64) -> PathBuf {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/losttest");
        std::fs::create_dir_all(&dir).unwrap();
        // Same value as the partition tests: tests run in parallel.
        let shared = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/ptest/backups");
        unsafe { std::env::set_var("DISKSCOPE_BACKUP_DIR", shared) };
        let p = dir.join(format!("lost-{name}-{}.img", std::process::id()));
        let f = std::fs::File::create(&p).unwrap();
        f.set_len(size).unwrap();
        p
    }

    fn write_at(p: &PathBuf, at: u64, data: &[u8]) {
        let f = std::fs::OpenOptions::new().write(true).open(p).unwrap();
        crate::rawio::write_all_at(&f, data, at).unwrap();
    }

    fn scan(p: &PathBuf) -> (Table, Vec<Found>) {
        let t = Target::image(p).unwrap();
        let table = io::read_table(&t).unwrap();
        let f = std::fs::File::open(p).unwrap();
        let found = search(&f, t.size, &table, true, &AtomicU64::new(0), &AtomicBool::new(false), |_| {});
        (table, found)
    }

    #[test]
    fn candidates_are_sorted_and_include_legacy() {
        let c: Vec<u64> = candidates(64 * MIB, 512).collect();
        assert!(c.windows(2).all(|w| w[0] < w[1]));
        assert!(c.contains(&(63 * 512)));
        assert!(c.contains(&(CYL * 512)));
        assert!(c.contains(&(5 * MIB)));
        assert!(candidates(64 * MIB, 4096).all(|o| o % MIB == 0));
    }

    /// A wiped table: filesystems at 1 MiB (FAT32), 101 MiB (NTFS) and
    /// an old-style partition at a cylinder boundary (ext4), plus an
    /// NTFS whose first sector is overwritten (only its backup survives).
    #[test]
    fn finds_and_restores_wiped_partitions() {
        let size = 400 * MIB;
        let p = image("wiped", size);
        write_at(&p, MIB, &make(Fs::Fat32, 100 * MIB));
        write_at(&p, 101 * MIB, &make(Fs::Ntfs, 100 * MIB));
        // ext4 at an old-style cylinder boundary after the NTFS (cylinder
        // starts inside the NTFS are skipped, not reported).
        let ext_at = (201 * MIB / (CYL * 512) + 1) * CYL * 512;
        assert_ne!(ext_at % MIB, 0);
        write_at(&p, ext_at, &make(Fs::Ext4, 40 * MIB));
        // NTFS with a destroyed first sector: only the backup at its end.
        let lost_start = 300 * MIB;
        let ntfs = make(Fs::Ntfs, 50 * MIB);
        write_at(&p, lost_start + 50 * MIB - 512, &ntfs[..512]);

        let (table, found) = scan(&p);
        assert_eq!(table.style, None);
        let starts: Vec<(u64, FoundBy)> = found.iter().map(|f| (f.start, f.by)).collect();
        assert!(starts.contains(&(MIB, FoundBy::Header)), "{starts:?}");
        assert!(starts.contains(&(101 * MIB, FoundBy::Header)), "{starts:?}");
        assert!(starts.contains(&(ext_at, FoundBy::Header)), "{starts:?}");
        assert!(starts.contains(&(lost_start, FoundBy::NtfsBackup)), "{starts:?}");
        assert_eq!(found.len(), 4, "nothing found inside the filesystems: {starts:?}");

        let chosen = default_selection(&found);
        assert_eq!(chosen.len(), 4);
        let style = suggested_style(&table, &found, &chosen);
        assert_eq!(style, Style::Mbr, "an unaligned old-style partition suggests MBR");
        let f = std::fs::File::open(&p).unwrap();
        assert!(sector0_free(&f));
        let ops = propose(&table, &found, &chosen, Style::Gpt, [1, 2, 3, 4]).unwrap();
        assert!(matches!(ops[0], Op::RebuildTable { style: Style::Gpt, .. }));

        // Write through the normal editor path and read it back.
        let mut ed = Editor::open(Target::image(&p).unwrap()).unwrap();
        for op in ops {
            ed.push(op).unwrap();
        }
        let plan = ed.plan();
        assert!(plan.ok(), "{:?}", plan.blockers);
        io::apply(&plan).unwrap();
        let (t2, found2) = scan(&p);
        assert_eq!(t2.style, Some(Style::Gpt));
        assert_eq!(t2.entries.len(), 4);
        let efi = t2.entries.iter().find(|e| e.start * 512 == MIB).unwrap();
        assert_eq!(efi.ptype.label(), "EFI System");
        assert!(found2.iter().all(|f| f.listed), "all found partitions are now listed");
        // The filesystems were not touched.
        let mut b = vec![0u8; 4096];
        f.read_at(101 * MIB, &mut b).unwrap();
        assert_eq!(&b[3..11], b"NTFS    ");
        std::fs::remove_file(&p).unwrap();
    }

    #[test]
    fn rebuilds_mbr_keeping_the_signature() {
        let size = 64 * MIB;
        let p = image("mbr", size);
        write_at(&p, MIB, &make(Fs::Ntfs, 30 * MIB));
        // Old MBR: boot code and signature survive, entries wiped.
        let mut s0 = vec![0u8; 512];
        s0[440..444].copy_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF]);
        write_at(&p, 0, &s0);
        let (table, found) = scan(&p);
        assert_eq!(found.len(), 1);
        let ops = propose(&table, &found, &[0], Style::Mbr, [0xDE, 0xAD, 0xBE, 0xEF]).unwrap();
        let mut ed = Editor::open(Target::image(&p).unwrap()).unwrap();
        for op in ops {
            ed.push(op).unwrap();
        }
        io::apply(&ed.plan()).unwrap();
        let t = io::read_table(&Target::image(&p).unwrap()).unwrap();
        assert_eq!(t.style, Some(Style::Mbr));
        assert_eq!(&t.disk_id[..4], &[0xDE, 0xAD, 0xBE, 0xEF]);
        assert_eq!(t.entries[0].ptype, PartType::Mbr(0x07));
        assert_eq!(t.entries[0].start, 2048);
        std::fs::remove_file(&p).unwrap();
    }

    /// A healthy disk: headers inside or overlapping listed partitions
    /// (disk images stored as files, leftovers of an older install) are
    /// not offered. Found on a real disk by the self-test.
    #[test]
    fn ignores_headers_inside_listed_partitions() {
        let size = 128 * MIB;
        let p = image("inside", size);
        let mut ed = Editor::open(Target::image(&p).unwrap()).unwrap();
        ed.push(Op::NewTable(Style::Gpt)).unwrap();
        let k = *KINDS.iter().find(|k| k.label == "Linux filesystem").unwrap();
        ed.push(Op::Create { start: 4096, sectors: 100 * 2048, kind: k, name: String::new() }).unwrap();
        io::apply(&ed.plan()).unwrap();
        write_at(&p, 2 * MIB, &make(Fs::Ext4, 100 * MIB));
        // A stale FAT32 at 1 MiB overlapping the partition at 2 MiB.
        write_at(&p, MIB, &make(Fs::Fat32, 50 * MIB));
        // Files inside the ext4: an NTFS image and an NTFS backup sector.
        write_at(&p, 40 * MIB, &make(Fs::Ntfs, 10 * MIB));
        write_at(&p, 70 * MIB - 512, &make(Fs::Ntfs, 10 * MIB)[..512]);
        // A really missing partition after the listed one.
        write_at(&p, 110 * MIB, &make(Fs::Ext4, 10 * MIB));
        let (table, found) = scan(&p);
        assert_eq!(table.entries.len(), 1);
        let got: Vec<(u64, bool)> = found.iter().map(|f| (f.start, f.listed)).collect();
        assert_eq!(got, vec![(2 * MIB, true), (110 * MIB, false)]);
        // A deep scan still sees everything.
        let f = std::fs::File::open(&p).unwrap();
        let deep = search(&f, size, &table, false, &AtomicU64::new(0), &AtomicBool::new(false), |_| {});
        assert!(deep.iter().any(|x| x.start == 40 * MIB) && deep.iter().any(|x| x.start == MIB));
        std::fs::remove_file(&p).unwrap();
    }

    #[test]
    fn listed_partitions_are_not_restored_twice() {
        let size = 64 * MIB;
        let p = image("listed", size);
        let mut ed = Editor::open(Target::image(&p).unwrap()).unwrap();
        ed.push(Op::NewTable(Style::Gpt)).unwrap();
        let free = ed.current.free()[0];
        let k = *KINDS.iter().find(|k| k.label == "Linux filesystem").unwrap();
        ed.push(ed.current.create_op(free, "20M", k, "").unwrap()).unwrap();
        io::apply(&ed.plan()).unwrap();
        write_at(&p, MIB, &make(Fs::Ext4, 20 * MIB));
        // A second, unlisted filesystem after it.
        write_at(&p, 30 * MIB, &make(Fs::Ext4, 10 * MIB));
        let (table, found) = scan(&p);
        assert_eq!(found.len(), 2);
        assert!(found[0].listed && !found[1].listed);
        let chosen = default_selection(&found);
        let ops = propose(&table, &found, &chosen, Style::Gpt, [0; 4]).unwrap();
        assert_eq!(ops.len(), 1, "only the missing one: {ops:?}");
        assert!(propose(&table, &found, &[0], Style::Gpt, [0; 4]).is_err());
        std::fs::remove_file(&p).unwrap();
    }
}

/// Scans a real disk image: `DISKSCOPE_LOST_IMAGE=path cargo test -- --ignored real_image`.
#[cfg(test)]
#[test]
#[ignore]
fn real_image() {
    let p = std::path::PathBuf::from(std::env::var("DISKSCOPE_LOST_IMAGE").expect("set DISKSCOPE_LOST_IMAGE"));
    let t = Target::image(&p).unwrap();
    let table = partition::io::read_table(&t).unwrap();
    let f = std::fs::File::open(&p).unwrap();
    let found = search(&f, t.size, &table, true, &AtomicU64::new(0), &AtomicBool::new(false), |_| {});
    for x in &found {
        eprintln!("{}", x.describe());
    }
    let chosen = default_selection(&found);
    let ops = propose(&table, &found, &chosen, suggested_style(&table, &found, &chosen), [0; 4]).unwrap();
    for op in &ops {
        eprintln!("{}", op.describe(&table));
    }
    if std::env::var_os("DISKSCOPE_LOST_APPLY").is_some() {
        let mut ed = partition::Editor::open(t).unwrap();
        for op in ops {
            ed.push(op).unwrap();
        }
        partition::io::apply(&ed.plan()).unwrap();
        eprintln!("written");
    }
}
