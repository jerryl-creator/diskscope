//! Folders of the person using diskscope, also while it runs elevated.
//!
//! Started with `sudo` or `pkexec` (or the "Restart as administrator"
//! button), diskscope runs as root but still belongs to the user who asked:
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

/// The user who ran `sudo` or `pkexec`, if diskscope runs as root for them.
#[cfg(unix)]
pub fn invoker() -> Option<Invoker> {
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } != 0 {
        return None;
    }
    // DISKSCOPE_UID: set by the background health check's systemd unit.
    let uid = ["PKEXEC_UID", "SUDO_UID", "DISKSCOPE_UID"]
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

/// `~/.config/diskscope` or `%APPDATA%\diskscope`.
pub fn config_dir() -> PathBuf {
    if cfg!(windows) {
        return std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(home).join("diskscope");
    }
    xdg("XDG_CONFIG_HOME", ".config").join("diskscope")
}

/// `~/.local/share/diskscope` or `%LOCALAPPDATA%\diskscope`.
pub fn data_dir() -> PathBuf {
    if cfg!(windows) {
        return std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(home).join("diskscope");
    }
    xdg("XDG_DATA_HOME", ".local/share").join("diskscope")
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
