//! DiskSight desktop app (egui).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod checks;
mod clone_view;
mod details;
mod elevation;
mod files_view;
mod guide;
mod history_view;
mod icons;
mod info;
mod jobs;
mod parts;
mod perf;
mod platform;
mod preview_view;
mod recovery;
mod remap_view;
mod thumbs;
mod report;
mod settings;
mod theme;
mod treemap;
mod widgets;

use disksight_core::{t, tf};
use disksight_core::surface::{self, Cell};
use disksight_core::units::human;
use disksight_core::{cleanup, drives, prealloc, scan, smart, trash, units};
use std::collections::BTreeSet;
use eframe::egui::{self, Align2, Color32, FontId, RichText, Sense, vec2};
use theme::{GREEN, RED, YELLOW, card, pal};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

/// Startup options from the command line.
#[derive(Clone)]
struct Startup {
    /// Folder to scan at start; `None` opens the Overview.
    root: Option<PathBuf>,
    tab: Tab,
    image: Option<PathBuf>,
    theme: Option<theme::ThemeName>,
    /// Sub-page from `--tab` (drive-info, storage-map, image, lost, files, report).
    page: Option<String>,
    /// `--recover-image FILE`: open Recover files on a disk image.
    recover_image: Option<PathBuf>,
}

fn main() {
    perf::start();
    report::install_panic_hook();
    // Before 0.8 the app was called diskscope: take its settings along.
    disksight_core::userdirs::migrate_old_name();
    disksight_core::autocheck::upgrade_old();
    // The scheduled health check (Windows Task Scheduler runs the GUI
    // program because it has no console window to flash).
    if std::env::args().nth(1).as_deref() == Some("--check-health") {
        std::process::exit(disksight_core::autocheck::main());
    }
    // disksight-gui [PATH] [--tab usage|health|drive-info|storage-map|surface|partitions|
    //                       tests|speed|verify|recovery|image|lost|files|clone|report|
    //                       start|start-recover|start-health|start-space]
    // With no arguments it opens on the guided start (unless turned off).
    //               [--image FILE] [--renderer wgpu|glow]
    //               [--theme midnight|graphite|frost|paper]
    let mut root = None;
    let mut tab = None;
    let mut image = None;
    let mut recover_image: Option<PathBuf> = None;
    let mut theme_pref = None;
    let mut page = None;
    let mut renderer = std::env::var("DISKSIGHT_RENDERER").or_else(|_| std::env::var("DISKSCOPE_RENDERER")).ok();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--theme" {
            theme_pref = args.next().as_deref().and_then(theme::ThemeName::parse);
        } else if a == "--image" {
            image = args.next().map(PathBuf::from);
        } else if a == "--recover-image" {
            recover_image = args.next().map(PathBuf::from);
        } else if a == "--renderer" {
            renderer = args.next();
        } else if a == "--tab" {
            let v = args.next();
            page = v.clone();
            tab = Some(match v.as_deref() {
                Some("drive-info" | "storage-map" | "history") => Tab::Health,
                Some("speed" | "verify" | "tests") => Tab::Surface,
                Some("image" | "lost" | "files" | "clone" | "report" | "assistant") => Tab::Recovery,
                Some("usage" | "space") => Tab::Usage,
                Some("health") => Tab::Health,
                Some("surface") => Tab::Surface,
                Some("partitions") => Tab::Partitions,
                Some("recovery") => Tab::Recovery,
                _ => Tab::Overview,
            });
        } else {
            root = Some(PathBuf::from(a));
        }
    }
    let tab = tab.unwrap_or(if root.is_some() { Tab::Usage } else { Tab::Overview });
    let forced = match renderer.as_deref() {
        Some("glow" | "opengl" | "gl") => Some(eframe::Renderer::Glow),
        Some("wgpu" | "dx12" | "vulkan") => Some(eframe::Renderer::Wgpu),
        _ => None,
    };
    let tab = if recover_image.is_some() { Tab::Recovery } else { tab };
    let s = Startup { root, tab, image, theme: theme_pref, page, recover_image };
    report::log(&tf!("start: version {} root {:?}", env!("CARGO_PKG_VERSION"), s.root));

    // OpenGL first, wgpu (DirectX 12 / Vulkan) second. OpenGL has mature
    // drivers everywhere and no shader compiler on the main thread; on
    // Linux it also opened the window ~70 ms sooner and used ~65 MB less
    // memory than Vulkan (measured with DISKSIGHT_PERF). If the previous
    // launch died while starting a renderer, try the other one first.
    let mut order = match forced {
        Some(r) => vec![r],
        None => vec![eframe::Renderer::Glow, eframe::Renderer::Wgpu],
    };
    if let Some(dead) = report::crashed_renderer()
        && forced.is_none()
    {
        report::log(&tf!("previous launch died while starting {dead}; trying the other renderer first"));
        order.sort_by_key(|r| format!("{r:?}") == dead);
    }
    perf::mark("arguments read");
    let mut errors = Vec::new();
    for r in order {
        report::log(&tf!("trying renderer {r:?}"));
        report::set_state(&format!("trying:{r:?}"));
        match run(&s, r) {
            Ok(()) => {
                report::log(t!("exited normally"));
                return;
            }
            Err(e) => {
                report::set_state(&format!("failed:{r:?}"));
                report::log(&tf!("renderer {r:?} failed: {e}"));
                errors.push(format!("{r:?}: {e}"));
            }
        }
    }
    report::fatal(&tf!("DiskSight could not open its window.\n\n{}\n\nThis usually means the graphics driver is missing or too old. \
         Updating the GPU driver normally fixes it.\n\nLog: {}",
        errors.join("\n"),
        report::log_path().display()
    ));
}

fn run(s: &Startup, renderer: eframe::Renderer) -> eframe::Result {
    let options = eframe::NativeOptions {
        renderer,
        viewport: egui::ViewportBuilder::default()
            .with_title("DiskSight")
            .with_app_id("disksight")
            .with_icon(std::sync::Arc::new(
                eframe::icon_data::from_png_bytes(include_bytes!("../../../packaging/disksight-256.png"))
                    .expect("bundled icon is a valid PNG"),
            ))
            .with_inner_size(window_size())
            .with_min_inner_size([640.0, 400.0]),
        ..Default::default()
    };
    let s = s.clone();
    eframe::run_native(
        "disksight",
        options,
        Box::new(move |cc| {
            perf::mark(&format!("window created ({renderer:?})"));
            report::log(&tf!("window created ({renderer:?})"));
            report::set_state(&format!("ok:{renderer:?}"));
            let saved = settings::Settings::load();
            // Before the fonts: Chinese needs one more.
            disksight_core::i18n::set(saved.language.as_deref().and_then(disksight_core::i18n::Lang::parse).unwrap_or_else(disksight_core::i18n::Lang::system));
            theme::install(&cc.egui_ctx);
            if let Some(c) = saved.accent.as_deref().and_then(theme::from_hex) {
                theme::set_accent(&cc.egui_ctx, Some(c));
            }
            if let Some(z) = saved.zoom.as_deref().and_then(|z| z.parse::<f32>().ok()) {
                cc.egui_ctx.set_zoom_factor(z.clamp(ZOOM_MIN, ZOOM_MAX));
            }
            perf::mark("settings, language and theme");
            let plain = s.page.is_none() && s.root.is_none() && s.image.is_none() && s.recover_image.is_none();
            let mut app = App::new(s.root);
            perf::mark("app created (drives listed)");
            app.zoom_seen = cc.egui_ctx.zoom_factor();
            app.theme_dark = saved.theme_dark.filter(|t| t.palette().dark).unwrap_or(theme::ThemeName::Aurora);
            app.theme_light = saved.theme_light.filter(|t| !t.palette().dark).unwrap_or(theme::ThemeName::Paper);
            // First run (nothing saved) follows the system; --theme wins for this run.
            app.follow_system = s.theme.is_none()
                && match saved.follow_system.as_deref() {
                    Some(v) => v == "on",
                    None => saved.theme.is_none(),
                };
            if app.follow_system {
                app.sync_system_theme(&cc.egui_ctx);
            } else {
                theme::apply(&cc.egui_ctx, s.theme.or(saved.theme).unwrap_or(theme::ThemeName::Aurora));
            }
            app.sidebar = match saved.sidebar.as_deref() {
                Some("full") => Sidebar::Full,
                Some("top") => Sidebar::Top,
                Some("rail") => Sidebar::Rail,
                _ => Sidebar::Drives,
            };
            app.details = saved.details.as_deref() != Some("off");
            theme::set_density(&cc.egui_ctx, saved.density.as_deref() == Some("compact"));
            match saved.usage_mode.as_deref() {
                Some("list") => app.usage_mode = UsageMode::List,
                Some("files") => app.usage_mode = UsageMode::Files,
                _ => {}
            }
            if app.path_input.is_empty()
                && let Some(p) = &saved.last_path
            {
                app.path_input = p.clone();
            }
            app.recovery.remember_dest(saved.recover_dest.as_deref());
            // A scan started from the command line already set last_path.
            let started = app.settings.last_path.take();
            app.settings = saved;
            if started.is_some() {
                app.settings.last_path = started;
                app.settings.save();
            }
            app.tab = s.tab;
            // A folder given on the command line opens outside any drive.
            app.drive_ctx = s.tab != Tab::Usage;
            // --tab space: the first drive's Space tab (drives layout).
            if s.page.as_deref() == Some("space") && app.running.is_none() {
                app.drive_ctx = true;
                app.scan_drive();
            }
            // A plain launch opens on the guided start, unless turned off.
            app.guiding = plain && app.settings.start.as_deref() != Some("tools");
            if let Some(img) = s.image {
                app.parts.set_image(img);
            }
            if let Some(img) = &s.recover_image {
                let disks = app.disks.clone();
                app.recovery.open_recover_image(img, &disks);
            }
            if s.tab == Tab::Health {
                app.load_health(false);
            }
            match s.page.as_deref() {
                Some("drive-info") => app.health_page = HealthPage::Info,
                Some("storage-map") => app.health_page = HealthPage::Map,
                Some("history") => app.health_page = HealthPage::History,
                Some("speed") => app.test_page = TestPage::Speed,
                Some("verify") => app.test_page = TestPage::Verify,
                Some("image") => app.recovery.page = recovery::Page::Image,
                Some("lost") => app.recovery.page = recovery::Page::Lost,
                Some("files") => app.recovery.page = recovery::Page::Files,
                Some("clone") => app.recovery.page = recovery::Page::Clone,
                Some("report") => app.recovery.page = recovery::Page::Report,
                Some("appearance") => app.appearance_open = true,
                Some("start") => app.guiding = true,
                Some(g @ ("start-recover" | "start-health" | "start-space")) => {
                    app.guiding = true;
                    app.guide.goal = Some(match g {
                        "start-recover" => guide::Goal::Recover,
                        "start-health" => guide::Goal::Health,
                        _ => guide::Goal::Space,
                    });
                }
                _ => {}
            }
            if s.tab == Tab::Partitions && app.disk_sel == 0 {
                app.disk_sel = app.first_non_system();
            }
            report::log(&tf!("ready: {} disk(s)", app.disks.len()));
            perf::mark("ready");
            // Started by "Restart as administrator": tell the old window.
            disksight_core::elevate::signal_ready();
            Ok(Box::new(app))
        }),
    )
}


#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tab {
    Overview,
    Usage,
    Health,
    Surface,
    Partitions,
    Recovery,
}

/// Where a click on a job in the tray goes.
#[derive(Clone, Copy)]
enum Go {
    Tab(Tab),
    Test(TestPage),
    Recovery(recovery::Page),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TestPage {
    Surface,
    Speed,
    Verify,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HealthPage {
    Smart,
    History,
    Info,
    Map,
}

enum Modal {
    Trash { plan: trash::Plan, idx: Vec<usize> },
    /// Several items (multi-select or cleanup); full index paths.
    TrashMany { items: Vec<(trash::Plan, Vec<usize>)> },
    Prealloc { path: String, size: String, plan: Option<prealloc::Plan>, error: Option<String> },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sidebar {
    /// Drives listed on the left; each drive's pages as tabs.
    Drives,
    Rail,
    Full,
    Top,
}

/// Collapsed and expanded width of the icon rail, and the hover delay.
const RAIL_W: f32 = 64.0;
const RAIL_OPEN_W: f32 = 210.0;
const RAIL_DELAY: Duration = Duration::from_millis(150);

const NAV: [(Tab, &str, &str); 6] = [
    (Tab::Overview, icons::HOUSE, "Overview"),
    (Tab::Usage, icons::CHART_PIE_SLICE, "Usage"),
    (Tab::Health, icons::HEARTBEAT, "Health"),
    (Tab::Surface, icons::GAUGE, "Tests"),
    (Tab::Partitions, icons::SQUARES_FOUR, "Partitions"),
    (Tab::Recovery, icons::LIFEBUOY, "Recovery"),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum UsageMode {
    Treemap,
    List,
    Files,
}

struct Running {
    progress: Arc<scan::Progress>,
    rx: Receiver<std::io::Result<scan::Node>>,
}

struct App {
    /// The guided start ("What would you like to do?"), shown full-window
    /// while `guiding`.
    guide: guide::Guide,
    guiding: bool,
    tab: Tab,
    modal: Option<Modal>,
    toast: Option<(String, Instant)>,

    path_input: String,
    root_path: PathBuf,
    tree: Option<scan::Node>,
    running: Option<Running>,
    /// Drives layout: a drive is picked (its tabs show), not Folders or
    /// Recovery from the lower part of the list.
    drive_ctx: bool,
    /// Drives layout: the drive whose largest volume the Space tab scanned.
    drive_scanned: Option<String>,
    scan_error: Option<String>,
    nav: Vec<usize>,
    selected: Option<usize>,
    usage_mode: UsageMode,
    settings: settings::Settings,
    files: files_view::FilesView,
    sidebar: Sidebar,
    /// Details panel beside the treemap.
    details: bool,
    details_cache: details::Cache,
    /// Extra selected children of the current folder (Ctrl+click).
    multi: BTreeSet<usize>,
    /// Cleanup suggestions for the scanned tree, by tree generation.
    cleanup: Option<(u64, Vec<cleanup::Suggestion>)>,
    cleanup_open: bool,
    cleanup_checked: BTreeSet<usize>,
    appearance_open: bool,
    /// Switch between `theme_dark` and `theme_light` with the system mode.
    follow_system: bool,
    theme_dark: theme::ThemeName,
    theme_light: theme::ThemeName,
    /// System mode last applied, to notice when it changes.
    system_seen: Option<egui::Theme>,
    /// Zoom factor last saved (Ctrl + / Ctrl - / Ctrl 0 change it).
    zoom_seen: f32,
    /// When the pointer started resting on the rail (for the open delay).
    rail_hover_since: Option<Instant>,
    /// Bumped whenever the tree changes (new scan, item trashed).
    tree_gen: u64,
    /// The last scan read the NTFS master file table directly.
    scan_fast: bool,
    /// Why the fast scan was not used, if it was tried.
    scan_note: Option<String>,

    disks: Vec<drives::Disk>,
    disk_error: Option<String>,
    disk_sel: usize,
    health: HashMap<String, Result<smart::Health, String>>,
    health_rx: Option<Receiver<(String, Result<smart::Health, String>)>>,
    /// Disks whose SMART read is still running in the background.
    health_pending: usize,
    surface: Option<Arc<surface::Scan>>,
    remap: remap_view::RemapUi,
    parts: parts::PartsUi,
    health_page: HealthPage,
    info: info::InfoCache,
    recovery: recovery::RecoveryUi,
    test_page: TestPage,
    checks: checks::ChecksUi,
    history: history_view::HistoryUi,
    /// "Restart as administrator" waiting for the new window.
    elevating: Option<elevation::Elevating>,
    perf: perf::Frames,
    /// Recovery sources for the guided start, until the drive list changes.
    guide_sources: Option<Vec<disksight_core::recover::Source>>,
}

/// Zoom range for the Appearance dialog and saved settings.
const ZOOM_MIN: f32 = 0.6;
const ZOOM_MAX: f32 = 2.5;

impl App {
    fn new(root: Option<PathBuf>) -> Self {
        let root = root.map(|r| disksight_core::scan::clean_path(std::fs::canonicalize(&r).unwrap_or(r)));
        let start_scan = root.is_some();
        let root = root.unwrap_or_default();
        let mut app = App {
            tab: Tab::Overview,
            modal: None,
            toast: None,
            path_input: root.display().to_string(),
            root_path: root,
            tree: None,
            running: None,
            scan_error: None,
            nav: Vec::new(),
            selected: None,
            usage_mode: UsageMode::Treemap,
            settings: settings::Settings::default(),
            files: Default::default(),
            sidebar: Sidebar::Drives,
            drive_ctx: !start_scan,
            drive_scanned: None,
            details: true,
            details_cache: None,
            multi: BTreeSet::new(),
            cleanup: None,
            cleanup_open: false,
            cleanup_checked: BTreeSet::new(),
            appearance_open: false,
            follow_system: false,
            theme_dark: theme::ThemeName::Aurora,
            theme_light: theme::ThemeName::Paper,
            system_seen: None,
            zoom_seen: 1.0,
            rail_hover_since: None,
            tree_gen: 0,
            scan_fast: false,
            scan_note: None,
            disks: Vec::new(),
            disk_error: None,
            disk_sel: 0,
            health: HashMap::new(),
            guide: Default::default(),
            guiding: false,
            health_rx: None,
            health_pending: 0,
            surface: None,
            remap: Default::default(),
            parts: Default::default(),
            health_page: HealthPage::Smart,
            info: Default::default(),
            recovery: Default::default(),
            test_page: TestPage::Surface,
            checks: Default::default(),
            history: Default::default(),
            elevating: None,
            perf: Default::default(),
            guide_sources: None,
        };
        app.path_input.clear();
        app.reload_disks();
        app.load_all_health();
        if start_scan {
            app.path_input = app.root_path.display().to_string();
            app.start_scan();
        }
        app
    }

    /// Reads SMART for every disk on a background thread (Overview cards).
    fn load_all_health(&mut self) {
        let disks = self.disks.clone();
        self.health_pending = disks.len();
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            for d in disks {
                let r = disksight_core::history::read_smart(&d).map_err(|e| e.to_string());
                if tx.send((d.name, r)).is_err() {
                    return;
                }
            }
        });
        self.health_rx = Some(rx);
    }

    /// Index of the first disk that is not the system disk (or 0).
    fn first_non_system(&self) -> usize {
        self.disks.iter().position(|d| !d.is_system).unwrap_or(0)
    }

    fn scan_path(&mut self, path: PathBuf) {
        // A folder of your choosing: out of the drives layout's drive tabs.
        self.drive_ctx = false;
        self.drive_scanned = None;
        self.root_path = path;
        self.tab = Tab::Usage;
        self.start_scan();
    }

    fn toast(&mut self, s: impl Into<String>) {
        self.toast = Some((s.into(), Instant::now()));
    }

    /// Writes settings to disk if they changed.
    fn persist(&mut self) {
        let mode = match self.usage_mode {
            UsageMode::List => "list",
            UsageMode::Treemap => "treemap",
            UsageMode::Files => "files",
        };
        // Runs every frame: compare before allocating anything.
        if self.settings.usage_mode.as_deref() != Some(mode) {
            self.settings.usage_mode = Some(mode.into());
            self.settings.save();
        }
    }

    fn start_scan(&mut self) {
        if let Some(r) = &self.running {
            r.progress.cancel();
        }
        let progress = Arc::new(scan::Progress::default());
        let (tx, rx) = channel();
        let (p, path) = (progress.clone(), self.root_path.clone());
        std::thread::spawn(move || {
            let _ = tx.send(scan::scan(&path, &scan::ScanOptions::default(), &p));
        });
        self.running = Some(Running { progress, rx });
        self.settings.last_path = Some(self.root_path.display().to_string());
        self.settings.save();
        self.scan_error = None;
        self.path_input = self.root_path.display().to_string();
    }

    fn poll(&mut self) {
        if let Some(r) = &self.running
            && let Ok(res) = r.rx.try_recv() {
                self.scan_fast = r.progress.fast.load(Relaxed);
                self.scan_note = r.progress.note.lock().unwrap().clone();
                self.running = None;
                match res {
                    Ok(t) => {
                        // Freeing a big old tree takes a while (15 ms for
                        // 350k files): do it off the UI thread.
                        if let Some(old) = self.tree.replace(t) {
                            std::thread::spawn(move || drop(old));
                        }
                        self.tree_gen += 1;
                        self.multi.clear();
                        self.nav.clear();
                        self.selected = None;
                    }
                    Err(e) => self.scan_error = Some(e.to_string()),
                }
            }
        if let Some(rx) = &self.health_rx {
            while let Ok((name, r)) = rx.try_recv() {
                self.health.insert(name, r);
                self.health_pending = self.health_pending.saturating_sub(1);
            }
        }
        if self.toast.as_ref().is_some_and(|(_, t)| t.elapsed() > Duration::from_secs(4)) {
            self.toast = None;
        }
    }

    fn reload_disks(&mut self) {
        self.guide_sources = None;
        match drives::list() {
            Ok(d) => {
                self.disks = d;
                self.disk_error = None;
            }
            Err(e) => self.disk_error = Some(e.to_string()),
        }
        self.disk_sel = self.disk_sel.min(self.disks.len().saturating_sub(1));
    }

    fn current(&self) -> Option<&scan::Node> {
        self.tree.as_ref()?.at(&self.nav)
    }

    fn current_path(&self) -> PathBuf {
        match &self.tree {
            Some(t) => scan::path_of(&self.root_path, t, &self.nav),
            None => self.root_path.clone(),
        }
    }

    fn go_up(&mut self) {
        self.multi.clear();
        if let Some(i) = self.nav.pop() {
            self.selected = Some(i);
        } else if let Some(p) = self.root_path.parent().map(Path::to_path_buf) {
            self.root_path = p;
            self.start_scan();
        }
    }

    fn open(&mut self, i: usize) {
        if self.current().and_then(|n| n.children.get(i)).is_some_and(|c| c.is_dir && !c.children.is_empty()) {
            self.nav.push(i);
            self.selected = None;
            self.multi.clear();
        }
    }

    /// Opens the file manager at a node below the current folder.
    fn reveal_rel(&mut self, rel: &[usize]) {
        let Some(t) = &self.tree else { return };
        let mut full = self.nav.clone();
        full.extend_from_slice(rel);
        let path = scan::path_of(&self.root_path, t, &full);
        if let Err(e) = platform::reveal(&path) {
            self.toast(e);
        }
    }

    /// Children of the current folder to act on: the multi-selection if
    /// `i` is part of it, else just `i`.
    fn targets(&self, i: usize) -> Vec<usize> {
        if self.multi.contains(&i) || (self.selected == Some(i) && !self.multi.is_empty()) {
            let mut all = self.multi.clone();
            all.extend(self.selected);
            all.into_iter().collect()
        } else {
            vec![i]
        }
    }

    /// Asks to trash children of the current folder (one or many).
    fn ask_trash_children(&mut self, children: Vec<usize>) {
        let paths = children
            .into_iter()
            .map(|c| {
                let mut p = self.nav.clone();
                p.push(c);
                p
            })
            .collect();
        self.ask_trash_paths(paths);
    }

    /// Asks to trash nodes at full index paths, one dialog for all.
    fn ask_trash_paths(&mut self, mut paths: Vec<Vec<usize>>) {
        if paths.len() == 1 {
            self.ask_trash_path(paths.pop().unwrap());
            return;
        }
        let Some(t) = &self.tree else { return };
        let items = paths
            .into_iter()
            .filter_map(|idx| {
                let n = t.at(&idx)?;
                Some((trash::plan(&scan::path_of(&self.root_path, t, &idx), n.size, n.files), idx))
            })
            .collect();
        self.modal = Some(Modal::TrashMany { items });
    }

    /// Handles a click on a child: Ctrl toggles it in the selection.
    fn click_child(&mut self, i: usize, ctrl: bool) {
        if ctrl {
            if let Some(s) = self.selected.take() {
                self.multi.insert(s);
            }
            if !self.multi.remove(&i) {
                self.multi.insert(i);
            }
            self.selected = self.multi.iter().next_back().copied();
            if let Some(s) = self.selected {
                self.multi.remove(&s);
            }
        } else {
            self.multi.clear();
            self.selected = Some(i);
        }
    }

    /// Asks to trash the node at a full index path from the root.
    fn ask_trash_path(&mut self, idx: Vec<usize>) {
        if let Some(t) = &self.tree
            && let Some(n) = t.at(&idx) {
                let path = scan::path_of(&self.root_path, t, &idx);
                self.modal = Some(Modal::Trash { plan: trash::plan(&path, n.size, n.files), idx });
            }
    }

    fn ask_prealloc(&mut self, dir: PathBuf) {
        self.modal = Some(Modal::Prealloc {
            path: dir.join("reserved.bin").display().to_string(),
            size: "1G".into(),
            plan: None,
            error: None,
        });
    }

    fn disk(&self) -> Option<&drives::Disk> {
        self.disks.get(self.disk_sel)
    }

    fn load_health(&mut self, force: bool) {
        let Some(d) = self.disk().cloned() else { return };
        if force || !self.health.contains_key(&d.name) {
            let r = disksight_core::history::read_smart(&d).map_err(|e| e.to_string());
            self.health.insert(d.name, r);
        }
    }
}

impl eframe::App for App {
    /// DISKSIGHT_SCREENSHOT=1 (docs/make-screenshots.sh): ignore the mouse,
    /// so wherever the pointer happens to be, no tooltip or hover shows.
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        if std::env::var_os("DISKSIGHT_SCREENSHOT").is_some() {
            raw.events.retain(|e| !matches!(e, egui::Event::PointerMoved(_) | egui::Event::MouseMoved(_)));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let t0 = Instant::now();
        self.ui_inner(ui, frame);
        if self.perf.frame(ui.ctx(), t0.elapsed()) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Some(r) = &self.running {
            r.progress.cancel();
        }
        if let Some(s) = &self.surface {
            s.stop();
        }
        self.recovery.stop_all();
        self.checks.stop_all();
    }
}

impl App {
    fn ui_inner(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll();
        self.persist();
        self.sync_system_theme(ui.ctx());
        self.save_zoom(ui.ctx());
        self.handle_elevation(ui.ctx());
        let busy = self.running.is_some()
            || self.health_pending > 0
            || self.surface.as_ref().is_some_and(|s| !s.is_finished())
            || self.remap.busy()
            || self.info.busy()
            || self.recovery.busy()
            || self.checks.busy();
        if busy {
            ui.ctx().request_repaint_after(Duration::from_millis(150));
        }

        let p = pal(ui);
        if self.guiding {
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(p.bg).inner_margin(egui::Margin::symmetric(28, 18)))
                .show(ui, |ui| self.guided(ui));
        } else {
        match self.sidebar {
            Sidebar::Drives => {
                egui::Panel::left("nav")
                    .resizable(false)
                    .exact_size(252.0)
                    .frame(egui::Frame::new().fill(p.sidebar).inner_margin(egui::Margin::symmetric(12, 14)))
                    .show(ui, |ui| self.drive_panel(ui));
            }
            Sidebar::Rail => {
                // The panel only reserves the 64 px; the rail itself is an
                // overlay that widens on hover without moving the page.
                let rect = egui::Panel::left("nav")
                    .resizable(false)
                    .exact_size(RAIL_W)
                    .frame(egui::Frame::new().fill(p.sidebar))
                    .show(ui, |_| {})
                    .response
                    .rect;
                self.nav_rail(ui.ctx(), rect);
            }
            Sidebar::Full => {
                // A floating rounded panel over the page colour, with a
                // soft shadow: the "layered" look.
                egui::Panel::left("nav")
                    .resizable(false)
                    .exact_size(216.0)
                    .frame(egui::Frame::new().fill(p.bg).inner_margin(egui::Margin { left: 12, right: 0, top: 12, bottom: 12 }))
                    .show(ui, |ui| {
                        egui::Frame::new()
                            .fill(if p.dark { p.sidebar } else { p.card })
                            .stroke(egui::Stroke::new(1.0, p.border.gamma_multiply(0.6)))
                            .corner_radius(18)
                            .shadow(theme::shadow(&p))
                            .inner_margin(egui::Margin::symmetric(12, 16))
                            .show(ui, |ui| {
                                ui.set_min_size(ui.available_size());
                                self.nav_panel(ui);
                            });
                    });
            }
            Sidebar::Top => {
                egui::Panel::top("nav")
                    .resizable(false)
                    .frame(egui::Frame::new().fill(p.sidebar).inner_margin(egui::Margin::symmetric(16, 8)))
                    .show(ui, |ui| self.nav_top(ui));
            }
        }

        // Every background job, along the bottom.
        let jobs = self.jobs();
        if !jobs.is_empty() {
            let go = egui::Panel::bottom("jobs")
                .resizable(false)
                .frame(egui::Frame::new().fill(p.sidebar).inner_margin(egui::Margin::symmetric(16, 8)))
                .show(ui, |ui| jobs::tray(ui, &jobs))
                .inner;
            if let Some(go) = go {
                self.go(go);
            }
        }

        let drive_tabs = self.sidebar == Sidebar::Drives && self.drive_ctx && !self.disks.is_empty();
        theme::set_plain_titles(drive_tabs);
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(p.bg).inner_margin(egui::Margin::symmetric(28, 22)))
            .show(ui, |ui| {
            if drive_tabs {
                self.drive_header(ui);
            }
            let unscanned = drive_tabs && self.tab == Tab::Usage && self.drive_scanned.as_deref() != self.disk().map(|d| d.name.as_str());
            match self.tab {
                Tab::Overview if drive_tabs => self.drive_overview(ui),
                Tab::Overview => self.overview(ui),
                Tab::Usage if unscanned => {
                    let p = pal(ui);
                    ui.add_space(30.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new(icons::FOLDER_SIMPLE).size(40.0).color(p.weak));
                        ui.label(RichText::new(t!("Nothing on this drive is mounted, so there are no folders to look into.")).color(p.weak));
                        ui.add_space(8.0);
                        if ui.add(theme::icon_button(icons::FOLDER_OPEN, t!("Scan a folder instead"))).clicked() {
                            self.drive_ctx = false;
                        }
                    });
                }
                Tab::Usage => self.usage(ui),
                Tab::Health => self.health_view(ui),
                Tab::Surface => {
                    theme::page_title(ui, icons::GAUGE, t!("Tests"), t!("Check how a drive reads, writes and performs."));
                    widgets::segmented(
                        ui,
                        &mut self.test_page,
                        &[
                            (TestPage::Surface, icons::GRID_FOUR, t!("Surface scan (read-only)")),
                            (TestPage::Speed, icons::LIGHTNING, t!("Speed")),
                            (TestPage::Verify, icons::SHIELD_CHECK, t!("Fill & verify")),
                        ],
                    );
                    ui.add_space(10.0);
                    match self.test_page {
                        TestPage::Surface => {
                            let h = ui.available_height();
                            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| self.surface_view(ui, h));
                        }
                        TestPage::Speed => {
                            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| self.checks.speed(ui, &self.disks));
                        }
                        TestPage::Verify => {
                            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| self.checks.verify(ui, &self.disks, &self.health));
                        }
                    }
                }
                Tab::Partitions => {
                    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                        self.parts.show(ui, &self.disks, &mut self.disk_sel)
                    });
                }
                Tab::Recovery => {
                    let trim = self.disk().and_then(|d| self.info.trim(&d.name));
                    let mut extras = self.surface_extras();
                    extras.extend(self.checks.extras());
                    let out = self.recovery.show(ui, &self.disks, &mut self.disk_sel, &self.health, trim, &extras);
                    if let Some(d) = self.recovery.take_used_dest() {
                        self.settings.recover_dest = Some(d);
                        self.settings.save();
                    }
                    if let Some(o) = out {
                        self.recovery_out(o);
                    }
                }
            }
        });

        } // not guiding
        self.modal(ui.ctx());
        self.appearance(ui.ctx());
        self.cleanup_dialog(ui.ctx());
        self.drag_and_drop(ui.ctx());
        if let Some((msg, _)) = &self.toast {
            let p = pal(ui);
            egui::Area::new(egui::Id::unique("toast"))
                .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -18.0))
                .show(ui.ctx(), |ui| {
                    egui::Frame::new()
                        .fill(p.card)
                        .stroke(egui::Stroke::new(1.0, p.border))
                        .corner_radius(10)
                        .inner_margin(egui::Margin::symmetric(14, 8))
                        .show(ui, |ui| ui.label(RichText::new(msg).color(p.text)));
                });
        }
        if self.tab == Tab::Partitions {
            let disk = self.disks.get(self.disk_sel).cloned();
            self.parts.modal(ui.ctx(), disk.as_ref());
        }
    }
}

// ------------------------------------------------------------------ views

impl App {
    fn select_tab(&mut self, t: Tab) {
        self.tab = t;
        if t == Tab::Health {
            self.load_health(false);
        }
    }

    // ------------------------------------------------ drives layout + jobs

    /// Every running background job, for the tray.
    fn jobs(&self) -> Vec<jobs::Job<Go>> {
        use jobs::Job;
        let mut v = Vec::new();
        if let Some(r) = &self.running {
            let files = r.progress.files.load(Relaxed);
            v.push(Job::new(icons::CHART_PIE_SLICE, tf!("Scanning {} · {} files", self.root_path.display(), thousands(files)), None, Go::Tab(Tab::Usage)));
        }
        if self.health_pending > 0 {
            v.push(Job::new(icons::HEARTBEAT, t!("Reading drive health"), None, Go::Tab(Tab::Health)));
        }
        if let Some(s) = self.surface.as_ref().filter(|s| !s.is_finished()) {
            v.push(Job::new(icons::GRID_FOUR, t!("Surface scan"), Some(s.fraction()), Go::Test(TestPage::Surface)));
        }
        if let Some(f) = self.remap.progress() {
            v.push(Job::new(icons::GRID_FOUR, t!("Repairing bad sectors"), Some(f), Go::Test(TestPage::Surface)));
        }
        for (speed, f) in self.checks.progress() {
            if speed {
                v.push(Job::new(icons::LIGHTNING, t!("Speed test"), Some(f), Go::Test(TestPage::Speed)));
            } else {
                v.push(Job::new(icons::SHIELD_CHECK, t!("Fill & verify"), Some(f), Go::Test(TestPage::Verify)));
            }
        }
        for j in self.recovery.jobs() {
            v.push(Job { icon: j.icon, label: j.label, frac: j.frac, go: Go::Recovery(j.go) });
        }
        v
    }

    fn go(&mut self, go: Go) {
        match go {
            Go::Tab(Tab::Usage) => {
                if self.drive_scanned.is_none() {
                    self.drive_ctx = false;
                }
                self.tab = Tab::Usage;
            }
            Go::Tab(t) => self.select_tab(t),
            Go::Test(page) => {
                self.test_page = page;
                self.tab = Tab::Surface;
            }
            Go::Recovery(page) => {
                self.recovery.page = page;
                self.tab = Tab::Recovery;
            }
        }
    }

    /// The largest mounted volume of a drive: what its Space tab shows.
    fn main_mount(d: &drives::Disk) -> Option<String> {
        d.partitions
            .iter()
            .filter(|x| x.fs_total.is_some() && x.mount.as_deref().is_some_and(|m| m != "[swap]"))
            .max_by_key(|x| x.size)
            .and_then(|x| x.mount.clone())
    }

    /// Space tab: scan the drive's main volume, once per drive.
    fn scan_drive(&mut self) {
        let Some(d) = self.disk() else { return };
        let name = d.name.clone();
        if self.drive_scanned.as_deref() == Some(name.as_str()) {
            return;
        }
        if let Some(m) = Self::main_mount(d) {
            self.path_input = m.clone();
            self.scan_path(PathBuf::from(m));
            self.drive_ctx = true;
            self.drive_scanned = Some(name);
        }
    }

    fn select_drive(&mut self, i: usize) {
        if i != self.disk_sel {
            // What the pages' own drive pickers did: a drive can't change
            // under a running scan or queued partition edits.
            if self.surface.as_ref().is_some_and(|s| !s.is_finished()) || self.remap.busy() {
                self.toast(t!("Stop the surface scan first."));
                return;
            }
            if self.parts.pending() {
                self.toast(t!("Apply or discard the partition changes first."));
                return;
            }
            self.surface = None;
            self.remap.reset();
        }
        self.disk_sel = i;
        if !self.drive_ctx {
            self.drive_ctx = true;
            self.tab = Tab::Overview;
        }
        match self.tab {
            Tab::Usage => self.scan_drive(),
            Tab::Health => self.load_health(false),
            _ => {}
        }
    }

    /// The left column of the drives layout.
    fn drive_panel(&mut self, ui: &mut egui::Ui) {
        let p = pal(ui);
        let logo = ui
            .horizontal(|ui| {
                ui.label(RichText::new(icons::HARD_DRIVES).size(22.0).color(p.accent));
                ui.label(RichText::new("DiskSight").size(19.0).strong().color(p.text));
            })
            .response;
        let logo = ui.interact(logo.rect, egui::Id::unique("nav-logo"), Sense::click()).on_hover_text(t!("Start screen: what would you like to do?"));
        if logo.clicked() {
            self.guiding = true;
        }
        ui.add_space(18.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(t!("Drives")).small().strong().color(p.weak));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let r = ui.add(egui::Button::new(RichText::new(icons::ARROW_CLOCKWISE).size(13.0).color(p.weak)).frame(false));
                if r.on_hover_text(t!("Refresh")).clicked() {
                    self.reload_disks();
                    self.load_all_health();
                }
            });
        });
        ui.add_space(4.0);
        let mut pick = None;
        let list_h = (ui.available_height() - 190.0).max(120.0);
        egui::ScrollArea::vertical().max_height(list_h).auto_shrink([false, true]).show(ui, |ui| {
            for (i, d) in self.disks.iter().enumerate() {
                if self.drive_item(ui, d, self.drive_ctx && i == self.disk_sel) {
                    pick = Some(i);
                }
                ui.add_space(6.0);
            }
            if let Some(e) = &self.disk_error {
                ui.label(RichText::new(e).small().color(RED));
            }
        });
        ui.add_space(10.0);
        ui.label(RichText::new(t!("More")).small().strong().color(p.weak));
        ui.add_space(2.0);
        let here = |t: Tab| !self.drive_ctx && self.tab == t;
        let (all, folders, rescue) = (here(Tab::Overview), here(Tab::Usage), here(Tab::Recovery));
        if nav_item(ui, all, icons::SQUARES_FOUR, t!("All drives")).clicked() {
            self.drive_ctx = false;
            self.tab = Tab::Overview;
        }
        if nav_item(ui, folders, icons::FOLDER_OPEN, t!("Folders")).clicked() {
            self.drive_ctx = false;
            self.tab = Tab::Usage;
        }
        if nav_item(ui, rescue, icons::LIFEBUOY, t!("Recovery tools")).clicked() {
            self.drive_ctx = false;
            self.tab = Tab::Recovery;
        }
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            ui.horizontal(|ui| self.admin_badge(ui, true));
            ui.add_space(4.0);
            if nav_item(ui, false, icons::PALETTE, t!("Appearance")).clicked() {
                self.appearance_open = true;
            }
        });
        if let Some(i) = pick {
            self.select_drive(i);
        }
    }

    /// Health colour and words for a drive, as far as they are known.
    fn health_mark(&self, d: &drives::Disk, p: &theme::Palette) -> (Color32, String) {
        match self.health.get(&d.name) {
            Some(Ok(h)) => {
                let c = match h.status {
                    smart::Status::Good => GREEN,
                    smart::Status::Warning => YELLOW,
                    smart::Status::Failing => RED,
                };
                (c, h.status.text().to_string())
            }
            Some(Err(_)) => (p.weak, t!("Health needs admin").to_string()),
            None => (p.weak, t!("Reading health…").to_string()),
        }
    }

    /// One drive in the list; true when clicked.
    fn drive_item(&self, ui: &mut egui::Ui, d: &drives::Disk, selected: bool) -> bool {
        let p = pal(ui);
        let (used, cap) = d
            .partitions
            .iter()
            .filter_map(|x| Some((x.fs_total? - x.fs_free?, x.fs_total?)))
            .fold((0u64, 0u64), |a, b| (a.0 + b.0, a.1 + b.1));
        let (dot, health) = self.health_mark(d, &p);
        let title = if d.model.trim().is_empty() { d.name.clone() } else { d.model.clone() };
        let id = egui::Id::unique(("drive-item", &d.name));
        let hovered = ui.ctx().read_response(id).is_some_and(|r| r.hovered());
        let fill = if selected {
            p.accent_soft
        } else if hovered {
            p.track
        } else {
            Color32::TRANSPARENT
        };
        let frame = egui::Frame::new()
            .fill(fill)
            .stroke(egui::Stroke::new(1.0, if selected { p.accent.gamma_multiply(0.45) } else { p.border.gamma_multiply(0.5) }))
            .corner_radius(12)
            .inner_margin(egui::Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let icon = if d.removable { icons::USB } else { icons::HARD_DRIVE };
                    ui.label(RichText::new(icon).size(20.0).color(if selected { p.accent } else { p.text }));
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.add(egui::Label::new(RichText::new(&title).strong().color(p.text)).truncate());
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            let (r, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                            ui.painter().circle_filled(r.center(), 4.0, dot);
                            let line = format!("{} · {}", human(d.size), d.kind());
                            ui.add(egui::Label::new(RichText::new(line).small().color(p.weak)).truncate()).on_hover_text(&health);
                        });
                    });
                });
                if cap > 0 {
                    ui.add_space(4.0);
                    let frac = used as f32 / cap as f32;
                    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 4.0), Sense::hover());
                    ui.painter().rect_filled(r, 2.0, p.track);
                    let w = (r.width() * frac).max(3.0);
                    ui.painter().rect_filled(egui::Rect::from_min_size(r.min, vec2(w, r.height())), 2.0, widgets::fill_color(frac, p.accent));
                    ui.label(RichText::new(tf!("{} free of {}", human(cap - used), human(cap))).small().color(p.weak));
                }
            });
        let resp = ui.interact(frame.response.rect, id, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        resp.clicked()
    }

    /// The picked drive's name, health and tabs, above its page.
    fn drive_header(&mut self, ui: &mut egui::Ui) {
        let p = pal(ui);
        let Some(d) = self.disk().cloned() else { return };
        let (dot, health) = self.health_mark(&d, &p);
        let title = if d.model.trim().is_empty() { d.name.clone() } else { d.model.clone() };
        ui.horizontal(|ui| {
            let icon = if d.removable { icons::USB } else { icons::HARD_DRIVE };
            ui.label(RichText::new(icon).size(30.0).color(p.accent));
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.horizontal(|ui| {
                    ui.heading(RichText::new(&title).strong());
                    theme::pill(ui, &health, dot);
                    if d.is_system {
                        theme::pill(ui, t!("system"), p.accent);
                    }
                });
                ui.label(RichText::new(format!("{} · {} · {}", d.name, human(d.size), d.kind())).color(p.weak));
            });
        });
        ui.add_space(10.0);
        let before = self.tab;
        widgets::segmented(
            ui,
            &mut self.tab,
            &[
                (Tab::Overview, icons::HOUSE, t!("Overview")),
                (Tab::Usage, icons::CHART_PIE_SLICE, t!("Space")),
                (Tab::Health, icons::HEARTBEAT, t!("Health")),
                (Tab::Surface, icons::GAUGE, t!("Tests")),
                (Tab::Partitions, icons::SQUARES_FOUR, t!("Partitions")),
                (Tab::Recovery, icons::LIFEBUOY, t!("Recover")),
            ],
        );
        if self.tab != before {
            match self.tab {
                Tab::Usage => self.scan_drive(),
                Tab::Health => self.load_health(false),
                _ => {}
            }
        }
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(10.0);
    }

    /// Overview tab of one drive: the key numbers, then its card.
    fn drive_overview(&mut self, ui: &mut egui::Ui) {
        let i = self.disk_sel;
        let Some(d) = self.disks.get(i).cloned() else { return };
        let (free, cap) = d
            .partitions
            .iter()
            .filter_map(|x| Some((x.fs_free?, x.fs_total?)))
            .fold((0u64, 0u64), |a, b| (a.0 + b.0, a.1 + b.1));
        let h = self.health.get(&d.name).and_then(|h| h.as_ref().ok());
        let dash = || "—".to_string();
        let tiles = [
            (icons::CHART_PIE_SLICE, t!("Free space"), if cap > 0 { tf!("{} of {}", human(free), human(cap)) } else { t!("Not mounted").to_string() }),
            (icons::HEARTBEAT, t!("Health"), self.health_mark(&d, &pal(ui)).1),
            (icons::THERMOMETER, t!("Temperature"), h.and_then(|h| h.temperature_c).map_or_else(dash, |t| format!("{t} °C"))),
            (icons::CLOCK, t!("Powered on"), h.and_then(|h| h.power_on_hours).map_or_else(dash, |n| tf!("{} hours", thousands(n)))),
        ];
        let (mut action, mut scan, mut prealloc_dir) = (None, None, None);
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            theme::stat_tiles(ui, &tiles);
            ui.add_space(14.0);
            card(ui, |ui| self.disk_card(ui, i, &d, &mut action, &mut scan, &mut prealloc_dir));
        });
        if let Some((_, t)) = action {
            self.select_tab(t);
        }
        if let Some(m) = scan {
            if Self::main_mount(&d).is_some_and(|x| Path::new(&x) == m) {
                self.tab = Tab::Usage;
                self.scan_drive();
            } else {
                self.path_input = m.display().to_string();
                self.scan_path(m);
            }
        }
        if let Some(dir) = prealloc_dir {
            self.ask_prealloc(dir);
        }
    }

    fn admin_badge(&self, ui: &mut egui::Ui, with_text: bool) {
        let p = pal(ui);
        match disksight_core::is_elevated() {
            Some(true) if with_text => theme::pill(ui, &tf!("{} admin", icons::CROWN_SIMPLE), YELLOW),
            Some(false) if with_text => {
                theme::pill(ui, &tf!("{} user", icons::USER_CIRCLE), p.weak);
                if disksight_core::elevate::available()
                    && ui.link(RichText::new(t!("Restart as admin")).small()).on_hover_text(t!("Health, surface scan, partitions and recovery need administrator rights")).clicked()
                {
                    elevation::request();
                }
            }
            Some(true) => {
                ui.label(RichText::new(icons::CROWN_SIMPLE).size(18.0).color(YELLOW))
                    .on_hover_text(t!("Running as administrator"));
            }
            Some(false) => {
                let r = ui
                    .add(egui::Label::new(RichText::new(icons::USER_CIRCLE).size(18.0).color(p.weak)).sense(Sense::click()))
                    .on_hover_text(t!("Running as a normal user: health, surface scan and partitions need admin. Click to restart as administrator."));
                if r.clicked() && disksight_core::elevate::available() {
                    elevation::request();
                }
            }
            None => {}
        }
    }

    /// Icon rail that slides open over the page while hovered.
    fn nav_rail(&mut self, ctx: &egui::Context, panel: egui::Rect) {
        let p = theme::palette();
        // Debug builds: DISKSIGHT_RAIL_OPEN=1 keeps it open (for screenshots).
        let forced = cfg!(debug_assertions) && std::env::var_os("DISKSIGHT_RAIL_OPEN").is_some();
        let open_target = forced || self.rail_hover_since.is_some_and(|t| t.elapsed() >= RAIL_DELAY);
        let t = ctx.animate_bool_with_time(egui::Id::unique("rail-open"), open_target, 0.14);
        let w = RAIL_W + t * (RAIL_OPEN_W - RAIL_W);
        let area = egui::Rect::from_min_size(panel.min, vec2(w, panel.height()));

        // Hover tracking with a short delay, so passing over it does not open it.
        let modal_open = self.modal.is_some() || self.appearance_open || self.cleanup_open;
        let over = !modal_open && ctx.pointer_hover_pos().is_some_and(|pos| area.contains(pos));
        match (over, self.rail_hover_since) {
            (true, None) => self.rail_hover_since = Some(Instant::now()),
            (false, Some(_)) => self.rail_hover_since = None,
            _ => {}
        }
        if over && !open_target {
            ctx.request_repaint_after(RAIL_DELAY);
        }

        let mut clicked_tab = None;
        let mut appearance = false;
        egui::Area::new(egui::Id::unique("rail-area"))
            .order(egui::Order::Middle)
            .fixed_pos(panel.min)
            .show(ctx, |ui| {
                let painter = ui.painter().with_clip_rect(area.expand2(vec2(12.0, 0.0)));
                // Soft shadow on the right edge while open.
                if t > 0.0 {
                    for k in 0..10 {
                        let a = (t * 34.0 * (1.0 - k as f32 / 10.0)) as u8;
                        let r = egui::Rect::from_min_size(egui::pos2(area.right() + k as f32, area.top()), vec2(1.0, area.height()));
                        painter.rect_filled(r, 0.0, egui::Color32::from_black_alpha(a));
                    }
                }
                painter.rect_filled(area, 0.0, p.sidebar);
                let label_color = |c: egui::Color32| c.gamma_multiply(t);
                let cx = area.left() + RAIL_W / 2.0;
                let tx = area.left() + RAIL_W - 4.0;

                // Logo.
                let logo_y = area.top() + 30.0;
                painter.text(egui::pos2(cx, logo_y), Align2::CENTER_CENTER, icons::HARD_DRIVES, FontId::proportional(24.0), p.accent);
                if t > 0.05 {
                    painter.text(egui::pos2(tx, logo_y), Align2::LEFT_CENTER, "DiskSight", FontId::proportional(18.0), label_color(p.text));
                }

                let item = |ui: &mut egui::Ui, y: f32, selected: bool, icon: &str, label: &str, id: &str| -> bool {
                    let r = egui::Rect::from_min_size(egui::pos2(area.left() + 10.0, y), vec2(w - 20.0, 44.0));
                    let resp = ui.interact(r, egui::Id::unique(("rail-item", id)), Sense::click());
                    if selected {
                        painter.rect_filled(r, 12.0, p.accent_soft);
                    } else if resp.hovered() {
                        painter.rect_filled(r, 12.0, p.track);
                    }
                    let fg = if selected { p.accent } else if t > 0.5 { p.text } else { p.weak };
                    painter.text(egui::pos2(cx, r.center().y), Align2::CENTER_CENTER, icon, FontId::proportional(21.0), fg);
                    if t > 0.05 {
                        painter.text(egui::pos2(tx, r.center().y), Align2::LEFT_CENTER, label, FontId::proportional(14.5), label_color(fg));
                    }
                    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
                };

                let mut y = area.top() + 72.0;
                for (tab, icon, label) in NAV.map(|(a, b, c)| (a, b, disksight_core::i18n::tr(c))) {
                    if item(ui, y, self.tab == tab, icon, label, label) {
                        clicked_tab = Some(tab);
                    }
                    y += 50.0;
                }
                let bottom = area.bottom() - 16.0;
                if item(ui, bottom - 98.0, false, icons::PALETTE, t!("Appearance"), "appearance") {
                    appearance = true;
                }
                // Admin / user status; as a user, a click restarts as admin.
                if disksight_core::is_elevated() == Some(false) && disksight_core::elevate::available() {
                    if item(ui, bottom - 48.0, false, icons::USER_CIRCLE, t!("Restart as admin"), "elevate") {
                        elevation::request();
                    }
                } else {
                    let (icon, text, color) = match disksight_core::is_elevated() {
                        Some(true) => (icons::CROWN_SIMPLE, t!("Administrator"), YELLOW),
                        _ => (icons::USER_CIRCLE, t!("Normal user"), p.weak),
                    };
                    let sy = bottom - 26.0;
                    painter.text(egui::pos2(cx, sy), Align2::CENTER_CENTER, icon, FontId::proportional(18.0), color);
                    if t > 0.05 {
                        painter.text(egui::pos2(tx, sy), Align2::LEFT_CENTER, text, FontId::proportional(13.0), label_color(color));
                    }
                }
            });

        if let Some(tab) = clicked_tab {
            self.select_tab(tab);
        }
        if appearance {
            self.appearance_open = true;
            self.rail_hover_since = None;
        }
    }

    /// Full sidebar with labels.
    fn nav_panel(&mut self, ui: &mut egui::Ui) {
        let p = pal(ui);
        // The name doubles as the way back to the guided start.
        let logo = ui
            .horizontal(|ui| {
                ui.label(RichText::new(icons::HARD_DRIVES).size(22.0).color(p.accent));
                ui.label(RichText::new("DiskSight").size(19.0).strong().color(p.text));
            })
            .response;
        let logo = ui.interact(logo.rect, egui::Id::unique("nav-logo"), Sense::click()).on_hover_text(t!("Start screen: what would you like to do?"));
        if logo.clicked() {
            self.guiding = true;
        }
        ui.add_space(22.0);
        for (t, icon, label) in NAV.map(|(a, b, c)| (a, b, disksight_core::i18n::tr(c))) {
            if nav_item(ui, self.tab == t, icon, label).clicked() {
                self.select_tab(t);
            }
        }
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            ui.horizontal(|ui| self.admin_badge(ui, true));
            ui.add_space(4.0);
            if nav_item(ui, false, icons::PALETTE, t!("Appearance")).clicked() {
                self.appearance_open = true;
            }
        });
    }

    /// The guided start, full window; hands over to a page when a path ends.
    fn guided(&mut self, ui: &mut egui::Ui) {
        // Probing partitions reads every disk: once, not every frame.
        let sources = self.guide_sources.get_or_insert_with(|| recovery::all_sources(&self.disks));
        let mut at_start = self.settings.start.as_deref() != Some("tools");
        let out = self.guide.show(ui, &self.disks, sources, home_dir(), &mut at_start);
        if at_start != (self.settings.start.as_deref() != Some("tools")) {
            self.settings.start = Some(if at_start { "guide" } else { "tools" }.into());
            self.settings.save();
        }
        let Some(out) = out else { return };
        self.guiding = false;
        match out {
            guide::Out::AllTools => {}
            guide::Out::Recover(src) => {
                self.tab = Tab::Recovery;
                self.recovery.start_from(src, &self.disks);
            }
            guide::Out::Health(i) => {
                self.disk_sel = i;
                self.health_page = HealthPage::Smart;
                self.tab = Tab::Health;
                self.load_health(false);
            }
            guide::Out::Clone => {
                self.tab = Tab::Recovery;
                self.recovery.page = recovery::Page::Clone;
            }
            guide::Out::Space(path) => {
                self.tab = Tab::Usage;
                self.path_input = path.display().to_string();
                self.scan_path(path);
            }
        }
    }

    /// Navigation as tabs along the top.
    fn nav_top(&mut self, ui: &mut egui::Ui) {
        let p = pal(ui);
        ui.horizontal(|ui| {
            ui.label(RichText::new(icons::HARD_DRIVES).size(20.0).color(p.accent));
            ui.label(RichText::new("DiskSight").size(16.0).strong().color(p.text));
            ui.add_space(16.0);
            for (t, icon, label) in NAV.map(|(a, b, c)| (a, b, disksight_core::i18n::tr(c))) {
                let text = RichText::new(format!("{icon}  {label}")).color(if self.tab == t { p.accent } else { p.text });
                if ui.add(egui::Button::selectable(self.tab == t, text)).clicked() {
                    self.select_tab(t);
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(RichText::new(icons::PALETTE).size(16.0)).on_hover_text(t!("Appearance: theme and layout")).clicked() {
                    self.appearance_open = true;
                }
                self.admin_badge(ui, false);
            });
        });
    }

    /// Banner in Usage: how much can be cleaned up, with a Review button.
    fn cleanup_banner(&mut self, ui: &mut egui::Ui) {
        let Some(t) = &self.tree else { return };
        if self.cleanup.as_ref().map(|c| c.0) != Some(self.tree_gen) {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as u32);
            let list = cleanup::suggest(t, now);
            self.cleanup_checked = (0..list.len()).collect();
            self.cleanup = Some((self.tree_gen, list));
        }
        let list = &self.cleanup.as_ref().unwrap().1;
        if list.is_empty() {
            return;
        }
        let p = pal(ui);
        let total: u64 = list.iter().map(|s| s.size).sum();
        let mut kinds: Vec<&str> = Vec::new();
        for s in list {
            let k = s.kind.label();
            if !kinds.contains(&k) {
                kinds.push(k);
            }
        }
        let mut review = false;
        egui::Frame::new()
            .fill(p.accent_soft)
            .corner_radius(12)
            .inner_margin(egui::Margin::symmetric(14, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(icons::BROOM).size(20.0).color(p.accent));
                    ui.label(RichText::new(tf!("{} can be cleaned up", human(total))).strong().color(p.text));
                    ui.label(
                        RichText::new(tf!("· {} items: {}",
                            list.len(),
                            kinds.iter().take(3).map(|k| k.to_lowercase()).collect::<Vec<_>>().join(", ")
                        ))
                        .color(p.weak),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let b = egui::Button::new(RichText::new(t!("Review")).strong().color(egui::Color32::WHITE)).fill(p.accent);
                        if ui.add(b).clicked() {
                            review = true;
                        }
                    });
                });
            });
        ui.add_space(6.0);
        if review {
            self.cleanup_open = true;
        }
    }

    /// Checklist of cleanup suggestions; trashing goes through the usual
    /// dry-run confirmation.
    fn cleanup_dialog(&mut self, ctx: &egui::Context) {
        if !self.cleanup_open {
            return;
        }
        let (Some(t), Some((_, list))) = (&self.tree, &self.cleanup) else {
            self.cleanup_open = false;
            return;
        };
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.cleanup_open = false;
            return;
        }
        let mut close = false;
        let mut go = false;
        let checked = &mut self.cleanup_checked;
        egui::Modal::new(egui::Id::unique("cleanup")).show(ctx, |ui| {
            let p = pal(ui);
            ui.set_width(660.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(icons::BROOM).size(22.0).color(p.accent));
                ui.heading(t!("Cleanup suggestions"));
            });
            ui.label(RichText::new(t!("Caches, temp files, build output and old downloads. Selected items are moved to the trash, so they can be restored.")).color(p.weak));
            ui.add_space(8.0);
            egui::ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
                egui::Grid::new("cleanup-list").num_columns(4).striped(true).spacing([10.0, 6.0]).show(ui, |ui| {
                    for (k, sug) in list.iter().enumerate() {
                        let mut on = checked.contains(&k);
                        if ui.checkbox(&mut on, "").changed() {
                            if on {
                                checked.insert(k);
                            } else {
                                checked.remove(&k);
                            }
                        }
                        theme::pill(ui, sug.kind.label(), p.accent);
                        let path = scan::path_of(&self.root_path, t, &sug.path);
                        ui.add(egui::Label::new(RichText::new(path.display().to_string()).color(p.text)).truncate())
                            .on_hover_text(&sug.why);
                        ui.label(RichText::new(human(sug.size)).color(p.text));
                        ui.end_row();
                    }
                });
            });
            ui.add_space(8.0);
            let sel_bytes: u64 = checked.iter().filter_map(|k| list.get(*k)).map(|s| s.size).sum();
            ui.horizontal(|ui| {
                if ui.link(t!("Select all")).clicked() {
                    *checked = (0..list.len()).collect();
                }
                if ui.link(t!("None")).clicked() {
                    checked.clear();
                }
                ui.label(RichText::new(tf!("{} selected · {}", checked.len(), human(sel_bytes))).color(p.weak));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(t!("Close")).clicked() {
                        close = true;
                    }
                    if ui.add_enabled(!checked.is_empty(), theme::icon_button(icons::TRASH, t!("Move selected to trash…"))).clicked() {
                        go = true;
                    }
                });
            });
        });
        if go {
            let paths: Vec<Vec<usize>> = self
                .cleanup_checked
                .iter()
                .filter_map(|k| list.get(*k).map(|s| s.path.clone()))
                .collect();
            self.cleanup_open = false;
            self.ask_trash_paths(paths);
        } else if close {
            self.cleanup_open = false;
        }
    }

    /// Dropping a folder (or a file: its folder) onto the window scans it.
    fn drag_and_drop(&mut self, ctx: &egui::Context) {
        let p = theme::palette();
        if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
            egui::Area::new(egui::Id::unique("drop"))
                .order(egui::Order::Foreground)
                .fixed_pos(egui::Pos2::ZERO)
                .show(ctx, |ui| {
                    let r = ctx.content_rect();
                    ui.painter().rect_filled(r, 0.0, egui::Color32::from_black_alpha(150));
                    ui.painter().text(
                        r.center(),
                        Align2::CENTER_CENTER,
                        tf!("{}  Drop a folder to scan it", icons::FOLDER_OPEN),
                        FontId::proportional(24.0),
                        p.text,
                    );
                });
        }
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        if let Some(path) = dropped.into_iter().next() {
            let dir = if path.is_dir() { path } else { path.parent().map(Path::to_path_buf).unwrap_or(path) };
            self.path_input = dir.display().to_string();
            self.scan_path(dir);
        }
    }

    /// Starts a requested restart as administrator and follows it.
    fn handle_elevation(&mut self, ctx: &egui::Context) {
        if self.elevating.is_none()
            && let Some(r) = elevation::Elevating::take_request(self.restart_args())
        {
            match r {
                Ok(e) => self.elevating = Some(e),
                Err(e) => self.toast(e),
            }
        }
        let Some(e) = &mut self.elevating else { return };
        match e.poll() {
            elevation::Poll::Waiting => {
                e.show(ctx);
                ctx.request_repaint_after(Duration::from_millis(200));
            }
            elevation::Poll::Done => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            elevation::Poll::Failed(msg) => {
                self.elevating = None;
                self.toast(msg);
            }
        }
    }

    /// Command-line arguments that reopen this page (and folder).
    fn restart_args(&self) -> Vec<String> {
        let page = match self.tab {
            Tab::Overview => "overview",
            Tab::Usage => "usage",
            Tab::Health => match self.health_page {
                HealthPage::Smart => "health",
                HealthPage::History => "history",
                HealthPage::Info => "drive-info",
                HealthPage::Map => "storage-map",
            },
            Tab::Surface => match self.test_page {
                TestPage::Surface => "surface",
                TestPage::Speed => "speed",
                TestPage::Verify => "verify",
            },
            Tab::Partitions => "partitions",
            Tab::Recovery => match self.recovery.page {
                recovery::Page::Image => "image",
                recovery::Page::Lost => "lost",
                recovery::Page::Files => "files",
                recovery::Page::Report => "report",
                _ => "recovery",
            },
        };
        let mut args = vec!["--tab".to_string(), page.to_string()];
        if self.tree.is_some() && !self.root_path.as_os_str().is_empty() {
            args.push(self.root_path.display().to_string());
        }
        args
    }

    /// While following the system, switches theme when its mode changes.
    fn sync_system_theme(&mut self, ctx: &egui::Context) {
        if !self.follow_system {
            return;
        }
        let sys = ctx.system_theme();
        if self.system_seen == sys && self.system_seen.is_some() {
            return;
        }
        self.system_seen = sys;
        let t = if sys == Some(egui::Theme::Light) { self.theme_light } else { self.theme_dark };
        if t != theme::current() || sys.is_none() {
            theme::apply(ctx, t);
        }
    }

    /// Saves the zoom factor once it changes (keyboard shortcuts or dialog).
    fn save_zoom(&mut self, ctx: &egui::Context) {
        let z = ctx.zoom_factor();
        if (z - self.zoom_seen).abs() > 0.001 {
            self.zoom_seen = z;
            self.settings.zoom = Some(format!("{z:.2}"));
            self.settings.save();
        }
    }

    /// Theme, sidebar style, density and details panel. Saved on change.
    fn appearance(&mut self, ctx: &egui::Context) {
        if !self.appearance_open {
            return;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.appearance_open = false;
            return;
        }
        let mut close = false;
        let mut changed = false;
        egui::Modal::new(egui::Id::unique("appearance")).show(ctx, |ui| {
            let p = pal(ui);
            ui.set_width(560.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(icons::PALETTE).size(20.0).color(p.accent));
                ui.heading(t!("Appearance"));
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(t!("Theme")).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.checkbox(&mut self.follow_system, t!("Match system light/dark mode")).changed() {
                        if self.follow_system {
                            let t = theme::current();
                            if t.palette().dark {
                                self.theme_dark = t;
                            } else {
                                self.theme_light = t;
                            }
                            self.system_seen = None;
                            self.sync_system_theme(ui.ctx());
                        }
                        changed = true;
                    }
                });
            });
            if self.follow_system {
                ui.label(
                    RichText::new(tf!("Dark mode uses {}, light mode uses {}. Pick one dark and one light theme.",
                        self.theme_dark.label(),
                        self.theme_light.label()
                    ))
                    .small()
                    .color(p.weak),
                );
            }
            egui::Grid::new("themes").spacing([10.0, 10.0]).show(ui, |ui| {
                for (k, t) in theme::ThemeName::ALL.iter().enumerate() {
                    let selected = if self.follow_system {
                        *t == self.theme_dark || *t == self.theme_light
                    } else {
                        *t == theme::current()
                    };
                    // While following the system, mark which theme serves which mode.
                    let mode = if !self.follow_system {
                        None
                    } else if *t == self.theme_dark {
                        Some(icons::MOON)
                    } else if *t == self.theme_light {
                        Some(icons::SUN)
                    } else {
                        None
                    };
                    let card = theme_card(ui, *t, selected, mode);
                    if card.clicked() {
                        if self.follow_system {
                            if t.palette().dark {
                                self.theme_dark = *t;
                            } else {
                                self.theme_light = *t;
                            }
                            // Show it now; the system mode takes over when it next changes.
                            self.system_seen = ui.ctx().system_theme();
                        }
                        theme::apply(ui.ctx(), *t);
                        self.settings.theme = Some(*t);
                        changed = true;
                    }
                    if k % 4 == 3 {
                        ui.end_row();
                    }
                }
            });
            ui.add_space(12.0);
            egui::Grid::new("layoutopts").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
                use disksight_core::i18n::Lang;
                ui.label(RichText::new(t!("Language")).strong());
                let chosen = self.settings.language.as_deref().and_then(Lang::parse);
                let system = Lang::system();
                let system_label = tf!("System ({})", system.name());
                let mut pick = chosen;
                egui::ComboBox::from_id_salt("language")
                    .selected_text(chosen.map_or(system_label.clone(), |l| l.name().to_string()))
                    .width(220.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut pick, None, system_label.as_str());
                        for l in Lang::ALL {
                            ui.selectable_value(&mut pick, Some(l), l.name());
                        }
                    });
                if pick != chosen {
                    self.settings.language = pick.map(|l| l.code().to_string());
                    theme::set_language(ui.ctx(), pick.unwrap_or(system));
                    changed = true;
                }
                ui.end_row();
                ui.label(RichText::new(t!("Sidebar")).strong());
                ui.horizontal(|ui| {
                    for (v, label) in [(Sidebar::Drives, t!("Drives list")), (Sidebar::Rail, t!("Icon rail (opens on hover)")), (Sidebar::Full, t!("Full sidebar")), (Sidebar::Top, t!("Top tabs"))] {
                        if ui.selectable_value(&mut self.sidebar, v, label).clicked() {
                            changed = true;
                        }
                    }
                });
                ui.end_row();
                ui.label(RichText::new(t!("Density")).strong());
                ui.horizontal(|ui| {
                    let mut compact = theme::compact();
                    let a = ui.selectable_value(&mut compact, false, t!("Comfortable")).clicked();
                    let b = ui.selectable_value(&mut compact, true, t!("Compact")).clicked();
                    if a || b {
                        theme::set_density(ui.ctx(), compact);
                        changed = true;
                    }
                });
                ui.end_row();
                ui.label(RichText::new(t!("Accent")).strong());
                ui.horizontal(|ui| {
                    let now = theme::accent();
                    if ui.selectable_label(now.is_none(), t!("Theme colour")).clicked() {
                        theme::set_accent(ui.ctx(), None);
                        changed = true;
                    }
                    for c in theme::ACCENTS {
                        if accent_swatch(ui, c, now == Some(c)).clicked() {
                            theme::set_accent(ui.ctx(), Some(c));
                            changed = true;
                        }
                    }
                    let mut custom = now.unwrap_or(p.accent);
                    if ui.color_edit_button_srgba(&mut custom).on_hover_text(t!("Any colour")).changed() {
                        theme::set_accent(ui.ctx(), Some(custom));
                        changed = true;
                    }
                });
                ui.end_row();
                ui.label(RichText::new(t!("Text size")).strong());
                ui.horizontal(|ui| {
                    let z = ui.ctx().zoom_factor();
                    let mut set = None;
                    if ui.add_enabled(z > ZOOM_MIN + 0.01, egui::Button::new(RichText::new(icons::MINUS))).clicked() {
                        set = Some(z - 0.1);
                    }
                    ui.label(RichText::new(format!("{:.0}%", z * 100.0)).monospace());
                    if ui.add_enabled(z < ZOOM_MAX - 0.01, egui::Button::new(RichText::new(icons::PLUS))).clicked() {
                        set = Some(z + 0.1);
                    }
                    if ui.add_enabled((z - 1.0).abs() > 0.001, egui::Button::new(t!("Reset"))).clicked() {
                        set = Some(1.0);
                    }
                    ui.label(RichText::new(t!("Ctrl + / Ctrl − / Ctrl 0")).small().color(p.weak));
                    if let Some(z) = set {
                        ui.ctx().set_zoom_factor(((z * 10.0).round() / 10.0).clamp(ZOOM_MIN, ZOOM_MAX));
                    }
                });
                ui.end_row();
                ui.label(RichText::new(t!("Usage")).strong());
                if ui.checkbox(&mut self.details, t!("Details panel beside the treemap")).changed() {
                    changed = true;
                }
                ui.end_row();
            });
            ui.add_space(12.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(t!("Done")).clicked() {
                    close = true;
                }
            });
        });
        if changed {
            self.settings.sidebar = Some(match self.sidebar {
                Sidebar::Drives => "drives",
                Sidebar::Rail => "rail",
                Sidebar::Full => "full",
                Sidebar::Top => "top",
            }.into());
            self.settings.density = Some(if theme::compact() { "compact" } else { "comfortable" }.into());
            self.settings.details = Some(if self.details { "on" } else { "off" }.into());
            self.settings.follow_system = Some(if self.follow_system { "on" } else { "off" }.into());
            self.settings.theme_dark = Some(self.theme_dark);
            self.settings.theme_light = Some(self.theme_light);
            self.settings.accent = theme::accent().map(theme::to_hex);
            self.settings.save();
        }
        if close {
            self.appearance_open = false;
        }
    }

    fn usage(&mut self, ui: &mut egui::Ui) {
        theme::page_title(ui, icons::CHART_PIE_SLICE, t!("Usage"), t!("What is using the space, largest first."));
        ui.horizontal(|ui| {
            if ui.button(RichText::new(icons::ARROW_UP)).on_hover_text(t!("Parent folder")).clicked() && self.tree.is_some() {
                self.go_up();
            }
            let edit = ui.add(
                egui::TextEdit::singleline(&mut self.path_input)
                    .hint_text(t!("Folder or drive to scan, e.g. C:\\ or /home"))
                    .desired_width(ui.available_width() - 250.0),
            );
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (ui.add(theme::icon_button(icons::MAGNIFYING_GLASS, t!("Scan"))).clicked() || enter)
                && !self.path_input.trim().is_empty()
            {
                self.scan_path(PathBuf::from(self.path_input.trim()));
            }
            if ui.add(theme::icon_button(icons::FILE_PLUS, t!("Preallocate…"))).clicked() {
                let dir = if self.tree.is_some() { self.current_path() } else { home_dir() };
                self.ask_prealloc(dir);
            }
        });
        ui.add_space(10.0);

        // Nothing scanned yet: offer the mounted drives.
        if self.tree.is_none() && self.running.is_none() && self.scan_error.is_none() {
            let mut pick = None;
            card(ui, |ui| {
                ui.label(RichText::new(t!("Choose a drive to scan")).strong());
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    for d in &self.disks {
                        for part in &d.partitions {
                            let (Some(m), Some(u)) = (&part.mount, part.used_fraction()) else { continue };
                            let text = tf!("{}  {}   {:.0}% used", icons::HARD_DRIVE, m, u * 100.0);
                            if ui.add(egui::Button::new(text).min_size(vec2(180.0, 40.0))).clicked() {
                                pick = Some(PathBuf::from(m));
                            }
                        }
                    }
                });
            });
            if let Some(m) = pick {
                self.path_input = m.display().to_string();
                self.scan_path(m);
            }
            return;
        }

        if let Some(r) = &self.running {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(tf!("Scanning…  {} files · {}",
                    r.progress.files.load(Relaxed),
                    human(r.progress.bytes.load(Relaxed))
                ));
                if ui.button(t!("Cancel")).clicked() {
                    r.progress.cancel();
                }
            });
            return;
        }
        if let Some(e) = &self.scan_error {
            theme::note(ui, RED, icons::X_CIRCLE, &tf!("Couldn't scan {}", self.root_path.display()), &e.to_string());
            return;
        }
        self.cleanup_banner(ui);
        let Some(node) = self.current() else { return };
        // The big answer, slim so the treemap keeps its room.
        {
            let sizes = node.category_sizes();
            let top = disksight_core::category::Category::ALL.into_iter().filter(|c| sizes[c.index()] > 0).max_by_key(|c| sizes[c.index()]);
            let line = match top {
                Some(c) => tf!("{} files · {} take the most: {}", thousands(node.files), c.label(), human(sizes[c.index()])),
                None => tf!("{} files", thousands(node.files)),
            };
            theme::hero(ui, pal(ui).accent, None, icons::CHART_PIE_SLICE, &human(node.size), &line, true);
            ui.add_space(8.0);
        }

        // Breadcrumb.
        let mut jump = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            if ui.link(self.root_path.display().to_string()).clicked() {
                jump = Some(0);
            }
            let mut n = self.tree.as_ref().unwrap();
            for (depth, &i) in self.nav.iter().enumerate() {
                n = &n.children[i];
                ui.label(RichText::new("/").weak());
                if ui.link(&n.name).clicked() {
                    jump = Some(depth + 1);
                }
            }
            if self.scan_fast {
                theme::pill(ui, &tf!("{} fast NTFS scan", icons::LIGHTNING), GREEN);
            } else if let Some(n) = &self.scan_note {
                ui.label(RichText::new(format!("{}  {n}", icons::WARNING)).small().weak()).on_hover_text(n);
            }
            if node.partial {
                ui.colored_label(YELLOW, t!("  · some folders unreadable"));
            }
        });
        ui.add_space(6.0);

        // Treemap / List / Files switch.
        let mut mode = self.usage_mode;
        ui.horizontal(|ui| {
            ui.selectable_value(&mut mode, UsageMode::Treemap, tf!("{}  Treemap", icons::SQUARES_FOUR));
            ui.selectable_value(&mut mode, UsageMode::List, tf!("{}  List", icons::ROWS));
            ui.selectable_value(&mut mode, UsageMode::Files, tf!("{}  Files", icons::MAGNIFYING_GLASS));
        });
        ui.add_space(4.0);
        if mode == UsageMode::Files {
            if let Some(d) = jump {
                self.nav.truncate(d);
                self.selected = None;
                self.multi.clear();
            }
            let node = self.tree.as_ref().and_then(|t| t.at(&self.nav));
            let act = match node {
                Some(n) => self.files.show(ui, n, &self.nav, self.tree_gen),
                None => None,
            };
            match act {
                Some(files_view::Action::ShowInTreemap(path)) => {
                    if let Some((last, dirs)) = path.split_last() {
                        self.nav.extend_from_slice(dirs);
                        self.selected = Some(*last);
                        mode = UsageMode::Treemap;
                    }
                }
                Some(files_view::Action::Trash(path)) => {
                    let mut full = self.nav.clone();
                    full.extend(path);
                    self.ask_trash_path(full);
                }
                Some(files_view::Action::Reveal(path)) => self.reveal_rel(&path),
                None => {}
            }
            self.usage_mode = mode;
            return;
        }
        if mode == UsageMode::Treemap {
            let Some(node) = self.tree.as_ref().and_then(|t| t.at(&self.nav)) else { return };
            let h = (ui.available_height() - 44.0).max(160.0);
            let sel: Vec<usize> = self.selected.iter().chain(self.multi.iter()).copied().collect();
            let ctrl = ui.input(|i| i.modifiers.command);
            let mut hit = None;
            let mut panel = None;
            if self.details {
                let w = ui.available_width();
                let panel_w = 300f32.min(w * 0.38);
                ui.horizontal_top(|ui| {
                    ui.allocate_ui_with_layout(vec2(w - panel_w - 12.0, h), egui::Layout::top_down(egui::Align::Min), |ui| {
                        hit = treemap::show(ui, node, &sel, h);
                    });
                    ui.allocate_ui_with_layout(vec2(panel_w, h), egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.set_height(h);
                        panel = details::show(ui, node, &self.nav, self.selected, &self.multi, self.tree_gen, &mut self.details_cache);
                    });
                });
            } else {
                hit = treemap::show(ui, node, &sel, h);
            }
            ui.add_space(8.0);
            treemap::legend(ui, node);
            if let Some(d) = jump {
                self.nav.truncate(d);
                self.selected = None;
                self.multi.clear();
            }
            let keys = self.modal.is_none() && !ui.ctx().egui_wants_keyboard_input();
            if keys && ui.input(|i| i.key_pressed(egui::Key::Backspace)) {
                self.go_up();
            }
            if keys && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.selected = None;
                self.multi.clear();
            }
            if keys
                && ui.input(|i| i.key_pressed(egui::Key::Delete))
                && let Some(s) = self.selected
            {
                let t = self.targets(s);
                self.ask_trash_children(t);
            }
            match hit {
                // Ctrl+click on a folder selects it instead of opening it.
                Some(treemap::Hit::Open(i)) if ctrl => self.click_child(i, true),
                Some(treemap::Hit::Open(i)) => self.open(i),
                Some(treemap::Hit::Select(i)) => self.click_child(i, ctrl),
                Some(treemap::Hit::Trash(i)) => {
                    let t = self.targets(i);
                    self.ask_trash_children(t);
                }
                Some(treemap::Hit::Reveal(i)) => self.reveal_rel(&[i]),
                None => {}
            }
            match panel {
                Some(details::Act::Open(i)) => self.open(i),
                Some(details::Act::Reveal(rel)) => self.reveal_rel(&rel),
                Some(details::Act::Trash(children)) => self.ask_trash_children(children),
                None => {}
            }
            self.usage_mode = mode;
            return;
        }

        let total = node.size.max(1);
        let len = node.children.len();
        let mut sel = self.selected;
        let multi = self.multi.clone();
        let ctrl = ui.input(|i| i.modifiers.command);
        let mut clicked: Option<usize> = None;
        let mut action: Option<(&str, usize)> = None;

        let accent = pal(ui).accent;
        egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, 30.0, len, |ui, range| {
            for i in range {
                let c = &node.children[i];
                let (name, size, is_dir) = (&c.name, &c.size, &c.is_dir);
                let frac = *size as f32 / total as f32;
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
                let p = ui.painter();
                let vis = ui.visuals();
                if sel == Some(i) || multi.contains(&i) {
                    p.rect_filled(rect, 8.0, vis.selection.bg_fill);
                } else if resp.hovered() {
                    p.rect_filled(rect, 8.0, vis.widgets.inactive.weak_bg_fill);
                }
                let bar_x = rect.left() + 80.0;
                let bar_w = (rect.width() * 0.25).clamp(80.0, 240.0);
                let bar = egui::Rect::from_min_size(egui::pos2(bar_x, rect.center().y - 5.0), vec2(bar_w, 10.0));
                p.rect_filled(bar, 5.0, vis.extreme_bg_color);
                p.rect_filled(
                    egui::Rect::from_min_size(bar.min, vec2((bar_w * frac).max(if frac > 0.0 { 3.0 } else { 0.0 }), 10.0)),
                    5.0,
                    accent,
                );
                let font = FontId::proportional(14.0);
                let text = vis.text_color();
                p.text(egui::pos2(rect.left() + 72.0, rect.center().y), Align2::RIGHT_CENTER, human(*size), font.clone(), text);
                p.text(
                    egui::pos2(bar.right() + 10.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    format!("{:>5.1}%", frac * 100.0),
                    FontId::monospace(12.0),
                    vis.weak_text_color(),
                );
                let label = format!("{}  {name}", if *is_dir { icons::FOLDER_SIMPLE } else { icons::FILE });
                p.text(egui::pos2(bar.right() + 70.0, rect.center().y), Align2::LEFT_CENTER, label, font, text);

                if resp.clicked() {
                    clicked = Some(i);
                }
                if resp.double_clicked() {
                    action = Some(("open", i));
                }
                resp.context_menu(|ui| {
                    if *is_dir && ui.button(tf!("{}  Open", icons::FOLDER_OPEN)).clicked() {
                        action = Some(("open", i));
                    }
                    if ui.button(tf!("{}  Show in {}", icons::ARROW_SQUARE_OUT, platform::file_manager_name())).clicked() {
                        action = Some(("reveal", i));
                    }
                    if ui.button(tf!("{}  Move to trash…", icons::TRASH)).clicked() {
                        action = Some(("trash", i));
                    }
                });
            }
        });

        // Keyboard: ↑↓ select, Enter/→ open, Backspace/← up, Delete trash.
        if self.modal.is_none() && !ui.ctx().egui_wants_keyboard_input() {
            ui.input(|inp| {
                let cur = sel.unwrap_or(0);
                if inp.key_pressed(egui::Key::ArrowDown) && len > 0 {
                    sel = Some(sel.map_or(0, |s| (s + 1).min(len - 1)));
                }
                if inp.key_pressed(egui::Key::ArrowUp) {
                    sel = Some(cur.saturating_sub(1));
                }
                if (inp.key_pressed(egui::Key::Enter) || inp.key_pressed(egui::Key::ArrowRight))
                    && let Some(s) = sel
                {
                    action = Some(("open", s));
                }
                if inp.key_pressed(egui::Key::Backspace) || inp.key_pressed(egui::Key::ArrowLeft) {
                    action = Some(("up", 0));
                }
                if inp.key_pressed(egui::Key::Delete)
                    && let Some(s) = sel
                {
                    action = Some(("trash", s));
                }
            });
        }
        self.selected = sel;
        if let Some(i) = clicked {
            self.click_child(i, ctrl);
        }

        if let Some(d) = jump {
            self.nav.truncate(d);
            self.selected = None;
        }
        match action {
            Some(("open", i)) => self.open(i),
            Some(("trash", i)) => {
                let t = self.targets(i);
                self.ask_trash_children(t);
            }
            Some(("reveal", i)) => self.reveal_rel(&[i]),
            Some(("up", _)) => self.go_up(),
            _ => {}
        }
        self.usage_mode = mode;
    }

    fn overview(&mut self, ui: &mut egui::Ui) {
        let p = pal(ui);
        let total: u64 = self.disks.iter().map(|d| d.size).sum();
        let subtitle = tf!("{} drive(s) · {} total", self.disks.len(), human(total));
        ui.horizontal(|ui| {
            ui.label(RichText::new(icons::HOUSE).size(24.0).color(p.accent));
            ui.heading(RichText::new(t!("Overview")).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(theme::icon_button(icons::ARROW_CLOCKWISE, t!("Refresh"))).clicked() {
                    self.reload_disks();
                    self.load_all_health();
                }
            });
        });
        ui.label(RichText::new(subtitle).color(p.weak));
        ui.add_space(12.0);
        // The big answer: are the drives fine, and how full are they?
        if !self.disks.is_empty() {
            let (mut bad, mut warn, mut known) = (0, 0, 0);
            for d in &self.disks {
                if let Some(Ok(h)) = self.health.get(&d.name) {
                    known += 1;
                    match h.status {
                        smart::Status::Failing => bad += 1,
                        smart::Status::Warning => warn += 1,
                        smart::Status::Good => {}
                    }
                }
            }
            let n = self.disks.len();
            let (color, icon, title) = if bad > 0 {
                (RED, icons::X_CIRCLE, tf!("{bad} drive{} failing", if bad == 1 { "" } else { "s" }))
            } else if warn > 0 {
                (YELLOW, icons::WARNING, tf!("{warn} drive{} need{} attention", if warn == 1 { "" } else { "s" }, if warn == 1 { "s" } else { "" }))
            } else if known == n {
                (p.accent, icons::HARD_DRIVES, if n == 1 { t!("Your drive is OK").to_string() } else { tf!("{n} drives OK") })
            } else {
                // Health unknown (needs admin, or not read yet): don't claim "OK".
                (p.accent, icons::HARD_DRIVES, if n == 1 { t!("1 drive").to_string() } else { tf!("{n} drives") })
            };
            let mounted = self.disks.iter().flat_map(|d| &d.partitions).filter_map(|x| Some((x.fs_total?, x.fs_free?)));
            let (vt, vf) = mounted.fold((0u64, 0u64), |a, (t, f)| (a.0 + t, a.1 + f));
            let (frac, line) = if vt > 0 {
                (Some(1.0 - vf as f32 / vt as f32), tf!("{} free of {} on mounted volumes.", human(vf), human(vt)))
            } else {
                (None, tf!("{} in all.", human(total)))
            };
            let line = if known < n && bad == 0 && warn == 0 { tf!("{line} Health not read for {}.", if known == 0 { t!("any drive").to_string() } else { tf!("{} of them", n - known) }) } else { line };
            theme::hero(ui, color, frac, icon, &title, &line, false);
            ui.add_space(14.0);
        }
        if let Some(e) = &self.disk_error {
            ui.colored_label(RED, e);
        }

        let mut action: Option<(usize, Tab)> = None;
        let mut scan: Option<PathBuf> = None;
        let mut prealloc_dir = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let cols = ((ui.available_width() + 16.0) / 476.0).floor().clamp(1.0, 3.0) as usize;
            let w = (ui.available_width() - 16.0 * (cols as f32 - 1.0)) / cols as f32;
            for row in self.disks.chunks(cols).enumerate() {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 16.0;
                    for (j, d) in row.1.iter().enumerate() {
                        let i = row.0 * cols + j;
                        ui.allocate_ui_with_layout(vec2(w, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                            card(ui, |ui| self.disk_card(ui, i, d, &mut action, &mut scan, &mut prealloc_dir));
                        });
                    }
                });
                ui.add_space(16.0);
            }
        });
        if let Some((i, t)) = action {
            self.disk_sel = i;
            self.tab = t;
            if t == Tab::Health {
                self.load_health(false);
            }
        }
        if let Some(m) = scan {
            self.path_input = m.display().to_string();
            self.scan_path(m);
        }
        if let Some(d) = prealloc_dir {
            self.ask_prealloc(d);
        }
    }

    fn disk_card(
        &self,
        ui: &mut egui::Ui,
        i: usize,
        d: &drives::Disk,
        action: &mut Option<(usize, Tab)>,
        scan: &mut Option<PathBuf>,
        prealloc_dir: &mut Option<PathBuf>,
    ) {
        let p = pal(ui);
        let (used, cap) = d
            .partitions
            .iter()
            .filter_map(|x| Some((x.fs_total? - x.fs_free?, x.fs_total?)))
            .fold((0u64, 0u64), |a, b| (a.0 + b.0, a.1 + b.1));
        let frac = (cap > 0).then(|| used as f32 / cap as f32);
        ui.horizontal(|ui| {
            let color = widgets::fill_color(frac.unwrap_or(0.0), p.accent);
            let center = frac.map_or("—".into(), |f| format!("{:.0}%", f * 100.0));
            widgets::ring(ui, frac, 96.0, color, &center, if frac.is_some() { t!("used") } else { t!("not mounted") });
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&d.name).strong().size(17.0).color(p.text));
                    if d.is_system {
                        theme::pill(ui, t!("system"), p.accent);
                    }
                    if d.removable {
                        theme::pill(ui, &tf!("{} removable", icons::USB), p.weak);
                    }
                });
                ui.label(RichText::new(&d.model).color(p.text));
                ui.label(RichText::new(tf!("{} · {} · {} B sectors", human(d.size), d.kind(), d.logical_sector)).small().color(p.weak));
                if cap > 0 {
                    ui.label(RichText::new(tf!("{} free of {}", human(cap - used), human(cap))).small().color(p.weak));
                }
                ui.add_space(2.0);
                match self.health.get(&d.name) {
                    Some(Ok(h)) => {
                        let (c, icon) = match h.status {
                            smart::Status::Good => (GREEN, icons::SHIELD_CHECK),
                            smart::Status::Warning => (YELLOW, icons::WARNING),
                            smart::Status::Failing => (RED, icons::X_CIRCLE),
                        };
                        let temp = h.temperature_c.map_or(String::new(), |t| format!(" · {} {t}°C", icons::THERMOMETER));
                        theme::pill(ui, &format!("{icon} {}{temp}", h.status.text()), c);
                    }
                    Some(Err(_)) => theme::pill(ui, &tf!("{} health needs admin", icons::LOCK_SIMPLE), p.weak),
                    None => theme::pill(ui, t!("reading health…"), p.weak),
                }
            });
        });
        ui.add_space(12.0);
        widgets::layout_bar(ui, &widgets::segs_from_disk(d), 22.0);
        ui.add_space(8.0);
        ui.spacing_mut().interact_size.y = 20.0;
        ui.spacing_mut().item_spacing.y = 4.0;
        for part in &d.partitions {
            ui.horizontal(|ui| {
                let label = part.fs.clone().unwrap_or_default();
                let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                ui.painter().rect_filled(r, 3.0, if label.is_empty() { p.weak } else { theme::part_color(&label) });
                ui.label(RichText::new(&part.name).small().color(p.text));
                ui.label(RichText::new(format!("{} · {}", if label.is_empty() { "-" } else { &label }, human(part.size))).small().color(p.weak));
                if let Some(m) = &part.mount {
                    let mut text = RichText::new(m.as_str()).small().color(p.weak);
                    if let Some(f) = part.fs_free {
                        text = RichText::new(tf!("{m} · {} free", human(f))).small().color(p.weak);
                    }
                    let r = ui.label(text);
                    if m != "[swap]" {
                        let m = m.clone();
                        r.context_menu(|ui| {
                            if ui.button(tf!("{}  Scan usage", icons::MAGNIFYING_GLASS)).clicked() {
                                *scan = Some(PathBuf::from(&m));
                            }
                            if ui.button(tf!("{}  Preallocate here…", icons::FILE_PLUS)).clicked() {
                                *prealloc_dir = Some(PathBuf::from(&m));
                            }
                        });
                    }
                }
            });
        }
        ui.add_space(12.0);
        ui.spacing_mut().interact_size.y = 30.0;
        ui.horizontal(|ui| {
            let mount = d.partitions.iter().filter(|x| x.fs_total.is_some()).max_by_key(|x| x.size).and_then(|x| x.mount.clone());
            if ui.add_enabled(mount.is_some(), theme::icon_button(icons::CHART_PIE_SLICE, t!("Usage"))).clicked() {
                *scan = mount.map(PathBuf::from);
            }
            if ui.add(theme::icon_button(icons::HEARTBEAT, t!("Health"))).clicked() {
                *action = Some((i, Tab::Health));
            }
            if ui.add(theme::icon_button(icons::GRID_FOUR, t!("Surface"))).clicked() {
                *action = Some((i, Tab::Surface));
            }
            if ui.add(theme::icon_button(icons::SQUARES_FOUR, t!("Partitions"))).clicked() {
                *action = Some((i, Tab::Partitions));
            }
        });
    }

    /// Disk picker; returns true when the selection changed.
    fn disk_picker(&mut self, ui: &mut egui::Ui, enabled: bool) -> bool {
        let before = self.disk_sel;
        let label = self.disk().map_or("—".into(), |d| format!("{}  {}  {}", d.name, d.model, human(d.size)));
        ui.add_enabled_ui(enabled, |ui| {
            egui::ComboBox::from_id_salt("disk")
                .width(360.0)
                .selected_text(label)
                .show_ui(ui, |ui| {
                    for (i, d) in self.disks.iter().enumerate() {
                        ui.selectable_value(&mut self.disk_sel, i, format!("{}  {}  {}", d.name, d.model, human(d.size)));
                    }
                });
        });
        before != self.disk_sel
    }

    fn health_view(&mut self, ui: &mut egui::Ui) {
        let p = pal(ui);
        theme::page_title(ui, icons::HEARTBEAT, t!("Health"), t!("What the drive reports about itself, and how it is laid out. Read-only."));
        ui.horizontal(|ui| {
            if !theme::under_drive_tabs() && self.disk_picker(ui, true) {
                self.load_health(false);
            }
            if ui.add(theme::icon_button(icons::ARROW_CLOCKWISE, t!("Read again"))).clicked() {
                self.load_health(true);
                if let Some(d) = self.disk().map(|d| d.name.clone()) {
                    self.info.forget(&d);
                }
            }
        });
        ui.add_space(8.0);
        widgets::segmented(
            ui,
            &mut self.health_page,
            &[
                (HealthPage::Smart, icons::HEARTBEAT, "SMART"),
                (HealthPage::History, icons::CHART_LINE_UP, t!("History")),
                (HealthPage::Info, icons::IDENTIFICATION_CARD, t!("Drive info")),
                (HealthPage::Map, icons::TREE_STRUCTURE, t!("Storage map")),
            ],
        );
        ui.add_space(10.0);
        let Some(d) = self.disk().cloned() else { return };
        match self.health_page {
            HealthPage::Smart => {}
            HealthPage::History => {
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| history_view::view(ui, &mut self.history, &d));
                return;
            }
            HealthPage::Info => {
                let h = self.health.get(&d.name).and_then(|h| h.as_ref().ok()).cloned();
                info::identity_view(ui, &mut self.info, &d, h.as_ref());
                return;
            }
            HealthPage::Map => {
                if let Some(info::InfoAction::FindLost) = info::map_view(ui, &mut self.info, &d) {
                    self.recovery.open_lost_for_disk();
                    self.tab = Tab::Recovery;
                }
                return;
            }
        }
        let d = &d;
        let mut go_history = false;
        match self.health.get(&d.name) {
            None => {
                ui.label(RichText::new(t!("Not read yet.")).color(p.weak));
            }
            Some(Err(e)) => {
                // "Normal" cases (USB enclosures, virtual disks) are information, not a warning.
                let normal = e.contains("normal");
                let (c, title) = if normal { (p.accent, t!("No SMART data from this drive")) } else { (YELLOW, t!("SMART data not available")) };
                theme::callout(ui, c, if normal { icons::INFO } else { icons::LOCK_SIMPLE }, title, e, |ui| {
                    if !normal {
                        elevation::button(ui);
                    }
                });
            }
            Some(Ok(h)) => {
                let (color, icon) = match h.status {
                    smart::Status::Good => (GREEN, icons::SHIELD_CHECK),
                    smart::Status::Warning => (YELLOW, icons::WARNING),
                    smart::Status::Failing => (RED, icons::X_CIRCLE),
                };
                // The big answer first, then a few numbers, then details.
                let life = h.life_used.map(|u| 100u32.saturating_sub(u));
                let mut line = if h.notes.is_empty() { t!("No problems reported.").to_string() } else { h.notes.join(" ") };
                if let Some(l) = life {
                    line.push_str(&tf!(" {l}% life left."));
                }
                theme::hero(ui, color, life.map(|l| l as f32 / 100.0), icon, h.status.text(), &line, false);
                let mut tiles = Vec::new();
                if let Some(t) = h.temperature_c {
                    tiles.push((icons::THERMOMETER, t!("Temperature"), format!("{t} °C")));
                }
                if let Some(hours) = h.power_on_hours {
                    tiles.push((icons::CLOCK, t!("Powered on"), format!("{} h", thousands(hours))));
                }
                if let Some(w) = h.written {
                    tiles.push((icons::PENCIL_SIMPLE, t!("Written"), human(w)));
                }
                if let Some(sp) = h.spare {
                    tiles.push((icons::LIFEBUOY, t!("Spare"), format!("{sp}%")));
                }
                if !tiles.is_empty() {
                    ui.add_space(12.0);
                    theme::stat_tiles(ui, &tiles);
                }
                ui.add_space(12.0);
                card(ui, |ui| {
                    // Trends from the saved readings: a flat "Good" can hide
                    // a counter that started rising.
                    let (_, alerts) = self.history.data(d);
                    if let Some(a) = alerts.first().cloned() {
                        let more = alerts.len() - 1;
                        ui.add_space(6.0);
                        let (c, icon) = history_view::level_style(a.level);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(tf!("{icon}  Trend: {}", a.text)).color(c));
                            let label = if more > 0 { tf!("History (+{more} more)") } else { t!("History").into() };
                            if ui.link(label).clicked() {
                                go_history = true;
                            }
                        });
                    }
                    ui.add_space(10.0);
                    egui::Grid::new("facts").num_columns(4).spacing([28.0, 8.0]).show(ui, |ui| {
                        // Temperature and hours are already in the tiles above.
                        let shown = |k: &str| (k == "Temperature" && h.temperature_c.is_some()) || (k == "Power-on hours" && h.power_on_hours.is_some());
                        for (k, (key, v)) in h.facts.iter().filter(|(k, _)| !shown(k)).enumerate() {
                            ui.label(RichText::new(disksight_core::i18n::tr(key)).color(p.weak));
                            ui.label(RichText::new(v).strong().color(p.text));
                            if k % 2 == 1 {
                                ui.end_row();
                            }
                        }
                    });
                });
                if !h.attributes.is_empty() {
                    ui.add_space(12.0);
                    card(ui, |ui| {
                        ui.label(RichText::new(t!("Attributes")).strong());
                        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                            egui::Grid::new("attrs").striped(true).num_columns(6).spacing([18.0, 6.0]).show(ui, |ui| {
                                for h in ["ID", t!("Attribute"), t!("Value"), t!("Worst"), t!("Threshold"), t!("Raw")] {
                                    ui.label(RichText::new(h).color(p.weak));
                                }
                                ui.end_row();
                                for a in &h.attributes {
                                    let c = if a.failing {
                                        RED
                                    } else if a.watch && a.raw > 0 {
                                        YELLOW
                                    } else {
                                        p.text
                                    };
                                    ui.colored_label(c, a.id.to_string());
                                    ui.colored_label(c, disksight_core::i18n::tr(a.name));
                                    ui.colored_label(c, a.current.to_string());
                                    ui.colored_label(c, a.worst.to_string());
                                    ui.colored_label(c, a.threshold.map_or("-".into(), |t| t.to_string()));
                                    ui.colored_label(c, a.raw.to_string());
                                    ui.end_row();
                                }
                            });
                        });
                    });
                }
            }
        }
        if go_history {
            self.health_page = HealthPage::History;
        }
    }

    /// Surface-scan results for the diagnostics report.
    fn surface_extras(&self) -> Vec<disksight_core::report::Extra> {
        let Some(s) = &self.surface else { return Vec::new() };
        if !s.is_finished() {
            return Vec::new();
        }
        let bad = s.bad.lock().unwrap();
        let mut lines = vec![tf!("{}: {} of {} read in {}, {} block(s) with read errors, {} slow (>200 ms)",
            s.disk_name,
            human(s.done.load(Relaxed)),
            human(s.total),
            fmt_dur(s.elapsed().as_secs()),
            s.count(Cell::Error),
            s.count(Cell::VerySlow)
        )];
        if !bad.is_empty() {
            let list: Vec<String> = bad.iter().take(50).map(u64::to_string).collect();
            lines.push(tf!("Unreadable LBAs ({}): {}", bad.len(), list.join(", ")));
        }
        vec![disksight_core::report::Extra { title: t!("Surface scan").into(), lines }]
    }

    /// Acts on what the Recovery tab asked for.
    fn recovery_out(&mut self, o: recovery::Out) {
        use disksight_core::assistant::Tool;
        match o {
            recovery::Out::Restore { image, ops } => {
                let disk = self.disk().cloned();
                self.parts.queue(disk.as_ref(), image, ops);
                self.tab = Tab::Partitions;
            }
            recovery::Out::Tool(t) => match t {
                Tool::Health => {
                    self.health_page = HealthPage::Smart;
                    self.select_tab(Tab::Health);
                }
                Tool::DriveInfo => {
                    self.health_page = HealthPage::Info;
                    self.select_tab(Tab::Health);
                }
                Tool::StorageMap => {
                    self.health_page = HealthPage::Map;
                    self.select_tab(Tab::Health);
                }
                Tool::Surface => {
                    self.test_page = TestPage::Surface;
                    self.select_tab(Tab::Surface);
                }
                Tool::Overview => self.select_tab(Tab::Overview),
                Tool::Image => self.recovery.page = recovery::Page::Image,
                Tool::LostPartitions => self.recovery.open_lost_for_disk(),
                Tool::Recover => self.recovery.page = recovery::Page::Files,
                Tool::Report => self.recovery.page = recovery::Page::Report,
            },
        }
    }

    /// `height`: the visible height, so the block map fits the window.
    fn surface_view(&mut self, ui: &mut egui::Ui, height: f32) {
        let top = ui.cursor().top();
        // Debug builds, for screenshots: DISKSIGHT_DEMO=scan|plan|repair
        // scans the simulated drive (see disksight_core::fault) by itself.
        #[cfg(debug_assertions)]
        if self.surface.is_none()
            && let Ok(step) = std::env::var("DISKSIGHT_DEMO")
            && let Some(i) = self.disks.iter().position(|d| d.name == "test0")
        {
            self.disk_sel = i;
            self.remap.demo = match step.as_str() { "plan" => 1, "repair" => 2, _ => 0 };
            self.surface = Some(surface::start(&self.disks[i]));
        }
        let p = pal(ui);
        let running = self.surface.as_ref().is_some_and(|s| !s.is_finished()) || self.remap.busy();
        theme::intro(ui, "surface", t!("Reads the whole disk and maps how fast each part answers, so weak or failing areas show up. Every 1 MiB block is read and timed; failed blocks are re-read per sector. Nothing is written."));
        ui.horizontal(|ui| {
            if !theme::under_drive_tabs() && self.disk_picker(ui, !running) {
                self.surface = None;
                self.remap.reset();
            }
            if running {
                if !self.remap.busy() && ui.add(theme::icon_button(icons::STOP, t!("Stop"))).clicked() {
                    self.surface.as_ref().unwrap().stop();
                }
            } else if ui
                .add(egui::Button::new(RichText::new(tf!("{}  Start scan", icons::PLAY)).color(egui::Color32::WHITE)).fill(p.accent))
                .clicked()
                && let Some(d) = self.disk()
            {
                self.surface = Some(surface::start(d));
                self.remap.reset();
            }
        });
        ui.add_space(10.0);
        let Some(s) = self.surface.clone() else { return };

        if let Some(e) = s.error.lock().unwrap().clone() {
            theme::note(ui, RED, icons::X_CIRCLE, t!("The scan failed"), &e);
            return;
        }
        let bad = s.count(Cell::Error);
        let (state, color) = if !s.is_finished() {
            (t!("Scanning…").to_string(), ui.visuals().text_color())
        } else if s.fraction() < 1.0 {
            (t!("Stopped").into(), YELLOW)
        } else if bad == 0 {
            (t!("Done — no read errors").into(), GREEN)
        } else {
            (tf!("Done — {bad} block(s) with read errors"), RED)
        };
        ui.horizontal(|ui| {
            ui.colored_label(color, state);
            let eta = s.eta().map_or(String::new(), |d| tf!(" · {} left", fmt_dur(d.as_secs())));
            ui.label(
                RichText::new(tf!("{} of {} · {}/s · {}",
                    human(s.done.load(Relaxed)),
                    human(s.total),
                    human(s.speed() as u64),
                    format!("{}{eta}", fmt_dur(s.elapsed().as_secs()))
                ))
                .weak(),
            );
        });
        ui.add(egui::ProgressBar::new(s.fraction() as f32).show_percentage().fill(p.accent).corner_radius(6));
        ui.add_space(8.0);

        // Block map.
        let cell = 10.0;
        let gap = 2.0;
        let width = ui.available_width();
        let cols = ((width + gap) / (cell + gap)).floor().max(1.0) as usize;
        let room = height - (ui.cursor().top() - top) - if self.surface.as_ref().is_some_and(|s| !s.bad.lock().unwrap().is_empty()) { 200.0 } else { 90.0 };
        let rows = (room / (cell + gap)).floor().clamp(4.0, 60.0) as usize;
        let per = s.chunks().div_ceil(cols * rows).max(1);
        let used_rows = s.chunks().div_ceil(per).div_ceil(cols);
        let (rect, _) = ui.allocate_exact_size(vec2(width, used_rows as f32 * (cell + gap)), Sense::hover());
        let p = ui.painter();
        for k in 0..s.chunks().div_ceil(per) {
            let (r, c) = (k / cols, k % cols);
            let min = rect.min + vec2(c as f32 * (cell + gap), r as f32 * (cell + gap));
            p.rect_filled(egui::Rect::from_min_size(min, vec2(cell, cell)), 2.0, cell_color(s.worst(k * per, (k + 1) * per), ui));
        }
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(tf!("1 square ≈ {}", human(per as u64 * surface::CHUNK))).weak());
            for c in &Cell::ALL[1..] {
                let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                ui.painter().rect_filled(r, 2.0, cell_color(*c, ui));
                ui.label(format!("{} {}", c.label(), s.count(*c)));
            }
        });
        {
            let bad = s.bad.lock().unwrap();
            if !bad.is_empty() {
                let list: Vec<String> = bad.iter().take(20).map(u64::to_string).collect();
                ui.add_space(6.0);
                theme::note(ui, RED, icons::WARNING, &tf!("{} unreadable sector(s)", bad.len()), &tf!("LBA {}{}", list.join(", "), if bad.len() > list.len() { ", …" } else { "" }));
            }
        }
        let disk = self.disk().cloned();
        let health = disk.as_ref().and_then(|d| self.health.get(&d.name)).and_then(|h| h.as_ref().ok()).map(|h| h.status);
        if let remap_view::Action::ScanAgain = self.remap.show(ui, disk.as_ref(), &s, health)
            && let Some(d) = &disk
        {
            self.remap.reset();
            self.surface = Some(surface::start(d));
        }
    }

    // ------------------------------------------------------------------ dialogs

    fn modal(&mut self, ctx: &egui::Context) {
        let Some(m) = self.modal.take() else { return };
        let esc = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let mut keep = !esc;
        let mut next = None;
        match m {
            Modal::TrashMany { items } => {
                let total: u64 = items.iter().map(|(p, _)| p.size).sum();
                let problems: Vec<String> = items
                    .iter()
                    .filter(|(p, _)| !p.ok())
                    .map(|(p, _)| format!("{}: {}", p.path.display(), p.problems.join("; ")))
                    .collect();
                let mut confirm = false;
                egui::Modal::new(egui::Id::unique("trashmany")).show(ctx, |ui| {
                    let p = pal(ui);
                    ui.set_width(560.0);
                    ui.heading(tf!("Move {} items to trash?", items.len()));
                    ui.label(RichText::new(tf!("{} in total. Everything can be restored from the trash.", human(total))).color(p.weak));
                    ui.add_space(6.0);
                    egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                        for (plan, _) in &items {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(human(plan.size)).color(p.weak));
                                ui.add(egui::Label::new(RichText::new(plan.path.display().to_string()).color(p.text)).truncate());
                            });
                        }
                    });
                    if !problems.is_empty() {
                        theme::note(ui, RED, icons::X_CIRCLE, t!("Can't move these to the trash"), &problems.join("\n"));
                    }
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.add_enabled(problems.is_empty(), egui::Button::new(tf!("{}  Move to trash", icons::TRASH))).clicked() {
                            confirm = true;
                        }
                        if ui.button(t!("Cancel")).clicked() {
                            keep = false;
                        }
                    });
                });
                if !confirm && keep {
                    next = Some(Modal::TrashMany { items });
                } else if confirm {
                    // Remove later siblings first so earlier index paths stay valid.
                    let mut items = items;
                    items.sort_by(|a, b| b.1.cmp(&a.1));
                    let (mut ok, mut freed, mut failed) = (0, 0u64, Vec::new());
                    for (plan, idx) in &items {
                        match trash::apply(plan) {
                            Ok(()) => {
                                if let Some(t) = &mut self.tree {
                                    t.remove(idx);
                                }
                                ok += 1;
                                freed += plan.size;
                            }
                            Err(e) => failed.push(e),
                        }
                    }
                    self.tree_gen += 1;
                    self.selected = None;
                    self.multi.clear();
                    self.toast(if failed.is_empty() {
                        tf!("Moved {ok} items to trash · {} freed", human(freed))
                    } else {
                        tf!("Moved {ok}, {} failed: {}", failed.len(), failed[0])
                    });
                }
            }
            Modal::Trash { plan, idx } => {
                let mut confirm = false;
                egui::Modal::new(egui::Id::unique("trash")).show(ctx, |ui| {
                    ui.set_width(460.0);
                    ui.heading(t!("Move to trash?"));
                    ui.add_space(6.0);
                    plan_text(ui, &plan.describe());
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.add_enabled(plan.ok(), egui::Button::new(t!("Move to trash"))).clicked() {
                            confirm = true;
                        }
                        if ui.button(t!("Cancel")).clicked() {
                            keep = false;
                        }
                    });
                });
                if confirm {
                    keep = false;
                    match trash::apply(&plan) {
                        Ok(()) => {
                            if let Some(t) = &mut self.tree {
                                t.remove(&idx);
                            }
                            self.tree_gen += 1;
                            self.selected = None;
                            self.toast(tf!("Moved to trash: {}", plan.path.display()));
                        }
                        Err(e) => self.toast(tf!("Trash failed: {e}")),
                    }
                }
                if keep {
                    next = Some(Modal::Trash { plan, idx });
                }
            }
            Modal::Prealloc { mut path, mut size, mut plan, mut error } => {
                let mut create = false;
                egui::Modal::new(egui::Id::unique("prealloc")).show(ctx, |ui| {
                    ui.set_width(520.0);
                    ui.heading(t!("Preallocate"));
                    ui.label(RichText::new(t!("Reserve disk blocks for a new file. You see a dry run before anything is created.")).weak());
                    ui.add_space(8.0);
                    egui::Grid::new("pf").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                        ui.label(t!("Path"));
                        if ui.add(egui::TextEdit::singleline(&mut path).desired_width(420.0)).changed() {
                            plan = None;
                        }
                        ui.end_row();
                        ui.label(t!("Size"));
                        if ui.add(egui::TextEdit::singleline(&mut size).hint_text("10G, 512M…").desired_width(120.0)).changed() {
                            plan = None;
                        }
                        ui.end_row();
                    });
                    ui.add_space(8.0);
                    if let Some(e) = &error {
                        ui.colored_label(RED, e);
                    }
                    if let Some(p) = &plan {
                        egui::Frame::group(ui.style()).show(ui, |ui| {
                            ui.label(RichText::new(t!("Dry run")).strong());
                            plan_text(ui, &p.describe());
                        });
                        ui.add_space(8.0);
                    }
                    ui.horizontal(|ui| {
                        if ui.button(t!("Preview")).clicked() {
                            match units::parse(&size) {
                                Some(sz) => {
                                    error = None;
                                    plan = Some(prealloc::plan(Path::new(path.trim()), sz));
                                }
                                None => error = Some(t!("Size not understood (try 10G or 512M).").into()),
                            }
                        }
                        let can = plan.as_ref().is_some_and(prealloc::Plan::ok);
                        if ui.add_enabled(can, egui::Button::new(t!("Create file"))).clicked() {
                            create = true;
                        }
                        if ui.button(t!("Cancel")).clicked() {
                            keep = false;
                        }
                    });
                });
                if create {
                    keep = false;
                    let p = plan.clone().unwrap();
                    match prealloc::apply(&p) {
                        Ok(()) => {
                            self.toast(tf!("Reserved {} at {}", human(p.size), p.path.display()));
                            self.reload_disks();
                        }
                        Err(e) => self.toast(tf!("Preallocate failed: {e}")),
                    }
                }
                if keep {
                    next = Some(Modal::Prealloc { path, size, plan, error });
                }
            }
        }
        self.modal = next;
    }
}

fn plan_text(ui: &mut egui::Ui, text: &str) {
    theme::plan(ui, text);
}

fn cell_color(c: Cell, ui: &egui::Ui) -> Color32 {
    match c {
        Cell::Unread => ui.visuals().extreme_bg_color,
        Cell::Fast => GREEN,
        Cell::Ok => Color32::from_rgb(0x8f, 0xc9, 0x6b),
        Cell::Slow => YELLOW,
        Cell::VerySlow => Color32::from_rgb(0xe8, 0x7a, 0x3c),
        Cell::Error => RED,
    }
}

fn fmt_dur(s: u64) -> String {
    if s >= 3600 {
        format!("{}h{:02}m", s / 3600, s % 3600 / 60)
    } else {
        format!("{}m{:02}s", s / 60, s % 60)
    }
}


/// Sidebar entry: icon + label, accent tint when selected.
fn nav_item(ui: &mut egui::Ui, selected: bool, icon: &str, label: &str) -> egui::Response {
    let p = pal(ui);
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
    let painter = ui.painter();
    if selected {
        painter.rect_filled(rect, 10.0, p.accent_soft);
    } else if resp.hovered() {
        painter.rect_filled(rect, 10.0, p.track);
    }
    let fg = if selected { p.accent } else { p.text };
    painter.text(rect.left_center() + vec2(14.0, 0.0), Align2::LEFT_CENTER, icon, FontId::proportional(18.0), fg);
    painter.text(rect.left_center() + vec2(44.0, 0.0), Align2::LEFT_CENTER, label, FontId::proportional(14.5), fg);
    ui.add_space(2.0);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}


fn home_dir() -> PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// A round colour choice for the accent row.
fn accent_swatch(ui: &mut egui::Ui, c: Color32, selected: bool) -> egui::Response {
    let p = pal(ui);
    let (rect, resp) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
    let painter = ui.painter();
    painter.circle_filled(rect.center(), 9.0, c);
    if selected {
        painter.circle_stroke(rect.center(), 11.0, egui::Stroke::new(2.0, p.text));
    } else if resp.hovered() {
        painter.circle_stroke(rect.center(), 11.0, egui::Stroke::new(1.0, p.weak));
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A small preview card of a theme for the Appearance dialog.
fn theme_card(ui: &mut egui::Ui, t: theme::ThemeName, selected: bool, mode: Option<&str>) -> egui::Response {
    let p = pal(ui);
    let tp = t.palette();
    let (rect, resp) = ui.allocate_exact_size(vec2(126.0, 78.0), Sense::click());
    let painter = ui.painter();
    let preview = egui::Rect::from_min_size(rect.min, vec2(rect.width(), 54.0));
    painter.rect_filled(preview, 8.0, tp.bg);
    let side = egui::Rect::from_min_size(preview.min, vec2(18.0, preview.height()));
    painter.rect_filled(side, egui::CornerRadius { nw: 8, sw: 8, ne: 0, se: 0 }, tp.sidebar);
    painter.circle_filled(side.center_top() + vec2(0.0, 11.0), 4.0, tp.accent);
    // Mini treemap in the theme's colours.
    let x0 = side.right() + 6.0;
    let w = preview.right() - 6.0 - x0;
    let tiles = [
        (egui::Rect::from_min_size(egui::pos2(x0, preview.top() + 6.0), vec2(w * 0.5, 42.0)), tp.cat[0]),
        (egui::Rect::from_min_size(egui::pos2(x0 + w * 0.52, preview.top() + 6.0), vec2(w * 0.48, 24.0)), tp.cat[1]),
        (egui::Rect::from_min_size(egui::pos2(x0 + w * 0.52, preview.top() + 32.0), vec2(w * 0.23, 16.0)), tp.cat[3]),
        (egui::Rect::from_min_size(egui::pos2(x0 + w * 0.77, preview.top() + 32.0), vec2(w * 0.23, 16.0)), tp.cat[2]),
    ];
    for (r, c) in tiles {
        painter.rect_filled(r, 3.0, c);
    }
    if selected {
        painter.rect_stroke(preview.expand(2.0), 9.0, egui::Stroke::new(2.0, p.accent), egui::StrokeKind::Outside);
    } else if resp.hovered() {
        painter.rect_stroke(preview.expand(1.0), 9.0, egui::Stroke::new(1.0, p.weak), egui::StrokeKind::Outside);
    }
    painter.text(
        egui::pos2(rect.left() + 2.0, preview.bottom() + 12.0),
        Align2::LEFT_CENTER,
        t.label(),
        FontId::proportional(13.0),
        if selected { p.accent } else { p.text },
    );
    if let Some(icon) = mode {
        painter.text(
            egui::pos2(rect.right() - 2.0, preview.bottom() + 12.0),
            Align2::RIGHT_CENTER,
            icon,
            FontId::proportional(14.0),
            p.accent,
        );
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Initial window size; DISKSIGHT_WINDOW=WxH (docs/make-screenshots.sh) overrides it.
fn window_size() -> [f32; 2] {
    std::env::var("DISKSIGHT_WINDOW")
        .ok()
        .and_then(|v| {
            let (w, h) = v.split_once('x')?;
            Some([w.parse().ok()?, h.parse().ok()?])
        })
        .unwrap_or([1120.0, 720.0])
}

/// 6025 → "6,025".
fn thousands(n: u64) -> String {
    let d = n.to_string();
    let mut out = String::new();
    for (i, c) in d.chars().enumerate() {
        if i > 0 && (d.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}
