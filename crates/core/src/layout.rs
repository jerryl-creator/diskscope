//! Storage map: how a disk is laid out and what sits on top of it.
//!
//! For every partition: table type and name, the filesystem found in its
//! first bytes (with label, ID and size), alignment, mount point and the
//! layers above it (BitLocker, LUKS, LVM, RAID). Unallocated gaps are
//! listed too. Problems that matter for recovery are flagged, e.g. a
//! filesystem larger than its partition. Read-only.

use crate::drives::Disk;
use crate::fsprobe::{self, Probe};
use crate::partition::{self, Style, Table, Target, guid_string};
use crate::rawio::Volume;
use crate::units::human;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    Partition,
    Free,
    /// A filesystem written to the whole disk, without a table.
    Whole,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    MiB,
    /// On a physical-sector boundary but not 1 MiB.
    Physical,
    /// Not on a physical-sector boundary: every write costs extra.
    Misaligned,
}

impl Align {
    pub fn label(self) -> &'static str {
        match self {
            Align::MiB => crate::t!("1 MiB aligned"),
            Align::Physical => crate::t!("sector aligned"),
            Align::Misaligned => "misaligned",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Row {
    pub kind: RowKind,
    pub number: Option<u32>,
    /// Bytes from the start of the disk.
    pub start: u64,
    pub size: u64,
    pub type_label: String,
    /// GPT partition name.
    pub name: String,
    pub guid: Option<String>,
    pub probe: Option<Probe>,
    /// Filesystem name the OS reports (when mounted).
    pub os_fs: Option<String>,
    pub mount: Option<String>,
    /// Layers above the partition, outermost last ("LUKS → cryptroot").
    pub stack: Vec<String>,
    pub align: Align,
    pub notes: Vec<String>,
}

impl Row {
    /// Filesystem as best known: found in the partition, else from the OS.
    pub fn fs_label(&self) -> String {
        self.probe
            .as_ref()
            .map(|p| p.fs.label().to_string())
            .or_else(|| self.os_fs.clone())
            .unwrap_or_else(|| if self.kind == RowKind::Free { String::new() } else { "unknown".into() })
    }
}

#[derive(Debug, Clone)]
pub struct StorageMap {
    pub disk: String,
    /// "GPT", "MBR", "none" or "unknown" (not readable).
    pub style: String,
    pub disk_id: Option<String>,
    pub rows: Vec<Row>,
    pub warnings: Vec<String>,
    /// The table and partition contents were read (needs admin on a disk).
    pub detailed: bool,
}

impl StorageMap {
    pub fn unallocated(&self) -> u64 {
        self.rows.iter().filter(|r| r.kind == RowKind::Free).map(|r| r.size).sum()
    }
}

/// Reads the map of `disk`. Without admin rights only what the OS
/// lists is shown.
pub fn read(disk: &Disk) -> StorageMap {
    let target = Target::disk(disk);
    match (partition::io::read_table(&target), crate::rawio::open_read(&disk.path)) {
        (Ok(t), Ok(f)) => build(disk, Some(&t), Some(&f)),
        (Err(e), _) | (_, Err(e)) => {
            let mut m = build::<[u8]>(disk, None, None);
            m.warnings.push(crate::tf!("Partition table not read: {e}"));
            m
        }
    }
}

fn align_of(start: u64, physical: u64) -> Align {
    if start.is_multiple_of(1 << 20) {
        Align::MiB
    } else if start.is_multiple_of(physical.max(512)) {
        Align::Physical
    } else {
        Align::Misaligned
    }
}

/// Builds the map from a parsed table and a readable disk (or image).
pub fn build<V: Volume + ?Sized>(disk: &Disk, table: Option<&Table>, vol: Option<&V>) -> StorageMap {
    let physical = disk.physical_sector as u64;
    let mut m = StorageMap {
        disk: disk.name.clone(),
        style: "unknown".into(),
        disk_id: None,
        rows: Vec::new(),
        warnings: Vec::new(),
        detailed: table.is_some() && vol.is_some(),
    };
    let os_part = |start: u64| disk.partitions.iter().find(|p| p.start == start);

    let Some(t) = table else {
        // Only the OS listing is available.
        for p in &disk.partitions {
            m.rows.push(Row {
                kind: RowKind::Partition,
                number: None,
                start: p.start,
                size: p.size,
                type_label: String::new(),
                name: p.name.clone(),
                guid: None,
                probe: None,
                os_fs: p.fs.clone(),
                mount: p.mount.clone(),
                stack: stack_of(&p.name),
                align: align_of(p.start, physical),
                notes: Vec::new(),
            });
        }
        return m;
    };

    let ss = t.sector;
    m.style = t.style.map_or("none", Style::label).to_string();
    m.disk_id = match t.style {
        Some(Style::Gpt) => Some(guid_string(&t.disk_id)),
        Some(Style::Mbr) => Some(format!("{:08X}", u32::from_le_bytes(t.disk_id[..4].try_into().unwrap()))),
        None => None,
    };
    if let Some(r) = &t.read_only {
        m.warnings.push(crate::tf!("Partition table: {r}"));
    }
    if t.style == Some(Style::Mbr) && disk.size > (u32::MAX as u64 + 1) * ss {
        m.warnings.push(crate::tf!("MBR can only use the first {} of this disk; the rest needs GPT",
            human((u32::MAX as u64 + 1) * ss)
        ));
    }

    if t.style.is_none() {
        let probe = vol.and_then(|v| fsprobe::probe(v, 0));
        if probe.is_some() || !disk.partitions.is_empty() {
            let os = disk.partitions.first();
            m.rows.push(Row {
                kind: RowKind::Whole,
                number: None,
                start: 0,
                size: disk.size,
                type_label: crate::t!("no partition table").into(),
                name: String::new(),
                guid: None,
                probe,
                os_fs: os.and_then(|p| p.fs.clone()),
                mount: os.and_then(|p| p.mount.clone()),
                stack: Vec::new(),
                align: Align::MiB,
                notes: vec![crate::t!("The filesystem covers the whole disk (no partition table).").into()],
            });
        }
        return m;
    }

    for e in &t.entries {
        let start = e.start * ss;
        let size = e.sectors() * ss;
        let probe = vol.and_then(|v| fsprobe::probe(v, start));
        let os = os_part(start);
        let mut notes = Vec::new();
        if let Some(p) = &probe {
            if let Some(fs_size) = p.size
                && fs_size > size + ss
            {
                notes.push(crate::tf!("The {} filesystem is {} but its partition is only {}: the table may have been changed or damaged.",
                    p.fs.label(),
                    human(fs_size),
                    human(size)
                ));
            }
            let expected = p.fs.kind_label();
            if let Some(k) = e.ptype.kind()
                && k.label != expected
                && !(k.label == "EFI System" && matches!(p.fs, fsprobe::Fs::Fat32 | fsprobe::Fs::Fat16 | fsprobe::Fs::Fat12))
                && !(k.label == "Windows recovery" && p.fs == fsprobe::Fs::Ntfs)
                && !(k.label == "Linux RAID" || k.label == "Linux LVM" && p.fs != fsprobe::Fs::Lvm)
            {
                notes.push(crate::tf!("Type says {} but it holds {}.", k.label, p.fs.label()));
            }
        }
        let align = align_of(start, physical);
        if align == Align::Misaligned {
            notes.push(crate::tf!("Starts off a {physical}-byte physical sector boundary: writes are slower and wear an SSD more."
            ));
        }
        let pname = os.map(|p| p.name.clone()).unwrap_or_default();
        m.rows.push(Row {
            kind: RowKind::Partition,
            number: Some(e.number),
            start,
            size,
            type_label: e.ptype.label(),
            name: e.name.clone(),
            guid: (t.style == Some(Style::Gpt)).then(|| guid_string(&e.guid)),
            probe,
            os_fs: os.and_then(|p| p.fs.clone()),
            mount: os.and_then(|p| p.mount.clone()),
            stack: if pname.is_empty() { Vec::new() } else { stack_of(&pname) },
            align,
            notes,
        });
    }
    for f in t.free() {
        m.rows.push(Row {
            kind: RowKind::Free,
            number: None,
            start: f.start * ss,
            size: f.sectors() * ss,
            type_label: "unallocated".into(),
            name: String::new(),
            guid: None,
            probe: None,
            os_fs: None,
            mount: None,
            stack: Vec::new(),
            align: Align::MiB,
            notes: Vec::new(),
        });
    }
    m.rows.sort_by_key(|r| r.start);
    let overlaps = t.entries.iter().enumerate().any(|(i, a)| {
        t.entries.iter().skip(i + 1).any(|b| a.start <= b.end && b.start <= a.end)
    });
    if overlaps {
        m.warnings.push(crate::t!("Some partitions overlap: the table is damaged.").into());
    }
    m
}

/// Linux: layers stacked on a partition (LUKS, LVM, RAID) and where the
/// top one is mounted.
#[cfg(target_os = "linux")]
fn stack_of(name: &str) -> Vec<String> {
    fn walk(name: &str, depth: usize, out: &mut Vec<String>) {
        if depth > 4 {
            return;
        }
        let Ok(rd) = std::fs::read_dir(format!("/sys/class/block/{name}/holders")) else { return };
        for h in rd.flatten() {
            let dev = h.file_name().to_string_lossy().into_owned();
            let read = |f: &str| std::fs::read_to_string(format!("/sys/block/{dev}/{f}")).ok().map(|s| s.trim().to_string());
            let dm_name = read("dm/name");
            let uuid = read("dm/uuid").unwrap_or_default();
            let what = if uuid.starts_with("CRYPT-") {
                crate::tf!("LUKS unlocked as {}", dm_name.clone().unwrap_or_else(|| dev.clone()))
            } else if uuid.starts_with("LVM-") {
                crate::tf!("LVM volume {}", dm_name.clone().unwrap_or_else(|| dev.clone()))
            } else if dev.starts_with("md") {
                crate::tf!("RAID array {dev}")
            } else {
                format!("{} ({dev})", dm_name.clone().unwrap_or_else(|| dev.clone()))
            };
            let mount = crate::drives::linux_mount(&dev).map(|(p, fs)| format!(" → {p} ({fs})")).unwrap_or_default();
            out.push(format!("{}{what}{mount}", "  ".repeat(depth)));
            walk(&dev, depth + 1, out);
        }
    }
    let mut out = Vec::new();
    walk(name, 0, &mut out);
    out
}

#[cfg(not(target_os = "linux"))]
fn stack_of(_: &str) -> Vec<String> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drives::{Bus, Partition};
    use crate::fsprobe::{Fs, tests::make};
    use crate::partition::{Entry, KINDS, PartType};

    const M: u64 = 1 << 20;

    fn disk(size: u64) -> Disk {
        Disk {
            name: "sdz".into(),
            path: String::new(),
            model: "Test".into(),
            serial: None,
            bus: Bus::Sata,
            size,
            logical_sector: 512,
            physical_sector: 4096,
            rotational: Some(false),
            removable: false,
            is_system: false,
            partitions: vec![Partition {
                name: "sdz1".into(),
                path: "/dev/sdz1".into(),
                start: M,
                size: 100 * M,
                fs: Some("vfat".into()),
                mount: Some("/boot".into()),
                fs_total: None,
                fs_free: None,
            }],
        }
    }

    fn kind(l: &str) -> PartType {
        PartType::of(*KINDS.iter().find(|k| k.label == l).unwrap(), Style::Gpt).unwrap()
    }

    #[test]
    fn maps_partitions_gaps_and_problems() {
        let size = 512 * M;
        let mut img = vec![0u8; size as usize];
        let mut put = |at: u64, fs: Fs, len: u64| {
            let h = make(fs, len);
            img[at as usize..at as usize + h.len()].copy_from_slice(&h);
        };
        put(M, Fs::Fat32, 100 * M);
        // NTFS that claims to be larger than its 100 MiB partition.
        put(101 * M, Fs::Ntfs, 200 * M);
        let mut t = Table::blank(Some(Style::Gpt), 512, size / 512);
        let e = |n, s: u64, len: u64, l| Entry {
            number: n,
            start: s / 512,
            end: (s + len) / 512 - 1,
            ptype: kind(l),
            name: String::new(),
            guid: [n as u8; 16],
            attrs: 0,
            bootable: false,
        };
        t.entries.push(e(1, M, 100 * M, "EFI System"));
        t.entries.push(e(2, 101 * M, 100 * M, "Linux filesystem"));
        // Misaligned third partition (starts 1 sector into a MiB).
        t.entries.push(e(3, 300 * M + 512, 10 * M, "Linux filesystem"));
        let m = build(&disk(size), Some(&t), Some(img.as_slice()));
        assert_eq!(m.style, "GPT");
        let parts: Vec<&Row> = m.rows.iter().filter(|r| r.kind == RowKind::Partition).collect();
        assert_eq!(parts.len(), 3);
        assert_eq!(parts[0].probe.as_ref().unwrap().fs, Fs::Fat32);
        assert_eq!(parts[0].mount.as_deref(), Some("/boot"));
        assert!(parts[0].notes.is_empty(), "{:?}", parts[0].notes);
        assert!(parts[1].notes.iter().any(|n| n.contains("larger") || n.contains("only")), "{:?}", parts[1].notes);
        assert!(parts[1].notes.iter().any(|n| n.starts_with("Type says")));
        assert_eq!(parts[2].align, Align::Misaligned);
        // Gaps: 201..300 MiB and after partition 3.
        assert!(m.rows.iter().any(|r| r.kind == RowKind::Free && r.start == 201 * M));
        assert!(m.unallocated() > 150 * M);
        assert!(m.rows.windows(2).all(|w| w[0].start <= w[1].start));
    }
}
