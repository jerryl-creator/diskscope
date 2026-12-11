//! FAT12/16/32 and exFAT for file recovery: USB sticks, SD cards and
//! camera cards, where most lost photos are.
//!
//! **FAT.** Deleting a file sets the first byte of its directory entry to
//! 0xE5 and frees its cluster chain in the FAT. The entry keeps the rest
//! of the name, the size and the first cluster, but the chain is gone, so
//! a deleted file is read as one piece from its first cluster (true for
//! most files, which are written in one go). Each of those clusters is
//! checked in the FAT: one in use again belongs to another file now. The
//! lost first letter usually comes back from the long-name checksum.
//!
//! **exFAT.** Deleting clears the "in use" bit of the entry set and the
//! file's clusters in the allocation bitmap; name, size, first cluster and
//! the "stored in one piece" flag stay, so most deleted files are exact.

use super::{Condition, Data, Item, Listing, Run, Used};
use crate::rawio::Volume;
use std::collections::HashSet;
use std::io;

const MAX_ITEMS: usize = 2_000_000;
const MAX_DEPTH: usize = 64;

fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_string())
}

fn u16_at(b: &[u8], o: usize) -> u16 {
    crate::rawio::u16_le(b, o)
}
fn u32_at(b: &[u8], o: usize) -> u32 {
    crate::rawio::u32_le(b, o)
}
fn u64_at(b: &[u8], o: usize) -> u64 {
    crate::rawio::u64_le(b, o)
}

/// DOS date and time (local time, taken as UTC) to Unix seconds.
fn dos_time(date: u16, time: u16) -> u32 {
    if date == 0 {
        return 0;
    }
    let (y, m, d) = (1980 + (date >> 9) as i64, ((date >> 5) & 15).clamp(1, 12) as i64, (date & 31).max(1) as i64);
    let secs = super::unix_time(y, m, d, (time >> 11) as i64, ((time >> 5) & 63) as i64, (time & 31) as i64 * 2);
    secs.clamp(0, u32::MAX as i64) as u32
}

/// Consecutive clusters (numbered from 2) as runs; `Run::lcn` counts from
/// the start of the data area, which is `Listing::base`.
fn runs_of(clusters: &[u32]) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    for &c in clusters {
        let lcn = (c - 2) as u64;
        match runs.last_mut() {
            Some(r) if r.lcn.map(|l| l + r.clusters) == Some(lcn) => r.clusters += 1,
            _ => runs.push(Run { lcn: Some(lcn), clusters: 1 }),
        }
    }
    runs
}

/// How much of `clusters` is in use by something else now.
fn condition(size: u64, clusters: &[u32], in_use: impl Fn(u32) -> bool) -> Condition {
    if size == 0 {
        return Condition::Empty;
    }
    if clusters.is_empty() {
        return Condition::Overwritten;
    }
    let used = clusters.iter().filter(|&&c| in_use(c)).count();
    match used {
        0 => Condition::Good,
        n if n == clusters.len() => Condition::Overwritten,
        n => Condition::Partial((n * 100 / clusters.len()).clamp(1, 99) as u8),
    }
}

// ------------------------------------------------------------------ FAT

struct Fat {
    kind: u8, // 12, 16 or 32
    cluster: u64,
    /// Byte offset of cluster 2.
    data: u64,
    /// Highest valid cluster number.
    max: u32,
    table: Vec<u8>,
    /// FAT12/16: the fixed root directory (offset, bytes).
    root_fixed: Option<(u64, u64)>,
    root_cluster: u32,
}

impl Fat {
    fn open(vol: &(impl Volume + ?Sized)) -> io::Result<Fat> {
        let mut b = [0u8; 512];
        vol.read_at(0, &mut b)?;
        let bps = u16_at(&b, 11) as u64;
        let spc = b[13] as u64;
        let reserved = u16_at(&b, 14) as u64;
        let nfats = b[16] as u64;
        let root_entries = u16_at(&b, 17) as u64;
        let total = match u16_at(&b, 19) {
            0 => u32_at(&b, 32) as u64,
            n => n as u64,
        };
        let fatsz = match u16_at(&b, 22) {
            0 => u32_at(&b, 36) as u64,
            n => n as u64,
        };
        if !bps.is_power_of_two() || !(512..=4096).contains(&bps) || !spc.is_power_of_two() || reserved == 0 || nfats == 0 || fatsz == 0 {
            return Err(bad(crate::t!("not a FAT volume")));
        }
        let root_sectors = (root_entries * 32).div_ceil(bps);
        let data_sector = reserved + nfats * fatsz + root_sectors;
        let count = total.saturating_sub(data_sector) / spc;
        let kind = if count < 4085 { 12 } else if count < 65_525 { 16 } else { 32 };
        let fat_bytes = (fatsz * bps).min(256 << 20);
        let mut table = vec![0u8; fat_bytes as usize];
        vol.read_at(reserved * bps, &mut table)?;
        let max = (count + 1).min(u32::MAX as u64 - 16) as u32;
        Ok(Fat {
            kind,
            cluster: spc * bps,
            data: data_sector * bps,
            max,
            table,
            root_fixed: (kind != 32).then(|| ((reserved + nfats * fatsz) * bps, root_sectors * bps)),
            root_cluster: if kind == 32 { u32_at(&b, 44) } else { 0 },
        })
    }

    fn entry(&self, c: u32) -> Option<u32> {
        let c = c as usize;
        match self.kind {
            12 => {
                let o = c + c / 2;
                let v = u16::from_le_bytes([*self.table.get(o)?, *self.table.get(o + 1)?]) as u32;
                Some(if c & 1 == 1 { v >> 4 } else { v & 0xFFF })
            }
            16 => self.table.get(c * 2..c * 2 + 2).map(|s| u16::from_le_bytes([s[0], s[1]]) as u32),
            _ => self.table.get(c * 4..c * 4 + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]) & 0x0FFF_FFFF),
        }
    }

    fn valid(&self, c: u32) -> bool {
        (2..=self.max).contains(&c)
    }

    fn in_use(&self, c: u32) -> bool {
        self.entry(c).is_some_and(|v| v != 0)
    }

    /// Cluster chain from `start`, stopping at end of chain, a bad link or a loop.
    fn chain(&self, start: u32, limit: usize) -> Vec<u32> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut c = start;
        while self.valid(c) && out.len() < limit && seen.insert(c) {
            out.push(c);
            match self.entry(c) {
                Some(n) if self.valid(n) => c = n,
                _ => break,
            }
        }
        out
    }

    fn read_clusters(&self, vol: &(impl Volume + ?Sized), clusters: &[u32]) -> Vec<u8> {
        let mut out = Vec::new();
        for &c in clusters {
            let mut buf = vec![0u8; self.cluster as usize];
            if vol.read_at(self.data + (c as u64 - 2) * self.cluster, &mut buf).is_err() {
                break;
            }
            out.extend_from_slice(&buf);
        }
        out
    }
}

/// Short-name checksum used by long-name entries.
fn lfn_checksum(short: &[u8]) -> u8 {
    short[..11].iter().fold(0u8, |sum, &b| (sum >> 1).wrapping_add(sum << 7).wrapping_add(b))
}

fn short_name(e: &[u8], first: Option<u8>) -> String {
    let lower = |s: &[u8], on: bool| {
        let t = String::from_utf8_lossy(s).trim_end().to_string();
        if on { t.to_lowercase() } else { t }
    };
    let mut base = e[..8].to_vec();
    base[0] = match first {
        Some(b) => b,
        None if e[0] == 0x05 => 0xE5,
        None => e[0],
    };
    let base = lower(&base, e[12] & 0x08 != 0);
    let ext = lower(&e[8..11], e[12] & 0x10 != 0);
    if ext.is_empty() { base } else { format!("{base}.{ext}") }
}

/// Text of collected long-name entries (stored last part first).
fn lfn_text(parts: &[[u8; 32]]) -> String {
    let mut units = Vec::new();
    for p in parts.iter().rev() {
        for (a, b) in [(1, 11), (14, 26), (28, 32)] {
            units.extend(p[a..b].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])));
        }
    }
    let end = units.iter().position(|&u| u == 0 || u == 0xFFFF).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

struct Walk<'a, V: Volume + ?Sized> {
    vol: &'a V,
    fat: &'a Fat,
    items: Vec<Item>,
    seen_dirs: HashSet<u32>,
}

impl<V: Volume + ?Sized> Walk<'_, V> {
    fn dir(&mut self, bytes: &[u8], folder: &str, depth: usize, parent_deleted: bool) {
        // One copy of the folder's path for all its files.
        let here: std::sync::Arc<str> = folder.into();
        let mut lfn: Vec<[u8; 32]> = Vec::new();
        for e in bytes.as_chunks::<32>().0 {
            if e[0] == 0 || self.items.len() >= MAX_ITEMS {
                break; // end of directory
            }
            let attr = e[11];
            if attr == 0x0F {
                let mut p = [0u8; 32];
                p.copy_from_slice(e);
                lfn.push(p);
                continue;
            }
            let parts = std::mem::take(&mut lfn);
            if attr & 0x08 != 0 || e[0] == b'.' {
                continue; // volume label, "." and ".."
            }
            let deleted = e[0] == 0xE5 || parent_deleted;
            // Long name: for a deleted entry the checksum also gives back
            // the first letter the deletion overwrote.
            let mut first = None;
            let long = parts.first().and_then(|p| {
                let chk = p[13];
                if e[0] == 0xE5 {
                    let mut s = [0u8; 11];
                    s.copy_from_slice(&e[..11]);
                    (0x20u8..=0xFF).find(|&b| {
                        s[0] = b;
                        lfn_checksum(&s) == chk
                    })
                    .map(|b| first = Some(b))?;
                } else if lfn_checksum(e) != chk {
                    return None;
                }
                Some(lfn_text(&parts)).filter(|t| !t.is_empty())
            });
            let name = long.unwrap_or_else(|| short_name(e, first.or((e[0] == 0xE5).then_some(b'_'))));
            let start = ((u16_at(e, 20) as u32) << 16 | u16_at(e, 26) as u32) & if self.fat.kind == 32 { 0x0FFF_FFFF } else { 0xFFFF };
            let modified = dos_time(u16_at(e, 24), u16_at(e, 22));
            if attr & 0x10 != 0 {
                if depth >= MAX_DEPTH || !self.fat.valid(start) || !self.seen_dirs.insert(start) {
                    continue;
                }
                let clusters = if deleted {
                    // A freed folder: read its first clusters, if nobody reused them.
                    (start..=self.fat.max).take(16).take_while(|&c| !self.fat.in_use(c)).collect()
                } else {
                    self.fat.chain(start, 1 << 16)
                };
                let sub = self.fat.read_clusters(self.vol, &clusters);
                let path = if folder.is_empty() { name } else { format!("{folder}/{name}") };
                self.dir(&sub, &path, depth + 1, deleted);
                continue;
            }
            let size = u32_at(e, 28) as u64;
            let need = size.div_ceil(self.fat.cluster) as usize;
            let (clusters, cond) = if !deleted {
                (self.fat.chain(start, need.max(1)), Condition::Good)
            } else if size > 0 && self.fat.valid(start) {
                let c: Vec<u32> = (start..).take(need).filter(|&c| c <= self.fat.max).collect();
                let cond = if c.len() < need { Condition::Incomplete } else { condition(size, &c, |c| self.fat.in_use(c)) };
                (c, cond)
            } else {
                (Vec::new(), condition(size, &[], |_| false))
            };
            let data = if clusters.is_empty() && size > 0 { Data::Missing } else { Data::Runs(runs_of(&clusters)) };
            self.items.push(Item {
                record: self.items.len() as u64,
                name,
                folder: here.clone(),
                size,
                modified,
                deleted,
                condition: cond,
                data,
            });
        }
    }
}

pub(super) fn list_fat(vol: &(impl Volume + ?Sized)) -> io::Result<Listing> {
    let fat = Fat::open(vol)?;
    let root = match fat.root_fixed {
        Some((off, len)) => {
            let mut b = vec![0u8; len.min(4 << 20) as usize];
            vol.read_at(off, &mut b)?;
            b
        }
        None => fat.read_clusters(vol, &fat.chain(fat.root_cluster, 1 << 16)),
    };
    let mut w = Walk { vol, fat: &fat, items: Vec::new(), seen_dirs: HashSet::new() };
    w.dir(&root, "", 0, false);
    let items = w.items;
    let deleted = items.iter().filter(|i| i.deleted).count();
    Ok(Listing {
        deleted,
        cluster: fat.cluster,
        base: fat.data,
        note: (deleted > 0).then(|| {
            crate::t!("FAT does not keep the cluster list of a deleted file: it is read as one piece from its first cluster, which holds for most files written in one go.").into()
        }),
        items,
    })
}

/// Clusters in use according to the FAT (one bit per cluster from 2).
pub(super) fn used_fat(vol: &(impl Volume + ?Sized)) -> io::Result<Used> {
    let fat = Fat::open(vol)?;
    let mut bits = vec![0u8; (fat.max as usize).saturating_sub(1).div_ceil(8)];
    for c in 2..=fat.max {
        if fat.in_use(c) {
            let i = (c - 2) as usize;
            bits[i / 8] |= 1 << (i % 8);
        }
    }
    Ok(Used { start: fat.data, cluster: fat.cluster, bits })
}

// ------------------------------------------------------------------ exFAT

struct ExFat {
    cluster: u64,
    heap: u64,
    count: u32,
    fat: Vec<u8>,
    bitmap: Vec<u8>,
}

impl ExFat {
    fn valid(&self, c: u32) -> bool {
        c >= 2 && c - 2 < self.count
    }
    fn in_use(&self, c: u32) -> bool {
        let i = (c - 2) as usize;
        self.bitmap.get(i / 8).is_some_and(|b| b & (1 << (i % 8)) != 0)
    }
    fn chain(&self, start: u32, limit: usize) -> Vec<u32> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut c = start;
        while self.valid(c) && out.len() < limit && seen.insert(c) {
            out.push(c);
            match self.fat.get(c as usize * 4..c as usize * 4 + 4) {
                Some(s) => {
                    let n = u32::from_le_bytes([s[0], s[1], s[2], s[3]]);
                    if !self.valid(n) {
                        break;
                    }
                    c = n;
                }
                None => break,
            }
        }
        out
    }
    fn clusters(&self, start: u32, len: u64, contiguous: bool) -> Vec<u32> {
        let need = len.div_ceil(self.cluster).min(self.count as u64) as usize;
        if contiguous {
            (start..).take(need).take_while(|&c| self.valid(c)).collect()
        } else {
            self.chain(start, need)
        }
    }
    fn read(&self, vol: &(impl Volume + ?Sized), clusters: &[u32], max: usize) -> Vec<u8> {
        let mut out = Vec::new();
        for &c in clusters {
            if out.len() >= max {
                break;
            }
            let mut buf = vec![0u8; self.cluster as usize];
            if vol.read_at(self.heap + (c as u64 - 2) * self.cluster, &mut buf).is_err() {
                break;
            }
            out.extend_from_slice(&buf);
        }
        out
    }
}

fn open_exfat(vol: &(impl Volume + ?Sized)) -> io::Result<(ExFat, Vec<u8>)> {
    let mut b = [0u8; 512];
    vol.read_at(0, &mut b)?;
    if &b[3..11] != b"EXFAT   " {
        return Err(bad(crate::t!("not an exFAT volume")));
    }
    let (bps_shift, spc_shift) = (b[108] as u32, b[109] as u32);
    if !(9..=12).contains(&bps_shift) || bps_shift + spc_shift > 25 {
        return Err(bad(crate::t!("unusual exFAT geometry")));
    }
    let sector = 1u64 << bps_shift;
    let cluster = sector << spc_shift;
    let count = u32_at(&b, 92);
    let fat_len = (u32_at(&b, 84) as u64 * sector).min((count as u64 + 2) * 4).min(256 << 20);
    let mut fat = vec![0u8; fat_len as usize];
    vol.read_at(u32_at(&b, 80) as u64 * sector, &mut fat)?;
    let mut x = ExFat { cluster, heap: u32_at(&b, 88) as u64 * sector, count, fat, bitmap: Vec::new() };
    let root_clusters = x.chain(u32_at(&b, 96), 1 << 16);
    let root = x.read(vol, &root_clusters, 64 << 20);
    // Allocation bitmap (entry 0x81 in the root folder).
    if let Some(e) = root.as_chunks::<32>().0.iter().find(|e| e[0] == 0x81) {
        let len = u64_at(e, 24).min(count as u64 / 8 + 1);
        let cl = x.clusters(u32_at(e, 20), len, true);
        let mut bm = x.read(vol, &cl, len as usize);
        bm.truncate(len as usize);
        x.bitmap = bm;
    }
    Ok((x, root))
}

pub(super) fn list_exfat(vol: &(impl Volume + ?Sized)) -> io::Result<Listing> {
    let (x, root) = open_exfat(vol)?;
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    exfat_dir(vol, &x, &root, "", 0, false, &mut items, &mut seen);
    let deleted = items.iter().filter(|i: &&Item| i.deleted).count();
    Ok(Listing {
        deleted,
        cluster: x.cluster,
        base: x.heap,
        note: x.bitmap.is_empty().then(|| crate::t!("The allocation bitmap could not be read, so it is unknown whether deleted files were overwritten.").into()),
        items,
    })
}

/// Clusters in use according to the exFAT allocation bitmap.
pub(super) fn used_exfat(vol: &(impl Volume + ?Sized)) -> io::Result<Used> {
    let (x, _) = open_exfat(vol)?;
    if x.bitmap.is_empty() {
        return Err(bad(crate::t!("the allocation bitmap could not be read")));
    }
    Ok(Used { start: x.heap, cluster: x.cluster, bits: x.bitmap })
}

#[allow(clippy::too_many_arguments)]
fn exfat_dir(
    vol: &(impl Volume + ?Sized),
    x: &ExFat,
    bytes: &[u8],
    folder: &str,
    depth: usize,
    parent_deleted: bool,
    items: &mut Vec<Item>,
    seen: &mut HashSet<u32>,
) {
    // One copy of the folder's path for all its files.
    let here: std::sync::Arc<str> = folder.into();
    let entries: Vec<&[u8]> = bytes.as_chunks::<32>().0.iter().map(|e| e.as_slice()).collect();
    let mut i = 0;
    while i < entries.len() && items.len() < MAX_ITEMS {
        let e = entries[i];
        if e[0] == 0 {
            break;
        }
        // File entry: 0x85 in use, 0x05 deleted.
        if e[0] & 0x7F != 0x05 {
            i += 1;
            continue;
        }
        let deleted = e[0] & 0x80 == 0 || parent_deleted;
        let secondary = e[1] as usize;
        let Some(stream) = entries.get(i + 1).filter(|s| s[0] & 0x7F == 0x40) else {
            i += 1;
            continue;
        };
        let name_len = stream[3] as usize;
        let mut units = Vec::new();
        for n in entries.iter().skip(i + 2).take(secondary.saturating_sub(1)).take_while(|n| n[0] & 0x7F == 0x41) {
            units.extend(n[2..32].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])));
        }
        units.truncate(name_len);
        let name = String::from_utf16_lossy(&units);
        i += 1 + secondary.max(1);
        if name.is_empty() {
            continue;
        }
        let ts = u32_at(e, 12);
        let modified = dos_time((ts >> 16) as u16, ts as u16);
        let contiguous = stream[1] & 0x02 != 0;
        let start = u32_at(stream, 20);
        let size = u64_at(stream, 24);
        let is_dir = u16_at(e, 4) & 0x10 != 0;
        if is_dir {
            if depth >= MAX_DEPTH || !x.valid(start) || !seen.insert(start) {
                continue;
            }
            let cl = x.clusters(start, size.max(x.cluster), contiguous || deleted);
            if deleted && cl.iter().any(|&c| x.in_use(c)) {
                continue; // reused by something else
            }
            let sub = x.read(vol, &cl, 64 << 20);
            let path = if folder.is_empty() { name } else { format!("{folder}/{name}") };
            exfat_dir(vol, x, &sub, &path, depth + 1, deleted, items, seen);
            continue;
        }
        // A deleted fragmented file may still have its FAT chain; check it
        // is long enough, else read it as one piece.
        let mut cl = if size == 0 || !x.valid(start) { Vec::new() } else { x.clusters(start, size, contiguous) };
        let need = size.div_ceil(x.cluster) as usize;
        if deleted && !contiguous && cl.len() < need && x.valid(start) {
            cl = x.clusters(start, size, true);
        }
        let cond = if !deleted {
            Condition::Good
        } else if cl.len() < need {
            Condition::Incomplete
        } else {
            condition(size, &cl, |c| x.in_use(c))
        };
        let data = if cl.is_empty() && size > 0 { Data::Missing } else { Data::Runs(runs_of(&cl)) };
        items.push(Item {
            record: items.len() as u64,
            name,
            folder: here.clone(),
            size,
            modified,
            deleted,
            condition: cond,
            data,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dos_dates() {
        // 2024-03-05 13:45:30
        let date = ((2024 - 1980) << 9 | 3 << 5 | 5) as u16;
        let time = (13 << 11 | 45 << 5 | 15) as u16;
        assert_eq!(dos_time(date, time), 1_709_646_330);
        assert_eq!(dos_time(0, 0), 0);
    }

    #[test]
    fn checksum_recovers_first_letter() {
        let short = *b"PHOTO   JPG";
        let chk = lfn_checksum(&short);
        let mut deleted = short;
        deleted[0] = 0xE5;
        let found = (0x20u8..=0xFF).find(|&b| {
            deleted[0] = b;
            lfn_checksum(&deleted) == chk
        });
        assert_eq!(found, Some(b'P'));
    }

    // ---------------------------------------------------- real images

    use crate::recover::{list, read_item};
    use std::path::PathBuf;
    use std::process::Command;

    fn img(name: &str) -> PathBuf {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/ptest");
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(format!("fatrec-{name}-{}", std::process::id()))
    }

    fn tool(cmd: &str) -> bool {
        Command::new(cmd).arg("--version").output().is_ok() || Command::new(cmd).arg("-V").output().is_ok()
    }

    fn run(cmd: &str, args: &[&str]) {
        let out = Command::new(cmd).args(args).output().unwrap_or_else(|e| panic!("{cmd}: {e}"));
        assert!(out.status.success(), "{cmd} {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }

    fn pattern(len: usize, seed: u8) -> Vec<u8> {
        (0..len).map(|i| (i as u32).wrapping_mul(2_654_435_761).to_le_bytes()[2] ^ seed).collect()
    }

    /// mkfs.fat + mtools: files deleted with mdel come back byte for byte
    /// with their long names; a file whose clusters were reused does not.
    #[test]
    fn fat_deleted_files_come_back() {
        if !tool("mkfs.fat") || !tool("mcopy") {
            eprintln!("mkfs.fat / mtools not installed: skipped");
            return;
        }
        for (bits, mib) in [("12", 4u64), ("16", 32), ("32", 64)] {
            let path = img(&format!("fat{bits}"));
            let p = path.to_str().unwrap();
            let _ = std::fs::remove_file(&path);
            std::fs::File::create(&path).unwrap().set_len(mib << 20).unwrap();
            run("mkfs.fat", &["-F", bits, p]);
            let src = img(&format!("fat{bits}-src"));
            std::fs::create_dir_all(&src).unwrap();
            let files = [
                ("Holiday photo 2025.jpg", pattern(300_000, 1)),
                ("notes.txt", b"short note".to_vec()),
                ("keep.bin", pattern(20_000, 3)),
            ];
            for (n, data) in &files {
                std::fs::write(src.join(n), data).unwrap();
                run("mcopy", &["-i", p, src.join(n).to_str().unwrap(), &format!("::/{n}")]);
            }
            run("mmd", &["-i", p, "::/Camera"]);
            let inner = pattern(70_000, 9);
            std::fs::write(src.join("IMG_0001.JPG"), &inner).unwrap();
            run("mcopy", &["-i", p, src.join("IMG_0001.JPG").to_str().unwrap(), "::/Camera/IMG_0001.JPG"]);
            run("mdel", &["-i", p, "::/Holiday photo 2025.jpg", "::/notes.txt", "::/Camera/IMG_0001.JPG"]);

            let vol = std::fs::read(&path).unwrap();
            let l = list(vol.as_slice(), |_, _| true).unwrap();
            let find = |name: &str| l.items.iter().position(|i| i.name == name).unwrap_or_else(|| panic!("FAT{bits}: {name} not in {:?}", l.items.iter().map(|i| &i.name).collect::<Vec<_>>()));
            // 8.3-only names have no long name to rebuild the first letter from.
            for (name, data) in [("Holiday photo 2025.jpg", &files[0].1), ("_otes.txt", &files[1].1), ("_MG_0001.JPG", &inner)] {
                let i = find(name);
                assert!(l.items[i].deleted, "FAT{bits}: {name} deleted");
                assert_eq!(l.items[i].condition, Condition::Good, "FAT{bits}: {name}");
                let (got, damaged) = read_item(vol.as_slice(), &l, i, u64::MAX).unwrap();
                assert!(!damaged);
                assert_eq!(&got, data, "FAT{bits}: {name} bytes");
            }
            assert_eq!(&*l.items[find("_MG_0001.JPG")].folder, "Camera");
            let keep = find("keep.bin");
            assert!(!l.items[keep].deleted);
            assert!(std::sync::Arc::ptr_eq(&l.items[keep].folder, &l.items[find("Holiday photo 2025.jpg")].folder), "FAT{bits}: one copy of a folder's path for its files");
            assert_eq!(read_item(vol.as_slice(), &l, keep, u64::MAX).unwrap().0, files[2].1);

            // A new file takes the freed clusters: the old photo is gone now.
            std::fs::write(src.join("new.bin"), pattern(400_000, 7)).unwrap();
            run("mcopy", &["-i", p, src.join("new.bin").to_str().unwrap(), "::/new.bin"]);
            let vol = std::fs::read(&path).unwrap();
            let l = list(vol.as_slice(), |_, _| true).unwrap();
            // The entry itself may have been reused too; if it is still
            // there, it must not claim the data is intact.
            if let Some(photo) = l.items.iter().find(|i| i.name == "Holiday photo 2025.jpg") {
                assert!(matches!(photo.condition, Condition::Overwritten | Condition::Partial(_)), "FAT{bits}: {:?}", photo.condition);
            }
            let new = l.items.iter().position(|i| i.name == "new.bin").expect("new file listed");
            assert_eq!(read_item(vol.as_slice(), &l, new, u64::MAX).unwrap().0, pattern(400_000, 7), "FAT{bits}: live file through its chain");
            let _ = std::fs::remove_file(&path);
            let _ = std::fs::remove_dir_all(&src);
        }
    }

    /// mkfs.exfat, then a deleted entry set written as exFAT leaves it
    /// (in-use bits cleared, bitmap bits cleared, data still there).
    #[test]
    fn exfat_deleted_file_comes_back() {
        if !tool("mkfs.exfat") {
            eprintln!("mkfs.exfat not installed: skipped");
            return;
        }
        let path = img("exfat");
        let _ = std::fs::remove_file(&path);
        std::fs::File::create(&path).unwrap().set_len(64 << 20).unwrap();
        run("mkfs.exfat", &[path.to_str().unwrap()]);
        let mut vol = std::fs::read(&path).unwrap();
        let sector = 1u64 << vol[108];
        let cluster = sector << vol[109];
        let heap = u32_at(&vol, 88) as u64 * sector;
        let count = u32_at(&vol, 92);
        let root = heap + (u32_at(&vol, 96) as u64 - 2) * cluster;
        let at = |c: u32| (heap + (c as u64 - 2) * cluster) as usize;

        // Two deleted files in free clusters near the end; the second one's
        // clusters get marked in use again (overwritten).
        let data = pattern(100_000, 5);
        let (c1, c2) = (count - 40, count - 10);
        vol[at(c1)..at(c1) + data.len()].copy_from_slice(&data);
        let free = (0..cluster as usize).step_by(32).find(|&o| vol[root as usize + o] == 0).unwrap();
        let mut put = |off: usize, name: &str, first: u32, size: u64| {
            let o = root as usize + off;
            let units: Vec<u16> = name.encode_utf16().collect();
            vol[o..o + 96].fill(0);
            vol[o] = 0x05; // deleted file entry
            vol[o + 1] = 2;
            vol[o + 4] = 0x20;
            let s = o + 32;
            vol[s] = 0x40; // deleted stream extension
            vol[s + 1] = 0x03; // allocation possible, no FAT chain
            vol[s + 3] = units.len() as u8;
            vol[s + 8..s + 16].copy_from_slice(&size.to_le_bytes());
            vol[s + 20..s + 24].copy_from_slice(&first.to_le_bytes());
            vol[s + 24..s + 32].copy_from_slice(&size.to_le_bytes());
            let n = o + 64;
            vol[n] = 0x41; // deleted name
            for (k, u) in units.iter().enumerate() {
                vol[n + 2 + k * 2..n + 4 + k * 2].copy_from_slice(&u.to_le_bytes());
            }
        };
        put(free, "DCIM photo.jpg", c1, data.len() as u64);
        put(free + 96, "reused.mov", c2, 1000); // one cluster
        // Mark c2 as in use in the allocation bitmap.
        let bm = (0..cluster as usize).step_by(32).map(|o| root as usize + o).find(|&o| vol[o] == 0x81).unwrap();
        let bm_at = at(u32_at(&vol, bm + 20));
        let i = (c2 - 2) as usize;
        vol[bm_at + i / 8] |= 1 << (i % 8);

        let l = list(vol.as_slice(), |_, _| true).unwrap();
        let photo = l.items.iter().position(|i| i.name == "DCIM photo.jpg").expect("deleted exFAT file listed");
        assert!(l.items[photo].deleted);
        assert_eq!(l.items[photo].condition, Condition::Good);
        assert_eq!(read_item(vol.as_slice(), &l, photo, u64::MAX).unwrap().0, data);
        let reused = l.items.iter().find(|i| i.name == "reused.mov").unwrap();
        assert_eq!(reused.condition, Condition::Overwritten);
        let _ = std::fs::remove_file(&path);
    }
}

