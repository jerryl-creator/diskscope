//! Robustness: every parser that reads bytes from a disk is fed random
//! and corrupted input, and must return an error or a result, never panic.
//! A damaged disk is exactly what a recovery tool is pointed at.

use crate::imaging::RangeMap;
use crate::partition::{Target, io};
use crate::rawio::Volume;
use crate::scan::Progress;
use crate::{fsprobe, identity, lost, ntfs, recover, smart};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64};

/// SplitMix64: small, fast and reproducible from a seed.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.next() as u8).collect()
    }
}

/// A copy of `valid` with a few bytes changed. Most changes land on bytes
/// that were not zero, where the structures are, so the parser gets past
/// its first checks and into the interesting code.
fn mutate(rng: &mut Rng, valid: &[u8], live: &[usize]) -> Vec<u8> {
    let mut b = valid.to_vec();
    for _ in 0..1 + rng.below(8) {
        let i = if !live.is_empty() && rng.below(5) != 0 { live[rng.below(live.len())] } else { rng.below(b.len()) };
        b[i] = match rng.below(4) {
            0 => 0,
            1 => 0xFF,
            2 => b[i] ^ (1 << rng.below(8)),
            _ => rng.next() as u8,
        };
    }
    b
}

fn live(b: &[u8]) -> Vec<usize> {
    b.iter().enumerate().filter(|(_, v)| **v != 0).map(|(i, _)| i).collect()
}

/// Seed from the environment so a failure can be replayed.
fn rng() -> Rng {
    let seed = std::env::var("DISKSCOPE_FUZZ_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(0x5EED);
    Rng(seed)
}

#[test]
fn ntfs_parsers_survive_corruption() {
    let mut rng = rng();
    let valid = ntfs::tests::build_volume();
    let live = live(&valid);
    for _ in 0..400 {
        let vol = mutate(&mut rng, &valid, &live);
        let _ = ntfs::scan_volume(vol.as_slice(), "X".into(), &Progress::default());
        if let Ok(listing) = recover::list(vol.as_slice(), |_, _| true) {
            for i in 0..listing.items.len().min(8) {
                let _ = recover::read_item(vol.as_slice(), &listing, i, 1 << 20);
            }
        }
    }
    for n in [0, 1, 512, 4096, 70_000] {
        let vol = rng.bytes(n);
        let _ = ntfs::scan_volume(vol.as_slice(), "X".into(), &Progress::default());
        let _ = recover::list(vol.as_slice(), |_, _| true);
    }
}

#[test]
fn fat_and_exfat_recovery_survive_corruption() {
    let mut rng = rng();
    for fs in [fsprobe::Fs::Fat32, fsprobe::Fs::ExFat] {
        // A valid header on a small volume, then corrupted.
        let mut valid = fsprobe::tests::make(fs, 4 << 20);
        valid.resize(4 << 20, 0);
        let live = live(&valid[..0x1_1000]);
        for _ in 0..300 {
            let vol = mutate(&mut rng, &valid, &live);
            if let Ok(l) = recover::list(vol.as_slice(), |_, _| true) {
                for i in 0..l.items.len().min(4) {
                    let _ = recover::read_item(vol.as_slice(), &l, i, 1 << 20);
                }
            }
        }
    }
    // Random directory contents behind a valid FAT32 header.
    let mut v = fsprobe::tests::make(fsprobe::Fs::Fat32, 4 << 20);
    v.resize(4 << 20, 0);
    for _ in 0..100 {
        let mut vol = v.clone();
        let n = rng.below(256 << 10);
        let at = 0x1_1000 + rng.below(1 << 20);
        let junk = rng.bytes(n);
        let end = (at + n).min(vol.len());
        vol[at..end].copy_from_slice(&junk[..end - at]);
        let _ = recover::list(vol.as_slice(), |_, _| true);
    }
}

#[test]
fn carving_survives_planted_headers() {
    let mut rng = rng();
    let heads: [&[u8]; 9] = [
        &[0xFF, 0xD8, 0xFF, 0xE0],
        b"\x89PNG\r\n\x1a\n",
        b"GIF89a",
        b"BM\0\0\0\0\0\0\0\0\x36\0\0\0\x28\0",
        b"\0\0\0\x20ftypisom",
        b"RIFF\0\0\0\0AVI ",
        &[0x1A, 0x45, 0xDF, 0xA3, 0x84],
        b"%PDF-1.7",
        b"PK\x03\x04\x14",
    ];
    for _ in 0..40 {
        let mut vol = rng.bytes(1 << 20);
        for _ in 0..30 {
            let at = rng.below(vol.len() / 512) * 512;
            let h = heads[rng.below(heads.len())];
            let end = (at + h.len()).min(vol.len());
            vol[at..end].copy_from_slice(&h[..end - at]);
        }
        if let Ok(l) = recover::carve::search(vol.as_slice(), vol.len() as u64, |_, _| true) {
            for i in 0..l.items.len().min(4) {
                let _ = recover::read_item(vol.as_slice(), &l, i, 1 << 20);
            }
        }
    }
}

#[test]
fn filesystem_probe_survives_corruption() {
    use fsprobe::Fs::*;
    let mut rng = rng();
    // The kinds the test helper can write a header for; the rest are
    // covered by the random-bytes pass below.
    let all = [Ntfs, Fat32, ExFat, Ext4, Xfs, Btrfs, Swap, Luks];
    for fs in all {
        let valid = fsprobe::tests::make(fs, 64 << 20);
        let live = live(&valid);
        for _ in 0..200 {
            let b = mutate(&mut rng, &valid, &live);
            let _ = fsprobe::probe_head(&b);
            let cut = rng.below(b.len());
            let _ = fsprobe::probe_head(&b[..cut]);
        }
    }
    for _ in 0..300 {
        let n = rng.below(0x1_2000);
        let _ = fsprobe::probe_head(&rng.bytes(n));
    }
}

#[test]
fn identify_and_smart_parsers_survive_random_input() {
    let mut rng = rng();
    for _ in 0..300 {
        let n = [0, 1, 255, 511, 512, 4095, 4096][rng.below(7)];
        let b = rng.bytes(n);
        let _ = identity::parse_nvme_controller(&b);
        let _ = identity::parse_nvme_namespace(&b);
        let _ = identity::parse_ata_identify(&b);
        if b.len() >= 512 {
            let _ = smart::parse_nvme(&b); // the log is always 512 bytes
        }
        let _ = smart::parse_ata(&b, None);
        let t = rng.bytes(n);
        let _ = smart::parse_ata(&b, Some(&t));
    }
}

#[test]
fn imaging_map_parser_survives_bad_text() {
    let mut rng = rng();
    let mut m = RangeMap::new(1 << 30);
    m.set(4096, 8192, crate::imaging::St::Bad);
    m.set(1 << 20, 1 << 20, crate::imaging::St::Finished);
    let valid = m.to_text(0, '?', 1).into_bytes();
    let live = live(&valid);
    for _ in 0..500 {
        let b = mutate(&mut rng, &valid, &live);
        let _ = RangeMap::parse(&String::from_utf8_lossy(&b), 1 << 30);
    }
    for s in ["", "\n", "0x", "0x0 ?\n0x10 0xffffffffffffffff +", "0x0 0x0 ?\n0xffffffffffffffff 0x10 -"] {
        let _ = RangeMap::parse(s, 1 << 30);
    }
}

/// Images under target/ so they never land on a RAM disk or the source tree.
fn img(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/ptest");
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(format!("fuzz-{name}-{}", std::process::id()))
}

#[test]
fn partition_table_and_lost_scan_survive_corruption() {
    let mut rng = rng();
    let size = 8u64 << 20;
    // A plausible GPT: protective MBR, header and one entry, plus an
    // NTFS boot sector at 1 MiB for the lost-partition scan to find.
    let mut valid = vec![0u8; size as usize];
    valid[510] = 0x55;
    valid[511] = 0xAA;
    valid[446 + 4] = 0xEE;
    valid[446 + 8..446 + 12].copy_from_slice(&1u32.to_le_bytes());
    valid[446 + 12..446 + 16].copy_from_slice(&((size / 512 - 1) as u32).to_le_bytes());
    let h = 512;
    valid[h..h + 8].copy_from_slice(b"EFI PART");
    valid[h + 8..h + 12].copy_from_slice(&0x0001_0000u32.to_le_bytes());
    valid[h + 12..h + 16].copy_from_slice(&92u32.to_le_bytes());
    valid[h + 24..h + 32].copy_from_slice(&1u64.to_le_bytes());
    valid[h + 32..h + 40].copy_from_slice(&(size / 512 - 1).to_le_bytes());
    valid[h + 40..h + 48].copy_from_slice(&34u64.to_le_bytes());
    valid[h + 48..h + 56].copy_from_slice(&(size / 512 - 34).to_le_bytes());
    valid[h + 72..h + 80].copy_from_slice(&2u64.to_le_bytes());
    valid[h + 80..h + 84].copy_from_slice(&128u32.to_le_bytes());
    valid[h + 84..h + 88].copy_from_slice(&128u32.to_le_bytes());
    let e = 1024;
    valid[e..e + 16].copy_from_slice(&[0xA2, 0xA0, 0xD0, 0xEB, 0xE5, 0xB9, 0x33, 0x44, 0x87, 0xC0, 0x68, 0xB6, 0xB7, 0x26, 0x99, 0xC7]);
    valid[e + 16] = 1;
    valid[e + 32..e + 40].copy_from_slice(&2048u64.to_le_bytes());
    valid[e + 40..e + 48].copy_from_slice(&4095u64.to_le_bytes());
    let ntfs = fsprobe::tests::make(fsprobe::Fs::Ntfs, 1 << 20);
    valid[1 << 20..(1 << 20) + 512].copy_from_slice(&ntfs[..512]);
    let live = live(&valid);

    let path = img("gpt");
    for round in 0..60 {
        let b = mutate(&mut rng, &valid, &live);
        std::fs::write(&path, &b).unwrap();
        let Ok(t) = Target::image(&path) else { continue };
        let table = match io::read_table(&t) {
            Ok(table) => table,
            Err(_) => crate::partition::Table::blank(None, 512, size / 512),
        };
        let f = std::fs::File::open(&path).unwrap();
        // The deep scan reads every candidate; keep it to a few rounds.
        let skip = round % 6 != 0;
        let found = lost::search(&f, t.size, &table, skip, &AtomicU64::new(0), &AtomicBool::new(false), |_| {});
        let chosen = lost::default_selection(&found);
        let style = lost::suggested_style(&table, &found, &chosen);
        let _ = lost::propose(&table, &found, &chosen, style, [1, 2, 3, 4]);
        let _ = f.read_at(0, &mut [0u8; 1]);
    }
    let _ = std::fs::remove_file(&path);

    // Backup files are read back from disk too.
    let path = img("backup");
    for _ in 0..200 {
        let n = rng.below(4096);
        let mut b = rng.bytes(n);
        if rng.below(2) == 0 && b.len() >= 8 {
            b[..8].copy_from_slice(io::MAGIC);
        }
        std::fs::write(&path, &b).unwrap();
        let _ = io::read_backup(&path);
    }
    let _ = std::fs::remove_file(&path);
}
