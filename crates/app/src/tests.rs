//! The Tests page: read-only surface scan, speed test, and fill & verify.
//! The last two only write their own test files on a mounted drive and
//! delete them; each re-checks its plan here before it starts.

use crate::jobs::Jobs;
use disksight_core::bench::{self, Bench};
use disksight_core::drives::Disk;
use disksight_core::smart::Status;
use disksight_core::surface::{self, Scan};
use disksight_core::units::{self, human};
use disksight_core::verify::{self, Verify};
use disksight_core::{i18n, tf};
use serde::Serialize;
use std::path::Path;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};

pub const SIZES: [u64; 4] = [256 << 20, 1 << 30, 4 << 30, 16 << 30];

pub fn fmt_dur(s: u64) -> String {
    if s >= 3600 { format!("{}h{:02}m", s / 3600, s % 3600 / 60) } else { format!("{}m{:02}s", s / 60, s % 60) }
}

#[derive(Default)]
pub struct Tests {
    surface: Mutex<Option<Arc<Scan>>>,
    bench: Mutex<Option<Arc<Bench>>>,
    verify: Mutex<Option<Arc<Verify>>>,
}

/// A mounted volume to test on.
#[derive(Serialize)]
pub struct Vol {
    label: String,
    path: String,
    disk: String,
}

/// Mounted volumes, removable drives first, then other drives, then the
/// system drive; boot / EFI partitions are left out.
pub fn volumes(disks: &[Disk]) -> Vec<Vol> {
    let mut v = Vec::new();
    for d in disks {
        for p in &d.partitions {
            let Some(m) = p.mount.clone().filter(|m| m != "[swap]" && !m.starts_with("/boot") && m != "/efi") else { continue };
            let free = p.fs_free.map_or(String::new(), |f| tf!(" · {} free", human(f)));
            let tag = if d.removable { "removable, " } else { "" };
            let key = (!d.removable, d.is_system, std::cmp::Reverse(p.fs_free.unwrap_or(0)));
            let label = format!("{m}  ({tag}{}, {}{free})", d.model, p.fs.clone().unwrap_or_default());
            v.push((key, Vol { label, path: verify::test_dir_for(Path::new(&m)).display().to_string(), disk: d.name.clone() }));
        }
    }
    v.sort_by_key(|x| x.0);
    v.into_iter().map(|x| x.1).collect()
}

/// A dry run: what would happen, and whether it may start.
#[derive(Serialize)]
pub struct PlanView {
    ok: bool,
    text: String,
}

/// Worst cell in each of `n` equal slices of `len` cells, and the number
/// of cells per slice.
fn buckets(len: usize, n: usize, worst: impl Fn(usize, usize) -> u8) -> (Vec<u8>, usize) {
    let per = len.div_ceil(n.max(1)).max(1);
    ((0..len.div_ceil(per)).map(|k| worst(k * per, (k + 1) * per)).collect(), per)
}

impl Tests {
    /// Finished results, for the diagnostics report.
    pub fn extras(&self) -> Vec<disksight_core::report::Extra> {
        use disksight_core::report::Extra;
        let mut out = Vec::new();
        if let Some(s) = self.surface.lock().unwrap().clone().filter(|s| s.is_finished()) {
            let bad = s.bad.lock().unwrap();
            let mut lines = vec![tf!("{}: {} of {} read in {}, {} block(s) with read errors, {} slow (>200 ms)",
                s.disk_name,
                human(s.done.load(Relaxed)),
                human(s.total),
                fmt_dur(s.elapsed().as_secs()),
                s.count(surface::Cell::Error),
                s.count(surface::Cell::VerySlow)
            )];
            if !bad.is_empty() {
                let list: Vec<String> = bad.iter().take(50).map(u64::to_string).collect();
                lines.push(tf!("Unreadable LBAs ({}): {}", bad.len(), list.join(", ")));
            }
            out.push(Extra { title: i18n::tr("Surface scan").into(), lines });
        }
        if let Some(b) = self.bench.lock().unwrap().clone().filter(|b| b.is_finished() && !b.rows.lock().unwrap().is_empty()) {
            out.push(Extra { title: i18n::tr("Speed test").into(), lines: b.summary() });
        }
        if let Some(v) = self.verify.lock().unwrap().clone().filter(|v| v.is_finished()) {
            out.push(Extra { title: i18n::tr("Fill & verify").into(), lines: vec![v.plan.dir.display().to_string(), v.verdict().text] });
        }
        out
    }
}

// ------------------------------------------------------------ surface

#[derive(Serialize)]
pub struct SurfaceView {
    disk: String,
    finished: bool,
    /// "running", "stopped", "clean" or "errors".
    state: &'static str,
    state_text: String,
    line: String,
    fraction: f64,
    error: Option<String>,
    cells: Vec<u8>,
    square: String,
    /// (label, count) per kind, without "not read".
    legend: Vec<(&'static str, u64)>,
    bad_count: usize,
    bad_first: Vec<u64>,
}

impl Tests {
    pub fn surface_start(&self, jobs: &Jobs, disk: &Disk) -> Result<(), String> {
        let mut cur = self.surface.lock().unwrap();
        if cur.as_ref().is_some_and(|s| !s.is_finished()) {
            return Err(i18n::tr("A surface scan is already running.").into());
        }
        let s = surface::start(disk);
        let (a, b) = (s.clone(), s.clone());
        let name = disk.name.clone();
        let job = jobs.add_live(
            "GRID_FOUR",
            Box::new(move || tf!("Surface scan · {}", name)),
            "tests/surface",
            Some(Box::new(move || Some(a.fraction()))),
        );
        // The job ends when the scan does.
        std::thread::spawn(move || {
            while !b.is_finished() {
                std::thread::sleep(std::time::Duration::from_millis(300));
            }
            drop(job);
        });
        *cur = Some(s);
        Ok(())
    }

    pub fn surface_stop(&self) {
        if let Some(s) = &*self.surface.lock().unwrap() {
            s.stop();
        }
    }

    pub fn surface_status(&self, squares: usize) -> Option<SurfaceView> {
        let s = self.surface.lock().unwrap().clone()?;
        let bad = s.count(surface::Cell::Error);
        let (state, state_text) = if !s.is_finished() {
            ("running", i18n::tr("Scanning…").to_string())
        } else if s.fraction() < 1.0 {
            ("stopped", i18n::tr("Stopped").to_string())
        } else if bad == 0 {
            ("clean", i18n::tr("Done — no read errors").to_string())
        } else {
            ("errors", tf!("Done — {bad} block(s) with read errors"))
        };
        let eta = s.eta().map_or(String::new(), |d| tf!(" · {} left", fmt_dur(d.as_secs())));
        let line = tf!(
            "{} of {} · {}/s · {}",
            human(s.done.load(Relaxed)),
            human(s.total),
            human(s.speed() as u64),
            format!("{}{eta}", fmt_dur(s.elapsed().as_secs()))
        );
        let (cells, per) = buckets(s.chunks(), squares, |a, b| s.worst(a, b) as u8);
        let list = s.bad.lock().unwrap();
        Some(SurfaceView {
            disk: s.disk_name.clone(),
            finished: s.is_finished(),
            state,
            state_text,
            line,
            fraction: s.fraction(),
            error: s.error.lock().unwrap().clone(),
            cells,
            square: tf!("1 square ≈ {}", human(per as u64 * surface::CHUNK)),
            legend: surface::Cell::ALL[1..].iter().map(|c| (c.label(), s.count(*c))).collect(),
            bad_count: list.len(),
            bad_first: list.iter().take(20).copied().collect(),
        })
    }

    // ------------------------------------------------------------ speed

    pub fn bench_plan(dir: &str, size: usize) -> PlanView {
        let p = bench::plan(Path::new(dir), SIZES[size.min(3)]);
        PlanView { ok: p.ok(), text: p.describe() }
    }

    pub fn bench_start(&self, jobs: &Jobs, dir: &str, size: usize) -> Result<(), String> {
        let mut cur = self.bench.lock().unwrap();
        if cur.as_ref().is_some_and(|b| !b.is_finished()) {
            return Err(i18n::tr("A speed test is already running.").into());
        }
        let plan = bench::plan(Path::new(dir), SIZES[size.min(3)]);
        if !plan.ok() {
            return Err(plan.problems.join("\n"));
        }
        let b = bench::start(plan);
        let (a, c, d) = (b.clone(), b.clone(), b.clone());
        let job = jobs.add_live(
            "LIGHTNING",
            Box::new(move || tf!("Speed test · {}", i18n::tr_any(c.phase()))),
            "tests/speed",
            Some(Box::new(move || Some(a.fraction() as f64))),
        );
        std::thread::spawn(move || {
            while !d.is_finished() {
                std::thread::sleep(std::time::Duration::from_millis(300));
            }
            drop(job);
        });
        *cur = Some(b);
        Ok(())
    }

    pub fn bench_stop(&self) {
        if let Some(b) = &*self.bench.lock().unwrap() {
            b.stop();
        }
    }

    pub fn bench_status(&self) -> Option<BenchView> {
        let b = self.bench.lock().unwrap().clone()?;
        let curve = b.curve.lock().unwrap().clone();
        let mut drop_note = None;
        if curve.len() >= 3 {
            let low = curve.iter().copied().fold(f64::MAX, f64::min);
            let first = curve[..3].iter().sum::<f64>() / 3.0;
            if low < first * 0.5 {
                drop_note = Some(tf!("Speed dropped from about {}/s to {}/s: the drive's fast write cache filled up. That is normal for many SSDs and USB sticks.", human(first as u64), human(low as u64)));
            }
        }
        let top = curve.iter().copied().fold(1.0, f64::max) * 1.1;
        Some(BenchView {
            finished: b.is_finished(),
            phase: i18n::tr_any(b.phase()).to_string(),
            fraction: b.fraction() as f64,
            error: b.error.lock().unwrap().clone(),
            cached: b.is_finished() && !b.uncached.load(Relaxed),
            rows: b
                .rows
                .lock()
                .unwrap()
                .iter()
                .map(|r| BenchRow {
                    name: i18n::tr_any(r.name).to_string(),
                    write: r.name.contains("write"),
                    speed: r.speed,
                    speed_text: format!("{}/s", human(r.speed as u64)),
                    extra: match (r.iops, r.latency_us) {
                        (Some(i), Some(l)) => tf!("{i:.0} IOPS · {l:.0} µs"),
                        _ => String::new(),
                    },
                })
                .collect(),
            curve_top: format!("{}/s", human(top as u64)),
            curve: curve.iter().map(|s| s / top).collect(),
            drop_note,
        })
    }

    // ------------------------------------------------------------ verify

    fn verify_plan_of(dir: &str, amount: &str, disk: Option<&str>, health: Option<Status>) -> Result<verify::Plan, String> {
        let amount = if amount.trim().is_empty() {
            None
        } else {
            Some(units::parse(amount).ok_or_else(|| i18n::tr("Amount not understood (try 8G or 500M).").to_string())?)
        };
        let disks = disksight_core::drives::list().unwrap_or_default();
        let health = disk.and(health);
        Ok(verify::plan(Path::new(dir), amount, &disks, health))
    }

    pub fn verify_plan(dir: &str, amount: &str, disk: Option<&str>, health: Option<Status>) -> PlanView {
        match Self::verify_plan_of(dir, amount, disk, health) {
            Ok(p) => PlanView { ok: p.ok(), text: p.describe() },
            Err(e) => PlanView { ok: false, text: e },
        }
    }

    pub fn verify_start(&self, jobs: &Jobs, dir: &str, amount: &str, disk: Option<&str>, health: Option<Status>, keep: bool) -> Result<(), String> {
        let mut cur = self.verify.lock().unwrap();
        if cur.as_ref().is_some_and(|v| !v.is_finished()) {
            return Err(i18n::tr("Fill & verify is already running.").into());
        }
        let plan = Self::verify_plan_of(dir, amount, disk, health)?;
        if !plan.ok() {
            return Err(plan.problems.join("\n"));
        }
        let v = verify::start(plan, keep);
        let (a, d) = (v.clone(), v.clone());
        let job = jobs.add("SHIELD_CHECK", i18n::tr("Fill & verify"), "tests/verify", Some(Box::new(move || Some(a.fraction() as f64))));
        std::thread::spawn(move || {
            while !d.is_finished() {
                std::thread::sleep(std::time::Duration::from_millis(300));
            }
            drop(job);
        });
        *cur = Some(v);
        Ok(())
    }

    pub fn verify_stop(&self) {
        if let Some(v) = &*self.verify.lock().unwrap() {
            v.stop();
        }
    }

    pub fn verify_status(&self, squares: usize) -> Option<VerifyView> {
        let v = self.verify.lock().unwrap().clone()?;
        let done = v.is_finished();
        let ws = v.write_speed.lock().unwrap().map_or(String::new(), |s| tf!(" · write {}/s", human(s as u64)));
        let rs = v.read_speed.lock().unwrap().map_or(String::new(), |s| tf!(" · read {}/s", human(s as u64)));
        let speeds = format!("{ws}{rs}");
        let line = tf!("{} written · {} checked{speeds} · {}", human(v.written.load(Relaxed)), human(v.checked.load(Relaxed)), fmt_dur(v.elapsed_secs()));
        let (cells, per) = buckets(v.map.len(), squares, |a, b| v.worst(a, b) as u8);
        let (verdict, level) = if done {
            let t = v.verdict().text;
            let level = if t.starts_with("PASSED") {
                "good"
            } else if t.starts_with("Stopped") {
                "warning"
            } else {
                "failing"
            };
            (Some(t), level)
        } else {
            (None, "")
        };
        Some(VerifyView {
            finished: done,
            phase: i18n::tr_any(v.phase()).to_string(),
            line,
            fraction: v.fraction() as f64,
            error: v.error.lock().unwrap().clone(),
            cells,
            square: tf!("1 square ≈ {}", human(per as u64 * (1 << 20))),
            legend: [verify::Cell::Written, verify::Cell::Ok, verify::Cell::Corrupt, verify::Cell::Unreadable]
                .iter()
                .map(|c| (*c as u8, i18n::tr_any(c.label()).to_string()))
                .collect(),
            verdict,
            level,
            kept: v.keep_files.then(|| tf!("Test files kept in {}", v.plan.folder.display())),
        })
    }
}

#[derive(Serialize)]
pub struct BenchRow {
    name: String,
    write: bool,
    speed: f64,
    speed_text: String,
    extra: String,
}

#[derive(Serialize)]
pub struct BenchView {
    finished: bool,
    phase: String,
    fraction: f64,
    error: Option<String>,
    /// Finished, and the filesystem would not bypass the cache.
    cached: bool,
    rows: Vec<BenchRow>,
    /// Sequential write speed over the file, 0..=1 of `curve_top`.
    curve: Vec<f64>,
    curve_top: String,
    drop_note: Option<String>,
}

#[derive(Serialize)]
pub struct VerifyView {
    finished: bool,
    phase: String,
    line: String,
    fraction: f64,
    error: Option<String>,
    cells: Vec<u8>,
    square: String,
    legend: Vec<(u8, String)>,
    verdict: Option<String>,
    /// "good", "warning" or "failing" once finished.
    level: &'static str,
    kept: Option<String>,
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn buckets_keep_the_worst() {
        let v = [0u8, 1, 5, 2, 2, 0, 3];
        let (cells, per) = buckets(v.len(), 3, |a, b| v[a..b.min(v.len())].iter().copied().max().unwrap_or(0));
        assert_eq!(per, 3);
        assert_eq!(cells, vec![5, 2, 3]);
    }

    #[test]
    fn durations() {
        assert_eq!(fmt_dur(75), "1m15s");
        assert_eq!(fmt_dur(3720), "1h02m");
    }

    /// A small fill & verify in a folder under target/ (on a real
    /// filesystem; RAM disks are refused): plans, refuses nonsense amounts
    /// and a failing drive, runs, passes and removes its files.
    #[test]
    fn verify_runs_in_a_scratch_folder() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/verify-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let d = dir.display().to_string();
        if disksight_core::rawio::is_ram_fs(&dir) {
            assert!(!Tests::verify_plan(&d, "16M", None, None).ok);
            std::fs::remove_dir_all(&dir).unwrap();
            return;
        }
        assert!(!Tests::verify_plan(&d, "lots", None, None).ok);
        assert!(!Tests::verify_plan(&d, "16M", Some("x"), Some(Status::Failing)).ok);
        let p = Tests::verify_plan(&d, "16M", None, None);
        assert!(p.ok, "{}", p.text);
        let t = Tests::default();
        let jobs = Jobs::default();
        assert!(t.verify_start(&jobs, &d, "16M", Some("x"), Some(Status::Failing), false).is_err());
        t.verify_start(&jobs, &d, "16M", None, None, false).unwrap();
        let v = loop {
            let v = t.verify_status(10).unwrap();
            if v.finished {
                break v;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        };
        assert_eq!(v.level, "good", "{:?} {:?}", v.verdict, v.error);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "test files left behind");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
