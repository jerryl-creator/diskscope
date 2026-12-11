//! Recognises filesystems and volume formats from their first bytes, and
//! reads their size, label and ID. Used by the storage map and by the
//! lost-partition scan. Read-only.

use crate::rawio::{Volume, hex, text, u16_le, u32_be, u32_le, u64_be, u64_le, uuid_be};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Fs {
    Ntfs,
    Fat12,
    Fat16,
    Fat32,
    ExFat,
    Ext2,
    Ext3,
    Ext4,
    Xfs,
    Btrfs,
    F2fs,
    Swap,
    Luks,
    Lvm,
    BitLocker,
    Refs,
    HfsPlus,
    Apfs,
}

impl Fs {
    pub fn label(self) -> &'static str {
        match self {
            Fs::Ntfs => "NTFS",
            Fs::Fat12 => "FAT12",
            Fs::Fat16 => "FAT16",
            Fs::Fat32 => "FAT32",
            Fs::ExFat => "exFAT",
            Fs::Ext2 => "ext2",
            Fs::Ext3 => "ext3",
            Fs::Ext4 => "ext4",
            Fs::Xfs => "XFS",
            Fs::Btrfs => crate::t!("Btrfs"),
            Fs::F2fs => "F2FS",
            Fs::Swap => crate::t!("Linux swap"),
            Fs::Luks => crate::t!("LUKS (encrypted)"),
            Fs::Lvm => crate::t!("LVM physical volume"),
            Fs::BitLocker => crate::t!("BitLocker (encrypted)"),
            Fs::Refs => crate::t!("ReFS"),
            Fs::HfsPlus => "HFS+",
            Fs::Apfs => "APFS",
        }
    }

    /// The partition type (see [`crate::partition::KINDS`]) that usually
    /// holds this filesystem.
    pub fn kind_label(self) -> &'static str {
        match self {
            Fs::Ntfs | Fs::ExFat | Fs::BitLocker | Fs::Refs | Fs::Fat12 | Fs::Fat16 => crate::t!("Microsoft basic data"),
            Fs::Fat32 => crate::t!("Microsoft basic data"),
            Fs::Swap => crate::t!("Linux swap"),
            Fs::Lvm => crate::t!("Linux LVM"),
            _ => crate::t!("Linux filesystem"),
        }
    }

    pub fn is_encrypted(self) -> bool {
        matches!(self, Fs::Luks | Fs::BitLocker)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probe {
    pub fs: Fs,
    pub label: Option<String>,
    /// Filesystem UUID or serial number.
    pub id: Option<String>,
    /// Size of the filesystem in bytes, when the format records it.
    pub size: Option<u64>,
    /// Sector size the filesystem was made for.
    pub sector: Option<u32>,
}

impl Probe {
    fn new(fs: Fs) -> Probe {
        Probe { fs, label: None, id: None, size: None, sector: None }
    }
}

/// Bytes read from the start of a candidate.
pub const HEAD: usize = 4096;
/// Btrfs keeps its superblock 64 KiB in.
const BTRFS_AT: u64 = 0x1_0000;

/// Looks for a filesystem starting at byte `off` of `vol`.
pub fn probe(vol: &(impl Volume + ?Sized), off: u64) -> Option<Probe> {
    let mut head = vec![0u8; HEAD];
    vol.read_at(off, &mut head).ok()?;
    if let Some(p) = probe_head(&head) {
        return Some(p);
    }
    let mut sb = vec![0u8; HEAD];
    vol.read_at(off + BTRFS_AT, &mut sb).ok()?;
    probe_btrfs(&sb)
}

/// Recognises a filesystem from its first 4 KiB (everything but Btrfs).
/// Sizes are read from the header as stored: a damaged one can hold any
/// value, so every product is checked and an overflow means "size unknown".
pub fn probe_head(b: &[u8]) -> Option<Probe> {
    if b.len() < HEAD {
        return None;
    }
    let sig = b[510] == 0x55 && b[511] == 0xAA;
    let oem = &b[3..11];

    if oem == b"NTFS    " && sig {
        let bps = u16_le(b, 0x0B) as u64;
        let sectors = u64_le(b, 0x28);
        if !bps.is_power_of_two() || !(256..=4096).contains(&bps) || sectors == 0 {
            return None;
        }
        let mut p = Probe::new(Fs::Ntfs);
        // The total excludes the backup boot sector in the last sector.
        p.size = sectors.checked_add(1).and_then(|n| n.checked_mul(bps));
        p.sector = Some(bps as u32);
        p.id = Some(hex(&b[0x48..0x50], true));
        return Some(p);
    }
    if oem == b"-FVE-FS-" {
        let mut p = Probe::new(Fs::BitLocker);
        let bps = u16_le(b, 0x0B);
        p.sector = (bps.is_power_of_two() && bps >= 512).then_some(bps as u32);
        return Some(p);
    }
    if &b[3..11] == b"ReFS\0\0\0\0" {
        let mut p = Probe::new(Fs::Refs);
        let sectors = u64_le(b, 0x18);
        let bps = u32_le(b, 0x20) as u64;
        if bps.is_power_of_two() && bps >= 512 && sectors > 0 {
            p.size = sectors.checked_mul(bps);
            p.sector = Some(bps as u32);
        }
        p.id = Some(hex(&b[0x38..0x40], true));
        return Some(p);
    }
    if oem == b"EXFAT   " && sig {
        let shift = b[0x6C] as u32;
        if !(9..=12).contains(&shift) {
            return None;
        }
        let mut p = Probe::new(Fs::ExFat);
        p.size = Some(u64_le(b, 0x48) << shift);
        p.sector = Some(1 << shift);
        p.id = Some(serial32(u32_le(b, 0x64)));
        return Some(p);
    }
    if sig && let Some(p) = probe_fat(b) {
        return Some(p);
    }
    if &b[0..6] == b"LUKS\xba\xbe" {
        let mut p = Probe::new(Fs::Luks);
        p.id = text(&b[168..208]);
        p.label = if u16::from_be_bytes([b[6], b[7]]) == 2 { text(&b[24..72]) } else { None };
        return Some(p);
    }
    if &b[512..520] == b"LABELONE" && &b[512 + 24..512 + 32] == b"LVM2 001" {
        let hdr = 512 + u32_le(b, 512 + 20) as usize;
        let mut p = Probe::new(Fs::Lvm);
        p.id = b.get(hdr..hdr + 32).and_then(text);
        p.size = b.get(hdr + 32..hdr + 40).map(|s| u64_le(s, 0)).filter(|&s| s > 0);
        return Some(p);
    }
    if &b[0..4] == b"XFSB" {
        let bs = u32_be(b, 4) as u64;
        if !bs.is_power_of_two() || !(512..=65536).contains(&bs) {
            return None;
        }
        let mut p = Probe::new(Fs::Xfs);
        p.size = u64_be(b, 8).checked_mul(bs);
        p.id = uuid_be(&b[32..48]);
        p.label = text(&b[108..120]);
        p.sector = Some(u16::from_be_bytes([b[102], b[103]]) as u32).filter(|&s| s >= 512);
        return Some(p);
    }
    if &b[HEAD - 10..HEAD] == b"SWAPSPACE2" {
        let mut p = Probe::new(Fs::Swap);
        let last = u32_le(b, 1024 + 4) as u64;
        p.size = (last > 0).then(|| (last + 1) * HEAD as u64);
        p.id = uuid_be(&b[1024 + 12..1024 + 28]);
        p.label = text(&b[1024 + 28..1024 + 44]);
        return Some(p);
    }
    // ext2/3/4: superblock at byte 1024.
    let sb = &b[1024..2048];
    if u16_le(sb, 0x38) == 0xEF53 {
        let log = u32_le(sb, 0x18);
        if log > 6 {
            return None;
        }
        let bs = 1024u64 << log;
        let compat = u32_le(sb, 0x5C);
        let incompat = u32_le(sb, 0x60);
        let mut blocks = u32_le(sb, 0x04) as u64;
        if incompat & 0x80 != 0 {
            blocks |= (u32_le(sb, 0x150) as u64) << 32;
        }
        let fs = if incompat & (0x40 | 0x80 | 0x200) != 0 {
            Fs::Ext4
        } else if compat & 0x4 != 0 {
            Fs::Ext3
        } else {
            Fs::Ext2
        };
        let mut p = Probe::new(fs);
        p.size = blocks.checked_mul(bs);
        p.id = uuid_be(&sb[0x68..0x78]);
        p.label = text(&sb[0x78..0x88]);
        return Some(p);
    }
    if u32_le(sb, 0) == 0xF2F5_2010 {
        let log = u32_le(sb, 16);
        let mut p = Probe::new(Fs::F2fs);
        if (9..=16).contains(&log) {
            p.size = Some(u64_le(sb, 36) << log);
        }
        return Some(p);
    }
    if (&sb[0..2] == b"H+" || &sb[0..2] == b"HX") && matches!(u16::from_be_bytes([sb[2], sb[3]]), 4 | 5) {
        let bs = u32_be(sb, 40) as u64;
        let mut p = Probe::new(Fs::HfsPlus);
        if bs.is_power_of_two() && bs >= 512 {
            p.size = Some(u32_be(sb, 44) as u64 * bs);
        }
        return Some(p);
    }
    if &b[32..36] == b"NXSB" {
        let bs = u32_le(b, 36) as u64;
        let mut p = Probe::new(Fs::Apfs);
        if bs.is_power_of_two() && bs >= 4096 {
            p.size = u64_le(b, 40).checked_mul(bs);
        }
        p.id = uuid_be(&b[72..88]);
        return Some(p);
    }
    None
}

fn probe_btrfs(sb: &[u8]) -> Option<Probe> {
    if sb.get(0x40..0x48) != Some(b"_BHRfS_M") {
        return None;
    }
    let mut p = Probe::new(Fs::Btrfs);
    p.size = Some(u64_le(sb, 0x70)).filter(|&s| s > 0);
    p.id = uuid_be(&sb[0x20..0x30]);
    p.label = text(&sb[0x12B..0x12B + 256]);
    Some(p)
}

fn serial32(v: u32) -> String {
    format!("{:04X}-{:04X}", v >> 16, v & 0xffff)
}

/// FAT12/16/32 boot sector with a sane BIOS parameter block.
fn probe_fat(b: &[u8]) -> Option<Probe> {
    let bps = u16_le(b, 0x0B) as u64;
    let spc = b[0x0D] as u64;
    let reserved = u16_le(b, 0x0E) as u64;
    let fats = b[0x10] as u64;
    let root_entries = u16_le(b, 0x11) as u64;
    let media = b[0x15];
    if !bps.is_power_of_two() || !(512..=4096).contains(&bps) || !spc.is_power_of_two() || reserved == 0 || !(1..=2).contains(&fats) {
        return None;
    }
    if media != 0xF0 && media < 0xF8 {
        return None;
    }
    if b[0] != 0xEB && b[0] != 0xE9 {
        return None;
    }
    let total = match u16_le(b, 0x13) {
        0 => u32_le(b, 0x20) as u64,
        n => n as u64,
    };
    if total == 0 {
        return None;
    }
    let fat_size = match u16_le(b, 0x16) {
        0 => u32_le(b, 0x24) as u64,
        n => n as u64,
    };
    let fat32 = u16_le(b, 0x16) == 0;
    let (label_at, serial_at) = if fat32 { (0x47, 0x43) } else { (0x2B, 0x27) };
    let fs = if fat32 {
        Fs::Fat32
    } else {
        // Cluster count decides FAT12 vs FAT16.
        let root_sectors = (root_entries * 32).div_ceil(bps);
        let data = total.saturating_sub(reserved + fats * fat_size + root_sectors);
        if data / spc < 4085 { Fs::Fat12 } else { Fs::Fat16 }
    };
    let mut p = Probe::new(fs);
    p.size = Some(total * bps);
    p.sector = Some(bps as u32);
    // Extended boot signature 0x29 means label and serial are present.
    if b[serial_at - 1] == 0x29 {
        p.id = Some(serial32(u32_le(b, serial_at)));
        p.label = text(&b[label_at..label_at + 11]).filter(|l| l != "NO NAME");
    }
    Some(p)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Writes a minimal but valid header of `fs` covering `size` bytes.
    pub(crate) fn make(fs: Fs, size: u64) -> Vec<u8> {
        let mut b = vec![0u8; 0x1_1000];
        let put16 = |b: &mut [u8], o: usize, v: u16| b[o..o + 2].copy_from_slice(&v.to_le_bytes());
        let put32 = |b: &mut [u8], o: usize, v: u32| b[o..o + 4].copy_from_slice(&v.to_le_bytes());
        let put64 = |b: &mut [u8], o: usize, v: u64| b[o..o + 8].copy_from_slice(&v.to_le_bytes());
        match fs {
            Fs::Ntfs => {
                b[0] = 0xEB;
                b[3..11].copy_from_slice(b"NTFS    ");
                put16(&mut b, 0x0B, 512);
                b[0x0D] = 8;
                put64(&mut b, 0x28, size / 512 - 1);
                put64(&mut b, 0x30, 4);
                put64(&mut b, 0x48, 0x1122_3344_5566_7788);
                b[0x40] = 0xF6;
                b[510] = 0x55;
                b[511] = 0xAA;
            }
            Fs::Fat32 => {
                b[0] = 0xEB;
                b[3..11].copy_from_slice(b"MSDOS5.0");
                put16(&mut b, 0x0B, 512);
                b[0x0D] = 8;
                put16(&mut b, 0x0E, 32);
                b[0x10] = 2;
                b[0x15] = 0xF8;
                put32(&mut b, 0x20, (size / 512) as u32);
                put32(&mut b, 0x24, 1000);
                b[0x42] = 0x29;
                put32(&mut b, 0x43, 0xABCD_1234);
                b[0x47..0x52].copy_from_slice(b"EFI        ");
                b[0x52..0x5A].copy_from_slice(b"FAT32   ");
                b[510] = 0x55;
                b[511] = 0xAA;
            }
            Fs::Ext4 => {
                let sb = 1024;
                put32(&mut b, sb + 4, (size / 4096) as u32);
                put32(&mut b, sb + 0x18, 2);
                put16(&mut b, sb + 0x38, 0xEF53);
                put32(&mut b, sb + 0x60, 0x40);
                b[sb + 0x68..sb + 0x78].copy_from_slice(&[0x11; 16]);
                b[sb + 0x78..sb + 0x7E].copy_from_slice(b"rootfs");
            }
            Fs::Btrfs => {
                let sb = 0x1_0000;
                b[sb + 0x40..sb + 0x48].copy_from_slice(b"_BHRfS_M");
                put64(&mut b, sb + 0x70, size);
                b[sb + 0x20..sb + 0x30].copy_from_slice(&[0x22; 16]);
                b[sb + 0x12B..sb + 0x12B + 4].copy_from_slice(b"home");
            }
            Fs::Swap => {
                b[HEAD - 10..HEAD].copy_from_slice(b"SWAPSPACE2");
                put32(&mut b, 1024, 1);
                put32(&mut b, 1028, (size / 4096 - 1) as u32);
            }
            Fs::ExFat => {
                b[0] = 0xEB;
                b[3..11].copy_from_slice(b"EXFAT   ");
                put64(&mut b, 0x48, size / 512);
                b[0x6C] = 9;
                b[510] = 0x55;
                b[511] = 0xAA;
            }
            Fs::Xfs => {
                b[0..4].copy_from_slice(b"XFSB");
                b[4..8].copy_from_slice(&4096u32.to_be_bytes());
                b[8..16].copy_from_slice(&(size / 4096).to_be_bytes());
                b[108..112].copy_from_slice(b"data");
            }
            Fs::Luks => {
                b[0..6].copy_from_slice(b"LUKS\xba\xbe");
                b[6..8].copy_from_slice(&2u16.to_be_bytes());
                b[168..172].copy_from_slice(b"abcd");
            }
            _ => unimplemented!("test header for {fs:?}"),
        }
        b
    }

    #[test]
    fn recognises_each_format() {
        const M: u64 = 1 << 20;
        for (fs, size) in [
            (Fs::Ntfs, 300 * M),
            (Fs::Fat32, 100 * M),
            (Fs::Ext4, 64 * M),
            (Fs::Btrfs, 256 * M),
            (Fs::Swap, 8 * M),
            (Fs::ExFat, 32 * M),
            (Fs::Xfs, 512 * M),
        ] {
            let img = make(fs, size);
            let p = probe(img.as_slice(), 0).unwrap_or_else(|| panic!("{fs:?} not recognised"));
            assert_eq!(p.fs, fs);
            assert_eq!(p.size, Some(size), "{fs:?} size");
        }
        let p = probe(make(Fs::Fat32, 100 << 20).as_slice(), 0).unwrap();
        assert_eq!(p.label.as_deref(), Some("EFI"));
        assert_eq!(p.id.as_deref(), Some("ABCD-1234"));
        let p = probe(make(Fs::Ext4, 64 << 20).as_slice(), 0).unwrap();
        assert_eq!(p.label.as_deref(), Some("rootfs"));
        assert_eq!(p.id.as_deref(), Some("11111111-1111-1111-1111-111111111111"));
        assert_eq!(probe(make(Fs::Btrfs, 1 << 30).as_slice(), 0).unwrap().label.as_deref(), Some("home"));
        assert_eq!(probe(make(Fs::Luks, 0).as_slice(), 0).unwrap().id.as_deref(), Some("abcd"));
        assert!(probe(vec![0u8; 0x1_1000].as_slice(), 0).is_none());
    }

    #[test]
    fn rejects_mbr_as_fat() {
        // An MBR has 0x55AA but no valid BPB.
        let mut b = vec![0u8; 0x1_1000];
        b[0] = 0xFA;
        b[510] = 0x55;
        b[511] = 0xAA;
        b[446 + 4] = 0x07;
        assert!(probe(b.as_slice(), 0).is_none());
    }
}
