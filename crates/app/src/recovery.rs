//! The Recovery page, part 1: the assistant, disk imaging, the
//! lost-partition scan and the diagnostics report. Imaging and the scan
//! only read the source; restoring partitions is handed to the Partitions
//! page as a dry run (see `parts::Parts::queue`).

use crate::jobs::Jobs;
use crate::tests::fmt_dur;
use disksight_core::assistant::{self, Situation, Tool};
use disksight_core::drives::{self, Disk};
use disksight_core::imaging::{self, St};
use disksight_core::lost::{self, FoundBy};
use disksight_core::partition::{Style, Target};
use disksight_core::report::{self, Extra};
use disksight_core::smart::{Health, Status};
use disksight_core::task::Task;
use disksight_core::units::human;
use disksight_core::{i18n, tf};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};

/// Waits for `done` in the background, then ends the job.
pub fn end_when(job: crate::jobs::Handle, done: impl Fn() -> bool + Send + 'static) {
    std::thread::spawn(move || {
        while !done() {
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
        drop(job);
    });
}

#[derive(Default)]
pub struct Recovery {
    img: Mutex<Option<Arc<imaging::Job>>>,
    img_plan: Mutex<Option<(u64, imaging::Plan)>>,
    tokens: std::sync::atomic::AtomicU64,
    lost: Mutex<Option<Lost>>,
    report: Mutex<Option<Arc<Task<PathBuf>>>>,
    /// Finished work this session, for the report.
    pub done: Mutex<Vec<Extra>>,
}

struct Lost {
    scan: Arc<lost::Scan>,
    image: Option<PathBuf>,
    disk: Option<String>,
}

// ------------------------------------------------------------ assistant

#[derive(Serialize)]
pub struct SituationView {
    id: usize,
    title: &'static str,
    blurb: &'static str,
}

pub fn situations() -> Vec<SituationView> {
    Situation::ALL.iter().enumerate().map(|(id, s)| SituationView { id, title: s.title(), blurb: s.blurb() }).collect()
}

#[derive(Serialize)]
pub struct StepView {
    title: String,
    detail: String,
    caution: bool,
    /// Where its button leads: health, drive_info, storage_map, surface,
    /// image, lost, recover, report, overview.
    tool: Option<&'static str>,
    tool_label: Option<&'static str>,
}

pub fn steps(id: usize, disk: Option<Disk>, health: Option<Status>, trim: Option<bool>) -> Vec<StepView> {
    let sit = Situation::ALL[id.min(Situation::ALL.len() - 1)];
    let ctx = assistant::Context { health, trim, disk: disk.filter(|_| sit != Situation::NotDetected) };
    assistant::steps(sit, &ctx)
        .into_iter()
        .map(|s| StepView {
            title: s.title,
            detail: s.detail,
            caution: s.caution,
            tool: s.tool.map(|t| match t {
                Tool::Health => "health",
                Tool::DriveInfo => "drive_info",
                Tool::StorageMap => "storage_map",
                Tool::Surface => "surface",
                Tool::Image => "image",
                Tool::LostPartitions => "lost",
                Tool::Recover => "recover",
                Tool::Report => "report",
                Tool::Overview => "overview",
            }),
            tool_label: s.tool.map(Tool::label),
        })
        .collect()
}

// ------------------------------------------------------------ imaging

#[derive(Serialize)]
pub struct ImgSource {
    path: String,
    label: String,
    disk: Option<String>,
}

fn img_sources_of(disks: &[Disk]) -> Vec<imaging::Source> {
    disks
        .iter()
        .flat_map(|d| std::iter::once(imaging::Source::disk(d)).chain(d.partitions.iter().map(|x| imaging::Source::partition(d, x))))
        .filter(imaging::Source::openable)
        .collect()
}

pub fn img_sources() -> Vec<ImgSource> {
    img_sources_of(&drives::list().unwrap_or_default())
        .into_iter()
        .map(|s| ImgSource { path: s.path, label: s.label, disk: s.disk })
        .collect()
}

/// A folder on a mounted drive other than `exclude`, with the most free space.
pub fn suggest_dir(disks: &[Disk], exclude: Option<&str>) -> Option<(PathBuf, u64)> {
    disks
        .iter()
        .filter(|d| Some(d.name.as_str()) != exclude)
        .flat_map(|d| &d.partitions)
        .filter(|p| p.mount.as_deref().is_some_and(|m| m != "[swap]" && !m.starts_with("/boot") && m != "/efi"))
        .filter_map(|p| Some((PathBuf::from(p.mount.clone()?), p.fs_free?)))
        .max_by_key(|x| x.1)
}

/// Where to save an image of `source`: a file on another drive, or None
/// when there is no other drive to save it on.
pub fn img_suggest(source: &str) -> Option<String> {
    let disks = drives::list().unwrap_or_default();
    let src = img_sources_of(&disks).into_iter().find(|s| s.path == source)?;
    let (dir, _) = suggest_dir(&disks, src.disk.as_deref())?;
    let name = Path::new(&src.path).file_name().map_or("disk".into(), |n| n.to_string_lossy().replace([':', '\\'], ""));
    Some(dir.join(format!("{}-rescue.img", if name.is_empty() { "disk" } else { &name })).display().to_string())
}

#[derive(Serialize)]
pub struct Plan {
    ok: bool,
    text: String,
    token: u64,
}

#[derive(Serialize)]
pub struct ImgView {
    finished: bool,
    /// "running", "done", "stopped", "bad".
    state: &'static str,
    state_text: String,
    line: String,
    fraction: f64,
    error: Option<String>,
    cells: Vec<u8>,
    square: String,
    legend: Vec<(u8, String)>,
    dest: String,
}

fn st_code(s: St) -> u8 {
    match s {
        St::NonTried => 0,
        St::Finished => 1,
        St::NonTrimmed | St::NonScraped => 2,
        St::Bad => 3,
    }
}

impl Recovery {
    fn token(&self) -> u64 {
        self.tokens.fetch_add(1, Relaxed) + 1
    }

    pub fn img_plan(&self, source: &str, dest: &str, retries: u8) -> Result<Plan, String> {
        let disks = drives::list().map_err(|e| e.to_string())?;
        let src = img_sources_of(&disks).into_iter().find(|s| s.path == source).ok_or_else(|| i18n::tr("That drive is no longer connected.").to_string())?;
        let plan = imaging::plan(&src, Path::new(dest.trim()), retries.min(5), &disks);
        let token = self.token();
        let out = Plan { ok: plan.ok(), text: plan.describe(), token };
        *self.img_plan.lock().unwrap() = Some((token, plan));
        Ok(out)
    }

    pub fn img_start(&self, jobs: &Jobs, token: u64) -> Result<(), String> {
        let mut cur = self.img.lock().unwrap();
        if cur.as_ref().is_some_and(|j| !j.is_finished()) {
            return Err(i18n::tr("Imaging is already running.").into());
        }
        let plan = match self.img_plan.lock().unwrap().take() {
            Some((t, p)) if t == token => p,
            _ => return Err(i18n::tr("Preview the plan again first.").into()),
        };
        if !plan.ok() {
            return Err(plan.problems.join("\n"));
        }
        let job = imaging::start(plan);
        let (a, b) = (job.clone(), job.clone());
        let h = jobs.add("COPY", i18n::tr("Imaging a drive"), "recover/image", Some(Box::new(move || Some(a.fraction()))));
        end_when(h, move || b.is_finished());
        *cur = Some(job);
        Ok(())
    }

    pub fn img_stop(&self) {
        if let Some(j) = &*self.img.lock().unwrap() {
            j.stop();
        }
    }

    pub fn img_status(&self, squares: usize) -> Option<ImgView> {
        let job = self.img.lock().unwrap().clone()?;
        let finished = job.is_finished();
        let (state, state_text) = if !finished {
            ("running", i18n::tr_any(job.phase()).to_string())
        } else if job.bad() == 0 && job.fraction() >= 1.0 {
            ("done", i18n::tr("Done: every sector copied").to_string())
        } else if job.cancel.load(Relaxed) {
            ("stopped", i18n::tr("Stopped: start again with the same file to resume").to_string())
        } else {
            ("bad", i18n::tr("Done, with unreadable areas").to_string())
        };
        let map = job.map.lock().unwrap().clone();
        let n = squares.max(1) as u64;
        let per = map.size.div_ceil(n).max(1);
        let cells = (0..n).map(|k| k * per).take_while(|&a| a < map.size).map(|a| st_code(map.worst(a, (a + per).min(map.size)))).collect();
        if finished {
            let dest = job.plan.dest.display().to_string();
            let mut done = self.done.lock().unwrap();
            if !done.iter().any(|e| e.lines.first().is_some_and(|l| l.contains(&dest))) {
                done.push(Extra { title: i18n::tr("Disk imaging").into(), lines: vec![format!("{} → {dest}", job.plan.source.label), job.summary()] });
            }
        }
        Some(ImgView {
            finished,
            state,
            state_text,
            line: tf!("{} · {}/s · {} · {} read errors", job.summary(), human(job.speed() as u64), fmt_dur(job.elapsed().as_secs()), job.read_errors.load(Relaxed)),
            fraction: job.fraction(),
            error: job.error.lock().unwrap().clone(),
            cells,
            square: tf!("1 square ≈ {}", human(per)),
            legend: [St::Finished, St::NonTried, St::NonTrimmed, St::Bad]
                .into_iter()
                .map(|s| (st_code(s), format!("{} {}", i18n::tr_any(s.label()), human(map.bytes(s)))))
                .collect(),
            dest: job.plan.dest.display().to_string(),
        })
    }
}

// ------------------------------------------------------------ lost partitions

#[derive(Serialize)]
pub struct FoundRow {
    start: String,
    size: String,
    fs: String,
    label: String,
    by: &'static str,
    /// "in_table", "backup_only" or "missing".
    state: &'static str,
}

#[derive(Serialize)]
pub struct LostView {
    finished: bool,
    line: String,
    fraction: f64,
    error: Option<String>,
    summary: String,
    missing: usize,
    read_only: Option<String>,
    found: Vec<FoundRow>,
    /// Ticked when the scan ends.
    default_chosen: Vec<usize>,
    image: Option<String>,
}

#[derive(Serialize)]
pub struct StyleHint {
    gpt: bool,
    /// A new table is written instead of adding to the current one.
    rebuild: bool,
    overlap: bool,
}

impl Recovery {
    pub fn lost_start(&self, jobs: &Jobs, disk: Option<&Disk>, image: Option<String>, deep: bool) -> Result<(), String> {
        let mut cur = self.lost.lock().unwrap();
        if cur.as_ref().is_some_and(|l| !l.scan.is_finished()) {
            return Err(i18n::tr("A scan is already running.").into());
        }
        let image = image.filter(|p| !p.trim().is_empty()).map(|p| PathBuf::from(p.trim()));
        let target = match &image {
            Some(p) => Target::image(p).map_err(|e| format!("{}: {e}", p.display()))?,
            None => disk.map(Target::disk).ok_or_else(|| i18n::tr("no disk selected").to_string())?,
        };
        let scan = lost::start(target, !deep);
        let (a, b) = (scan.clone(), scan.clone());
        let h = jobs.add("MAGNIFYING_GLASS", i18n::tr("Looking for lost partitions"), "recover/lost", Some(Box::new(move || Some(a.fraction()))));
        end_when(h, move || b.is_finished());
        *cur = Some(Lost { scan, image, disk: if disk.is_some() { disk.map(|d| d.name.clone()) } else { None } });
        Ok(())
    }

    pub fn lost_stop(&self) {
        if let Some(l) = &*self.lost.lock().unwrap() {
            l.scan.stop();
        }
    }

    pub fn lost_status(&self) -> Option<LostView> {
        let cur = self.lost.lock().unwrap();
        let l = cur.as_ref()?;
        let s = &l.scan;
        let found = s.found.lock().unwrap().clone();
        let table = s.table.lock().unwrap().clone();
        let missing = found.iter().filter(|f| !f.listed).count();
        Some(LostView {
            finished: s.is_finished(),
            line: tf!("Scanning… {} of {} · {}", human(s.done.load(Relaxed)), human(s.total), fmt_dur(s.elapsed_secs())),
            fraction: s.fraction(),
            error: s.error.lock().unwrap().clone(),
            summary: if found.is_empty() {
                i18n::tr("Nothing found.").to_string()
            } else if missing == 0 {
                tf!("{} partition(s) found, all already in the table.", found.len())
            } else {
                tf!("{} partition(s) found, {missing} missing from the table.", found.len())
            },
            missing,
            read_only: table.and_then(|t| t.read_only),
            default_chosen: if s.is_finished() { lost::default_selection(&found) } else { Vec::new() },
            found: found
                .iter()
                .map(|f| FoundRow {
                    start: human(f.start),
                    size: format!("{}{}", if f.size_guessed { "≈ " } else { "" }, human(f.size)),
                    fs: f.probe.as_ref().map_or("unknown".into(), |x| x.fs.label().to_string()),
                    label: f.probe.as_ref().and_then(|x| x.label.clone()).or_else(|| f.entry.as_ref().map(|e| e.name.clone())).unwrap_or_default(),
                    by: f.by.label(),
                    state: if f.listed {
                        "in_table"
                    } else if f.by == FoundBy::BackupGpt {
                        "backup_only"
                    } else {
                        "missing"
                    },
                })
                .collect(),
            image: l.image.as_ref().map(|p| p.display().to_string()),
        })
    }

    /// The table style a restore of `chosen` would use, unless `gpt` picks one.
    pub fn lost_style(&self, chosen: &[usize], gpt: Option<bool>) -> Option<StyleHint> {
        let cur = self.lost.lock().unwrap();
        let s = &cur.as_ref()?.scan;
        let found = s.found.lock().unwrap();
        let table = s.table.lock().unwrap().clone()?;
        let chosen: Vec<usize> = chosen.iter().copied().filter(|&i| i < found.len()).collect();
        let style = gpt.map(|g| if g { Style::Gpt } else { Style::Mbr }).unwrap_or_else(|| lost::suggested_style(&table, &found, &chosen));
        let overlap = chosen.iter().enumerate().any(|(k, &a)| chosen[k + 1..].iter().any(|&b| found[a].start < found[b].end() && found[b].start < found[a].end()));
        Some(StyleHint { gpt: style == Style::Gpt, rebuild: table.style != Some(style) || table.read_only.is_some(), overlap })
    }

    /// Hands a restore of `chosen` to the Partitions page as a dry run.
    pub fn lost_restore(&self, parts: &crate::parts::Parts, chosen: &[usize], gpt: bool) -> Result<Option<String>, String> {
        let cur = self.lost.lock().unwrap();
        let l = cur.as_ref().ok_or_else(|| i18n::tr("Scan first.").to_string())?;
        if !l.scan.is_finished() {
            return Err(i18n::tr("Wait for the scan to finish.").into());
        }
        let found = l.scan.found.lock().unwrap().clone();
        let table = l.scan.table.lock().unwrap().clone().ok_or_else(|| i18n::tr("The partition table couldn't be read.").to_string())?;
        let chosen: Vec<usize> = chosen.iter().copied().filter(|&i| i < found.len()).collect();
        if chosen.is_empty() {
            return Err(i18n::tr("Choose at least one partition.").into());
        }
        let style = if gpt { Style::Gpt } else { Style::Mbr };
        let ops = lost::restore_ops(&l.scan.target.path, &table, &found, &chosen, style)?;
        let disk = l.disk.as_deref().and_then(|n| crate::health::disk(n).ok());
        parts.queue(disk.as_ref(), l.image.clone(), ops);
        self.done.lock().unwrap().push(Extra { title: i18n::tr("Lost partition scan").into(), lines: chosen.iter().map(|&i| found[i].describe()).collect() });
        Ok(l.disk.clone())
    }
}

// ------------------------------------------------------------ report

#[derive(Serialize)]
pub struct ReportView {
    running: bool,
    path: Option<String>,
    error: Option<String>,
}

pub fn default_report_path() -> String {
    let p = report::default_path().display().to_string();
    if Path::new(&p).exists() { p.replace(".html", "-2.html") } else { p }
}

impl Recovery {
    pub fn report_start(&self, jobs: &Jobs, path: &str, health: HashMap<String, Result<Health, String>>, mut extras: Vec<Extra>) -> Result<(), String> {
        let mut cur = self.report.lock().unwrap();
        if cur.as_ref().is_some_and(|t| !t.is_finished()) {
            return Err(i18n::tr("The report is already being written.").into());
        }
        extras.extend(self.done.lock().unwrap().iter().cloned());
        let path = PathBuf::from(path.trim());
        let task = Task::spawn(move |_| {
            let disks = drives::list().map_err(|e| e.to_string())?;
            let infos = report::gather(&disks, &health);
            let html = report::html(&infos, &extras);
            report::save(&path, &html).map_err(|e| format!("{}: {e}", path.display()))?;
            Ok(path)
        });
        let t = task.clone();
        let h = jobs.add("CLIPBOARD_TEXT", i18n::tr("Writing the report"), "recover/report", None);
        end_when(h, move || t.is_finished());
        *cur = Some(task);
        Ok(())
    }

    pub fn report_status(&self) -> Option<ReportView> {
        let mut cur = self.report.lock().unwrap();
        let t = cur.as_ref()?;
        if !t.is_finished() {
            return Some(ReportView { running: true, path: None, error: None });
        }
        let r = t.take();
        *cur = None;
        Some(match r {
            Some(Ok(p)) => ReportView { running: false, path: Some(p.display().to_string()), error: None },
            Some(Err(e)) => ReportView { running: false, path: None, error: Some(e) },
            None => ReportView { running: false, path: None, error: None },
        })
    }

    /// Titles of what the report will include besides the drives.
    pub fn extra_titles(&self, extras: &[Extra]) -> Vec<String> {
        extras.iter().chain(self.done.lock().unwrap().iter()).map(|e| e.title.clone()).collect()
    }
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn every_situation_has_steps() {
        for s in situations() {
            assert!(!steps(s.id, None, None, None).is_empty(), "{}", s.title);
        }
    }

    /// A lost-partition scan of an image with no table but an ext4
    /// filesystem at 1 MiB finds it, and the restore lands in the
    /// partition editor as a dry run for that image (nothing written).
    #[test]
    fn lost_scan_of_an_image_hands_over_a_restore() {
        use crate::parts::Parts;
        let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
        // Same value as the core's tests (they run in parallel).
        unsafe { std::env::set_var("DISKSIGHT_BACKUP_DIR", target.join("ptest/backups")) };
        let img = target.join(format!("lost-{}.img", std::process::id()));
        let f = std::fs::File::create(&img).unwrap();
        f.set_len(64 << 20).unwrap();
        // A minimal ext4 superblock for a 32 MiB filesystem at 1 MiB.
        let mut sb = vec![0u8; 2048];
        sb[1024 + 4..1024 + 8].copy_from_slice(&((32u32 << 20) / 4096).to_le_bytes());
        sb[1024 + 0x18..1024 + 0x1C].copy_from_slice(&2u32.to_le_bytes());
        sb[1024 + 0x38..1024 + 0x3A].copy_from_slice(&0xEF53u16.to_le_bytes());
        sb[1024 + 0x60..1024 + 0x64].copy_from_slice(&0x40u32.to_le_bytes());
        sb[1024 + 0x68..1024 + 0x78].copy_from_slice(&[0x11; 16]);
        disksight_core::rawio::write_all_at(&f, &sb, 1 << 20).unwrap();
        drop(f);
        let before = std::fs::read(&img).unwrap();

        let parts = Parts::default();
        let jobs = Jobs::default();
        let s = img.display().to_string();
        let rec = Recovery::default();
        rec.lost_start(&jobs, None, Some(s.clone()), false).unwrap();
        let v = loop {
            let v = rec.lost_status().unwrap();
            if v.finished {
                break v;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        assert!(v.error.is_none(), "{:?}", v.error);
        assert_eq!(v.found.len(), 1, "{}", v.summary);
        assert_eq!(v.found[0].fs, "ext4");
        assert_eq!(v.found[0].state, "missing");
        assert_eq!(v.default_chosen, vec![0]);
        let hint = rec.lost_style(&v.default_chosen, None).unwrap();
        assert!(!hint.overlap);
        assert!(hint.rebuild, "no table yet: a new one is written");
        rec.lost_restore(&parts, &v.default_chosen, hint.gpt).unwrap();
        let pv = parts.view();
        assert!(pv.pending, "the restore is queued, not written");
        assert_eq!(pv.image.as_deref(), Some(s.as_str()));
        assert!(pv.rows.iter().any(|r| r.kind == "part" && r.mark == "+"));
        assert_eq!(std::fs::read(&img).unwrap(), before, "the scan and the hand-over wrote nothing");
        std::fs::remove_file(&img).unwrap();
    }
}
