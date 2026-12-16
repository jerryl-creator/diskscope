//! ext2/3/4 for file recovery: Linux drives, NAS disks, Raspberry Pi and
//! Android SD cards.
//!
//! Deleting a file on ext4 frees its inode and blocks and, unlike NTFS,
//! also wipes the inode's block list (extents) and size. What survives:
//!
//! * the **journal**: every change to file metadata is written there first,
//!   so it holds recent older copies of inode-table blocks, with the
//!   deleted file's size, dates and block list intact. This is how
//!   extundelete and ext4magic recover files, and it covers the files
//!   deleted most recently (the journal is reused in a circle);
//! * **directory entries**: a removed name is usually merged into the
//!   entry before it, so the name and inode number stay in its slack
//!   until the folder changes again. Older copies of folder blocks in the
//!   journal give back more names;
//! * on ext2/ext3 and with tools that only free the blocks (debugfs), the
//!   block list in the inode itself.
//!
//! Every file the filesystem still describes, existing or deleted, is
//! listed; deleted files whose blocks are in use again are rated
//! overwritten from the block bitmap. The volume is only read.

use super::{Condition, Data, Item, Listing, Run, Used};
use crate::rawio::Volume;
use std::collections::{HashMap, HashSet};
use std::io;
use std::sync::Arc;

const MAX_ITEMS: usize = 2_000_000;
const ROOT: u32 = 2;
/// Largest folder read (bytes), so a damaged one cannot run away.
const MAX_DIR: u64 = 64 << 20;
const READ_CHUNK: u64 = 4 << 20;

const INCOMPAT_META_BG: u32 = 0x10;
const INCOMPAT_64BIT: u32 = 0x80;
const RO_SPARSE_SUPER: u32 = 0x1;
const RO_GDT_CSUM: u32 = 0x10;
const RO_METADATA_CSUM: u32 = 0x400;
const COMPAT_HAS_JOURNAL: u32 = 0x4;

const BG_INODE_UNINIT: u16 = 0x1;
const BG_BLOCK_UNINIT: u16 = 0x2;

const FL_INDEX: u32 = 0x1000;
const FL_EXTENTS: u32 = 0x8_0000;
const FL_INLINE: u32 = 0x1000_0000;

const EXT_MAGIC: u16 = 0xF30A;
const JBD_MAGIC: u32 = 0xC03B_3998;

fn bad(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}
fn le16(b: &[u8], o: usize) -> u16 {
    crate::rawio::u16_le(b, o)
}
fn le32(b: &[u8], o: usize) -> u32 {
    crate::rawio::u32_le(b, o)
}
fn be32(b: &[u8], o: usize) -> u32 {
    u32::from_be_bytes(b[o..o + 4].try_into().unwrap())
}

#[derive(Debug, Clone, Copy)]
struct Group {
    block_bitmap: u64,
    inode_table: u64,
    flags: u16,
    itable_unused: u32,
}

struct Ext {
    bs: u64,
    blocks: u64,
    first: u64,
    per_group: u64,
    ipg: u32,
    isize: usize,
    inodes: u32,
    first_ino: u32,
    /// Group descriptors' "not initialised" flags and unused-inode counts
    /// can be trusted (they are checksummed).
    csum: bool,
    journal_ino: Option<u32>,
    /// Hidden files the filesystem keeps for itself (journal, orphan file).
    special: Vec<u32>,
    groups: Vec<Group>,
    /// Inode tables sorted by start block: (start, blocks, group).
    tables: Vec<(u64, u64, u32)>,
}

impl Ext {
    fn open(vol: &(impl Volume + ?Sized)) -> io::Result<Ext> {
        let mut sb = [0u8; 1024];
        vol.read_at(1024, &mut sb)?;
        if le16(&sb, 0x38) != 0xEF53 {
            return Err(bad(crate::t!("not an ext filesystem")));
        }
        let log = le32(&sb, 0x18);
        if log > 6 {
            return Err(bad(crate::t!("unusual block size")));
        }
        let bs = 1024u64 << log;
        let (compat, incompat, ro) = (le32(&sb, 0x5C), le32(&sb, 0x60), le32(&sb, 0x64));
        let mut blocks = le32(&sb, 0x04) as u64;
        let desc = if incompat & INCOMPAT_64BIT != 0 {
            blocks |= (le32(&sb, 0x150) as u64) << 32;
            (le16(&sb, 0xFE) as u64).max(64)
        } else {
            32
        };
        let first = le32(&sb, 0x14) as u64;
        let per_group = le32(&sb, 0x20) as u64;
        let ipg = le32(&sb, 0x28);
        let inodes = le32(&sb, 0x00);
        let rev = le32(&sb, 0x4C);
        let isize = if rev >= 1 { le16(&sb, 0x58) as usize } else { 128 };
        let first_ino = if rev >= 1 { le32(&sb, 0x54) } else { 11 };
        if per_group == 0
            || per_group > bs * 8
            || ipg == 0
            || ipg as u64 > bs * 8
            || blocks <= first
            || !(128..=bs as usize).contains(&isize)
            || !isize.is_power_of_two()
            || desc > bs
            || !desc.is_power_of_two()
        {
            return Err(bad(crate::t!("damaged superblock")));
        }
        let ngroups = (blocks - first).div_ceil(per_group);
        if ngroups * desc > 256 << 20 {
            return Err(bad(crate::t!("too many block groups")));
        }
        // Where each block of group descriptors is.
        let per_block = bs / desc;
        let gdt_blocks = ngroups.div_ceil(per_block);
        let sparse = ro & RO_SPARSE_SUPER != 0;
        let has_super = |g: u64| -> bool {
            if !sparse || g <= 1 {
                return true;
            }
            [3u64, 5, 7].iter().any(|&p| {
                let mut x = p;
                while x < g {
                    x *= p;
                }
                x == g
            })
        };
        let first_meta = if incompat & INCOMPAT_META_BG != 0 { le32(&sb, 0x104) as u64 } else { u64::MAX };
        let mut gdt = vec![0u8; (gdt_blocks * bs) as usize];
        for i in 0..gdt_blocks {
            let at = if i < first_meta {
                first + 1 + i
            } else {
                let g = i * per_block;
                first + g * per_group + u64::from(has_super(g))
            };
            vol.read_at(at * bs, &mut gdt[(i * bs) as usize..((i + 1) * bs) as usize])
                .map_err(|e| io::Error::new(e.kind(), crate::tf!("group descriptors unreadable ({e})")))?;
        }
        let mut groups = Vec::with_capacity(ngroups as usize);
        for g in 0..ngroups {
            let d = &gdt[(g * desc) as usize..((g + 1) * desc) as usize];
            let wide = desc >= 64;
            let hi32 = |o: usize| if wide { (le32(d, o) as u64) << 32 } else { 0 };
            let hi16 = |o: usize| if wide { (le16(d, o) as u32) << 16 } else { 0 };
            groups.push(Group {
                block_bitmap: le32(d, 0x0) as u64 | hi32(0x20),
                inode_table: le32(d, 0x8) as u64 | hi32(0x28),
                flags: le16(d, 0x12),
                itable_unused: le16(d, 0x1C) as u32 | hi16(0x32),
            });
        }
        let table_blocks = (ipg as u64 * isize as u64).div_ceil(bs);
        let mut tables: Vec<(u64, u64, u32)> = groups.iter().enumerate().map(|(g, gr)| (gr.inode_table, table_blocks, g as u32)).collect();
        tables.sort_unstable();
        let jino = le32(&sb, 0xE0);
        let jdev = le32(&sb, 0xE4);
        const COMPAT_ORPHAN_FILE: u32 = 0x1000;
        let mut special = vec![jino];
        if compat & COMPAT_ORPHAN_FILE != 0 {
            special.push(le32(&sb, 0x280));
        }
        Ok(Ext {
            bs,
            blocks,
            first,
            per_group,
            ipg,
            isize,
            inodes,
            first_ino,
            csum: ro & (RO_GDT_CSUM | RO_METADATA_CSUM) != 0,
            journal_ino: (compat & COMPAT_HAS_JOURNAL != 0 && jino != 0 && jdev == 0).then_some(jino),
            special,
            groups,
            tables,
        })
    }

    /// Inodes worth reading in group `g` (the rest were never used).
    fn used_inodes(&self, g: &Group) -> u32 {
        if !self.csum {
            return self.ipg;
        }
        if g.flags & BG_INODE_UNINIT != 0 {
            return 0;
        }
        self.ipg.saturating_sub(g.itable_unused)
    }

    fn read_inode(&self, vol: &(impl Volume + ?Sized), ino: u32) -> io::Result<Inode> {
        let g = ((ino - 1) / self.ipg) as usize;
        let i = ((ino - 1) % self.ipg) as u64;
        let t = self.groups.get(g).ok_or_else(|| bad(crate::t!("damaged superblock")))?.inode_table;
        let mut b = vec![0u8; self.isize];
        vol.read_at(t * self.bs + i * self.isize as u64, &mut b)?;
        Ok(Inode::parse(&b))
    }

    /// The first inode number in inode-table block `b`, if it is one.
    fn itable_block(&self, b: u64) -> Option<u32> {
        let i = self.tables.partition_point(|t| t.0 <= b).checked_sub(1)?;
        let (start, len, g) = self.tables[i];
        if b >= start + len {
            return None;
        }
        let per = (self.bs / self.isize as u64) as u32;
        Some(g * self.ipg + (b - start) as u32 * per + 1)
    }

    /// One bit per block, set where in use.
    fn block_bitmap(&self, vol: &(impl Volume + ?Sized)) -> io::Result<Vec<u8>> {
        let mut bits = vec![0u8; self.blocks.div_ceil(8) as usize];
        let set = |bits: &mut [u8], b: u64| bits[(b / 8) as usize] |= 1 << (b % 8);
        for b in 0..self.first {
            set(&mut bits, b);
        }
        let mut bm = vec![0u8; self.bs as usize];
        for (g, gr) in self.groups.iter().enumerate() {
            let g0 = self.first + g as u64 * self.per_group;
            let n = self.per_group.min(self.blocks - g0);
            if self.csum && gr.flags & BG_BLOCK_UNINIT != 0 {
                continue; // nothing written in this group yet
            }
            if gr.block_bitmap == 0 || gr.block_bitmap >= self.blocks {
                return Err(bad(crate::tf!("group {g}'s bitmap points outside the filesystem")));
            }
            vol.read_at(gr.block_bitmap * self.bs, &mut bm)?;
            if g0.is_multiple_of(8) {
                let whole = (n / 8) as usize;
                bits[(g0 / 8) as usize..(g0 / 8) as usize + whole].copy_from_slice(&bm[..whole]);
                for i in (whole as u64 * 8)..n {
                    if bm[(i / 8) as usize] & (1 << (i % 8)) != 0 {
                        set(&mut bits, g0 + i);
                    }
                }
            } else {
                for i in 0..n {
                    if bm[(i / 8) as usize] & (1 << (i % 8)) != 0 {
                        set(&mut bits, g0 + i);
                    }
                }
            }
        }
        Ok(bits)
    }
}

#[derive(Debug, Clone)]
struct Inode {
    mode: u16,
    size: u64,
    mtime: u32,
    dtime: u32,
    links: u16,
    flags: u32,
    block: [u8; 60],
    generation: u32,
}

impl Inode {
    fn parse(b: &[u8]) -> Inode {
        let mut block = [0u8; 60];
        block.copy_from_slice(&b[0x28..0x64]);
        Inode {
            mode: le16(b, 0),
            size: le32(b, 4) as u64 | (le32(b, 0x6C) as u64) << 32,
            mtime: le32(b, 0x10),
            dtime: le32(b, 0x14),
            links: le16(b, 0x1A),
            flags: le32(b, 0x20),
            block,
            generation: le32(b, 0x64),
        }
    }
    fn is_file(&self) -> bool {
        self.mode & 0xF000 == 0x8000
    }
    fn is_dir(&self) -> bool {
        self.mode & 0xF000 == 0x4000
    }
    fn alive(&self) -> bool {
        self.links > 0 && self.dtime == 0 && self.mode != 0
    }
}

// ------------------------------------------------------------------ journal

/// Older copies of filesystem blocks in the journal.
struct Journal {
    /// Journal block → disk block.
    map: Vec<Run>,
    /// Disk block → its copies, newest first: (transaction, journal block,
    /// first four bytes escaped).
    copies: HashMap<u64, Vec<(u32, u64, bool)>>,
}

impl Journal {
    fn phys(&self, mut j: u64) -> Option<u64> {
        for r in &self.map {
            if j < r.clusters {
                return r.lcn.map(|l| l + j);
            }
            j -= r.clusters;
        }
        None
    }

    fn read(&self, vol: &(impl Volume + ?Sized), bs: u64, j: u64, escaped: bool) -> Option<Vec<u8>> {
        let p = self.phys(j)?;
        let mut b = vec![0u8; bs as usize];
        vol.read_at(p * bs, &mut b).ok()?;
        if escaped {
            b[..4].copy_from_slice(&JBD_MAGIC.to_be_bytes());
        }
        Some(b)
    }

    fn open(ext: &Ext, vol: &(impl Volume + ?Sized), ino: u32) -> io::Result<Journal> {
        let jin = ext.read_inode(vol, ino)?;
        let bs = ext.bs;
        let map = match block_map(ext, vol, &jin, None, false) {
            Map::Runs(r) => r,
            _ => return Err(bad(crate::t!("the journal could not be read"))),
        };
        let mut j = Journal { map, copies: HashMap::new() };
        let sb = j.read(vol, bs, 0, false).ok_or_else(|| bad(crate::t!("the journal could not be read")))?;
        if be32(&sb, 0) != JBD_MAGIC || !matches!(be32(&sb, 4), 3 | 4) || be32(&sb, 0xC) as u64 != bs {
            return Err(bad(crate::t!("the journal could not be read")));
        }
        let maxlen = (be32(&sb, 0x10) as u64).min(jin.size / bs);
        let jfirst = be32(&sb, 0x14) as u64;
        if jfirst == 0 || jfirst >= maxlen {
            return Err(bad(crate::t!("the journal could not be read")));
        }
        let incompat = if be32(&sb, 4) == 4 { be32(&sb, 0x28) } else { 0 };
        let (wide, csum2, csum3) = (incompat & 0x2 != 0, incompat & 0x8 != 0, incompat & 0x10 != 0);
        let tag_len = if csum3 { 16 } else { 8 + if csum2 { 2 } else { 0 } + if wide { 4 } else { 0 } };
        let tail = if csum2 || csum3 { 4 } else { 0 };

        // Read the whole log; note who wrote each block last (a newer
        // transaction may have overwritten an older one's data), and the
        // tags of every descriptor block.
        let n = maxlen as usize;
        let mut owner = vec![0u32; n];
        let mut tags: Vec<(u32, u64, u64, bool)> = Vec::new(); // (seq, journal block, disk block, escaped)
        let wrap = |k: u64| if k >= maxlen { jfirst + (k - maxlen) % (maxlen - jfirst) } else { k };
        let mut buf = vec![0u8; READ_CHUNK as usize];
        let mut jb = jfirst;
        while jb < maxlen {
            // A stretch of journal blocks that is contiguous on disk.
            let Some(p) = j.phys(jb) else { break };
            let mut len = 1u64;
            while jb + len < maxlen && len * bs < READ_CHUNK && j.phys(jb + len) == Some(p + len) {
                len += 1;
            }
            let chunk = &mut buf[..(len * bs) as usize];
            if vol.read_at(p * bs, chunk).is_err() {
                jb += len;
                continue;
            }
            for (k, blk) in chunk.chunks_exact(bs as usize).enumerate() {
                let at = jb + k as u64;
                if be32(blk, 0) != JBD_MAGIC {
                    continue;
                }
                let (kind, seq) = (be32(blk, 4), be32(blk, 8));
                if !matches!(kind, 1 | 2 | 5) {
                    continue;
                }
                let o = &mut owner[at as usize];
                *o = (*o).max(seq);
                if kind != 1 {
                    continue;
                }
                let mut off = 12usize;
                let mut data = at + 1;
                while off + tag_len <= bs as usize - tail {
                    let t = &blk[off..off + tag_len];
                    let (lo, flags, hi) = if csum3 {
                        (be32(t, 0) as u64, be32(t, 4), be32(t, 8) as u64)
                    } else {
                        (be32(t, 0) as u64, u16::from_be_bytes([t[6], t[7]]) as u32, if wide { be32(t, 8) as u64 } else { 0 })
                    };
                    let disk = lo | if wide { hi << 32 } else { 0 };
                    let d = wrap(data);
                    if flags & 0x4 == 0 && disk < ext.blocks {
                        tags.push((seq, d, disk, flags & 0x1 != 0));
                        let o = &mut owner[d as usize];
                        *o = (*o).max(seq);
                    }
                    data += 1;
                    off += tag_len;
                    if flags & 0x2 == 0 {
                        off += 16; // a UUID follows
                    }
                    if flags & 0x8 != 0 {
                        break; // last tag
                    }
                }
            }
            jb += len;
        }
        for (seq, d, disk, esc) in tags {
            if owner[d as usize] == seq {
                j.copies.entry(disk).or_default().push((seq, d, esc));
            }
        }
        for v in j.copies.values_mut() {
            v.sort_unstable_by_key(|a| std::cmp::Reverse(a.0));
            v.dedup_by_key(|c| c.1);
        }
        Ok(j)
    }
}

// ------------------------------------------------------------------ block lists

enum Map {
    Runs(Vec<Run>),
    Inline(Vec<u8>),
    /// No block list survived.
    None,
}

/// Reads a metadata block (extent node, indirect block), falling back to
/// copies in the journal when the one on disk is no longer valid (it was
/// freed and wiped or reused).
fn meta(ext: &Ext, vol: &(impl Volume + ?Sized), j: Option<&Journal>, b: u64, valid: impl Fn(&[u8]) -> bool) -> Option<Vec<u8>> {
    if b == 0 || b >= ext.blocks {
        return None;
    }
    let mut buf = vec![0u8; ext.bs as usize];
    if vol.read_at(b * ext.bs, &mut buf).is_ok() && valid(&buf) {
        return Some(buf);
    }
    let j = j?;
    j.copies.get(&b)?.iter().filter_map(|&(_, k, esc)| j.read(vol, ext.bs, k, esc)).find(|c| valid(c))
}

/// (logical block, length, disk block or None for unwritten).
type Extent = (u64, u64, Option<u64>);

/// Extents found so far, and how many more tree nodes may be read.
struct Tree {
    out: Vec<Extent>,
    budget: usize,
}

fn extents(ext: &Ext, vol: &(impl Volume + ?Sized), j: Option<&Journal>, node: &[u8], depth: u16, stale: bool, acc: &mut Tree) {
    if node.len() < 12 || le16(node, 0) != EXT_MAGIC || acc.budget == 0 {
        return;
    }
    acc.budget -= 1;
    let (entries, max, d) = (le16(node, 2) as usize, le16(node, 4) as usize, le16(node, 6));
    if d != depth || max == 0 || max > (node.len() - 12) / 12 || entries > max {
        return;
    }
    // A deleted inode has `entries` 0; some writers leave the old entries.
    let n = if stale && entries == 0 { max } else { entries };
    for e in node[12..12 + n * 12].as_chunks::<12>().0 {
        let logical = le32(e, 0) as u64;
        if d == 0 {
            let raw = le16(e, 4) as u64;
            let (len, unwritten) = if raw > 32768 { (raw - 32768, true) } else { (raw, false) };
            let start = le32(e, 8) as u64 | (le16(e, 6) as u64) << 32;
            if len == 0 || start == 0 || start + len > ext.blocks {
                continue;
            }
            acc.out.push((logical, len, (!unwritten).then_some(start)));
        } else {
            let child = le32(e, 4) as u64 | (le16(e, 8) as u64) << 32;
            let valid = |b: &[u8]| le16(b, 0) == EXT_MAGIC && le16(b, 6) == d - 1 && le16(b, 2) > 0;
            if let Some(c) = meta(ext, vol, j, child, valid) {
                extents(ext, vol, j, &c, d - 1, false, acc);
            }
        }
        if acc.out.len() > 1 << 20 {
            return;
        }
    }
}

/// Block pointers (ext2/3 style), depth 0 = data.
/// Next logical block, blocks wanted, and blocks found.
struct Cursor {
    logical: u64,
    need: u64,
    out: Vec<Extent>,
}

fn pointers(ext: &Ext, vol: &(impl Volume + ?Sized), j: Option<&Journal>, b: u64, depth: u8, c: &mut Cursor) {
    let span = (ext.bs / 4).pow(depth as u32);
    if c.logical >= c.need {
        return;
    }
    if b == 0 || b >= ext.blocks {
        c.logical += span; // a hole
        return;
    }
    if depth == 0 {
        c.out.push((c.logical, 1, Some(b)));
        c.logical += 1;
        return;
    }
    let blocks = ext.blocks;
    let valid = |x: &[u8]| x.as_chunks::<4>().0.iter().any(|p| le32(p, 0) != 0) && x.as_chunks::<4>().0.iter().all(|p| (le32(p, 0) as u64) < blocks);
    let Some(ind) = meta(ext, vol, j, b, valid) else {
        c.logical += span;
        return;
    };
    for p in ind.as_chunks::<4>().0 {
        pointers(ext, vol, j, le32(p, 0) as u64, depth - 1, c);
        if c.logical >= c.need {
            return;
        }
    }
}

/// A file's blocks as runs (holes as `lcn: None`); `stale` also tries
/// the entries a deletion left behind.
fn block_map(ext: &Ext, vol: &(impl Volume + ?Sized), ino: &Inode, j: Option<&Journal>, stale: bool) -> Map {
    if ino.flags & FL_INLINE != 0 {
        return if ino.size <= 60 { Map::Inline(ino.block[..ino.size as usize].to_vec()) } else { Map::None };
    }
    let need = if ino.size > 0 { ino.size.div_ceil(ext.bs) } else { u64::MAX };
    let mut ex: Vec<Extent>;
    if ino.flags & FL_EXTENTS != 0 {
        let mut acc = Tree { out: Vec::new(), budget: 100_000 };
        extents(ext, vol, j, &ino.block, le16(&ino.block, 6), stale, &mut acc);
        ex = acc.out;
    } else {
        // Unknown size: direct blocks only.
        let mut c = Cursor { logical: 0, need: if ino.size > 0 { need } else { 12 }, out: Vec::new() };
        for k in 0..15 {
            pointers(ext, vol, j, le32(&ino.block, k * 4) as u64, k.saturating_sub(11) as u8, &mut c);
            if c.logical >= c.need {
                break;
            }
        }
        ex = c.out;
    }
    if ex.is_empty() {
        return Map::None;
    }
    ex.sort_unstable_by_key(|e| e.0);
    let end = ex.iter().map(|e| e.0 + e.1).max().unwrap_or(0).min(need);
    let mut runs: Vec<Run> = Vec::new();
    let mut push = |lcn: Option<u64>, n: u64| match runs.last_mut() {
        Some(r) if r.lcn.is_none() && lcn.is_none() => r.clusters += n,
        Some(r) if r.lcn.zip(lcn).is_some_and(|(a, b)| a + r.clusters == b) => r.clusters += n,
        _ => runs.push(Run { lcn, clusters: n }),
    };
    let mut pos = 0u64;
    for (logical, len, start) in ex {
        if logical + len <= pos || pos >= end {
            continue;
        }
        if logical > pos {
            push(None, logical - pos);
            pos = logical;
        }
        let skip = pos - logical;
        let n = (len - skip).min(end - pos);
        push(start.map(|s| s + skip), n);
        pos += n;
    }
    if ino.size > 0 && pos < need {
        push(None, need - pos); // a sparse tail
    }
    Map::Runs(runs)
}

fn blocks_of(runs: &[Run]) -> impl Iterator<Item = u64> + '_ {
    runs.iter().filter_map(|r| r.lcn.map(|l| l..l + r.clusters)).flatten()
}

// ------------------------------------------------------------------ folders

#[derive(Default)]
struct Names {
    /// From entries in use: inode → (name, folder inode).
    live: HashMap<u32, (String, u32)>,
    /// From removed entries and older copies of folder blocks.
    old: HashMap<u32, (String, u32)>,
    /// A folder's parent from its ".." entry.
    dotdot: HashMap<u32, u32>,
}

impl Names {
    fn get(&self, ino: u32, current: bool) -> Option<&(String, u32)> {
        if current { self.live.get(&ino).or_else(|| self.old.get(&ino)) } else { self.old.get(&ino).or_else(|| self.live.get(&ino)) }
    }
}

/// A directory entry at `o`, if it looks real: (inode, record length, name).
fn dirent(b: &[u8], o: usize, inodes: u32) -> Option<(u32, usize, &str)> {
    if o + 8 > b.len() {
        return None;
    }
    let ino = le32(b, o);
    let rec = le16(b, o + 4) as usize;
    let nlen = b[o + 6] as usize;
    let ft = b[o + 7];
    if rec < 8 || !rec.is_multiple_of(4) || o + rec > b.len() || 8 + nlen > rec || ino > inodes || nlen == 0 || ft > 7 {
        return None;
    }
    let name = std::str::from_utf8(&b[o + 8..o + 8 + nlen]).ok()?;
    if name.contains('/') || name.chars().any(char::is_control) {
        return None;
    }
    Some((ino, rec, name))
}

/// Entries of one folder block: those in use, and removed ones found in
/// the slack after each entry. In an indexed (htree) folder the slack
/// after ".." and empty whole-block entries hold the index, not names.
fn parse_dir(b: &[u8], dir: u32, inodes: u32, live: bool, htree: bool, names: &mut Names) {
    let mut o = 0usize;
    while o + 8 <= b.len() {
        let rec = le16(b, o + 4) as usize;
        if rec < 8 || o + rec > b.len() {
            break;
        }
        let real = 8 + b[o + 6] as usize;
        if let Some((ino, _, name)) = dirent(b, o, inodes)
            && ino != 0
        {
            match name {
                "." => {}
                ".." => {
                    names.dotdot.entry(dir).or_insert(ino);
                }
                _ => {
                    let m = if live { &mut names.live } else { &mut names.old };
                    m.entry(ino).or_insert_with(|| (name.to_string(), dir));
                }
            }
        }
        // Removed entries hide in this entry's slack.
        let mut s = (real + 3) & !3;
        let index = htree && ((o > 0 && &b[o + 8..o + 8 + b[o + 6] as usize] == b"..") || (le32(b, o) == 0 && rec == b.len()));
        if index {
            s = rec;
        } else if le32(b, o) == 0 {
            s = 0; // the entry itself is removed (first in its block)
        }
        while s + 12 <= rec {
            match dirent(b, o + s, inodes) {
                Some((ino, r, name)) if ino != 0 && name != "." && name != ".." && s + r <= rec => {
                    names.old.entry(ino).or_insert_with(|| (name.to_string(), dir));
                    s += (8 + name.len() + 3) & !3;
                }
                Some((0, _, name)) if s == 0 => s += (8 + name.len() + 3) & !3,
                _ => s += 4,
            }
        }
        o += rec;
    }
}

/// Folder path of `dir` from the root.
fn folder_of(names: &Names, mut dir: u32, cache: &mut HashMap<u32, Arc<str>>) -> Arc<str> {
    if let Some(f) = cache.get(&dir) {
        return f.clone();
    }
    let start = dir;
    let mut parts: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    while dir != ROOT && parts.len() < 64 && seen.insert(dir) {
        match names.get(dir, true) {
            Some((n, parent)) => {
                parts.push(n.clone());
                dir = *parent;
            }
            None => {
                let idx = dir;
                parts.push(crate::tf!("(lost folder {idx})"));
                match names.dotdot.get(&dir) {
                    Some(&p) => dir = p,
                    None => break,
                }
            }
        }
    }
    parts.reverse();
    let f: Arc<str> = parts.join("/").into();
    cache.insert(start, f.clone());
    f
}

/// A file extension from the first bytes, for files whose name is gone.
fn sniff(b: &[u8]) -> &'static str {
    let at = |o: usize, s: &[u8]| b.get(o..o + s.len()) == Some(s);
    if at(0, b"\xFF\xD8\xFF") {
        ".jpg"
    } else if at(0, b"\x89PNG") {
        ".png"
    } else if at(0, b"GIF8") {
        ".gif"
    } else if at(0, b"%PDF") {
        ".pdf"
    } else if at(0, b"PK\x03\x04") {
        ".zip"
    } else if at(4, b"ftypheic") || at(4, b"ftypheix") || at(4, b"ftypmif1") {
        ".heic"
    } else if at(4, b"ftypqt") {
        ".mov"
    } else if at(4, b"ftyp") {
        ".mp4"
    } else if at(0, b"RIFF") && at(8, b"WEBP") {
        ".webp"
    } else if at(0, b"RIFF") && at(8, b"WAVE") {
        ".wav"
    } else if at(0, b"RIFF") && at(8, b"AVI ") {
        ".avi"
    } else if at(0, b"\x1A\x45\xDF\xA3") {
        ".mkv"
    } else if at(0, b"ID3") || at(0, b"\xFF\xFB") {
        ".mp3"
    } else if at(0, b"SQLite format 3\0") {
        ".sqlite"
    } else if at(0, b"\x1F\x8B") {
        ".gz"
    } else if at(0, b"\x7FELF") {
        ""
    } else if !b.is_empty() && b.iter().take(512).all(|&c| c == b'\n' || c == b'\r' || c == b'\t' || (0x20..0x7F).contains(&c) || c >= 0x80) {
        ".txt"
    } else {
        ""
    }
}

// ------------------------------------------------------------------ listing

/// One version of an inode worth listing.
struct Found {
    ino: u32,
    inode: Inode,
    deleted: bool,
    /// The inode number is in use by another file now.
    reused: bool,
}

pub(super) fn list_ext(vol: &(impl Volume + ?Sized), mut progress: impl FnMut(u64, u64) -> bool) -> io::Result<Listing> {
    let ext = Ext::open(vol)?;
    let bitmap = ext.block_bitmap(vol);
    let mut notes: Vec<String> = Vec::new();
    let journal = match ext.journal_ino.map(|ino| Journal::open(&ext, vol, ino)) {
        Some(Ok(j)) => Some(j),
        Some(Err(e)) => {
            notes.push(crate::tf!("The journal could not be read ({e}), so fewer deleted files are found."));
            None
        }
        None => None,
    };
    let j = journal.as_ref();

    // Older versions of inodes, from inode-table blocks in the journal:
    // the newest version of each (inode, generation) that was in use.
    let mut old: HashMap<u32, Vec<(u32, Inode)>> = HashMap::new();
    if let Some(j) = j {
        for (&b, copies) in &j.copies {
            let Some(first) = ext.itable_block(b) else { continue };
            for &(seq, k, esc) in copies {
                let Some(blk) = j.read(vol, ext.bs, k, esc) else { continue };
                for (i, raw) in blk.chunks_exact(ext.isize).enumerate() {
                    let ino = first + i as u32;
                    let inode = Inode::parse(raw);
                    if !(inode.alive() && (inode.is_file() || inode.is_dir())) || (ino < ext.first_ino && ino != ROOT) || ino > ext.inodes {
                        continue;
                    }
                    let v = old.entry(ino).or_default();
                    match v.iter_mut().find(|(_, x)| x.generation == inode.generation) {
                        Some(e) if e.0 >= seq => {}
                        Some(e) => *e = (seq, inode),
                        None => v.push((seq, inode)),
                    }
                }
            }
        }
    }

    // Every inode table, as far as it was ever used.
    let total: u64 = ext.groups.iter().map(|g| ext.used_inodes(g) as u64 * ext.isize as u64).sum();
    let mut done = 0u64;
    let mut found: Vec<Found> = Vec::new();
    let mut buf = vec![0u8; READ_CHUNK as usize];
    for (g, gr) in ext.groups.iter().enumerate() {
        let n = ext.used_inodes(gr) as u64;
        let mut i = 0u64;
        while i < n {
            if !progress(done, total) {
                return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
            }
            let count = (n - i).min(READ_CHUNK / ext.isize as u64);
            let chunk = &mut buf[..(count * ext.isize as u64) as usize];
            if vol.read_at(gr.inode_table * ext.bs + i * ext.isize as u64, chunk).is_err() {
                // Inode by inode, skipping unreadable ones.
                for (k, raw) in chunk.chunks_exact_mut(ext.isize).enumerate() {
                    if vol.read_at(gr.inode_table * ext.bs + (i + k as u64) * ext.isize as u64, raw).is_err() {
                        raw.fill(0);
                    }
                }
            }
            for (k, raw) in chunk.chunks_exact(ext.isize).enumerate() {
                let ino = (g as u64 * ext.ipg as u64 + i + k as u64 + 1) as u32;
                if (ino < ext.first_ino && ino != ROOT) || ino > ext.inodes || ext.special.contains(&ino) {
                    continue;
                }
                let inode = Inode::parse(raw);
                let olds = old.remove(&ino).unwrap_or_default();
                if inode.alive() {
                    let generation = inode.generation;
                    if inode.is_file() || inode.is_dir() {
                        found.push(Found { ino, inode, deleted: false, reused: false });
                    }
                    for (_, o) in olds.into_iter().filter(|(_, o)| o.generation != generation) {
                        found.push(Found { ino, inode: o, deleted: true, reused: true });
                    }
                } else {
                    // Deleted: the block list left in the inode, if any
                    // (ext2/3, debugfs), else the journal's copies.
                    let usable = (inode.is_file() || inode.is_dir())
                        && matches!(block_map(&ext, vol, &inode, None, true), Map::Runs(_) | Map::Inline(_));
                    let generation = inode.generation;
                    let mut olds = olds;
                    olds.sort_unstable_by_key(|a| std::cmp::Reverse(a.0));
                    if usable {
                        let mut inode = inode;
                        if let Some((_, o)) = olds.iter().find(|(_, o)| o.generation == generation) {
                            // The journal knows its size and folder-type.
                            if inode.size == 0 {
                                inode.size = o.size;
                            }
                        }
                        found.push(Found { ino, inode, deleted: true, reused: false });
                        olds.retain(|(_, o)| o.generation != generation);
                    }
                    let newest = olds.first().map(|(_, o)| o.generation);
                    for (_, o) in olds {
                        let reused = Some(o.generation) != newest;
                        found.push(Found { ino, inode: o, deleted: true, reused });
                    }
                }
            }
            done += chunk.len() as u64;
            i += count;
        }
        if found.len() > MAX_ITEMS {
            break;
        }
    }

    // Folders: names from their entries, in use and removed, on disk and
    // in the journal.
    let mut names = Names::default();
    let mut seen_blocks: HashSet<(u32, u64)> = HashSet::new();
    let mut blk = vec![0u8; ext.bs as usize];
    for f in found.iter().filter(|f| f.inode.is_dir()) {
        let Map::Runs(runs) = block_map(&ext, vol, &f.inode, j, f.deleted) else { continue };
        let htree = f.inode.flags & FL_INDEX != 0;
        for b in blocks_of(&runs).take((MAX_DIR / ext.bs) as usize) {
            if !seen_blocks.insert((f.ino, b)) {
                continue;
            }
            if vol.read_at(b * ext.bs, &mut blk).is_ok() {
                parse_dir(&blk, f.ino, ext.inodes, !f.deleted, htree, &mut names);
            }
            if let Some(copies) = j.and_then(|j| j.copies.get(&b)) {
                for &(_, k, esc) in copies {
                    if let Some(c) = j.unwrap().read(vol, ext.bs, k, esc) {
                        parse_dir(&c, f.ino, ext.inodes, false, htree, &mut names);
                    }
                }
            }
        }
    }

    // The list.
    let bits = bitmap.as_ref().ok();
    let in_use = |b: u64| bits.is_none_or(|m| m.get((b / 8) as usize).is_none_or(|x| x & (1 << (b % 8)) != 0));
    let mut folders: HashMap<u32, Arc<str>> = HashMap::new();
    let unknown: Arc<str> = crate::t!("(unknown folder)").into();
    let mut items = Vec::new();
    let mut seen: HashSet<(u32, u32)> = HashSet::new();
    for f in found.into_iter().filter(|f| f.inode.is_file()) {
        if items.len() >= MAX_ITEMS || !seen.insert((f.ino, f.inode.generation)) {
            continue;
        }
        let map = block_map(&ext, vol, &f.inode, j, f.deleted);
        let mut size = f.inode.size;
        if size == 0
            && let Map::Runs(r) = &map
        {
            // The deletion zeroed the size: whole blocks.
            size = r.iter().map(|r| r.clusters).sum::<u64>() * ext.bs;
        }
        let (data, condition) = match map {
            _ if size == 0 => (Data::Runs(Vec::new()), Condition::Empty),
            Map::Inline(v) => (Data::Resident(v), Condition::Good),
            Map::None => (Data::Missing, Condition::Incomplete),
            Map::Runs(runs) => {
                let cond = if !f.deleted || bits.is_none() {
                    Condition::Good
                } else {
                    let (mut used, mut all) = (0u64, 0u64);
                    for b in blocks_of(&runs) {
                        all += 1;
                        used += u64::from(in_use(b));
                    }
                    if used == 0 {
                        Condition::Good
                    } else if used >= all {
                        Condition::Overwritten
                    } else {
                        Condition::Partial(((used * 100 / all.max(1)) as u8).max(1))
                    }
                };
                (Data::Runs(runs), cond)
            }
        };
        let (name, folder) = match names.get(f.ino, !f.deleted).filter(|_| !f.reused) {
            Some((n, dir)) => (n.clone(), folder_of(&names, *dir, &mut folders)),
            None => {
                let mut ext_ = "";
                if let Data::Runs(r) = &data
                    && let Some(b) = blocks_of(r).next()
                    && vol.read_at(b * ext.bs, &mut blk).is_ok()
                {
                    ext_ = sniff(&blk[..(size.min(ext.bs)) as usize]);
                }
                let name = if f.reused { format!("inode-{}-{:x}{ext_}", f.ino, f.inode.generation) } else { format!("inode-{}{ext_}", f.ino) };
                (name, unknown.clone())
            }
        };
        items.push(Item { record: f.ino as u64, name, folder, size, modified: f.inode.mtime, deleted: f.deleted, condition, data });
    }
    if let Err(e) = &bitmap {
        notes.push(crate::tf!("The block bitmap could not be read ({e}), so it is unknown whether deleted files were overwritten."));
    }
    let deleted = items.iter().filter(|i| i.deleted).count();
    if ext.journal_ino.is_some() {
        notes.push(
            crate::t!("ext4 wipes the block list of a deleted file; diskscope finds it in older copies kept in the journal, which holds only the most recent changes. Files not listed may still turn up with \"Deep: search by content\".").into(),
        );
    }
    Ok(Listing { items, cluster: ext.bs, base: 0, deleted, note: (!notes.is_empty()).then(|| notes.join(" ")) })
}

/// Blocks in use, from the block bitmaps.
pub(super) fn used_ext(vol: &(impl Volume + ?Sized)) -> io::Result<Used> {
    let ext = Ext::open(vol)?;
    Ok(Used { start: 0, cluster: ext.bs, bits: ext.block_bitmap(vol)? })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    fn tool(cmd: &str) -> bool {
        Command::new(cmd).arg("-V").output().is_ok()
    }

    fn img(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("diskscope-ext-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn debugfs(image: &Path, cmds: &str) -> String {
        let script = image.with_extension("cmds");
        std::fs::write(&script, cmds).unwrap();
        let o = Command::new("debugfs").arg("-w").arg("-f").arg(&script).arg(image).output().unwrap();
        String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr)
    }

    fn pattern(len: usize, seed: u8) -> Vec<u8> {
        (0..len).map(|i| (i as u32).wrapping_mul(2654435761).rotate_left(seed as u32) as u8 ^ seed).collect()
    }

    /// A 32 MiB ext4 image with two folders and some files.
    fn make(dir: &Path, extra: &str) -> (PathBuf, Vec<(&'static str, Vec<u8>)>) {
        let image = dir.join("fs.img");
        let st = Command::new("mkfs.ext4").args(["-q", "-F", "-b", "4096", "-E", "lazy_itable_init=1"]).arg(&image).arg("32M").status().unwrap();
        assert!(st.success());
        let files = vec![
            ("photo.jpg", [b"\xFF\xD8\xFF\xE0".to_vec(), pattern(300_000, 3)].concat()),
            ("notes.txt", b"hello from ext4\n".repeat(500)),
            ("tiny.bin", b"x".to_vec()),
        ];
        let mut cmds = String::from("mkdir docs\nmkdir docs/old\n");
        for (i, (name, data)) in files.iter().enumerate() {
            let src = dir.join(name);
            std::fs::write(&src, data).unwrap();
            let target = ["docs/", "docs/old/", ""][i];
            cmds += &format!("write {} {target}{name}\n", src.display());
        }
        cmds += extra;
        debugfs(&image, &cmds);
        (image, files)
    }

    fn open(image: &Path) -> std::fs::File {
        std::fs::File::open(image).unwrap()
    }

    fn content(f: &std::fs::File, l: &Listing, name: &str) -> (Vec<u8>, &'static str) {
        let i = l.items.iter().position(|it| it.name == name).unwrap_or_else(|| panic!("{name} not listed: {:?}", l.items.iter().map(|i| &i.name).collect::<Vec<_>>()));
        let _ = l.items[i].folder.as_ref();
        (super::super::read_item(f, l, i, u64::MAX).unwrap().0, if l.items[i].deleted { "deleted" } else { "live" })
    }

    #[test]
    fn existing_and_debugfs_deleted_files_are_listed() {
        if !tool("mkfs.ext4") || !tool("debugfs") {
            eprintln!("skipped: e2fsprogs not installed");
            return;
        }
        let dir = img("plain");
        let (image, files) = make(&dir, "rm docs/photo.jpg\n");
        let f = open(&image);
        let l = list_ext(&f, |_, _| true).unwrap();
        let photo = l.items.iter().find(|i| i.name == "photo.jpg").unwrap();
        assert!(photo.deleted);
        assert_eq!(&*photo.folder, "docs");
        assert_eq!(photo.condition, Condition::Good);
        assert_eq!(content(&f, &l, "photo.jpg").0, files[0].1);
        let notes = l.items.iter().find(|i| i.name == "notes.txt").unwrap();
        assert!(!notes.deleted);
        assert_eq!(&*notes.folder, "docs/old");
        assert_eq!(content(&f, &l, "notes.txt").0, files[1].1);
        assert_eq!(content(&f, &l, "tiny.bin").0, b"x");
        assert_eq!(l.deleted, 1);
        assert_eq!(l.items.len(), 3, "the orphan file is not listed");
        // The free-space map marks the existing file's blocks only.
        let u = used_ext(&f).unwrap();
        let Data::Runs(r) = &notes.data else { panic!() };
        assert!(u.is_used(r[0].lcn.unwrap() * l.cluster));
        let Data::Runs(r) = &photo.data else { panic!() };
        assert!(!u.is_used(r[0].lcn.unwrap() * l.cluster));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_file_deleted_like_the_kernel_does_comes_back_from_the_journal() {
        if !tool("mkfs.ext4") || !tool("debugfs") {
            eprintln!("skipped: e2fsprogs not installed");
            return;
        }
        let dir = img("journal");
        let (image, files) = make(&dir, "");
        // Where the photo's inode lives, and a copy of that block as it is
        // now (the kernel journals it before deleting).
        let out = debugfs(&image, "stat docs/photo.jpg\n");
        let ino: u32 = out.split("Inode: ").nth(1).unwrap().split_whitespace().next().unwrap().parse().unwrap();
        let out = debugfs(&image, &format!("imap <{ino}>\n"));
        let blk: u64 = out.split("located at block ").nth(1).unwrap().split(',').next().unwrap().trim().parse().unwrap();
        let mut copy = vec![0u8; 4096];
        crate::rawio::read_exact_at(&open(&image), &mut copy, blk * 4096).unwrap();
        let saved = dir.join("itable.bin");
        std::fs::write(&saved, &copy).unwrap();
        // Delete it, then wipe the block list and size as ext4 does.
        debugfs(&image, &format!("rm docs/photo.jpg\nsif <{ino}> size 0\nsif <{ino}> block[1] 0x00040000\nsif <{ino}> block[3] 0\nsif <{ino}> block[4] 0\nsif <{ino}> block[5] 0\n"));
        // Kernel-style: no usable block list in the inode any more.
        let f = open(&image);
        let ext = Ext::open(&f).unwrap();
        assert!(matches!(block_map(&ext, &f, &ext.read_inode(&f, ino).unwrap(), None, true), Map::None));
        drop(f);
        debugfs(&image, &format!("jo\njw -b {blk} {}\njc\n", saved.display()));

        let f = open(&image);
        let l = list_ext(&f, |_, _| true).unwrap();
        let photo = l.items.iter().find(|i| i.record == ino as u64).expect("found through the journal");
        assert!(photo.deleted);
        assert_eq!(photo.size, files[0].1.len() as u64, "size from the journal");
        assert_eq!(photo.condition, Condition::Good);
        assert_eq!(super::super::read_item(&f, &l, l.items.iter().position(|i| i.record == ino as u64).unwrap(), u64::MAX).unwrap().0, files[0].1);
        // Its name survives in the folder's slack.
        assert_eq!(photo.name, "photo.jpg");
        assert_eq!(&*photo.folder, "docs");
        assert!(l.note.is_some());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn removed_entries_are_found_in_slack() {
        // "a" (inode 12) then "photo.jpg" (inode 13) merged into it.
        let mut b = vec![0u8; 4096];
        let put = |b: &mut [u8], o: usize, ino: u32, rec: u16, name: &str| {
            b[o..o + 4].copy_from_slice(&ino.to_le_bytes());
            b[o + 4..o + 6].copy_from_slice(&rec.to_le_bytes());
            b[o + 6] = name.len() as u8;
            b[o + 7] = 1;
            b[o + 8..o + 8 + name.len()].copy_from_slice(name.as_bytes());
        };
        put(&mut b, 0, 12, 4096, "a");
        put(&mut b, 12, 13, 4084, "photo.jpg");
        let mut n = Names::default();
        parse_dir(&b, 2, 100, true, false, &mut n);
        assert_eq!(n.live.get(&12).unwrap().0, "a");
        assert_eq!(n.old.get(&13).unwrap(), &("photo.jpg".to_string(), 2));
        assert!(!n.live.contains_key(&13));
    }

    #[test]
    fn unnamed_files_get_an_extension_from_their_content() {
        assert_eq!(sniff(b"\xFF\xD8\xFF\xE1...."), ".jpg");
        assert_eq!(sniff(b"\0\0\0\x18ftypmp42"), ".mp4");
        assert_eq!(sniff(b"plain words\n"), ".txt");
        assert_eq!(sniff(&[0, 1, 2, 3]), "");
    }
}
