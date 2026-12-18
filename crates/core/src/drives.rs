//! Physical disks, their partitions, sector sizes and free space.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bus {
    Nvme,
    Sata,
    Usb,
    Scsi,
    Virtual,
    Other,
}

impl Bus {
    pub fn label(self) -> &'static str {
        match self {
            Bus::Nvme => "NVMe",
            Bus::Sata => "SATA",
            Bus::Usb => "USB",
            Bus::Scsi => "SCSI",
            Bus::Virtual => crate::t!("Virtual"),
            Bus::Other => crate::t!("Other"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Partition {
    pub name: String,
    /// `/dev/nvme0n1p2` or `\\.\PhysicalDrive0 #2`.
    pub path: String,
    pub start: u64,
    pub size: u64,
    pub fs: Option<String>,
    pub mount: Option<String>,
    /// Filesystem total/free, when mounted.
    pub fs_total: Option<u64>,
    pub fs_free: Option<u64>,
}

impl Partition {
    pub fn used_fraction(&self) -> Option<f64> {
        match (self.fs_total, self.fs_free) {
            (Some(t), Some(f)) if t > 0 => Some(1.0 - f as f64 / t as f64),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Disk {
    /// `nvme0n1` or `PhysicalDrive0`.
    pub name: String,
    /// Device path used to open the raw disk.
    pub path: String,
    pub model: String,
    pub serial: Option<String>,
    pub bus: Bus,
    pub size: u64,
    pub logical_sector: u32,
    pub physical_sector: u32,
    /// `Some(true)` for spinning disks.
    pub rotational: Option<bool>,
    pub removable: bool,
    /// Holds the running OS (`/`, `/boot`, or `%SystemDrive%`).
    pub is_system: bool,
    pub partitions: Vec<Partition>,
}

impl Disk {
    pub fn kind(&self) -> &'static str {
        match (self.bus, self.rotational) {
            (Bus::Nvme, _) => crate::t!("NVMe SSD"),
            (_, Some(true)) => "HDD",
            (_, Some(false)) => "SSD",
            _ => crate::t!("Disk"),
        }
    }

    pub fn has_mounted(&self) -> bool {
        self.partitions.iter().any(|p| p.mount.is_some())
    }
}

/// Lists physical disks (skips loop, ram, zram and optical devices).
pub fn list() -> std::io::Result<Vec<Disk>> {
    #[cfg(debug_assertions)]
    if crate::fault::only() {
        return Ok(crate::fault::disk().into_iter().collect());
    }
    #[allow(unused_mut)]
    let mut v = imp::list()?;
    #[cfg(debug_assertions)]
    v.extend(crate::fault::disk());
    Ok(v)
}

/// Total and free bytes of the filesystem holding `path`.
pub fn fs_space(path: &std::path::Path) -> std::io::Result<(u64, u64)> {
    imp::fs_space(path)
}

/// Linux: where kernel device `name` (e.g. `dm-0`, `sda1`) is mounted,
/// as (mount point, filesystem).
#[cfg(target_os = "linux")]
pub fn linux_mount(name: &str) -> Option<(String, String)> {
    imp::mounts().remove(name).map(|m| (m.point, m.fs))
}

#[cfg(target_os = "linux")]
mod imp {
    use super::*;
    use std::collections::HashMap;
    use std::fs;
    use std::path::Path;

    fn read(p: impl AsRef<Path>) -> Option<String> {
        fs::read_to_string(p).ok().map(|s| s.trim().to_string())
    }
    fn read_u64(p: impl AsRef<Path>) -> Option<u64> {
        read(p)?.parse().ok()
    }

    pub(super) struct Mount {
        pub(super) point: String,
        pub(super) fs: String,
    }

    /// Octal escapes in /proc/self/mounts (`\040` = space).
    fn unescape(s: &str) -> String {
        let b = s.as_bytes();
        let mut out = Vec::with_capacity(b.len());
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'\\' && i + 3 < b.len() {
                let digits = std::str::from_utf8(&b[i + 1..i + 4]).unwrap_or("x");
                if let Ok(v) = u8::from_str_radix(digits, 8) {
                    out.push(v);
                    i += 4;
                    continue;
                }
            }
            out.push(b[i]);
            i += 1;
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    /// Kernel device name (e.g. `nvme0n1p2`) → first mount.
    pub(super) fn mounts() -> HashMap<String, Mount> {
        let mut map = HashMap::new();
        let Some(text) = read("/proc/self/mounts") else {
            return map;
        };
        for line in text.lines() {
            let mut f = line.split_whitespace();
            let (Some(dev), Some(point), Some(fs)) = (f.next(), f.next(), f.next()) else {
                continue;
            };
            if !dev.starts_with("/dev/") {
                continue;
            }
            // Resolve /dev/disk/by-uuid/... and /dev/mapper/... symlinks.
            let real = fs::canonicalize(dev).unwrap_or_else(|_| dev.into());
            let Some(name) = real.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                continue;
            };
            map.entry(name).or_insert(Mount {
                point: unescape(point),
                fs: fs.to_string(),
            });
        }
        // Swap partitions appear in /proc/swaps, not /proc/mounts.
        if let Some(swaps) = read("/proc/swaps") {
            for line in swaps.lines().skip(1) {
                if let Some(dev) = line.split_whitespace().next()
                    && let Some(name) = dev.strip_prefix("/dev/") {
                        map.entry(name.to_string()).or_insert(Mount {
                            point: "[swap]".into(),
                            fs: "swap".into(),
                        });
                    }
            }
        }
        map
    }

    pub fn fs_space(path: &Path) -> std::io::Result<(u64, u64)> {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let c = CString::new(path.as_os_str().as_bytes())?;
        let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        let frsize = st.f_frsize as u64;
        Ok((st.f_blocks as u64 * frsize, st.f_bavail as u64 * frsize))
    }

    /// Partitions of `disk` that are themselves holders of a mounted
    /// device-mapper volume (LUKS / LVM) report that volume's mount.
    fn holder_mount(sys: &Path, mounts: &HashMap<String, Mount>) -> Option<(String, String)> {
        let holders = fs::read_dir(sys.join("holders")).ok()?;
        for h in holders.flatten() {
            let name = h.file_name().to_string_lossy().into_owned();
            if let Some(m) = mounts.get(&name) {
                return Some((m.point.clone(), m.fs.clone()));
            }
        }
        None
    }

    pub fn list() -> std::io::Result<Vec<Disk>> {
        let mounts = mounts();
        let mut disks = Vec::new();
        for entry in fs::read_dir("/sys/block")?.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if ["loop", "ram", "zram", "sr", "fd", "dm-", "md", "nbd"]
                .iter()
                .any(|p| name.starts_with(p))
            {
                continue;
            }
            let sys = entry.path();
            let sectors = read_u64(sys.join("size")).unwrap_or(0);
            if sectors == 0 {
                continue;
            }
            let logical = read_u64(sys.join("queue/logical_block_size")).unwrap_or(512) as u32;
            let physical =
                read_u64(sys.join("queue/physical_block_size")).unwrap_or(logical as u64) as u32;
            let model = read(sys.join("device/model"))
                .or_else(|| read(sys.join("device/name")))
                .unwrap_or_else(|| crate::t!("Unknown").into());
            let serial = read(sys.join("device/serial"))
                .or_else(|| read(sys.join("serial")))
                .filter(|s| !s.is_empty());
            let real = fs::canonicalize(&sys).unwrap_or_default();
            let real = real.to_string_lossy();
            let bus = if name.starts_with("nvme") {
                Bus::Nvme
            } else if real.contains("/usb") {
                Bus::Usb
            } else if real.contains("/virtual/") || name.starts_with("vd") || name.starts_with("xvd") {
                Bus::Virtual
            } else if real.contains("/ata") {
                Bus::Sata
            } else if name.starts_with("sd") {
                Bus::Scsi
            } else {
                Bus::Other
            };

            let mut partitions = Vec::new();
            for p in fs::read_dir(&sys)?.flatten() {
                let pp = p.path();
                if !pp.join("partition").exists() {
                    continue;
                }
                let pname = p.file_name().to_string_lossy().into_owned();
                let mut part = Partition {
                    path: format!("/dev/{pname}"),
                    start: read_u64(pp.join("start")).unwrap_or(0) * 512,
                    size: read_u64(pp.join("size")).unwrap_or(0) * 512,
                    name: pname.clone(),
                    fs: None,
                    mount: None,
                    fs_total: None,
                    fs_free: None,
                };
                let m = mounts
                    .get(&pname)
                    .map(|m| (m.point.clone(), m.fs.clone()))
                    .or_else(|| holder_mount(&pp, &mounts));
                if let Some((point, fs)) = m {
                    if point != "[swap]"
                        && let Ok((t, f)) = fs_space(Path::new(&point)) {
                            part.fs_total = Some(t);
                            part.fs_free = Some(f);
                        }
                    part.mount = Some(point);
                    part.fs = Some(fs);
                }
                partitions.push(part);
            }
            partitions.sort_by_key(|p| p.start);

            // A filesystem written straight to the whole disk (no table).
            if partitions.is_empty()
                && let Some(m) = mounts.get(&name) {
                    let (t, f) = fs_space(Path::new(&m.point)).ok().unzip();
                    partitions.push(Partition {
                        name: name.clone(),
                        path: format!("/dev/{name}"),
                        start: 0,
                        size: sectors * 512,
                        fs: Some(m.fs.clone()),
                        mount: Some(m.point.clone()),
                        fs_total: t,
                        fs_free: f,
                    });
                }

            let is_system = partitions.iter().any(|p| {
                matches!(p.mount.as_deref(), Some("/" | "/boot" | "/boot/efi" | "/efi" | "/usr"))
            });

            disks.push(Disk {
                path: format!("/dev/{name}"),
                name,
                model,
                serial,
                bus,
                size: sectors * 512,
                logical_sector: logical,
                physical_sector: physical,
                rotational: read_u64(sys.join("queue/rotational")).map(|v| v == 1),
                removable: read_u64(sys.join("removable")) == Some(1),
                is_system,
                partitions,
            });
        }
        disks.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(disks)
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn unescape_spaces() {
            assert_eq!(super::unescape(r"/mnt/my\040disk"), "/mnt/my disk");
            assert_eq!(super::unescape("/"), "/");
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use crate::win::{self, Handle};
    use std::path::Path;

    const IOCTL_DISK_GET_DRIVE_GEOMETRY_EX: u32 = 0x0007_00A0;
    const IOCTL_DISK_GET_DRIVE_LAYOUT_EX: u32 = 0x0007_0050;
    const IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS: u32 = 0x0056_0000;

    pub fn fs_space(path: &Path) -> std::io::Result<(u64, u64)> {
        win::disk_free(&path.to_string_lossy())
    }

    struct Volume {
        letter: char,
        disk: u32,
        offset: u64,
    }

    fn volumes() -> Vec<Volume> {
        let mut out = Vec::new();
        let mask = win::logical_drives();
        for i in 0..26u32 {
            if mask & (1 << i) == 0 {
                continue;
            }
            let letter = (b'A' + i as u8) as char;
            if !win::is_local_drive(&format!("{letter}:\\")) {
                continue;
            }
            let Ok(h) = Handle::open_query(&format!(r"\\.\{letter}:")) else {
                continue;
            };
            let Ok(buf) = h.ioctl(IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, &[], 8 + 24 * 8) else {
                continue;
            };
            let n = win::u32_at(&buf, 0) as usize;
            for e in 0..n {
                let base = 8 + e * 24;
                if base + 24 > buf.len() {
                    break;
                }
                out.push(Volume {
                    letter,
                    disk: win::u32_at(&buf, base),
                    offset: win::u64_at(&buf, base + 8),
                });
            }
        }
        out
    }

    pub fn list() -> std::io::Result<Vec<Disk>> {
        let vols = volumes();
        let system_letter = std::env::var("SystemDrive")
            .ok()
            .and_then(|s| s.chars().next())
            .unwrap_or('C')
            .to_ascii_uppercase();
        let mut disks = Vec::new();
        for n in 0..64u32 {
            let path = format!(r"\\.\PhysicalDrive{n}");
            let Ok(h) = Handle::open_query(&path) else {
                continue;
            };
            let Ok(geo) = h.ioctl(IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, &[], 256) else {
                continue;
            };
            let logical = win::u32_at(&geo, 20);
            let size = win::u64_at(&geo, 24);

            let desc = win::storage_property(&h, 0).unwrap_or_default();
            let (model, serial, bus, removable) = if desc.len() >= 32 {
                let s = |off: usize| win::cstr_at(&desc, win::u32_at(&desc, off) as usize);
                let vendor = s(12).unwrap_or_default();
                let product = s(16).unwrap_or_default();
                let model = format!("{vendor} {product}").trim().to_string();
                let bus = match win::u32_at(&desc, 28) {
                    17 => Bus::Nvme,
                    11 | 3 => Bus::Sata,
                    7 => Bus::Usb,
                    1 | 10 => Bus::Scsi,
                    14..=16 => Bus::Virtual,
                    _ => Bus::Other,
                };
                (model, s(24), bus, desc[10] != 0)
            } else {
                (crate::t!("Unknown").into(), None, Bus::Other, false)
            };
            let physical = win::storage_property(&h, 6)
                .ok()
                .filter(|b| b.len() >= 24)
                .map(|b| win::u32_at(&b, 20))
                .unwrap_or(logical);
            let rotational = win::storage_property(&h, 7)
                .ok()
                .filter(|b| b.len() >= 9)
                .map(|b| b[8] != 0);

            let mut partitions = Vec::new();
            if let Ok(layout) = h.ioctl(IOCTL_DISK_GET_DRIVE_LAYOUT_EX, &[], 48 + 144 * 128) {
                let count = win::u32_at(&layout, 4) as usize;
                for i in 0..count {
                    let b = 48 + i * 144;
                    if b + 144 > layout.len() {
                        break;
                    }
                    let start = win::u64_at(&layout, b + 8);
                    let len = win::u64_at(&layout, b + 16);
                    let number = win::u32_at(&layout, b + 24);
                    if len == 0 || number == 0 {
                        continue;
                    }
                    let vol = vols.iter().find(|v| v.disk == n && v.offset == start);
                    let mut p = Partition {
                        name: crate::tf!("Partition {number}"),
                        path: format!("{path} #{number}"),
                        start,
                        size: len,
                        fs: None,
                        mount: None,
                        fs_total: None,
                        fs_free: None,
                    };
                    if let Some(v) = vol {
                        let root = format!("{}:\\", v.letter);
                        p.fs = win::fs_name(&root);
                        if let Ok((t, f)) = win::disk_free(&root) {
                            p.fs_total = Some(t);
                            p.fs_free = Some(f);
                        }
                        p.mount = Some(root);
                    }
                    partitions.push(p);
                }
            }
            partitions.sort_by_key(|p| p.start);
            let is_system = vols
                .iter()
                .any(|v| v.disk == n && v.letter == system_letter);

            disks.push(Disk {
                name: format!("PhysicalDrive{n}"),
                path,
                model,
                serial,
                bus,
                size,
                logical_sector: logical.max(512),
                physical_sector: physical.max(logical).max(512),
                rotational,
                removable,
                is_system,
                partitions,
            });
        }
        Ok(disks)
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod imp {
    use super::*;
    pub fn list() -> std::io::Result<Vec<Disk>> {
        Err(std::io::Error::new(std::io::ErrorKind::Unsupported, crate::t!("only Linux and Windows are supported")))
    }
    pub fn fs_space(_: &std::path::Path) -> std::io::Result<(u64, u64)> {
        Err(std::io::Error::new(std::io::ErrorKind::Unsupported, crate::t!("only Linux and Windows are supported")))
    }
}
