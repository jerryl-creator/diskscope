//! Builds small NTFS volumes byte by byte (boot sector, MFT records with
//! update-sequence fixups, resident and non-resident attributes, data
//! runs) and checks the MFT reader against the expected tree.

use super::*;

pub(crate) const SECTOR: usize = 512;
pub(crate) const CLUSTER: usize = 4096;
pub(crate) const RECORD: usize = 1024;

/// FILETIME for a Unix time.
pub(crate) fn ft(unix: u64) -> u64 {
    (unix + 11_644_473_600) * 10_000_000
}

pub(crate) fn put16(b: &mut [u8], o: usize, v: u16) {
    b[o..o + 2].copy_from_slice(&v.to_le_bytes());
}
pub(crate) fn put32(b: &mut [u8], o: usize, v: u32) {
    b[o..o + 4].copy_from_slice(&v.to_le_bytes());
}
pub(crate) fn put64(b: &mut [u8], o: usize, v: u64) {
    b[o..o + 8].copy_from_slice(&v.to_le_bytes());
}

pub(crate) fn resident(ty: u32, value: &[u8]) -> Vec<u8> {
    let len = (0x18 + value.len()).div_ceil(8) * 8;
    let mut a = vec![0u8; len];
    put32(&mut a, 0, ty);
    put32(&mut a, 4, len as u32);
    put32(&mut a, 0x10, value.len() as u32);
    put16(&mut a, 0x14, 0x18);
    a[0x18..0x18 + value.len()].copy_from_slice(value);
    a
}

/// Non-resident unnamed $DATA. `runs` are absolute (lcn, clusters).
pub(crate) fn nonresident_data(start_vcn: u64, real: u64, runs: &[(u64, u64)]) -> Vec<u8> {
    let mut enc = Vec::new();
    let mut prev: i64 = 0;
    for &(lcn, len) in runs {
        let delta = lcn as i64 - prev;
        prev = lcn as i64;
        let lb = len.to_le_bytes();
        let nl = (8 - len.leading_zeros() as usize / 8).max(1);
        let db = delta.to_le_bytes();
        // Smallest signed width that holds delta.
        let mut no = 8;
        while no > 1 {
            let shift = 8 * (no - 1) - 1;
            let fits = (delta >> shift) == 0 || (delta >> shift) == -1;
            if !fits {
                break;
            }
            no -= 1;
        }
        enc.push(((no as u8) << 4) | nl as u8);
        enc.extend_from_slice(&lb[..nl]);
        enc.extend_from_slice(&db[..no]);
    }
    enc.push(0);
    let len = (0x40 + enc.len()).div_ceil(8) * 8;
    let mut a = vec![0u8; len];
    put32(&mut a, 0, 0x80);
    put32(&mut a, 4, len as u32);
    a[8] = 1;
    put64(&mut a, 0x10, start_vcn);
    put16(&mut a, 0x20, 0x40);
    let alloc = runs.iter().map(|r| r.1).sum::<u64>() * CLUSTER as u64;
    put64(&mut a, 0x28, alloc);
    put64(&mut a, 0x30, real);
    put64(&mut a, 0x38, real);
    a[0x40..0x40 + enc.len()].copy_from_slice(&enc);
    a
}

pub(crate) fn file_name(parent: u64, name: &str, namespace: u8) -> Vec<u8> {
    let units: Vec<u16> = name.encode_utf16().collect();
    let mut v = vec![0u8; 0x42 + 2 * units.len()];
    put64(&mut v, 0, parent | (1 << 48)); // sequence number in the top bits
    v[0x40] = units.len() as u8;
    v[0x41] = namespace;
    for (i, u) in units.iter().enumerate() {
        put16(&mut v, 0x42 + 2 * i, *u);
    }
    resident(0x30, &v)
}

pub(crate) fn std_info(modified: u64) -> Vec<u8> {
    let mut v = vec![0u8; 48];
    put64(&mut v, 0x08, ft(modified));
    resident(0x10, &v)
}

/// A complete FILE record with fixups applied for writing to disk.
pub(crate) fn record(flags: u16, base: u64, attrs: &[Vec<u8>]) -> Vec<u8> {
    let mut r = vec![0u8; RECORD];
    r[0..4].copy_from_slice(b"FILE");
    let usa_count = 1 + RECORD / SECTOR;
    put16(&mut r, 4, 0x30);
    put16(&mut r, 6, usa_count as u16);
    put16(&mut r, 0x14, 0x38);
    put16(&mut r, 0x16, flags);
    put64(&mut r, 0x20, base);
    let mut off = 0x38;
    for a in attrs {
        r[off..off + a.len()].copy_from_slice(a);
        off += a.len();
    }
    put32(&mut r, off, 0xFFFF_FFFF);
    put32(&mut r, 0x18, (off + 8) as u32);
    put32(&mut r, 0x1C, RECORD as u32);
    // Update sequence: save the last 2 bytes of each sector, stamp the USN.
    let usn = [0x34u8, 0x12];
    r[0x30..0x32].copy_from_slice(&usn);
    for i in 1..usa_count {
        let end = i * SECTOR - 2;
        r[0x30 + 2 * i] = r[end];
        r[0x30 + 2 * i + 1] = r[end + 1];
        r[end..end + 2].copy_from_slice(&usn);
    }
    r
}

pub(crate) const DIR: u16 = 3;
pub(crate) const FILE: u16 = 1;

/// A volume whose MFT is split into two fragments.
pub(crate) fn build_volume() -> Vec<u8> {
    let records = 32usize;
    let mft_clusters = records * RECORD / CLUSTER; // 8
    // Fragment 1: 3 clusters at LCN 4; fragment 2: 5 clusters at LCN 20.
    let runs = [(4u64, 3u64), (20u64, (mft_clusters - 3) as u64)];
    let mut recs: Vec<Vec<u8>> = vec![vec![0u8; RECORD]; records];

    recs[0] = record(FILE, 0, &[file_name(5, "$MFT", 3), nonresident_data(0, (records * RECORD) as u64, &runs)]);
    recs[5] = record(DIR, 0, &[std_info(1_600_000_000), file_name(5, ".", 3)]);
    // Folders: Games (16), Games/Big Game (17), Photos (18)
    recs[16] = record(DIR, 0, &[std_info(1_600_000_100), file_name(5, "Games", 1)]);
    recs[17] = record(DIR, 0, &[std_info(1_600_000_200), file_name(5, "BIGGAM~1", 2), file_name(16, "Big Game", 1)]);
    recs[18] = record(DIR, 0, &[file_name(5, "Photos", 3)]);
    // Files
    recs[19] = record(FILE, 0, &[std_info(1_700_000_000), file_name(17, "data.pak", 1), nonresident_data(0, 50_000_000, &[(100, 12_208)])]);
    recs[20] = record(FILE, 0, &[std_info(1_650_000_000), file_name(18, "beach.jpg", 3), nonresident_data(0, 3_000_000, &[(200, 733)])]);
    recs[21] = record(FILE, 0, &[file_name(5, "notes.txt", 3), resident(0x80, b"hello")]);
    // File whose $DATA lives in an extension record (record 23 -> base 22).
    recs[22] = record(FILE, 0, &[std_info(1_690_000_000), file_name(17, "video.mkv", 1)]);
    recs[23] = record(FILE, 22, &[nonresident_data(0, 700_000_000, &[(5000, 170_899)])]);
    // Hard link: same file in two folders, counted once.
    recs[24] = record(FILE, 0, &[file_name(18, "linked.png", 1), file_name(16, "linked-copy.png", 1), nonresident_data(0, 1_000_000, &[(300, 245)])]);
    // Deleted file (not in use) must not appear.
    recs[25] = record(0, 0, &[file_name(5, "deleted.bin", 3), nonresident_data(0, 9_999_999, &[(400, 2442)])]);
    // Named stream (ADS) must not change the size.
    let mut ads = resident(0x80, b"zone");
    ads[9] = 4; // name length
    recs[26] = record(FILE, 0, &[file_name(18, "ads.jpg", 3), nonresident_data(0, 2_000_000, &[(600, 489)]), ads]);
    // Corrupted record: torn write (fixup mismatch) must be skipped.
    let mut torn = record(FILE, 0, &[file_name(5, "torn.bin", 3), resident(0x80, b"x")]);
    torn[SECTOR - 2] ^= 0xFF;
    recs[27] = torn;
    // Long name that straddles the first sector boundary (bytes 510-511),
    // so it is only correct if the fixup is undone.
    recs[28] = record(FILE, 0, &[resident(0x40, &[7u8; 300]), file_name(5, CROSSING, 1), resident(0x80, b"iso")]);

    let size = 32 * CLUSTER;
    let mut vol = vec![0u8; size];
    // Boot sector.
    vol[3..11].copy_from_slice(b"NTFS    ");
    put16(&mut vol, 0x0B, SECTOR as u16);
    vol[0x0D] = (CLUSTER / SECTOR) as u8;
    put64(&mut vol, 0x30, 4);
    vol[0x40] = (-10i8) as u8; // 2^10 = 1024-byte records
    // MFT records across both fragments.
    let mut i = 0;
    for (lcn, len) in runs {
        for c in 0..len as usize {
            for k in 0..CLUSTER / RECORD {
                let at = (lcn as usize + c) * CLUSTER + k * RECORD;
                vol[at..at + RECORD].copy_from_slice(&recs[i]);
                i += 1;
            }
        }
    }
    vol
}

const CROSSING: &str = "a-very-long-file-name-that-crosses-the-sector-boundary.iso";

fn find<'a>(n: &'a Node, path: &[&str]) -> Option<&'a Node> {
    path.iter().try_fold(n, |n, p| n.children.iter().find(|c| c.name == *p))
}

#[test]
fn reads_the_tree_from_the_mft() {
    let vol = build_volume();
    let progress = Progress::default();
    let root = scan_volume(vol.as_slice(), "D:\\".into(), &progress).unwrap();

    assert_eq!(root.name, "D:\\");
    let names: Vec<&str> = root.children.iter().map(|c| c.name.as_str()).collect();
    assert!(names.contains(&"Games") && names.contains(&"Photos") && names.contains(&"notes.txt"), "{names:?}");
    assert!(!names.contains(&"deleted.bin"), "deleted record listed");
    assert!(!names.contains(&"torn.bin"), "torn record listed");
    assert!(!names.contains(&"."), "root listed as its own child");

    // Long name wins over the DOS 8.3 name, in the right parent.
    let big = find(&root, &["Games", "Big Game"]).expect("Big Game");
    assert!(big.is_dir);
    assert_eq!(find(&big.clone(), &["data.pak"]).unwrap().size, 50_000_000);
    // Size from the extension record.
    assert_eq!(find(&root, &["Games", "Big Game", "video.mkv"]).unwrap().size, 700_000_000);
    assert_eq!(find(&root, &["Games", "Big Game", "data.pak"]).unwrap().modified, 1_700_000_000);
    // Hard link counted once, under its first name.
    assert!(find(&root, &["Photos", "linked.png"]).is_some());
    assert!(find(&root, &["Games", "linked-copy.png"]).is_none());
    // Named stream ignored; resident data counted.
    assert_eq!(find(&root, &["Photos", "ads.jpg"]).unwrap().size, 2_000_000);
    assert_eq!(find(&root, &["notes.txt"]).unwrap().size, 5);
    assert!(find(&root, &[CROSSING]).is_some(), "name across the sector boundary was garbled");

    // Totals roll up and folders are sorted largest first.
    assert_eq!(big.size, 750_000_000);
    let mft = find(&root, &["$MFT"]).unwrap().size;
    assert_eq!(root.size, 750_000_000 + 3_000_000 + 5 + 3 + 1_000_000 + 2_000_000 + mft);
    assert_eq!(root.children[0].name, "Games");
    assert_eq!(root.files, 8);
    assert_eq!(root.category_sizes().iter().sum::<u64>(), root.size);
    assert_eq!(big.modified, 1_700_000_000);

    // Subtree lookup is case-insensitive.
    let sub = subtree(root, &["games".into(), "BIG GAME".into()], "D:\\Games\\Big Game".into()).unwrap();
    assert_eq!(sub.name, "D:\\Games\\Big Game");
    assert_eq!(sub.size, 750_000_000);
}

#[test]
fn rejects_non_ntfs_and_damage() {
    let progress = Progress::default();
    assert!(scan_volume(vec![0u8; 64 * 1024].as_slice(), "X".into(), &progress).is_err());

    // Damaged $MFT record → error (caller falls back to the normal scan).
    let mut vol = build_volume();
    vol[4 * CLUSTER + SECTOR - 2] ^= 0xFF;
    assert!(scan_volume(vol.as_slice(), "X".into(), &progress).is_err());

    // Truncated volume → error, not a panic.
    let vol = build_volume();
    assert!(scan_volume(&vol[..6 * CLUSTER], "X".into(), &progress).is_err());
}

#[test]
fn data_runs_decode_negative_offsets() {
    // Runs: 16 clusters at LCN 0x5000, then 8 clusters 0x1000 *before* it.
    let a = nonresident_data(0, 0, &[(0x5000, 16), (0x4000, 8)]);
    assert_eq!(data_runs(&a).unwrap(), vec![(0x5000, 16), (0x4000, 8)]);
}

/// Real-volume check, run by `packaging/test-ntfs-real.sh` (needs mkntfs
/// from ntfs-3g): compares the MFT reader with a manifest of every file
/// (`relative/path<TAB>size`) taken from the mounted image.
#[test]
#[ignore]
fn real_ntfs_image() {
    let image = std::env::var("DISKSCOPE_NTFS_IMAGE").expect("DISKSCOPE_NTFS_IMAGE");
    let manifest = std::fs::read_to_string(std::env::var("DISKSCOPE_NTFS_MANIFEST").expect("DISKSCOPE_NTFS_MANIFEST")).unwrap();
    let vol = std::fs::File::open(image).unwrap();
    let root = scan_volume(&vol, String::new(), &Progress::default()).unwrap();

    fn walk(n: &Node, prefix: &str, out: &mut std::collections::BTreeMap<String, u64>) {
        for c in &n.children {
            let p = if prefix.is_empty() { c.name.clone() } else { format!("{prefix}/{}", c.name) };
            if c.is_dir {
                walk(c, &p, out);
            } else if !(prefix.is_empty() && c.name.starts_with('$')) {
                out.insert(p, c.size);
            }
        }
    }
    let mut got = std::collections::BTreeMap::new();
    walk(&root, "", &mut got);
    got.retain(|k, _| !k.starts_with("System Volume Information") && !k.starts_with("$Extend"));

    let want: std::collections::BTreeMap<String, u64> = manifest
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(p, s)| (p.to_string(), s.parse().unwrap()))
        .filter(|(p, _)| !p.starts_with("System Volume Information"))
        .collect();
    // Hard links are counted once by design: every manifest file must be
    // present except extra names of the same file.
    let missing: Vec<_> = want.keys().filter(|k| !got.contains_key(*k) && !k.contains("hardlink")).collect();
    let extra: Vec<_> = got.keys().filter(|k| !want.contains_key(*k)).collect();
    let wrong: Vec<_> = got.iter().filter(|(k, v)| want.get(*k).is_some_and(|w| w != *v)).collect();
    println!("{} files in manifest, {} from MFT", want.len(), got.len());
    assert!(missing.is_empty(), "missing: {missing:?}");
    assert!(extra.is_empty(), "extra: {extra:?}");
    assert!(wrong.is_empty(), "wrong sizes: {wrong:?}");
}

/// An MFT of `records` empty records in three uneven fragments, each
/// record holding its own number in the base-record field; it spans many
/// read chunks, so the reads in flight must still arrive in order.
fn big_mft(records: usize) -> Vec<u8> {
    let clusters = records * RECORD / CLUSTER;
    let (a, b) = (clusters * 3 / 10 + 1, clusters * 4 / 10);
    let runs = [(10u64, a as u64), (20 + a as u64, b as u64), (40 + (a + b) as u64, (clusters - a - b) as u64)];
    let mut vol = vec![0u8; (60 + clusters) * CLUSTER];
    vol[3..11].copy_from_slice(b"NTFS    ");
    put16(&mut vol, 0x0B, SECTOR as u16);
    vol[0x0D] = (CLUSTER / SECTOR) as u8;
    put64(&mut vol, 0x30, 10);
    vol[0x40] = (-10i8) as u8;
    let mut i = 0;
    for (lcn, len) in runs {
        for k in 0..len as usize * CLUSTER / RECORD {
            let rec = if i == 0 {
                record(FILE, 0, &[file_name(5, "$MFT", 3), nonresident_data(0, (records * RECORD) as u64, &runs)])
            } else {
                record(0, i as u64, &[])
            };
            let at = lcn as usize * CLUSTER + k * RECORD;
            vol[at..at + RECORD].copy_from_slice(&rec);
            i += 1;
        }
    }
    vol
}

#[test]
fn walks_a_large_fragmented_mft_in_order() {
    let records = 20_000; // ~20 MiB: several reads in flight
    let vol = big_mft(records);
    let mut seen = 0u64;
    let (_, total) = walk_mft(vol.as_slice(), |_| true, |recno, rec| {
        assert_eq!(recno, seen, "records in order");
        if recno > 0 {
            assert_eq!(u64_at(rec, 0x20), Some(recno), "record {recno} is its own");
        }
        seen += 1;
    })
    .unwrap();
    assert_eq!((total, seen), (records as u64, records as u64));
}

#[test]
fn a_failed_read_late_in_the_mft_is_reported() {
    struct Bad<'a>(&'a [u8], u64);
    impl Volume for Bad<'_> {
        fn read_at(&self, off: u64, buf: &mut [u8]) -> io::Result<()> {
            if off <= self.1 && self.1 < off + buf.len() as u64 {
                return Err(io::Error::other("bad sector"));
            }
            self.0.read_at(off, buf)
        }
    }
    let vol = big_mft(20_000);
    let bad = (vol.len() - 70 * CLUSTER) as u64; // inside the last fragment
    let mut seen = 0u64;
    let err = walk_mft(&Bad(&vol, bad), |_| true, |_, _| seen += 1).unwrap_err();
    assert_eq!(err.to_string(), "bad sector");
    assert!(seen > 0 && seen < 20_000, "records before the bad read were handed over: {seen}");
}
