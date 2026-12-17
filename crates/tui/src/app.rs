//! TUI state and key handling.

use disksight_core::{drives, prealloc, scan, smart, surface, trash, units};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Usage,
    Drives,
    Health,
    Surface,
    Partitions,
    Recovery,
}

impl Tab {
    pub const ALL: [Tab; 6] = [Tab::Usage, Tab::Drives, Tab::Health, Tab::Surface, Tab::Partitions, Tab::Recovery];
    pub fn title(self) -> &'static str {
        match self {
            Tab::Usage => "Usage",
            Tab::Drives => "Drives",
            Tab::Health => "Health",
            Tab::Surface => "Tests",
            Tab::Partitions => "Partitions",
            Tab::Recovery => "Recovery",
        }
    }
}

pub struct Running {
    pub progress: Arc<scan::Progress>,
    pub rx: Receiver<std::io::Result<scan::Node>>,
    pub started: Instant,
}

pub enum Modal {
    Help,
    Trash { plan: trash::Plan, idx: Vec<usize> },
    Prealloc(PreallocForm),
}

pub struct PreallocForm {
    pub path: String,
    pub size: String,
    /// 0 = path, 1 = size.
    pub field: usize,
    /// Dry-run result; when set, the form waits for y / e / Esc.
    pub plan: Option<prealloc::Plan>,
    pub error: Option<String>,
}

pub struct App {
    pub tab: Tab,
    pub quit: bool,
    /// Quit, then start again with sudo (Linux; Windows uses UAC directly).
    #[cfg_attr(windows, allow(dead_code))]
    pub restart_admin: bool,
    pub modal: Option<Modal>,
    pub flash: Option<(String, Instant)>,
    /// Colour theme (Ctrl+T cycles it).
    pub look: crate::look::Look,

    // Usage
    pub root_path: PathBuf,
    pub tree: Option<scan::Node>,
    pub running: Option<Running>,
    pub scan_error: Option<String>,
    /// Child-index path from the root to the folder being viewed.
    pub nav: Vec<usize>,
    pub cursor: usize,
    /// First visible row in the usage list (updated while drawing).
    pub scroll: std::cell::Cell<usize>,
    pub sort_by_name: bool,

    // Drives / Health / Surface
    pub disks: Vec<drives::Disk>,
    pub disk_error: Option<String>,
    pub disk_sel: usize,
    pub health: HashMap<String, Result<smart::Health, String>>,
    /// Saved readings and trend alerts per disk, loaded with its health.
    pub history: HashMap<String, (Vec<disksight_core::history::Sample>, Vec<disksight_core::history::Alert>)>,
    pub surface: Option<Arc<surface::Scan>>,
    pub parts: crate::parts::Parts,
    /// Recovery tab (caches what it reads while drawing).
    pub rescue: std::cell::RefCell<crate::rescue::Rescue>,
    /// Speed test and fill & verify (Tests tab).
    pub checks: crate::checks::Checks,
}

impl App {
    pub fn new(root: PathBuf) -> Self {
        let mut app = App {
            tab: Tab::Usage,
            quit: false,
            restart_admin: false,
            modal: None,
            flash: None,
            look: crate::look::Look::Terminal,
            root_path: root,
            tree: None,
            running: None,
            scan_error: None,
            nav: Vec::new(),
            cursor: 0,
            scroll: Default::default(),
            sort_by_name: false,
            disks: Vec::new(),
            disk_error: None,
            disk_sel: 0,
            health: HashMap::new(),
            history: HashMap::new(),
            surface: None,
            parts: Default::default(),
            rescue: Default::default(),
            checks: Default::default(),
        };
        app.reload_disks();
        app.start_scan();
        app
    }

    pub fn flash(&mut self, msg: impl Into<String>) {
        self.flash = Some((msg.into(), Instant::now()));
    }

    // ------------------------------------------------------------ usage

    pub fn start_scan(&mut self) {
        if let Some(r) = &self.running {
            r.progress.cancel();
        }
        let progress = Arc::new(scan::Progress::default());
        let (tx, rx) = channel();
        let (p, path) = (progress.clone(), self.root_path.clone());
        std::thread::spawn(move || {
            let _ = tx.send(scan::scan(&path, &scan::ScanOptions::default(), &p));
        });
        self.running = Some(Running {
            progress,
            rx,
            started: Instant::now(),
        });
        self.scan_error = None;
    }

    /// Called every tick: collects a finished scan.
    pub fn tick(&mut self) {
        self.parts.tick();
        if let Some(r) = &self.running {
            match r.rx.try_recv() {
                Ok(res) => {
                    let secs = r.started.elapsed().as_secs_f32();
                    self.running = None;
                    match res {
                        Ok(mut tree) => {
                            if self.sort_by_name {
                                tree.sort_by_name();
                            }
                            self.flash(format!(
                                "Scanned {} files in {secs:.1}s",
                                tree.files
                            ));
                            self.tree = Some(tree);
                            self.nav.clear();
                            self.cursor = 0;
                        }
                        Err(e) => self.scan_error = Some(e.to_string()),
                    }
                }
                Err(TryRecvError::Disconnected) => self.running = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        self.rescue.get_mut().tick();
        if self.flash.as_ref().is_some_and(|(_, t)| t.elapsed().as_secs() > 4) {
            self.flash = None;
        }
    }

    pub fn current(&self) -> Option<&scan::Node> {
        self.tree.as_ref()?.at(&self.nav)
    }

    pub fn current_path(&self) -> PathBuf {
        match &self.tree {
            Some(t) => scan::path_of(&self.root_path, t, &self.nav),
            None => self.root_path.clone(),
        }
    }

    fn selected_idx(&self) -> Option<Vec<usize>> {
        let cur = self.current()?;
        (self.cursor < cur.children.len()).then(|| {
            let mut p = self.nav.clone();
            p.push(self.cursor);
            p
        })
    }

    fn usage_key(&mut self, k: KeyEvent) {
        let len = self.current().map_or(0, |n| n.children.len());
        match k.code {
            KeyCode::Up | KeyCode::Char('k') => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => {
                self.cursor = (self.cursor + 1).min(len.saturating_sub(1))
            }
            KeyCode::PageUp => self.cursor = self.cursor.saturating_sub(15),
            KeyCode::PageDown => self.cursor = (self.cursor + 15).min(len.saturating_sub(1)),
            KeyCode::Home | KeyCode::Char('g') => self.cursor = 0,
            KeyCode::End | KeyCode::Char('G') => self.cursor = len.saturating_sub(1),
            KeyCode::Right | KeyCode::Enter | KeyCode::Char('l') => {
                if let Some(c) = self.current().and_then(|n| n.children.get(self.cursor))
                    && c.is_dir && !c.children.is_empty() {
                        self.nav.push(self.cursor);
                        self.cursor = 0;
                    }
            }
            KeyCode::Left | KeyCode::Backspace | KeyCode::Char('h') => {
                if let Some(i) = self.nav.pop() {
                    self.cursor = i;
                } else if let Some(parent) = self.root_path.parent().map(Path::to_path_buf) {
                    // Above the scan root: rescan the parent folder.
                    self.root_path = parent;
                    self.start_scan();
                }
            }
            KeyCode::Char('r') => self.start_scan(),
            KeyCode::Esc => {
                if let Some(r) = &self.running {
                    r.progress.cancel();
                }
            }
            KeyCode::Char('n') => {
                self.sort_by_name = !self.sort_by_name;
                if let Some(t) = &mut self.tree {
                    if self.sort_by_name {
                        t.sort_by_name();
                    } else {
                        t.sort_by_size();
                    }
                    // Indices changed: go back to the top.
                    self.nav.clear();
                    self.cursor = 0;
                }
                self.flash(if self.sort_by_name { "Sorted by name" } else { "Sorted by size" });
            }
            KeyCode::Char('d') | KeyCode::Delete => {
                if let (Some(idx), Some(tree)) = (self.selected_idx(), &self.tree) {
                    let n = tree.at(&idx).unwrap();
                    let path = scan::path_of(&self.root_path, tree, &idx);
                    self.modal = Some(Modal::Trash {
                        plan: trash::plan(&path, n.size, n.files),
                        idx,
                    });
                }
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------ disks

    pub fn reload_disks(&mut self) {
        match drives::list() {
            Ok(d) => {
                self.disks = d;
                self.disk_error = None;
            }
            Err(e) => self.disk_error = Some(e.to_string()),
        }
        self.disk_sel = self.disk_sel.min(self.disks.len().saturating_sub(1));
    }

    pub fn disk(&self) -> Option<&drives::Disk> {
        self.disks.get(self.disk_sel)
    }

    fn load_health(&mut self, force: bool) {
        let Some(d) = self.disk().cloned() else { return };
        if force || !self.health.contains_key(&d.name) {
            let r = disksight_core::history::read_smart(&d).map_err(|e| e.to_string());
            let samples = disksight_core::history::read(&d);
            let alerts = disksight_core::history::alerts(&samples);
            self.history.insert(d.name.clone(), (samples, alerts));
            self.health.insert(d.name, r);
        }
    }

    /// Arguments that reopen the same folder.
    pub fn restart_args(&self) -> Vec<String> {
        vec![self.root_path.display().to_string()]
    }

    /// "!": restart as administrator (sudo in this terminal, or UAC).
    fn request_admin(&mut self) {
        use disksight_core::elevate;
        if !elevate::available() {
            self.flash(format!("Run as administrator: {}", elevate::manual_command(false)));
            return;
        }
        #[cfg(windows)]
        match elevate::runas(&self.restart_args()) {
            Ok(()) => self.quit = true,
            Err(e) => self.flash(format!("Not restarted: {e}")),
        }
        #[cfg(not(windows))]
        {
            self.restart_admin = true;
            self.quit = true;
        }
    }

    fn move_disk(&mut self, delta: isize) {
        let n = self.disks.len();
        if n > 0 {
            self.disk_sel = (self.disk_sel as isize + delta).rem_euclid(n as isize) as usize;
        }
    }

    fn surface_running(&self) -> bool {
        self.surface.as_ref().is_some_and(|s| !s.is_finished())
    }

    // ------------------------------------------------------------ keys

    pub fn key(&mut self, k: KeyEvent) {
        if k.modifiers.contains(KeyModifiers::CONTROL) && k.code == KeyCode::Char('c') {
            self.quit = true;
            return;
        }
        if k.modifiers.contains(KeyModifiers::CONTROL) && k.code == KeyCode::Char('t') {
            self.look = self.look.next();
            crate::look::save(self.look);
            self.flash(format!("Theme: {} (Ctrl+T for the next one)", self.look.label()));
            return;
        }
        if self.modal.is_some() {
            self.modal_key(k);
            return;
        }
        if self.tab == Tab::Surface && self.checks.typing {
            self.checks.key(k, &self.disks, &self.health);
            return;
        }
        // Typed paths on the Recovery tab take every key.
        if self.tab == Tab::Recovery && self.rescue.get_mut().input.is_some() {
            self.recovery_key(k);
            return;
        }
        // Partition dialogs take every key (paths and names are typed there).
        if self.tab == Tab::Partitions && self.parts.dialog.is_some() {
            let disk = self.disks.get(self.disk_sel).cloned();
            if let Some(msg) = self.parts.key(k, disk.as_ref()) {
                self.flash(msg);
            }
            return;
        }
        match k.code {
            KeyCode::Char('q') => {
                self.quit = true;
                return;
            }
            KeyCode::Char('?') => {
                self.modal = Some(Modal::Help);
                return;
            }
            KeyCode::Char('!') if disksight_core::is_elevated() == Some(false) => {
                self.request_admin();
                return;
            }
            KeyCode::Char(c @ '1'..='6') => {
                self.set_tab(Tab::ALL[c as usize - '1' as usize]);
                return;
            }
            KeyCode::Tab => {
                let i = Tab::ALL.iter().position(|t| *t == self.tab).unwrap();
                self.set_tab(Tab::ALL[(i + 1) % Tab::ALL.len()]);
                return;
            }
            KeyCode::BackTab => {
                let i = Tab::ALL.iter().position(|t| *t == self.tab).unwrap();
                self.set_tab(Tab::ALL[(i + Tab::ALL.len() - 1) % Tab::ALL.len()]);
                return;
            }
            KeyCode::Char('p') => {
                self.open_prealloc();
                return;
            }
            _ => {}
        }
        match self.tab {
            Tab::Usage => self.usage_key(k),
            Tab::Drives => match k.code {
                KeyCode::Up | KeyCode::Char('k') => self.move_disk(-1),
                KeyCode::Down | KeyCode::Char('j') => self.move_disk(1),
                KeyCode::Enter => self.set_tab(Tab::Health),
                KeyCode::Char('s') => self.set_tab(Tab::Surface),
                KeyCode::Char('r') => {
                    self.reload_disks();
                    self.flash("Drive list refreshed");
                }
                _ => {}
            },
            Tab::Health => match k.code {
                KeyCode::Left | KeyCode::Up | KeyCode::Char('h' | 'k') => {
                    self.move_disk(-1);
                    self.load_health(false);
                }
                KeyCode::Right | KeyCode::Down | KeyCode::Char('l' | 'j') => {
                    self.move_disk(1);
                    self.load_health(false);
                }
                KeyCode::Char('r') => self.load_health(true),
                _ => {}
            },
            Tab::Surface if matches!(k.code, KeyCode::Char('b' | 'v' | 's')) && !self.surface_running() => {
                use crate::checks::Mode;
                self.checks.mode = match k.code {
                    KeyCode::Char('b') => Mode::Speed,
                    KeyCode::Char('v') => Mode::Verify,
                    _ => Mode::Surface,
                };
            }
            Tab::Surface if self.checks.mode != crate::checks::Mode::Surface => self.checks.key(k, &self.disks, &self.health),
            Tab::Surface => match k.code {
                KeyCode::Left | KeyCode::Char('h') if !self.surface_running() => {
                    self.move_disk(-1);
                    self.surface = None;
                }
                KeyCode::Right | KeyCode::Char('l') if !self.surface_running() => {
                    self.move_disk(1);
                    self.surface = None;
                }
                KeyCode::Enter | KeyCode::Char(' ') if !self.surface_running() => {
                    if let Some(d) = self.disk() {
                        self.surface = Some(surface::start(d));
                    }
                }
                KeyCode::Char('x') | KeyCode::Esc => {
                    if let Some(s) = &self.surface {
                        s.stop();
                    }
                }
                _ => {}
            },
            Tab::Recovery => self.recovery_key(k),
            Tab::Partitions => match k.code {
                KeyCode::Left | KeyCode::Right | KeyCode::Char('h' | 'l') => {
                    if self.parts.image.is_some() {
                        self.flash("Editing an image file: press O to return to disks");
                    } else if self.parts.pending() {
                        self.flash("Pending changes: press c to clear them before switching disk");
                    } else {
                        let d = if matches!(k.code, KeyCode::Left | KeyCode::Char('h')) { -1 } else { 1 };
                        self.move_disk(d);
                        let disk = self.disk().cloned();
                        self.parts.load(disk.as_ref());
                    }
                }
                _ => {
                    let disk = self.disk().cloned();
                    if let Some(msg) = self.parts.key(k, disk.as_ref()) {
                        self.flash(msg);
                    }
                }
            },
        }
    }

    fn recovery_key(&mut self, k: KeyEvent) {
        let mut extras = self.surface_extras();
        extras.extend(self.checks.extras());
        let out = self.rescue.get_mut().key(k, &self.disks, &mut self.disk_sel, &self.health, &extras);
        if let Some(crate::rescue::Out::Restore { image, ops }) = out {
            let disk = self.disk().cloned();
            let msg = self.parts.queue(disk.as_ref(), image, ops);
            self.tab = Tab::Partitions;
            self.flash(msg);
        }
    }

    /// Surface-scan results for the diagnostics report.
    fn surface_extras(&self) -> Vec<disksight_core::report::Extra> {
        let Some(s) = self.surface.as_ref().filter(|s| s.is_finished()) else { return Vec::new() };
        let bad = s.bad.lock().unwrap();
        let mut lines = vec![format!(
            "{}: {} of {} read, {} block(s) with read errors",
            s.disk_name,
            units::human(s.done.load(std::sync::atomic::Ordering::Relaxed)),
            units::human(s.total),
            s.count(surface::Cell::Error)
        )];
        if !bad.is_empty() {
            lines.push(format!("Unreadable LBAs ({}): {}", bad.len(), bad.iter().take(50).map(u64::to_string).collect::<Vec<_>>().join(", ")));
        }
        vec![disksight_core::report::Extra { title: "Surface scan".into(), lines }]
    }

    fn set_tab(&mut self, t: Tab) {
        self.tab = t;
        if t == Tab::Health {
            self.load_health(false);
        }
        if t == Tab::Partitions && self.parts.editor.is_none() {
            let disk = self.disk().cloned();
            self.parts.load(disk.as_ref());
        }
    }

    fn open_prealloc(&mut self) {
        let dir = match self.tab {
            Tab::Usage => self.current_path(),
            _ => self
                .disk()
                .and_then(|d| d.partitions.iter().find_map(|p| p.mount.clone()))
                .filter(|m| m != "[swap]")
                .map(PathBuf::from)
                .unwrap_or_else(|| self.root_path.clone()),
        };
        self.modal = Some(Modal::Prealloc(PreallocForm {
            path: dir.join("reserved.bin").to_string_lossy().into_owned(),
            size: "1G".into(),
            field: 1,
            plan: None,
            error: None,
        }));
    }

    fn modal_key(&mut self, k: KeyEvent) {
        let Some(modal) = self.modal.take() else { return };
        match modal {
            Modal::Help => {} // any key closes
            Modal::Trash { plan, idx } => match k.code {
                KeyCode::Char('y') if plan.ok() => match trash::apply(&plan) {
                    Ok(()) => {
                        if let Some(t) = &mut self.tree {
                            t.remove(&idx);
                        }
                        let len = self.current().map_or(0, |n| n.children.len());
                        self.cursor = self.cursor.min(len.saturating_sub(1));
                        self.flash(format!("Moved to trash: {}", plan.path.display()));
                    }
                    Err(e) => self.flash(format!("Trash failed: {e}")),
                },
                KeyCode::Char('n') | KeyCode::Esc | KeyCode::Char('q') => {}
                _ => self.modal = Some(Modal::Trash { plan, idx }),
            },
            Modal::Prealloc(mut f) => {
                if k.code == KeyCode::Esc {
                    return;
                }
                if let Some(plan) = &f.plan {
                    match k.code {
                        KeyCode::Char('y') if plan.ok() => {
                            match prealloc::apply(plan) {
                                Ok(()) => {
                                    self.flash(format!(
                                        "Reserved {} at {}",
                                        units::human(plan.size),
                                        plan.path.display()
                                    ));
                                    self.reload_disks();
                                }
                                Err(e) => self.flash(format!("Preallocate failed: {e}")),
                            }
                            return;
                        }
                        KeyCode::Char('e') | KeyCode::Backspace => f.plan = None,
                        _ => {}
                    }
                    self.modal = Some(Modal::Prealloc(f));
                    return;
                }
                let field = if f.field == 0 { &mut f.path } else { &mut f.size };
                match k.code {
                    KeyCode::Tab | KeyCode::Up | KeyCode::Down | KeyCode::BackTab => {
                        f.field ^= 1
                    }
                    KeyCode::Backspace => {
                        field.pop();
                    }
                    KeyCode::Char(c) => field.push(c),
                    KeyCode::Enter => match units::parse(&f.size) {
                        Some(sz) => {
                            f.error = None;
                            f.plan = Some(prealloc::plan(Path::new(f.path.trim()), sz));
                        }
                        None => f.error = Some("size not understood (try 10G, 512M)".into()),
                    },
                    _ => {}
                }
                self.modal = Some(Modal::Prealloc(f));
            }
        }
    }

    pub fn on_quit(&self) {
        if let Some(r) = &self.running {
            r.progress.cancel();
        }
        if let Some(s) = &self.surface {
            s.stop();
        }
        self.rescue.borrow().stop_all();
        self.checks.stop_all();
    }
}
