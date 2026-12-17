//! Partition table editing (GPT and MBR), always as a dry run first.
//!
//! The workflow is:
//!
//! 1. [`Editor::open`] reads the table of a disk or a disk-image file.
//! 2. Edits ([`Op`]) are queued and validated in memory, so nothing touches the disk.
//! 3. [`Editor::plan`] produces a [`WritePlan`]: the list of changes plus
//!    any *blockers* (system disk, mounted partitions, partitions in use).
//! 4. [`io::apply`] re-checks everything, saves a backup of the partition
//!    table area to a file, writes, asks the OS to re-read the table and
//!    verifies the result.
//!
//! Only the partition *table* is changed. Partitions are never moved or
//! shrunk (that would destroy data), and filesystems are not created. A
//! partition that grows can have its filesystem grown afterwards
//! ([`fsgrow`]).

pub mod fsgrow;
pub mod io;
pub mod safety;

use crate::drives::Disk;
use crate::units::human;
use uuid::Uuid;

pub const MIB: u64 = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    Gpt,
    Mbr,
}

impl Style {
    pub fn label(self) -> &'static str {
        match self {
            Style::Gpt => "GPT",
            Style::Mbr => "MBR",
        }
    }
}

/// Well-known partition types with their GPT GUID and MBR id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Kind {
    pub label: &'static str,
    pub gpt: Option<&'static str>,
    pub mbr: Option<u8>,
}

pub const KINDS: &[Kind] = &[
    Kind { label: "Linux filesystem", gpt: Some("0FC63DAF-8483-4772-8E79-3D69D8477DE4"), mbr: Some(0x83) },
    Kind { label: "Microsoft basic data", gpt: Some("EBD0A0A2-B9E5-4433-87C0-68B6B72699C7"), mbr: Some(0x07) },
    Kind { label: "EFI System", gpt: Some("C12A7328-F81F-11D2-BA4B-00A0C93EC93B"), mbr: Some(0xEF) },
    Kind { label: "Linux swap", gpt: Some("0657FD6D-A4AB-43C4-84E5-0933C84B4F4F"), mbr: Some(0x82) },
    Kind { label: "Linux LVM", gpt: Some("E6D6D379-F507-44C2-A23C-238F2A3DF928"), mbr: Some(0x8E) },
    Kind { label: "Linux RAID", gpt: Some("A19D880F-05FC-4D3B-A006-743F0F84911E"), mbr: Some(0xFD) },
    Kind { label: "FAT32 (LBA)", gpt: None, mbr: Some(0x0C) },
    Kind { label: "Microsoft reserved", gpt: Some("E3C9E316-0B5C-4DB8-817D-F92DF00215AE"), mbr: None },
    Kind { label: "Windows recovery", gpt: Some("DE94BBA4-06D1-4D40-A16A-BFD50179D6AC"), mbr: Some(0x27) },
    Kind { label: "BIOS boot", gpt: Some("21686148-6449-6E6F-744E-656564454649"), mbr: None },
];

/// Types that can be used on a table of `style`.
pub fn kinds_for(style: Style) -> Vec<Kind> {
    KINDS
        .iter()
        .copied()
        .filter(|k| match style {
            Style::Gpt => k.gpt.is_some(),
            Style::Mbr => k.mbr.is_some(),
        })
        .collect()
}

/// The raw type of a partition entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartType {
    /// On-disk (mixed-endian) GUID bytes.
    Gpt([u8; 16]),
    Mbr(u8),
}

impl PartType {
    pub fn of(kind: Kind, style: Style) -> Option<PartType> {
        match style {
            Style::Gpt => kind.gpt.map(|g| PartType::Gpt(guid_bytes(g))),
            Style::Mbr => kind.mbr.map(PartType::Mbr),
        }
    }

    pub fn kind(self) -> Option<Kind> {
        KINDS.iter().copied().find(|k| match self {
            PartType::Gpt(b) => k.gpt.is_some_and(|g| guid_bytes(g) == b),
            PartType::Mbr(id) => k.mbr == Some(id),
        })
    }

    pub fn label(self) -> String {
        match (self.kind(), self) {
            (Some(k), _) => k.label.to_string(),
            (None, PartType::Gpt(b)) => guid_string(&b),
            (None, PartType::Mbr(id)) => crate::tf!("type 0x{id:02X}"),
        }
    }
}

pub fn guid_bytes(s: &str) -> [u8; 16] {
    Uuid::parse_str(s).expect("valid GUID constant").to_bytes_le()
}

pub fn guid_string(b: &[u8; 16]) -> String {
    Uuid::from_bytes_le(*b).hyphenated().to_string().to_uppercase()
}

pub fn random_guid() -> [u8; 16] {
    Uuid::new_v4().to_bytes_le()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Partition number: GPT entry index (1-based) or MBR slot 1–4.
    /// Kept stable so existing device names (`sda2`) do not change.
    pub number: u32,
    /// First sector (LBA).
    pub start: u64,
    /// Last sector, inclusive.
    pub end: u64,
    pub ptype: PartType,
    /// GPT name (empty for MBR).
    pub name: String,
    /// GPT unique partition GUID (zero for MBR).
    pub guid: [u8; 16],
    /// GPT attribute bits.
    pub attrs: u64,
    /// MBR boot flag.
    pub bootable: bool,
}

impl Entry {
    pub fn sectors(&self) -> u64 {
        self.end - self.start + 1
    }
}

/// A gap of unallocated space, in sectors (1 MiB aligned).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Free {
    pub start: u64,
    pub end: u64,
}

impl Free {
    pub fn sectors(&self) -> u64 {
        self.end - self.start + 1
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    /// `None` = the disk has no partition table.
    pub style: Option<Style>,
    pub sector: u64,
    pub total_sectors: u64,
    pub first_usable: u64,
    pub last_usable: u64,
    pub entries: Vec<Entry>,
    /// GPT disk GUID or MBR signature (first 4 bytes).
    pub disk_id: [u8; 16],
    /// Set when the table can be shown but not edited.
    pub read_only: Option<String>,
}

impl Table {
    /// An empty table of `style` covering the whole disk.
    pub fn blank(style: Option<Style>, sector: u64, total_sectors: u64) -> Table {
        let (first, last) = usable_range(style, sector, total_sectors);
        let mut disk_id = random_guid();
        match style {
            None => disk_id = [0; 16],
            Some(Style::Mbr) => disk_id[4..].fill(0),
            Some(Style::Gpt) => {}
        }
        Table {
            style,
            sector,
            total_sectors,
            first_usable: first,
            last_usable: last,
            entries: Vec::new(),
            disk_id,
            read_only: None,
        }
    }

    pub fn align(&self) -> u64 {
        (MIB / self.sector).max(1)
    }

    pub fn entry(&self, number: u32) -> Option<&Entry> {
        self.entries.iter().find(|e| e.number == number)
    }

    /// Unallocated gaps of at least 1 MiB, aligned to 1 MiB.
    pub fn free(&self) -> Vec<Free> {
        if self.style.is_none() {
            return Vec::new();
        }
        let a = self.align();
        let mut out = Vec::new();
        let mut cursor = self.first_usable;
        let mut sorted: Vec<&Entry> = self.entries.iter().collect();
        sorted.sort_by_key(|e| e.start);
        let mut push = |from: u64, to: u64| {
            let s = from.div_ceil(a) * a;
            if to >= s && to - s + 1 >= a {
                out.push(Free { start: s, end: to });
            }
        };
        for e in sorted {
            if e.start > cursor {
                push(cursor, e.start - 1);
            }
            cursor = cursor.max(e.end + 1);
        }
        if cursor <= self.last_usable {
            push(cursor, self.last_usable);
        }
        out
    }

    /// The last sector partition `number` could grow to.
    pub fn max_end(&self, number: u32) -> Option<u64> {
        let e = self.entry(number)?;
        let next = self
            .entries
            .iter()
            .filter(|o| o.start > e.end)
            .map(|o| o.start - 1)
            .min()
            .unwrap_or(self.last_usable);
        Some(next.min(self.last_usable))
    }

    /// Parses a size typed by the user: `"max"` / empty → `None`,
    /// `"20G"` → sectors.
    pub fn parse_sectors(&self, s: &str) -> Result<Option<u64>, String> {
        let s = s.trim();
        if s.is_empty() || s.eq_ignore_ascii_case("max") {
            return Ok(None);
        }
        crate::units::parse(s)
            .map(|b| Some(b / self.sector))
            .ok_or_else(|| crate::t!("size not understood (try 20G, 512M or max)").to_string())
    }

    /// Builds a Create op for free space `free` from a typed size.
    pub fn create_op(&self, free: Free, size: &str, kind: Kind, name: &str) -> Result<Op, String> {
        let a = self.align();
        let sectors = match self.parse_sectors(size)? {
            None => free.sectors() / a * a,
            Some(s) => s / a * a,
        };
        Ok(Op::Create { start: free.start, sectors, kind, name: name.trim().to_string() })
    }

    /// Builds a Grow op from a typed new total size.
    pub fn grow_op(&self, number: u32, size: &str) -> Result<Op, String> {
        let e = self.entry(number).ok_or(crate::t!("no such partition"))?;
        let end = match self.parse_sectors(size)? {
            None => self.max_end(number).ok_or(crate::t!("no such partition"))?,
            Some(0) => return Err(crate::t!("size must be greater than zero").into()),
            Some(s) => e.start + s - 1,
        };
        Ok(Op::Grow { number, end })
    }

    fn next_number(&self) -> Option<u32> {
        let max = match self.style? {
            Style::Gpt => 128,
            Style::Mbr => 4,
        };
        (1..=max).find(|n| self.entry(*n).is_none())
    }

    /// One line per partition, used for diffs and summaries.
    pub fn describe_entry(&self, e: &Entry) -> String {
        let mut s = format!(
            "#{} {} {} [{}–{}]",
            e.number,
            human(e.sectors() * self.sector),
            e.ptype.label(),
            e.start,
            e.end
        );
        if !e.name.is_empty() {
            s.push_str(&format!(" \"{}\"", e.name));
        }
        s
    }
}

/// First and last usable LBA for a table style.
pub fn usable_range(style: Option<Style>, sector: u64, total: u64) -> (u64, u64) {
    match style {
        // GPT: protective MBR + header + 16 KiB of entries at each end.
        Some(Style::Gpt) => {
            let entries = (128 * 128u64).div_ceil(sector);
            (2 + entries, total.saturating_sub(2 + entries))
        }
        // MBR addresses at most 2^32 sectors.
        Some(Style::Mbr) => (1, (total - 1).min(u32::MAX as u64)),
        None => (0, total.saturating_sub(1)),
    }
}

/// What is being edited: a physical disk or a disk-image file.
#[derive(Debug, Clone)]
pub struct Target {
    pub path: String,
    pub label: String,
    pub size: u64,
    pub sector: u64,
    /// `None` for image files.
    pub disk: Option<Disk>,
}

impl Target {
    pub fn disk(d: &Disk) -> Target {
        Target {
            path: d.path.clone(),
            label: format!("{} {}", d.name, d.model),
            size: d.size,
            sector: d.logical_sector.max(512) as u64,
            disk: Some(d.clone()),
        }
    }

    /// A disk-image file, treated as a disk with 512-byte sectors.
    pub fn image(path: &std::path::Path) -> std::io::Result<Target> {
        let meta = std::fs::metadata(path)?;
        if !meta.is_file() {
            return Err(std::io::Error::other(crate::t!("not a regular file")));
        }
        if meta.len() < 4 * MIB {
            return Err(std::io::Error::other(crate::t!("image must be at least 4 MiB")));
        }
        Ok(Target {
            path: path.display().to_string(),
            label: crate::tf!("image {}", path.file_name().unwrap_or_default().to_string_lossy()),
            size: meta.len() / 512 * 512,
            sector: 512,
            disk: None,
        })
    }

    pub fn total_sectors(&self) -> u64 {
        self.size / self.sector
    }
}

/// A queued edit. Sizes and positions are in sectors.
#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    /// Replace the whole table with an empty one. Data stays on disk but
    /// the partitions are no longer listed.
    NewTable(Style),
    Create { start: u64, sectors: u64, kind: Kind, name: String },
    Delete { number: u32 },
    /// Move the end of a partition further out (grow only).
    Grow { number: u32, end: u64 },
    Rename { number: u32, name: String },
    SetType { number: u32, kind: Kind },
    SetBootable { number: u32, on: bool },
    /// Replace the (damaged) table with an empty one of `style`, keeping
    /// `disk_id` when it is not zero (Windows boot entries refer to it).
    /// Only offered by the lost-partition scan after it checked that no
    /// filesystem starts at sector 0.
    RebuildTable { style: Style, disk_id: [u8; 16] },
    /// Put a found partition back exactly where its data is. `guid` zero
    /// = a new random GUID.
    Recover { start: u64, end: u64, ptype: PartType, name: String, guid: [u8; 16], label: String },
}

impl Op {
    pub fn describe(&self, t: &Table) -> String {
        let size = |s: u64| human(s * t.sector);
        match self {
            Op::NewTable(s) => crate::tf!("Create a new empty {} partition table (removes all partitions from the table)", s.label()),
            Op::Create { start, sectors, kind, name } => crate::tf!("Create {} {} partition at sector {}",
                size(*sectors),
                kind.label,
                format!("{start}{}", if name.is_empty() { String::new() } else { crate::tf!(" named \"{name}\"") })
            ),
            Op::Delete { number } => crate::tf!("Delete partition #{number}"),
            Op::Grow { number, end } => {
                let old = t.entry(*number).map_or(0, Entry::sectors);
                let start = t.entry(*number).map_or(0, |e| e.start);
                crate::tf!("Grow partition #{number}: {} → {}",
                    size(old),
                    size(end - start + 1)
                )
            }
            Op::Rename { number, name } => crate::tf!("Rename partition #{number} to \"{name}\""),
            Op::SetType { number, kind } => crate::tf!("Change type of partition #{number} to {}", kind.label),
            Op::SetBootable { number, on } => {
                crate::tf!("{} boot flag on partition #{number}", if *on { crate::t!("Set") } else { crate::t!("Clear") })
            }
            Op::RebuildTable { style, .. } => crate::tf!("Write a new {} partition table to list the recovered partitions", style.label()),
            Op::Recover { start, end, ptype, label, .. } => crate::tf!("Restore {} {} partition at sector {start} ({}, type {})",
                size(end - start + 1),
                label,
                if start % t.align() == 0 { "aligned" } else { crate::t!("kept at its original, unaligned position") },
                ptype.label()
            ),
        }
    }
}

/// Applies `op` to `t`, or explains why it is not allowed.
pub fn apply_op(t: &mut Table, op: &Op) -> Result<(), String> {
    if let Some(r) = &t.read_only
        && !matches!(op, Op::NewTable(_) | Op::RebuildTable { .. }) {
            return Err(crate::tf!("this table is read-only: {r}"));
        }
    let need_table = || -> Result<Style, String> {
        t.style.ok_or_else(|| crate::t!("the disk has no partition table yet — create one first").to_string())
    };
    match op {
        Op::NewTable(style) => {
            if t.style.is_none()
                && let Some(r) = &t.read_only {
                    return Err(crate::tf!("refusing to overwrite sector 0: {r}"));
                }
            if *style == Style::Mbr && t.total_sectors > u32::MAX as u64 + 1 {
                return Err(crate::tf!("MBR can only address {}; use GPT for this disk",
                    human((u32::MAX as u64 + 1) * t.sector)
                ));
            }
            *t = Table::blank(Some(*style), t.sector, t.total_sectors);
        }
        Op::RebuildTable { style, disk_id } => {
            if *style == Style::Mbr && t.total_sectors > u32::MAX as u64 + 1 {
                return Err(crate::t!("MBR cannot address this whole disk; use GPT").into());
            }
            let mut n = Table::blank(Some(*style), t.sector, t.total_sectors);
            if disk_id.iter().any(|&b| b != 0) {
                n.disk_id = *disk_id;
                if *style == Style::Mbr {
                    n.disk_id[4..].fill(0);
                }
            }
            *t = n;
        }
        Op::Recover { start, end, ptype, name, guid, .. } => {
            let style = need_table()?;
            match (style, ptype) {
                (Style::Gpt, PartType::Gpt(_)) | (Style::Mbr, PartType::Mbr(_)) => {}
                _ => return Err(crate::tf!("{} type does not fit a {} table", ptype.label(), style.label())),
            }
            if end < start || *start < t.first_usable || *end > t.last_usable {
                return Err(crate::t!("the partition lies outside the usable area of the disk").into());
            }
            if let Some(o) = t.entries.iter().find(|e| *start <= e.end && e.start <= *end) {
                return Err(crate::tf!("it overlaps partition #{}", o.number));
            }
            if style == Style::Mbr && name.chars().count() > 0 {
                return Err(crate::t!("MBR partitions cannot have names").into());
            }
            let number = t.next_number().ok_or(crate::t!("no free partition slots (MBR allows 4)"))?;
            t.entries.push(Entry {
                number,
                start: *start,
                end: *end,
                ptype: *ptype,
                name: name.chars().take(36).collect(),
                guid: match style {
                    Style::Gpt if guid.iter().any(|&b| b != 0) => *guid,
                    Style::Gpt => random_guid(),
                    Style::Mbr => [0; 16],
                },
                attrs: 0,
                bootable: false,
            });
        }
        Op::Create { start, sectors, kind, name } => {
            let style = need_table()?;
            let ptype = PartType::of(*kind, style)
                .ok_or_else(|| crate::tf!("{} is not available on {}", kind.label, style.label()))?;
            let a = t.align();
            if start % a != 0 {
                return Err(crate::t!("start must be aligned to 1 MiB").into());
            }
            if *sectors < a {
                return Err(crate::t!("a partition must be at least 1 MiB").into());
            }
            let end = start + sectors - 1;
            let fits = t.free().iter().any(|f| *start >= f.start && end <= f.end);
            if !fits {
                return Err(crate::t!("the partition does not fit in free space").into());
            }
            if style == Style::Mbr && name.chars().count() > 0 {
                return Err(crate::t!("MBR partitions cannot have names").into());
            }
            if name.encode_utf16().count() > 36 {
                return Err(crate::t!("name is longer than 36 characters").into());
            }
            let number = t.next_number().ok_or(crate::t!("no free partition slots (MBR allows 4)"))?;
            t.entries.push(Entry {
                number,
                start: *start,
                end,
                ptype,
                name: name.clone(),
                guid: if style == Style::Gpt { random_guid() } else { [0; 16] },
                attrs: 0,
                bootable: false,
            });
        }
        Op::Delete { number } => {
            need_table()?;
            let i = t
                .entries
                .iter()
                .position(|e| e.number == *number)
                .ok_or(crate::t!("no such partition"))?;
            t.entries.remove(i);
        }
        Op::Grow { number, end } => {
            let max = t.max_end(*number).ok_or(crate::t!("no such partition"))?;
            let e = t.entry(*number).unwrap();
            if *end < e.end {
                return Err(crate::t!("shrinking is not supported: it would cut off data at the end").into());
            }
            if *end == e.end {
                return Err(crate::t!("the new size is the same as the current size").into());
            }
            if *end > max {
                return Err(crate::tf!("not enough free space after the partition (it can grow to {} at most)",
                    human((max - e.start + 1) * t.sector)
                ));
            }
            t.entries.iter_mut().find(|e| e.number == *number).unwrap().end = *end;
        }
        Op::Rename { number, name } => {
            if need_table()? == Style::Mbr {
                return Err(crate::t!("MBR partitions cannot have names").into());
            }
            if name.encode_utf16().count() > 36 {
                return Err(crate::t!("name is longer than 36 characters").into());
            }
            let e = t.entries.iter_mut().find(|e| e.number == *number).ok_or("no such partition")?;
            e.name = name.clone();
        }
        Op::SetType { number, kind } => {
            let style = need_table()?;
            let ptype = PartType::of(*kind, style)
                .ok_or_else(|| crate::tf!("{} is not available on {}", kind.label, style.label()))?;
            let e = t.entries.iter_mut().find(|e| e.number == *number).ok_or("no such partition")?;
            e.ptype = ptype;
        }
        Op::SetBootable { number, on } => {
            if need_table()? != Style::Mbr {
                return Err(crate::t!("the boot flag only exists on MBR disks").into());
            }
            for e in t.entries.iter_mut() {
                // Only one active partition on MBR.
                e.bootable = *on && e.number == *number;
            }
            if t.entry(*number).is_none() {
                return Err(crate::t!("no such partition").into());
            }
        }
    }
    Ok(())
}

/// Holds the original table, the queued edits, and the resulting table.
#[derive(Debug, Clone)]
pub struct Editor {
    pub target: Target,
    pub original: Table,
    pub current: Table,
    pub ops: Vec<Op>,
}

impl Editor {
    /// Reads the partition table. Reading a physical disk needs root /
    /// Administrator.
    pub fn open(target: Target) -> std::io::Result<Editor> {
        let table = io::read_table(&target)?;
        Ok(Editor {
            target,
            current: table.clone(),
            original: table,
            ops: Vec::new(),
        })
    }

    /// Validates and queues an edit. Nothing is written.
    pub fn push(&mut self, op: Op) -> Result<(), String> {
        apply_op(&mut self.current, &op)?;
        self.ops.push(op);
        Ok(())
    }

    pub fn undo(&mut self) {
        self.ops.pop();
        self.current = self.original.clone();
        for op in &self.ops {
            apply_op(&mut self.current, op).expect("replaying accepted ops");
        }
    }

    pub fn clear(&mut self) {
        self.ops.clear();
        self.current = self.original.clone();
    }

    /// Human-readable list of queued edits, described against the table
    /// they were applied to.
    pub fn describe_ops(&self) -> Vec<String> {
        let mut t = self.original.clone();
        self.ops
            .iter()
            .map(|op| {
                let d = op.describe(&t);
                let _ = apply_op(&mut t, op);
                d
            })
            .collect()
    }

    /// The dry run: what would be written and what blocks it.
    pub fn plan(&self) -> WritePlan {
        let mut blockers = safety::blockers(&self.target);
        if self.ops.is_empty() {
            blockers.push(crate::t!("there are no changes to write").into());
        }
        let mut plan = WritePlan {
            target: self.target.clone(),
            before: self.original.clone(),
            after: self.current.clone(),
            changes: self.describe_ops(),
            blockers,
            backup_dir: io::backup_dir(),
            grow: Vec::new(),
        };
        plan.grow = fsgrow::steps(&plan);
        plan
    }
}

/// The result of a dry run.
#[derive(Debug, Clone)]
pub struct WritePlan {
    pub target: Target,
    pub before: Table,
    pub after: Table,
    pub changes: Vec<String>,
    /// Reasons the plan must not be written. Empty = allowed.
    pub blockers: Vec<String>,
    pub backup_dir: std::path::PathBuf,
    /// Filesystems in grown partitions, grown after the table is written.
    pub grow: Vec<fsgrow::Step>,
}

impl WritePlan {
    pub fn ok(&self) -> bool {
        self.blockers.is_empty()
    }

    pub fn describe(&self) -> String {
        let mut s = crate::tf!("Dry run for {} ({}).\n", self.target.label, self.target.path);
        for (i, c) in self.changes.iter().enumerate() {
            s.push_str(&format!("  {}. {c}\n", i + 1));
        }
        s.push_str(crate::t!("Resulting table:\n"));
        if self.after.entries.is_empty() {
            s.push_str(crate::t!("  (no partitions)\n"));
        }
        let mut sorted = self.after.entries.clone();
        sorted.sort_by_key(|e| e.start);
        for e in &sorted {
            s.push_str(&format!("  {}\n", self.after.describe_entry(e)));
        }
        s.push_str(&crate::tf!("The current table area is backed up to {} before writing.",
            self.backup_dir.display()
        ));
        for g in &self.grow {
            s.push_str(&format!("\n{}", g.describe()));
        }
        for b in &self.blockers {
            s.push_str(&format!("\n✗ {b}"));
        }
        s
    }
}

#[cfg(test)]
mod tests;
