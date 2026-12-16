//! Background health checks: read SMART for every drive on a schedule,
//! add the readings to the history, and show a desktop notification when
//! a new problem appears. Without this the history only grows while
//! someone has DiskSight open with administrator rights.
//!
//! * Linux: a systemd timer (daily, and 10 minutes after boot) runs
//!   `disksight --check-health` as root. `DISKSIGHT_UID` in the unit makes
//!   the readings land in that user's history folder, and notifications go
//!   to their desktop session (`notify-send`).
//! * Windows: a Task Scheduler task runs `disksight-gui.exe --check-health`
//!   daily with highest privileges as the user who set it up; the GUI
//!   program has no console, so nothing flashes, and a problem shows a
//!   message box.

use crate::drives::{self, Disk};
use crate::history::{self, Alert};
use crate::smart::Status;
use std::io;
use std::path::PathBuf;

/// Name of the systemd units / scheduled task.
pub const NAME: &str = "disksight-health";
/// Their name before 0.8, when the app was called diskscope.
const OLD: &str = "diskscope-health";

/// What one run found.
#[derive(Debug, Default)]
pub struct Report {
    /// One line per drive.
    pub lines: Vec<String>,
    /// Problems not notified before: (drive, alert).
    pub new: Vec<(String, Alert)>,
}

impl Report {
    pub fn text(&self) -> String {
        self.lines.join("\n")
    }
}

fn label(d: &Disk) -> String {
    format!("{} ({})", d.model.trim(), d.name)
}

/// Reads SMART for every drive, records the readings and works out which
/// alerts are new since the last notification.
pub fn run() -> io::Result<Report> {
    let disks = drives::list()?;
    let mut report = Report::default();
    let seen = load_notified();
    let mut now_keys = Vec::new();
    // Drives read this time; the others keep what was notified before.
    let mut read_ok = Vec::new();
    for d in &disks {
        match history::read_smart(d) {
            Ok(h) => {
                let file = history::path_for(d).display().to_string();
                read_ok.push(file.clone());
                let samples = history::read(d);
                let alerts = history::alerts(&samples);
                report.lines.push(crate::tf!("{}: {}, {} reading(s){}",
                    label(d),
                    h.status.label(),
                    samples.len(),
                    if alerts.is_empty() { String::new() } else { crate::tf!(", {} warning(s)", alerts.len()) }
                ));
                for a in alerts {
                    // One key per drive and topic, with its level: a counter
                    // that keeps rising is told once, and again if it gets worse.
                    let key = format!("{file}\t{}\t{}", a.topic, a.level.label());
                    now_keys.push(key.clone());
                    if !seen.contains(&key) {
                        report.new.push((label(d), a));
                    }
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Unsupported => report.lines.push(crate::tf!("{}: no SMART (normal for USB drives)", label(d))),
            Err(e) => report.lines.push(format!("{}: {e}", label(d))),
        }
    }
    let kept = seen.into_iter().filter(|k| !read_ok.iter().any(|f| k.split('\t').next() == Some(f.as_str())));
    now_keys.extend(kept);
    if !read_ok.is_empty() {
        save_notified(&now_keys);
    }
    Ok(report)
}

fn notified_path() -> PathBuf {
    history::dir().join("notified.txt")
}

fn load_notified() -> Vec<String> {
    std::fs::read_to_string(notified_path()).map(|t| t.lines().map(str::to_string).collect()).unwrap_or_default()
}

fn save_notified(keys: &[String]) {
    let _ = crate::userdirs::write(&notified_path(), (keys.join("\n") + "\n").as_bytes());
}

/// Notification title and body for new alerts.
pub fn message(new: &[(String, Alert)]) -> (String, String) {
    let worst = new.iter().map(|(_, a)| a.level).max().unwrap_or(Status::Warning);
    let title = match worst {
        Status::Failing => crate::t!("DiskSight: a drive is failing"),
        _ => crate::t!("DiskSight: drive health warning"),
    };
    let body = new.iter().map(|(d, a)| format!("{d}: {}", a.text)).collect::<Vec<_>>().join("\n");
    (title.to_string(), body)
}

/// Shows a desktop notification (best effort). Under root, it is sent to
/// the user's session.
pub fn notify(title: &str, body: &str) -> io::Result<()> {
    #[cfg(windows)]
    {
        crate::win::message_box(title, body);
        Ok(())
    }
    #[cfg(unix)]
    {
        use std::process::Command;
        let mut cmd = match crate::userdirs::invoker() {
            Some(i) => {
                // Root (systemd timer): run notify-send as the user, on their session bus.
                let mut c = Command::new("runuser");
                c.args(["-u", &user_name(i.uid).unwrap_or_else(|| i.uid.to_string()), "--", "env"])
                    .arg(format!("DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/{}/bus", i.uid))
                    .arg("notify-send");
                c
            }
            None => Command::new("notify-send"),
        };
        let status = cmd.args(["--app-name=DiskSight", "--icon=disksight", "--urgency=critical", title, body]).status()?;
        if status.success() { Ok(()) } else { Err(io::Error::other(crate::tf!("notify-send failed ({status})"))) }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (title, body);
        Err(io::ErrorKind::Unsupported.into())
    }
}

#[cfg(unix)]
fn user_name(uid: u32) -> Option<String> {
    let passwd = std::fs::read_to_string("/etc/passwd").ok()?;
    passwd.lines().find_map(|l| {
        let f: Vec<&str> = l.split(':').collect();
        (f.len() >= 3 && f[2].parse() == Ok(uid)).then(|| f[0].to_string())
    })
}

/// `--check-health`: run, print, notify about anything new. The exit code
/// is 0 unless the check itself could not run.
pub fn main() -> i32 {
    match run() {
        Ok(r) => {
            println!("{}", r.text());
            if !r.new.is_empty() {
                let (title, body) = message(&r.new);
                println!("\n{title}\n{body}");
                if let Err(e) = notify(&title, &body) {
                    eprintln!("notification not shown: {e}");
                }
            }
            0
        }
        Err(e) => {
            eprintln!("health check failed: {e}");
            1
        }
    }
}

// ------------------------------------------------------------ scheduling

/// Whether the scheduled check is set up (under either name).
pub fn installed() -> bool {
    installed_as(NAME) || installed_as(OLD)
}

fn installed_as(name: &str) -> bool {
    #[cfg(windows)]
    {
        schtasks(&["/Query", "/TN", name]).is_ok()
    }
    #[cfg(not(windows))]
    {
        unit_dir().join(format!("{name}.timer")).exists()
    }
}

/// A check set up before the rename runs the old program, which the new
/// installers remove: set it up again for this one. Needs administrator
/// rights; does nothing otherwise.
pub fn upgrade_old() {
    if crate::is_elevated() == Some(true) && installed_as(OLD) && !installed_as(NAME) {
        let _ = install();
    }
}

#[cfg(not(windows))]
fn unit_dir() -> PathBuf {
    PathBuf::from("/etc/systemd/system")
}

/// Sets up the daily check running this program. Needs administrator
/// rights; `uid` is the user whose history and desktop it serves.
pub fn install() -> io::Result<()> {
    let exe = std::env::current_exe()?;
    #[cfg(windows)]
    {
        let tr = crate::tf!("\"{}\" --check-health", exe.display());
        schtasks(&["/Create", "/F", "/TN", NAME, "/TR", &tr, "/SC", "DAILY", "/ST", "12:00", "/RL", "HIGHEST"])?;
        let _ = remove_as(OLD);
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let uid = crate::userdirs::invoker()
            .map(|i| i.uid)
            .ok_or_else(|| io::Error::other(crate::t!("run this with sudo (or Restart as administrator) as the user whose desktop should get the warnings")))?;
        if crate::elevate::which("systemctl").is_none() {
            return Err(io::Error::new(io::ErrorKind::Unsupported, crate::t!("systemd was not found; schedule `disksight --check-health` as root with your own tool")));
        }
        std::fs::write(unit_dir().join(format!("{NAME}.service")), service_unit(&exe, uid))?;
        std::fs::write(unit_dir().join(format!("{NAME}.timer")), TIMER_UNIT)?;
        systemctl(&["daemon-reload"])?;
        systemctl(&["enable", "--now", &format!("{NAME}.timer")])?;
        if installed_as(OLD) {
            let _ = remove_as(OLD);
        }
        Ok(())
    }
}

#[cfg(not(windows))]
fn service_unit(exe: &std::path::Path, uid: u32) -> String {
    crate::tf!("[Unit]\nDescription=DiskSight drive health check\n\n[Service]\nType=oneshot\nEnvironment=DISKSIGHT_UID={uid}\nExecStart=\"{}\" --check-health\nNice=10\nIOSchedulingClass=idle\n",
        exe.display()
    )
}

#[cfg(not(windows))]
const TIMER_UNIT: &str = "[Unit]\nDescription=Daily DiskSight drive health check\n\n[Timer]\nOnBootSec=10min\nOnUnitActiveSec=1d\nPersistent=true\n\n[Install]\nWantedBy=timers.target\n";

/// Removes the scheduled check (under either name).
pub fn remove() -> io::Result<()> {
    if installed_as(OLD) {
        remove_as(OLD)?;
    }
    if installed_as(NAME) || !cfg!(windows) {
        remove_as(NAME)?;
    }
    Ok(())
}

fn remove_as(name: &str) -> io::Result<()> {
    #[cfg(windows)]
    {
        schtasks(&["/Delete", "/F", "/TN", name]).map(|_| ())
    }
    #[cfg(not(windows))]
    {
        let _ = systemctl(&["disable", "--now", &format!("{name}.timer")]);
        for ext in ["timer", "service"] {
            let p = unit_dir().join(format!("{name}.{ext}"));
            if p.exists() {
                std::fs::remove_file(p)?;
            }
        }
        systemctl(&["daemon-reload"])
    }
}

/// A short line about the schedule for the UI.
pub fn describe() -> String {
    if !installed() {
        return crate::t!("Off: readings are only saved while DiskSight is open with administrator rights.").into();
    }
    if cfg!(windows) {
        crate::t!("On: Task Scheduler checks all drives daily at 12:00 and shows a message if a problem appears.").into()
    } else {
        crate::t!("On: a systemd timer checks all drives daily (and 10 minutes after boot) and notifies your desktop if a problem appears.").into()
    }
}

#[cfg(not(windows))]
fn systemctl(args: &[&str]) -> io::Result<()> {
    let out = std::process::Command::new("systemctl").args(args).output()?;
    if out.status.success() {
        Ok(())
    } else {
        Err(io::Error::other(crate::tf!("systemctl {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim())))
    }
}

#[cfg(windows)]
fn schtasks(args: &[&str]) -> io::Result<String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new("schtasks").args(args).creation_flags(CREATE_NO_WINDOW).output()?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(io::Error::other(String::from_utf8_lossy(&out.stderr).trim().to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The generated units pass `systemd-analyze verify` (when available).
    #[cfg(not(windows))]
    #[test]
    fn systemd_units_verify() {
        let Some(analyze) = crate::elevate::which("systemd-analyze") else { return };
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/ptest/units-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = std::env::current_exe().unwrap();
        std::fs::write(dir.join(format!("{NAME}.service")), service_unit(&exe, 1000)).unwrap();
        std::fs::write(dir.join(format!("{NAME}.timer")), TIMER_UNIT).unwrap();
        let out = std::process::Command::new(analyze)
            .arg("verify")
            .arg(dir.join(format!("{NAME}.timer")))
            .arg(dir.join(format!("{NAME}.service")))
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn message_names_drive_and_problem() {
        let a = Alert { level: Status::Failing, text: "Reallocated sectors rose from 0 to 12".into(), topic: "Reallocated sectors".into() };
        let (title, body) = message(&[("KINGSTON SA400 (sda)".into(), a)]);
        assert_eq!(title, "DiskSight: a drive is failing");
        assert_eq!(body, "KINGSTON SA400 (sda): Reallocated sectors rose from 0 to 12");
    }
}
