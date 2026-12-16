//! What a drive says about itself: firmware, TRIM, link speed, rotation
//! rate, write cache, namespaces, power states and endurance.
//!
//! Sources, most detailed first:
//! * NVMe Identify Controller / Namespace, or ATA IDENTIFY DEVICE (admin);
//! * Linux sysfs / Windows storage properties (works without admin);
//! * the [`Disk`] listing itself.
//!
//! Everything here is read-only.

use crate::drives::{Bus, Disk};
use crate::rawio::{text, u16_le, u32_le, u64_le};
use crate::smart::Health;
use crate::units::human;

#[derive(Debug, Clone, Default)]
pub struct Section {
    pub title: &'static str,
    pub facts: Vec<(String, String)>,
}

impl Section {
    fn new(title: &'static str) -> Section {
        Section { title, facts: Vec::new() }
    }
    fn add(&mut self, k: &str, v: impl Into<String>) {
        let v = v.into();
        if !v.is_empty() {
            self.facts.push((k.to_string(), v));
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Identity {
    pub firmware: Option<String>,
    /// TRIM / Deallocate support (or, on Windows, whether the OS sends it).
    pub trim: Option<bool>,
    pub sections: Vec<Section>,
    /// Things worth knowing (TRIM and recovery, endurance, missing data).
    pub notes: Vec<String>,
}

// ------------------------------------------------------------------ NVMe

#[derive(Debug, Clone, PartialEq)]
pub struct PowerState {
    pub max_watts: f64,
    pub operational: bool,
    pub entry_us: u32,
    pub exit_us: u32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct NvmeController {
    pub vendor: u16,
    pub serial: Option<String>,
    pub model: Option<String>,
    pub firmware: Option<String>,
    /// e.g. "1.4"
    pub version: Option<String>,
    pub namespaces: u32,
    pub capacity: u128,
    pub dsm: bool,
    pub write_zeroes: bool,
    pub volatile_cache: bool,
    pub warn_temp_c: Option<i64>,
    pub crit_temp_c: Option<i64>,
    /// Largest transfer, in bytes (None = unlimited).
    pub max_transfer: Option<u64>,
    pub firmware_slots: u8,
    pub format_nvm: bool,
    pub self_test: bool,
    pub namespace_mgmt: bool,
    pub sanitize: Vec<&'static str>,
    pub power_states: Vec<PowerState>,
}

pub fn parse_nvme_controller(b: &[u8]) -> Option<NvmeController> {
    if b.len() < 4096 || b.iter().all(|&x| x == 0) {
        return None;
    }
    // Some storage drivers (seen with an OEM laptop's driver stack) answer
    // the query with something that is not Identify Controller data. Real
    // data has at least one namespace (NN) and a readable model name.
    let model_ok = b[24..64].iter().all(|&c| (0x20..0x7F).contains(&c)) && b[24..64].iter().filter(|c| c.is_ascii_alphanumeric()).count() >= 3;
    if u32_le(b, 516) == 0 || !model_ok {
        return None;
    }
    let ver = u32_le(b, 80);
    let kelvin = |v: u16| (v > 0).then(|| v as i64 - 273);
    let mdts = b[77];
    let oacs = u16_le(b, 256);
    let oncs = u16_le(b, 520);
    let sanicap = u32_le(b, 328);
    let mut sanitize = Vec::new();
    for (bit, name) in [(0, crate::t!("crypto erase")), (1, crate::t!("block erase")), (2, "overwrite")] {
        if sanicap & (1 << bit) != 0 {
            sanitize.push(name);
        }
    }
    let npss = b[263] as usize + 1;
    let power_states = (0..npss.min(32))
        .map(|i| {
            let d = &b[2048 + 32 * i..2048 + 32 * (i + 1)];
            let mp = u16_le(d, 0) as f64;
            let scale = if d[3] & 1 != 0 { 0.0001 } else { 0.01 };
            PowerState {
                max_watts: mp * scale,
                operational: d[3] & 2 == 0,
                entry_us: u32_le(d, 4),
                exit_us: u32_le(d, 8),
            }
        })
        .collect();
    Some(NvmeController {
        vendor: u16_le(b, 0),
        serial: text(&b[4..24]),
        model: text(&b[24..64]),
        firmware: text(&b[64..72]),
        version: (ver != 0).then(|| format!("{}.{}", ver >> 16, (ver >> 8) & 0xff)),
        namespaces: u32_le(b, 516),
        capacity: u64_le(b, 280) as u128 | ((u64_le(b, 288) as u128) << 64),
        dsm: oncs & (1 << 2) != 0,
        write_zeroes: oncs & (1 << 3) != 0,
        volatile_cache: b[525] & 1 != 0,
        warn_temp_c: kelvin(u16_le(b, 266)),
        crit_temp_c: kelvin(u16_le(b, 268)),
        // In units of the minimum page size (assume 4 KiB).
        max_transfer: (mdts != 0 && mdts < 32).then(|| 4096u64 << mdts),
        firmware_slots: (b[260] >> 1) & 7,
        format_nvm: oacs & (1 << 1) != 0,
        self_test: oacs & (1 << 4) != 0,
        namespace_mgmt: oacs & (1 << 3) != 0,
        sanitize,
        power_states,
    })
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct NvmeNamespace {
    pub size_blocks: u64,
    pub used_blocks: u64,
    /// (block size, metadata bytes, relative performance 0 = best)
    pub formats: Vec<(u64, u16, u8)>,
    pub current: usize,
}

pub fn parse_nvme_namespace(b: &[u8]) -> Option<NvmeNamespace> {
    if b.len() < 4096 || u64_le(b, 0) == 0 {
        return None;
    }
    let n = b[25] as usize + 1;
    let formats = (0..n.min(64))
        .map(|i| {
            let o = 128 + 4 * i;
            let ds = b[o + 2];
            (if (9..32).contains(&ds) { 1u64 << ds } else { 0 }, u16_le(b, o), b[o + 3] & 3)
        })
        .collect();
    Some(NvmeNamespace {
        size_blocks: u64_le(b, 0),
        used_blocks: u64_le(b, 16),
        formats,
        current: (b[26] & 0x0f) as usize,
    })
}

// ------------------------------------------------------------------ ATA

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AtaIdentity {
    pub model: Option<String>,
    pub serial: Option<String>,
    pub firmware: Option<String>,
    pub sectors: u64,
    /// `Some(0)` = solid state; otherwise revolutions per minute.
    pub rpm: Option<u16>,
    pub trim: bool,
    pub trim_zeroes: bool,
    pub write_cache: Option<bool>,
    pub read_ahead: Option<bool>,
    pub smart: Option<bool>,
    pub ncq_depth: Option<u8>,
    /// Highest supported and current SATA generation (1, 2, 3).
    pub sata_max: Option<u8>,
    pub sata_now: Option<u8>,
    pub logical: u32,
    pub physical: u32,
    pub security: Option<&'static str>,
    pub form_factor: Option<&'static str>,
    pub ata_version: Option<u8>,
}

/// ATA strings store two characters per word, high byte first.
fn ata_string(b: &[u8], first_word: usize, words: usize) -> Option<String> {
    let mut out = Vec::with_capacity(words * 2);
    for w in first_word..first_word + words {
        out.push(*b.get(2 * w + 1)?);
        out.push(*b.get(2 * w)?);
    }
    text(&out)
}

pub fn parse_ata_identify(b: &[u8]) -> Option<AtaIdentity> {
    if b.len() < 512 || b.iter().all(|&x| x == 0) {
        return None;
    }
    let w = |i: usize| u16_le(b, 2 * i);
    let valid = |v: u16| v != 0 && v != 0xffff;
    let lba48 = w(83) & (1 << 10) != 0;
    let sectors = if lba48 {
        w(100) as u64 | (w(101) as u64) << 16 | (w(102) as u64) << 32 | (w(103) as u64) << 48
    } else {
        w(60) as u64 | (w(61) as u64) << 16
    };
    let rpm = match w(217) {
        1 => Some(0),
        r @ 0x0401..=0xfffe => Some(r),
        _ => None,
    };
    let sata = w(76);
    let (sata_max, sata_now) = if valid(sata) {
        let max = (1..=3u8).rev().find(|g| sata & (1 << g) != 0);
        let now = match (w(77) >> 1) & 7 {
            g @ 1..=3 => Some(g as u8),
            _ => None,
        };
        (max, now)
    } else {
        (None, None)
    };
    let w106 = w(106);
    let logical = if w106 & 0xc000 == 0x4000 && w106 & (1 << 12) != 0 {
        // Words to bytes; nonsense values (a damaged or odd drive) fall back to 512.
        (w(117) as u32 | (w(118) as u32) << 16).checked_mul(2).filter(|&v| v >= 512).unwrap_or(512)
    } else {
        512
    };
    let physical = if w106 & 0xc000 == 0x4000 && w106 & (1 << 13) != 0 {
        u32::try_from((logical as u64) << (w106 & 0x0f)).unwrap_or(logical)
    } else {
        logical
    };
    let sec = w(128);
    let security = (sec & 1 != 0).then_some(if sec & 4 != 0 {
        "locked"
    } else if sec & 8 != 0 {
        "frozen"
    } else if sec & 2 != 0 {
        crate::t!("enabled (password set)")
    } else {
        crate::t!("supported, not enabled")
    });
    let form_factor = match w(168) & 0x0f {
        1 => Some("5.25\""),
        2 => Some("3.5\""),
        3 => Some("2.5\""),
        4 => Some("1.8\""),
        5 => Some(crate::t!("smaller than 1.8\"")),
        6 => Some("mSATA"),
        7 => Some("M.2"),
        _ => None,
    };
    let feat = |sup_word: usize, en_word: usize, bit: u16| {
        valid(w(sup_word)).then(|| w(sup_word) & (1 << bit) != 0 && w(en_word) & (1 << bit) != 0)
    };
    let major = w(80);
    Some(AtaIdentity {
        model: ata_string(b, 27, 20),
        serial: ata_string(b, 10, 10),
        firmware: ata_string(b, 23, 4),
        sectors,
        rpm,
        trim: w(169) & 1 != 0,
        trim_zeroes: w(69) & (1 << 14) != 0 && w(69) & (1 << 5) != 0,
        write_cache: feat(82, 85, 5),
        read_ahead: feat(82, 85, 6),
        smart: feat(82, 85, 0),
        ncq_depth: (valid(sata) && sata & (1 << 8) != 0).then(|| (w(75) & 0x1f) as u8 + 1),
        sata_max,
        sata_now,
        logical,
        physical,
        security,
        form_factor,
        ata_version: valid(major).then(|| (4..15u8).rev().find(|v| major & (1 << v) != 0)).flatten(),
    })
}

fn sata_speed(generation: u8) -> &'static str {
    match generation {
        1 => crate::t!("SATA 1.5 Gb/s"),
        2 => crate::t!("SATA 3 Gb/s"),
        _ => crate::t!("SATA 6 Gb/s"),
    }
}

fn yes(b: bool) -> &'static str {
    if b { crate::t!("Yes") } else { crate::t!("No") }
}

// ------------------------------------------------------------------ assembly

/// Reads everything available about `disk`. Never fails: missing pieces
/// become notes.
pub fn read(disk: &Disk, health: Option<&Health>) -> Identity {
    let mut id = Identity::default();
    let mut basics = Section::new(crate::t!("Drive"));
    basics.add(crate::t!("Model"), disk.model.clone());
    if let Some(s) = &disk.serial {
        basics.add(crate::t!("Serial"), s.clone());
    }
    basics.add(crate::t!("Type"), disk.kind());
    basics.add(crate::t!("Connection"), disk.bus.label());
    basics.add(crate::t!("Capacity"), crate::tf!("{} ({} bytes)", human(disk.size), disk.size));
    basics.add(crate::t!("Sectors"), crate::tf!("{} B logical · {} B physical", disk.logical_sector, disk.physical_sector));
    if disk.removable {
        basics.add(crate::t!("Removable"), crate::t!("Yes"));
    }
    let os = platform_facts(disk);
    let mut features = Section::new(crate::t!("Features"));
    let mut link = Section::new(crate::t!("Connection"));
    for (sec, k, v) in &os.facts {
        match *sec {
            "link" => link.add(k, v.clone()),
            _ => features.add(k, v.clone()),
        }
    }
    id.firmware = os.firmware.clone();
    id.trim = os.trim;

    let mut extra: Vec<Section> = Vec::new();
    let mut detailed = false;
    // A USB enclosure: whichever kind of drive its bridge lets us reach.
    let usb = (disk.bus == Bus::Usb).then(|| crate::usbsmart::route(disk));
    match &usb {
        Some(Ok(r)) => link.add(crate::t!("Pass-through"), r.label().to_string()),
        Some(Err(e)) => id.notes.push(crate::smart::unsupported(disk, std::io::Error::new(e.kind(), e.to_string())).to_string()),
        None => {}
    }
    let nvme = disk.bus == Bus::Nvme || matches!(usb, Some(Ok(r)) if r.nvme());
    let ata = match &usb {
        Some(r) => matches!(r, Ok(r) if !r.nvme()),
        None => matches!(disk.bus, Bus::Sata | Bus::Scsi | Bus::Other),
    };
    if nvme {
        match crate::smart::nvme_identify(disk, 1, 0) {
            Ok(raw) => {
                if let Some(c) = parse_nvme_controller(&raw) {
                    detailed = true;
                    nvme_sections(disk, &c, &mut id, &mut basics, &mut features, &mut extra);
                } else {
                    id.notes.push(crate::t!("The drive's controller details did not come through this storage driver correctly, so they are not shown (common with Intel RST / VMD drivers). SMART is not affected.").into());
                }
            }
            Err(e) => id.notes.push(crate::tf!("Detailed NVMe data unavailable: {e}")),
        }
    } else if ata {
        match crate::smart::ata_identify(disk) {
            Ok(raw) => {
                if let Some(a) = parse_ata_identify(&raw) {
                    detailed = true;
                    ata_sections(&a, &mut id, &mut basics, &mut features, &mut link);
                }
            }
            Err(e) => id.notes.push(crate::tf!("Detailed ATA data unavailable: {e}")),
        }
    }
    if let Some(f) = &id.firmware
        && !basics.facts.iter().any(|(k, _)| k == "Firmware")
    {
        basics.add(crate::t!("Firmware"), f.clone());
    }

    id.sections.push(basics);
    if !link.facts.is_empty() {
        id.sections.push(link);
    }
    if !features.facts.is_empty() {
        id.sections.push(features);
    }
    if let Some(h) = health
        && let Some(w) = wear_section(disk, h)
    {
        id.sections.push(w);
    }
    id.sections.extend(extra);

    let ssd = nvme || disk.rotational == Some(false);
    if ssd && id.trim == Some(true) {
        id.notes.push(
            crate::t!("TRIM is supported: when files are deleted, the drive erases their blocks soon after. \
             Deleted files on this drive are usually not recoverable.")
                .into(),
        );
    }
    if !detailed && crate::is_elevated() == Some(false) && !id.notes.iter().any(|n| n.contains(crate::elevate_hint())) {
        id.notes.push(crate::tf!("Some details need admin rights ({}).", crate::elevate_hint()));
    }
    id
}

fn nvme_sections(disk: &Disk, c: &NvmeController, id: &mut Identity, basics: &mut Section, features: &mut Section, extra: &mut Vec<Section>) {
    if let Some(f) = &c.firmware {
        id.firmware = Some(f.clone());
        basics.add(crate::t!("Firmware"), f.clone());
    }
    if let Some(v) = &c.version {
        basics.add(crate::t!("NVMe version"), v.clone());
    }
    if c.vendor != 0 {
        basics.add(crate::t!("PCI vendor"), format!("{:04X}{}", c.vendor, pci_vendor(c.vendor).map_or(String::new(), |n| format!(" ({n})"))));
    }
    if c.capacity > 0 {
        basics.add(crate::t!("Raw capacity"), human(c.capacity.min(u64::MAX as u128) as u64));
    }
    // Windows only sends TRIM to drives that support it.
    id.trim = Some(c.dsm || id.trim == Some(true));
    features.add(crate::t!("TRIM (Deallocate)"), yes(c.dsm));
    features.add(crate::t!("Write Zeroes"), yes(c.write_zeroes));
    features.add(crate::t!("Volatile write cache"), if c.volatile_cache { crate::t!("Present") } else { crate::t!("None") });
    features.add(crate::t!("Self-test"), yes(c.self_test));
    features.add(crate::t!("Format NVM"), yes(c.format_nvm));
    features.add(crate::t!("Sanitize"), if c.sanitize.is_empty() { crate::t!("No").to_string() } else { c.sanitize.join(", ") });
    features.add(crate::t!("Firmware slots"), c.firmware_slots.to_string());
    if let Some(m) = c.max_transfer {
        features.add(crate::t!("Max transfer"), human(m));
    }
    if let Some(t) = c.warn_temp_c {
        features.add(crate::t!("Warning temperature"), format!("{t} °C"));
    }
    if let Some(t) = c.crit_temp_c {
        features.add(crate::t!("Critical temperature"), format!("{t} °C"));
    }

    let mut ns = Section::new(crate::t!("Namespaces"));
    ns.add(crate::t!("Supported"), c.namespaces.to_string());
    if let Ok(raw) = crate::smart::nvme_identify(disk, 0, 1)
        && let Some(n) = parse_nvme_namespace(&raw)
    {
        let bs = n.formats.get(n.current).map_or(512, |f| f.0.max(512));
        ns.add(crate::t!("Namespace 1 size"), human(n.size_blocks * bs));
        ns.add(crate::t!("Namespace 1 in use"), human(n.used_blocks * bs));
        let list: Vec<String> = n
            .formats
            .iter()
            .enumerate()
            .filter(|(_, f)| f.0 > 0)
            .map(|(i, f)| {
                let perf = ["best", "better", "good", "degraded"][f.2 as usize];
                let meta = if f.1 > 0 { crate::tf!(" + {} B meta", f.1) } else { String::new() };
                format!("{}{} B{meta} ({perf}){}", if i == n.current { "▸ " } else { "" }, f.0, if i == n.current { crate::t!(" — current") } else { "" })
            })
            .collect();
        ns.add(crate::t!("Block formats"), list.join(" · "));
    }
    extra.push(ns);

    if !c.power_states.is_empty() {
        let mut ps = Section::new(crate::t!("Power states"));
        for (i, p) in c.power_states.iter().enumerate() {
            ps.add(
                &format!("PS{i}"),
                crate::tf!("{:.2} W{} · entry {} µs · exit {} µs",
                    p.max_watts,
                    if p.operational { "" } else { crate::t!(" (idle, non-operational)") },
                    p.entry_us,
                    p.exit_us
                ),
            );
        }
        extra.push(ps);
    }
}

fn ata_sections(a: &AtaIdentity, id: &mut Identity, basics: &mut Section, features: &mut Section, link: &mut Section) {
    if let Some(f) = &a.firmware {
        id.firmware = Some(f.clone());
        basics.add(crate::t!("Firmware"), f.clone());
    }
    match a.rpm {
        Some(0) => basics.add(crate::t!("Media"), crate::t!("Solid state")),
        Some(r) => basics.add(crate::t!("Rotation rate"), crate::tf!("{r} rpm")),
        None => {}
    }
    if let Some(f) = a.form_factor {
        basics.add(crate::t!("Form factor"), f);
    }
    if let Some(v) = a.ata_version {
        basics.add(crate::t!("ATA standard"), format!("ATA/ATAPI-{v}"));
    }
    if a.rpm == Some(0) || a.trim {
        id.trim = Some(a.trim);
        features.add("TRIM", if a.trim && a.trim_zeroes { crate::t!("Yes (reads zeros after TRIM)").into() } else { yes(a.trim).to_string() });
    }
    if let Some(w) = a.write_cache {
        features.add(crate::t!("Write cache"), if w { crate::t!("Enabled") } else { crate::t!("Disabled") });
    }
    if let Some(r) = a.read_ahead {
        features.add(crate::t!("Read look-ahead"), if r { crate::t!("Enabled") } else { crate::t!("Disabled") });
    }
    if let Some(s) = a.smart {
        features.add("SMART", if s { crate::t!("Enabled") } else { crate::t!("Disabled") });
    }
    if let Some(q) = a.ncq_depth {
        features.add(crate::t!("NCQ queue depth"), q.to_string());
    }
    if let Some(s) = a.security {
        features.add(crate::t!("ATA security"), s);
    }
    if let Some(m) = a.sata_max {
        link.add(crate::t!("Interface"), crate::tf!("up to {}", sata_speed(m)));
    }
    if let Some(n) = a.sata_now {
        link.add(crate::t!("Current speed"), sata_speed(n));
        if a.sata_max.is_some_and(|m| n < m) {
            id.notes.push(crate::tf!("The link runs at {} although the drive supports {}: check the cable or port.",
                sata_speed(n),
                sata_speed(a.sata_max.unwrap())
            ));
        }
    }
}

/// Endurance from SMART: life used, data written and a projection.
fn wear_section(disk: &Disk, h: &Health) -> Option<Section> {
    let ssd = disk.bus == Bus::Nvme || disk.rotational == Some(false);
    let mut s = Section::new(crate::t!("Endurance"));
    if let Some(u) = h.life_used.filter(|_| ssd) {
        s.add(crate::t!("Rated life used"), format!("{u}%"));
    }
    if let Some(w) = h.written {
        s.add(crate::t!("Data written"), human(w));
        if let Some(hours) = h.power_on_hours.filter(|&x| x > 24) {
            s.add(crate::t!("Average writes"), format!("{}/day", human(w / (hours / 24).max(1))));
        }
        if let Some(u) = h.life_used.filter(|&u| ssd && (1..100).contains(&u)) {
            // Rated endurance implied by what has been written so far.
            let rated = w as f64 * 100.0 / u as f64;
            s.add(crate::t!("Implied rated endurance"), format!("≈ {}", human(rated as u64)));
            if let Some(hours) = h.power_on_hours.filter(|&x| x > 24 * 30) {
                let years = hours as f64 * (100 - u) as f64 / u as f64 / 24.0 / 365.0;
                s.add(crate::t!("At this rate, life left"), if years > 50.0 { crate::t!("more than 50 years").into() } else { crate::tf!("≈ {years:.0} years") });
            }
        }
    }
    (!s.facts.is_empty()).then_some(s)
}

fn pci_vendor(v: u16) -> Option<&'static str> {
    Some(match v {
        0x144d => crate::t!("Samsung"),
        0x15b7 => crate::t!("Sandisk / WD"),
        0x1c5c => crate::t!("SK hynix"),
        0x1179 | 0x1e0f => crate::t!("Kioxia / Toshiba"),
        0x8086 => crate::t!("Intel"),
        0x1344 => crate::t!("Micron / Crucial"),
        0x126f => crate::t!("Silicon Motion"),
        0x1987 => crate::t!("Phison"),
        0x1cc1 => "ADATA",
        0x1d97 => crate::t!("Shenzhen Longsys (Lexar)"),
        0x2646 => crate::t!("Kingston"),
        0x1e4b => "MAXIO",
        0x1bb1 => crate::t!("Seagate"),
        0x106b => crate::t!("Apple"),
        0x1dbe => "INNOGRIT",
        0x10ec => crate::t!("Realtek"),
        _ => return None,
    })
}

// ------------------------------------------------------------------ OS facts

#[derive(Default)]
struct OsFacts {
    firmware: Option<String>,
    trim: Option<bool>,
    /// (section, key, value); section "link" or "features".
    facts: Vec<(&'static str, String, String)>,
}

#[cfg(target_os = "linux")]
fn platform_facts(disk: &Disk) -> OsFacts {
    use std::fs;
    let read = |p: &str| fs::read_to_string(p).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let sys = format!("/sys/block/{}", disk.name);
    let mut f = OsFacts {
        firmware: read(&format!("{sys}/device/firmware_rev")).or_else(|| read(&format!("{sys}/device/rev"))),
        ..Default::default()
    };
    if let Some(d) = read(&format!("{sys}/queue/discard_max_bytes")).and_then(|s| s.parse::<u64>().ok()) {
        f.trim = Some(d > 0);
        f.facts.push(("features", crate::t!("TRIM (kernel)").into(), if d > 0 { crate::t!("Supported").into() } else { crate::t!("Not supported").into() }));
    }
    if let Some(w) = read(&format!("{sys}/queue/write_cache")) {
        f.facts.push(("features", crate::t!("Write cache mode").into(), w));
    }
    if let Some(s) = read(&format!("{sys}/queue/scheduler")) {
        let active = s.split_whitespace().find(|x| x.starts_with('[')).map(|x| x.trim_matches(['[', ']']).to_string());
        if let Some(a) = active {
            f.facts.push(("features", crate::t!("I/O scheduler").into(), a));
        }
    }
    // NVMe: PCIe link of the controller.
    let pci = format!("{sys}/device/device");
    if let (Some(speed), Some(width)) = (read(&format!("{pci}/current_link_speed")), read(&format!("{pci}/current_link_width"))) {
        let max = read(&format!("{pci}/max_link_speed")).zip(read(&format!("{pci}/max_link_width")));
        f.facts.push(("link", crate::t!("PCIe link").into(), crate::tf!("x{width} at {speed}")));
        if let Some((ms, mw)) = max {
            f.facts.push(("link", crate::t!("PCIe maximum").into(), crate::tf!("x{mw} at {ms}")));
        }
    }
    let real = fs::canonicalize(&sys).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    // SATA: /sys/class/ata_link/linkN for the ataN port in the device path.
    if let Some(n) = real.split('/').find_map(|c| c.strip_prefix("ata").and_then(|n| n.parse::<u32>().ok()))
        && let Some(spd) = read(&format!("/sys/class/ata_link/link{n}/sata_spd")).filter(|s| s != "<unknown>")
    {
        f.facts.push(("link", crate::t!("SATA link").into(), spd));
    }
    // USB: the nearest parent device with a speed (Mbit/s).
    if disk.bus == Bus::Usb {
        let mut p = std::path::PathBuf::from(&real);
        while p.pop() {
            if let (Some(speed), Some(_)) = (read(&format!("{}/speed", p.display())), read(&format!("{}/idVendor", p.display()))) {
                let label = match speed.as_str() {
                    "480" => crate::t!("USB 2.0 (480 Mb/s)").to_string(),
                    "5000" => crate::t!("USB 3.x (5 Gb/s)").to_string(),
                    "10000" => crate::t!("USB 3.x (10 Gb/s)").to_string(),
                    "20000" => crate::t!("USB 3.2 (20 Gb/s)").to_string(),
                    s => crate::tf!("{s} Mb/s"),
                };
                f.facts.push(("link", crate::t!("USB link").into(), label));
                if let Some(prod) = read(&format!("{}/product", p.display())) {
                    f.facts.push(("link", crate::t!("USB bridge").into(), prod));
                }
                break;
            }
        }
    }
    f
}

#[cfg(windows)]
fn platform_facts(disk: &Disk) -> OsFacts {
    use crate::win::{self, Handle};
    let mut f = OsFacts::default();
    let Ok(h) = Handle::open_query(&disk.path) else { return f };
    // StorageDeviceProperty: product revision = firmware.
    if let Ok(desc) = win::storage_property(&h, 0)
        && desc.len() >= 24
    {
        f.firmware = win::cstr_at(&desc, win::u32_at(&desc, 20) as usize);
    }
    // StorageDeviceTrimProperty: whether Windows sends TRIM to this disk.
    if let Ok(b) = win::storage_property(&h, 8)
        && b.len() >= 9
    {
        f.trim = Some(b[8] != 0);
        f.facts.push(("features", crate::t!("TRIM (Windows)").into(), if b[8] != 0 { crate::t!("Enabled").into() } else { crate::t!("Not enabled").into() }));
    }
    // StorageDeviceWriteCacheProperty.
    if let Ok(b) = win::storage_property(&h, 4)
        && b.len() >= 16
    {
        let v = match win::u32_at(&b, 12) {
            1 => crate::t!("Disabled"),
            2 => crate::t!("Enabled"),
            _ => crate::t!("Unknown"),
        };
        f.facts.push(("features", crate::t!("Write cache").into(), v.into()));
    }
    f
}

#[cfg(not(any(target_os = "linux", windows)))]
fn platform_facts(_: &Disk) -> OsFacts {
    OsFacts::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put_str(b: &mut [u8], o: usize, s: &str, len: usize) {
        let mut v = s.as_bytes().to_vec();
        v.resize(len, b' ');
        b[o..o + len].copy_from_slice(&v);
    }

    #[test]
    fn nvme_controller_fields() {
        let mut b = vec![0u8; 4096];
        b[0..2].copy_from_slice(&0x144du16.to_le_bytes());
        put_str(&mut b, 4, "S4EVNX0N123456", 20);
        put_str(&mut b, 24, "Samsung SSD 970 EVO Plus 250GB", 40);
        put_str(&mut b, 64, "2B2QEXM7", 8);
        b[77] = 9; // MDTS: 4 KiB << 9 = 2 MiB
        b[80..84].copy_from_slice(&0x0001_0300u32.to_le_bytes());
        b[256] = 0b1_0010; // format NVM + self-test
        b[260] = 3 << 1; // 3 firmware slots
        b[263] = 1; // 2 power states
        b[266..268].copy_from_slice(&358u16.to_le_bytes());
        b[516] = 1;
        b[520] = 0b1100; // DSM + write zeroes
        b[525] = 1;
        b[2048..2050].copy_from_slice(&750u16.to_le_bytes()); // 7.5 W
        b[2048 + 32..2050 + 32].copy_from_slice(&30u16.to_le_bytes());
        b[2048 + 32 + 3] = 2; // non-operational
        let c = parse_nvme_controller(&b).unwrap();
        assert_eq!(c.model.as_deref(), Some("Samsung SSD 970 EVO Plus 250GB"));
        assert_eq!(c.firmware.as_deref(), Some("2B2QEXM7"));
        assert_eq!(c.version.as_deref(), Some("1.3"));
        assert!(c.dsm && c.write_zeroes && c.volatile_cache && c.self_test && c.format_nvm);
        assert_eq!(c.max_transfer, Some(2 << 20));
        assert_eq!(c.firmware_slots, 3);
        assert_eq!(c.warn_temp_c, Some(85));
        assert_eq!(c.power_states.len(), 2);
        assert!((c.power_states[0].max_watts - 7.5).abs() < 1e-9);
        assert!(!c.power_states[1].operational);
        assert!(parse_nvme_controller(&[0u8; 4096]).is_none());
    }

    /// What an OEM laptop's storage driver returned for Identify Controller:
    /// a vendor of 0x12B0, no namespaces and no readable model. Rejected,
    /// instead of showing "TRIM: No", "0 W" and friends.
    #[test]
    fn nvme_controller_garbage_is_rejected() {
        let mut b = vec![0u8; 4096];
        b[0..2].copy_from_slice(&0x12b0u16.to_le_bytes());
        b[24..64].iter_mut().enumerate().for_each(|(i, x)| *x = (i * 37 % 256) as u8);
        assert!(parse_nvme_controller(&b).is_none(), "garbage model text");
        put_str(&mut b, 24, "KINGSTON OM8PCP3512F-AB", 40);
        assert!(parse_nvme_controller(&b).is_none(), "zero namespaces");
        b[516] = 1;
        assert!(parse_nvme_controller(&b).is_some(), "plausible once NN and the model are sane");
    }

    #[test]
    fn nvme_namespace_formats() {
        let mut b = vec![0u8; 4096];
        b[0..8].copy_from_slice(&1000u64.to_le_bytes());
        b[16..24].copy_from_slice(&400u64.to_le_bytes());
        b[25] = 1; // two formats
        b[26] = 1; // current = 1
        b[128 + 2] = 9;
        b[128 + 3] = 2;
        b[132 + 2] = 12;
        let n = parse_nvme_namespace(&b).unwrap();
        assert_eq!(n.formats, vec![(512, 0, 2), (4096, 0, 0)]);
        assert_eq!(n.current, 1);
        assert_eq!(n.used_blocks, 400);
    }

    #[test]
    fn ata_identify_fields() {
        let mut b = vec![0u8; 512];
        let mut w = |i: usize, v: u16| b[2 * i..2 * i + 2].copy_from_slice(&v.to_le_bytes());
        w(76, 0b1110 | (1 << 8)); // SATA 1-3, NCQ
        w(75, 31);
        w(77, 2 << 1); // running at gen 2
        w(80, 1 << 10); // ATA-10 (ACS-3)
        w(82, 0b110_0001);
        w(85, 0b010_0001); // write cache on, look-ahead off, SMART on
        w(83, 1 << 10);
        w(100, 0x1000);
        w(169, 1);
        w(69, (1 << 14) | (1 << 5));
        w(217, 1);
        w(168, 3);
        w(106, 0x4000 | (1 << 13) | 3); // 8 logical per physical
        w(128, 0b1001); // supported, frozen
        // "Samsung SSD" byte-swapped: pairs ("aS","sm","nu","g ","SS","D ")
        let model = b"Samsung SSD 870 EVO 1TB";
        let mut padded = model.to_vec();
        padded.resize(40, b' ');
        for (k, pair) in padded.chunks(2).enumerate() {
            b[54 + 2 * k] = pair[1];
            b[54 + 2 * k + 1] = pair[0];
        }
        let a = parse_ata_identify(&b).unwrap();
        assert_eq!(a.model.as_deref(), Some("Samsung SSD 870 EVO 1TB"));
        assert_eq!(a.sectors, 0x1000);
        assert_eq!(a.rpm, Some(0));
        assert!(a.trim && a.trim_zeroes);
        assert_eq!(a.write_cache, Some(true));
        assert_eq!(a.read_ahead, Some(false));
        assert_eq!(a.smart, Some(true));
        assert_eq!(a.ncq_depth, Some(32));
        assert_eq!((a.sata_max, a.sata_now), (Some(3), Some(2)));
        assert_eq!((a.logical, a.physical), (512, 4096));
        assert_eq!(a.security, Some("frozen"));
        assert_eq!(a.form_factor, Some("2.5\""));
        assert_eq!(a.ata_version, Some(10));
    }

    #[test]
    fn wear_projection() {
        let disk = Disk {
            name: "nvme0n1".into(),
            path: String::new(),
            model: String::new(),
            serial: None,
            bus: Bus::Nvme,
            size: 1 << 40,
            logical_sector: 512,
            physical_sector: 512,
            rotational: Some(false),
            removable: false,
            is_system: false,
            partitions: vec![],
        };
        let mut log = vec![0u8; 512];
        log[5] = 10; // 10% used
        log[48..56].copy_from_slice(&(20_000_000u64).to_le_bytes()); // ≈ 10 TB
        log[128..136].copy_from_slice(&(24u64 * 365).to_le_bytes()); // 1 year
        let h = crate::smart::parse_nvme(&log);
        let s = wear_section(&disk, &h).unwrap();
        let get = |k: &str| s.facts.iter().find(|f| f.0 == k).map(|f| f.1.clone()).unwrap();
        assert_eq!(get("Rated life used"), "10%");
        assert_eq!(get("At this rate, life left"), "≈ 9 years");
        assert!(get("Implied rated endurance").starts_with("≈ "));
    }
}
