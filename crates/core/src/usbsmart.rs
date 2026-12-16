//! SMART and drive details through USB enclosures.
//!
//! A USB enclosure puts a bridge chip between the computer and the drive,
//! and the bridge speaks SCSI. Reading the drive inside needs a command the
//! bridge passes on:
//!
//! * SATA drives: ATA PASS-THROUGH (SAT), as 16-byte or 12-byte commands.
//!   Most SATA enclosures support one of them.
//! * NVMe drives: there is no standard, so each bridge maker has its own
//!   command: JMicron (JMS583 and similar, a three-step exchange), ASMedia
//!   (ASM2362 / ASM2364) and Realtek (RTL9210 / RTL9211 / RTL9220). The
//!   last two only pass Identify and Get Log Page, which is all we need.
//!
//! The first route that returns real Identify data is remembered for the
//! drive. Only read commands are ever sent (plus JMicron's command block,
//! which carries a read). Flash drives and enclosures that pass nothing
//! still say so plainly.

use crate::drives::Disk;
use std::collections::HashMap;
use std::io;
use std::sync::{Mutex, OnceLock};

/// Data direction of a SCSI command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    None,
    In,
    Out,
}

/// Sends one SCSI command. `buf` is the data buffer (empty for `Dir::None`).
pub trait Scsi {
    fn cmd(&self, cdb: &[u8], dir: Dir, buf: &mut [u8]) -> io::Result<()>;
}

/// How commands reach the drive inside the enclosure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Sat16,
    Sat12,
    JMicron,
    ASMedia,
    Realtek,
}

impl Route {
    pub fn nvme(self) -> bool {
        matches!(self, Route::JMicron | Route::ASMedia | Route::Realtek)
    }

    /// For the drive details page.
    pub fn label(self) -> &'static str {
        match self {
            Route::Sat16 => crate::t!("ATA pass-through (SAT-16)"),
            Route::Sat12 => crate::t!("ATA pass-through (SAT-12)"),
            Route::JMicron => crate::t!("NVMe via JMicron bridge"),
            Route::ASMedia => crate::t!("NVMe via ASMedia bridge"),
            Route::Realtek => crate::t!("NVMe via Realtek bridge"),
        }
    }
}

/// USB vendor IDs of NVMe bridge makers with their own opcodes.
const ASMEDIA: u16 = 0x174c;
const REALTEK: u16 = 0x0bda;

/// The order to try routes in.
///
/// * ASMedia and Realtek use their own opcodes, which other bridges simply
///   reject, so a chip known by its USB ID is asked that way first.
/// * Enclosure brands often ship their own USB ID (an ASUS enclosure with
///   a Realtek chip, say), so every route is tried for an unknown one.
/// * JMicron's command reuses the SAT-12 opcode, so it goes last and is
///   only sent when SAT-12 was refused (see [`probe`]).
pub fn order(vid: Option<u16>) -> Vec<Route> {
    match vid {
        Some(ASMEDIA) => vec![Route::ASMedia, Route::Sat16, Route::Sat12],
        Some(REALTEK) => vec![Route::Realtek, Route::Sat16, Route::Sat12],
        _ => vec![Route::Sat16, Route::Sat12, Route::ASMedia, Route::Realtek, Route::JMicron],
    }
}

/// What one route gave, for the probe and `--probe-usb`.
#[derive(Debug)]
pub enum Answer {
    /// Identify and SMART both came through.
    Full(String),
    /// Identify came through, SMART did not (an NVMe bridge faking a SATA
    /// drive does this): good for details only.
    IdentifyOnly(String),
    /// Not tried: SAT-12 answered, so JMicron's command would be read as
    /// an ATA command.
    Skipped,
    Failed(io::Error),
}

/// Tries one route: Identify, then SMART.
pub fn try_route(dev: &dyn Scsi, r: Route) -> Answer {
    if r.nvme() {
        let id = match nvme_admin(dev, r, 0x06, 0, 1, 4096) {
            Ok(b) => b,
            Err(e) => return Answer::Failed(e),
        };
        if crate::identity::parse_nvme_controller(&id).is_none() {
            return Answer::Failed(io::Error::other(crate::t!("the reply is not NVMe Identify data")));
        }
        let model = String::from_utf8_lossy(&id[24..64]).trim().to_string();
        match nvme_admin(dev, r, 0x02, 0xffff_ffff, ((512 / 4 - 1) << 16) | 0x02, 512) {
            Ok(_) => Answer::Full(model),
            Err(_) => Answer::IdentifyOnly(model),
        }
    } else {
        let id = match ata_in(dev, r, 0xec, 0, 0, 0) {
            Ok(b) => b,
            Err(e) => return Answer::Failed(e),
        };
        if !ata_identify_ok(&id) {
            return Answer::Failed(io::Error::other(crate::t!("the reply is not ATA Identify data")));
        }
        let model: String = id[54..94].chunks(2).flat_map(|p| [p[1], p[0]]).map(|c| c as char).collect::<String>().trim().to_string();
        // Real SMART data starts with a version word and has at least one
        // attribute id; a bridge that fakes Identify returns zeros or fails.
        match ata_in(dev, r, 0xb0, 0xd0, 0x4f, 0xc2) {
            Ok(d) if d[2..362].chunks(12).any(|a| a[0] != 0) => Answer::Full(model),
            _ => Answer::IdentifyOnly(model),
        }
    }
}

fn cache() -> &'static Mutex<HashMap<String, Route>> {
    static C: OnceLock<Mutex<HashMap<String, Route>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

fn key(disk: &Disk) -> String {
    format!("{}|{}|{}", disk.path, disk.model, disk.size)
}

/// The route that works for this drive, found once and remembered.
pub fn route(disk: &Disk) -> io::Result<Route> {
    if let Some(r) = cache().lock().unwrap().get(&key(disk)) {
        return Ok(*r);
    }
    let dev = imp::open(disk)?;
    let r = probe(&*dev, &order(imp::usb_vendor(disk)))?;
    cache().lock().unwrap().insert(key(disk), r);
    Ok(r)
}

/// Tries each route with an Identify command; the first that returns real
/// Identify data wins.
pub fn probe(dev: &dyn Scsi, routes: &[Route]) -> io::Result<Route> {
    let mut last = None;
    let mut details_only = None;
    for (r, a) in walk(dev, routes, true) {
        match a {
            Answer::Full(_) => return Ok(r),
            Answer::IdentifyOnly(_) => details_only = details_only.or(Some(r)),
            Answer::Skipped => {}
            Answer::Failed(e) if e.kind() == io::ErrorKind::PermissionDenied => return Err(e),
            Answer::Failed(e) => last = Some(e),
        }
    }
    if let Some(r) = details_only {
        return Ok(r);
    }
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        match last {
            Some(e) => crate::tf!("the USB bridge passes no ATA or NVMe commands ({e})"),
            None => crate::t!("the USB bridge passes no ATA or NVMe commands").to_string(),
        },
    ))
}

/// Each route tried, with its answer.
pub type Walk = Vec<(Route, Answer)>;

/// Tries routes in order; with `stop`, stops at the first full answer.
pub fn walk(dev: &dyn Scsi, routes: &[Route], stop: bool) -> Walk {
    let mut out: Vec<(Route, Answer)> = Vec::new();
    for &r in routes {
        let sat12_answered = out.iter().any(|(x, a)| *x == Route::Sat12 && !matches!(a, Answer::Failed(_) | Answer::Skipped));
        let a = if r == Route::JMicron && sat12_answered { Answer::Skipped } else { try_route(dev, r) };
        let full = matches!(a, Answer::Full(_));
        out.push((r, a));
        if stop && full {
            break;
        }
    }
    out
}

/// Every route's answer for `disk`, for `--probe-usb`. Not remembered.
pub fn diagnose(disk: &Disk) -> io::Result<(Option<u16>, Walk)> {
    let vid = imp::usb_vendor(disk);
    let dev = imp::open(disk)?;
    Ok((vid, walk(&*dev, &order(vid), false)))
}

/// Real IDENTIFY DEVICE data: a printable model name (words 27–46).
pub fn ata_identify_ok(b: &[u8]) -> bool {
    if b.len() < 512 || b.iter().all(|&x| x == 0) {
        return false;
    }
    let model = &b[54..94];
    model.iter().all(|&c| c == 0 || (0x20..0x7f).contains(&c)) && model.iter().filter(|c| c.is_ascii_alphanumeric()).count() >= 3
}

/// One ATA PIO data-in command (one 512-byte sector) over SAT.
pub fn ata_in(dev: &dyn Scsi, r: Route, command: u8, feature: u8, lba_mid: u8, lba_high: u8) -> io::Result<Vec<u8>> {
    let mut buf = vec![0u8; 512];
    // Protocol 4 (PIO data-in); T_DIR from device, BYT_BLOK, T_LENGTH in
    // the sector count field.
    let cdb: Vec<u8> = match r {
        Route::Sat16 => vec![0x85, 0x08, 0x0e, 0, feature, 0, 1, 0, 0, 0, lba_mid, 0, lba_high, 0, command, 0],
        Route::Sat12 => vec![0xa1, 0x08, 0x0e, feature, 1, 0, lba_mid, lba_high, 0, command, 0, 0],
        _ => return Err(io::ErrorKind::Unsupported.into()),
    };
    dev.cmd(&cdb, Dir::In, &mut buf)?;
    if buf.iter().all(|&b| b == 0) {
        return Err(io::Error::new(io::ErrorKind::Unsupported, crate::t!("ATA commands not available (device or USB bridge does not pass them through)")));
    }
    Ok(buf)
}

/// SMART READ DATA (0xD0) and READ THRESHOLDS (0xD1).
pub fn ata_smart(dev: &dyn Scsi, r: Route) -> io::Result<(Vec<u8>, Option<Vec<u8>>)> {
    let data = ata_in(dev, r, 0xb0, 0xd0, 0x4f, 0xc2)?;
    let thresholds = ata_in(dev, r, 0xb0, 0xd1, 0x4f, 0xc2).ok();
    Ok((data, thresholds))
}

const JMICRON_SIGNATURE: u32 = 0x454d_564e; // "NVME"

/// One NVMe admin command with data-in, through an NVMe bridge.
pub fn nvme_admin(dev: &dyn Scsi, r: Route, opcode: u8, nsid: u32, cdw10: u32, len: usize) -> io::Result<Vec<u8>> {
    let mut buf = vec![0u8; len];
    match r {
        Route::JMicron => {
            let jm = |proto: u8, n: usize| -> [u8; 12] {
                [0xa1, 0x80 | proto, 0, (n >> 16) as u8, (n >> 8) as u8, n as u8, 0, 0, 0, 0, 0, 0]
            };
            // 1. The command block.
            let mut block = vec![0u8; 512];
            let mut put = |off: usize, v: u32| block[off..off + 4].copy_from_slice(&v.to_le_bytes());
            put(0, JMICRON_SIGNATURE);
            put(8, opcode as u32);
            put(12, nsid);
            put(48, cdw10);
            dev.cmd(&jm(0x0, 512), Dir::Out, &mut block)?;
            // 2. The data.
            dev.cmd(&jm(0x2, len), Dir::In, &mut buf)?;
            // 3. The completion.
            let mut resp = vec![0u8; 512];
            dev.cmd(&jm(0xf, 512), Dir::In, &mut resp)?;
            let word = |i: usize| u32::from_le_bytes(resp[i * 4..i * 4 + 4].try_into().unwrap());
            if word(0) != JMICRON_SIGNATURE {
                return Err(io::Error::other(crate::t!("unexpected reply from the JMicron bridge")));
            }
            let status = word(5) >> 17;
            if status != 0 {
                return Err(io::Error::other(crate::tf!("NVMe status 0x{status:x}")));
            }
        }
        Route::ASMedia => {
            if !(opcode == 0x02 || (opcode == 0x06 && cdw10 <= 1)) {
                return Err(io::ErrorKind::Unsupported.into());
            }
            let cdb = [0xe6, opcode, 0, cdw10 as u8, 0, 0, (cdw10 >> 24) as u8, (cdw10 >> 16) as u8, 0, 0, 0, 0, 0, 0, 0, 0];
            dev.cmd(&cdb, Dir::In, &mut buf)?;
        }
        Route::Realtek => {
            if !(opcode == 0x02 || (opcode == 0x06 && cdw10 <= 1)) {
                return Err(io::ErrorKind::Unsupported.into());
            }
            // Log pages past 512 bytes come back stale: read at most that.
            let n = if opcode == 0x02 { len.min(512) } else { len };
            let cdb = [0xe4, n as u8, (n >> 8) as u8, opcode, cdw10 as u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            dev.cmd(&cdb, Dir::In, &mut buf[..n])?;
        }
        _ => return Err(io::ErrorKind::Unsupported.into()),
    }
    if buf.iter().all(|&b| b == 0) {
        return Err(io::Error::new(io::ErrorKind::Unsupported, crate::t!("the USB bridge returned no data")));
    }
    Ok(buf)
}

/// SMART for a USB drive: ATA attributes or the NVMe health log.
pub fn smart(disk: &Disk) -> io::Result<crate::smart::Health> {
    let r = route(disk)?;
    let dev = imp::open(disk)?;
    if r.nvme() {
        // Get Log Page, SMART / Health (0x02), 512 bytes, all namespaces.
        let log = nvme_admin(&*dev, r, 0x02, 0xffff_ffff, ((512 / 4 - 1) << 16) | 0x02, 512)?;
        Ok(crate::smart::parse_nvme(&log))
    } else {
        let (data, thresholds) = ata_smart(&*dev, r)?;
        Ok(crate::smart::parse_ata(&data, thresholds.as_deref()))
    }
}

pub fn ata_identify(disk: &Disk) -> io::Result<Vec<u8>> {
    let r = route(disk)?;
    if r.nvme() {
        return Err(io::ErrorKind::Unsupported.into());
    }
    ata_in(&*imp::open(disk)?, r, 0xec, 0, 0, 0)
}

pub fn nvme_identify(disk: &Disk, cns: u32, nsid: u32) -> io::Result<Vec<u8>> {
    let r = route(disk)?;
    if !r.nvme() {
        return Err(io::ErrorKind::Unsupported.into());
    }
    nvme_admin(&*imp::open(disk)?, r, 0x06, nsid, cns, 4096)
}

// ---------------------------------------------------------------- Linux

#[cfg(target_os = "linux")]
mod imp {
    use super::{Dir, Scsi};
    use crate::drives::Disk;
    use std::fs::File;
    use std::io;
    use std::os::fd::AsRawFd;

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

    pub struct Dev(File);

    pub fn open(disk: &Disk) -> io::Result<Box<dyn Scsi>> {
        Ok(Box::new(Dev(File::open(&disk.path).map_err(crate::rawio::denied)?)))
    }

    impl Scsi for Dev {
        fn cmd(&self, cdb: &[u8], dir: Dir, buf: &mut [u8]) -> io::Result<()> {
            let mut sense = [0u8; 32];
            let mut hdr = SgIoHdr {
                interface_id: b'S' as i32,
                dxfer_direction: match dir {
                    Dir::None => -1,
                    Dir::Out => -2,
                    Dir::In => -3,
                },
                cmd_len: cdb.len() as u8,
                mx_sb_len: sense.len() as u8,
                iovec_count: 0,
                dxfer_len: buf.len() as u32,
                dxferp: if buf.is_empty() { std::ptr::null_mut() } else { buf.as_mut_ptr() },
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
            if unsafe { libc::ioctl(self.0.as_raw_fd(), SG_IO as _, &mut hdr) } < 0 {
                return Err(crate::rawio::denied(io::Error::last_os_error()));
            }
            super::check(hdr.status, hdr.host_status != 0, &sense)
        }
    }

    /// The USB vendor ID of the device the disk hangs off, from sysfs.
    pub fn usb_vendor(disk: &Disk) -> Option<u16> {
        let mut p = std::fs::canonicalize(format!("/sys/block/{}", disk.name)).ok()?;
        while p.pop() {
            if let Ok(v) = std::fs::read_to_string(p.join("idVendor")) {
                return u16::from_str_radix(v.trim(), 16).ok();
            }
        }
        None
    }
}

// ---------------------------------------------------------------- Windows

#[cfg(windows)]
mod imp {
    use super::{Dir, Scsi};
    use crate::drives::Disk;
    use crate::win::Handle;
    use std::io;

    const IOCTL_SCSI_PASS_THROUGH: u32 = 0x0004_d004;
    // SCSI_PASS_THROUGH: field offsets and size for this pointer width.
    #[cfg(target_pointer_width = "64")]
    const LAYOUT: (usize, usize, usize, usize) = (24, 32, 36, 56); // DataBufferOffset, SenseInfoOffset, Cdb, size
    #[cfg(target_pointer_width = "32")]
    const LAYOUT: (usize, usize, usize, usize) = (20, 24, 28, 44);
    const SENSE: usize = 32;

    pub struct Dev(Handle);

    pub fn open(disk: &Disk) -> io::Result<Box<dyn Scsi>> {
        Ok(Box::new(Dev(Handle::open_rw(&disk.path).map_err(crate::rawio::denied)?)))
    }

    impl Scsi for Dev {
        fn cmd(&self, cdb: &[u8], dir: Dir, buf: &mut [u8]) -> io::Result<()> {
            let (data_off_at, sense_off_at, cdb_at, size) = LAYOUT;
            let data_at = (size + SENSE).next_multiple_of(8);
            let mut q = vec![0u8; data_at + buf.len()];
            q[0..2].copy_from_slice(&(size as u16).to_le_bytes()); // Length
            q[6] = cdb.len() as u8; // CdbLength
            q[7] = SENSE as u8; // SenseInfoLength
            q[8] = match dir {
                Dir::Out => 0,
                Dir::In => 1,
                Dir::None => 2,
            }; // DataIn
            q[12..16].copy_from_slice(&(buf.len() as u32).to_le_bytes()); // DataTransferLength
            q[16..20].copy_from_slice(&10u32.to_le_bytes()); // TimeOutValue, seconds
            q[data_off_at..data_off_at + 4].copy_from_slice(&(data_at as u32).to_le_bytes());
            q[sense_off_at..sense_off_at + 4].copy_from_slice(&(size as u32).to_le_bytes());
            q[cdb_at..cdb_at + cdb.len()].copy_from_slice(cdb);
            if dir == Dir::Out {
                q[data_at..].copy_from_slice(buf);
            }
            let out = self.0.ioctl(IOCTL_SCSI_PASS_THROUGH, &q, q.len())?;
            if out.len() < data_at {
                return Err(io::Error::other(crate::t!("short reply from the USB bridge")));
            }
            super::check(out[2], false, &out[size..size + SENSE])?;
            if dir == Dir::In {
                let n = buf.len().min(out.len() - data_at);
                buf[..n].copy_from_slice(&out[data_at..data_at + n]);
            }
            Ok(())
        }
    }

    /// Windows does not say which USB chip a disk is behind without the
    /// device tree; every route is tried instead.
    pub fn usb_vendor(_: &Disk) -> Option<u16> {
        None
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod imp {
    use super::Scsi;
    use crate::drives::Disk;
    use std::io;
    pub fn open(_: &Disk) -> io::Result<Box<dyn Scsi>> {
        Err(io::ErrorKind::Unsupported.into())
    }
    pub fn usb_vendor(_: &Disk) -> Option<u16> {
        None
    }
}

/// A SCSI status and its sense data: CHECK CONDITION with a real error is
/// an error; "recovered" and "no sense" (SAT's ATA status return) are not.
#[cfg_attr(not(any(target_os = "linux", windows)), allow(dead_code))]
fn check(status: u8, transport_error: bool, sense: &[u8]) -> io::Result<()> {
    if transport_error {
        return Err(io::Error::other(crate::t!("the USB bridge did not answer")));
    }
    if status == 0 {
        return Ok(());
    }
    let key = if sense.first().is_some_and(|s| s & 0x7f >= 0x72) { sense.get(1) } else { sense.get(2) }.map_or(0, |k| k & 0x0f);
    match key {
        0x00 | 0x01 if status == 0x02 => Ok(()),
        0x05 => Err(io::Error::new(io::ErrorKind::Unsupported, crate::t!("the USB bridge does not support this command"))),
        _ => Err(io::Error::other(crate::tf!("SCSI status 0x{status:02x}, sense key 0x{key:x}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// A simulated bridge: answers the commands of one route with stored
    /// Identify / log data and rejects the rest, recording what it got.
    struct Bridge {
        route: Route,
        identify: Vec<u8>,
        log: Vec<u8>,
        sent: RefCell<Vec<Vec<u8>>>,
        jm_cmd: RefCell<Vec<u8>>,
        /// Answers SAT-16 Identify with this, and refuses SAT SMART.
        fake_ata: Option<Vec<u8>>,
    }

    fn reject() -> io::Error {
        io::Error::new(io::ErrorKind::Unsupported, "illegal request")
    }

    impl Scsi for Bridge {
        fn cmd(&self, cdb: &[u8], dir: Dir, buf: &mut [u8]) -> io::Result<()> {
            self.sent.borrow_mut().push(cdb.to_vec());
            let fill = |buf: &mut [u8], src: &[u8]| {
                let n = buf.len().min(src.len());
                buf[..n].copy_from_slice(&src[..n]);
            };
            if let Some(f) = &self.fake_ata
                && cdb[0] == 0x85
            {
                if cdb[14] == 0xec {
                    fill(buf, f);
                    return Ok(());
                }
                return Err(reject());
            }
            match (self.route, cdb[0], cdb.len()) {
                (Route::Sat16, 0x85, 16) if cdb[14] == 0xec => fill(buf, &self.identify),
                (Route::Sat16, 0x85, 16) if cdb[14] == 0xb0 && cdb[4] == 0xd0 => fill(buf, &self.log),
                (Route::Sat12, 0xa1, 12) if cdb[9] == 0xec && cdb[1] & 0x80 == 0 => fill(buf, &self.identify),
                (Route::JMicron, 0xa1, 12) if cdb[1] & 0x80 != 0 => {
                    let len = (cdb[3] as usize) << 16 | (cdb[4] as usize) << 8 | cdb[5] as usize;
                    assert_eq!(len, buf.len());
                    match cdb[1] & 0x0f {
                        0x0 => {
                            assert_eq!(dir, Dir::Out);
                            *self.jm_cmd.borrow_mut() = buf.to_vec();
                        }
                        0x2 => {
                            let c = self.jm_cmd.borrow();
                            let src = if c[8] == 0x06 { &self.identify } else { &self.log };
                            fill(buf, src);
                        }
                        0xf => {
                            buf[..4].copy_from_slice(&JMICRON_SIGNATURE.to_le_bytes());
                        }
                        _ => return Err(reject()),
                    }
                }
                (Route::ASMedia, 0xe6, 16) => fill(buf, if cdb[1] == 0x06 { &self.identify } else { &self.log }),
                (Route::Realtek, 0xe4, 16) => {
                    assert_eq!(buf.len(), cdb[1] as usize | (cdb[2] as usize) << 8);
                    fill(buf, if cdb[3] == 0x06 { &self.identify } else { &self.log })
                }
                _ => return Err(reject()),
            }
            Ok(())
        }
    }

    fn nvme_identify_data() -> Vec<u8> {
        let mut b = vec![0u8; 4096];
        b[0..2].copy_from_slice(&0x144du16.to_le_bytes());
        b[4..24].copy_from_slice(b"S4EWNX0R123456      ");
        b[24..64].copy_from_slice(b"Samsung SSD 970 EVO Plus 1TB            ");
        b[64..72].copy_from_slice(b"2B2QEXM7");
        b[516..520].copy_from_slice(&1u32.to_le_bytes());
        b
    }

    fn ata_identify_data() -> Vec<u8> {
        let mut b = vec![0u8; 512];
        // Model, byte-swapped in pairs as ATA stores it.
        let m = b"WDC WD40EFRX-68N32N0                    ";
        for i in 0..20 {
            b[54 + 2 * i] = m[2 * i + 1];
            b[54 + 2 * i + 1] = m[2 * i];
        }
        b
    }

    fn bridge(route: Route) -> Bridge {
        let (identify, log) = if route.nvme() {
            let mut log = vec![0u8; 512];
            log[1..3].copy_from_slice(&(273u16 + 41).to_le_bytes()); // 41 °C
            (nvme_identify_data(), log)
        } else {
            (ata_identify_data(), vec![0x10u8; 512])
        };
        Bridge { route, identify, log, sent: Default::default(), jm_cmd: Default::default(), fake_ata: None }
    }

    #[test]
    fn each_bridge_is_found_and_reads_its_drive() {
        for r in [Route::Sat16, Route::Sat12, Route::JMicron, Route::ASMedia, Route::Realtek] {
            let b = bridge(r);
            assert_eq!(probe(&b, &order(None)).unwrap(), r);
            if r.nvme() {
                let log = nvme_admin(&b, r, 0x02, 0xffff_ffff, ((512 / 4 - 1) << 16) | 0x02, 512).unwrap();
                assert_eq!(crate::smart::parse_nvme(&log).temperature_c, Some(41), "{r:?}");
                let id = nvme_admin(&b, r, 0x06, 0, 1, 4096).unwrap();
                assert!(crate::identity::parse_nvme_controller(&id).is_some());
            } else {
                assert!(ata_identify_ok(&ata_in(&b, r, 0xec, 0, 0, 0).unwrap()));
            }
        }
    }

    #[test]
    fn jmicron_command_block_layout() {
        let b = bridge(Route::JMicron);
        nvme_admin(&b, Route::JMicron, 0x02, 0xffff_ffff, 0x007f_0002, 512).unwrap();
        let c = b.jm_cmd.borrow();
        assert_eq!(&c[0..4], b"NVME");
        assert_eq!(c[8], 0x02);
        assert_eq!(&c[12..16], &[0xff; 4]);
        assert_eq!(&c[48..52], &0x007f_0002u32.to_le_bytes());
        let sent = b.sent.borrow();
        assert_eq!(sent.iter().map(|c| c[1]).collect::<Vec<_>>(), vec![0x80, 0x82, 0x8f]);
        assert_eq!(&sent[1][3..6], &[0, 2, 0], "data length 512, big-endian");
    }

    #[test]
    fn asmedia_and_realtek_place_cdw10() {
        let b = bridge(Route::ASMedia);
        nvme_admin(&b, Route::ASMedia, 0x02, 0xffff_ffff, 0x007f_0002, 512).unwrap();
        assert_eq!(b.sent.borrow()[0][..8], [0xe6, 0x02, 0, 0x02, 0, 0, 0x00, 0x7f]);
        let b = bridge(Route::Realtek);
        nvme_admin(&b, Route::Realtek, 0x06, 0, 1, 4096).unwrap();
        assert_eq!(b.sent.borrow()[0][..5], [0xe4, 0x00, 0x10, 0x06, 0x01]);
        // Log pages are clamped to 512 bytes.
        nvme_admin(&b, Route::Realtek, 0x02, 0xffff_ffff, 0x00ff_0002, 1024).unwrap();
        assert_eq!(b.sent.borrow()[1][1..3], [0x00, 0x02]);
    }

    #[test]
    fn a_flash_drive_passing_nothing_is_reported_plainly() {
        struct Nothing;
        impl Scsi for Nothing {
            fn cmd(&self, _: &[u8], _: Dir, _: &mut [u8]) -> io::Result<()> {
                Err(reject())
            }
        }
        let e = probe(&Nothing, &order(None)).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::Unsupported);
    }

    #[test]
    fn vendor_order() {
        assert_eq!(order(Some(REALTEK))[0], Route::Realtek);
        assert_eq!(order(Some(ASMEDIA))[0], Route::ASMedia);
        // A rebranded enclosure (ASUS's own USB ID) still gets every route.
        assert_eq!(order(Some(0x0b05)).len(), 5);
        assert_eq!(*order(None).last().unwrap(), Route::JMicron);
    }

    #[test]
    fn an_nvme_bridge_faking_a_sata_drive_is_read_as_nvme() {
        // Like an ASUS TUF A1 (Realtek inside): SAT Identify answers with a
        // made-up ATA drive, SAT SMART does not; the Realtek command works.
        let mut b = bridge(Route::Realtek);
        b.fake_ata = Some(ata_identify_data());
        assert_eq!(probe(&b, &order(Some(0x0b05))).unwrap(), Route::Realtek);
        let walked = walk(&b, &order(Some(0x0b05)), false);
        assert!(matches!(walked[0], (Route::Sat16, Answer::IdentifyOnly(_))));
        assert!(matches!(walked.iter().find(|(r, _)| *r == Route::Realtek), Some((_, Answer::Full(m))) if m.starts_with("Samsung")));
    }

    #[test]
    fn jmicron_is_not_sent_to_a_bridge_that_takes_sat12() {
        let mut b = bridge(Route::Realtek);
        b.route = Route::Sat12; // answers SAT-12 Identify, no SMART
        let walked = walk(&b, &order(None), false);
        assert!(matches!(walked.last(), Some((Route::JMicron, Answer::Skipped))));
        assert!(!b.sent.borrow().iter().any(|c| c[0] == 0xa1 && c[1] & 0x80 != 0));
    }

    #[test]
    fn sense_checks() {
        assert!(check(0, false, &[]).is_ok());
        let mut fixed = [0u8; 18];
        fixed[0] = 0x70;
        fixed[2] = 0x05;
        assert_eq!(check(2, false, &fixed).unwrap_err().kind(), io::ErrorKind::Unsupported);
        fixed[2] = 0x01;
        assert!(check(2, false, &fixed).is_ok());
        assert!(check(0, true, &[]).is_err());
    }
}
