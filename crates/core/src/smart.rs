//! Native SMART reader.
//!
//! * NVMe: the SMART / Health Information log page (0x02).
//! * SATA: ATA `SMART READ DATA` + `READ THRESHOLDS`, sent through
//!   SG_IO ATA PASS-THROUGH(16) on Linux or `SMART_RCV_DRIVE_DATA` on Windows.
//! * USB enclosures: through the bridge chip, see [`crate::usbsmart`].
//!
//! Reading SMART needs root / Administrator on both systems.

use crate::drives::{Bus, Disk};
use std::io;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    Good,
    Warning,
    Failing,
}

impl Status {
    /// English, as saved in the health history.
    pub fn label(self) -> &'static str {
        match self {
            Status::Good => "Good",
            Status::Warning => "Warning",
            Status::Failing => "Failing",
        }
    }

    /// In the current language, for display.
    pub fn text(self) -> &'static str {
        crate::i18n::tr(self.label())
    }
}

#[derive(Debug, Clone)]
pub struct Attribute {
    pub id: u8,
    pub name: &'static str,
    pub current: u8,
    pub worst: u8,
    pub threshold: Option<u8>,
    pub raw: u64,
    /// Normalised value at or below its threshold.
    pub failing: bool,
    /// One of the error counters that should stay at zero.
    pub watch: bool,
}

#[derive(Debug, Clone)]
pub struct Health {
    pub status: Status,
    /// Why the status is not `Good`.
    pub notes: Vec<String>,
    pub temperature_c: Option<i64>,
    pub power_on_hours: Option<u64>,
    /// Ordered key/value facts for display.
    pub facts: Vec<(&'static str, String)>,
    /// ATA attribute table (empty for NVMe).
    pub attributes: Vec<Attribute>,
    /// Share of the rated endurance used, in percent (SSDs).
    pub life_used: Option<u32>,
    /// Bytes written over the drive's life, when reported.
    pub written: Option<u64>,
    /// Error counters that should stay flat, by name (for the history).
    pub counters: Vec<(&'static str, u64)>,
    /// NVMe available spare, in percent.
    pub spare: Option<u32>,
}

/// Error counters the history follows, with whether a rise means the
/// medium itself is wearing out (true) or something else, like a cable.
pub const COUNTERS: [(&str, bool); 9] = [
    ("Reallocated sectors", true),
    ("Pending sectors", true),
    ("Uncorrectable", true),
    ("Reported uncorrectable", true),
    ("Runtime bad blocks", true),
    ("Media errors", true),
    ("Error log entries", false),
    ("UDMA CRC errors", false),
    ("Unsafe shutdowns", false),
];

/// Reads SMART data for `disk`.
pub fn read(disk: &Disk) -> io::Result<Health> {
    let r = if disk.bus == Bus::Usb {
        crate::usbsmart::smart(disk)
    } else if disk.bus == Bus::Nvme {
        imp::nvme_log(disk).map(|log| parse_nvme(&log))
    } else {
        imp::ata_smart(disk).map(|(data, thresholds)| parse_ata(&data, thresholds.as_deref()))
    };
    r.map_err(|e| unsupported(disk, e))
}

/// USB flash drives and most USB enclosures do not pass SMART or identify
/// commands through; say so plainly instead of a raw OS error ("The request
/// is not supported", "Inappropriate ioctl"). Kind: `Unsupported`.
pub fn unsupported(disk: &Disk, e: io::Error) -> io::Error {
    let not_supported = matches!(e.raw_os_error(), Some(50 | 1 | 25)) // ERROR_NOT_SUPPORTED, ERROR_INVALID_FUNCTION / ENOTTY
        || e.kind() == io::ErrorKind::Unsupported;
    let virt = disk.bus == Bus::Virtual || is_virtual(&disk.model);
    if e.kind() == io::ErrorKind::PermissionDenied || !(disk.bus == Bus::Usb || virt || not_supported) {
        return e;
    }
    let what = if virt {
        // VirtualBox answers with "I/O device error" (1117), others vary.
        crate::t!("This is a virtual disk: it has no SMART data. That is normal in a virtual machine.")
    } else if disk.bus == Bus::Usb {
        crate::t!("This USB drive does not pass SMART data through. DiskSight tried standard ATA pass-through and the JMicron, ASMedia and Realtek NVMe bridges. Most flash drives and some enclosures pass nothing: that is normal, not a fault.")
    } else {
        crate::t!("This drive or its controller does not answer SMART queries.")
    };
    io::Error::new(io::ErrorKind::Unsupported, format!("{what} ({e})"))
}

/// Disks emulated by a virtual machine (VirtualBox, VMware, QEMU/KVM,
/// Hyper-V, Parallels, Xen), told by the model string they report.
pub fn is_virtual(model: &str) -> bool {
    let m = model.to_ascii_lowercase();
    ["vbox", "vmware", "qemu", "virtual disk", "virtual hd", "virtio", "msft virtual", "parallels", "xen "].iter().any(|v| m.contains(v))
}

/// Raw NVMe Identify data (4096 bytes): `cns` 1 = controller, 0 = namespace.
pub fn nvme_identify(disk: &Disk, cns: u32, nsid: u32) -> io::Result<Vec<u8>> {
    if disk.bus == Bus::Usb {
        return crate::usbsmart::nvme_identify(disk, cns, nsid).map_err(|e| unsupported(disk, e));
    }
    imp::nvme_identify(disk, cns, nsid).map_err(|e| unsupported(disk, e))
}

/// Raw ATA IDENTIFY DEVICE data (512 bytes).
pub fn ata_identify(disk: &Disk) -> io::Result<Vec<u8>> {
    if disk.bus == Bus::Usb {
        return crate::usbsmart::ata_identify(disk).map_err(|e| unsupported(disk, e));
    }
    imp::ata_identify(disk).map_err(|e| unsupported(disk, e))
}

// ---------------------------------------------------------------- NVMe

fn le(b: &[u8], off: usize, len: usize) -> u128 {
    b[off..off + len]
        .iter()
        .rev()
        .fold(0u128, |acc, &x| (acc << 8) | x as u128)
}

/// Parses the 512-byte NVMe SMART / Health Information log.
pub fn parse_nvme(log: &[u8]) -> Health {
    assert!(log.len() >= 512, "NVMe health log is 512 bytes");
    let critical = log[0];
    let temp_k = le(log, 1, 2) as i64;
    let spare = log[3];
    let spare_thresh = log[4];
    let used = log[5];
    let data_read = le(log, 32, 16);
    let data_written = le(log, 48, 16);
    let power_cycles = le(log, 112, 16) as u64;
    let hours = le(log, 128, 16) as u64;
    let unsafe_shutdowns = le(log, 144, 16) as u64;
    let media_errors = le(log, 160, 16) as u64;
    let error_log = le(log, 176, 16) as u64;

    let mut status = Status::Good;
    let mut notes = Vec::new();
    let mut flag = |s: Status, n: &str| {
        status = status.max(s);
        notes.push(n.to_string());
    };
    for (bit, msg) in [
        (0, crate::t!("available spare below threshold")),
        (1, crate::t!("temperature outside safe range")),
        (2, crate::t!("reliability degraded by media errors")),
        (3, crate::t!("drive is in read-only mode")),
        (4, crate::t!("volatile memory backup failed")),
    ] {
        if critical & (1 << bit) != 0 {
            flag(Status::Failing, msg);
        }
    }
    if used >= 100 {
        flag(Status::Warning, crate::t!("rated endurance used up"));
    }
    if media_errors > 0 {
        flag(Status::Warning, &crate::tf!("{media_errors} media/integrity errors"));
    }

    // One "data unit" is 1000 × 512 bytes.
    let units = |u: u128| crate::units::human(u.saturating_mul(512_000).min(u64::MAX as u128) as u64);
    let temperature_c = (temp_k > 0).then_some(temp_k - 273);
    let mut facts = vec![
        ("Temperature", temperature_c.map_or("-".into(), |t| format!("{t} °C"))),
        ("Life used", format!("{used}%")),
        ("Available spare", crate::tf!("{spare}% (threshold {spare_thresh}%)")),
        ("Power-on hours", hours.to_string()),
        ("Power cycles", power_cycles.to_string()),
        ("Unsafe shutdowns", unsafe_shutdowns.to_string()),
        ("Data read", units(data_read)),
        ("Data written", units(data_written)),
        ("Media errors", media_errors.to_string()),
        ("Error log entries", error_log.to_string()),
    ];
    facts.insert(0, ("Critical warning", format!("0x{critical:02x}")));

    Health {
        status,
        notes,
        temperature_c,
        power_on_hours: Some(hours),
        facts,
        attributes: Vec::new(),
        life_used: Some(used as u32),
        written: Some(data_written.saturating_mul(512_000).min(u64::MAX as u128) as u64),
        counters: vec![
            ("Media errors", media_errors),
            ("Error log entries", error_log),
            ("Unsafe shutdowns", unsafe_shutdowns),
        ],
        spare: Some(spare as u32),
    }
}

// ---------------------------------------------------------------- ATA

fn ata_name(id: u8) -> &'static str {
    match id {
        1 => "Raw read error rate",
        3 => "Spin-up time",
        4 => "Start/stop count",
        5 => "Reallocated sectors",
        7 => "Seek error rate",
        9 => "Power-on hours",
        10 => "Spin retry count",
        12 => "Power cycle count",
        170 => "Available reserved space",
        171 => "Program fail count",
        172 => "Erase fail count",
        173 => "Wear leveling count",
        174 => "Unexpected power loss",
        177 => "Wear range delta",
        179 => "Used reserved blocks",
        181 => "Program fail count",
        182 => "Erase fail count",
        183 => "Runtime bad blocks",
        184 => "End-to-end error",
        187 => "Reported uncorrectable",
        188 => "Command timeout",
        189 => "High fly writes",
        190 => "Airflow temperature",
        191 => "G-sense error rate",
        192 => "Power-off retract count",
        193 => "Load cycle count",
        194 => "Temperature",
        195 => "Hardware ECC recovered",
        196 => "Reallocation events",
        197 => "Pending sectors",
        198 => "Offline uncorrectable",
        199 => "UDMA CRC errors",
        200 => "Write error rate",
        231 => "SSD life left",
        232 => "Endurance remaining",
        233 => "Media wearout indicator",
        235 => "Good block count",
        240 => "Head flying hours",
        241 => "Total LBAs written",
        242 => "Total LBAs read",
        _ => "Vendor specific",
    }
}

/// Error counters whose raw value should be zero on a healthy disk.
const WATCHED: [u8; 6] = [5, 187, 196, 197, 198, 199];

/// Parses ATA SMART READ DATA (512 bytes) and optional READ THRESHOLDS.
pub fn parse_ata(data: &[u8], thresholds: Option<&[u8]>) -> Health {
    let mut attributes = Vec::new();
    for i in 0..30 {
        let b = 2 + i * 12;
        if b + 12 > data.len() {
            break;
        }
        let id = data[b];
        if id == 0 {
            continue;
        }
        let current = data[b + 3];
        let worst = data[b + 4];
        let raw = le(data, b + 5, 6) as u64;
        let threshold = thresholds.and_then(|t| {
            (0..30)
                .map(|j| 2 + j * 12)
                .find(|&o| o + 2 <= t.len() && t[o] == id)
                .map(|o| t[o + 1])
        });
        let failing = matches!(threshold, Some(t) if t > 0 && current <= t);
        attributes.push(Attribute {
            id,
            name: ata_name(id),
            current,
            worst,
            threshold,
            raw,
            failing,
            watch: WATCHED.contains(&id),
        });
    }

    let mut status = Status::Good;
    let mut notes = Vec::new();
    for a in &attributes {
        if a.failing {
            status = Status::Failing;
            notes.push(crate::tf!("{} below threshold", a.name));
        } else if a.watch && a.id != 199 && a.raw > 0 {
            status = status.max(Status::Warning);
            notes.push(format!("{}: {}", a.name, a.raw));
        }
    }
    let get = |id: u8| attributes.iter().find(|a| a.id == id);
    let temperature_c = get(194).or(get(190)).map(|a| (a.raw & 0xff) as i64);
    let power_on_hours = get(9).map(|a| a.raw & 0xffff_ffff);

    let mut facts = Vec::new();
    if let Some(t) = temperature_c {
        facts.push(("Temperature", format!("{t} °C")));
    }
    if let Some(h) = power_on_hours {
        facts.push(("Power-on hours", h.to_string()));
    }
    for (label, id) in [
        ("Power cycles", 12),
        ("Reallocated sectors", 5),
        ("Pending sectors", 197),
        ("Uncorrectable", 198),
    ] {
        if let Some(a) = get(id) {
            facts.push((label, a.raw.to_string()));
        }
    }

    // Vendor "life left" attributes (normalised value = percent left):
    // 231 SSD life left, 233 media wearout, 177 / 173 wear leveling,
    // 202 percent lifetime remaining.
    let life_used = [231u8, 233, 177, 202, 173]
        .iter()
        .find_map(|&id| get(id))
        .filter(|a| a.current <= 100)
        .map(|a| 100 - a.current as u32);
    // 241 Total LBAs written, in 512-byte units on most drives.
    let written = get(241).map(|a| a.raw.saturating_mul(512)).filter(|&w| w > 0);

    let counters = [
        ("Reallocated sectors", 5u8),
        ("Pending sectors", 197),
        ("Uncorrectable", 198),
        ("Reported uncorrectable", 187),
        ("Runtime bad blocks", 183),
        ("UDMA CRC errors", 199),
    ]
    .into_iter()
    .filter_map(|(name, id)| get(id).map(|a| (name, a.raw & 0xffff_ffff)))
    .collect();

    Health {
        status,
        notes,
        temperature_c,
        power_on_hours,
        facts,
        attributes,
        life_used,
        written,
        counters,
        spare: None,
    }
}

fn denied(e: io::Error) -> io::Error {
    if e.kind() == io::ErrorKind::PermissionDenied {
        io::Error::new(
            e.kind(),
            crate::tf!("permission denied ({})", crate::elevate_hint()),
        )
    } else {
        e
    }
}

// ---------------------------------------------------------------- Linux

#[cfg(target_os = "linux")]
mod imp {
    use super::denied;
    use crate::drives::Disk;
    use std::fs::File;
    use std::io;
    use std::os::fd::AsRawFd;

    #[repr(C)]
    #[derive(Default)]
    struct NvmeAdminCmd {
        opcode: u8,
        flags: u8,
        rsvd1: u16,
        nsid: u32,
        cdw2: u32,
        cdw3: u32,
        metadata: u64,
        addr: u64,
        metadata_len: u32,
        data_len: u32,
        cdw10: u32,
        cdw11: u32,
        cdw12: u32,
        cdw13: u32,
        cdw14: u32,
        cdw15: u32,
        timeout_ms: u32,
        result: u32,
    }
    // _IOWR('N', 0x41, struct nvme_admin_cmd)
    const NVME_IOCTL_ADMIN_CMD: libc::c_ulong =
        (3 << 30) | ((size_of::<NvmeAdminCmd>() as libc::c_ulong) << 16) | ((b'N' as libc::c_ulong) << 8) | 0x41;

    fn open(disk: &Disk) -> io::Result<File> {
        File::open(&disk.path).map_err(denied)
    }

    pub fn nvme_log(disk: &Disk) -> io::Result<Vec<u8>> {
        // Get Log Page, NUMDL | LID=SMART
        nvme_admin(&open(disk)?, 0x02, 0xFFFF_FFFF, ((512 / 4 - 1) << 16) | 0x02, 512)
    }

    /// NVMe Identify: `cns` 1 = controller, 0 = namespace `nsid`.
    pub fn nvme_identify(disk: &Disk, cns: u32, nsid: u32) -> io::Result<Vec<u8>> {
        nvme_admin(&open(disk)?, 0x06, nsid, cns, 4096)
    }

    fn nvme_admin(f: &File, opcode: u8, nsid: u32, cdw10: u32, len: u32) -> io::Result<Vec<u8>> {
        let mut buf = vec![0u8; len as usize];
        let mut cmd = NvmeAdminCmd {
            opcode,
            nsid,
            addr: buf.as_mut_ptr() as u64,
            data_len: len,
            cdw10,
            timeout_ms: 5000,
            ..Default::default()
        };
        let r = unsafe { libc::ioctl(f.as_raw_fd(), NVME_IOCTL_ADMIN_CMD as _, &mut cmd) };
        if r < 0 {
            return Err(denied(io::Error::last_os_error()));
        }
        if r > 0 {
            return Err(io::Error::other(crate::tf!("NVMe status 0x{r:x}")));
        }
        Ok(buf)
    }

    #[repr(C)]
    struct SgIoHdr {
        interface_id: i32,
        dxfer_direction: i32,
        cmd_len: u8,
        mx_sb_len: u8,
        iovec_count: u16,
        dxfer_len: u32,
        dxferp: *mut u8,
        cmdp: *const u8,
        sbp: *mut u8,
        timeout: u32,
        flags: u32,
        pack_id: i32,
        usr_ptr: *mut u8,
        status: u8,
        masked_status: u8,
        msg_status: u8,
        sb_len_wr: u8,
        host_status: u16,
        driver_status: u16,
        resid: i32,
        duration: u32,
        info: u32,
    }
    const SG_IO: libc::c_ulong = 0x2285;
    const SG_DXFER_FROM_DEV: i32 = -3;

    /// SMART READ DATA (0xD0) / READ THRESHOLDS (0xD1).
    fn ata_cmd(f: &File, feature: u8) -> io::Result<Vec<u8>> {
        ata_in(f, 0xb0, feature, 0x4f, 0xc2)
    }

    pub fn ata_identify(disk: &Disk) -> io::Result<Vec<u8>> {
        ata_in(&open(disk)?, 0xec, 0, 0, 0)
    }

    /// ATA PASS-THROUGH(16): PIO data-in, one 512-byte sector.
    fn ata_in(f: &File, command: u8, feature: u8, lba_mid: u8, lba_high: u8) -> io::Result<Vec<u8>> {
        let mut buf = vec![0u8; 512];
        let mut sense = [0u8; 32];
        let cdb: [u8; 16] = [
            0x85, 0x08, 0x0e, 0, feature, 0, 1, 0, 0, 0, lba_mid, 0, lba_high, 0, command, 0,
        ];
        let mut hdr = SgIoHdr {
            interface_id: b'S' as i32,
            dxfer_direction: SG_DXFER_FROM_DEV,
            cmd_len: 16,
            mx_sb_len: sense.len() as u8,
            iovec_count: 0,
            dxfer_len: 512,
            dxferp: buf.as_mut_ptr(),
            cmdp: cdb.as_ptr(),
            sbp: sense.as_mut_ptr(),
            timeout: 5000,
            flags: 0,
            pack_id: 0,
            usr_ptr: std::ptr::null_mut(),
            status: 0,
            masked_status: 0,
            msg_status: 0,
            sb_len_wr: 0,
            host_status: 0,
            driver_status: 0,
            resid: 0,
            duration: 0,
            info: 0,
        };
        if unsafe { libc::ioctl(f.as_raw_fd(), SG_IO as _, &mut hdr) } < 0 {
            return Err(denied(io::Error::last_os_error()));
        }
        // Sense key 0x05 = ILLEGAL REQUEST: pass-through not supported
        // (common with USB bridges).
        let key = if sense[0] & 0x7f >= 0x72 { sense[1] } else { sense[2] } & 0x0f;
        if hdr.host_status != 0 || key == 0x05 || buf.iter().all(|&b| b == 0) {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                crate::t!("ATA commands not available (device or USB bridge does not pass them through)"),
            ));
        }
        Ok(buf)
    }

    pub fn ata_smart(disk: &Disk) -> io::Result<(Vec<u8>, Option<Vec<u8>>)> {
        let f = open(disk)?;
        let data = ata_cmd(&f, 0xd0)?;
        let thresholds = ata_cmd(&f, 0xd1).ok();
        Ok((data, thresholds))
    }
}

// ---------------------------------------------------------------- Windows

#[cfg(windows)]
mod imp {
    use super::denied;
    use crate::drives::Disk;
    use crate::win::{self, Handle};
    use std::io;

    const SMART_RCV_DRIVE_DATA: u32 = 0x0007_C088;

    fn open(disk: &Disk) -> io::Result<Handle> {
        Handle::open_rw(&disk.path).map_err(denied)
    }

    pub fn nvme_log(disk: &Disk) -> io::Result<Vec<u8>> {
        // NVMeDataTypeLogPage, SMART / Health log
        nvme_query(disk, 50, 2, 2, 0, 512)
    }

    /// NVMe Identify: `cns` 1 = controller, 0 = namespace `nsid`.
    pub fn nvme_identify(disk: &Disk, cns: u32, nsid: u32) -> io::Result<Vec<u8>> {
        // Controller data is an adapter property on some drivers, and some
        // drivers answer the device query with other data: use the first
        // answer that is real Identify Controller data.
        if cns != 1 {
            return nvme_query(disk, 50, 1, cns, nsid, 4096);
        }
        let mut last = None;
        for property in [50, 49] {
            match nvme_query(disk, property, 1, cns, nsid, 4096) {
                Ok(raw) if crate::identity::parse_nvme_controller(&raw).is_some() => return Ok(raw),
                Ok(raw) => last = Some(Ok(raw)),
                Err(e) => last = last.or(Some(Err(e))),
            }
        }
        last.unwrap_or_else(|| Err(io::ErrorKind::Unsupported.into()))
    }

    /// STORAGE_PROPERTY_QUERY + STORAGE_PROTOCOL_SPECIFIC_DATA.
    fn nvme_query(disk: &Disk, property: u32, data_type: u32, value: u32, sub: u32, len: usize) -> io::Result<Vec<u8>> {
        let h = open(disk).or_else(|_| Handle::open_query(&disk.path))?;
        let mut q = vec![0u8; 8 + 40 + len];
        let put = |q: &mut Vec<u8>, off: usize, v: u32| q[off..off + 4].copy_from_slice(&v.to_le_bytes());
        put(&mut q, 0, property); // Storage{Device,Adapter}ProtocolSpecificProperty
        put(&mut q, 4, 0); // PropertyStandardQuery
        put(&mut q, 8, 3); // ProtocolTypeNvme
        put(&mut q, 12, data_type);
        put(&mut q, 16, value);
        put(&mut q, 20, sub);
        put(&mut q, 24, 40); // ProtocolDataOffset
        put(&mut q, 28, len as u32); // ProtocolDataLength
        let out = h.ioctl(win::IOCTL_STORAGE_QUERY_PROPERTY, &q, q.len())?;
        let off = 8 + win::u32_at(&out, 8 + 16) as usize;
        out.get(off..off + len)
            .map(<[u8]>::to_vec)
            .ok_or_else(|| io::Error::other(crate::t!("short NVMe response")))
    }

    pub fn ata_identify(disk: &Disk) -> io::Result<Vec<u8>> {
        let h = open(disk)?;
        ata_in(&h, drive_number(disk), 0xec, 0, 0, 0)
    }

    fn drive_number(disk: &Disk) -> u8 {
        disk.name.trim_start_matches(crate::t!("PhysicalDrive")).parse().unwrap_or(0)
    }

    fn ata_cmd(h: &Handle, drive: u8, feature: u8) -> io::Result<Vec<u8>> {
        ata_in(h, drive, 0xb0, feature, 0x4f, 0xc2)
    }

    /// SMART_RCV_DRIVE_DATA also carries IDENTIFY DEVICE (0xEC).
    fn ata_in(h: &Handle, drive: u8, command: u8, feature: u8, cyl_low: u8, cyl_high: u8) -> io::Result<Vec<u8>> {
        // SENDCMDINPARAMS (packed, 32 bytes before bBuffer).
        let mut q = vec![0u8; 33];
        q[0..4].copy_from_slice(&512u32.to_le_bytes());
        q[4] = feature; // bFeaturesReg
        q[5] = 1; // bSectorCountReg
        q[6] = 1; // bSectorNumberReg
        q[7] = cyl_low; // bCylLowReg
        q[8] = cyl_high; // bCylHighReg
        q[9] = 0xa0 | ((drive & 1) << 4); // bDriveHeadReg
        q[10] = command; // bCommandReg
        q[12] = drive; // bDriveNumber
        // SENDCMDOUTPARAMS: cBufferSize(4) + DRIVERSTATUS(12) + data.
        let out = h.ioctl(SMART_RCV_DRIVE_DATA, &q, 16 + 512)?;
        out.get(16..16 + 512)
            .map(<[u8]>::to_vec)
            .ok_or_else(|| io::Error::new(io::ErrorKind::Unsupported, crate::t!("SMART not available")))
    }

    pub fn ata_smart(disk: &Disk) -> io::Result<(Vec<u8>, Option<Vec<u8>>)> {
        let h = open(disk)?;
        let n = drive_number(disk);
        let data = ata_cmd(&h, n, 0xd0)?;
        let thresholds = ata_cmd(&h, n, 0xd1).ok();
        Ok((data, thresholds))
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod imp {
    use crate::drives::Disk;
    use std::io;
    pub fn nvme_log(_: &Disk) -> io::Result<Vec<u8>> {
        Err(io::ErrorKind::Unsupported.into())
    }
    pub fn ata_smart(_: &Disk) -> io::Result<(Vec<u8>, Option<Vec<u8>>)> {
        Err(io::ErrorKind::Unsupported.into())
    }
    pub fn nvme_identify(_: &Disk, _: u32, _: u32) -> io::Result<Vec<u8>> {
        Err(io::ErrorKind::Unsupported.into())
    }
    pub fn ata_identify(_: &Disk) -> io::Result<Vec<u8>> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disk(model: &str, bus: Bus) -> Disk {
        Disk {
            name: "PhysicalDrive0".into(),
            path: String::new(),
            model: model.into(),
            serial: None,
            bus,
            size: 80 << 30,
            logical_sector: 512,
            physical_sector: 512,
            rotational: None,
            removable: false,
            is_system: true,
            partitions: Vec::new(),
        }
    }

    #[test]
    fn virtual_disks_have_no_smart_rather_than_a_fault() {
        for m in ["VBOX HARDDISK", "VMware Virtual NVMe Disk", "QEMU HARDDISK", "Msft Virtual Disk", "Virtual HD"] {
            assert!(is_virtual(m), "{m}");
            let e = unsupported(&disk(m, Bus::Sata), io::Error::from_raw_os_error(1117));
            assert_eq!(e.kind(), io::ErrorKind::Unsupported, "{m}");
            assert!(e.to_string().starts_with("This is a virtual disk"), "{e}");
        }
        // A real SATA drive with an I/O error is a fault worth showing.
        let real = disk("KINGSTON SM2280S3G2240G", Bus::Sata);
        assert!(!is_virtual(&real.model));
        assert_ne!(unsupported(&real, io::Error::from_raw_os_error(1117)).kind(), io::ErrorKind::Unsupported);
        // Access denied stays access denied, so the app can ask for admin.
        let denied = io::Error::from(io::ErrorKind::PermissionDenied);
        assert_eq!(unsupported(&disk("VBOX HARDDISK", Bus::Sata), denied).kind(), io::ErrorKind::PermissionDenied);
    }

    #[test]
    fn nvme_healthy_and_failing() {
        let mut log = vec![0u8; 512];
        log[1..3].copy_from_slice(&(273u16 + 41).to_le_bytes());
        log[3] = 100;
        log[4] = 10;
        log[5] = 3;
        log[128] = 0x10; // 4096 h (le)
        log[129] = 0x10;
        let h = parse_nvme(&log);
        assert_eq!(h.status, Status::Good);
        assert_eq!(h.temperature_c, Some(41));
        assert_eq!(h.power_on_hours, Some(0x1010));

        log[0] = 0b0100; // reliability degraded
        assert_eq!(parse_nvme(&log).status, Status::Failing);
    }

    #[test]
    fn ata_attributes() {
        let mut data = vec![0u8; 512];
        let mut thr = vec![0u8; 512];
        fn put(data: &mut [u8], thr: &mut [u8], slot: usize, id: u8, cur: u8, raw: u64, t: u8) {
            let b = 2 + slot * 12;
            data[b] = id;
            data[b + 3] = cur;
            data[b + 4] = cur;
            data[b + 5..b + 11].copy_from_slice(&raw.to_le_bytes()[..6]);
            thr[b] = id;
            thr[b + 1] = t;
        }
        put(&mut data, &mut thr, 0, 9, 98, 12000, 0);
        put(&mut data, &mut thr, 1, 194, 60, 37, 0);
        put(&mut data, &mut thr, 2, 5, 100, 0, 10);
        let h = parse_ata(&data, Some(&thr));
        assert_eq!(h.status, Status::Good);
        assert_eq!(h.power_on_hours, Some(12000));
        assert_eq!(h.temperature_c, Some(37));

        put(&mut data, &mut thr, 2, 5, 100, 8, 10); // 8 reallocated sectors
        assert_eq!(parse_ata(&data, Some(&thr)).status, Status::Warning);
        put(&mut data, &mut thr, 2, 5, 9, 800, 10); // below threshold
        assert_eq!(parse_ata(&data, Some(&thr)).status, Status::Failing);
    }
}
