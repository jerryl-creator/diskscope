//! "Restart as administrator": any page can ask through [`button`]; the
//! app starts the elevated copy and closes once that copy is up.

use diskscope_core::{t, tf};
use crate::icons;
use crate::theme::{YELLOW, pal};
use diskscope_core::elevate;
use eframe::egui::{self, RichText};
#[cfg(unix)]
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Instant;

static REQUESTED: AtomicBool = AtomicBool::new(false);

/// "Restart as administrator", or the command to type when that is not
/// possible. Shows nothing when already elevated.
pub fn button(ui: &mut egui::Ui) {
    if diskscope_core::is_elevated() != Some(false) {
        return;
    }
    if elevate::available() {
        let b = egui::Button::new(RichText::new(tf!("{}  Restart as administrator", icons::SHIELD_CHECK)).color(YELLOW));
        if ui.add(b).on_hover_text(t!("Opens a new window with administrator rights on the same page")).clicked() {
            REQUESTED.store(true, Relaxed);
        }
    } else {
        let p = pal(ui);
        ui.label(RichText::new(tf!("Needs administrator rights: {}", elevate::manual_command(true))).small().color(p.weak));
    }
}

/// Asks for a restart (from places that draw their own control).
pub fn request() {
    REQUESTED.store(true, Relaxed);
}

/// A restart in progress.
pub struct Elevating {
    #[cfg(unix)]
    child: std::process::Child,
    #[cfg(unix)]
    ready: PathBuf,
    #[cfg(windows)]
    rx: std::sync::mpsc::Receiver<std::io::Result<()>>,
    since: Instant,
}

pub enum Poll {
    Waiting,
    /// The new window is up: close this one.
    Done,
    /// Not restarted, with why.
    Failed(String),
}

impl Elevating {
    /// Starts the restart if one was requested.
    pub fn take_request(args: Vec<String>) -> Option<Result<Elevating, String>> {
        if !REQUESTED.swap(false, Relaxed) {
            return None;
        }
        Some(Self::start(args))
    }

    #[cfg(unix)]
    fn start(args: Vec<String>) -> Result<Elevating, String> {
        let ready = std::env::temp_dir().join(format!("diskscope-ready-{}", std::process::id()));
        let child = elevate::spawn_gui(&args, &ready).map_err(|e| e.to_string())?;
        Ok(Elevating { child, ready, since: Instant::now() })
    }

    #[cfg(windows)]
    fn start(args: Vec<String>) -> Result<Elevating, String> {
        // The UAC prompt blocks the calling thread until it is answered.
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(elevate::runas(&args));
        });
        Ok(Elevating { rx, since: Instant::now() })
    }

    #[cfg(not(any(unix, windows)))]
    fn start(_args: Vec<String>) -> Result<Elevating, String> {
        Err(t!("Not supported on this system").into())
    }

    pub fn poll(&mut self) -> Poll {
        #[cfg(unix)]
        {
            if self.ready.exists() {
                let _ = std::fs::remove_file(&self.ready);
                return Poll::Done;
            }
            match self.child.try_wait() {
                Ok(None) => Poll::Waiting,
                // 126: dialog dismissed, 127: not authorised / failed.
                Ok(Some(s)) if matches!(s.code(), Some(126 | 127)) => Poll::Failed(t!("Not restarted: permission was not given.").into()),
                Ok(Some(s)) => Poll::Failed(tf!("The administrator window closed before it opened ({s}).")),
                Err(e) => Poll::Failed(e.to_string()),
            }
        }
        #[cfg(windows)]
        {
            match self.rx.try_recv() {
                Ok(Ok(())) => Poll::Done,
                Ok(Err(e)) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                    Poll::Failed(t!("Not restarted: the administrator prompt was declined.").into())
                }
                Ok(Err(e)) => Poll::Failed(tf!("Could not restart as administrator: {e}")),
                Err(std::sync::mpsc::TryRecvError::Empty) => Poll::Waiting,
                Err(_) => Poll::Failed(t!("Could not restart as administrator.").into()),
            }
        }
        #[cfg(not(any(unix, windows)))]
        {
            Poll::Failed(t!("Not supported on this system").into())
        }
    }

    /// The waiting dialog.
    pub fn show(&self, ctx: &egui::Context) {
        egui::Modal::new(egui::Id::unique("elevating")).show(ctx, |ui| {
            let p = pal(ui);
            ui.set_width(420.0);
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new(t!("Waiting for permission…")).strong());
            });
            ui.add_space(6.0);
            let how = if cfg!(windows) { t!("Answer the Windows administrator prompt.") } else { t!("Enter your password in the system dialog.") };
            ui.label(RichText::new(tf!("{how} A new diskscope window opens on this page, and this one closes.")).color(p.weak));
            if self.since.elapsed().as_secs() > 60 {
                ui.label(RichText::new(t!("No answer yet? The dialog may be behind other windows.")).small().color(p.weak));
            }
        });
    }
}

impl Drop for Elevating {
    fn drop(&mut self) {
        #[cfg(unix)]
        let _ = std::fs::remove_file(&self.ready);
    }
}
