//! Copying a whole drive onto another drive ("cloning"), or restoring a
//! disk image onto one.
//!
//! Partitions keep their exact position, so every byte goes to the same
//! offset on the new drive. Only the partition table is written fresh for
//! the new drive's size (GPT keeps its backup copy at the very end).
//!
//! What is copied: the area before the first partition (boot code, the
//! table) and, per partition, the space its filesystem uses (NTFS, FAT,
//! exFAT and ext2/3/4 report this) or else the whole partition. The first
//! and last MiB of every partition are always copied, so no stale
//! filesystem signature of the new drive's old contents survives where
//! tools look for one.
//!
//! The order is chosen so a half-finished copy never looks usable:
//!
//! 1. the new drive's partition table areas (first and last MiB) are
//!    zeroed, so the OS drops its old partitions;
//! 2. the used areas are copied the way imaging does it (blocks first,
//!    bad areas skipped, then re-read per sector, then retried);
//! 3. sectors that stayed unreadable are written as zeros, never left
//!    holding the new drive's old data;
//! 4. everything written is read back from the drive (bypassing the
//!    cache) and compared;
//! 5. only then are the boot area and the partition table written, read
//!    back, and the OS asked to pick them up.
//!
//! Stopped or failed before step 5, the new drive has no partition table.

use crate::drives::Disk;
use crate::fsprobe::{self, Fs};
use crate::imaging::{BLOCK, RangeMap, St};
use crate::partition::io::{Window, parse, render, same};
use crate::partition::{MIB, PartType, Style, Table, guid_bytes, usable_range};
use crate::rawio::{AlignedBuf, Slice, Volume};
use crate::smart::Status;
use crate::units::human;
use std::fs::File;
use std::hash::Hasher;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

/// Flush the new drive this often, so a write error shows up near where
/// it happened rather than at the very end.
const FLUSH_EVERY: u64 = 1 << 30;

// ------------------------------------------------------------------ sides

/// A drive or image file, as source or destination.
#[derive(Debug, Clone)]
pub struct Side {
    pub path: String,
    pub label: String,
    pub size: u64,
    pub sector: u64,
    /// `None` for image files.
    pub disk: Option<Disk>,
}

impl Side {
    pub fn disk(d: &Disk) -> Side {
        Side {
            path: d.path.clone(),
            label: format!("{} {} ({})", d.name, d.model.trim(), human(d.size)),
            size: d.size,
            sector: d.logical_sector.max(512) as u64,
            disk: Some(d.clone()),
        }
    }

    /// An image file (made with Image disk), treated as a disk with
    /// 512-byte sectors.
    pub fn image(path: &Path) -> io::Result<Side> {
        let meta = std::fs::metadata(path)?;
        if !meta.is_file() {
            return Err(io::Error::other(crate::t!("not a regular file")));
        }
        Ok(Side {
            path: path.display().to_string(),
            label: crate::tf!("image {}", path.file_name().unwrap_or_default().to_string_lossy()),
            size: meta.len() / 512 * 512,
            sector: 512,
            disk: None,
        })
    }

    fn name(&self) -> String {
        match &self.disk {
            Some(d) if !d.model.trim().is_empty() => d.model.trim().to_string(),
            Some(d) => d.name.clone(),
            None => self.label.clone(),
        }
    }
}

// ------------------------------------------------------------------ plan

/// How one partition is copied.
#[derive(Debug, Clone)]
pub struct PartPlan {
    pub number: u32,
    /// Byte offset and length on both drives.
    pub start: u64,
    pub len: u64,
    pub fs: Option<Fs>,
    /// Bytes that will be copied.
    pub copy: u64,
    /// "used space only (NTFS)" or why it is copied whole.
    pub how: String,
}

/// The dry run.
#[derive(Debug, Clone)]
pub struct Plan {
    pub source: Side,
    pub dest: Side,
    /// The source's table, and the one written to the new drive.
    pub table: Table,
    pub dest_table: Table,
    pub parts: Vec<PartPlan>,
    /// `[0, head)` (boot code and table area) is copied last.
    pub head: u64,
    /// Byte ranges copied before the head, sorted and merged.
    pub areas: Vec<(u64, u64)>,
    pub copy_bytes: u64,
    /// The last partition is made larger: (number, old bytes, new bytes).
    pub grow: Option<(u32, u64, u64)>,
    /// Unallocated space left at the end of the new drive.
    pub spare: u64,
    pub problems: Vec<String>,
    pub warnings: Vec<String>,
    /// What to do afterwards.
    pub after: Vec<String>,
}

impl Plan {
    pub fn ok(&self) -> bool {
        self.problems.is_empty()
    }

    /// The model (or file name) to type to confirm.
    pub fn confirm_text(&self) -> String {
        self.dest.name()
    }

    /// Plain lines for `theme::plan`: steps, then "! caution" and "✗ problem".
    pub fn describe(&self) -> String {
        let mut s = crate::tf!("Copy {}\n  onto {}\n", self.source.label, self.dest.label);
        match self.table.style {
            Some(st) => s.push_str(&crate::tf!("Partition table: {}, {} partition(s), written fresh for the new drive's size\n",
                st.label(),
                self.table.entries.len()
            )),
            None => s.push_str(crate::t!("No partition table: the filesystem fills the drive and is copied as it is\n")),
        }
        for p in &self.parts {
            let fs = p.fs.map_or("unknown".to_string(), |f| f.label().to_string());
            s.push_str(&format!("  #{} {} {}: {} ({})\n", p.number, human(p.len), fs, human(p.copy), p.how));
        }
        s.push_str(&crate::tf!("In all: {} to copy. Unreadable spots are retried, then written as zeros.\n", human(self.copy_bytes)));
        if let Some((n, old, new)) = self.grow {
            s.push_str(&crate::tf!("Partition #{n} grows from {} to {} (its filesystem is extended afterwards, see below)\n", human(old), human(new)));
        } else if self.spare >= MIB * 16 {
            s.push_str(&crate::tf!("{} stays unallocated at the end of the new drive\n", human(self.spare)));
        }
        s.push_str(crate::t!("Then everything written is read back from the new drive and compared."));
        for w in &self.warnings {
            s.push_str(&format!("\n! {w}"));
        }
        for p in &self.problems {
            s.push_str(&format!("\n✗ {p}"));
        }
        s
    }
}

/// Health as the app knows it, for the checks.
#[derive(Debug, Clone, Copy, Default)]
pub struct Health {
    pub source: Option<Status>,
    pub dest: Option<Status>,
}

/// GPT partition types that must not be grown into the free space.
const NO_GROW_GPT: [&str; 4] = [
    "DE94BBA4-06D1-4D40-A16A-BFD50179D6AC", // Windows recovery
    "C12A7328-F81F-11D2-BA4B-00A0C93EC93B", // EFI system
    "E3C9E316-0B5C-4DB8-817D-F92DF00215AE", // Microsoft reserved
    "0657FD6D-A4AB-43C4-84E5-0933C84B4F4F", // Linux swap
];
/// MBR: recovery/hidden, EFI, swap, extended.
const NO_GROW_MBR: [u8; 6] = [0x27, 0xEF, 0x82, 0x05, 0x0F, 0x85];
const EXTENDED: [u8; 3] = [0x05, 0x0F, 0x85];

/// Builds the dry run. Reads the source's table and filesystem bitmaps
/// (a few seconds on a large NTFS volume); writes nothing.
pub fn plan(source: &Side, dest: &Side, grow: bool, health: Health) -> Plan {
    match crate::rawio::open_read(&source.path) {
        Ok(f) => plan_from(&f, source, dest, grow, health),
        Err(e) => {
            let mut p = plan_from(&[0u8; 0][..], source, dest, grow, health);
            p.problems = vec![crate::tf!("{} can't be read: {e}", source.label)];
            p
        }
    }
}

/// The plan with the source already open (tests pass a faulty one).
pub fn plan_from(src: &(impl Volume + ?Sized), source: &Side, dest: &Side, grow: bool, health: Health) -> Plan {
    let mut p = Plan {
        source: source.clone(),
        dest: dest.clone(),
        table: Table::blank(None, source.sector, source.size / source.sector),
        dest_table: Table::blank(None, dest.sector, dest.size / dest.sector),
        parts: vec![],
        head: 0,
        areas: vec![],
        copy_bytes: 0,
        grow: None,
        spare: 0,
        problems: vec![],
        warnings: vec![],
        after: vec![],
    };
    checks(&mut p, health);
    if p.problems.iter().any(|x| x.starts_with("same")) {
        return p;
    }
    if let Err(e) = layout(&mut p, src, grow) {
        p.problems.push(e);
    }
    p
}

fn checks(p: &mut Plan, health: Health) {
    let (s, d) = (&p.source, &p.dest);
    if s.path == d.path {
        p.problems.push(crate::t!("same drive: pick a different drive to copy onto").into());
        return;
    }
    if let (Some(sd), Some(dd)) = (&s.disk, &d.disk)
        && sd.name == dd.name
    {
        p.problems.push(crate::t!("same drive: pick a different drive to copy onto").into());
        return;
    }
    if s.sector != d.sector {
        p.problems.push(crate::tf!("the drives use different sector sizes ({} and {} bytes): partitions would land in the wrong place. A copy between them needs a file-by-file backup instead.",
            s.sector, d.sector
        ));
    }
    if let Some(sd) = &s.disk
        && sd.is_system
    {
        p.problems.push(crate::tf!("{} is running the operating system right now, so it keeps changing while it is copied. Copying the running system is not supported yet; start the computer from another drive (a live USB) and copy it from there.",
            sd.name
        ));
    }
    if let Some(dd) = &d.disk {
        if dd.is_system {
            p.problems.push(crate::tf!("{} holds the running operating system: it can't be copied onto", dd.name));
        }
        for x in &dd.partitions {
            if let Some(m) = &x.mount {
                if cfg!(windows) {
                    p.warnings.push(crate::tf!("{m} on the new drive is taken offline for the copy: close any programs using it"));
                } else {
                    p.problems.push(crate::tf!("{} on the new drive is mounted at {m}: unmount it first", x.name));
                }
            }
        }
        for u in crate::partition::safety::in_use(dd) {
            p.problems.push(crate::tf!("on the new drive, {u}"));
        }
        let parts: Vec<String> = dd
            .partitions
            .iter()
            .map(|x| {
                let mut t = format!("{} {}", x.name, human(x.size));
                if let Some(fs) = &x.fs {
                    t.push_str(&format!(" {fs}"));
                }
                if let (Some(tot), Some(free)) = (x.fs_total, x.fs_free) {
                    t.push_str(&crate::tf!(" ({} of files)", human(tot.saturating_sub(free))));
                }
                t
            })
            .collect();
        if !parts.is_empty() {
            p.warnings.push(crate::tf!("Everything on {} is erased: {}", d.name(), parts.join(", ")));
        }
    }
    if let Some(sd) = &s.disk {
        let mounted: Vec<String> = sd.partitions.iter().filter_map(|x| x.mount.clone()).collect();
        if !mounted.is_empty() && !sd.is_system {
            p.warnings.push(crate::tf!("{} is in use ({}). Files changed during the copy can come out damaged on the new drive: {}",
                s.name(),
                mounted.join(", "),
                if cfg!(windows) { crate::t!("close programs that use it and don't save files to it meanwhile") } else { crate::t!("unmount it first if you can") }
            ));
        }
    }
    match health.dest {
        Some(Status::Failing) => p.problems.push(crate::tf!("{} reports that it is failing: copying onto it would put your data on a dying drive", d.name())),
        Some(Status::Warning) => p.warnings.push(crate::tf!("{} reports a health warning: check it (Health tab) before trusting it with a copy", d.name())),
        _ => {}
    }
    if matches!(health.source, Some(Status::Failing | Status::Warning)) {
        p.warnings.push(crate::tf!("{} reports health problems. Copy it now and don't run other tests on it first: every hour of use can cost data. Unreadable spots are retried and reported.",
            s.name()
        ));
    }
    if (s.disk.is_some() || d.disk.is_some()) && crate::is_elevated() == Some(false) {
        p.problems.push(crate::tf!("reading and writing whole drives needs admin rights ({})", crate::elevate_hint()));
    }
}

/// Reads the source's table and decides what to copy.
fn layout(p: &mut Plan, src: &(impl Volume + ?Sized), grow: bool) -> Result<(), String> {
    let (ss, src_total, dst_total) = (p.source.sector, p.source.size / p.source.sector, p.dest.size / p.dest.sector);
    if src_total < 2 {
        return Err(crate::t!("the source is empty").into());
    }
    let w = read_window(src, p.source.size).map_err(|e| crate::tf!("the start of {} can't be read: {e}", p.source.name()))?;
    let t = parse(&w, ss);
    if let Some(why) = &t.read_only {
        let resized = why.contains("does not end at the end of the disk");
        let extended = why.contains("extended");
        let whole_fs = t.style.is_none() && why.contains("not a partition table");
        if !(resized || extended || whole_fs) {
            return Err(crate::tf!("the source's partition table can't be used ({why}). Use Image disk to copy it sector by sector instead."));
        }
    }
    let mut parts: Vec<(u32, u64, u64, Option<u8>)> = t.entries.iter().map(|e| (e.number, e.start * ss, e.sectors() * ss, mbr_id(&e.ptype))).collect();
    parts.sort_by_key(|x| x.1);
    p.head = match parts.first() {
        Some(&(_, start, _, _)) => start.min(p.source.size),
        None => MIB.min(p.source.size),
    };
    if t.style.is_none() {
        // A filesystem on the whole drive (no table): one "partition".
        parts = vec![(1, 0, p.source.size, None)];
        p.head = MIB.min(p.source.size);
    }

    // Does it fit? Partitions keep their place, so the last one's end
    // counts, not the source's size.
    let need_end = parts.iter().map(|x| x.1 + x.2).max().unwrap_or(p.head);
    let mut dt = Table { total_sectors: dst_total, read_only: None, ..t.clone() };
    if let Some(style) = t.style {
        let (first, last) = usable_range(Some(style), ss, dst_total);
        dt.first_usable = first;
        dt.last_usable = last;
        let max_end = t.entries.iter().map(|e| e.end).max().unwrap_or(0);
        if dst_total == 0 || max_end > last {
            return Err(crate::tf!("{} is too small: the partitions reach {}, and it has room up to {}. Shrinking partitions isn't supported yet.",
                p.dest.name(),
                human((max_end + 1) * ss),
                human((last + 1).min(dst_total) * ss)
            ));
        }
    } else if p.dest.size < need_end {
        return Err(crate::tf!("{} is too small: the filesystem needs {}, it has {}", p.dest.name(), human(need_end), human(p.dest.size)));
    }

    // Growing the last partition into the extra room.
    if let Some(last) = dt.entries.iter().max_by_key(|e| e.end).cloned()
        && let Some(style) = t.style
    {
        let align = (MIB / ss).max(1);
        let limit = match style {
            Style::Gpt => dt.last_usable,
            Style::Mbr => (dst_total - 1).min(u32::MAX as u64),
        };
        let new_end = ((limit + 1) / align * align).saturating_sub(1);
        let blocked = match last.ptype {
            PartType::Gpt(g) => NO_GROW_GPT.iter().any(|s| guid_bytes(s) == g),
            PartType::Mbr(id) => NO_GROW_MBR.contains(&id),
        };
        let fs = fsprobe::probe(src, last.start * ss).map(|x| x.fs);
        let extra = new_end.saturating_sub(last.end) * ss;
        p.spare = (dst_total.saturating_sub(last.end + 1) * ss).saturating_sub(if style == Style::Gpt { 34 * ss } else { 0 });
        if extra >= 16 * MIB {
            let growable = matches!(fs, Some(Fs::Ntfs | Fs::Ext2 | Fs::Ext3 | Fs::Ext4 | Fs::Btrfs | Fs::Xfs | Fs::ExFat));
            if grow && growable && !blocked {
                let e = dt.entries.iter_mut().find(|e| e.number == last.number).unwrap();
                p.grow = Some((last.number, last.sectors() * ss, (new_end - last.start + 1) * ss));
                e.end = new_end;
                p.spare = 0;
                p.after.push(match fs {
                    Some(Fs::Ntfs) => crate::tf!("Partition #{} is larger now, but its NTFS volume still has the old size. In Windows: open Disk Management, right-click the volume, choose Extend Volume (takes seconds, keeps files).",
                        last.number
                    ),
                    Some(Fs::Ext2 | Fs::Ext3 | Fs::Ext4) => crate::tf!("Partition #{} is larger now; grow its ext4 filesystem to match: sudo resize2fs /dev/<new drive's partition {}> (works while mounted).",
                        last.number, last.number
                    ),
                    Some(Fs::Btrfs) => crate::t!("The last partition is larger now; grow Btrfs with: sudo btrfs filesystem resize max <mount point>.").into(),
                    Some(Fs::Xfs) => crate::t!("The last partition is larger now; grow XFS with: sudo xfs_growfs <mount point>.").into(),
                    _ => crate::t!("The last partition is larger now; its filesystem still has the old size until it is extended.").into(),
                });
            } else if grow && blocked {
                p.after.push(crate::tf!("The last partition (#{}) is a system or recovery partition, so the extra {} was left unallocated. Create a new partition there, or extend the partition before it with a partition tool that can move the recovery partition.",
                    last.number,
                    human(extra)
                ));
            } else if grow && !growable {
                p.after.push(crate::tf!("The last partition's filesystem can't be extended afterwards, so the extra {} was left unallocated.", human(extra)));
            }
        }
    }
    p.dest_table = dt;
    p.table = t;

    // What to copy per partition.
    let mut areas: Vec<(u64, u64)> = vec![(0, p.head)];
    let mut encrypted = false;
    for &(number, start, len, id) in &parts {
        let vol = Slice { inner: src, offset: start, len };
        let probe = fsprobe::probe(&vol, 0);
        let fs = probe.as_ref().map(|x| x.fs);
        let (ranges, how) = if id.is_some_and(|i| EXTENDED.contains(&i)) {
            (vec![(0, len)], crate::t!("whole: holds the logical partitions").to_string())
        } else {
            used_ranges(&vol, fs, len)
        };
        if fs.is_some_and(Fs::is_encrypted) {
            encrypted = true;
        }
        let mut copy = 0;
        for (a, l) in ranges.iter().copied().chain([(0, MIB.min(len)), (len - MIB.min(len), MIB.min(len))]) {
            areas.push((start + a, l));
        }
        for &(_, l) in &merge(ranges.iter().copied().chain([(0, MIB.min(len)), (len - MIB.min(len), MIB.min(len))]).collect()) {
            copy += l;
        }
        p.parts.push(PartPlan { number, start, len, fs, copy, how });
    }
    p.areas = merge(areas);
    p.copy_bytes = p.areas.iter().map(|a| a.1).sum();
    // The head goes last; drop it from the main list.
    p.areas = subtract(&p.areas, 0, p.head);
    if encrypted {
        p.after.push(crate::t!("Encrypted partitions are copied as they are (still encrypted). Windows may ask for the BitLocker recovery key the first time it starts from the new drive: have it ready (aka.ms/myrecoverykey).").into());
    }
    p.after.push(
        crate::t!("Before starting from the new drive, unplug the old one. Two drives with the same contents confuse both Windows and Linux (they share IDs). If Windows shows the new drive as \"Offline (signature collision)\", don't set it online: shut down and unplug the old drive instead.")
            .into(),
    );
    Ok(())
}

fn mbr_id(t: &PartType) -> Option<u8> {
    match t {
        PartType::Mbr(id) => Some(*id),
        PartType::Gpt(_) => None,
    }
}

/// Used ranges of one partition, relative to its start, and how they were found.
fn used_ranges(vol: &(impl Volume + ?Sized), fs: Option<Fs>, len: u64) -> (Vec<(u64, u64)>, String) {
    let whole = |why: &str| (vec![(0, len)], crate::tf!("whole: {why}"));
    match fs {
        Some(Fs::Ntfs | Fs::Fat12 | Fs::Fat16 | Fs::Fat32 | Fs::ExFat) => match crate::recover::used_space(vol) {
            Ok(u) => (u.ranges(len), crate::t!("used space only").into()),
            Err(e) => whole(&crate::tf!("its allocation map can't be read ({e})")),
        },
        Some(Fs::Ext2 | Fs::Ext3 | Fs::Ext4) => match ext_used(vol, len) {
            Ok(r) => (r, crate::t!("used space only").into()),
            Err(e) => whole(&e),
        },
        Some(f) if f.is_encrypted() => whole(crate::t!("encrypted, its free space can't be told apart")),
        Some(f) => whole(&crate::tf!("{} free space isn't read", f.label())),
        None => whole(crate::t!("no filesystem recognised")),
    }
}

/// Sorted, merged, non-empty ranges.
pub(crate) fn merge(mut v: Vec<(u64, u64)>) -> Vec<(u64, u64)> {
    v.retain(|r| r.1 > 0);
    v.sort_by_key(|r| r.0);
    let mut out: Vec<(u64, u64)> = Vec::with_capacity(v.len());
    for (a, l) in v {
        match out.last_mut() {
            Some(o) if o.0 + o.1 >= a => o.1 = o.1.max(a + l - o.0),
            _ => out.push((a, l)),
        }
    }
    out
}

/// `v` without `[a, a + len)`.
fn subtract(v: &[(u64, u64)], a: u64, len: u64) -> Vec<(u64, u64)> {
    let b = a + len;
    let mut out = Vec::new();
    for &(s, l) in v {
        let e = s + l;
        if e <= a || s >= b {
            out.push((s, l));
            continue;
        }
        if s < a {
            out.push((s, a - s));
        }
        if e > b {
            out.push((b, e - b));
        }
    }
    out
}

// ------------------------------------------------------------------ ext

/// Blocks in use by an ext2/3/4 filesystem, from its block bitmaps, as
/// byte ranges. Anything unusual makes it give up (the partition is then
/// copied whole), and groups whose bitmap is not initialised count as
/// fully used.
pub fn ext_used(vol: &(impl Volume + ?Sized), len: u64) -> Result<Vec<(u64, u64)>, String> {
    let mut sb = [0u8; 1024];
    vol.read_at(1024, &mut sb).map_err(|e| crate::tf!("superblock unreadable ({e})"))?;
    let u16_ = |o: usize| u16::from_le_bytes([sb[o], sb[o + 1]]) as u64;
    let u32_ = |o: usize| u32::from_le_bytes(sb[o..o + 4].try_into().unwrap()) as u64;
    if u16_(0x38) != 0xEF53 {
        return Err(crate::t!("not an ext filesystem").into());
    }
    let log = u32_(0x18);
    if log > 6 {
        return Err(crate::t!("unusual block size").into());
    }
    let block = 1024u64 << log;
    let (incompat, ro) = (u32_(0x60), u32_(0x64));
    const INCOMPAT_META_BG: u64 = 0x10;
    const INCOMPAT_64BIT: u64 = 0x80;
    const RO_GDT_CSUM: u64 = 0x10;
    const RO_BIGALLOC: u64 = 0x200;
    const RO_METADATA_CSUM: u64 = 0x400;
    if incompat & INCOMPAT_META_BG != 0 {
        return Err(crate::t!("meta_bg layout, its map isn't read").into());
    }
    if ro & RO_BIGALLOC != 0 {
        return Err(crate::t!("bigalloc layout, its map isn't read").into());
    }
    let mut blocks = u32_(0x04);
    let desc = if incompat & INCOMPAT_64BIT != 0 {
        blocks |= u32_(0x150) << 32;
        u16_(0xFE).max(64)
    } else {
        32
    };
    let first = u32_(0x14);
    let per_group = u32_(0x20);
    if per_group == 0 || per_group > block * 8 || blocks == 0 || desc > 1024 {
        return Err(crate::t!("damaged superblock").into());
    }
    if blocks.saturating_mul(block) > len {
        return Err(crate::t!("the filesystem is larger than its partition").into());
    }
    let uninit_valid = ro & (RO_GDT_CSUM | RO_METADATA_CSUM) != 0;
    let groups = (blocks - first).div_ceil(per_group);
    let gdt_len = groups * desc;
    if gdt_len > 256 << 20 {
        return Err(crate::t!("too many block groups").into());
    }
    let mut gdt = vec![0u8; gdt_len as usize];
    vol.read_at((first + 1) * block, &mut gdt).map_err(|e| crate::tf!("group descriptors unreadable ({e})"))?;

    let mut out: Vec<(u64, u64)> = Vec::new();
    let mut push = |a: u64, b: u64| {
        let (a, b) = (a * block, b.min(blocks) * block);
        if a >= b {
            return;
        }
        match out.last_mut() {
            Some(l) if l.0 + l.1 >= a => l.1 = l.1.max(b - l.0),
            _ => out.push((a, b - a)),
        }
    };
    push(0, first); // boot block area before the first group (1 KiB blocks)
    let mut bm = vec![0u8; block as usize];
    for g in 0..groups {
        let d = &gdt[(g * desc) as usize..((g + 1) * desc) as usize];
        let lo = u32::from_le_bytes(d[0..4].try_into().unwrap()) as u64;
        let hi = if desc >= 64 { u32::from_le_bytes(d[0x20..0x24].try_into().unwrap()) as u64 } else { 0 };
        let flags = u16::from_le_bytes([d[0x12], d[0x13]]);
        let g0 = first + g * per_group;
        let n = per_group.min(blocks - g0);
        const BLOCK_UNINIT: u16 = 0x2;
        if uninit_valid && flags & BLOCK_UNINIT != 0 {
            push(g0, g0 + n); // not initialised: count it all
            continue;
        }
        let at = lo | (hi << 32);
        if at == 0 || at >= blocks {
            return Err(crate::tf!("group {g}'s bitmap points outside the filesystem"));
        }
        vol.read_at(at * block, &mut bm).map_err(|e| crate::tf!("a block bitmap is unreadable ({e})"))?;
        let mut run: Option<u64> = None;
        for i in 0..n {
            let used = bm[(i / 8) as usize] & (1 << (i % 8)) != 0;
            match (used, run) {
                (true, None) => run = Some(i),
                (false, Some(r)) => {
                    push(g0 + r, g0 + i);
                    run = None;
                }
                _ => {}
            }
        }
        if let Some(r) = run {
            push(g0 + r, g0 + n);
        }
    }
    Ok(out)
}

// ------------------------------------------------------------------ job

pub const PHASES: [&str; 9] = [
    "Starting",
    "Clearing the new drive's partition table",
    "Copying",
    "Copying skipped areas",
    "Re-reading failed blocks per sector",
    "Retrying unreadable sectors",
    "Checking the copy",
    "Writing the partition table",
    "Done",
];

/// An area of the source that could not be read; zeros on the new drive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadArea {
    pub start: u64,
    pub len: u64,
    /// "partition #2" or "boot area".
    pub place: String,
}

#[derive(Debug, Clone)]
pub enum Outcome {
    /// Copied and checked. `reload` is the OS's answer to "re-read the
    /// partition table" (`None` for image files).
    Done { bad: Vec<BadArea>, reload: Option<Result<(), String>> },
    /// Stopped by the user.
    Stopped { state: String },
    Failed { error: String, state: String },
}

impl Outcome {
    pub fn done(&self) -> bool {
        matches!(self, Outcome::Done { .. })
    }
}

/// The new drive as the copy sees it (a test can make one that fails).
pub trait Dest: Sync {
    fn write_at(&self, off: u64, buf: &[u8]) -> io::Result<()>;
    /// Reads back what is on the drive (not a cached copy).
    fn read_back(&self, off: u64, buf: &mut [u8]) -> io::Result<()>;
    fn flush(&self) -> io::Result<()>;
    /// Asks the OS to re-read the partition table (`None`: not a drive).
    fn reload(&self) -> Option<Result<(), String>>;
    fn present(&self) -> bool;
}

/// A running (or finished) copy. Poll it from the UI thread.
pub struct Job {
    pub plan: Plan,
    pub phase: AtomicU8,
    /// Bytes of `plan.copy_bytes` handled (copied or found unreadable).
    pub copied: AtomicU64,
    pub verified: AtomicU64,
    pub verify_total: AtomicU64,
    pub unreadable: AtomicU64,
    pub read_errors: AtomicU64,
    cancel: AtomicBool,
    finished: AtomicBool,
    pub outcome: Mutex<Option<Outcome>>,
    started: Instant,
    ended: Mutex<Option<Instant>>,
    map: Mutex<RangeMap>,
}

impl Job {
    fn new(plan: Plan) -> Job {
        Job {
            map: Mutex::new(RangeMap::new(plan.source.size)),
            plan,
            phase: AtomicU8::new(0),
            copied: AtomicU64::new(0),
            verified: AtomicU64::new(0),
            verify_total: AtomicU64::new(0),
            unreadable: AtomicU64::new(0),
            read_errors: AtomicU64::new(0),
            cancel: AtomicBool::new(false),
            finished: AtomicBool::new(false),
            outcome: Mutex::new(None),
            started: Instant::now(),
            ended: Mutex::new(None),
        }
    }
    pub fn phase(&self) -> &'static str {
        PHASES[(self.phase.load(Relaxed) as usize).min(PHASES.len() - 1)]
    }
    pub fn phase_index(&self) -> u8 {
        self.phase.load(Relaxed)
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
    pub fn elapsed(&self) -> Duration {
        self.ended.lock().unwrap().unwrap_or_else(Instant::now).duration_since(self.started)
    }
    pub fn copy_fraction(&self) -> f64 {
        self.copied.load(Relaxed) as f64 / self.plan.copy_bytes.max(1) as f64
    }
    pub fn verify_fraction(&self) -> f64 {
        self.verified.load(Relaxed) as f64 / self.verify_total.load(Relaxed).max(1) as f64
    }
    pub fn outcome(&self) -> Option<Outcome> {
        self.outcome.lock().unwrap().clone()
    }
}

/// The new drive: a disk opened for writing (exclusively where the OS
/// allows) or an image file.
struct DiskDest {
    f: File,
    path: String,
    disk: bool,
    /// Windows: volume locks held for the duration of the copy.
    #[cfg(windows)]
    _locks: Locks,
}

impl Dest for DiskDest {
    fn write_at(&self, off: u64, buf: &[u8]) -> io::Result<()> {
        crate::rawio::write_all_at(&self.f, buf, off)
    }
    fn read_back(&self, off: u64, buf: &mut [u8]) -> io::Result<()> {
        // A cache-bypassing handle reads what the drive really holds.
        let n = buf.len();
        if let Ok(f) = crate::rawio::open_direct(&self.path) {
            let s = 4096u64;
            let (a, b) = (off / s * s, (off + n as u64).div_ceil(s) * s);
            let mut tmp = AlignedBuf::new((b - a) as usize, 4096);
            if crate::rawio::read_exact_at(&f, tmp.bytes_mut(), a).is_ok() {
                buf.copy_from_slice(&tmp.bytes()[(off - a) as usize..(off - a) as usize + n]);
                return Ok(());
            }
        }
        crate::rawio::drop_cache(&self.f);
        crate::rawio::read_exact_at(&self.f, buf, off)
    }
    fn flush(&self) -> io::Result<()> {
        self.f.sync_all()
    }
    fn reload(&self) -> Option<Result<(), String>> {
        self.disk.then(|| crate::partition::io::reload_disk(&self.f))
    }
    fn present(&self) -> bool {
        present(&self.path)
    }
}

fn present(path: &str) -> bool {
    crate::rawio::open_read(path).is_ok()
}

/// Starts the copy on a background thread. Check `plan.ok()` first; the
/// plan is re-checked against the drives as they are now.
pub fn start(plan: Plan) -> Arc<Job> {
    let job = Arc::new(Job::new(plan));
    let j = job.clone();
    std::thread::spawn(move || {
        let _awake = crate::keep_awake();
        let outcome = match open_both(&j.plan) {
            Ok((src, dst)) => run(&src, &dst, &j),
            Err(e) => Outcome::Failed { error: e, state: crate::t!("Nothing was written.").into() },
        };
        finish(&j, outcome);
    });
    job
}

fn finish(j: &Job, o: Outcome) {
    *j.outcome.lock().unwrap() = Some(o);
    *j.ended.lock().unwrap() = Some(Instant::now());
    j.finished.store(true, Relaxed);
}

/// The drive being copied: aligned block reads bypass the cache (so a bad
/// sector fails alone, not with its neighbours read ahead), the rest goes
/// through a normal handle.
struct SrcFile {
    buffered: File,
    direct: Option<File>,
}

impl Volume for SrcFile {
    fn read_at(&self, off: u64, buf: &mut [u8]) -> io::Result<()> {
        if let Some(d) = &self.direct
            && off.is_multiple_of(512)
            && buf.len().is_multiple_of(512)
            && (buf.as_ptr() as usize).is_multiple_of(4096)
        {
            match crate::rawio::read_exact_at(d, buf, off) {
                Err(e) if e.raw_os_error() == Some(22) => {} // EINVAL: alignment, use the other handle
                r => return r,
            }
        }
        self.buffered.read_at(off, buf)
    }
}

#[cfg(windows)]
struct Locks(#[allow(dead_code)] Vec<crate::win::Handle>);
// The handles are only held (and closed on drop), never used across threads.
#[cfg(windows)]
unsafe impl Sync for Locks {}
#[cfg(windows)]
unsafe impl Send for Locks {}

fn open_both(plan: &Plan) -> Result<(SrcFile, DiskDest), String> {
    // The drives as they are now: something may have been plugged,
    // mounted or swapped since the plan was made.
    if plan.source.disk.is_some() || plan.dest.disk.is_some() {
        let now = crate::drives::list().map_err(|e| crate::tf!("drives can't be listed: {e}"))?;
        for (side, what) in [(&plan.source, crate::t!("drive to copy")), (&plan.dest, crate::t!("new drive"))] {
            if let Some(d) = &side.disk {
                match now.iter().find(|x| x.path == d.path) {
                    None => return Err(crate::tf!("the {what} ({}) is no longer connected", side.name())),
                    Some(x) if x.size != d.size || x.model != d.model => {
                        return Err(crate::tf!("{} is not the same drive as when the plan was made: check again", d.path));
                    }
                    Some(x) if x.is_system => return Err(crate::tf!("{} now holds the running system", x.name)),
                    _ => {}
                }
            }
        }
        if let Some(dd) = &plan.dest.disk
            && !cfg!(windows)
            && let Some(x) = now.iter().find(|x| x.path == dd.path).and_then(|d| d.partitions.iter().find(|p| p.mount.is_some()))
        {
            return Err(crate::tf!("{} on the new drive was mounted meanwhile: unmount it first", x.name));
        }
    }
    let buffered = crate::rawio::open_read(&plan.source.path).map_err(|e| crate::tf!("{} can't be read: {e}", plan.source.name()))?;
    let src = SrcFile { buffered, direct: crate::rawio::open_direct(&plan.source.path).ok() };
    #[cfg(windows)]
    let locks = match &plan.dest.disk {
        Some(d) => Locks(
            crate::win::lock_volumes(&d.partitions.iter().filter_map(|p| p.mount.clone()).collect::<Vec<_>>())
                .map_err(|e| crate::tf!("the new drive is in use: {e}. Close programs and windows that use it, then try again."))?,
        ),
        None => Locks(Vec::new()),
    };
    let f = crate::partition::io::open_rw(&plan.dest.path).map_err(|e| crate::tf!("{} can't be opened for writing: {e}", plan.dest.name()))?;
    let size = crate::rawio::size_of_path(&plan.dest.path).unwrap_or(plan.dest.size);
    if size / plan.dest.sector * plan.dest.sector < plan.dest.size {
        return Err(crate::tf!("{} is smaller than expected ({} instead of {})", plan.dest.name(), human(size), human(plan.dest.size)));
    }
    Ok((
        src,
        DiskDest {
            f,
            path: plan.dest.path.clone(),
            disk: plan.dest.disk.is_some(),
            #[cfg(windows)]
            _locks: locks,
        },
    ))
}

/// What was written where, to check it afterwards: (offset, length, hash).
type Written = Vec<(u64, u64, u64)>;

fn hash(b: &[u8]) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    h.write(b);
    h.finish()
}

/// The whole copy, on any source and destination (tests use faulty ones).
pub fn run(src: &(impl Volume + ?Sized), dst: &dyn Dest, job: &Job) -> Outcome {
    let plan = &job.plan;
    let no_table = crate::t!("The new drive has no partition table now, and part of its old contents is overwritten: nothing on it is usable. Start the copy again to finish it.");
    let fail = |e: String| Outcome::Failed { error: e, state: no_table.into() };
    let write_err = |at: u64, e: io::Error| {
        if dst.present() {
            crate::tf!("Writing to {} failed at {}: {e}. The new drive may be faulty.", plan.dest.name(), human(at))
        } else {
            crate::tf!("{} was disconnected during the copy (at {}).", plan.dest.name(), human(at))
        }
    };

    // 1. Clear the new drive's tables so the OS drops its old partitions
    //    and a half-done copy never looks valid.
    job.phase.store(1, Relaxed);
    let zeros = vec![0u8; MIB as usize];
    let dsize = plan.dest.size;
    for at in [0, dsize.saturating_sub(MIB)] {
        let n = MIB.min(dsize - at);
        if let Err(e) = dst.write_at(at, &zeros[..n as usize]) {
            return Outcome::Failed { error: write_err(at, e), state: crate::t!("The new drive may be unchanged, or its partition table may be gone.").into() };
        }
    }
    if let Err(e) = dst.flush() {
        return fail(write_err(0, e));
    }
    if let Some(Err(e)) = dst.reload() {
        // Not fatal: the OS may keep showing old partitions until a reboot.
        let _ = e;
    }

    // 2. Copy.
    {
        let mut m = job.map.lock().unwrap();
        m.set(0, plan.source.size, St::Finished);
        for &(a, l) in &plan.areas {
            m.set(a, l, St::NonTried);
        }
    }
    let mut written: Written = Vec::new();
    if let Err(o) = copy(src, dst, job, &mut written) {
        return o;
    }
    if job.stopping() {
        return Outcome::Stopped { state: no_table.into() };
    }

    // 3. Unreadable areas become zeros on the new drive.
    let bad_main: Vec<(u64, u64)> = job.map.lock().unwrap().areas().filter(|a| a.2 != St::Finished).map(|a| (a.0, a.1)).collect();
    for &(a, l) in &bad_main {
        if let Err(e) = write_zeros(dst, a, l, &mut written) {
            return fail(write_err(a, e));
        }
    }

    // The boot area and table: read now (with retries), written last.
    let sector = plan.source.sector;
    let mut head = vec![0u8; plan.head as usize];
    let mut bad_head: Vec<(u64, u64)> = Vec::new();
    if src.read_at(0, &mut head).is_err() {
        for k in 0..plan.head / sector {
            let o = k * sector;
            let b = &mut head[o as usize..(o + sector) as usize];
            let ok = (0..=2).any(|_| src.read_at(o, b).is_ok());
            if !ok {
                job.read_errors.fetch_add(1, Relaxed);
                b.fill(0);
                bad_head.push((o, sector));
            }
        }
    }
    job.copied.fetch_add(plan.head, Relaxed);
    if let Err(e) = dst.flush() {
        return fail(write_err(0, e));
    }

    // 4. Read everything back.
    job.phase.store(6, Relaxed);
    job.verify_total.store(written.iter().map(|w| w.1).sum(), Relaxed);
    let mut buf = vec![0u8; BLOCK as usize];
    let mut differ = 0u64;
    let mut first_diff = None;
    for &(off, len, h) in &written {
        if job.stopping() {
            return Outcome::Stopped { state: crate::tf!("{no_table} (It stopped while checking the copy.)") };
        }
        let b = &mut buf[..len as usize];
        match dst.read_back(off, b) {
            Ok(()) if hash(b) == h => {}
            Ok(()) => {
                differ += len;
                first_diff.get_or_insert(off);
            }
            Err(e) => {
                return fail(if dst.present() {
                    crate::tf!("The new drive could not read back what was written at {}: {e}. It may be faulty.", human(off))
                } else {
                    crate::tf!("{} was disconnected while the copy was checked.", plan.dest.name())
                });
            }
        }
        job.verified.fetch_add(len, Relaxed);
    }
    if differ > 0 {
        return fail(crate::tf!("{} of the new drive read back differently from what was written (first at {}). The drive is faulty, or it is a fake-capacity drive that reports more space than it has. Don't use it.",
            human(differ),
            human(first_diff.unwrap_or(0))
        ));
    }

    // 5. Boot area and partition table.
    job.phase.store(7, Relaxed);
    if let Err(e) = write_head(dst, plan, &head) {
        return fail(e);
    }
    let reload = dst.reload();
    let mut bad: Vec<BadArea> = bad_head.into_iter().chain(bad_main).map(|(start, len)| BadArea { start, len, place: place(plan, start) }).collect();
    bad.sort_by_key(|b| b.start);
    job.phase.store(8, Relaxed);
    Outcome::Done { bad, reload }
}

fn place(plan: &Plan, at: u64) -> String {
    match plan.parts.iter().find(|p| at >= p.start && at < p.start + p.len) {
        Some(p) if plan.table.style.is_some() => crate::tf!("partition #{}", p.number),
        Some(_) => crate::t!("the filesystem").into(),
        None => crate::t!("boot area").into(),
    }
}

fn write_zeros(dst: &dyn Dest, a: u64, l: u64, written: &mut Written) -> io::Result<()> {
    let z = vec![0u8; BLOCK as usize];
    let zh = hash(&z);
    let mut o = a;
    while o < a + l {
        let n = BLOCK.min(a + l - o);
        dst.write_at(o, &z[..n as usize])?;
        written.push((o, n, if n == BLOCK { zh } else { hash(&z[..n as usize]) }));
        o += n;
    }
    Ok(())
}

/// Writes the boot area and the new table, then reads them back.
fn write_head(dst: &dyn Dest, plan: &Plan, head: &[u8]) -> Result<(), String> {
    let werr = |e: io::Error| crate::tf!("Writing the partition table to {} failed: {e}", plan.dest.name());
    dst.write_at(0, head).map_err(werr)?;
    if plan.table.style.is_some() {
        let mut w = load_window(dst, plan.dest.size).map_err(|e| crate::tf!("reading back the boot area failed: {e}"))?;
        let before = parse(&w, plan.dest.sector);
        render(&mut w, &before, &plan.dest_table).map_err(|e| crate::tf!("the new partition table could not be built: {e}"))?;
        // GPT rendering writes a fresh protective MBR; keep the source's
        // boot code (BIOS bootloaders on GPT disks live there).
        if plan.table.style == Some(Style::Gpt) && head.len() >= 440 {
            w.regions[0].1[..440].copy_from_slice(&head[..440]);
        }
        for (off, b) in &w.regions {
            dst.write_at(*off, b).map_err(werr)?;
        }
    }
    dst.flush().map_err(werr)?;
    let check = load_window(dst, plan.dest.size).map_err(|e| crate::tf!("reading back the partition table failed: {e}"))?;
    if plan.table.style.is_some() && !same(&parse(&check, plan.dest.sector), &plan.dest_table) {
        return Err(crate::t!("the partition table read back from the new drive is not the one written: the drive may be faulty").into());
    }
    if check.regions[0].1.len() >= 440 && head.len() >= 440 && check.regions[0].1[..440] != head[..440] {
        return Err(crate::t!("the boot code read back from the new drive differs from what was written").into());
    }
    Ok(())
}

fn window_layout(total: u64) -> Vec<(u64, u64)> {
    if total <= 2 * MIB { vec![(0, total)] } else { vec![(0, MIB), (total - MIB, MIB)] }
}

fn load_window(dst: &dyn Dest, total: u64) -> io::Result<Window> {
    let mut regions = Vec::new();
    for (off, len) in window_layout(total) {
        let mut b = vec![0u8; len as usize];
        dst.read_back(off, &mut b)?;
        regions.push((off, b));
    }
    Ok(Window::from_regions(total, regions))
}

fn read_window(src: &(impl Volume + ?Sized), total: u64) -> io::Result<Window> {
    let mut regions = Vec::new();
    for (off, len) in window_layout(total) {
        let mut b = vec![0u8; len as usize];
        src.read_at(off, &mut b)?;
        regions.push((off, b));
    }
    Ok(Window::from_regions(total, regions))
}

/// The ddrescue-style passes; reads run one block ahead of writes on a
/// second thread. `Err` ends the job (write failure, disconnect).
fn copy(src: &(impl Volume + ?Sized), dst: &dyn Dest, job: &Job, written: &mut Written) -> Result<(), Outcome> {
    let plan = &job.plan;
    let size = plan.source.size;
    let sector = plan.source.sector;
    let mut since_flush = 0u64;
    let fail = |e: String| Outcome::Failed {
        error: e,
        state: crate::t!("The new drive has no partition table now, and part of its old contents is overwritten: nothing on it is usable. Start the copy again to finish it.").into(),
    };
    let src_gone = || !present(&plan.source.path);

    // Passes 1 and 2 (whole blocks), pipelined.
    for pass in [2u8, 3] {
        job.phase.store(pass, Relaxed);
        let (tx, rx) = mpsc::sync_channel::<(u64, u64, io::Result<AlignedBuf>)>(4);
        let stop_reader = &AtomicBool::new(false);
        let res: Result<(), Outcome> = std::thread::scope(|s| {
            // `move`: the sender is dropped when the reader ends, which
            // ends the writer's loop.
            s.spawn(move || {
                let mut pos = 0;
                let mut skip = BLOCK;
                while let Some((at, len)) = next_area(job, pos, St::NonTried) {
                    if job.stopping() || stop_reader.load(Relaxed) {
                        break;
                    }
                    let n = len.min(BLOCK - at % BLOCK).min(size - at);
                    let mut b = AlignedBuf::new(BLOCK as usize, 4096);
                    let r = src.read_at(at, &mut b.bytes_mut()[..n as usize]).map(|_| b);
                    let failed = r.is_err();
                    if tx.send((at, n, r)).is_err() {
                        break;
                    }
                    pos = at + n;
                    if failed && pass == 2 {
                        pos = (pos + skip).min(size);
                        skip = (skip * 2).min(64 * BLOCK);
                    } else if !failed {
                        skip = BLOCK;
                    }
                }
            });
            let mut errors_in_row = 0u32;
            // Owning `rx` here: returning early drops it, which ends the reader.
            for (at, n, r) in rx {
                match r {
                    Ok(b) => {
                        let data = &b.bytes()[..n as usize];
                        if let Err(e) = dst.write_at(at, data) {
                            stop_reader.store(true, Relaxed);
                            return Err(fail(write_error(dst, plan, at, e)));
                        }
                        written.push((at, n, hash(data)));
                        job.map.lock().unwrap().set(at, n, St::Finished);
                        job.copied.fetch_add(n, Relaxed);
                        errors_in_row = 0;
                        since_flush += n;
                        if since_flush >= FLUSH_EVERY {
                            since_flush = 0;
                            if let Err(e) = dst.flush() {
                                stop_reader.store(true, Relaxed);
                                return Err(fail(write_error(dst, plan, at, e)));
                            }
                        }
                    }
                    Err(_) => {
                        job.read_errors.fetch_add(1, Relaxed);
                        job.map.lock().unwrap().set(at, n, St::NonTrimmed);
                        errors_in_row += 1;
                        if errors_in_row >= 8 && src_gone() {
                            stop_reader.store(true, Relaxed);
                            return Err(fail(crate::tf!("{} was disconnected during the copy (at {}).", plan.source.name(), human(at))));
                        }
                    }
                }
            }
            Ok(())
        });
        res?;
        if job.stopping() {
            return Ok(());
        }
    }
    // The bytes that failed so far count as handled only once settled.
    // Pass 3: failed blocks, one sector at a time.
    job.phase.store(4, Relaxed);
    let mut buf = AlignedBuf::new(sector as usize, 4096);
    let mut pos = 0;
    let mut sectors_failed_in_row = 0u32;
    while let Some((at, len)) = next_area(job, pos, St::NonTrimmed) {
        for k in 0..len.div_ceil(sector) {
            if job.stopping() {
                return Ok(());
            }
            let o = at + k * sector;
            let n = sector.min(at + len - o);
            let b = &mut buf.bytes_mut()[..n as usize];
            match src.read_at(o, b) {
                Ok(()) => {
                    dst.write_at(o, b).map_err(|e| fail(write_error(dst, plan, o, e)))?;
                    written.push((o, n, hash(b)));
                    job.map.lock().unwrap().set(o, n, St::Finished);
                    job.copied.fetch_add(n, Relaxed);
                    sectors_failed_in_row = 0;
                }
                Err(_) => {
                    job.read_errors.fetch_add(1, Relaxed);
                    job.map.lock().unwrap().set(o, n, St::Bad);
                    sectors_failed_in_row += 1;
                    if sectors_failed_in_row >= 64 && src_gone() {
                        return Err(fail(crate::tf!("{} was disconnected during the copy.", plan.source.name())));
                    }
                }
            }
        }
        pos = at + len;
    }
    // Pass 4: one more try for each unreadable sector.
    job.phase.store(5, Relaxed);
    let mut pos = 0;
    while let Some((at, len)) = next_area(job, pos, St::Bad) {
        for k in 0..len.div_ceil(sector) {
            if job.stopping() {
                return Ok(());
            }
            let o = at + k * sector;
            let n = sector.min(at + len - o);
            let b = &mut buf.bytes_mut()[..n as usize];
            if src.read_at(o, b).is_ok() {
                dst.write_at(o, b).map_err(|e| fail(write_error(dst, plan, o, e)))?;
                written.push((o, n, hash(b)));
                job.map.lock().unwrap().set(o, n, St::Finished);
                job.copied.fetch_add(n, Relaxed);
            }
        }
        pos = at + len;
    }
    let bad = job.map.lock().unwrap().bytes(St::Bad);
    job.unreadable.store(bad, Relaxed);
    job.copied.fetch_add(bad, Relaxed);
    Ok(())
}

/// Separate function so the map lock is released before the loop body.
fn next_area(job: &Job, pos: u64, st: St) -> Option<(u64, u64)> {
    job.map.lock().unwrap().next(pos, st)
}

fn write_error(dst: &dyn Dest, plan: &Plan, at: u64, e: io::Error) -> String {
    if dst.present() {
        crate::tf!("Writing to {} failed at {}: {e}. The new drive may be faulty.", plan.dest.name(), human(at))
    } else {
        crate::tf!("{} was disconnected during the copy (at {}).", plan.dest.name(), human(at))
    }
}

#[cfg(test)]
mod tests;
