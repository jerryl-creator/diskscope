//! Cloning tests on files and in-memory drives: real filesystems made
//! with mkfs (checked afterwards with e2fsck / fsck.fat), and drives that
//! fail in the ways real ones do.

use super::*;
use crate::partition::{Entry, PartType, Style, Table, guid_bytes};
use std::process::Command;
use std::sync::Mutex;

const BASIC_DATA: &str = "EBD0A0A2-B9E5-4433-87C0-68B6B72699C7";
const LINUX_FS: &str = "0FC63DAF-8483-4772-8E79-3D69D8477DE4";
const RECOVERY: &str = "DE94BBA4-06D1-4D40-A16A-BFD50179D6AC";

fn dir() -> PathBuf {
    let d = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/clonetest").join(format!("{}-{:?}", std::process::id(), std::thread::current().id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}
use std::path::PathBuf;

fn have(tool: &str) -> bool {
    Command::new(tool).arg("-V").output().is_ok()
}

fn entry(number: u32, start: u64, end: u64, ty: &str) -> Entry {
    Entry { number, start, end, ptype: PartType::Gpt(guid_bytes(ty)), name: format!("p{number}"), guid: crate::partition::random_guid(), attrs: 0, bootable: false }
}

/// Writes a GPT with `entries` into `disk` (512-byte sectors).
fn gpt(disk: &mut [u8], entries: Vec<Entry>) -> Table {
    let total = disk.len() as u64 / 512;
    let mut t = Table::blank(Some(Style::Gpt), 512, total);
    t.entries = entries;
    let mut w = read_window(&*disk, disk.len() as u64).unwrap();
    let before = Table::blank(None, 512, total);
    render(&mut w, &before, &t).unwrap();
    for (off, b) in &w.regions {
        disk[*off as usize..*off as usize + b.len()].copy_from_slice(b);
    }
    t
}

/// A drive in memory that can fail like real ones.
struct MemDest {
    data: Mutex<Vec<u8>>,
    /// Writes touching `[a, b)` fail (a bad spot on the new drive).
    fail: Option<(u64, u64)>,
    /// Fake capacity: offsets wrap around at this size.
    wrap: Option<u64>,
    gone: bool,
}

impl MemDest {
    fn new(size: usize, fill: u8) -> MemDest {
        MemDest { data: Mutex::new(vec![fill; size]), fail: None, wrap: None, gone: false }
    }
    fn at(&self, off: u64) -> usize {
        self.wrap.map_or(off, |w| off % w) as usize
    }
    fn bytes(&self) -> Vec<u8> {
        self.data.lock().unwrap().clone()
    }
}

impl Dest for MemDest {
    fn write_at(&self, off: u64, buf: &[u8]) -> io::Result<()> {
        if self.fail.is_some_and(|(a, b)| off < b && off + buf.len() as u64 > a) {
            return Err(io::Error::other("I/O error"));
        }
        let mut d = self.data.lock().unwrap();
        for (i, b) in buf.iter().enumerate() {
            let a = self.at(off + i as u64);
            d[a] = *b;
        }
        Ok(())
    }
    fn read_back(&self, off: u64, buf: &mut [u8]) -> io::Result<()> {
        let d = self.data.lock().unwrap();
        for (i, b) in buf.iter_mut().enumerate() {
            *b = d[self.at(off + i as u64)];
        }
        Ok(())
    }
    fn flush(&self) -> io::Result<()> {
        Ok(())
    }
    fn reload(&self) -> Option<Result<(), String>> {
        None
    }
    fn present(&self) -> bool {
        !self.gone
    }
}

/// A source with unreadable sectors, or one that vanishes.
struct Faulty {
    data: Vec<u8>,
    bad: Vec<u64>,
    /// Once set, every read at or past this offset fails (unplugged mid-copy).
    gone_from: Mutex<Option<u64>>,
}

impl Volume for Faulty {
    fn read_at(&self, off: u64, buf: &mut [u8]) -> io::Result<()> {
        if self.gone_from.lock().unwrap().is_some_and(|g| off + buf.len() as u64 > g) {
            return Err(io::Error::other("no such device"));
        }
        let (first, last) = (off / 512, (off + buf.len() as u64 - 1) / 512);
        if self.bad.iter().any(|s| (first..=last).contains(s)) {
            return Err(io::Error::other("medium error"));
        }
        self.data.as_slice().read_at(off, buf)
    }
}

fn side(path: &str, size: u64) -> Side {
    Side { path: path.into(), label: path.into(), size, sector: 512, disk: None }
}

/// 8 MiB disk, one 6 MiB partition of patterned bytes (no filesystem, so
/// it is copied whole).
fn raw_disk() -> (Vec<u8>, Table) {
    let mut d: Vec<u8> = (0..8u64 << 20).map(|i| (i % 251) as u8 ^ (i >> 9) as u8).collect();
    let t = gpt(&mut d, vec![entry(1, 2048, 2048 + 12288 - 1, BASIC_DATA)]);
    (d, t)
}

fn job_for(src: &(impl Volume + ?Sized), source: Side, dest: Side, grow: bool) -> Job {
    let p = plan_from(src, &source, &dest, grow, Health::default());
    assert!(p.ok(), "{:?}", p.problems);
    Job::new(p)
}

#[test]
fn unreadable_sectors_become_zeros_and_are_reported() {
    let (data, _) = raw_disk();
    let bad = vec![4000u64, 4001, 9000];
    let src = Faulty { data: data.clone(), bad: bad.clone(), gone_from: Mutex::new(None) };
    let job = job_for(&src, side("/nonexistent/src.img", data.len() as u64), side("dst", 12 << 20), false);
    let dst = MemDest::new(12 << 20, 0xAB);
    let out = run(&src, &dst, &job);
    let Outcome::Done { bad: areas, .. } = out else { panic!("{out:?}") };
    assert_eq!(areas, vec![BadArea { start: 4000 * 512, len: 1024, place: "partition #1".into() }, BadArea { start: 9000 * 512, len: 512, place: "partition #1".into() }]);
    let got = dst.bytes();
    let part = 2048 * 512..(2048 + 12288) * 512;
    for i in part {
        let s = i as u64 / 512;
        let want = if bad.contains(&s) { 0 } else { data[i] };
        assert_eq!(got[i], want, "byte {i} (sector {s})");
    }
    assert_eq!(job.unreadable.load(Relaxed), 3 * 512);
    assert!((job.copy_fraction() - 1.0).abs() < 1e-9, "progress reaches the end: {}", job.copy_fraction());
    // The new table is for the bigger drive: backup GPT at its end.
    let w = read_window(&got[..], got.len() as u64).unwrap();
    let t = parse(&w, 512);
    assert!(t.read_only.is_none(), "{:?}", t.read_only);
    assert_eq!(t.total_sectors, (12u64 << 20) / 512);
    assert!(same(&t, &job.plan.dest_table));
}

#[test]
fn a_failing_new_drive_stops_the_copy_and_leaves_no_table() {
    let (data, _) = raw_disk();
    let job = job_for(&data, side("src", data.len() as u64), side("dst", 8 << 20), false);
    let mut dst = MemDest::new(8 << 20, 0xAB);
    dst.fail = Some((5 << 20, 6 << 20));
    let out = run(&data, &dst, &job);
    let Outcome::Failed { error, state } = &out else { panic!("{out:?}") };
    assert!(error.contains("failed at") && error.contains("faulty"), "{error}");
    assert!(state.contains("no partition table"), "{state}");
    assert!(dst.bytes()[..MIB as usize].iter().all(|&b| b == 0), "the old table is gone, no new one written");

    dst.gone = true;
    let job = job_for(&data, side("src", data.len() as u64), side("dst", 8 << 20), false);
    let Outcome::Failed { error, .. } = run(&data, &dst, &job) else { panic!() };
    assert!(error.contains("disconnected"), "{error}");
}

#[test]
fn a_fake_capacity_drive_is_caught_by_the_check() {
    let (data, _) = raw_disk();
    // Claims 16 MiB but stores only 4: later writes land on earlier ones.
    let job = job_for(&data, side("src", data.len() as u64), side("dst", 16 << 20), false);
    let mut dst = MemDest::new(16 << 20, 0);
    dst.wrap = Some(4 << 20);
    let out = run(&data, &dst, &job);
    let Outcome::Failed { error, .. } = out else { panic!("{out:?}") };
    assert!(error.contains("read back differently") && error.contains("fake-capacity"), "{error}");
}

#[test]
fn an_unplugged_source_ends_the_copy() {
    let (data, _) = raw_disk();
    let src = Faulty { data: data.clone(), bad: vec![], gone_from: Mutex::new(None) };
    let job = job_for(&src, side("/nonexistent/unplugged", data.len() as u64), side("dst", 8 << 20), false);
    *src.gone_from.lock().unwrap() = Some(3 << 20); // unplugged after the plan
    let dst = MemDest::new(8 << 20, 0xAB);
    let Outcome::Failed { error, .. } = run(&src, &dst, &job) else { panic!() };
    assert!(error.contains("disconnected"), "{error}");
}

#[test]
fn stopping_leaves_no_table() {
    let (data, _) = raw_disk();
    let job = job_for(&data, side("src", data.len() as u64), side("dst", 8 << 20), false);
    job.stop();
    let dst = MemDest::new(8 << 20, 0xAB);
    let out = run(&data, &dst, &job);
    assert!(matches!(out, Outcome::Stopped { .. }), "{out:?}");
    assert!(dst.bytes()[..MIB as usize].iter().all(|&b| b == 0));
}

#[test]
fn plan_checks_size_sectors_and_growing() {
    let (data, _) = raw_disk(); // partition ends at 7 MiB
    let size = data.len() as u64;
    let p = plan_from(&data, &side("a", size), &side("a", size), true, Health::default());
    assert!(p.problems.iter().any(|x| x.starts_with("same drive")));

    let p = plan_from(&data, &side("src", size), &side("dst", 6 << 20), true, Health::default());
    assert!(p.problems.iter().any(|x| x.contains("too small")), "{:?}", p.problems);

    // Smaller than the source but the partitions fit: fine.
    let p = plan_from(&data, &side("src", size), &side("dst", (7 << 20) + 64 * 512), false, Health::default());
    assert!(p.ok(), "{:?}", p.problems);

    let mut d4k = side("dst", 16 << 20);
    d4k.sector = 4096;
    let p = plan_from(&data, &side("src", size), &d4k, true, Health::default());
    assert!(p.problems.iter().any(|x| x.contains("sector sizes")), "{:?}", p.problems);

    let p = plan_from(&data, &side("src", size), &side("dst", 8 << 20), true, Health { source: None, dest: Some(Status::Failing) });
    assert!(p.problems.iter().any(|x| x.contains("failing")));

    // A recovery partition last: the extra space stays unallocated.
    let mut d: Vec<u8> = vec![0; 8 << 20];
    gpt(&mut d, vec![entry(1, 2048, 8191, BASIC_DATA), entry(2, 8192, 10239, RECOVERY)]);
    let p = plan_from(&d, &side("src", 8 << 20), &side("dst", 64 << 20), true, Health::default());
    assert!(p.ok(), "{:?}", p.problems);
    assert!(p.grow.is_none());
    assert!(p.after.iter().any(|a| a.contains("recovery") && a.contains("unallocated")), "{:?}", p.after);
}

#[test]
fn used_ranges_and_head() {
    let (data, t) = raw_disk();
    let p = plan_from(&data, &side("src", data.len() as u64), &side("dst", 8 << 20), false, Health::default());
    assert_eq!(p.head, 2048 * 512, "boot area up to the first partition");
    assert_eq!(p.parts.len(), t.entries.len());
    assert!(p.parts[0].how.starts_with("whole"), "{}", p.parts[0].how);
    assert_eq!(p.copy_bytes, p.head + 12288 * 512);
    assert!(p.areas.iter().all(|a| a.0 >= p.head));
}

/// A real GPT disk with FAT32 and ext4 (made with mkfs), cloned onto a
/// larger drive full of old data, then checked by the filesystems' own
/// tools. Skipped when mkfs.fat / mkfs.ext4 / e2fsck are missing.
#[test]
fn clones_fat32_and_ext4_and_grows_the_last_partition() {
    if !(have("mkfs.ext4") && have("mkfs.fat") && have("e2fsck") && have("fsck.fat") && have("debugfs")) {
        eprintln!("skipped: needs mkfs.ext4, mkfs.fat, e2fsck, fsck.fat, debugfs");
        return;
    }
    let d = dir();
    let files = d.join("files");
    std::fs::create_dir_all(files.join("docs")).unwrap();
    let big: Vec<u8> = (0..3_000_000u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect();
    std::fs::write(files.join("docs/big.bin"), &big).unwrap();
    std::fs::write(files.join("hello.txt"), b"hello from the old drive\n").unwrap();

    let (fat_mb, ext_mb, disk_mb) = (40u64, 40u64, 84u64);
    let fat = d.join("fat.img");
    let ext = d.join("ext.img");
    std::fs::write(&fat, vec![0u8; (fat_mb << 20) as usize]).unwrap();
    assert!(Command::new("mkfs.fat").args(["-F", "32", "-n", "EFI"]).arg(&fat).output().unwrap().status.success());
    std::fs::write(&ext, vec![0u8; (ext_mb << 20) as usize]).unwrap();
    let mk = Command::new("mkfs.ext4").args(["-q", "-F", "-b", "1024", "-d"]).arg(&files).arg(&ext).output().unwrap();
    assert!(mk.status.success(), "{}", String::from_utf8_lossy(&mk.stderr));

    let mut disk = vec![0u8; (disk_mb << 20) as usize];
    let s1 = 2048u64;
    let e1 = s1 + (fat_mb << 20) / 512 - 1;
    let s2 = e1 + 1;
    let e2 = s2 + (ext_mb << 20) / 512 - 1;
    gpt(&mut disk, vec![entry(1, s1, e1, BASIC_DATA), entry(2, s2, e2, LINUX_FS)]);
    disk[(s1 * 512) as usize..((e1 + 1) * 512) as usize].copy_from_slice(&std::fs::read(&fat).unwrap());
    disk[(s2 * 512) as usize..((e2 + 1) * 512) as usize].copy_from_slice(&std::fs::read(&ext).unwrap());

    let dest_size = 160u64 << 20;
    let p = plan_from(&disk, &side("src", disk.len() as u64), &side("dst", dest_size), true, Health::default());
    assert!(p.ok(), "{:?}", p.problems);
    assert!(p.parts.iter().all(|x| x.how == "used space only"), "{:?}", p.parts);
    assert!(p.copy_bytes < (disk_mb << 20) / 2, "only used space: {}", human(p.copy_bytes));
    let (n, _, new) = p.grow.expect("ext4 last: grown");
    assert_eq!(n, 2);
    assert!(new > ext_mb << 20);
    assert!(p.after.iter().any(|a| a.contains("resize2fs")));

    let job = Job::new(p);
    let dst = MemDest::new(dest_size as usize, 0xAB); // old data everywhere
    let out = run(&disk, &dst, &job);
    assert!(out.done(), "{out:?}");
    let got = dst.bytes();

    let w = read_window(&got[..], dest_size).unwrap();
    let t = parse(&w, 512);
    assert!(t.read_only.is_none(), "{:?}", t.read_only);
    assert!(same(&t, &job.plan.dest_table));
    let p2 = t.entry(2).unwrap();
    assert_eq!(p2.start, s2);

    let part = |a: u64, b: u64, name: &str| {
        let f = d.join(name);
        std::fs::write(&f, &got[(a * 512) as usize..((b + 1) * 512) as usize]).unwrap();
        f
    };
    let fat_out = part(s1, e1, "fat-out.img");
    let ext_out = part(s2, e2, "ext-out.img");
    let ck = Command::new("fsck.fat").arg("-n").arg(&fat_out).output().unwrap();
    assert!(ck.status.success(), "fsck.fat: {}", String::from_utf8_lossy(&ck.stdout));
    let ck = Command::new("e2fsck").args(["-f", "-n"]).arg(&ext_out).output().unwrap();
    assert!(ck.status.success(), "e2fsck: {}{}", String::from_utf8_lossy(&ck.stdout), String::from_utf8_lossy(&ck.stderr));
    let cat = |path: &str| Command::new("debugfs").args(["-R", &format!("cat {path}")]).arg(&ext_out).output().unwrap().stdout;
    assert_eq!(cat("/hello.txt"), b"hello from the old drive\n");
    assert_eq!(cat("/docs/big.bin"), big);
    // Free space inside ext4 really was skipped (old data still there).
    assert!(got[(s2 * 512) as usize..((e2 + 1) * 512) as usize].windows(4096).step_by(4096).any(|w| w.iter().all(|&b| b == 0xAB)));
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn ext_used_covers_what_e2fs_counts_as_used() {
    if !have("mkfs.ext4") {
        return;
    }
    let d = dir();
    let ext = d.join("e.img");
    std::fs::write(&ext, vec![0u8; 64 << 20]).unwrap();
    assert!(Command::new("mkfs.ext4").args(["-q", "-F"]).arg(&ext).output().unwrap().status.success());
    let img = std::fs::read(&ext).unwrap();
    let r = ext_used(img.as_slice(), img.len() as u64).unwrap();
    let sb = &img[1024..2048];
    let block = 1024u64 << u32::from_le_bytes(sb[0x18..0x1C].try_into().unwrap());
    let blocks = u32::from_le_bytes(sb[4..8].try_into().unwrap()) as u64;
    let free = u32::from_le_bytes(sb[0x0C..0x10].try_into().unwrap()) as u64;
    let sum: u64 = r.iter().map(|x| x.1).sum();
    assert!(sum >= (blocks - free) * block, "covers every used block");
    assert!(sum < blocks * block, "but not the free space");
    assert!(ext_used(&vec![0u8; 4096][..], 4096).is_err());
    std::fs::remove_dir_all(&d).unwrap();
}

/// The real path the app takes: plan from files, `start`, poll until done.
#[test]
fn start_clones_an_image_file_onto_another() {
    let d = dir();
    let (data, _) = raw_disk();
    let (src, dst) = (d.join("src.img"), d.join("dst.img"));
    std::fs::write(&src, &data).unwrap();
    std::fs::write(&dst, vec![0xABu8; 12 << 20]).unwrap();
    let p = plan(&Side::image(&src).unwrap(), &Side::image(&dst).unwrap(), true, Health::default());
    assert!(p.ok(), "{:?}", p.problems);
    let job = start(p);
    let t = Instant::now();
    while !job.is_finished() {
        assert!(t.elapsed().as_secs() < 30, "timed out in {}", job.phase());
        std::thread::sleep(Duration::from_millis(10));
    }
    let out = job.outcome().unwrap();
    assert!(matches!(out, Outcome::Done { ref bad, reload: None } if bad.is_empty()), "{out:?}");
    let got = std::fs::read(&dst).unwrap();
    assert_eq!(got[2048 * 512..(2048 + 12288) * 512], data[2048 * 512..(2048 + 12288) * 512]);
    std::fs::remove_dir_all(&d).unwrap();
}
