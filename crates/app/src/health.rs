//! The Health page beyond SMART: history and trends, the daily check,
//! drive details and the storage map.

use disksight_core::history::{self, Metric};
use disksight_core::layout::{self, RowKind};
use disksight_core::smart::Status;
use disksight_core::{autocheck, drives, i18n, identity, report, tf};
use serde::Serialize;

fn status(s: Status) -> &'static str {
    match s {
        Status::Good => "good",
        Status::Warning => "warning",
        Status::Failing => "failing",
    }
}

pub fn disk(name: &str) -> Result<drives::Disk, String> {
    drives::list()
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|d| d.name == name)
        .ok_or_else(|| i18n::tr("That drive is no longer connected.").to_string())
}

#[derive(Serialize)]
pub struct Alert {
    level: &'static str,
    text: String,
}

#[derive(Serialize)]
pub struct Series {
    label: &'static str,
    /// (Unix time, value, value as text).
    points: Vec<(u64, f64, String)>,
    /// Counters and sizes never go below zero.
    from_zero: bool,
    /// How to write a value: "°C", "%", "bytes" or "" (a count).
    unit: &'static str,
}

#[derive(Serialize)]
pub struct Reading {
    when: String,
    status: &'static str,
    status_text: &'static str,
    temp: Option<i64>,
    hours: Option<u64>,
}

#[derive(Serialize)]
pub struct History {
    summary: String,
    count: usize,
    alerts: Vec<Alert>,
    series: Vec<Series>,
    /// Newest first, at most 8.
    latest: Vec<Reading>,
    auto_on: bool,
    auto_text: String,
}

pub fn history(name: &str) -> Result<History, String> {
    let d = disk(name)?;
    let samples = history::read(&d);
    let alerts = history::alerts(&samples);
    let series = Metric::available(&samples)
        .into_iter()
        .map(|m| Series {
            label: m.label(),
            points: history::series(&samples, m).into_iter().map(|(t, v)| (t, v, m.format(v))).collect(),
            from_zero: !matches!(m, Metric::Temperature),
            unit: match m {
                Metric::Temperature => "°C",
                Metric::LifeUsed | Metric::Spare => "%",
                Metric::Written => "bytes",
                Metric::Counter(_) => "",
            },
        })
        .collect();
    Ok(History {
        summary: history::summary(&samples),
        count: samples.len(),
        alerts: alerts.into_iter().map(|a| Alert { level: status(a.level), text: a.text }).collect(),
        series,
        latest: samples
            .iter()
            .rev()
            .take(8)
            .map(|s| Reading { when: report::utc(s.t), status: status(s.status), status_text: s.status.text(), temp: s.temp, hours: s.hours })
            .collect(),
        auto_on: autocheck::installed(),
        auto_text: autocheck::describe(),
    })
}

/// Turns the daily background check on or off (needs admin).
pub fn set_auto(on: bool) -> Result<String, String> {
    let r = if on { autocheck::install() } else { autocheck::remove() };
    r.map(|()| if on { i18n::tr("Daily checks turned on.") } else { i18n::tr("Daily checks turned off.") }.to_string())
        .map_err(|e| e.to_string())
}

#[derive(Serialize)]
pub struct Section {
    title: &'static str,
    facts: Vec<(String, String)>,
}

#[derive(Serialize)]
pub struct Identity {
    notes: Vec<String>,
    sections: Vec<Section>,
}

pub fn identity(name: &str, health: Option<&disksight_core::smart::Health>) -> Result<Identity, String> {
    let d = disk(name)?;
    let id = identity::read(&d, health);
    Ok(Identity {
        notes: id.notes,
        sections: id
            .sections
            .into_iter()
            .map(|s| Section {
                title: i18n::tr(s.title),
                facts: s.facts.into_iter().map(|(k, v)| (i18n::tr_any(&k).to_string(), i18n::tr_any(&v).to_string())).collect(),
            })
            .collect(),
    })
}

#[derive(Serialize)]
pub struct Row {
    /// "partition", "free" or "whole".
    kind: &'static str,
    title: String,
    start: u64,
    size: u64,
    fs: String,
    label: Option<String>,
    mount: Option<String>,
    /// "mib", "physical" or "misaligned"; with its text.
    align: &'static str,
    align_text: &'static str,
    facts: Vec<String>,
    stack: Vec<String>,
    notes: Vec<String>,
}

#[derive(Serialize)]
pub struct Map {
    style: String,
    disk_id: Option<String>,
    size: u64,
    unallocated: u64,
    warnings: Vec<String>,
    detailed: bool,
    rows: Vec<Row>,
    /// Something looks missing or damaged.
    suspicious: bool,
}

pub fn storage_map(name: &str) -> Result<Map, String> {
    let d = disk(name)?;
    let m = layout::read(&d);
    let rows = m
        .rows
        .iter()
        .map(|r| {
            let fs = r.fs_label();
            let mut facts = vec![tf!("starts at {}", disksight_core::units::human(r.start))];
            if !r.type_label.is_empty() && r.kind == RowKind::Partition {
                facts.push(r.type_label.clone());
            }
            if !r.name.is_empty() && r.kind == RowKind::Partition && m.detailed {
                facts.push(tf!("name \"{}\"", r.name));
            }
            if let Some(id) = r.probe.as_ref().and_then(|x| x.id.clone()) {
                facts.push(tf!("ID {id}"));
            }
            if let Some(sz) = r.probe.as_ref().and_then(|x| x.size) {
                facts.push(tf!("filesystem size {}", disksight_core::units::human(sz)));
            }
            if let Some(g) = &r.guid {
                facts.push(tf!("GUID {g}"));
            }
            Row {
                kind: match r.kind {
                    RowKind::Partition => "partition",
                    RowKind::Free => "free",
                    RowKind::Whole => "whole",
                },
                title: match (r.kind, r.number) {
                    (RowKind::Free, _) => i18n::tr("Unallocated space").to_string(),
                    (RowKind::Whole, _) => i18n::tr("Whole disk").to_string(),
                    (_, Some(n)) => tf!("Partition {n}"),
                    _ => r.name.clone(),
                },
                start: r.start,
                size: r.size,
                fs,
                label: r.probe.as_ref().and_then(|x| x.label.clone()),
                mount: r.mount.clone(),
                align: match r.align {
                    layout::Align::MiB => "mib",
                    layout::Align::Physical => "physical",
                    layout::Align::Misaligned => "misaligned",
                },
                align_text: r.align.label(),
                facts,
                stack: r.stack.clone(),
                notes: r.notes.clone(),
            }
        })
        .collect();
    Ok(Map {
        suspicious: !m.warnings.is_empty() || m.rows.iter().any(|r| !r.notes.is_empty()) || m.unallocated() > 1 << 30 || m.style == "none",
        style: m.style.clone(),
        disk_id: m.disk_id.clone(),
        size: d.size,
        unallocated: m.unallocated(),
        warnings: m.warnings.clone(),
        detailed: m.detailed,
        rows,
    })
}
