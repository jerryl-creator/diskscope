//! Health history: one SMART reading per drive at a time, kept on disk so
//! slow changes become visible. A single reading says "3 reallocated
//! sectors"; the history says "0 a month ago, 3 last week, 40 today",
//! which is the early warning of a failing drive.
//!
//! Each drive has a text file in `~/.local/share/diskscope/history`
//! (`%LOCALAPPDATA%\diskscope\history` on Windows), one reading per line
//! as tab-separated `key=value` pairs. A reading is added when SMART is
//! read, at most once an hour unless a counter or the status changed.

use crate::drives::Disk;
use crate::smart::{COUNTERS, Health, Status};
use std::io;
use std::path::{Path, PathBuf};

/// Readings kept per drive (about a year of hourly ones); older ones are dropped.
const KEEP: usize = 10_000;
/// Minimum time between two readings that differ only in temperature or hours.
const MIN_GAP: u64 = 3600;

#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    /// Unix time, seconds.
    pub t: u64,
    pub status: Status,
    pub temp: Option<i64>,
    pub hours: Option<u64>,
    pub life_used: Option<u32>,
    pub written: Option<u64>,
    pub spare: Option<u32>,
    pub counters: Vec<(String, u64)>,
}

impl Sample {
    pub fn from_health(h: &Health, t: u64) -> Sample {
        Sample {
            t,
            status: h.status,
            temp: h.temperature_c,
            hours: h.power_on_hours,
            life_used: h.life_used,
            written: h.written,
            spare: h.spare,
            counters: h.counters.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
        }
    }

    pub fn counter(&self, name: &str) -> Option<u64> {
        self.counters.iter().find(|(k, _)| k == name).map(|(_, v)| *v)
    }

    fn to_line(&self) -> String {
        let mut f = vec![format!("t={}", self.t), format!("status={}", self.status.label())];
        let mut opt = |k: &str, v: Option<String>| {
            if let Some(v) = v {
                f.push(format!("{k}={v}"));
            }
        };
        opt("temp", self.temp.map(|v| v.to_string()));
        opt("hours", self.hours.map(|v| v.to_string()));
        opt("life", self.life_used.map(|v| v.to_string()));
        opt("written", self.written.map(|v| v.to_string()));
        opt("spare", self.spare.map(|v| v.to_string()));
        for (k, v) in &self.counters {
            f.push(format!("c:{}={v}", k.replace(['\t', '=', '\n'], " ")));
        }
        f.join("\t")
    }

    fn parse(line: &str) -> Option<Sample> {
        let mut s = Sample {
            t: 0,
            status: Status::Good,
            temp: None,
            hours: None,
            life_used: None,
            written: None,
            spare: None,
            counters: Vec::new(),
        };
        for field in line.split('\t') {
            let Some((k, v)) = field.split_once('=') else { continue };
            match k {
                "t" => s.t = v.parse().ok()?,
                "status" => {
                    s.status = match v {
                        "Warning" => Status::Warning,
                        "Failing" => Status::Failing,
                        _ => Status::Good,
                    }
                }
                "temp" => s.temp = v.parse().ok(),
                "hours" => s.hours = v.parse().ok(),
                "life" => s.life_used = v.parse().ok(),
                "written" => s.written = v.parse().ok(),
                "spare" => s.spare = v.parse().ok(),
                _ => {
                    if let (Some(name), Ok(n)) = (k.strip_prefix("c:"), v.parse()) {
                        s.counters.push((name.to_string(), n));
                    }
                }
            }
        }
        (s.t > 0).then_some(s)
    }

    /// Same status, counters, spare and wear: only time-like values moved.
    fn same_state(&self, o: &Sample) -> bool {
        self.status == o.status && self.counters == o.counters && self.spare == o.spare && self.life_used == o.life_used
    }
}

/// Folder holding the history files.
pub fn dir() -> PathBuf {
    crate::userdirs::data_dir().join("history")
}

/// History file of `disk`: by model and serial, so it follows the drive
/// when its name (`sdb`, `PhysicalDrive1`) changes between boots.
pub fn path_for(disk: &Disk) -> PathBuf {
    let id = match &disk.serial {
        Some(s) if !s.trim().is_empty() => format!("{} {}", disk.model, s.trim()),
        _ => format!("{} {}", disk.model, disk.name),
    };
    let safe: String = id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '.' { c } else { '_' })
        .collect();
    dir().join(format!("{}.log", safe.trim_matches('_')))
}

pub fn load(path: &Path) -> Vec<Sample> {
    std::fs::read_to_string(path)
        .map(|t| t.lines().filter_map(Sample::parse).collect())
        .unwrap_or_default()
}

/// Readings of `disk`, oldest first.
pub fn read(disk: &Disk) -> Vec<Sample> {
    load(&path_for(disk))
}

/// Reads SMART for `disk` and adds the reading to its history. Saving is
/// best effort: a read-only home must not hide the health data.
pub fn read_smart(disk: &Disk) -> io::Result<Health> {
    let h = crate::smart::read(disk)?;
    let _ = record(disk, &h);
    Ok(h)
}

/// Adds a reading for `disk` unless an equivalent one is less than an hour
/// old. Returns whether one was written.
pub fn record(disk: &Disk, health: &Health) -> io::Result<bool> {
    record_at(&path_for(disk), health, crate::report::now_unix())
}

pub fn record_at(path: &Path, health: &Health, now: u64) -> io::Result<bool> {
    let mut samples = load(path);
    let new = Sample::from_health(health, now);
    if let Some(last) = samples.last()
        && last.same_state(&new)
        && now.saturating_sub(last.t) < MIN_GAP
    {
        return Ok(false);
    }
    samples.push(new);
    let start = samples.len().saturating_sub(KEEP);
    let text: String = samples[start..].iter().map(|s| s.to_line() + "\n").collect();
    crate::userdirs::write(path, text.as_bytes())?;
    Ok(true)
}

/// Something in the history worth knowing.
#[derive(Debug, Clone, PartialEq)]
pub struct Alert {
    pub level: Status,
    pub text: String,
    /// What it is about ("Reallocated sectors", "spare", "wear",
    /// "temperature", "status"): stays the same while the numbers move,
    /// so a background check notifies once per problem.
    pub topic: String,
}

fn day(t: u64) -> String {
    crate::report::utc(t).split(' ').next().unwrap_or_default().to_string()
}

/// Trends across `samples` (oldest first): counters that rose, spare that
/// fell, wear that will run out soon, a worse status than before.
pub fn alerts(samples: &[Sample]) -> Vec<Alert> {
    let mut out = Vec::new();
    let (Some(first), Some(last)) = (samples.first(), samples.last()) else {
        return out;
    };
    if samples.len() < 2 {
        return out;
    }
    let week_ago = last.t.saturating_sub(7 * 86_400);
    for (name, medium) in COUNTERS {
        let Some(now) = last.counter(name) else { continue };
        let Some(then) = samples.iter().find_map(|s| s.counter(name)) else { continue };
        if now <= then || name == "Unsafe shutdowns" {
            continue;
        }
        let recent = samples
            .iter()
            .find(|s| s.t >= week_ago)
            .and_then(|s| s.counter(name))
            .map_or(0, |w| now.saturating_sub(w));
        let level = if medium && (now - then >= 10 || recent > 0) { Status::Failing } else { Status::Warning };
        let mut text = crate::tf!("{name} rose from {then} to {now} since {}", day(first.t), name = crate::i18n::tr_any(name));
        if recent > 0 {
            text.push_str(&crate::tf!(" (+{recent} in the last 7 days)"));
        }
        text.push_str(match name {
            "UDMA CRC errors" => crate::t!(": usually a loose or bad cable, not the drive. Reseat or replace the SATA cable."),
            "Error log entries" => crate::t!(": the drive logged errors; watch whether other counters follow."),
            _ => crate::t!(": the drive is losing sectors. Back up now and plan to replace it."),
        });
        out.push(Alert { level, text, topic: name.to_string() });
    }
    if let (Some(a), Some(b)) = (samples.iter().find_map(|s| s.spare), last.spare)
        && b + 5 <= a
    {
        out.push(Alert {
            topic: "spare".into(),
            level: if b < 20 { Status::Failing } else { Status::Warning },
            text: crate::tf!("Available spare fell from {a}% to {b}% since {}: the SSD is using up its reserve.", day(first.t)),
        });
    }
    // Wear rate, once readings span at least a month.
    if let (Some(w0), Some(w1)) = (samples.iter().find_map(|s| s.life_used.map(|w| (s.t, w))), last.life_used)
        && last.t >= w0.0 + 30 * 86_400
        && w1 > w0.1
        && w1 < 100
    {
        let per_year = (w1 - w0.1) as f64 * (365.0 * 86_400.0) / (last.t - w0.0) as f64;
        let years_left = (100 - w1) as f64 / per_year;
        if years_left < 2.0 {
            out.push(Alert {
                topic: "wear".into(),
                level: if years_left < 0.5 { Status::Failing } else { Status::Warning },
                text: crate::tf!("Wear is rising about {per_year:.0}% a year ({}% used now): rated endurance runs out in about {}.",
                    w1,
                    if years_left < 1.0 { crate::tf!("{:.0} months", years_left * 12.0) } else { crate::tf!("{years_left:.1} years") }
                ),
            });
        }
    }
    if let Some(hot) = samples.iter().filter(|s| s.t >= last.t.saturating_sub(30 * 86_400)).filter_map(|s| s.temp).max()
        && hot >= 70
    {
        out.push(Alert {
            topic: "temperature".into(),
            level: Status::Warning,
            text: crate::tf!("Reached {hot} °C in the last 30 days: check the airflow or add a heatsink."),
        });
    }
    if last.status > first.status {
        out.push(Alert {
            topic: "status".into(),
            level: last.status,
            text: crate::tf!("SMART status went from {} to {} since {}.", first.status.text(), last.status.text(), day(first.t)),
        });
    }
    out.sort_by_key(|a| std::cmp::Reverse(a.level));
    out
}

/// One line about the history for summaries: "12 readings since 2026-11-02".
pub fn summary(samples: &[Sample]) -> String {
    match (samples.first(), samples.len()) {
        (None, _) => crate::t!("No readings yet. One is saved each time health is read (at most hourly).").into(),
        (Some(f), 1) => crate::tf!("1 reading, from {}. Trends show from the second one on.", day(f.t)),
        (Some(f), n) => crate::tf!("{n} readings since {}", day(f.t)),
    }
}

/// A value to chart over time.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Metric {
    Temperature,
    LifeUsed,
    Spare,
    Written,
    Counter(&'static str),
}

impl Metric {
    pub fn label(self) -> &'static str {
        match self {
            Metric::Temperature => crate::t!("Temperature"),
            Metric::LifeUsed => crate::t!("Life used"),
            Metric::Spare => crate::t!("Available spare"),
            Metric::Written => crate::t!("Data written"),
            Metric::Counter(n) => n,
        }
    }

    pub fn value(self, s: &Sample) -> Option<f64> {
        match self {
            Metric::Temperature => s.temp.map(|v| v as f64),
            Metric::LifeUsed => s.life_used.map(f64::from),
            Metric::Spare => s.spare.map(f64::from),
            Metric::Written => s.written.map(|v| v as f64),
            Metric::Counter(n) => s.counter(n).map(|v| v as f64),
        }
    }

    pub fn format(self, v: f64) -> String {
        match self {
            Metric::Temperature => format!("{v:.0} °C"),
            Metric::LifeUsed | Metric::Spare => format!("{v:.0}%"),
            Metric::Written => crate::units::human(v as u64),
            Metric::Counter(_) => format!("{v:.0}"),
        }
    }

    /// The metrics `samples` have values for, most useful first.
    pub fn available(samples: &[Sample]) -> Vec<Metric> {
        let mut m: Vec<Metric> = [Metric::Temperature, Metric::LifeUsed, Metric::Spare, Metric::Written]
            .into_iter()
            .filter(|m| samples.iter().any(|s| m.value(s).is_some()))
            .collect();
        for (name, _) in COUNTERS {
            if samples.iter().any(|s| s.counter(name).is_some()) {
                m.push(Metric::Counter(name));
            }
        }
        m
    }
}

/// (time, value) points of `metric`.
pub fn series(samples: &[Sample], metric: Metric) -> Vec<(u64, f64)> {
    samples.iter().filter_map(|s| metric.value(s).map(|v| (s.t, v))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn health(realloc: u64, temp: i64) -> Health {
        Health {
            status: Status::Good,
            notes: Vec::new(),
            temperature_c: Some(temp),
            power_on_hours: Some(100),
            facts: Vec::new(),
            attributes: Vec::new(),
            life_used: Some(3),
            written: Some(1 << 40),
            counters: vec![("Reallocated sectors", realloc), ("UDMA CRC errors", 0)],
            spare: None,
        }
    }

    fn path(name: &str) -> PathBuf {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/ptest");
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(format!("history-{name}-{}.log", std::process::id()));
        let _ = std::fs::remove_file(&p);
        p
    }

    #[test]
    fn records_at_most_hourly_unless_something_changes() {
        let p = path("gap");
        let t = 1_800_000_000;
        assert!(record_at(&p, &health(0, 40), t).unwrap());
        assert!(!record_at(&p, &health(0, 45), t + 600).unwrap(), "only the temperature moved");
        assert!(record_at(&p, &health(2, 45), t + 700).unwrap(), "a counter moved");
        assert!(record_at(&p, &health(2, 41), t + 700 + MIN_GAP).unwrap(), "an hour passed");
        let s = load(&p);
        assert_eq!(s.len(), 3);
        assert_eq!(s[1].counter("Reallocated sectors"), Some(2));
        assert_eq!(s[0], Sample::parse(&s[0].to_line()).unwrap(), "lines round-trip");
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn rising_counters_and_heat_raise_alerts() {
        let day = 86_400;
        let t0 = 1_800_000_000;
        let mk = |t: u64, r: u64, crc: u64, temp: i64| Sample {
            counters: vec![("Reallocated sectors".into(), r), ("UDMA CRC errors".into(), crc)],
            ..Sample::from_health(&health(r, temp), t)
        };
        let calm = [mk(t0, 0, 0, 40), mk(t0 + 20 * day, 0, 0, 41)];
        assert!(alerts(&calm).is_empty());

        let bad = [mk(t0, 0, 0, 40), mk(t0 + 20 * day, 4, 0, 41), mk(t0 + 25 * day, 30, 3, 72)];
        let a = alerts(&bad);
        let texts: Vec<&str> = a.iter().map(|a| a.text.as_str()).collect();
        assert_eq!(a[0].level, Status::Failing, "{texts:?}");
        assert!(texts[0].starts_with("Reallocated sectors rose from 0 to 30"), "{texts:?}");
        assert!(texts[0].contains("+26 in the last 7 days"), "{texts:?}");
        assert!(texts.iter().any(|t| t.starts_with("UDMA CRC errors") && t.contains("cable")));
        assert!(texts.iter().any(|t| t.contains("72 °C")));
    }

    #[test]
    fn wear_rate_projects_end_of_life() {
        let day = 86_400;
        let t0 = 1_800_000_000;
        let mk = |t: u64, w: u32| Sample { life_used: Some(w), ..Sample::from_health(&health(0, 40), t) };
        // 10% in 60 days: about 61% a year, 80% used -> about 4 months left.
        let a = alerts(&[mk(t0, 70), mk(t0 + 60 * day, 80)]);
        assert_eq!(a.len(), 1, "{a:?}");
        assert_eq!(a[0].level, Status::Failing);
        assert!(a[0].text.contains("months"), "{}", a[0].text);
        // Slow wear: nothing to say.
        assert!(alerts(&[mk(t0, 5), mk(t0 + 300 * day, 6)]).is_empty());
    }
}
