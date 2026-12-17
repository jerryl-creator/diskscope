//! What the interface receives: plain data from `disksight-core`.

use disksight_core::{drives, i18n, smart};
use serde::Serialize;

#[derive(Serialize, Clone)]
pub struct Partition {
    pub name: String,
    pub path: String,
    pub start: u64,
    pub size: u64,
    pub fs: Option<String>,
    pub mount: Option<String>,
    pub fs_total: Option<u64>,
    pub fs_free: Option<u64>,
}

#[derive(Serialize, Clone)]
pub struct Drive {
    pub name: String,
    pub path: String,
    pub model: String,
    pub serial: Option<String>,
    /// "NVMe SSD", "SSD", "HDD" or "Disk", in the current language.
    pub kind: &'static str,
    pub bus: &'static str,
    pub size: u64,
    pub logical_sector: u32,
    pub physical_sector: u32,
    pub removable: bool,
    pub is_system: bool,
    pub partitions: Vec<Partition>,
}

impl From<&drives::Disk> for Drive {
    fn from(d: &drives::Disk) -> Self {
        Drive {
            name: d.name.clone(),
            path: d.path.clone(),
            model: d.model.clone(),
            serial: d.serial.clone(),
            kind: d.kind(),
            bus: d.bus.label(),
            size: d.size,
            logical_sector: d.logical_sector,
            physical_sector: d.physical_sector,
            removable: d.removable,
            is_system: d.is_system,
            partitions: d
                .partitions
                .iter()
                .map(|p| Partition {
                    name: p.name.clone(),
                    path: p.path.clone(),
                    start: p.start,
                    size: p.size,
                    fs: p.fs.clone(),
                    mount: p.mount.clone(),
                    fs_total: p.fs_total,
                    fs_free: p.fs_free,
                })
                .collect(),
        }
    }
}

#[derive(Serialize, Clone)]
pub struct Health {
    /// "good", "warning" or "failing".
    pub status: &'static str,
    /// The status in the current language.
    pub status_text: &'static str,
    pub notes: Vec<String>,
    pub temperature_c: Option<i64>,
    pub power_on_hours: Option<u64>,
    pub life_used: Option<u32>,
    pub written: Option<u64>,
    pub spare: Option<u32>,
    pub facts: Vec<(&'static str, String)>,
    pub attributes: Vec<Attribute>,
}

#[derive(Serialize, Clone)]
pub struct Attribute {
    pub id: u8,
    pub name: &'static str,
    pub current: u8,
    pub worst: u8,
    pub threshold: Option<u8>,
    pub raw: u64,
    pub failing: bool,
    /// An error counter that should stay at zero.
    pub watch: bool,
}

impl From<&smart::Health> for Health {
    fn from(h: &smart::Health) -> Self {
        Health {
            status: match h.status {
                smart::Status::Good => "good",
                smart::Status::Warning => "warning",
                smart::Status::Failing => "failing",
            },
            status_text: h.status.text(),
            notes: h.notes.clone(),
            temperature_c: h.temperature_c,
            power_on_hours: h.power_on_hours,
            life_used: h.life_used,
            written: h.written,
            spare: h.spare,
            facts: h.facts.iter().map(|(k, v)| (i18n::tr(k), v.clone())).collect(),
            attributes: h
                .attributes
                .iter()
                .map(|a| Attribute {
                    id: a.id,
                    name: i18n::tr(a.name),
                    current: a.current,
                    worst: a.worst,
                    threshold: a.threshold,
                    raw: a.raw,
                    failing: a.failing,
                    watch: a.watch,
                })
                .collect(),
        }
    }
}
