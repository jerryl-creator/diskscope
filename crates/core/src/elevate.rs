//! Restarting DiskSight with administrator rights.
//!
//! * Linux GUI: `pkexec` shows the desktop's password dialog and starts a
//!   new copy as root with the display variables passed on. The new copy
//!   creates `DISKSIGHT_READY_FILE` once its window is up, so the old one
//!   only closes when the restart really happened.
//! * Linux TUI: the terminal is handed to `sudo disksight …`.
//! * Windows: the UAC prompt ("runas"), for both front ends.
//!
//! The elevated copy keeps using the user's settings and folders through
//! [`crate::userdirs`] (`PKEXEC_UID` / `SUDO_UID`).

use std::io;
use std::path::Path;

/// Env var naming the file an elevated GUI creates once its window is open.
pub const READY_VAR: &str = "DISKSIGHT_READY_FILE";

/// Whether a restart as administrator is possible and useful here.
pub fn available() -> bool {
    // Searching PATH stats a dozen folders; the desktop app asks every frame.
    static TOOL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let tool = *TOOL.get_or_init(|| {
        #[cfg(unix)]
        let t = which("pkexec").is_some() || which("sudo").is_some();
        #[cfg(not(unix))]
        let t = cfg!(windows);
        t
    });
    crate::is_elevated() == Some(false) && tool
}

#[cfg(unix)]
pub(crate) fn which(prog: &str) -> Option<std::path::PathBuf> {
    std::env::var_os("PATH")?
        .to_str()?
        .split(':')
        .map(|d| Path::new(d).join(prog))
        .find(|p| p.is_file())
}

/// The command to type when the restart is not possible.
pub fn manual_command(gui: bool) -> String {
    let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_else(|_| "disksight".into());
    if cfg!(windows) {
        crate::t!("Right-click DiskSight and choose \"Run as administrator\"").into()
    } else if gui {
        crate::tf!("sudo --preserve-env=WAYLAND_DISPLAY,XDG_RUNTIME_DIR,DISPLAY,XAUTHORITY {exe}")
    } else {
        crate::tf!("sudo {exe}")
    }
}

/// Starts the GUI again as root through pkexec. The returned child is
/// pkexec itself: it exits with 126 or 127 when the password dialog is
/// cancelled or fails, and keeps running while the new GUI does.
#[cfg(unix)]
pub fn spawn_gui(args: &[String], ready: &Path) -> io::Result<std::process::Child> {
    let exe = std::env::current_exe()?;
    if which("pkexec").is_none() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            crate::tf!("pkexec is not installed. Run this in a terminal instead:\n{}", manual_command(true)),
        ));
    }
    let _ = std::fs::remove_file(ready);
    // pkexec clears the environment: pass on what a window needs.
    let mut cmd = std::process::Command::new("pkexec");
    cmd.arg("env");
    for k in ["DISPLAY", "WAYLAND_DISPLAY", "XDG_RUNTIME_DIR", "XAUTHORITY", "XDG_SESSION_TYPE", "XDG_CURRENT_DESKTOP", "LANG"] {
        if let Some(v) = std::env::var_os(k) {
            let mut kv = std::ffi::OsString::from(format!("{k}="));
            kv.push(v);
            cmd.arg(kv);
        }
    }
    let mut kv = std::ffi::OsString::from(format!("{READY_VAR}="));
    kv.push(ready);
    cmd.arg(kv).arg(exe).args(args);
    cmd.stdin(std::process::Stdio::null()).spawn()
}

/// Replaces this process with `sudo <this program> <args>` in the same
/// terminal. Only returns if that could not be started.
#[cfg(unix)]
pub fn exec_sudo(args: &[String]) -> io::Error {
    use std::os::unix::process::CommandExt;
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(e) => return e,
    };
    std::process::Command::new("sudo").arg(exe).args(args).exec()
}

/// Starts this program again through the UAC prompt. Blocks until the
/// prompt is answered; `Err` with `PermissionDenied` when it was declined.
#[cfg(windows)]
pub fn runas(args: &[String]) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::{SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW};
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let wide = |s: &std::ffi::OsStr| s.encode_wide().chain(Some(0)).collect::<Vec<u16>>();
    let exe = std::env::current_exe()?;
    let params: Vec<String> = args.iter().map(|a| quote(a)).collect();
    let (verb, file, params) = (wide("runas".as_ref()), wide(exe.as_os_str()), wide(params.join(" ").as_ref()));
    // SAFETY: the struct is plain data; every pointer refers to a live,
    // NUL-terminated buffer for the duration of the call.
    let ok = unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOASYNC;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.lpParameters = params.as_ptr();
        info.nShow = SW_SHOWNORMAL;
        ShellExecuteExW(&mut info)
    };
    if ok != 0 {
        return Ok(());
    }
    let e = io::Error::last_os_error();
    // ERROR_CANCELLED: the user said no.
    if e.raw_os_error() == Some(1223) {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, crate::t!("the administrator prompt was declined")));
    }
    Err(e)
}

/// Quotes one argument for a Windows command line.
#[cfg(any(windows, test))]
fn quote(a: &str) -> String {
    if !a.is_empty() && !a.contains([' ', '\t', '"']) {
        return a.to_string();
    }
    let mut out = String::from("\"");
    let mut slashes = 0;
    for c in a.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(slashes * 2 + 1));
                out.push('"');
                slashes = 0;
                continue;
            }
            _ => {
                out.push_str(&"\\".repeat(slashes));
                slashes = 0;
                out.push(c);
                continue;
            }
        }
    }
    out.push_str(&"\\".repeat(slashes * 2));
    out.push('"');
    out
}

/// Called by a freshly started elevated GUI once its window exists.
pub fn signal_ready() {
    if let Some(p) = std::env::var_os(READY_VAR) {
        let _ = std::fs::write(&p, b"ready");
        crate::userdirs::give_to_user(Path::new(&p));
    }
}

#[cfg(test)]
mod tests {
    /// Runs spawn_gui against a stand-in `pkexec` that records its
    /// arguments (changes PATH, so it runs alone: `--ignored`).
    #[cfg(unix)]
    #[test]
    #[ignore]
    fn pkexec_command_line() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/ptest/fake-pkexec");
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("args.txt");
        let fake = dir.join("pkexec");
        std::fs::write(&fake, format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\n", log.display())).unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        // SAFETY: this ignored test runs on its own; nothing else reads PATH meanwhile.
        unsafe { std::env::set_var("PATH", format!("{}:{}", dir.display(), std::env::var("PATH").unwrap())) };
        let ready = dir.join("ready");
        let status = super::spawn_gui(&["--tab".into(), "health".into()], &ready).unwrap().wait().unwrap();
        assert!(status.success());
        let args = std::fs::read_to_string(&log).unwrap();
        let lines: Vec<&str> = args.lines().collect();
        println!("{args}");
        assert_eq!(lines[0], "env");
        assert!(lines.iter().any(|l| l.starts_with("DISKSIGHT_READY_FILE=") && l.ends_with("/ready")));
        assert!(lines.iter().any(|l| l.starts_with("XDG_RUNTIME_DIR=")));
        assert_eq!(&lines[lines.len() - 2..], ["--tab", "health"]);
    }

    #[test]
    fn windows_quoting() {
        assert_eq!(super::quote("--tab"), "--tab");
        assert_eq!(super::quote(r"C:\My Files"), r#""C:\My Files""#);
        assert_eq!(super::quote(r"C:\dir\"), r"C:\dir\");
        assert_eq!(super::quote(r"C:\my dir\"), r#""C:\my dir\\""#);
        assert_eq!(super::quote(r#"a "b""#), r#""a \"b\"""#);
        assert_eq!(super::quote(""), r#""""#);
    }
}
