//! Fast NTFS scanning: reads the Master File Table (MFT) directly instead
//! of walking folders. One sequential read of the MFT gives every file's
//! name, parent folder, size and modified time, which is typically 10-50x
//! faster than asking the OS about each file. Needs raw volume access
//! (Administrator on Windows).
//!
//! The parser works on any [`Volume`] (raw bytes by offset), so it is
//! tested on Linux against synthetic volumes. Anything unexpected makes it
//! return an error and the caller falls back to the normal scan.

use crate::scan::{Node, Progress};
use std::io;
use std::sync::atomic::Ordering::Relaxed;

pub use crate::rawio::Volume;

pub(crate) fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, crate::tf!("NTFS: {msg}"))
}

pub(crate) fn u16_at(b: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(o..o + 2)?.try_into().ok()?))
}
pub(crate) fn u32_at(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?))
}
pub(crate) fn u64_at(b: &[u8], o: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(o..o + 8)?.try_into().ok()?))
}

/// Geometry from the boot sector.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Boot {
    pub(crate) sector: usize,
    pub(crate) cluster: u64,
    pub(crate) mft_lcn: u64,
    pub(crate) record: usize,
}

pub(crate) fn parse_boot(b: &[u8]) -> io::Result<Boot> {
    if b.get(3..11) != Some(b"NTFS    ") {
        return Err(bad(crate::t!("not an NTFS volume")));
    }
    let sector = u16_at(b, 0x0B).unwrap_or(0) as usize;
    // Damaged boot sectors hold any value here: every step is checked, and
    // an impossible size becomes 0, which the range checks below reject.
    let spc = b.get(0x0D).copied().unwrap_or(0);
    let spc: u64 = if spc > 0x80 { 1u64.checked_shl(256 - spc as u32).unwrap_or(0) } else { spc as u64 };
    let cluster = (sector as u64).checked_mul(spc).unwrap_or(0);
    let mft_lcn = u64_at(b, 0x30).unwrap_or(0);
    let cpr = b.get(0x40).copied().unwrap_or(0) as i8;
    let record = if cpr < 0 {
        1usize.checked_shl(-(cpr as i32) as u32).unwrap_or(0)
    } else {
        (cpr as usize).checked_mul(cluster as usize).unwrap_or(0)
    };
    if !(256..=4096).contains(&sector) || !sector.is_power_of_two() || cluster == 0 || cluster > 2 << 20 {
        return Err(bad(crate::t!("unusual sector or cluster size")));
    }
    if !(256..=65536).contains(&record) || record % sector != 0 || mft_lcn == 0 || mft_lcn >= MAX_CLUSTERS {
        return Err(bad(crate::t!("unusual MFT record size")));
    }
    Ok(Boot { sector, cluster, mft_lcn, record })
}

/// Applies the update-sequence fixup that protects multi-sector records.
/// Returns false for torn or foreign records.
pub(crate) fn fixup(rec: &mut [u8], sector: usize) -> bool {
    if rec.get(0..4) != Some(b"FILE") {
        return false;
    }
    let (Some(off), Some(count)) = (u16_at(rec, 4), u16_at(rec, 6)) else { return false };
    let (off, count) = (off as usize, count as usize);
    if count == 0 || off + 2 * count > rec.len() || (count - 1) * sector > rec.len() {
        return false;
    }
    let usn = [rec[off], rec[off + 1]];
    for i in 1..count {
        let end = i * sector - 2;
        if rec[end..end + 2] != usn {
            return false;
        }
        rec[end] = rec[off + 2 * i];
        rec[end + 1] = rec[off + 2 * i + 1];
    }
    true
}

/// (type, non-resident, name length, attribute bytes) for each attribute.
pub(crate) fn attributes(rec: &[u8]) -> impl Iterator<Item = (u32, bool, u8, &[u8])> {
    let mut off = u16_at(rec, 0x14).unwrap_or(0) as usize;
    std::iter::from_fn(move || {
        let ty = u32_at(rec, off)?;
        if ty == 0xFFFF_FFFF {
            return None;
        }
        let len = u32_at(rec, off + 4)? as usize;
        if len < 16 || off + len > rec.len() {
            return None;
        }
        let a = &rec[off..off + len];
        off += len;
        Some((ty, a[8] != 0, a[9], a))
    })
}

/// Value bytes of a resident attribute.
pub(crate) fn resident_value(a: &[u8]) -> Option<&[u8]> {
    let len = u32_at(a, 0x10)? as usize;
    let off = u16_at(a, 0x14)? as usize;
    a.get(off..off + len)
}

/// NTFS addresses at most 2^32 - 1 clusters. Run values beyond that come
/// from damaged records; rejecting them keeps every `cluster * size`
/// product far below u64 overflow (2^32 clusters of at most 2 MiB).
pub(crate) const MAX_CLUSTERS: u64 = 1 << 32;

/// Data runs of a non-resident attribute: (first cluster, cluster count),
/// with `None` as the first cluster for sparse runs (holes).
pub(crate) fn runs(a: &[u8]) -> io::Result<Vec<(Option<u64>, u64)>> {
    let mut p = u16_at(a, 0x20).ok_or_else(|| bad(crate::t!("bad data runs")))? as usize;
    let mut lcn: i64 = 0;
    let mut out = Vec::new();
    while let Some(&h) = a.get(p) {
        if h == 0 {
            break;
        }
        let (nl, no) = ((h & 0x0F) as usize, (h >> 4) as usize);
        if nl == 0 || nl > 8 || no > 8 || p + 1 + nl + no > a.len() {
            return Err(bad(crate::t!("bad data run")));
        }
        let mut len: u64 = 0;
        for i in 0..nl {
            len |= (a[p + 1 + i] as u64) << (8 * i);
        }
        if len > MAX_CLUSTERS {
            return Err(bad(crate::t!("data run too long")));
        }
        if no == 0 {
            out.push((None, len));
        } else {
            let mut delta: i64 = 0;
            for i in 0..no {
                delta |= (a[p + 1 + nl + i] as i64) << (8 * i);
            }
            if a[p + nl + no] & 0x80 != 0 && no < 8 {
                delta |= -1i64 << (8 * no); // sign-extend
            }
            lcn = lcn.checked_add(delta).ok_or_else(|| bad(crate::t!("bad data run")))?;
            if lcn < 0 {
                return Err(bad(crate::t!("negative cluster in data run")));
            }
            if lcn as u64 + len > MAX_CLUSTERS {
                return Err(bad(crate::t!("data run beyond the end of any NTFS volume")));
            }
            out.push((Some(lcn as u64), len));
        }
        p += 1 + nl + no;
    }
    Ok(out)
}

/// Data runs without the sparse ones.
pub(crate) fn data_runs(a: &[u8]) -> io::Result<Vec<(u64, u64)>> {
    Ok(runs(a)?.into_iter().filter_map(|(lcn, n)| lcn.map(|l| (l, n))).collect())
}

/// Windows FILETIME (100 ns since 1601) → Unix seconds as u32.
pub(crate) fn filetime(ft: u64) -> u32 {
    let secs = (ft / 10_000_000).saturating_sub(11_644_473_600);
    secs.min(u32::MAX as u64) as u32
}

#[derive(Default, Clone)]
struct Entry {
    in_use: bool,
    is_dir: bool,
    name: Option<String>,
    /// The name came from a DOS 8.3 entry; a long name replaces it.
    dos_name: bool,
    parent: u64,
    size: u64,
    modified: u32,
}

pub(crate) const ROOT: u64 = 5;
pub(crate) const REF_MASK: u64 = 0x0000_FFFF_FFFF_FFFF;

fn read_record(rec: &mut [u8], recno: u64, sector: usize, entries: &mut Vec<Entry>) {
    if !fixup(rec, sector) {
        return;
    }
    let flags = u16_at(rec, 0x16).unwrap_or(0);
    if flags & 1 == 0 {
        return; // deleted / free record
    }
    let base = u64_at(rec, 0x20).unwrap_or(0) & REF_MASK;
    let target = if base != 0 { base } else { recno } as usize;
    if target >= entries.len() {
        if target > recno as usize + (1 << 24) {
            return; // implausible base reference
        }
        entries.resize(target + 1, Entry::default());
    }
    if base == 0 {
        entries[target].in_use = true;
        entries[target].is_dir = flags & 2 != 0;
    }
    for (ty, nonres, name_len, a) in attributes(rec) {
        let e = &mut entries[target];
        match ty {
            // $STANDARD_INFORMATION: modified time.
            0x10 if !nonres => {
                if let Some(t) = resident_value(a).and_then(|v| u64_at(v, 0x08)) {
                    e.modified = filetime(t);
                }
            }
            // $FILE_NAME: parent folder and name. Skip DOS 8.3 names when
            // a long name exists; keep the first long name (hard links).
            0x30 if !nonres => {
                let Some(v) = resident_value(a) else { continue };
                let (Some(parent), Some(&n), Some(&ns)) = (u64_at(v, 0), v.get(0x40), v.get(0x41)) else {
                    continue;
                };
                let is_dos = ns == 2;
                if e.name.is_some() && (is_dos || !e.dos_name) {
                    continue;
                }
                let Some(raw) = v.get(0x42..0x42 + 2 * n as usize) else { continue };
                let units: Vec<u16> = raw.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
                e.name = Some(String::from_utf16_lossy(&units));
                e.dos_name = is_dos;
                e.parent = parent & REF_MASK;
            }
            // Unnamed $DATA: file size. Only the first extent (VCN 0) of a
            // non-resident attribute carries the sizes.
            0x80 if name_len == 0 => {
                if nonres {
                    if u64_at(a, 0x10) == Some(0) {
                        e.size = u64_at(a, 0x30).unwrap_or(0);
                    }
                } else {
                    e.size = u32_at(a, 0x10).unwrap_or(0) as u64;
                }
            }
            _ => {}
        }
    }
}

/// Calls `f(record number, raw record)` for every MFT record, in order.
/// Returns the boot geometry and the number of records. `progress` gets
/// the records read so far; returning false from it cancels.
pub(crate) fn walk_mft(
    vol: &(impl Volume + ?Sized),
    mut progress: impl FnMut(u64) -> bool,
    mut f: impl FnMut(u64, &mut [u8]),
) -> io::Result<(Boot, u64)> {
    let mut boot = [0u8; 512];
    vol.read_at(0, &mut boot)?;
    let b = parse_boot(&boot)?;

    // Record 0 is $MFT itself; its $DATA runs say where the MFT lives.
    let mut rec0 = vec![0u8; b.record];
    vol.read_at(b.mft_lcn * b.cluster, &mut rec0)?;
    if !fixup(&mut rec0, b.sector) {
        return Err(bad(crate::t!("$MFT record is damaged")));
    }
    let data = attributes(&rec0)
        .find(|(ty, nonres, name_len, _)| *ty == 0x80 && *nonres && *name_len == 0)
        .map(|(_, _, _, a)| a.to_vec())
        .ok_or_else(|| bad(crate::t!("$MFT has no data runs (very fragmented MFT)")))?;
    let mft_bytes = u64_at(&data, 0x30).unwrap_or(0);
    let runs = data_runs(&data)?;
    let total = mft_bytes / b.record as u64;
    if total < 16 || runs.is_empty() {
        return Err(bad(crate::t!("MFT too small")));
    }
    let run_bytes = runs.iter().fold(0u64, |a, r| a.saturating_add(r.1 * b.cluster));
    if run_bytes < mft_bytes {
        return Err(bad(crate::t!("MFT data runs are incomplete (attribute list not supported)")));
    }

    // The reads, in record order: (volume offset, bytes), whole records.
    let chunk_max = (READ_CHUNK / b.record * b.record) as u64;
    let mut chunks: Vec<(u64, usize)> = Vec::new();
    let mut want = total * b.record as u64;
    for (lcn, clusters) in runs {
        let (mut off, mut left) = (lcn * b.cluster, clusters * b.cluster);
        while left > 0 && want > 0 {
            let n = left.min(chunk_max).min(want) / b.record as u64 * b.record as u64;
            if n == 0 {
                break;
            }
            chunks.push((off, n as usize));
            (off, left, want) = (off + n, left - n, want - n);
        }
    }

    // Several reads in flight while the records of the oldest are handed to
    // `f`, in order: the disk (and BitLocker decryption) works in parallel
    // and parsing overlaps reading. Memory: READ_AHEAD chunks.
    let mut recno: u64 = 0;
    std::thread::scope(|s| -> io::Result<()> {
        let spawn = |(off, n): (u64, usize), mut buf: Vec<u8>| {
            s.spawn(move || {
                buf.resize(n, 0);
                vol.read_at(off, &mut buf).map(|()| buf)
            })
        };
        let mut next = chunks.iter().copied();
        let mut pending: std::collections::VecDeque<_> = next.by_ref().take(READ_AHEAD).map(|c| spawn(c, Vec::new())).collect();
        while let Some(read) = pending.pop_front() {
            let mut buf = read.join().map_err(|_| io::Error::other(crate::t!("MFT read thread failed")))??;
            if !progress(recno) {
                return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
            }
            for rec in buf.chunks_exact_mut(b.record) {
                f(recno, rec);
                recno += 1;
            }
            if let Some(c) = next.next() {
                pending.push_back(spawn(c, buf));
            }
        }
        Ok(())
    })?;
    progress(recno);
    Ok((b, total))
}

/// MFT reads: this many bytes each, this many in flight.
const READ_CHUNK: usize = 4 << 20;
const READ_AHEAD: usize = 4;

/// Reads the whole MFT and returns one entry per record.
fn read_mft(vol: &(impl Volume + ?Sized), progress: &Progress) -> io::Result<Vec<Entry>> {
    let mut entries: Vec<Entry> = Vec::new();
    let mut sector = 512;
    let mut boot = [0u8; 512];
    vol.read_at(0, &mut boot)?;
    if let Ok(b) = parse_boot(&boot) {
        sector = b.sector;
    }
    walk_mft(
        vol,
        |n| {
            progress.files.store(n, Relaxed);
            !progress.cancelled()
        },
        |recno, rec| {
            if entries.len() <= recno as usize {
                entries.resize(recno as usize + 1, Entry::default());
            }
            read_record(rec, recno, sector, &mut entries);
        },
    )
    .map_err(|e| if e.kind() == io::ErrorKind::Interrupted { io::Error::new(io::ErrorKind::Interrupted, crate::t!("scan cancelled")) } else { e })?;
    if !entries.get(ROOT as usize).is_some_and(|e| e.in_use && e.is_dir) {
        return Err(bad(crate::t!("root folder record missing")));
    }
    Ok(entries)
}

/// Builds the folder tree from MFT entries, starting at the root folder.
fn build_tree(entries: &[Entry], root_name: String, progress: &Progress) -> Node {
    let mut kids: Vec<Vec<u32>> = vec![Vec::new(); entries.len()];
    for (i, e) in entries.iter().enumerate() {
        let i = i as u64;
        if !e.in_use || e.name.is_none() || i == ROOT || e.parent == i {
            continue;
        }
        if entries.get(e.parent as usize).is_some_and(|p| p.in_use && p.is_dir) {
            kids[e.parent as usize].push(i as u32);
        }
    }

    fn build(i: usize, name: String, entries: &[Entry], kids: &[Vec<u32>], progress: &Progress) -> Node {
        let e = &entries[i];
        if !e.is_dir {
            progress.bytes.fetch_add(e.size, Relaxed);
            return Node::file(name, e.size, e.modified);
        }
        let children = kids[i]
            .iter()
            .map(|&k| {
                let k = k as usize;
                build(k, entries[k].name.clone().unwrap_or_default(), entries, kids, progress)
            })
            .collect();
        let mut n = Node::dir(name, children, false);
        n.modified = n.modified.max(e.modified);
        n
    }
    progress.bytes.store(0, Relaxed);
    build(ROOT as usize, root_name, entries, &kids, progress)
}

/// Scans a whole NTFS volume. `root_name` labels the root (e.g. `D:\`).
pub fn scan_volume(vol: &(impl Volume + ?Sized), root_name: String, progress: &Progress) -> io::Result<Node> {
    let entries = read_mft(vol, progress)?;
    let files = entries.iter().filter(|e| e.in_use && !e.is_dir).count() as u64;
    progress.files.store(files, Relaxed);
    Ok(build_tree(&entries, root_name, progress))
}

/// Takes the subtree at `components` below `root` (case-insensitive, as
/// NTFS names are), named `full_name`.
pub fn subtree(root: Node, components: &[String], full_name: String) -> Option<Node> {
    let mut cur = root;
    for c in components {
        let want = c.to_lowercase();
        let i = cur.children.iter().position(|n| n.name.to_lowercase() == want)?;
        cur = cur.children.swap_remove(i);
        if !cur.is_dir {
            return None;
        }
    }
    cur.name = full_name;
    Some(cur)
}

/// Windows: fast scan of `path` if it is on a local NTFS volume and the
/// process is elevated. `Ok(None)` means "not applicable, walk instead".
#[cfg(windows)]
pub fn try_scan(path: &std::path::Path, progress: &Progress) -> io::Result<Option<Node>> {
    use std::os::windows::fs::OpenOptionsExt;
    let full = crate::scan::clean_path(std::fs::canonicalize(path)?);
    let s = full.to_string_lossy().to_string();
    let b = s.as_bytes();
    if b.len() < 3 || b[1] != b':' || b[2] != b'\\' {
        return Ok(None); // network or unusual path
    }
    let letter = (b[0] as char).to_ascii_uppercase();
    let root = format!("{letter}:\\");
    if !crate::win::is_elevated() || crate::win::fs_name(&root).as_deref() != Some("NTFS") || !crate::win::is_local_drive(&root) {
        return Ok(None);
    }
    let vol = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1 | 2) // FILE_SHARE_READ | FILE_SHARE_WRITE
        .open(format!(r"\\.\{letter}:"))?;
    let whole = scan_volume(&vol, root.clone(), progress)?;
    let components: Vec<String> = s[3..].split('\\').filter(|c| !c.is_empty()).map(str::to_string).collect();
    let node = subtree(whole, &components, s.clone()).ok_or_else(|| bad(crate::t!("folder not found in the MFT")))?;
    progress.files.store(node.files, Relaxed);
    progress.bytes.store(node.size, Relaxed);
    Ok(Some(node))
}

#[cfg(test)]
pub(crate) mod tests;
