//! Folders of the person using DiskSight, also while it runs elevated.
//!
//! Started with `sudo` or `pkexec` (or the "Restart as administrator"
//! button), DiskSight runs as root but still belongs to the user who asked:
//! settings, health history and reports go to *their* folders and are
//! handed back to them, instead of ending up in root's home.

use std::path::{Path, PathBuf};

/// The user behind `sudo` / `pkexec` when running as root.
#[cfg(unix)]
#[derive(Debug, Clone)]
pub struct Invoker {
    pub uid: u32,
    pub gid: u32,
    pub home: PathBuf,
}

/// The user who ran `sudo` or `pkexec`, if DiskSight runs as root for them.
#[cfg(unix)]
pub fn invoker() -> Option<Invoker> {
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } != 0 {
        return None;
    }
    // DISKSIGHT_UID: set by the background health check's systemd unit.
    // DISKSCOPE_UID: the same, from a unit set up before the rename.
    let uid = ["PKEXEC_UID", "SUDO_UID", "DISKSIGHT_UID", "DISKSCOPE_UID"]
        .iter()
        .find_map(|k| std::env::var(k).ok()?.parse::<u32>().ok())
        .filter(|&u| u != 0)?;
    let passwd = std::fs::read_to_string("/etc/passwd").ok()?;
    passwd.lines().find_map(|l| {
        let f: Vec<&str> = l.split(':').collect();
        (f.len() >= 6 && f[2].parse() == Ok(uid)).then(|| Invoker {
            uid,
            gid: f[3].parse().unwrap_or(uid),
            home: PathBuf::from(f[5]),
        })
    })
}

/// The user's home folder.
pub fn home() -> PathBuf {
    #[cfg(unix)]
    if let Some(i) = invoker() {
        return i.home;
    }
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn xdg(var: &str, fallback: &str) -> PathBuf {
    #[cfg(unix)]
    if let Some(i) = invoker() {
        // Root's XDG variables point at root's folders: use the user's.
        return i.home.join(fallback);
    }
    std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home().join(fallback))
}

/// `~/.config/disksight` or `%APPDATA%\disksight`.
pub fn config_dir() -> PathBuf {
    if cfg!(windows) {
        return std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(home).join("disksight");
    }
    xdg("XDG_CONFIG_HOME", ".config").join("disksight")
}

/// `~/.local/share/disksight` or `%LOCALAPPDATA%\disksight`.
pub fn data_dir() -> PathBuf {
    if cfg!(windows) {
        return std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(home).join("disksight");
    }
    xdg("XDG_DATA_HOME", ".local/share").join("disksight")
}

/// The app's name before 0.8.
pub const OLD_NAME: &str = "diskscope";

/// Moves settings, health history and partition-table backups from the
/// folders the app used as diskscope (before 0.8) to its own, once. Run
/// first thing; anything that cannot be moved is left where it is.
pub fn migrate_old_name() {
    let mut dirs = vec![config_dir(), data_dir()];
    if std::env::var_os("DISKSIGHT_BACKUP_DIR").is_none()
        && let Some(base) = crate::partition::io::backup_dir().parent()
    {
        dirs.push(base.to_path_buf()); // root's own folder when run with sudo
    }
    for new in dirs {
        let Some(old) = new.parent().map(|p| p.join(OLD_NAME)) else { continue };
        if old != new && old.is_dir() {
            move_into(&old, &new);
        }
    }
}

/// `old` becomes `new`; when `new` exists already, what it lacks is moved
/// in, and `old` is removed once empty.
fn move_into(old: &Path, new: &Path) {
    if !new.exists() {
        if std::fs::rename(old, new).is_ok() {
            return;
        }
        let _ = std::fs::create_dir_all(new);
    }
    let Ok(rd) = std::fs::read_dir(old) else { return };
    for e in rd.flatten() {
        let to = new.join(e.file_name());
        if to.exists() {
            if e.path().is_dir() && to.is_dir() {
                move_into(&e.path(), &to);
            }
        } else {
            let _ = std::fs::rename(e.path(), &to);
        }
    }
    let _ = std::fs::remove_dir(old); // only if empty
}

/// The user's Documents folder, or their home if there is none.
pub fn documents() -> PathBuf {
    let h = home();
    let docs = h.join("Documents");
    if docs.is_dir() { docs } else { h }
}

/// Hands a file or folder written as root back to the user (no-op otherwise).
pub fn give_to_user(path: &Path) {
    #[cfg(unix)]
    if let Some(i) = invoker() {
        let _ = std::os::unix::fs::chown(path, Some(i.uid), Some(i.gid));
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// Creates `dir` and its missing parents, each owned by the user.
pub fn create_dir(dir: &Path) -> std::io::Result<()> {
    let mut missing = Vec::new();
    let mut d = dir;
    while !d.exists() {
        missing.push(d.to_path_buf());
        match d.parent() {
            Some(p) => d = p,
            None => break,
        }
    }
    std::fs::create_dir_all(dir)?;
    for m in missing.iter().rev() {
        give_to_user(m);
    }
    Ok(())
}

/// Writes `data` to `path` atomically (temporary file, then rename),
/// creating the folder, and leaves both owned by the user.
pub fn write(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        create_dir(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, data)?;
    give_to_user(&tmp);
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_folders_move_over_without_overwriting() {
        let t = std::env::temp_dir().join(format!("disksight-migrate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        let (old, new) = (t.join(OLD_NAME), t.join("disksight"));
        std::fs::create_dir_all(old.join("history")).unwrap();
        std::fs::write(old.join("settings"), "theme=paper").unwrap();
        std::fs::write(old.join("history/a.log"), "1").unwrap();
        // First start: a plain rename.
        move_into(&old, &new);
        assert!(!old.exists());
        assert_eq!(std::fs::read_to_string(new.join("history/a.log")).unwrap(), "1");
        // The old version ran again and wrote more: merged, nothing replaced.
        std::fs::create_dir_all(old.join("history")).unwrap();
        std::fs::write(old.join("settings"), "theme=old").unwrap();
        std::fs::write(old.join("history/b.log"), "2").unwrap();
        move_into(&old, &new);
        assert_eq!(std::fs::read_to_string(new.join("settings")).unwrap(), "theme=paper");
        assert_eq!(std::fs::read_to_string(new.join("history/b.log")).unwrap(), "2");
        let _ = std::fs::remove_dir_all(t);
    }
}
