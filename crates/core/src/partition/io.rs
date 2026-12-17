//! Reading, writing, backing up and restoring partition tables.
//!
//! Only two areas of a disk are ever touched: the first and the last MiB.
//! They hold the MBR, both GPT headers and both GPT entry arrays. Both are
//! loaded into a [`Window`]; tables are parsed and rendered in memory, and
//! written back only whole and sector-aligned. The same bytes are what a
//! backup file stores, so a restore puts back exactly what was there.

use super::{Entry, MIB, PartType, Style, Table, Target, WritePlan, usable_range};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

// ------------------------------------------------------------------ window

/// The head and tail areas of a disk, addressable by absolute offset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    pub total: u64,
    /// (absolute offset, bytes)
    pub regions: Vec<(u64, Vec<u8>)>,
    pos: u64,
}

impl Window {
    /// From regions read some other way (the clone reads them back from
    /// its destination).
    pub fn from_regions(total: u64, regions: Vec<(u64, Vec<u8>)>) -> Window {
        Window { total, regions, pos: 0 }
    }

    fn layout(total: u64) -> Vec<(u64, u64)> {
        if total <= 2 * MIB {
            vec![(0, total)]
        } else {
            vec![(0, MIB), (total - MIB, MIB)]
        }
    }

    pub fn load(f: &File, total: u64) -> io::Result<Window> {
        let mut regions = Vec::new();
        for (off, len) in Self::layout(total) {
            let mut buf = vec![0u8; len as usize];
            read_exact_at(f, &mut buf, off)?;
            regions.push((off, buf));
        }
        Ok(Window { total, regions, pos: 0 })
    }

    pub fn store(&self, f: &File) -> io::Result<()> {
        for (off, buf) in &self.regions {
            write_all_at(f, buf, *off)?;
        }
        f.sync_all()
    }

    fn slice(&mut self, off: u64, len: usize) -> io::Result<&mut [u8]> {
        for (start, buf) in &mut self.regions {
            if off >= *start && off + len as u64 <= *start + buf.len() as u64 {
                let rel = (off - *start) as usize;
                return Ok(&mut buf[rel..rel + len]);
            }
        }
        Err(io::Error::other(crate::tf!("access at byte {off} is outside the partition-table areas (unusual layout)"
        )))
    }

    fn fill(&mut self, off: u64, len: u64, byte: u8) -> io::Result<()> {
        self.slice(off, len as usize)?.fill(byte);
        Ok(())
    }

    pub fn sector0(&mut self) -> [u8; 512] {
        let mut b = [0u8; 512];
        b.copy_from_slice(self.slice(0, 512).expect("sector 0 is always loaded"));
        b
    }
}

impl Read for Window {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = buf.len().min(self.total.saturating_sub(self.pos) as usize);
        let pos = self.pos;
        buf[..n].copy_from_slice(self.slice(pos, n)?);
        self.pos += n as u64;
        Ok(n)
    }
}

impl Write for Window {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let pos = self.pos;
        self.slice(pos, buf.len())?.copy_from_slice(buf);
        self.pos += buf.len() as u64;
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Seek for Window {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let p = match to {
            SeekFrom::Start(p) => p as i128,
            SeekFrom::End(d) => self.total as i128 + d as i128,
            SeekFrom::Current(d) => self.pos as i128 + d as i128,
        };
        if p < 0 {
            return Err(io::Error::other(crate::t!("seek before start")));
        }
        self.pos = p as u64;
        Ok(self.pos)
    }
}

#[cfg(unix)]
fn read_exact_at(f: &File, buf: &mut [u8], off: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(f, buf, off)
}
#[cfg(unix)]
fn write_all_at(f: &File, buf: &[u8], off: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::write_all_at(f, buf, off)
}
#[cfg(windows)]
fn read_exact_at(f: &File, buf: &mut [u8], off: u64) -> io::Result<()> {
    let mut done = 0;
    while done < buf.len() {
        let n = std::os::windows::fs::FileExt::seek_read(f, &mut buf[done..], off + done as u64)?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        done += n;
    }
    Ok(())
}
#[cfg(windows)]
fn write_all_at(f: &File, buf: &[u8], off: u64) -> io::Result<()> {
    let mut done = 0;
    while done < buf.len() {
        let n = std::os::windows::fs::FileExt::seek_write(f, &buf[done..], off + done as u64)?;
        if n == 0 {
            return Err(io::ErrorKind::WriteZero.into());
        }
        done += n;
    }
    Ok(())
}

fn denied(e: io::Error) -> io::Error {
    if e.kind() == io::ErrorKind::PermissionDenied {
        io::Error::new(e.kind(), crate::tf!("permission denied ({})", crate::elevate_hint()))
    } else {
        e
    }
}

// ------------------------------------------------------------------ parse

const EXTENDED: [u8; 3] = [0x05, 0x0F, 0x85];

/// Parses the partition table held in `w`.
pub fn parse(w: &Window, sector: u64) -> Table {
    let mut w = w.clone();
    let total_sectors = w.total / sector;
    let s0 = w.sector0();
    let has_sig = s0[510] == 0x55 && s0[511] == 0xAA;

    w.pos = 0;
    match gptman::GPT::read_from(&mut w, sector) {
        Ok(gpt) => {
            let mut t = Table::blank(Some(Style::Gpt), sector, total_sectors);
            t.first_usable = gpt.header.first_usable_lba;
            t.last_usable = gpt.header.last_usable_lba;
            t.disk_id = gpt.header.disk_guid;
            for (i, p) in gpt.iter() {
                if p.is_used() {
                    t.entries.push(Entry {
                        number: i,
                        start: p.starting_lba,
                        end: p.ending_lba,
                        ptype: PartType::Gpt(p.partition_type_guid),
                        name: p.partition_name.as_str().to_string(),
                        guid: p.unique_partition_guid,
                        attrs: p.attribute_bits,
                        bootable: false,
                    });
                }
            }
            let (_, expect_last) = usable_range(Some(Style::Gpt), sector, total_sectors);
            let backup_lba = if gpt.header.is_primary() { gpt.header.backup_lba } else { gpt.header.primary_lba };
            if backup_lba != total_sectors - 1 || t.last_usable > expect_last {
                t.read_only = Some(
                    crate::t!("the GPT does not end at the end of the disk (cloned to a different-size disk?)").into(),
                );
            } else if !gpt.header.is_primary() {
                t.read_only = Some(crate::t!("the primary GPT header is damaged (only the backup is readable)").into());
            }
            return t;
        }
        Err(gptman::Error::InvalidSignature) => {}
        Err(e) if s0[450] == 0xEE || s0[466] == 0xEE => {
            let mut t = Table::blank(Some(Style::Gpt), sector, total_sectors);
            t.read_only = Some(crate::tf!("GPT is unreadable: {e}"));
            return t;
        }
        Err(_) => {}
    }

    if has_sig
        && let Some(t) = parse_mbr(&s0, sector, total_sectors) {
            return t;
        }

    let mut t = Table::blank(None, sector, total_sectors);
    if s0.iter().any(|&b| b != 0) {
        t.read_only = Some(
            crate::t!("sector 0 holds data that is not a partition table (a filesystem written to the whole disk?)").into(),
        );
    }
    t
}

fn parse_mbr(s0: &[u8; 512], sector: u64, total: u64) -> Option<Table> {
    let mut t = Table::blank(Some(Style::Mbr), sector, total);
    t.disk_id = [0; 16];
    t.disk_id[..4].copy_from_slice(&s0[440..444]);
    for n in 0..4u32 {
        let e = &s0[446 + 16 * n as usize..462 + 16 * n as usize];
        let boot = e[0];
        let id = e[4];
        let lba = u32::from_le_bytes(e[8..12].try_into().unwrap()) as u64;
        let len = u32::from_le_bytes(e[12..16].try_into().unwrap()) as u64;
        if boot != 0 && boot != 0x80 {
            return None; // not an MBR (e.g. a FAT boot sector)
        }
        if id == 0 || len == 0 {
            continue;
        }
        if lba == 0 || lba + len > total {
            return None;
        }
        if id == 0xEE {
            t.read_only = Some(crate::t!("protective MBR found but the GPT behind it is missing").into());
        }
        if EXTENDED.contains(&id) {
            t.read_only = Some(crate::t!("has extended / logical partitions (editing those is not supported)").into());
        }
        t.entries.push(Entry {
            number: n + 1,
            start: lba,
            end: lba + len - 1,
            ptype: PartType::Mbr(id),
            name: String::new(),
            guid: [0; 16],
            attrs: 0,
            bootable: boot == 0x80,
        });
    }
    Some(t)
}

pub fn read_table(target: &Target) -> io::Result<Table> {
    let f = File::open(&target.path).map_err(denied)?;
    let w = Window::load(&f, target.size)?;
    Ok(parse(&w, target.sector))
}

// ------------------------------------------------------------------ render

fn chs(lba: u64) -> [u8; 3] {
    let (h, s) = (255u64, 63u64);
    let c = lba / (h * s);
    if c > 1023 {
        return [0xFE, 0xFF, 0xFF];
    }
    let head = (lba / s) % h;
    let sec = lba % s + 1;
    [head as u8, (sec as u8) | (((c >> 2) & 0xC0) as u8), c as u8]
}

/// Writes `after` into `w`, which currently holds `before`.
pub fn render(w: &mut Window, before: &Table, after: &Table) -> io::Result<()> {
    let ss = after.sector;
    let total_sectors = w.total / ss;
    // A damaged (read-only) table is always rewritten from scratch.
    let fresh = before.style != after.style || before.disk_id != after.disk_id || before.read_only.is_some();
    let gpt_span = 1 + (128 * 128u64).div_ceil(ss); // header + entries

    // Clear the other style's leftovers so no tool sees a stale table.
    if fresh {
        if before.style == Some(Style::Gpt) || after.style == Some(Style::Gpt) {
            w.fill(ss, gpt_span * ss, 0)?;
            w.fill((total_sectors - gpt_span) * ss, gpt_span * ss, 0)?;
        }
        // Partition entries + signature in sector 0; boot code is kept.
        w.fill(446, 66, 0)?;
    }

    match after.style {
        Some(Style::Gpt) => {
            let to_io = |e: gptman::Error| io::Error::other(e.to_string());
            if fresh {
                w.seek(SeekFrom::Start(0))?;
                gptman::GPT::write_protective_mbr_into(w, ss).map_err(to_io)?;
            }
            w.seek(SeekFrom::Start(0))?;
            let mut gpt = if fresh {
                gptman::GPT::new_from(w, ss, after.disk_id).map_err(to_io)?
            } else {
                gptman::GPT::read_from(w, ss).map_err(to_io)?
            };
            for i in 1..=gpt.header.number_of_partition_entries {
                gpt[i] = gptman::GPTPartitionEntry::empty();
            }
            for e in &after.entries {
                let PartType::Gpt(ty) = e.ptype else {
                    return Err(io::Error::other(crate::t!("MBR type on a GPT disk")));
                };
                gpt[e.number] = gptman::GPTPartitionEntry {
                    partition_type_guid: ty,
                    unique_partition_guid: e.guid,
                    starting_lba: e.start,
                    ending_lba: e.end,
                    attribute_bits: e.attrs,
                    partition_name: e.name.as_str().into(),
                };
            }
            w.seek(SeekFrom::Start(0))?;
            gpt.write_into(w).map_err(to_io)?;
        }
        Some(Style::Mbr) => {
            let s0 = w.slice(0, 512)?;
            s0[440..444].copy_from_slice(&after.disk_id[..4]);
            s0[446..510].fill(0);
            for e in &after.entries {
                let PartType::Mbr(id) = e.ptype else {
                    return Err(io::Error::other(crate::t!("GPT type on an MBR disk")));
                };
                let o = 446 + 16 * (e.number as usize - 1);
                s0[o] = if e.bootable { 0x80 } else { 0 };
                s0[o + 1..o + 4].copy_from_slice(&chs(e.start));
                s0[o + 4] = id;
                s0[o + 5..o + 8].copy_from_slice(&chs(e.end));
                s0[o + 8..o + 12].copy_from_slice(&(e.start as u32).to_le_bytes());
                s0[o + 12..o + 16].copy_from_slice(&(e.sectors() as u32).to_le_bytes());
            }
            s0[510] = 0x55;
            s0[511] = 0xAA;
        }
        None => return Err(io::Error::other(crate::t!("no partition table style"))),
    }

    // Self-check before anything reaches the disk.
    let got = parse(w, ss);
    if !same(&got, after) {
        return Err(io::Error::other(crate::t!("internal check failed: rendered table differs from the plan")));
    }
    Ok(())
}

/// Tables are equal in everything that is written to disk.
pub fn same(a: &Table, b: &Table) -> bool {
    let key = |t: &Table| {
        let mut e = t.entries.clone();
        e.sort_by_key(|e| e.number);
        (t.style, t.disk_id, t.first_usable, t.last_usable, e)
    };
    key(a) == key(b)
}

// ------------------------------------------------------------------ backup

pub(crate) const MAGIC: &[u8; 8] = b"DSPTBAK1";

pub fn backup_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("DISKSIGHT_BACKUP_DIR") {
        return PathBuf::from(d);
    }
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")));
    base.unwrap_or_else(std::env::temp_dir).join("disksight").join("backups")
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Saves `w` (as read from `target`, before any change) to a new file.
pub fn write_backup(target: &Target, w: &Window) -> io::Result<PathBuf> {
    let dir = backup_dir();
    std::fs::create_dir_all(&dir)?;
    let stem: String = Path::new(&target.path)
        .file_name()
        .map_or("disk".into(), |n| n.to_string_lossy().into_owned())
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    let ts = now();
    let mut out = Vec::new();
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&w.total.to_le_bytes());
    out.extend_from_slice(&target.sector.to_le_bytes());
    out.extend_from_slice(&ts.to_le_bytes());
    let p = target.path.as_bytes();
    out.extend_from_slice(&(p.len() as u32).to_le_bytes());
    out.extend_from_slice(p);
    out.extend_from_slice(&(w.regions.len() as u32).to_le_bytes());
    for (off, buf) in &w.regions {
        out.extend_from_slice(&off.to_le_bytes());
        out.extend_from_slice(&(buf.len() as u64).to_le_bytes());
        out.extend_from_slice(buf);
    }
    // create_new: never overwrite a backup; pick the next free name.
    let mut n = 0;
    loop {
        let path = if n == 0 { dir.join(format!("{stem}-{ts}.ptbak")) } else { dir.join(format!("{stem}-{ts}-{n}.ptbak")) };
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut f) => {
                f.write_all(&out)?;
                f.sync_all()?;
                return Ok(path);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && n < 1000 => n += 1,
            Err(e) => return Err(e),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Backup {
    pub file: PathBuf,
    pub source_path: String,
    pub created: u64,
    pub sector: u64,
    pub window: Window,
}

pub fn read_backup(file: &Path) -> io::Result<Backup> {
    let data = std::fs::read(file)?;
    let bad = || io::Error::other(crate::t!("not a DiskSight partition-table backup (or damaged)"));
    let mut p = 0usize;
    let mut take = |n: usize| -> io::Result<&[u8]> {
        let s = data.get(p..p + n).ok_or_else(bad)?;
        p += n;
        Ok(s)
    };
    if take(8)? != MAGIC {
        return Err(bad());
    }
    let u64_ = |b: &[u8]| u64::from_le_bytes(b.try_into().unwrap());
    let total = u64_(take(8)?);
    let sector = u64_(take(8)?);
    let created = u64_(take(8)?);
    let plen = u32::from_le_bytes(take(4)?.try_into().unwrap()) as usize;
    let source_path = String::from_utf8_lossy(take(plen)?).into_owned();
    let n = u32::from_le_bytes(take(4)?.try_into().unwrap());
    let mut regions = Vec::new();
    for _ in 0..n {
        let off = u64_(take(8)?);
        let len = u64_(take(8)?) as usize;
        regions.push((off, take(len)?.to_vec()));
    }
    if regions.iter().map(|(o, _)| *o).collect::<Vec<_>>()
        != Window::layout(total).iter().map(|(o, _)| *o).collect::<Vec<_>>()
    {
        return Err(bad());
    }
    Ok(Backup {
        file: file.to_path_buf(),
        source_path,
        created,
        sector,
        window: Window { total, regions, pos: 0 },
    })
}

// ------------------------------------------------------------------ apply

pub(crate) fn open_rw(path: &str) -> io::Result<File> {
    let mut o = OpenOptions::new();
    o.read(true).write(true);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
        // O_EXCL on a block device fails with EBUSY if anything (a
        // mount, LVM, swap) holds it: a last kernel-level guard.
        if std::fs::metadata(path)?.file_type().is_block_device() {
            o.custom_flags(libc::O_EXCL);
        }
    }
    o.open(path).map_err(|e| {
        if e.raw_os_error() == Some(16) && cfg!(target_os = "linux") {
            io::Error::other(crate::t!("the disk is busy (in use by a mount, swap, LVM or another program)"))
        } else {
            denied(e)
        }
    })
}

/// Asks the OS to re-read the partition table.
fn reload(f: &File, target: &Target) -> Option<Result<(), String>> {
    target.disk.as_ref()?;
    Some(reload_disk(f))
}

pub(crate) fn reload_disk(f: &File) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        const BLKRRPART: libc::c_ulong = 0x125F;
        if unsafe { libc::ioctl(f.as_raw_fd(), BLKRRPART as _, 0) } != 0 {
            return Err(crate::tf!("the kernel could not re-read the table ({}); reboot to use the new layout",
                io::Error::last_os_error()
            ));
        }
        Ok(())
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        const IOCTL_DISK_UPDATE_PROPERTIES: u32 = 0x0007_0140;
        crate::win::ioctl_raw(f.as_raw_handle() as _, IOCTL_DISK_UPDATE_PROPERTIES, &[], 0)
            .map(|_| ())
            .map_err(|e| crate::tf!("Windows could not refresh the disk ({e}); reboot to use the new layout"))
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = f;
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct Report {
    pub backup: PathBuf,
    /// `None` for image files; `Some(Err)` when the OS did not pick up
    /// the new table (reboot needed).
    pub reloaded: Option<Result<(), String>>,
}

/// Writes a plan. Re-checks the blockers, verifies the disk still holds
/// the table the plan was made from, saves a backup, writes, reloads and
/// verifies.
pub fn apply(plan: &WritePlan) -> Result<Report, String> {
    let blockers = super::safety::blockers(&plan.target);
    if !blockers.is_empty() {
        return Err(blockers.join("; "));
    }
    if plan.changes.is_empty() {
        return Err(crate::t!("there are no changes to write").into());
    }
    write_window(&plan.target, &plan.before, |w| {
        render(w, &plan.before, &plan.after)
            .map_err(|e| e.to_string())
            .map(|_| plan.after.clone())
    })
}

/// Shared write path: open, check current table, back up, change, store,
/// reload, verify.
fn write_window(
    target: &Target,
    expect_before: &Table,
    change: impl FnOnce(&mut Window) -> Result<Table, String>,
) -> Result<Report, String> {
    // Windows: save and set aside the disk's volumes first, held until the
    // new table is verified (see win::lock_disk_volumes).
    #[cfg(windows)]
    let _locks = match target.disk.as_ref().and_then(|d| d.name.strip_prefix("PhysicalDrive")?.parse::<u32>().ok()) {
        Some(n) => crate::win::lock_disk_volumes(n).map_err(|e| crate::tf!("nothing written: {e}"))?,
        None => Vec::new(),
    };
    let f = open_rw(&target.path).map_err(|e| e.to_string())?;
    let mut w = Window::load(&f, target.size).map_err(|e| crate::tf!("read failed: {e}"))?;
    if !same(&parse(&w, target.sector), expect_before) {
        return Err(crate::t!("the partition table on disk changed since it was read — reopen the disk").into());
    }
    let backup = write_backup(target, &w).map_err(|e| crate::tf!("backup failed, nothing written: {e}"))?;
    let expect_after = change(&mut w)?;
    w.store(&f)
        .map_err(|e| crate::tf!("WRITE FAILED: {e}. Restore from {}", backup.display()))?;
    let reloaded = reload(&f, target);
    drop(f);

    let f = File::open(&target.path).map_err(|e| e.to_string())?;
    let check = Window::load(&f, target.size).map_err(|e| e.to_string())?;
    if !same(&parse(&check, target.sector), &expect_after) {
        return Err(crate::tf!("verification failed: the disk does not show the expected table. Restore from {}",
            backup.display()
        ));
    }
    Ok(Report { backup, reloaded })
}

// ------------------------------------------------------------------ restore

#[derive(Debug, Clone)]
pub struct RestorePlan {
    pub target: Target,
    pub backup: Backup,
    /// Table currently on the disk.
    pub current: Table,
    /// Table inside the backup.
    pub restored: Table,
    pub blockers: Vec<String>,
}

impl RestorePlan {
    pub fn ok(&self) -> bool {
        self.blockers.is_empty()
    }
    pub fn describe(&self) -> String {
        let list = |t: &Table| {
            if t.entries.is_empty() {
                return crate::t!("    (no partitions)\n").to_string();
            }
            let mut e = t.entries.clone();
            e.sort_by_key(|e| e.start);
            e.iter().map(|e| format!("    {}\n", t.describe_entry(e))).collect()
        };
        let style = |t: &Table| t.style.map_or(crate::t!("no table"), Style::label);
        let mut s = crate::tf!("Restore {} from backup {}\n(taken from {} at unix time {}).\nNow ({}):\n{}After restore ({}):\n{}The current table is backed up first.",
            self.target.path,
            self.backup.file.display(),
            self.backup.source_path,
            self.backup.created,
            style(&self.current),
            list(&self.current),
            style(&self.restored),
            list(&self.restored),
        );
        for b in &self.blockers {
            s.push_str(&format!("\n✗ {b}"));
        }
        s
    }
}

/// Dry run of restoring `file` onto `target`.
pub fn restore_plan(file: &Path, target: &Target) -> io::Result<RestorePlan> {
    let backup = read_backup(file)?;
    let current = read_table(target)?;
    let restored = parse(&backup.window, backup.sector);
    let mut blockers = super::safety::blockers(target);
    if backup.window.total != target.size {
        blockers.push(crate::t!("the backup was taken from a disk of a different size").into());
    }
    if backup.sector != target.sector {
        blockers.push(crate::t!("the backup was taken from a disk with a different sector size").into());
    }
    Ok(RestorePlan { target: target.clone(), backup, current, restored, blockers })
}

pub fn restore(plan: &RestorePlan) -> Result<Report, String> {
    let blockers = super::safety::blockers(&plan.target);
    if !blockers.is_empty() || !plan.ok() {
        return Err(plan.blockers.iter().chain(&blockers).cloned().collect::<Vec<_>>().join("; "));
    }
    let restored = plan.restored.clone();
    let regions = plan.backup.window.regions.clone();
    write_window(&plan.target, &plan.current, move |w| {
        w.regions = regions;
        Ok(restored)
    })
}
