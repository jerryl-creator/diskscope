//! Makes startup failures visible. The release build has no console on
//! Windows, so errors and panics go to a log file and a message box.

use std::io::Write;
use std::path::PathBuf;

/// `%TEMP%\diskscope-gui.log` on Windows, `$TMPDIR/diskscope-gui.log` elsewhere.
pub fn log_path() -> PathBuf {
    std::env::temp_dir().join("diskscope-gui.log")
}

pub fn log(msg: &str) {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(log_path()) {
        let _ = writeln!(f, "[{secs}] {msg}");
    }
    if cfg!(debug_assertions) {
        eprintln!("{msg}");
    }
}

/// Logs `msg` and shows it in an error box.
pub fn fatal(msg: &str) {
    log(&format!("FATAL: {msg}"));
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
        let w = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
        let (text, title) = (w(msg), w("diskscope"));
        unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR) };
    }
    #[cfg(not(windows))]
    eprintln!("{msg}");
}

pub fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let bt = std::backtrace::Backtrace::force_capture();
        log(&format!("PANIC: {info}\n{bt}"));
        fatal(&format!(
            "diskscope stopped because of an internal error:\n\n{info}\n\nDetails were saved to {}",
            log_path().display()
        ));
    }));
}

/// Remembers which renderer is starting, so a launch that dies hard
/// (no panic, no error) can be detected on the next start.
fn state_path() -> PathBuf {
    std::env::temp_dir().join("diskscope-gui.state")
}

pub fn set_state(s: &str) {
    let _ = std::fs::write(state_path(), s);
}

/// The renderer the previous launch was starting when it died, if any.
pub fn crashed_renderer() -> Option<String> {
    let s = std::fs::read_to_string(state_path()).ok()?;
    s.strip_prefix("trying:").map(str::to_string)
}
