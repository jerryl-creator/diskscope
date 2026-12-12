//! Debug builds only: a simulated failing drive, to try the surface scan
//! and bad-sector repair without a real one (and to take screenshots).
//!
//! * `DISKSCOPE_FAKE_DISK=FILE` adds FILE to the drive list as "Test drive".
//! * `DISKSCOPE_FAKE_BAD=LBA,LBA,…` makes those 512-byte sectors of it fail
//!   to read until they are written, like a drive's pending sectors.
//! * `DISKSCOPE_FAKE_SLOW=MIB,MIB,…` makes reads of those 1 MiB blocks slow.

use crate::drives::{Bus, Disk};
use std::collections::BTreeSet;
use std::io;
use std::sync::{Mutex, OnceLock};

fn fake_path() -> Option<String> {
    std::env::var("DISKSCOPE_FAKE_DISK").ok().filter(|p| !p.is_empty())
}

fn list(var: &str) -> BTreeSet<u64> {
    std::env::var(var).unwrap_or_default().split(',').filter_map(|s| s.trim().parse().ok()).collect()
}

fn bad() -> &'static Mutex<BTreeSet<u64>> {
    static B: OnceLock<Mutex<BTreeSet<u64>>> = OnceLock::new();
    B.get_or_init(|| Mutex::new(list("DISKSCOPE_FAKE_BAD")))
}

/// The simulated drive, when set.
pub fn disk() -> Option<Disk> {
    let p = fake_path()?;
    let size = std::fs::metadata(&p).ok()?.len() / 512 * 512;
    Some(Disk {
        name: "test0".into(),
        path: p,
        model: "Test drive".into(),
        serial: None,
        bus: Bus::Other,
        size,
        logical_sector: 512,
        physical_sector: 4096,
        rotational: Some(true),
        removable: false,
        is_system: false,
        partitions: Vec::new(),
    })
}

/// Fails a read of the simulated drive that touches an unreadable sector.
pub fn read(path: &str, off: u64, len: usize) -> io::Result<()> {
    if fake_path().as_deref() != Some(path) {
        return Ok(());
    }
    if len >= 1 << 16 && list("DISKSCOPE_FAKE_SLOW").contains(&(off >> 20)) {
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    let b = bad().lock().unwrap();
    if b.range(off / 512..(off + len as u64).div_ceil(512)).next().is_some() {
        std::thread::sleep(std::time::Duration::from_millis(20));
        return Err(io::Error::other("medium error (simulated)"));
    }
    Ok(())
}

/// A write to the simulated drive "remaps" the sectors it covers.
pub fn wrote(path: &str, off: u64, len: usize) {
    if fake_path().as_deref() == Some(path) {
        let mut b = bad().lock().unwrap();
        let gone: Vec<u64> = b.range(off / 512..(off + len as u64).div_ceil(512)).copied().collect();
        for l in gone {
            b.remove(&l);
        }
    }
}
