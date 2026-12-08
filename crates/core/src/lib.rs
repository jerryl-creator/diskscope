//! diskscope-core: the platform layer shared by the TUI and the GUI.
//!
//! * [`scan`]     – parallel directory-size scanner
//! * [`drives`]   – disks, partitions, sector sizes, free space
//! * [`smart`]    – native SMART / NVMe health log reader
//! * [`surface`]  – read-only surface (bad-sector) scan of a whole disk
//! * [`prealloc`] – reserve blocks for a new file (dry-run first)
//! * [`trash`]    – move scanned entries to the OS trash (dry-run first)
//! * [`partition`] – GPT / MBR table editing with backup (dry-run first)
//! * [`identity`] – firmware, TRIM, link speed, namespaces, endurance
//! * [`layout`]   – storage map: partitions, filesystems, alignment, stacks
//! * [`imaging`]  – ddrescue-style disk imaging with a resumable map
//! * [`lost`]     – find partitions missing from the table
//! * [`recover`]  – NTFS file recovery (deleted and existing files)
//! * [`report`]   – HTML diagnostics report
//! * [`assistant`] – guided recovery steps

pub mod assistant;
pub mod autocheck;
pub mod bench;
pub mod category;
pub mod cleanup;
pub mod drives;
pub mod elevate;
#[cfg(test)]
mod fuzz;
pub mod fsprobe;
pub mod history;
pub mod identity;
pub mod imaging;
pub mod layout;
pub mod lost;
pub mod ntfs;
pub mod partition;
pub mod prealloc;
pub mod preview;
pub mod rawio;
pub mod recover;
pub mod report;
pub mod scan;
pub mod selftest;
pub mod smart;
pub mod surface;
pub mod task;
pub mod trash;
pub mod units;
pub mod userdirs;
pub mod verify;

#[cfg(windows)]
mod win;

/// True when running as root (Unix) or as Administrator (Windows).
pub fn is_elevated() -> Option<bool> {
    #[cfg(unix)]
    {
        Some(unsafe { libc::geteuid() } == 0)
    }
    #[cfg(windows)]
    {
        Some(win::is_elevated())
    }
    #[cfg(not(any(unix, windows)))]
    {
        None
    }
}

/// Hint shown next to "permission denied" errors.
pub const ELEVATE_HINT: &str = if cfg!(windows) {
    "run as Administrator"
} else {
    "run with sudo"
};
