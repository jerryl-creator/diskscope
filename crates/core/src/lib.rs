//! disksight-core: the platform layer shared by the TUI and the GUI.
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
//! * [`cloning`]  – copy a whole drive onto another (used space, verified)
//! * [`lost`]     – find partitions missing from the table
//! * [`recover`]  – NTFS file recovery (deleted and existing files)
//! * [`report`]   – HTML diagnostics report
//! * [`assistant`] – guided recovery steps

pub mod assistant;
pub mod autocheck;
pub mod bench;
pub mod category;
pub mod cloning;
pub mod cleanup;
pub mod drives;
#[cfg(debug_assertions)]
pub mod fault;
pub mod elevate;
#[cfg(test)]
mod fuzz;
pub mod fsprobe;
pub mod history;
pub mod i18n;
pub mod identity;
pub mod imaging;
pub mod layout;
pub mod lost;
pub mod ntfs;
pub mod partition;
pub mod platform;
pub mod prealloc;
pub mod preview;
pub mod rawio;
pub mod remap;
pub mod recover;
pub mod report;
pub mod scan;
pub mod selftest;
pub mod smart;
pub mod surface;
pub mod task;
pub mod trash;
pub mod units;
pub mod usbsmart;
pub mod userdirs;
pub mod verify;

#[cfg(windows)]
mod win;

/// Keeps the computer from going to sleep while the guard lives (a long
/// copy). Windows only; elsewhere a no-op.
pub fn keep_awake() -> impl Drop {
    struct Awake;
    impl Drop for Awake {
        fn drop(&mut self) {
            #[cfg(windows)]
            unsafe {
                windows_sys::Win32::System::Power::SetThreadExecutionState(windows_sys::Win32::System::Power::ES_CONTINUOUS);
            }
        }
    }
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Power::{ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState};
        SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED);
    }
    Awake
}

/// True when running as root (Unix) or as Administrator (Windows).
/// Asked once: it cannot change while the program runs, and the desktop
/// app asks every frame.
pub fn is_elevated() -> Option<bool> {
    static ONCE: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    *ONCE.get_or_init(|| {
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
    })
}

/// Hint shown next to "permission denied" errors.
pub const ELEVATE_HINT: &str = if cfg!(windows) {
    "run as Administrator"
} else {
    "run with sudo"
};

/// [`ELEVATE_HINT`] in the chosen language.
pub fn elevate_hint() -> &'static str {
    i18n::tr(ELEVATE_HINT)
}
