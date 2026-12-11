//! Preallocate (reserve) disk blocks for a new file.
//!
//! Always two steps: [`plan`] is a dry run that changes nothing and lists
//! any problems; [`apply`] only runs a plan that has none. Existing files are
//! never touched.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

/// Space that must stay free after allocating: max(1% of the fs, 256 MiB).
pub(crate) fn reserve(total: u64) -> u64 {
    (total / 100).max(256 << 20)
}

#[derive(Debug, Clone)]
pub struct Plan {
    pub path: PathBuf,
    pub size: u64,
    pub fs_total: u64,
    pub fs_free: u64,
    /// Reasons the plan cannot be applied. Empty = OK.
    pub problems: Vec<String>,
}

impl Plan {
    pub fn ok(&self) -> bool {
        self.problems.is_empty()
    }
    pub fn free_after(&self) -> u64 {
        self.fs_free.saturating_sub(self.size)
    }
    /// One-paragraph dry-run description.
    pub fn describe(&self) -> String {
        use crate::units::human;
        let mut s = crate::tf!("Would create {} and reserve {} ({} bytes).\nFree space: {} → {} of {}.",
            self.path.display(),
            human(self.size),
            self.size,
            human(self.fs_free),
            human(self.free_after()),
            human(self.fs_total),
        );
        for p in &self.problems {
            s.push_str("\n✗ ");
            s.push_str(p);
        }
        s
    }
}

/// Dry run: checks the target and free space. Changes nothing.
pub fn plan(path: &Path, size: u64) -> Plan {
    let path = if path.is_relative() {
        std::env::current_dir().unwrap_or_default().join(path)
    } else {
        path.to_path_buf()
    };
    let mut problems = Vec::new();
    if size == 0 {
        problems.push(crate::t!("size must be greater than zero").into());
    }
    if fs::symlink_metadata(&path).is_ok() {
        problems.push(crate::t!("a file already exists at that path (it is never overwritten)").into());
    }
    let parent = path.parent().unwrap_or(Path::new("."));
    let (fs_total, fs_free) = match crate::drives::fs_space(parent) {
        Ok(v) => v,
        Err(e) => {
            problems.push(crate::tf!("folder {} is not usable: {e}", parent.display()));
            (0, 0)
        }
    };
    if fs_total > 0 && size.saturating_add(reserve(fs_total)) > fs_free {
        problems.push(crate::tf!("not enough free space (keeps at least {} free)",
            crate::units::human(reserve(fs_total))
        ));
    }
    Plan {
        path,
        size,
        fs_total,
        fs_free,
        problems,
    }
}

/// Creates the file and allocates its blocks. Re-checks the plan first.
pub fn apply(plan: &Plan) -> io::Result<()> {
    let fresh = self::plan(&plan.path, plan.size);
    if !fresh.ok() {
        return Err(io::Error::other(fresh.problems.join("; ")));
    }
    let f = OpenOptions::new().write(true).create_new(true).open(&plan.path)?;
    if let Err(e) = allocate(&f, plan.size) {
        drop(f);
        let _ = fs::remove_file(&plan.path);
        return Err(e);
    }
    f.sync_all()
}

#[cfg(unix)]
fn allocate(f: &File, size: u64) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let fd = f.as_raw_fd();
    let r = unsafe { libc::fallocate(fd, 0, 0, size as libc::off_t) };
    if r == 0 {
        return Ok(());
    }
    let e = io::Error::last_os_error();
    if e.raw_os_error() != Some(libc::EOPNOTSUPP) {
        return Err(e);
    }
    // Filesystem without fallocate (e.g. some network fs): glibc emulates it.
    match unsafe { libc::posix_fallocate(fd, 0, size as libc::off_t) } {
        0 => Ok(()),
        err => Err(io::Error::from_raw_os_error(err)),
    }
}

#[cfg(windows)]
fn allocate(f: &File, size: u64) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::SetFileInformationByHandle;
    const FILE_ALLOCATION_INFO_CLASS: i32 = 5;
    let alloc = size as i64;
    let ok = unsafe {
        SetFileInformationByHandle(
            f.as_raw_handle() as _,
            FILE_ALLOCATION_INFO_CLASS as _,
            &alloc as *const i64 as *const _,
            8,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    f.set_len(size)
}

#[cfg(not(any(unix, windows)))]
fn allocate(f: &File, size: u64) -> io::Result<()> {
    f.set_len(size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_then_apply() {
        let dir = std::env::current_dir().unwrap().join("target");
        let _ = fs::create_dir_all(&dir);
        let p = dir.join(format!("prealloc-test-{}", std::process::id()));
        let _ = fs::remove_file(&p);

        let plan = super::plan(&p, 3 << 20);
        assert!(plan.ok(), "{:?}", plan.problems);
        assert!(!p.exists(), "dry run must not create the file");

        apply(&plan).unwrap();
        assert_eq!(fs::metadata(&p).unwrap().len(), 3 << 20);
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert!(fs::metadata(&p).unwrap().blocks() * 512 >= 3 << 20);
        }
        assert!(!super::plan(&p, 1).ok(), "existing file must be refused");
        assert!(apply(&plan).is_err());
        fs::remove_file(&p).unwrap();

        assert!(!super::plan(&p, u64::MAX / 2).ok());
    }
}
