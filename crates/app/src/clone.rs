//! Recovery → Clone: copy a drive (or an Image disk file) onto another
//! drive. The plan is made in Rust and shown; Start takes that plan's
//! token and the destination's typed name, makes the plan again and only
//! starts when nothing changed since it was shown.

use crate::jobs::Jobs;
use disksight_core::cloning::{self, Health, Job, Outcome, Plan, Side};
use disksight_core::drives::{self, Bus, Disk};
use disksight_core::smart::Status;
use disksight_core::units::{human, time_left};
use disksight_core::{i18n, tf};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(Deserialize, Clone, PartialEq, Debug)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Src {
    Disk { name: String },
    Image { path: String },
}

#[derive(Default)]
pub struct Cloner {
    plan: Mutex<Option<Shown>>,
    tokens: AtomicU64,
    job: Mutex<Option<Arc<Job>>>,
    verify_since: Mutex<Option<(Instant, u64)>>,
}

/// The plan last shown, with what it was made from.
struct Shown {
    token: u64,
    src: Side,
    dst: Side,
    grow: bool,
    health: Health,
    plan: Plan,
}

#[derive(Serialize)]
pub struct DiskOption {
    name: String,
    title: String,
    desc: String,
    icon: &'static str,
    /// Why it can't be picked.
    locked: Option<String>,
    warn: Option<String>,
    /// Operating systems it looks like it holds (sources only).
    systems: Vec<Os>,
}

#[derive(Serialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Os {
    Windows,
    Linux,
}

/// What a drive's partitions say about the systems on it. Read from the
/// partition table and each partition's filesystem header when the drive
/// can be read (administrator), else from the filesystems the system lists.
/// A drive with only data partitions (NTFS or ext4 alone) is neither.
pub fn systems(d: &drives::Disk) -> Vec<Os> {
    use disksight_core::fsprobe::{Fs, probe};
    use disksight_core::partition::{PartType, Target, guid_bytes, io::read_table};
    const ESP: &str = "C12A7328-F81F-11D2-BA4B-00A0C93EC93B";
    const BIOS_BOOT: &str = "21686148-6449-6E6F-744E-656564454649";
    const WIN: [&str; 2] = ["E3C9E316-0B5C-4DB8-817D-F92DF00215AE", "DE94BBA4-06D1-4D40-A16A-BFD50179D6AC"];
    const LINUX: [&str; 4] = [
        "4F68BCE3-E8CD-4DB1-96E7-FBCAF984B709", // root (x86-64)
        "B921B045-1DF0-41C3-AF44-4C6F280D3FAE", // root (ARM64)
        "0657FD6D-A4AB-43C4-84E5-0933C84B4F4F", // swap
        "E6D6D379-F507-44C2-A23C-238F2A3DF928", // LVM
    ];
    let gpt = |t: PartType, list: &[&str]| matches!(t, PartType::Gpt(g) if list.iter().any(|s| guid_bytes(s) == g));

    let (mut boot, mut win_mark, mut linux_mark, mut ntfs, mut linux_fs) = (false, false, false, false, false);
    let mut note = |fs: &str| match fs {
        "ntfs" | "bitlocker" => ntfs = true,
        "ext2" | "ext3" | "ext4" | "btrfs" | "xfs" | "f2fs" | "luks" | "lvm" | "crypto_luks" | "lvm2_member" => linux_fs = true,
        "swap" => linux_mark = true,
        "vfat" | "fat32" | "fat16" => boot = true,
        _ => {}
    };
    let read = read_table(&Target::disk(d)).ok().zip(std::fs::File::open(&d.path).ok());
    if let Some((table, f)) = read {
        for e in &table.entries {
            let t = e.ptype;
            if gpt(t, &[ESP, BIOS_BOOT]) || matches!(t, PartType::Mbr(0xEF)) || e.bootable {
                boot = true;
            }
            win_mark |= gpt(t, &WIN) || matches!(t, PartType::Mbr(0x27));
            linux_mark |= gpt(t, &LINUX) || matches!(t, PartType::Mbr(0x82 | 0x8E));
            if let Some(p) = probe(&f, e.start * table.sector) {
                match p.fs {
                    Fs::Ntfs | Fs::BitLocker => ntfs = true,
                    Fs::Ext2 | Fs::Ext3 | Fs::Ext4 | Fs::Btrfs | Fs::Xfs | Fs::F2fs | Fs::Luks | Fs::Lvm => linux_fs = true,
                    Fs::Swap => linux_mark = true,
                    _ => {}
                }
            }
        }
    } else {
        for p in &d.partitions {
            if let Some(fs) = &p.fs {
                note(&fs.to_lowercase());
            }
        }
    }
    let mut v = Vec::new();
    if ntfs && (boot || win_mark) {
        v.push(Os::Windows);
    }
    if linux_fs && (boot || linux_mark) {
        v.push(Os::Linux);
    }
    v
}

#[derive(Serialize)]
pub struct PlanView {
    token: u64,
    ok: bool,
    text: String,
    after: Vec<String>,
    confirm: String,
    src: String,
    dst: String,
}

#[derive(Serialize)]
pub struct JobView {
    finished: bool,
    src: String,
    dst: String,
    phase: String,
    copy_fraction: f64,
    copy_line: String,
    verifying: bool,
    verify_fraction: f64,
    verify_line: String,
    read_errors: u64,
    stopping: bool,
    /// When finished: "done", "bad", "stopped" or "failed".
    result: Option<&'static str>,
    title: String,
    body: String,
    reload_note: Option<String>,
    after: Vec<String>,
}

fn disk_desc(d: &Disk) -> String {
    let mut s = format!("{} · {} · {}", d.kind(), human(d.size), d.bus.label());
    let n = d.partitions.len();
    if n > 0 {
        s.push_str(&tf!(" · {n} partition{}", if n == 1 { "" } else { "s" }));
    }
    let used: u64 = d.partitions.iter().filter_map(|p| Some(p.fs_total?.saturating_sub(p.fs_free?))).sum();
    if used > 0 {
        s.push_str(&tf!(" · {} used", human(used)));
    }
    s
}

fn icon_for(d: &Disk) -> &'static str {
    if d.bus == Bus::Usb || d.removable { "USB" } else { "HARD_DRIVE" }
}

fn title_for(d: &Disk) -> String {
    let m = d.model.trim();
    if m.is_empty() { d.name.clone() } else { format!("{m} ({})", d.name) }
}

fn side(src: &Src, disks: &[Disk]) -> Result<Side, String> {
    match src {
        Src::Disk { name } => disks.iter().find(|d| &d.name == name).map(Side::disk).ok_or_else(|| i18n::tr("That drive is no longer connected.").to_string()),
        Src::Image { path } => {
            let p = PathBuf::from(path.trim());
            Side::image(&p).map_err(|e| format!("{}: {e}", p.display()))
        }
    }
}

/// Drives to copy from.
pub fn sources(health: &dyn Fn(&str) -> Option<Status>) -> Vec<DiskOption> {
    drives::list()
        .unwrap_or_default()
        .iter()
        .map(|d| {
            if d.is_system {
                DiskOption {
                    name: d.name.clone(),
                    title: title_for(d),
                    desc: i18n::tr("Running the operating system now, so it keeps changing. To copy it, start the computer from a live USB (copying the running system is planned).").into(),
                    icon: "LOCK_SIMPLE",
                    locked: Some(String::new()),
                    warn: None,
                    systems: systems(d),
                }
            } else {
                DiskOption {
                    name: d.name.clone(),
                    title: title_for(d),
                    desc: disk_desc(d),
                    icon: icon_for(d),
                    locked: None,
                    warn: match health(&d.name) {
                        Some(Status::Failing) => Some(i18n::tr("Reports that it is failing: copy it soon.").into()),
                        Some(Status::Warning) => Some(i18n::tr("Reports a health warning.").into()),
                        _ => None,
                    },
                    systems: systems(d),
                }
            }
        })
        .collect()
}

/// Drives to copy onto, and a label for the source.
pub fn dests(src: &Src, health: &dyn Fn(&str) -> Option<Status>) -> Result<(String, Vec<DiskOption>), String> {
    let disks = drives::list().map_err(|e| e.to_string())?;
    let s = side(src, &disks)?;
    let v = disks
        .iter()
        .filter(|d| s.disk.as_ref().is_none_or(|x| x.name != d.name))
        .map(|d| {
            let (title, icon) = (title_for(d), icon_for(d));
            if d.is_system {
                DiskOption { name: d.name.clone(), title, desc: i18n::tr("Holds the running operating system: never a target.").into(), icon: "LOCK_SIMPLE", locked: Some(String::new()), warn: None, systems: vec![] }
            } else if d.logical_sector.max(512) as u64 != s.sector {
                let why = tf!("Uses {}-byte sectors, the source {}: partitions would land in the wrong place.", d.logical_sector, s.sector);
                DiskOption { name: d.name.clone(), title, desc: why, icon, locked: Some(String::new()), warn: None, systems: vec![] }
            } else {
                let mut desc = disk_desc(d);
                if d.size < s.size {
                    desc.push_str(&tf!(" · smaller than the source ({}): fits only if its partitions end in time", human(s.size)));
                }
                let warn = match health(&d.name) {
                    Some(Status::Failing) => Some(i18n::tr("Reports that it is failing.").into()),
                    Some(Status::Warning) => Some(i18n::tr("Reports a health warning.").into()),
                    _ if !d.partitions.is_empty() => Some(i18n::tr("Has partitions: they will be erased.").into()),
                    _ => None,
                };
                DiskOption { name: d.name.clone(), title, desc, icon, locked: None, warn, systems: vec![] }
            }
        })
        .collect();
    Ok((s.label, v))
}

impl Cloner {
    fn token(&self) -> u64 {
        self.tokens.fetch_add(1, Relaxed) + 1
    }

    /// Makes the plan for copying `src` onto drive `dest`.
    pub fn plan(&self, src: &Src, dest: &str, grow: bool, health: &dyn Fn(&str) -> Option<Status>) -> Result<PlanView, String> {
        let disks = drives::list().map_err(|e| e.to_string())?;
        let s = side(src, &disks)?;
        let d = side(&Src::Disk { name: dest.into() }, &disks)?;
        let h = Health { source: s.disk.as_ref().and_then(|x| health(&x.name)), dest: health(dest) };
        Ok(self.plan_sides(s, d, grow, h))
    }

    fn plan_sides(&self, s: Side, d: Side, grow: bool, health: Health) -> PlanView {
        let plan = cloning::plan(&s, &d, grow, health);
        let token = self.token();
        let view = PlanView {
            token,
            ok: plan.ok(),
            text: plan.describe(),
            after: plan.after.clone(),
            confirm: plan.confirm_text(),
            src: s.label.clone(),
            dst: d.label.clone(),
        };
        *self.plan.lock().unwrap() = Some(Shown { token, src: s, dst: d, grow, health, plan });
        view
    }

    /// Starts the copy shown with `token`, once `typed` matches the
    /// destination's name and a fresh plan is the same as the one shown.
    pub fn start(&self, jobs: &Jobs, token: u64, typed: &str) -> Result<(), String> {
        let mut job = self.job.lock().unwrap();
        if job.as_ref().is_some_and(|j| !j.is_finished()) {
            return Err(i18n::tr("A copy is already running.").into());
        }
        let shown = match self.plan.lock().unwrap().take() {
            Some(s) if s.token == token => s,
            _ => return Err(i18n::tr("Check the plan again first.").into()),
        };
        if !shown.plan.ok() {
            return Err(shown.plan.problems.join("\n"));
        }
        if !typed.trim().eq_ignore_ascii_case(shown.plan.confirm_text().trim()) {
            return Err(i18n::tr("Type the new drive's name above first").into());
        }
        // The drives may have changed since (plugged, mounted, resized):
        // read both again and plan once more.
        let changed = || i18n::tr("The drives changed since the plan was made: check the plan again.").to_string();
        let disks = drives::list().map_err(|e| e.to_string())?;
        let again = |s: &Side| match &s.disk {
            Some(d) => side(&Src::Disk { name: d.name.clone() }, &disks),
            None => side(&Src::Image { path: s.path.clone() }, &disks),
        };
        let (src, dst) = (again(&shown.src).map_err(|_| changed())?, again(&shown.dst).map_err(|_| changed())?);
        let fresh = cloning::plan(&src, &dst, shown.grow, shown.health);
        if !fresh.ok() || fresh.describe() != shown.plan.describe() || src.path != shown.src.path || dst.path != shown.dst.path {
            return Err(changed());
        }
        let j = cloning::start(fresh);
        let (a, b) = (j.clone(), j.clone());
        let h = jobs.add_live(
            "COPY",
            Box::new(move || tf!("Cloning: {}", i18n::tr_any(a.phase()))),
            "recover/clone",
            Some(Box::new({
                let a = b.clone();
                move || Some(if a.phase_index() >= 6 { a.verify_fraction() } else { a.copy_fraction() })
            })),
        );
        crate::recovery::end_when(h, move || b.is_finished());
        *job = Some(j);
        *self.verify_since.lock().unwrap() = None;
        Ok(())
    }

    pub fn stop(&self) {
        if let Some(j) = &*self.job.lock().unwrap() {
            j.stop();
        }
    }

    /// Forgets a finished copy, for "Copy another drive".
    pub fn reset(&self) {
        let mut j = self.job.lock().unwrap();
        if j.as_ref().is_some_and(|j| j.is_finished()) {
            *j = None;
        }
        *self.plan.lock().unwrap() = None;
    }

    pub fn status(&self) -> Option<JobView> {
        let j = self.job.lock().unwrap().clone()?;
        let plan = &j.plan;
        let copied = j.copied.load(Relaxed);
        let secs = j.elapsed().as_secs();
        let copy_line = tf!("{} of {} · {}/s{}",
            human(copied),
            human(plan.copy_bytes),
            human((copied as f64 / j.elapsed().as_secs_f64().max(0.1)) as u64),
            time_left(copied, plan.copy_bytes, secs).map(|t| format!(" · {t}")).unwrap_or_default()
        );
        let (vt, vd) = (j.verify_total.load(Relaxed), j.verified.load(Relaxed));
        let verifying = j.phase_index() >= 6 && vt > 0;
        let verify_line = if verifying {
            let (since, base) = *self.verify_since.lock().unwrap().get_or_insert((Instant::now(), vd));
            let left = time_left(vd - base, vt - base, since.elapsed().as_secs()).unwrap_or_default();
            tf!("{} of {} {left}", human(vd), human(vt))
        } else {
            i18n::tr("waiting for the copy").into()
        };
        let took = if secs >= 120 { tf!("{} min", secs.div_ceil(60)) } else { format!("{secs} s") };
        let (result, title, body, reload_note) = match j.outcome() {
            None => (None, String::new(), String::new(), None),
            Some(Outcome::Done { bad, reload }) => {
                let note = match reload {
                    Some(Err(e)) => Some(e),
                    _ => None,
                };
                if bad.is_empty() {
                    (Some("done"), i18n::tr("The copy is complete and checked").into(), tf!("{} copied onto {} in {took}, and read back without a difference.", human(plan.copy_bytes), plan.dest.label), note)
                } else {
                    let total: u64 = bad.iter().map(|b| b.len).sum();
                    let mut list: Vec<String> = bad.iter().take(12).map(|b| tf!("• {} at {} ({})", human(b.len), human(b.start), b.place)).collect();
                    if bad.len() > 12 {
                        list.push(tf!("• and {} more", bad.len() - 12));
                    }
                    (
                        Some("bad"),
                        tf!("Copied, but {} could not be read", human(total)),
                        tf!("Those spots are zeros on the new drive. Files that used them are damaged there; the rest is fine. Check the filesystem before using the new drive (Windows: chkdsk /f; Linux: fsck).\n{}", list.join("\n")),
                        note,
                    )
                }
            }
            Some(Outcome::Stopped { state }) => (Some("stopped"), i18n::tr("Stopped").into(), state, None),
            Some(Outcome::Failed { error, state }) => (Some("failed"), i18n::tr("The copy failed").into(), format!("{error}\n{state}"), None),
        };
        Some(JobView {
            finished: j.is_finished(),
            src: plan.source.label.clone(),
            dst: plan.dest.label.clone(),
            phase: i18n::tr_any(j.phase()).into(),
            copy_fraction: j.copy_fraction(),
            copy_line,
            verifying,
            verify_fraction: j.verify_fraction(),
            verify_line,
            read_errors: j.read_errors.load(Relaxed),
            stopping: j.stopping(),
            result,
            title,
            body,
            reload_note,
            after: plan.after.clone(),
        })
    }
}

#[cfg(test)]
mod unit {
    use super::*;

    fn disk_with(fs: &[&str]) -> Disk {
        Disk {
            name: "sdz".into(),
            // Not readable: the filesystems the system lists are used.
            path: "/nonexistent/sdz".into(),
            model: "Test".into(),
            serial: None,
            bus: Bus::Usb,
            size: 1 << 30,
            logical_sector: 512,
            physical_sector: 512,
            rotational: None,
            removable: false,
            is_system: false,
            partitions: fs
                .iter()
                .enumerate()
                .map(|(i, f)| drives::Partition {
                    name: format!("sdz{}", i + 1),
                    path: format!("/dev/sdz{}", i + 1),
                    start: 0,
                    size: 0,
                    fs: Some(f.to_string()),
                    mount: None,
                    fs_total: None,
                    fs_free: None,
                })
                .collect(),
        }
    }

    /// A system needs a boot partition (or swap) beside its filesystem;
    /// a drive with only a data partition holds no system.
    #[test]
    fn systems_from_listed_filesystems() {
        assert_eq!(systems(&disk_with(&["vfat", "ntfs"])), vec![Os::Windows]);
        assert_eq!(systems(&disk_with(&["vfat", "ext4"])), vec![Os::Linux]);
        assert_eq!(systems(&disk_with(&["btrfs", "swap"])), vec![Os::Linux]);
        assert_eq!(systems(&disk_with(&["vfat", "NTFS", "ext4"])), vec![Os::Windows, Os::Linux]);
        assert!(systems(&disk_with(&["ntfs"])).is_empty());
        assert!(systems(&disk_with(&["ext4"])).is_empty());
        assert!(systems(&disk_with(&["exfat"])).is_empty());
    }

    /// Image onto image: refused without the shown token, the typed name,
    /// or when the source changed after the plan was shown; with all
    /// three, it copies byte for byte and checks the copy.
    #[test]
    fn clone_needs_token_name_and_an_unchanged_plan() {
        let d = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/clonetest-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let (a, b) = (d.join("old.img"), d.join("new.img"));
        std::fs::write(&a, (0..4u32 << 20).map(|i| (i % 253) as u8).collect::<Vec<u8>>()).unwrap();
        std::fs::write(&b, vec![0xABu8; 8 << 20]).unwrap();
        let c = Cloner::default();
        let jobs = Jobs::default();
        let side = |p: &std::path::Path| Side::image(p).unwrap();
        let v = c.plan_sides(side(&a), side(&b), true, Health::default());
        assert!(v.ok, "{}", v.text);
        assert!(c.start(&jobs, v.token + 1, &v.confirm).is_err(), "wrong token");
        let v = c.plan_sides(side(&a), side(&b), true, Health::default());
        assert!(c.start(&jobs, v.token, "wrong name").is_err(), "wrong name");
        // The source grows after the plan was shown: refused.
        let v = c.plan_sides(side(&a), side(&b), true, Health::default());
        std::fs::OpenOptions::new().write(true).open(&a).unwrap().set_len(5 << 20).unwrap();
        let e = c.start(&jobs, v.token, &v.confirm).unwrap_err();
        assert!(e.contains("changed"), "{e}");
        assert!(std::fs::read(&b).unwrap().iter().all(|&x| x == 0xAB), "nothing written yet");
        std::fs::OpenOptions::new().write(true).open(&a).unwrap().set_len(4 << 20).unwrap();
        let v = c.plan_sides(side(&a), side(&b), true, Health::default());
        c.start(&jobs, v.token, &v.confirm.to_uppercase()).unwrap();
        let s = loop {
            let s = c.status().unwrap();
            if s.finished {
                break s;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        assert_eq!(s.result, Some("done"), "{} {}", s.title, s.body);
        let (old, new) = (std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap());
        assert_eq!(new[..old.len()], old[..]);
        assert!(c.start(&jobs, v.token, &v.confirm).is_err(), "a token works once");
        std::fs::remove_dir_all(&d).unwrap();
    }
}
