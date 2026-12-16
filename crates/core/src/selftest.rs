//! Self-test: runs every feature against the real machine and records
//! what worked. Meant for checking a new platform (for example Windows
//! as Administrator) and sending the result back.
//!
//! Safety: disks are only read. Writes go to a temporary work folder
//! (images, speed and verify test files) and, for the NTFS round trip,
//! one small folder on an NTFS volume whose two files are deleted again
//! straight away. Everything is removed at the end.

use crate::drives::{self, Disk};
use crate::units::human;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Pass,
    Fail,
    /// Not applicable here (no NTFS volume, needs admin…).
    Skip,
    Info,
}

impl Outcome {
    pub fn tag(self) -> &'static str {
        match self {
            Outcome::Pass => "PASS",
            Outcome::Fail => "FAIL",
            Outcome::Skip => "SKIP",
            Outcome::Info => "INFO",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Check {
    pub name: String,
    pub outcome: Outcome,
    pub detail: String,
    pub secs: f64,
}

struct Runner<'a> {
    checks: Vec<Check>,
    on_check: Box<dyn FnMut(&Check) + 'a>,
    admin: bool,
}

impl Runner<'_> {
    fn add(&mut self, name: impl Into<String>, outcome: Outcome, detail: impl Into<String>, t0: Instant) {
        let c = Check { name: name.into(), outcome, detail: detail.into(), secs: t0.elapsed().as_secs_f64() };
        (self.on_check)(&c);
        self.checks.push(c);
    }

    /// FAIL, or SKIP when the error is a missing admin right.
    fn err(&mut self, name: impl Into<String>, e: impl std::fmt::Display, t0: Instant) {
        let msg = e.to_string();
        let denied = msg.contains("ermission denied") || msg.contains("Access is denied") || msg.contains("os error 5)") || msg.contains("os error 13)");
        let outcome = if denied && !self.admin { Outcome::Skip } else { Outcome::Fail };
        let detail = if outcome == Outcome::Skip { format!("needs admin ({})", crate::ELEVATE_HINT) } else { msg };
        self.add(name, outcome, detail, t0);
    }
}

fn wait(mut done: impl FnMut() -> bool, limit: Duration) -> bool {
    let t0 = Instant::now();
    while !done() {
        if t0.elapsed() > limit {
            return false;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    true
}

/// Runs every check. `on_check` sees each result as it is made.
pub fn run(on_check: impl FnMut(&Check)) -> Vec<Check> {
    let mut r = Runner { checks: Vec::new(), on_check: Box::new(on_check), admin: crate::is_elevated() == Some(true) };
    // A folder on a real drive (on Linux /tmp is often in RAM).
    let mut base = std::env::temp_dir();
    if crate::rawio::is_ram_fs(&base)
        && let Some(home) = std::env::var_os("HOME").map(PathBuf::from)
    {
        base = home;
    }
    let work = base.join(format!(".disksight-selftest-{}", std::process::id()));
    let _ = fs::remove_dir_all(&work);
    let t0 = Instant::now();
    if let Err(e) = fs::create_dir_all(&work) {
        r.add("Work folder", Outcome::Fail, format!("{}: {e}", work.display()), t0);
        return r.checks;
    }
    r.add(
        "Environment",
        Outcome::Info,
        format!(
            "DiskSight {} · {} {} · {} · work folder {}",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            if r.admin { "admin" } else { "normal user" },
            work.display()
        ),
        t0,
    );

    let t0 = Instant::now();
    let disks = match drives::list() {
        Ok(d) => {
            let names: Vec<String> = d.iter().map(|x| format!("{} {} {} ({})", x.name, x.model, human(x.size), x.bus.label())).collect();
            r.add("List drives", if d.is_empty() { Outcome::Fail } else { Outcome::Pass }, format!("{} disk(s): {}", d.len(), names.join("; ")), t0);
            d
        }
        Err(e) => {
            r.add("List drives", Outcome::Fail, e.to_string(), t0);
            Vec::new()
        }
    };

    for d in &disks {
        disk_checks(&mut r, d, &work);
    }
    ntfs_checks(&mut r, &disks);
    write_checks(&mut r, &disks, &work);

    let t0 = Instant::now();
    let health = std::collections::HashMap::new();
    let infos = crate::report::gather(&disks, &health);
    let html = crate::report::html(&infos, &[]);
    let path = work.join("report.html");
    match crate::report::save(&path, &html) {
        Ok(()) => r.add("Diagnostics report", Outcome::Pass, format!("{} of HTML for {} disk(s)", human(html.len() as u64), infos.len()), t0),
        Err(e) => r.add("Diagnostics report", Outcome::Fail, e.to_string(), t0),
    }

    let _ = fs::remove_dir_all(&work);
    r.checks
}

fn disk_checks(r: &mut Runner, d: &Disk, work: &Path) {
    let n = &d.name;

    let t0 = Instant::now();
    match crate::smart::read(d) {
        Ok(h) => {
            let temp = h.temperature_c.map_or(String::new(), |t| format!(", {t} °C"));
            let hours = h.power_on_hours.map_or(String::new(), |x| format!(", {x} h"));
            let kind = if h.attributes.is_empty() { "NVMe health log".to_string() } else { format!("{} ATA attributes", h.attributes.len()) };
            let via = if d.bus == drives::Bus::Usb { crate::usbsmart::route(d).map_or(String::new(), |r| format!(", via {:?}", r)) } else { String::new() };
            r.add(format!("SMART {n}"), Outcome::Pass, format!("{}{temp}{hours}, {kind}{via}", h.status.label()), t0);
        }
        // A USB stick without SMART is normal, not a failure.
        Err(e) if e.kind() == std::io::ErrorKind::Unsupported => r.add(format!("SMART {n}"), Outcome::Skip, e.to_string(), t0),
        Err(e) => r.err(format!("SMART {n}"), e, t0),
    }

    let t0 = Instant::now();
    let id = crate::identity::read(d, None);
    let facts: usize = id.sections.iter().map(|s| s.facts.len()).sum();
    let detailed = id.sections.iter().any(|s| matches!(s.title, "Namespaces" | "Power states")) || id.sections.iter().flat_map(|s| &s.facts).any(|f| f.0 == "ATA standard" || f.0 == "Media" || f.0 == "Rotation rate");
    let detail = format!(
        "{facts} facts in {} section(s); firmware {}; TRIM {}{}",
        id.sections.len(),
        id.firmware.clone().unwrap_or_else(|| "?".into()),
        id.trim.map_or("unknown", |t| if t { "yes" } else { "no" }),
        if id.notes.is_empty() { String::new() } else { format!("; notes: {}", id.notes.join(" | ")) }
    );
    let outcome = if detailed {
        Outcome::Pass
    } else if !r.admin {
        Outcome::Skip
    } else if d.bus == drives::Bus::Usb {
        Outcome::Info // many USB bridges do not pass ATA commands
    } else {
        Outcome::Fail
    };
    r.add(format!("Drive info {n}"), outcome, detail, t0);

    let t0 = Instant::now();
    let m = crate::layout::read(d);
    let parts: Vec<String> = m
        .rows
        .iter()
        .filter(|x| x.kind != crate::layout::RowKind::Free)
        .map(|x| format!("{} {}{}", human(x.size), x.fs_label(), x.mount.as_ref().map_or(String::new(), |mt| format!(" at {mt}"))))
        .collect();
    let detail = format!("{} table; {}{}", m.style, parts.join(", "), if m.warnings.is_empty() { String::new() } else { format!("; warnings: {}", m.warnings.join(" | ")) });
    r.add(format!("Storage map {n}"), if m.detailed { Outcome::Pass } else if r.admin { Outcome::Fail } else { Outcome::Skip }, detail, t0);

    // Raw, uncached reads at the start and end of the disk.
    let t0 = Instant::now();
    let raw = (|| -> std::io::Result<String> {
        let f = crate::rawio::open_direct(&d.path).or_else(|_| crate::rawio::open_read(&d.path))?;
        let mut buf = crate::rawio::AlignedBuf::new(1 << 20, 4096);
        crate::rawio::read_exact_at(&f, buf.bytes_mut(), 0)?;
        let end = (d.size - (1 << 20)) / 4096 * 4096;
        crate::rawio::read_exact_at(&f, buf.bytes_mut(), end)?;
        Ok(format!("first and last MiB read in {:.0} ms", t0.elapsed().as_secs_f64() * 1000.0))
    })();
    match raw {
        Ok(s) => r.add(format!("Raw read {n}"), Outcome::Pass, s, t0),
        Err(e) => {
            r.err(format!("Raw read {n}"), crate::rawio::denied(e), t0);
            return; // the remaining disk checks need raw access
        }
    }

    // Imaging: the first 32 MiB, compared with a direct read.
    let t0 = Instant::now();
    let size = (32u64 << 20).min(d.size);
    let mut src = crate::imaging::Source::disk(d);
    src.size = size;
    let dest = work.join(format!("{n}.img"));
    let plan = crate::imaging::Plan {
        source: src,
        dest: dest.clone(),
        map: crate::imaging::map_path(&dest),
        resume: None,
        retries: 0,
        problems: vec![],
        warnings: vec![],
    };
    let job = crate::imaging::start(plan);
    if !wait(|| job.is_finished(), Duration::from_secs(120)) {
        job.stop();
        r.add(format!("Imaging {n}"), Outcome::Fail, "did not finish 32 MiB in 2 minutes", t0);
    } else if let Some(e) = job.error.lock().unwrap().clone() {
        r.err(format!("Imaging {n}"), e, t0);
    } else {
        let same = (|| -> std::io::Result<bool> {
            let img = fs::read(&dest)?;
            let f = crate::rawio::open_read(&d.path)?;
            let mut raw = vec![0u8; img.len()];
            crate::rawio::read_exact_at(&f, &mut raw, 0)?;
            Ok(img == raw)
        })();
        match same {
            Ok(true) => r.add(format!("Imaging {n}"), Outcome::Pass, format!("{}; image matches the disk byte for byte", job.summary()), t0),
            Ok(false) => r.add(
                format!("Imaging {n}"),
                if d.has_mounted() { Outcome::Info } else { Outcome::Fail },
                format!("{}; image differs from a second read (the disk is in use, so some blocks may have changed)", job.summary()),
                t0,
            ),
            Err(e) => r.add(format!("Imaging {n}"), Outcome::Fail, e.to_string(), t0),
        }
    }
    let _ = fs::remove_file(&dest);
    let _ = fs::remove_file(crate::imaging::map_path(&dest));

    // Lost-partition scan: every listed partition should be found.
    let t0 = Instant::now();
    let scan = crate::lost::start(crate::partition::Target::disk(d), true);
    let finished = wait(|| scan.is_finished(), Duration::from_secs(90));
    if !finished {
        scan.stop();
        wait(|| scan.is_finished(), Duration::from_secs(10));
    }
    if let Some(e) = scan.error.lock().unwrap().clone() {
        r.err(format!("Lost-partition scan {n}"), e, t0);
    } else {
        let found = scan.found.lock().unwrap().clone();
        let table = scan.table.lock().unwrap().clone().map_or(0, |t| t.entries.len());
        let listed = found.iter().filter(|f| f.listed).count();
        let missing: Vec<String> = found.iter().filter(|f| !f.listed).map(|f| f.describe()).collect();
        let detail = format!(
            "{}{listed} of {table} table entries confirmed; {} not in the table{}",
            if finished { String::new() } else { format!("stopped after 90 s at {} of {}; ", human(scan.done.load(Relaxed)), human(scan.total)) },
            missing.len(),
            if missing.is_empty() { String::new() } else { format!(": {}", missing.join("; ")) }
        );
        r.add(format!("Lost-partition scan {n}"), if listed == table { Outcome::Pass } else { Outcome::Info }, detail, t0);
    }
}

fn ntfs_checks(r: &mut Runner, disks: &[Disk]) {
    let t0 = Instant::now();
    let sources = crate::recover::sources(disks);
    if sources.is_empty() {
        r.add("Recovery volumes", Outcome::Skip, "no NTFS, FAT, exFAT or ext4 volume found (unmounted ones are only found as admin)", t0);
        return;
    }
    r.add("Recovery volumes", Outcome::Pass, sources.iter().map(|s| s.label.clone()).collect::<Vec<_>>().join("; "), t0);
    for s in sources.iter().take(3) {
        let t0 = Instant::now();
        match crate::recover::with_volume(s, |v| crate::recover::list_timed(v)) {
            Ok((l, timing)) => {
                let good = l.items.iter().filter(|i| i.deleted && i.condition == crate::recover::Condition::Good).count();
                r.add(
                    format!("File list {}", s.label),
                    Outcome::Pass,
                    format!(
                        "{} files, {} deleted ({good} rated good){}{}",
                        l.items.len(),
                        l.deleted,
                        l.note.as_ref().map_or(String::new(), |n| format!("; {n}")),
                        timing.map_or(String::new(), |t| format!("; {}", t.summary()))
                    ),
                    t0,
                );
            }
            Err(e) => r.err(format!("File list {}", s.label), crate::rawio::denied(e), t0),
        }
    }
    round_trip(r, &sources);
}

/// Writes two files on a mounted NTFS volume, deletes them, and reads
/// them back from the raw volume through the recovery code.
fn round_trip(r: &mut Runner, sources: &[crate::recover::Source]) {
    let name = "NTFS delete-and-recover round trip";
    let t0 = Instant::now();
    let tmp = std::env::temp_dir();
    // Prefer the temp folder when it lives on an NTFS volume.
    // Only NTFS (never a FAT USB stick or card the user did not ask about).
    let is_ntfs = |s: &crate::recover::Source| {
        crate::recover::with_volume(s, |v| Ok(crate::fsprobe::probe(v, 0).map(|p| p.fs))).ok().flatten() == Some(crate::fsprobe::Fs::Ntfs)
    };
    let pick = sources
        .iter()
        .filter(|s| is_ntfs(s))
        .filter_map(|s| Some((s, PathBuf::from(s.mount.clone()?))))
        .max_by_key(|(_, m)| tmp.starts_with(m) as u8);
    let Some((src, mount)) = pick else {
        r.add(name, Outcome::Skip, "no mounted NTFS volume to write a test file on", t0);
        return;
    };
    let base = if tmp.starts_with(&mount) { tmp } else { mount.clone() };
    let tag = format!("dsselftest-{}-{}", std::process::id(), crate::report::now_unix());
    let dir = base.join(&tag);
    let mut big = vec![0u8; 300_000];
    crate::rawio::pattern(&mut big, 0, 0xD15C);
    let small = format!("DiskSight self-test {tag}\n").into_bytes();
    // A file that stays: read through the recovery code, it must match
    // exactly. That separates "reading is wrong" from "TRIM erased the
    // deleted one" (on BitLocker erased blocks read back as random bytes).
    let keep_dir = base.join(format!("{tag}-keep"));
    // Names carry the run's tag: the deleted folder's own record can be
    // reused at once in a busy folder (the files then sit in a "lost
    // folder"), and earlier runs leave deleted files of the same size.
    let (big_name, small_name, keep_name) = (format!("{tag}-big.bin"), format!("{tag}-small.txt"), format!("{tag}-keep.bin"));
    let mut keep = vec![0u8; 200_000];
    crate::rawio::pattern(&mut keep, 0, 0xC0DE);
    // MFT record numbers of keep, big and small, taken while they exist.
    let mut records = Vec::new();
    let written = (|| -> std::io::Result<()> {
        fs::create_dir(&dir)?;
        fs::create_dir(&keep_dir)?;
        let mut f = fs::File::create(keep_dir.join(&keep_name))?;
        f.write_all(&keep)?;
        f.sync_all()?;
        records.push(mft_record(&f));
        for (n, data) in [(&big_name, &big), (&small_name, &small)] {
            let mut f = fs::File::create(dir.join(n))?;
            f.write_all(data)?;
            f.sync_all()?;
            records.push(mft_record(&f));
        }
        fs::remove_file(dir.join(&big_name))?;
        fs::remove_file(dir.join(&small_name))?;
        fs::remove_dir(&dir)?;
        flush_volume(&mount);
        Ok(())
    })();
    if let Err(e) = written {
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&keep_dir);
        r.add(name, Outcome::Skip, format!("cannot write a test file in {}: {e}", base.display()), t0);
        return;
    }
    let result = crate::recover::with_volume(src, |v| {
        // Read just the three records (milliseconds): a busy system drive
        // reuses freed records within seconds, before a full scan gets there.
        let known: Option<Vec<u64>> = records.iter().copied().collect();
        let mut l = match &known {
            Some(r) => crate::recover::list_records(v, r)?,
            None => crate::recover::list(v, |_, _| true)?,
        };
        for _ in 0..3 {
            if l.items.iter().any(|i| i.name == big_name) {
                break;
            }
            // Not on disk yet: flush and look again.
            std::thread::sleep(Duration::from_millis(500));
            flush_volume(&mount);
            l = match &known {
                Some(r) => crate::recover::list_records(v, r)?,
                None => crate::recover::list(v, |_, _| true)?,
            };
        }
        let find = |n: &str| l.items.iter().position(|i| i.name == n);
        let (Some(b), Some(s)) = (find(&big_name), find(&small_name)) else {
            if let Some(r) = &known
                && let Some(other) = l.items.iter().find(|i| i.record == r[1])
            {
                return Ok((
                    Outcome::Info,
                    format!("Windows gave the deleted test file's record to another file ({}) within moments; that is normal on a busy system drive. Run the self-test again.", other.name),
                ));
            }
            return Ok((Outcome::Fail, "the deleted test files were not found in the master file table (it may not have been written to disk yet)".to_string()));
        };
        let (bi, si) = (&l.items[b], &l.items[s]);
        if !bi.deleted || !si.deleted || bi.size != big.len() as u64 || si.size != small.len() as u64 {
            return Ok((Outcome::Fail, format!("found, but deleted={}/{} sizes={}/{}", bi.deleted, si.deleted, bi.size, si.size)));
        }
        let live_ok = match find(&keep_name) {
            Some(k) => crate::recover::read_item(v, &l, k, u64::MAX)?.0 == keep,
            None => false,
        };
        if !live_ok {
            return Ok((Outcome::Fail, "a file that was NOT deleted reads back different through the raw volume: reading is wrong".to_string()));
        }
        let (bd, _) = crate::recover::read_item(v, &l, b, u64::MAX)?;
        let (sd, _) = crate::recover::read_item(v, &l, s, u64::MAX)?;
        Ok(if sd != small {
            (Outcome::Fail, "small file (stored inside the MFT record) came back wrong".to_string())
        } else if bd == big {
            (Outcome::Pass, format!("both deleted files found in folder {} and read back byte for byte ({})", bi.folder, bi.condition.label()))
        } else if src.ssd {
            let how = if bd.iter().all(|&x| x == 0) { "reads as zeros" } else { "reads as other bytes (BitLocker decrypts the erased blocks into noise)" };
            (Outcome::Info, format!("reading is correct (a kept file matched byte for byte) and the small deleted file came back; the big deleted one {how}: the SSD already erased it (TRIM), as expected"))
        } else {
            (Outcome::Fail, format!("big file came back different ({}), although a kept file read back correctly", bi.condition.label()))
        })
    });
    let _ = fs::remove_dir_all(&keep_dir);
    match result {
        Ok((o, d)) => r.add(name, o, format!("on {}: {d}", src.label), t0),
        Err(e) => r.err(name, crate::rawio::denied(e), t0),
    }
}

/// The MFT record number of an open file on NTFS: the low 48 bits of
/// the file index (Windows) or the inode number (Linux ntfs3 / ntfs-3g).
fn mft_record(f: &fs::File) -> Option<u64> {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle};
        // SAFETY: the handle is open for the call; the struct is plain data.
        let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
        if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut info) } == 0 {
            return None;
        }
        Some(((info.nFileIndexHigh as u64) << 32 | info.nFileIndexLow as u64) & 0xFFFF_FFFF_FFFF)
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        f.metadata().ok().map(|m| m.ino() & 0xFFFF_FFFF_FFFF)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = f;
        None
    }
}

/// Makes the filesystem write its metadata (MFT) to the disk now.
fn flush_volume(mount: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let s = mount.to_string_lossy();
        if let Some(letter) = s.chars().next()
            && let Ok(f) = fs::OpenOptions::new().read(true).write(true).share_mode(crate::rawio::SHARE_READ_WRITE).open(format!(r"\\.\{letter}:"))
        {
            let _ = f.sync_all(); // FlushFileBuffers on the volume
        }
    }
    #[cfg(unix)]
    {
        let _ = mount;
        unsafe { libc::sync() };
    }
}

fn write_checks(r: &mut Runner, disks: &[Disk], work: &Path) {
    let t0 = Instant::now();
    let mut plan = crate::bench::plan(work, 64 << 20);
    plan.problems.retain(|p| !p.starts_with("not enough"));
    let b = crate::bench::start(plan);
    if !wait(|| b.is_finished(), Duration::from_secs(120)) {
        b.stop();
    }
    match b.error.lock().unwrap().clone() {
        Some(e) => r.add("Speed test (64 MiB)", Outcome::Fail, e, t0),
        None => {
            let rows = b.summary();
            let cache = if b.uncached.load(Relaxed) { "cache bypassed" } else { "cache NOT bypassed" };
            r.add("Speed test (64 MiB)", if b.rows.lock().unwrap().len() == 5 { Outcome::Pass } else { Outcome::Fail }, format!("{cache}; {}", rows[1..].join("; ")), t0);
        }
    }

    let t0 = Instant::now();
    let mut plan = crate::verify::plan(work, Some(64 << 20), disks, None);
    plan.problems.retain(|p| !p.starts_with("not enough"));
    plan.bytes = 64 << 20;
    if !plan.ok() {
        r.add("Fill & verify (64 MiB)", Outcome::Fail, plan.problems.join("; "), t0);
        return;
    }
    let v = crate::verify::start(plan, false);
    if !wait(|| v.is_finished(), Duration::from_secs(180)) {
        v.stop();
        wait(|| v.is_finished(), Duration::from_secs(10));
    }
    let verdict = v.verdict();
    let cache = if v.uncached.load(Relaxed) { "" } else { " (cache NOT bypassed)" };
    r.add("Fill & verify (64 MiB)", if verdict.text.starts_with("PASSED") { Outcome::Pass } else { Outcome::Fail }, format!("{}{cache}", verdict.text), t0);
}

/// Plain-text report.
pub fn text(checks: &[Check]) -> String {
    let count = |o: Outcome| checks.iter().filter(|c| c.outcome == o).count();
    let mut s = format!(
        "DiskSight self-test · {} UTC\n{} passed · {} failed · {} skipped · {} info\n\n",
        crate::report::utc(crate::report::now_unix()),
        count(Outcome::Pass),
        count(Outcome::Fail),
        count(Outcome::Skip),
        count(Outcome::Info)
    );
    for c in checks {
        s.push_str(&format!("[{}] {} ({:.1} s)\n       {}\n", c.outcome.tag(), c.name, c.secs, c.detail));
    }
    s
}

/// Where the self-test report is saved: Documents of the user who
/// started it (also under sudo, where HOME may be root's).
pub fn report_path() -> PathBuf {
    let p = crate::report::default_path();
    let name = p.file_name().unwrap().to_string_lossy().replace("disksight-report", "disksight-selftest").replace(".html", ".txt");
    p.with_file_name(name)
}

/// Gives a file written under sudo / pkexec to the user who asked.
pub fn give_to_sudo_user(path: &Path) {
    crate::userdirs::give_to_user(path);
}
