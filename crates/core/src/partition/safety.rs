//! Guards that block writing a partition table:
//!
//! * the disk holds the running OS,
//! * any partition is mounted (including swap) or has a drive letter,
//! * any partition is in use by LVM, LUKS or RAID (Linux holders),
//! * the disk is no longer present or has changed size.
//!
//! Image files are only checked for existence and size.

use super::Target;
use crate::drives;

pub fn blockers(target: &Target) -> Vec<String> {
    let mut out = Vec::new();
    let Some(disk) = &target.disk else {
        match std::fs::metadata(&target.path) {
            Ok(m) if m.len() / 512 * 512 == target.size => {}
            Ok(_) => out.push(crate::t!("the image file changed size since it was opened").into()),
            Err(e) => out.push(crate::tf!("image file not usable: {e}")),
        }
        return out;
    };

    // Use a fresh listing: mounts may have changed since the editor opened.
    let fresh = drives::list()
        .ok()
        .and_then(|l| l.into_iter().find(|d| d.path == disk.path));
    let Some(d) = fresh else {
        out.push(crate::t!("the disk is no longer present").into());
        return out;
    };
    if d.size != target.size {
        out.push(crate::t!("the disk size changed since it was opened").into());
    }
    if d.is_system {
        out.push(crate::tf!("{} holds the running operating system", d.name));
    }
    for p in &d.partitions {
        if let Some(m) = &p.mount {
            out.push(crate::tf!("{} is mounted at {m} — unmount it first", p.name));
        }
    }
    out.extend(in_use(&d));
    out
}

/// Partitions claimed by device-mapper / md (LVM, LUKS, RAID).
#[cfg(target_os = "linux")]
pub(crate) fn in_use(d: &drives::Disk) -> Vec<String> {
    let mut out = Vec::new();
    let mut check = |name: &str, label: &str| {
        let dir = format!("/sys/class/block/{name}/holders");
        if let Ok(rd) = std::fs::read_dir(dir) {
            let holders: Vec<String> = rd
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect();
            if !holders.is_empty() {
                out.push(crate::tf!("{label} is in use by {} (LVM / LUKS / RAID) — close it first",
                    holders.join(", ")
                ));
            }
        }
    };
    check(&d.name, &d.name);
    for p in &d.partitions {
        check(&p.name, &p.name);
    }
    out
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn in_use(_: &drives::Disk) -> Vec<String> {
    Vec::new()
}
