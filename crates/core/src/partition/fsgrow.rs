//! Growing the filesystem in a partition that was just made larger, so
//! the new space can be used. Runs after the new table is written and
//! verified, on partitions that are not mounted (the table write refuses
//! mounted ones):
//!
//! * ext2/3/4: `e2fsck -f -p` (only safe automatic repairs), then
//!   `resize2fs`, which grows it to the end of the partition.
//! * NTFS on Linux: `ntfsresize` as a read-only test run first, then for
//!   real. Windows checks the volume once on its next start (ntfsresize
//!   asks for that).
//! * NTFS on Windows: diskpart `extend filesystem`.
//!
//! Other filesystems are left as they are, with what to do instead. Before
//! and after, the filesystem's own record of its size is read, so a step
//! that did nothing is reported as a failure.

use super::{Target, WritePlan};
use crate::fsprobe::{self, Fs};
use crate::units::human;
use std::path::PathBuf;
use std::process::Command;

/// One partition grown by the plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub number: u32,
    pub fs: Fs,
    /// Filesystem size before, in bytes.
    pub fs_bytes: u64,
    /// Partition start and new size, in bytes.
    pub start: u64,
    pub bytes: u64,
    pub how: How,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum How {
    Ext,
    Ntfs,
    /// Not done here: why, and what to do instead.
    Manual(String),
}

impl Step {
    pub fn runs(&self) -> bool {
        !matches!(self.how, How::Manual(_))
    }

    pub fn describe(&self) -> String {
        let (fs, n, old, new) = (self.fs.label(), self.number, human(self.fs_bytes), human(self.bytes));
        match &self.how {
            How::Ext => crate::tf!("Then grow the {fs} filesystem on #{n} from {old} to fill the partition ({new}): e2fsck checks it first, then resize2fs grows it."),
            How::Ntfs if cfg!(windows) => crate::tf!("Then grow the NTFS filesystem on #{n} from {old} to fill the partition ({new}) with diskpart."),
            How::Ntfs => crate::tf!("Then grow the NTFS filesystem on #{n} from {old} to fill the partition ({new}) with ntfsresize, after a read-only test run. Windows checks the volume once on its next start."),
            How::Manual(why) => crate::tf!("The {fs} filesystem on #{n} stays at {old}: {why}"),
        }
    }
}

/// The filesystems to grow after writing `plan`: every partition that keeps
/// its start and ends further out.
pub fn steps(plan: &WritePlan) -> Vec<Step> {
    let Ok(f) = std::fs::File::open(&plan.target.path) else { return Vec::new() };
    let sector = plan.target.sector;
    let mut out = Vec::new();
    for e in &plan.after.entries {
        let Some(old) = plan.before.entry(e.number) else { continue };
        if old.start != e.start || e.end <= old.end {
            continue;
        }
        let Some(p) = fsprobe::probe(&f, e.start * sector) else { continue };
        let bytes = (e.end - e.start + 1) * sector;
        let fs_bytes = p.size.unwrap_or(0);
        if fs_bytes >= bytes {
            continue; // already fills it
        }
        let how = how(p.fs, &plan.target);
        out.push(Step { number: e.number, fs: p.fs, fs_bytes, start: e.start * sector, bytes, how });
    }
    out
}

fn how(fs: Fs, target: &Target) -> How {
    let manual = |s: &str| How::Manual(s.to_string());
    let image = target.disk.is_none();
    match fs {
        Fs::Ext2 | Fs::Ext3 | Fs::Ext4 if cfg!(windows) => manual(crate::t!("Windows has no tools for ext filesystems; grow it from Linux with resize2fs.")),
        Fs::Ext2 | Fs::Ext3 | Fs::Ext4 => match missing(&["e2fsck", "resize2fs"]) {
            Some(t) => How::Manual(crate::tf!("{t} is not installed (package e2fsprogs).")),
            None if image && crate::is_elevated() != Some(true) => manual(crate::t!("growing it inside an image file needs administrator rights.")),
            None => How::Ext,
        },
        Fs::Ntfs if cfg!(windows) && image => manual(crate::t!("on Windows only filesystems on a disk can be grown, not inside an image file.")),
        Fs::Ntfs if cfg!(windows) => How::Ntfs,
        Fs::Ntfs => match missing(&["ntfsresize"]) {
            Some(_) => manual(crate::t!("ntfsresize is not installed (package ntfs-3g or ntfsprogs).")),
            None if image && crate::is_elevated() != Some(true) => manual(crate::t!("growing it inside an image file needs administrator rights.")),
            None => How::Ntfs,
        },
        Fs::Xfs => manual(crate::t!("XFS grows only while mounted: mount it, then run xfs_growfs on the mount point.")),
        Fs::Btrfs => manual(crate::t!("Btrfs grows only while mounted: mount it, then run \"btrfs filesystem resize max\" on the mount point.")),
        Fs::Fat12 | Fs::Fat16 | Fs::Fat32 | Fs::ExFat => manual(crate::t!("FAT and exFAT cannot be grown in place; copy the files off, format the partition and copy them back.")),
        Fs::Luks | Fs::Lvm | Fs::BitLocker => manual(crate::t!("it is a container (encryption or LVM): grow it, and the filesystem inside, with its own tools.")),
        _ => manual(crate::t!("DiskSight cannot grow this filesystem.")),
    }
}

/// The first of `tools` not found.
fn missing<'a>(tools: &[&'a str]) -> Option<&'a str> {
    tools.iter().copied().find(|t| tool(t).is_none())
}

/// A program in PATH or in the sbin folders (not always in a user's PATH);
/// on Windows `name.exe`, also in System32.
fn tool(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let file = if cfg!(windows) { format!("{name}.exe") } else { name.to_string() };
    let system = std::env::var_os("SystemRoot").map(|r| PathBuf::from(r).join("System32"));
    std::env::split_paths(&path)
        .chain(["/usr/sbin", "/sbin", "/usr/bin"].map(PathBuf::from))
        .chain(system)
        .chain(system_ps())
        .map(|d| d.join(&file))
        .find(|p| p.is_file())
}

/// Where Windows PowerShell lives, which is not always in PATH.
fn system_ps() -> Option<PathBuf> {
    cfg!(windows).then(|| std::env::var_os("SystemRoot").map(|r| PathBuf::from(r).join(r"System32\WindowsPowerShell\v1.0"))).flatten()
}

/// Runs every step of a written plan: one line each, "✓" done, "✗" failed,
/// "•" not done here (with what to do instead).
pub fn run_all(plan: &WritePlan, note: &mut dyn FnMut(String)) -> Vec<String> {
    plan.grow
        .iter()
        .map(|step| match step.runs() {
            false => format!("• {}", step.describe()),
            true => match run(step, &plan.target, note) {
                Ok(m) => format!("✓ {m}"),
                Err(e) => format!("✗ {e}"),
            },
        })
        .collect()
}

/// Grows the filesystem of `step`; `note` gets progress lines. Returns
/// what was done.
pub fn run(step: &Step, target: &Target, note: &mut dyn FnMut(String)) -> Result<String, String> {
    if !step.runs() {
        return Err(step.describe());
    }
    #[cfg(windows)]
    {
        run_windows(step, target, note)
    }
    #[cfg(not(windows))]
    {
        let dev = Device::open(step, target)?;
        grow_device(step, &dev.path, note)
    }
}

/// Grows the filesystem on `dev` (a partition, a loop device, or in tests
/// a filesystem image file), checking its size before and after.
#[cfg(not(windows))]
pub fn grow_device(step: &Step, dev: &std::path::Path, note: &mut dyn FnMut(String)) -> Result<String, String> {
    let size = || -> Result<(Fs, u64), String> {
        let f = std::fs::File::open(dev).map_err(|e| crate::tf!("cannot open {}: {e}", dev.display()))?;
        let p = fsprobe::probe(&f, 0).ok_or_else(|| crate::tf!("no filesystem found on {}", dev.display()))?;
        Ok((p.fs, p.size.unwrap_or(0)))
    };
    let (fs, before) = size()?;
    if fs != step.fs || before != step.fs_bytes {
        return Err(crate::tf!("{} no longer holds the {} filesystem seen before; nothing was changed.", dev.display(), step.fs.label()));
    }
    let d = dev.to_string_lossy().to_string();
    match step.how {
        How::Ext => {
            note(crate::tf!("Checking the {} filesystem (e2fsck)…", fs.label()));
            // 0: clean, 1: repaired; anything else needs a person.
            let (code, out) = exec("e2fsck", &["-f", "-p", &d])?;
            if code > 1 {
                return Err(crate::tf!("e2fsck found problems it cannot fix on its own (code {code}); nothing was grown. Run \"e2fsck -f {d}\" yourself.\n{out}"));
            }
            note(crate::tf!("Growing the {} filesystem (resize2fs)…", fs.label()));
            let (code, out) = exec("resize2fs", &[&d])?;
            if code != 0 {
                return Err(crate::tf!("resize2fs failed (code {code}):\n{out}"));
            }
        }
        How::Ntfs => {
            note(crate::t!("Test run (ntfsresize --no-action)…").into());
            let (code, out) = exec("ntfsresize", &["--no-action", "--no-progress-bar", &d])?;
            if code != 0 {
                return Err(crate::tf!("ntfsresize test run failed, nothing was changed. If Windows was hibernated or used Fast Startup, shut it down fully (or run chkdsk /f) and try again.\n{out}"));
            }
            note(crate::t!("Growing the NTFS filesystem (ntfsresize)…").into());
            // --force only skips the "are you sure" question: the test run
            // above already passed every check.
            let (code, out) = exec("ntfsresize", &["--force", "--no-progress-bar", &d])?;
            if code != 0 {
                return Err(crate::tf!("ntfsresize failed (code {code}):\n{out}"));
            }
        }
        How::Manual(_) => unreachable!(),
    }
    let (_, after) = size()?;
    if after <= before {
        return Err(crate::tf!("the {} filesystem still reports {} after growing.", fs.label(), human(after)));
    }
    Ok(crate::tf!("The {} filesystem on #{} now holds {} (was {}).", fs.label(), step.number, human(after), human(before)))
}

/// Exit code and the end of the output of a tool.
fn exec(name: &str, args: &[&str]) -> Result<(i32, String), String> {
    let path = tool(name).ok_or_else(|| crate::tf!("{name} is not installed"))?;
    let mut cmd = Command::new(path);
    cmd.args(args).stdin(std::process::Stdio::null()).env("LC_ALL", "C");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // no console window
    }
    let o = cmd.output().map_err(|e| crate::tf!("could not run {name}: {e}"))?;
    let text = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let tail = lines[lines.len().saturating_sub(8)..].join("\n");
    Ok((o.status.code().unwrap_or(-1), tail))
}

/// The partition as a block device: its kernel name, or a loop device for
/// a partition inside an image file (detached when dropped).
#[cfg(not(windows))]
struct Device {
    path: PathBuf,
    loop_dev: bool,
}

#[cfg(not(windows))]
impl Device {
    fn open(step: &Step, target: &Target) -> Result<Device, String> {
        let Some(disk) = &target.disk else {
            let (off, len) = (step.start.to_string(), step.bytes.to_string());
            let (code, out) = exec("losetup", &["--find", "--show", "--offset", &off, "--sizelimit", &len, &target.path])?;
            let path = out.lines().last().unwrap_or("").trim();
            if code != 0 || !path.starts_with("/dev/loop") {
                return Err(crate::tf!("could not attach the image (losetup): {out}"));
            }
            return Ok(Device { path: path.into(), loop_dev: true });
        };
        // The kernel's view of the partition, after it re-read the table.
        let base = format!("/sys/class/block/{}", disk.name);
        let read = |p: &std::path::Path, f: &str| std::fs::read_to_string(p.join(f)).ok().and_then(|s| s.trim().parse::<u64>().ok());
        for e in std::fs::read_dir(&base).map_err(|e| format!("{base}: {e}"))?.flatten() {
            let p = e.path();
            if read(&p, "partition") != Some(step.number as u64) {
                continue;
            }
            // sysfs counts 512-byte units whatever the sector size.
            if read(&p, "start").map(|s| s * 512) != Some(step.start) || read(&p, "size").map(|s| s * 512) != Some(step.bytes) {
                return Err(crate::t!("the system still sees the old partition size. Restart the computer (or unplug and replug the disk), then open the disk again: the filesystem can then be grown.").into());
            }
            return Ok(Device { path: PathBuf::from("/dev").join(e.file_name()), loop_dev: false });
        }
        Err(crate::tf!("partition #{} of {} was not found by the system.", step.number, disk.name))
    }
}

#[cfg(not(windows))]
impl Drop for Device {
    fn drop(&mut self) {
        if self.loop_dev {
            detach(&self.path);
        }
    }
}

/// Detaches a loop device and waits until it is gone. Right after a
/// filesystem changed, the system's disk probe may still hold it open: the
/// kernel then detaches it once that closes, so this waits (up to 10 s),
/// asking again now and then.
#[cfg(not(windows))]
fn detach(dev: &std::path::Path) {
    let name = dev.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let attached = || std::path::Path::new(&format!("/sys/block/{name}/loop/backing_file")).exists();
    for i in 0..100 {
        if i % 10 == 0 {
            let _ = exec("losetup", &["-d", &dev.to_string_lossy()]);
        }
        if !attached() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

#[cfg(windows)]
fn run_windows(step: &Step, target: &Target, note: &mut dyn FnMut(String)) -> Result<String, String> {
    let disk = target.disk.as_ref().ok_or_else(|| crate::t!("not a disk").to_string())?;
    let n: u32 = disk.name.trim_start_matches("PhysicalDrive").parse().map_err(|_| crate::tf!("unknown disk {}", disk.name))?;
    let size = || -> Result<u64, String> {
        let f = std::fs::File::open(&target.path).map_err(|e| e.to_string())?;
        let p = fsprobe::probe(&f, step.start).ok_or_else(|| crate::t!("no filesystem found at the partition's start").to_string())?;
        Ok(if p.fs == Fs::Ntfs { p.size.unwrap_or(0) } else { 0 })
    };
    let before = size()?;
    if before != step.fs_bytes {
        return Err(crate::t!("the partition no longer holds the NTFS filesystem seen before; nothing was changed.").into());
    }
    // diskpart numbers partitions as Windows does: find ours by its offset.
    let ps = format!("(Get-Partition -DiskNumber {n} | Where-Object {{ $_.Offset -eq {} -and $_.Size -eq {} }}).PartitionNumber", step.start, step.bytes);
    let (_, out) = exec("powershell", &["-NoProfile", "-NonInteractive", "-Command", &ps])?;
    let Ok(part) = out.trim().parse::<u32>() else {
        return Err(crate::t!("Windows still sees the old partition size. Restart the computer (or unplug and replug the disk), then open the disk again: the filesystem can then be grown.").into());
    };
    note(crate::t!("Growing the NTFS filesystem (diskpart)…").into());
    let script = std::env::temp_dir().join(format!("disksight-extend-{}.txt", std::process::id()));
    std::fs::write(&script, format!("select disk {n}\r\nselect partition {part}\r\nextend filesystem\r\n")).map_err(|e| e.to_string())?;
    let r = exec("diskpart", &["/s", &script.to_string_lossy()]);
    let _ = std::fs::remove_file(&script);
    let (code, out) = r?;
    if code != 0 {
        return Err(crate::tf!("diskpart failed (code {code}):\n{out}"));
    }
    let after = size()?;
    if after <= before {
        return Err(crate::tf!("the NTFS filesystem still reports {} after growing.", human(after)));
    }
    Ok(crate::tf!("The NTFS filesystem on #{} now holds {} (was {}).", step.number, human(after), human(before)))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::partition::{Editor, Op};

    /// A file in a folder of its own, which the test removes at the end.
    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("disksight-fsgrow-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d.join(name)
    }

    fn sh(cmd: &str, args: &[&str]) -> bool {
        tool(cmd).is_some_and(|p| Command::new(p).args(args).output().is_ok_and(|o| o.status.success()))
    }

    /// A filesystem image made by `mkfs`, then made larger (as a grown
    /// partition is), grows to fill it; a second run finds nothing to do.
    fn grows(fs: Fs, how: How, mkfs: &str, args: &[&str]) {
        if tool(mkfs).is_none() || missing(&["e2fsck", "resize2fs", "ntfsresize"]).is_some() {
            eprintln!("{mkfs} or the resize tools are missing: skipped");
            return;
        }
        let img = scratch(&format!("{}.img", fs.label()));
        let _ = std::fs::remove_file(&img);
        std::fs::File::create(&img).unwrap().set_len(48 << 20).unwrap();
        let mut a: Vec<&str> = args.to_vec();
        let p = img.to_string_lossy().to_string();
        a.push(&p);
        assert!(sh(mkfs, &a), "{mkfs} failed");
        let before = fsprobe::probe(&std::fs::File::open(&img).unwrap(), 0).unwrap().size.unwrap();
        std::fs::OpenOptions::new().write(true).open(&img).unwrap().set_len(80 << 20).unwrap();
        let step = Step { number: 1, fs, fs_bytes: before, start: 0, bytes: 80 << 20, how };
        let mut notes = Vec::new();
        let msg = grow_device(&step, &img, &mut |n| notes.push(n)).unwrap();
        let after = fsprobe::probe(&std::fs::File::open(&img).unwrap(), 0).unwrap().size.unwrap();
        assert!(after > before && after <= 80 << 20 && (80 << 20) - after < 1 << 20, "{before} → {after}: {msg}");
        assert!(!notes.is_empty());
        // The size changed under it: refused without running anything.
        assert!(grow_device(&step, &img, &mut |_| {}).unwrap_err().contains("no longer holds"));
        let _ = std::fs::remove_dir_all(img.parent().unwrap());
    }

    #[test]
    fn ext4_grows() {
        grows(Fs::Ext4, How::Ext, "mkfs.ext4", &["-q", "-F"]);
    }

    #[test]
    fn ntfs_grows() {
        grows(Fs::Ntfs, How::Ntfs, "mkfs.ntfs", &["-q", "-F", "-f"]);
    }

    /// The whole path as the app runs it, on a disk image: plan, write the
    /// table, attach the image (losetup), check, grow, verify, detach. Needs
    /// root: `sudo <test binary> fsgrow::tests::image_end_to_end --ignored`.
    #[test]
    #[ignore]
    fn image_end_to_end() {
        if crate::is_elevated() != Some(true) {
            eprintln!("needs root: skipped");
            return;
        }
        let img = scratch("e2e.img");
        let _ = std::fs::remove_file(&img);
        std::fs::File::create(&img).unwrap().set_len(128 << 20).unwrap();
        let p = img.to_string_lossy().to_string();
        let mut child = Command::new(tool("sfdisk").unwrap()).args(["-q", &p]).stdin(std::process::Stdio::piped()).spawn().unwrap();
        use std::io::Write;
        child.stdin.take().unwrap().write_all(b"label: gpt\nstart=2048, size=16MiB\nstart=67584, size=16MiB\n").unwrap();
        assert!(child.wait().unwrap().success());
        assert!(sh("mkfs.ext4", &["-q", "-F", "-E", &format!("offset={}", 2048 * 512), &p, "16M"]));
        // mkfs.ntfs has no offset option: make it in a file and copy it in.
        let n = scratch("e2e-ntfs.img");
        std::fs::File::create(&n).unwrap().set_len(16 << 20).unwrap();
        assert!(sh("mkfs.ntfs", &["-q", "-F", "-f", "-p", "67584", "-S", "63", "-H", "255", &n.to_string_lossy()]));
        let mut f = std::fs::OpenOptions::new().write(true).open(&img).unwrap();
        use std::io::{Seek, SeekFrom};
        f.seek(SeekFrom::Start(67584 * 512)).unwrap();
        f.write_all(&std::fs::read(&n).unwrap()).unwrap();
        drop(f);

        let mut ed = Editor::open(Target::image(&img).unwrap()).unwrap();
        for k in [1, 2] {
            let end = ed.current.max_end(k).unwrap();
            ed.push(Op::Grow { number: k, end }).unwrap();
        }
        let plan = ed.plan();
        println!("{}", plan.describe());
        assert_eq!(plan.grow.iter().map(|s| (s.fs, s.how.clone())).collect::<Vec<_>>(), [(Fs::Ext4, How::Ext), (Fs::Ntfs, How::Ntfs)]);
        crate::partition::io::apply(&plan).unwrap();
        let lines = run_all(&plan, &mut |n| println!("  {n}"));
        println!("{}", lines.join("\n"));
        let f = std::fs::File::open(&img).unwrap();
        let sizes: Vec<u64> = plan.grow.iter().map(|st| fsprobe::probe(&f, st.start).unwrap().size.unwrap()).collect();
        drop(f);
        // No loop device left behind.
        let (_, left) = exec("losetup", &["-j", &p]).unwrap();
        let _ = std::fs::remove_dir_all(img.parent().unwrap());
        let _ = std::fs::remove_dir_all(n.parent().unwrap());
        assert!(lines.iter().all(|l| l.starts_with('✓')), "{lines:?}");
        for (st, size) in plan.grow.iter().zip(sizes) {
            assert!(size > st.fs_bytes && st.bytes - size < 1 << 20, "#{}: {} of {}", st.number, size, st.bytes);
        }
        assert!(left.trim().is_empty(), "{left}");
    }

    /// The plan lists the grown partitions and what will happen to their
    /// filesystems, from what is really on them.
    #[test]
    fn steps_follow_the_plan() {
        if tool("mkfs.ext4").is_none() || tool("sfdisk").is_none() {
            return;
        }
        let img = scratch("disk.img");
        let _ = std::fs::remove_file(&img);
        std::fs::File::create(&img).unwrap().set_len(64 << 20).unwrap();
        let p = img.to_string_lossy().to_string();
        let mut child = Command::new(tool("sfdisk").unwrap()).args(["-q", &p]).stdin(std::process::Stdio::piped()).spawn().unwrap();
        use std::io::Write;
        child.stdin.take().unwrap().write_all(b"label: gpt\nstart=2048, size=16MiB\nstart=40960, size=8MiB\n").unwrap();
        assert!(child.wait().unwrap().success());
        assert!(sh("mkfs.ext4", &["-q", "-F", "-E", &format!("offset={}", 2048 * 512), &p, "16M"]));
        let target = Target::image(&img).unwrap();
        let mut ed = Editor::open(target).unwrap();
        assert_eq!(ed.current.max_end(1), Some(40959));
        ed.push(Op::Grow { number: 1, end: 40959 }).unwrap();
        ed.push(Op::Grow { number: 2, end: ed.current.max_end(2).unwrap() }).unwrap();
        let plan = ed.plan();
        let s = steps(&plan);
        // #1 holds ext4; #2 has no filesystem and is left out.
        assert_eq!(s.len(), 1, "{s:?}");
        assert_eq!((s[0].number, s[0].fs, s[0].start, s[0].bytes), (1, Fs::Ext4, 2048 * 512, (40960 - 2048) * 512));
        assert_eq!(s[0].fs_bytes, 16 << 20);
        let text = s[0].describe();
        assert!(text.contains("ext4"), "{text}");
        let _ = std::fs::remove_dir_all(img.parent().unwrap());
    }
}

/// Windows: the whole path on a virtual disk (a .vhdx attached like a
/// drive), as the app runs it. Needs administrator rights; CI runs it:
/// `cargo test -p disksight-core --lib -- --ignored windows_vhd`.
#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;
    use crate::partition::{Editor, Op};

    fn ps(script: &str) -> String {
        let (code, out) = exec("powershell", &["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script]).unwrap();
        assert_eq!(code, 0, "PowerShell failed:\n{script}\n{out}");
        out
    }

    /// Detaches and deletes the virtual disk, also when the test fails.
    struct Vhd(PathBuf);
    impl Drop for Vhd {
        fn drop(&mut self) {
            let _ = exec("powershell", &["-NoProfile", "-NonInteractive", "-Command", &format!("Dismount-DiskImage -ImagePath '{}'", self.0.display())]);
            let _ = std::fs::remove_file(&self.0);
        }
    }

    #[test]
    #[ignore]
    fn windows_vhd_end_to_end() {
        if crate::is_elevated() != Some(true) {
            eprintln!("needs administrator rights: skipped");
            return;
        }
        let vhd = Vhd(std::env::temp_dir().join(format!("disksight-grow-{}.vhdx", std::process::id())));
        let v = vhd.0.display().to_string();
        // A 256 MiB disk with one 64 MiB NTFS partition holding a file, then
        // no drive letter (the table write refuses mounted partitions).
        let out = ps(&format!(r#"
$ErrorActionPreference = 'Stop'
$s = Join-Path $env:TEMP 'disksight-mkvhd.txt'
"create vdisk file=""{v}"" maximum=256 type=expandable`r`nattach vdisk" | Out-File -Encoding ascii $s
diskpart /s $s | Out-Null
Remove-Item $s
$d = Get-DiskImage -ImagePath '{v}' | Get-Disk
Initialize-Disk -Number $d.Number -PartitionStyle GPT
$p = New-Partition -DiskNumber $d.Number -Size 64MB -AssignDriveLetter
Format-Volume -Partition $p -FileSystem NTFS -NewFileSystemLabel DSGROW -Confirm:$false | Out-Null
$p = Get-Partition -DiskNumber $d.Number -PartitionNumber $p.PartitionNumber
Set-Content -Path "$($p.DriveLetter):\keep.txt" -Value 'kept by DiskSight'
# No Write-VolumeCache: the table write must flush the volume itself.
Get-ChildItem "$($p.DriveLetter):\" | ForEach-Object {{ "before: $($_.Name)" }}
Remove-PartitionAccessPath -DiskNumber $d.Number -PartitionNumber $p.PartitionNumber -AccessPath "$($p.DriveLetter):\"
"$($d.Number) $($p.Offset) $($p.Size)"
"#));
        let nums: Vec<u64> = out.lines().last().unwrap().split_whitespace().map(|x| x.parse().unwrap()).collect();
        let (n, offset, size) = (nums[0], nums[1], nums[2]);
        println!("virtual disk {n}: partition at {offset}, {size} bytes");

        let disk = crate::drives::list().unwrap().into_iter().find(|d| d.name == format!("PhysicalDrive{n}")).expect("virtual disk not listed");
        let mut ed = Editor::open(Target::disk(&disk)).unwrap();
        let sector = ed.target.sector;
        let num = ed.current.entries.iter().find(|e| e.start * sector == offset).expect("partition not in the table").number;
        let end = ed.current.max_end(num).unwrap();
        ed.push(Op::Grow { number: num, end }).unwrap();
        let plan = ed.plan();
        println!("{}", plan.describe());
        assert!(plan.ok(), "{:?}", plan.blockers);
        assert_eq!(plan.grow.iter().map(|s| (s.fs, s.how.clone())).collect::<Vec<_>>(), [(Fs::Ntfs, How::Ntfs)]);
        let r = crate::partition::io::apply(&plan).unwrap();
        println!("table written; reload: {:?}", r.reloaded);
        let lines = run_all(&plan, &mut |n| println!("  {n}"));
        println!("{}", lines.join("\n"));
        assert!(lines.iter().all(|l| l.starts_with('✓')), "{lines:?}");

        // Windows sees the bigger volume, and the file is still there.
        let out = ps(&format!(r#"
$ErrorActionPreference = 'Stop'
$p = Get-Partition -DiskNumber {n} | Where-Object Offset -eq {offset}
if (-not $p.DriveLetter -or $p.DriveLetter -eq [char]0) {{ Add-PartitionAccessPath -DiskNumber {n} -PartitionNumber $p.PartitionNumber -AssignDriveLetter; $p = Get-Partition -DiskNumber {n} | Where-Object Offset -eq {offset} }}
$v = Get-Volume -Partition $p
Get-ChildItem -Force "$($p.DriveLetter):\" | ForEach-Object {{ "after: $($_.Name)" }}
"$($v.Size) $($p.Size)"
Get-Content "$($p.DriveLetter):\keep.txt"
"#));
        println!("{out}");
        let mut l = out.lines().rev();
        assert_eq!(l.next().unwrap().trim(), "kept by DiskSight");
        let sizes: Vec<u64> = l.next().unwrap().split_whitespace().map(|x| x.parse().unwrap()).collect();
        assert!(sizes[1] > size && sizes[0] > size, "volume {} / partition {} (was {size})", sizes[0], sizes[1]);
    }
}
