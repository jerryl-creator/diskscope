//! Recovery tab: the assistant, disk imaging, the lost-partition scan,
//! file recovery and the diagnostics report. Every tool here only reads
//! the source disk; restoring partitions is handed to the Partitions
//! view, with its dry run, safety checks and table backup.

use disksight_core::{t, tf};
use crate::files_view::date;
use crate::icons;
use crate::platform;
use crate::theme::{self, GREEN, RED, YELLOW, card, pal};
use crate::widgets;
use disksight_core::assistant::{self, Situation, Tool};
use disksight_core::category::Category;
use disksight_core::preview::Verdict;
use std::sync::Mutex;
use std::sync::atomic::AtomicUsize;
use disksight_core::drives::Disk;
use disksight_core::imaging::{self, St};
use disksight_core::lost::{self, FoundBy};
use disksight_core::partition::{Op, Style, Target};
use disksight_core::recover::{self, Listing};
use disksight_core::report::{self, Extra};
use disksight_core::smart::Health;
use disksight_core::task::Task;
use disksight_core::units::human;
use eframe::egui::{self, Color32, RichText, Sense, vec2};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Assistant,
    Image,
    Lost,
    Files,
    Clone,
    Report,
}

pub enum Out {
    Tool(Tool),
    /// Queue these edits in the partition editor for a disk or an image.
    Restore { image: Option<PathBuf>, ops: Vec<Op> },
}

pub struct RecoveryUi {
    pub page: Page,
    pub clone: crate::clone_view::CloneUi,
    situation: Option<Situation>,

    img_src: usize,
    img_dest: String,
    img_retries: u8,
    img_plan: Option<imaging::Plan>,
    img_job: Option<Arc<imaging::Job>>,

    lost_use_image: bool,
    lost_image: String,
    lost_deep: bool,
    lost_scan: Option<Arc<lost::Scan>>,
    lost_chosen: BTreeSet<usize>,
    lost_style: Option<Style>,
    lost_error: Option<String>,
    lost_seeded: bool,

    rec_sources: Option<Vec<recover::Source>>,
    rec_sel: usize,
    rec_image: String,
    rec_list: Option<(recover::Source, Arc<Task<Listing>>)>,
    listing: Option<(recover::Source, Arc<Listing>)>,
    list_error: Option<String>,
    rec_filter: String,
    rec_all: bool,
    rec_hide_bad: bool,
    rec_checked: BTreeSet<usize>,
    rec_view: Vec<usize>,
    /// (filter, include existing, hide bad, listing, kind, checks done / 500)
    rec_view_key: Option<ViewKey>,
    rec_dest: String,
    rec_job: Option<Arc<Task<recover::Outcome>>>,
    rec_result: Option<Result<recover::Outcome, String>>,
    rec_problems: Vec<String>,
    preview: crate::preview_view::PreviewUi,
    /// The running list task is a search by content.
    rec_carving: bool,
    /// Content search on a readable volume skips space used by existing files.
    rec_free_only: bool,
    /// Show only one kind of file (chips above the list).
    rec_type: Option<Category>,
    /// Files per kind in the current view's base set.
    rec_counts: [usize; Category::COUNT],
    /// Background check of the listed files' contents.
    rec_check: Option<Check>,
    rec_sort: Sort,
    rec_sort_desc: bool,
    /// Photo grid instead of the list.
    rec_grid: bool,
    thumbs: crate::thumbs::Thumbs,
    /// Bytes the running recovery copies.
    rec_job_bytes: u64,
    /// A Save to folder just used, for the app to remember.
    used_dest: Option<String>,
    /// Step 1 open again ("Change") while results are shown.
    rec_picker_open: bool,
    /// The SSD warning was acknowledged ("Got it").
    rec_ssd_ok: bool,
    /// Save to checked for (folder, bytes): its problems, none = fine.
    rec_dest_check: Option<((String, u64), Vec<String>)>,
    /// Deleted files in the view's base set rated partly overwritten.
    rec_damaged: usize,

    rep_path: String,
    rep_job: Option<Arc<Task<PathBuf>>>,
    rep_result: Option<Result<PathBuf, String>>,

    /// Results of finished work this session, for the report.
    done: Vec<Extra>,
}

impl Default for RecoveryUi {
    fn default() -> Self {
        RecoveryUi {
            page: Page::Assistant,
            clone: Default::default(),
            situation: None,
            img_src: 0,
            img_dest: String::new(),
            img_retries: 1,
            img_plan: None,
            img_job: None,
            lost_use_image: false,
            lost_image: String::new(),
            lost_deep: false,
            lost_scan: None,
            lost_chosen: BTreeSet::new(),
            lost_style: None,
            lost_error: None,
            lost_seeded: false,
            rec_sources: None,
            rec_sel: 0,
            rec_image: String::new(),
            rec_list: None,
            listing: None,
            list_error: None,
            rec_filter: String::new(),
            rec_all: false,
            rec_hide_bad: false,
            rec_checked: BTreeSet::new(),
            rec_view: Vec::new(),
            rec_view_key: None,
            rec_dest: String::new(),
            rec_job: None,
            preview: Default::default(),
            rec_carving: false,
            rec_free_only: true,
            rec_type: None,
            rec_counts: [0; Category::COUNT],
            rec_check: None,
            rec_sort: Sort::Best,
            rec_sort_desc: false,
            // Screenshots (docs/make-screenshots.sh) can start in the photo grid.
            rec_grid: std::env::var_os("DISKSIGHT_RECOVER_GRID").is_some(),
            thumbs: Default::default(),
            rec_job_bytes: 0,
            used_dest: None,
            rec_picker_open: false,
            rec_ssd_ok: false,
            rec_dest_check: None,
            rec_damaged: 0,
            rec_result: None,
            rec_problems: Vec::new(),
            rep_path: String::new(),
            rep_job: None,
            rep_result: None,
            done: Vec::new(),
        }
    }
}

/// A folder on a mounted drive other than `exclude`, with the most free space.
fn suggest_dir(disks: &[Disk], exclude: Option<&str>) -> Option<(PathBuf, u64)> {
    disks
        .iter()
        .filter(|d| Some(d.name.as_str()) != exclude)
        .flat_map(|d| &d.partitions)
        .filter(|p| p.mount.as_deref().is_some_and(|m| m != "[swap]" && !m.starts_with("/boot") && m != "/efi"))
        .filter_map(|p| Some((PathBuf::from(p.mount.clone()?), p.fs_free?)))
        .max_by_key(|x| x.1)
}

fn st_color(s: St, track: Color32) -> Color32 {
    match s {
        St::Finished => GREEN,
        St::NonTried => track,
        St::NonTrimmed | St::NonScraped => YELLOW,
        St::Bad => RED,
    }
}

fn fmt_dur(s: u64) -> String {
    if s >= 3600 { format!("{}h{:02}m", s / 3600, s % 3600 / 60) } else { format!("{}m{:02}s", s / 60, s % 60) }
}

fn accent_button(ui: &mut egui::Ui, enabled: bool, icon: &str, text: &str) -> bool {
    let p = pal(ui);
    let b = egui::Button::new(RichText::new(format!("{icon}  {text}")).color(if enabled { Color32::WHITE } else { p.weak })).fill(if enabled { p.accent } else { p.track });
    ui.add_enabled(enabled, b).clicked()
}

fn problems(ui: &mut egui::Ui, items: &[String]) {
    if !items.is_empty() {
        ui.add_space(6.0);
        theme::note(ui, RED, icons::X_CIRCLE, t!("Can't save there"), &items.join("\n"));
    }
}

impl RecoveryUi {
    pub fn busy(&self) -> bool {
        self.img_job.as_ref().is_some_and(|j| !j.is_finished())
            || self.lost_scan.as_ref().is_some_and(|s| !s.is_finished())
            || self.rec_list.is_some()
            || self.rec_job.is_some()
            || self.preview.busy()
            || self.thumbs.busy()
            || self.rec_check.as_ref().is_some_and(|c| !c.task.is_finished())
            || self.rep_job.is_some()
            || self.clone.busy()
    }

    /// Running jobs, for the job tray, with the page that shows each.
    pub fn jobs(&self) -> Vec<crate::jobs::Job<Page>> {
        use crate::jobs::Job;
        let mut v = Vec::new();
        if let Some(j) = self.img_job.as_ref().filter(|j| !j.is_finished()) {
            v.push(Job::new(icons::COPY, t!("Imaging a drive"), Some(j.fraction()), Page::Image));
        }
        if let Some(s) = self.lost_scan.as_ref().filter(|s| !s.is_finished()) {
            v.push(Job::new(icons::MAGNIFYING_GLASS, t!("Looking for lost partitions"), Some(s.fraction()), Page::Lost));
        }
        if let Some((_, t)) = &self.rec_list {
            let label = if self.rec_carving { t!("Searching by content") } else { t!("Reading the file list") };
            let frac = (t.total.load(std::sync::atomic::Ordering::Relaxed) > 0).then(|| t.fraction() as f64);
            v.push(Job::new(icons::MAGNIFYING_GLASS, label, frac, Page::Files));
        }
        if let Some(t) = &self.rec_job {
            v.push(Job::new(icons::LIFEBUOY, t!("Recovering files"), Some(t.fraction() as f64), Page::Files));
        }
        if let Some(c) = self.rec_check.as_ref().filter(|c| !c.task.is_finished()) {
            v.push(Job::new(icons::SHIELD_CHECK, t!("Checking found files"), Some(c.task.fraction() as f64), Page::Files));
        }
        if self.rep_job.is_some() {
            v.push(Job::new(icons::CLIPBOARD_TEXT, t!("Writing the report"), None, Page::Report));
        }
        if let Some((label, frac)) = self.clone.progress() {
            v.push(Job::new(icons::COPY, label, frac, Page::Clone));
        }
        v
    }

    pub fn stop_all(&self) {
        if let Some(j) = &self.img_job {
            j.stop();
        }
        if let Some(s) = &self.lost_scan {
            s.stop();
        }
        if let Some((_, t)) = &self.rec_list {
            t.stop();
        }
        if let Some(t) = &self.rec_job {
            t.stop();
        }
        if let Some(c) = &self.rec_check {
            c.task.stop();
        }
        self.thumbs.stop();
        self.clone.stop();
    }

    /// Opens the lost-partition scan for the selected disk.
    pub fn open_lost_for_disk(&mut self) {
        self.page = Page::Lost;
        self.lost_use_image = false;
    }

    fn poll(&mut self) {
        if let Some((src, t)) = &self.rec_list
            && let Some(r) = t.take()
        {
            match r {
                Ok(l) => {
                    let l = Arc::new(l);
                    self.listing = Some((src.clone(), l.clone()));
                    self.list_error = None;
                    if let Some(c) = &self.rec_check {
                        c.task.stop();
                    }
                    self.rec_check = Some(Check::start(src.clone(), l.clone()));
                    self.rec_type = None;
                    // Screenshots (docs/make-screenshots.sh): show a photo preview.
                    if std::env::var_os("DISKSIGHT_SCREENSHOT").is_some()
                        && let Some(i) = l.items.iter().position(|it| it.deleted && it.condition == recover::Condition::Good && disksight_core::preview::is_image(&it.name))
                    {
                        let src = src.clone();
                        self.rec_list = None;
                        self.preview.request(i, src, l);
                        self.rec_checked.clear();
                        self.rec_view_key = None;
                        return;
                    }
                }
                Err(e) => self.list_error = Some(e),
            }
            self.rec_list = None;
            self.rec_checked.clear();
            self.rec_view_key = None;
            self.preview.clear();
        }
        if let Some(t) = &self.rec_job
            && let Some(r) = t.take()
        {
            if let Ok(o) = &r {
                self.done.push(Extra { title: t!("File recovery").into(), lines: vec![o.summary()] });
                // Saved: start the next pick from nothing (the finish card shows).
                self.rec_checked.clear();
            }
            self.rec_result = Some(r);
            self.rec_job = None;
        }
        if let Some(t) = &self.rep_job
            && let Some(r) = t.take()
        {
            self.rep_result = Some(r);
            self.rep_job = None;
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        disks: &[Disk],
        disk_sel: &mut usize,
        health: &HashMap<String, Result<Health, String>>,
        trim: Option<bool>,
        extras: &[Extra],
    ) -> Option<Out> {
        self.poll();
        theme::page_title(ui, icons::LIFEBUOY, t!("Recovery"), t!("Careful, read-only tools for getting data back. Nothing here writes to the disk you are rescuing."));
        widgets::segmented(
            ui,
            &mut self.page,
            &[
                (Page::Assistant, icons::COMPASS, t!("Assistant")),
                (Page::Image, icons::COPY, t!("Image disk")),
                (Page::Lost, icons::MAGNIFYING_GLASS, t!("Lost partitions")),
                (Page::Files, icons::ARROW_U_UP_LEFT, t!("Recover files")),
                (Page::Clone, icons::COPY, t!("Clone")),
                (Page::Report, icons::CLIPBOARD_TEXT, t!("Report")),
            ],
        );
        ui.add_space(12.0);
        if self.page == Page::Assistant {
            return self.assistant(ui, disks, disk_sel, health, trim); // scrolls itself
        }
        if self.page == Page::Files && self.listing.is_some() {
            let p = pal(ui);
            egui::Panel::bottom("recover-actions")
                .resizable(false)
                .frame(egui::Frame::new().fill(p.card).stroke(egui::Stroke::new(1.0, p.border)).corner_radius(12).inner_margin(egui::Margin::symmetric(16, 10)))
                .show(ui, |ui| self.action_bar(ui, disks));
            ui.add_space(4.0);
        }
        // The other pages grow with results (file lists, previews): scroll.
        egui::ScrollArea::vertical()
            .id_salt(("recovery-page", self.page as u8))
            .auto_shrink(false)
            .show(ui, |ui| match self.page {
                Page::Image => {
                    self.image_page(ui, disks);
                    None
                }
                Page::Lost => self.lost_page(ui, disks, disk_sel),
                Page::Files => self.files_page(ui, disks),
                Page::Clone => {
                    self.clone.show(ui, disks, health);
                    None
                }
                Page::Report => {
                    self.report_page(ui, disks, health, extras);
                    None
                }
                Page::Assistant => None,
            })
            .inner
    }

    // ------------------------------------------------------------ assistant

    fn assistant(&mut self, ui: &mut egui::Ui, disks: &[Disk], disk_sel: &mut usize, health: &HashMap<String, Result<Health, String>>, trim: Option<bool>) -> Option<Out> {
        let p = pal(ui);
        let mut out = None;
        let Some(sit) = self.situation else {
            ui.label(RichText::new(t!("What happened?")).size(18.0).strong().color(p.text));
            ui.add_space(8.0);
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                let cols = if ui.available_width() > 820.0 { 2 } else { 1 };
                let w = (ui.available_width() - 16.0 * (cols as f32 - 1.0)) / cols as f32;
                for row in Situation::ALL.chunks(cols) {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 16.0;
                        for s in row {
                            let resp = ui
                                .allocate_ui_with_layout(vec2(w, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                                    card(ui, |ui| {
                                        let (icon, c) = situation_look(*s);
                                        ui.horizontal_top(|ui| {
                                            let (r, _) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::hover());
                                            ui.painter().rect_filled(r, 12.0, c.gamma_multiply(0.16));
                                            ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, icon, egui::FontId::proportional(24.0), c);
                                            ui.add_space(4.0);
                                            ui.vertical(|ui| {
                                                ui.set_width(ui.available_width() - 24.0);
                                                ui.label(RichText::new(s.title()).strong().size(15.0).color(p.text));
                                                ui.label(RichText::new(s.blurb()).color(p.weak));
                                            });
                                            ui.label(RichText::new(icons::CARET_RIGHT).size(16.0).color(p.weak));
                                        });
                                    })
                                })
                                .response
                                .interact(Sense::click())
                                .on_hover_cursor(egui::CursorIcon::PointingHand);
                            if resp.hovered() {
                                ui.painter().rect_stroke(resp.rect, 14.0, egui::Stroke::new(1.5, p.accent), egui::StrokeKind::Inside);
                            }
                            if resp.clicked() {
                                self.situation = Some(*s);
                            }
                        }
                    });
                    ui.add_space(14.0);
                }
            });
            return None;
        };

        ui.horizontal(|ui| {
            if ui.button(t!("← All situations")).clicked() {
                self.situation = None;
            }
            ui.label(RichText::new(sit.title()).size(18.0).strong().color(p.text));
        });
        ui.add_space(6.0);
        if sit != Situation::NotDetected {
            ui.horizontal(|ui| {
                ui.label(RichText::new(t!("Drive:")).color(p.weak));
                disk_combo(ui, "asdisk", disks, disk_sel);
            });
        }
        let disk = disks.get(*disk_sel).cloned();
        let ctx = assistant::Context {
            health: disk.as_ref().and_then(|d| health.get(&d.name)).and_then(|h| h.as_ref().ok()).map(|h| h.status),
            trim,
            disk: disk.filter(|_| sit != Situation::NotDetected),
        };
        ui.add_space(10.0);
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let mut n = 0;
            for st in assistant::steps(sit, &ctx) {
                let color = if st.caution { YELLOW } else { p.text };
                egui::Frame::new()
                    .fill(if st.caution { YELLOW.gamma_multiply(0.08) } else { p.card })
                    .stroke(egui::Stroke::new(1.0, if st.caution { YELLOW.gamma_multiply(0.5) } else { p.border }))
                    .corner_radius(12)
                    .inner_margin(14)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            if st.caution {
                                ui.label(RichText::new(icons::WARNING).size(20.0).color(YELLOW));
                            } else {
                                n += 1;
                                ui.label(RichText::new(format!("{n}")).size(20.0).strong().color(p.accent));
                            }
                            ui.vertical(|ui| {
                                ui.label(RichText::new(&st.title).strong().color(color));
                                ui.add(egui::Label::new(RichText::new(&st.detail).color(p.weak)).wrap());
                                if let Some(t) = st.tool {
                                    ui.add_space(4.0);
                                    if ui.add(theme::icon_button(icons::CARET_RIGHT, t.label())).clicked() {
                                        out = Some(Out::Tool(t));
                                    }
                                }
                            });
                        });
                    });
                ui.add_space(8.0);
            }
        });
        out
    }

    // ------------------------------------------------------------ imaging

    fn image_page(&mut self, ui: &mut egui::Ui, disks: &[Disk]) {
        let p = pal(ui);
        let running = self.img_job.as_ref().is_some_and(|j| !j.is_finished());
        let sources: Vec<imaging::Source> = disks
            .iter()
            .flat_map(|d| std::iter::once(imaging::Source::disk(d)).chain(d.partitions.iter().map(|x| imaging::Source::partition(d, x))))
            .filter(imaging::Source::openable)
            .collect();
        card(ui, |ui| {
            theme::intro(ui, "image", t!("Copies a disk to an image file, so you can rescue files from the copy instead of the failing drive. Readable areas are copied first, then bad areas sector by sector. Stop at any time; starting again with the same file resumes. The map file works with GNU ddrescue too."));
            ui.add_enabled_ui(!running, |ui| {
                egui::Grid::new("imgform").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                    let name = ui.label(t!("Copy from")).id;
                    let label = sources.get(self.img_src).map_or("—".into(), |s| s.label.clone());
                    egui::ComboBox::from_id_salt("imgsrc").width(440.0).selected_text(label).show_ui(ui, |ui| {
                        for (i, s) in sources.iter().enumerate() {
                            if ui.selectable_value(&mut self.img_src, i, &s.label).changed() {
                                self.img_plan = None;
                            }
                        }
                    }).response.labelled_by(name);
                    ui.end_row();
                    ui.label(t!("Save image as"));
                    ui.horizontal(|ui| {
                        if ui.add(egui::TextEdit::singleline(&mut self.img_dest).hint_text(t!("on a different drive, e.g. E:\\rescue\\disk.img")).desired_width(380.0)).changed() {
                            self.img_plan = None;
                        }
                        if ui.button(t!("Suggest")).clicked()
                            && let Some(src) = sources.get(self.img_src)
                        {
                            match suggest_dir(disks, src.disk.as_deref()) {
                                Some((dir, _)) => {
                                    let name = Path::new(&src.path).file_name().map_or("disk".into(), |n| n.to_string_lossy().replace([':', '\\'], ""));
                                    self.img_dest = dir.join(format!("{}-rescue.img", if name.is_empty() { "disk" } else { &name })).display().to_string();
                                    self.img_plan = None;
                                }
                                None => self.img_plan = None,
                            }
                        }
                    });
                    ui.end_row();
                    ui.label(t!("Retries for bad sectors"));
                    if ui.add(egui::DragValue::new(&mut self.img_retries).range(0..=5)).changed() {
                        self.img_plan = None;
                    }
                    ui.end_row();
                });
            });
            ui.add_space(8.0);
            if !running {
                ui.horizontal(|ui| {
                    if ui.button(t!("Preview")).clicked()
                        && let Some(src) = sources.get(self.img_src)
                    {
                        self.img_plan = Some(imaging::plan(src, Path::new(self.img_dest.trim()), self.img_retries, disks));
                    }
                    let can = self.img_plan.as_ref().is_some_and(imaging::Plan::ok);
                    if accent_button(ui, can, icons::PLAY, t!("Start imaging")) {
                        let plan = self.img_plan.take().unwrap();
                        self.img_job = Some(imaging::start(plan));
                    }
                });
                if let Some(plan) = &self.img_plan {
                    ui.add_space(6.0);
                    theme::plan(ui, &plan.describe());
                }
                if suggest_dir(disks, sources.get(self.img_src).and_then(|s| s.disk.as_deref())).is_none() {
                    ui.add_space(6.0);
                    theme::note(ui, YELLOW, icons::USB, t!("Connect another drive first"), t!("The image needs a drive to be saved on, and it must not be the disk being copied."));
                }
            }
        });
        ui.add_space(12.0);

        let Some(job) = self.img_job.clone() else { return };
        card(ui, |ui| {
            if let Some(e) = job.error.lock().unwrap().clone() {
                theme::note(ui, RED, icons::X_CIRCLE, t!("Imaging failed"), &e);
                return;
            }
            let finished = job.is_finished();
            ui.horizontal(|ui| {
                let (state, color) = if !finished {
                    (job.phase().to_string(), p.text)
                } else if job.bad() == 0 && job.fraction() >= 1.0 {
                    (t!("Done: every sector copied").into(), GREEN)
                } else if job.cancel.load(Relaxed) {
                    (t!("Stopped: start again with the same file to resume").into(), YELLOW)
                } else {
                    (t!("Done, with unreadable areas").into(), YELLOW)
                };
                ui.label(RichText::new(state).strong().color(color));
                ui.label(
                    RichText::new(tf!("{} · {}/s · {} · {} read errors",
                        job.summary(),
                        human(job.speed() as u64),
                        fmt_dur(job.elapsed().as_secs()),
                        job.read_errors.load(Relaxed)
                    ))
                    .color(p.weak),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if !finished && ui.add(theme::icon_button(icons::STOP, t!("Stop"))).clicked() {
                        job.stop();
                    }
                });
            });
            ui.add(egui::ProgressBar::new(job.fraction() as f32).show_percentage().fill(p.accent).corner_radius(6));
            ui.add_space(8.0);
            // Map of the disk: worst state per square.
            let map = job.map.lock().unwrap().clone();
            let (cell, gap) = (10.0, 2.0);
            let width = ui.available_width();
            let cols = ((width + gap) / (cell + gap)).floor().max(1.0) as usize;
            let rows = 16usize;
            let n = cols * rows;
            let per = map.size.div_ceil(n as u64).max(1);
            let (rect, _) = ui.allocate_exact_size(vec2(width, rows as f32 * (cell + gap)), Sense::hover());
            for k in 0..n {
                let a = k as u64 * per;
                if a >= map.size {
                    break;
                }
                let min = rect.min + vec2((k % cols) as f32 * (cell + gap), (k / cols) as f32 * (cell + gap));
                ui.painter().rect_filled(egui::Rect::from_min_size(min, vec2(cell, cell)), 2.0, st_color(map.worst(a, (a + per).min(map.size)), p.track));
            }
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(tf!("1 square ≈ {}", human(per))).weak());
                for s in [St::Finished, St::NonTried, St::NonTrimmed, St::Bad] {
                    let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                    ui.painter().rect_filled(r, 2.0, st_color(s, p.track));
                    ui.label(format!("{} {}", s.label(), human(map.bytes(s))));
                }
            });
            if finished {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let dest = job.plan.dest.display().to_string();
                    if ui.add(theme::icon_button(icons::MAGNIFYING_GLASS, t!("Find lost partitions in the image"))).clicked() {
                        self.lost_use_image = true;
                        self.lost_image = dest.clone();
                        self.lost_scan = None;
                        self.page = Page::Lost;
                    }
                    if ui.add(theme::icon_button(icons::ARROW_U_UP_LEFT, t!("Recover files from the image"))).clicked() {
                        self.rec_image = dest.clone();
                        self.open_image_sources();
                        self.page = Page::Files;
                    }
                    if ui.add(theme::icon_button(icons::ARROW_SQUARE_OUT, &tf!("Show in {}", platform::file_manager_name()))).clicked() {
                        let _ = platform::reveal(&job.plan.dest);
                    }
                });
            }
        });
        if job.is_finished() && !self.done.iter().any(|e| e.lines.first().is_some_and(|l| l.contains(&job.plan.dest.display().to_string()))) {
            self.done.push(Extra {
                title: t!("Disk imaging").into(),
                lines: vec![format!("{} → {}", job.plan.source.label, job.plan.dest.display()), job.summary()],
            });
        }
    }

    // ------------------------------------------------------------ lost partitions

    fn lost_target(&self, disks: &[Disk], disk_sel: usize) -> Result<Target, String> {
        if self.lost_use_image {
            let p = PathBuf::from(self.lost_image.trim());
            Target::image(&p).map_err(|e| format!("{}: {e}", p.display()))
        } else {
            disks.get(disk_sel).map(Target::disk).ok_or_else(|| t!("no disk selected").into())
        }
    }

    fn lost_page(&mut self, ui: &mut egui::Ui, disks: &[Disk], disk_sel: &mut usize) -> Option<Out> {
        let p = pal(ui);
        let running = self.lost_scan.as_ref().is_some_and(|s| !s.is_finished());
        let mut out = None;
        card(ui, |ui| {
            theme::intro(ui, "lost", t!("Finds partitions that vanished from the disk's table, so a missing drive letter can come back. It looks at the backup GPT, filesystem headers at every 1 MiB and old cylinder boundaries, and NTFS backup boot sectors. The scan only reads."));
            ui.add_enabled_ui(!running, |ui| {
                ui.horizontal(|ui| {
                    ui.radio_value(&mut self.lost_use_image, false, t!("Disk"));
                    ui.add_enabled_ui(!self.lost_use_image, |ui| disk_combo(ui, "lostdisk", disks, disk_sel));
                });
                ui.horizontal(|ui| {
                    ui.radio_value(&mut self.lost_use_image, true, t!("Disk image file"));
                    ui.add_enabled(self.lost_use_image, egui::TextEdit::singleline(&mut self.lost_image).hint_text(t!("path to a .img made with Image disk")).desired_width(380.0));
                });
                ui.checkbox(&mut self.lost_deep, t!("Deep scan: also look inside filesystems that were found (slower; finds partitions hidden by a stale header)"));
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if running {
                    if ui.add(theme::icon_button(icons::STOP, t!("Stop"))).clicked() {
                        self.lost_scan.as_ref().unwrap().stop();
                    }
                } else if accent_button(ui, true, icons::PLAY, t!("Scan")) {
                    match self.lost_target(disks, *disk_sel) {
                        Ok(t) => {
                            self.lost_scan = Some(lost::start(t, !self.lost_deep));
                            self.lost_chosen.clear();
                            self.lost_seeded = false;
                            self.lost_style = None;
                            self.lost_error = None;
                        }
                        Err(e) => self.lost_error = Some(e),
                    }
                }
            });
            if let Some(e) = &self.lost_error {
                ui.add_space(6.0);
                theme::note(ui, RED, icons::X_CIRCLE, t!("Can't scan this"), e);
            }
        });
        ui.add_space(12.0);

        let scan = self.lost_scan.clone()?;
        if let Some(e) = scan.error.lock().unwrap().clone() {
            theme::note(ui, RED, icons::X_CIRCLE, t!("The scan failed"), &e);
            return None;
        }
        let found = scan.found.lock().unwrap().clone();
        let table = scan.table.lock().unwrap().clone();
        if scan.is_finished() && !self.lost_seeded {
            self.lost_chosen = lost::default_selection(&found).into_iter().collect();
            self.lost_seeded = true;
        }
        card(ui, |ui| {
            if !scan.is_finished() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(tf!("Scanning… {} of {} · {}", human(scan.done.load(Relaxed)), human(scan.total), fmt_dur(scan.elapsed_secs())));
                });
                ui.add(egui::ProgressBar::new(scan.fraction() as f32).fill(p.accent).corner_radius(6));
            } else {
                let missing = found.iter().filter(|f| !f.listed).count();
                ui.label(
                    RichText::new(if found.is_empty() {
                        t!("Nothing found.").to_string()
                    } else if missing == 0 {
                        tf!("{} partition(s) found, all already in the table.", found.len())
                    } else {
                        tf!("{} partition(s) found, {missing} missing from the table.", found.len())
                    })
                    .strong()
                    .color(if missing > 0 { YELLOW } else { p.text }),
                );
                if let Some(t) = &table
                    && let Some(r) = &t.read_only
                {
                    theme::note(ui, YELLOW, icons::LOCK_SIMPLE, t!("The current table can't be changed here"), r);
                }
            }
            ui.add_space(6.0);
            if !found.is_empty() {
                egui::Grid::new("lostgrid").striped(true).num_columns(7).spacing([14.0, 6.0]).show(ui, |ui| {
                    for h in ["", t!("Start"), t!("Size"), t!("Filesystem"), t!("Label"), t!("Found by"), ""] {
                        ui.label(RichText::new(h).color(p.weak));
                    }
                    ui.end_row();
                    for (i, f) in found.iter().enumerate() {
                        let mut on = self.lost_chosen.contains(&i);
                        let tick = ui.add_enabled(scan.is_finished(), egui::Checkbox::without_text(&mut on));
                        tick.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, scan.is_finished(), on, tf!("Choose partition {}", i + 1)));
                        if tick.changed() {
                            if on {
                                self.lost_chosen.insert(i);
                            } else {
                                self.lost_chosen.remove(&i);
                            }
                        }
                        ui.label(human(f.start));
                        ui.label(format!("{}{}", if f.size_guessed { "≈ " } else { "" }, human(f.size)));
                        let fs = f.probe.as_ref().map_or("unknown".into(), |x| x.fs.label().to_string());
                        ui.label(RichText::new(&fs).color(theme::part_color(&fs)));
                        ui.label(f.probe.as_ref().and_then(|x| x.label.clone()).or_else(|| f.entry.as_ref().map(|e| e.name.clone())).unwrap_or_default());
                        ui.label(RichText::new(f.by.label()).color(p.weak));
                        if f.listed {
                            theme::pill(ui, t!("in table"), GREEN);
                        } else if f.by == FoundBy::BackupGpt {
                            theme::pill(ui, t!("backup only"), YELLOW);
                        } else {
                            theme::pill(ui, "missing", YELLOW);
                        }
                        ui.end_row();
                    }
                });
            }
        });

        if !scan.is_finished() || found.is_empty() {
            return None;
        }
        let table = table?;
        let chosen: Vec<usize> = self.lost_chosen.iter().copied().filter(|&i| i < found.len()).collect();
        let overlap = chosen.iter().enumerate().any(|(k, &a)| chosen[k + 1..].iter().any(|&b| found[a].start < found[b].end() && found[b].start < found[a].end()));
        let style = self.lost_style.unwrap_or_else(|| lost::suggested_style(&table, &found, &chosen));
        ui.add_space(12.0);
        card(ui, |ui| {
            ui.label(RichText::new(t!("Restore")).strong().color(p.text));
            let rebuild = table.style != Some(style) || table.read_only.is_some();
            ui.horizontal(|ui| {
                ui.label(t!("Partition table:"));
                let mut s = style;
                egui::ComboBox::from_id_salt("loststyle").selected_text(s.label()).show_ui(ui, |ui| {
                    ui.selectable_value(&mut s, Style::Gpt, "GPT");
                    ui.selectable_value(&mut s, Style::Mbr, "MBR");
                });
                if s != style {
                    self.lost_style = Some(s);
                }
                ui.label(
                    RichText::new(if rebuild { t!("a new table is written that lists the chosen partitions") } else { t!("missing partitions are added to the current table") })
                        .color(p.weak),
                );
            });
            if overlap {
                theme::note(ui, RED, icons::WARNING, t!("The chosen partitions overlap"), t!("Untick one of each overlapping pair."));
            }
            ui.add_space(6.0);
            ui.label(
                RichText::new(t!("Next you see the change in the partition editor as a dry run. The current table area is backed up before anything is written, and can be restored from there."))
                    .small()
                    .color(p.weak),
            );
            ui.add_space(6.0);
            if accent_button(ui, !overlap && !chosen.is_empty(), icons::ARROW_U_UP_LEFT, t!("Review restore in partition editor…")) {
                match lost::restore_ops(&scan.target.path, &table, &found, &chosen, style) {
                    Ok(ops) => {
                        out = Some(Out::Restore { image: self.lost_use_image.then(|| PathBuf::from(self.lost_image.trim())), ops });
                        self.done.push(Extra {
                            title: t!("Lost partition scan").into(),
                            lines: chosen.iter().map(|&i| found[i].describe()).collect(),
                        });
                    }
                    Err(e) => self.lost_error = Some(e),
                }
            }
        });
        out
    }

    // ------------------------------------------------------------ files

    /// Fills Save to with the folder used last time, if it still exists
    /// (a USB drive may be gone). The checks before copying still apply.
    pub fn remember_dest(&mut self, dest: Option<&str>) {
        if let Some(d) = dest
            && self.rec_dest.is_empty()
            && Path::new(d).is_dir()
        {
            self.rec_dest = d.to_string();
        }
    }

    /// The Save to folder of a recovery that just started, once.
    pub fn take_used_dest(&mut self) -> Option<String> {
        self.used_dest.take()
    }

    /// Reads the file list of `src` in the background.
    fn start_list(&mut self, src: recover::Source) {
        self.rec_picker_open = false;
        let s2 = src.clone();
        let task = Task::spawn(move |t| {
            recover::with_volume(&s2, |vol| {
                recover::list(vol, |d, total| {
                    t.done.store(d, Relaxed);
                    t.total.store(total, Relaxed);
                    !t.cancelled()
                })
            })
            .map_err(|e| disksight_core::rawio::denied(e).to_string())
        });
        self.rec_list = Some((src, task));
        self.rec_result = None;
        self.rec_carving = false;
    }

    /// Searches `src` by content in the background.
    fn start_carve(&mut self, src: recover::Source) {
        self.rec_picker_open = false;
        let s2 = src.clone();
        let free_only = self.rec_free_only && !src.raw;
        let task = Task::spawn(move |t| {
            recover::with_volume(&s2, |vol| {
                t.total.store(s2.len, Relaxed);
                recover::carve::search_volume(vol, s2.len, free_only, |d, n| {
                    t.done.store(d, Relaxed);
                    *t.note.lock().unwrap() = n.to_string();
                    !t.cancelled()
                })
            })
            .map_err(|e| disksight_core::rawio::denied(e).to_string())
        });
        self.rec_list = Some((src, task));
        self.rec_result = None;
        self.rec_carving = true;
    }

    /// From the guided start: Recover files on `src`, its file list read
    /// (or searched by content when it has no filesystem).
    pub fn start_from(&mut self, src: recover::Source, disks: &[Disk]) {
        self.page = Page::Files;
        self.rec_picker_open = false;
        let list = self.rec_sources.insert(all_sources(disks));
        self.rec_sel = match list.iter().position(|s| *s == src) {
            Some(i) => i,
            None => {
                list.push(src.clone());
                list.len() - 1
            }
        };
        if self.rec_list.is_some() || self.rec_job.is_some() {
            return; // something is running: leave the choice on the page
        }
        if src.raw { self.start_carve(src) } else { self.start_list(src) }
    }

    /// `--recover-image FILE`: Recover files on that image, its file list
    /// read (or searched by content when it has no filesystem).
    pub fn open_recover_image(&mut self, path: &Path, disks: &[Disk]) {
        self.page = Page::Files;
        self.rec_sources = Some(all_sources(disks));
        self.rec_image = path.display().to_string();
        self.open_image_sources();
        if let Some(src) = self.rec_sources.as_ref().and_then(|l| l.get(self.rec_sel)).cloned()
            && self.list_error.is_none()
        {
            if src.raw { self.start_carve(src) } else { self.start_list(src) }
        }
    }

    fn open_image_sources(&mut self) {
        let path = PathBuf::from(self.rec_image.trim());
        match recover::sources_in_image(&path) {
            Ok(v) if v.is_empty() => self.list_error = Some(tf!("No NTFS, FAT, exFAT or ext4 volume found in {}", path.display())),
            Ok(v) => {
                let list = self.rec_sources.get_or_insert_with(Vec::new);
                // Select the first volume with a filesystem, else the whole image.
                let pick = v.iter().find(|s| !s.raw).or(v.first()).cloned();
                for s in v {
                    if !list.contains(&s) {
                        list.push(s);
                    }
                }
                self.rec_sel = pick.and_then(|p| list.iter().position(|s| *s == p)).unwrap_or(list.len() - 1);
                self.list_error = None;
            }
            Err(e) => self.list_error = Some(format!("{}: {e}", path.display())),
        }
    }

    fn files_page(&mut self, ui: &mut egui::Ui, disks: &[Disk]) -> Option<Out> {
        let p = pal(ui);
        if self.rec_sources.is_none() {
            self.rec_sources = Some(all_sources(disks));
        }
        let sources = self.rec_sources.clone().unwrap_or_default();
        let busy = self.rec_list.is_some() || self.rec_job.is_some();
        let step = if matches!(self.rec_result, Some(Ok(_))) && self.rec_checked.is_empty() {
            4
        } else if self.rec_job.is_some() || !self.rec_checked.is_empty() {
            3
        } else if self.listing.is_some() || self.rec_list.is_some() {
            2
        } else {
            1
        };
        steps(ui, step);
        ui.add_space(10.0);
        // The source being read or shown, else the one picked.
        let current = self.rec_list.as_ref().map(|(s, _)| s.clone()).or_else(|| self.listing.as_ref().map(|(s, _)| s.clone()));
        let folded = current.is_some() && !self.rec_picker_open;
        if let Some(cur) = current.as_ref().filter(|_| folded) {
            egui::Frame::new().fill(p.track).corner_radius(12).inner_margin(egui::Margin::symmetric(14, 10)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(if cur.disk.is_some() { icons::HARD_DRIVE } else { icons::FILE }).size(18.0).color(p.weak));
                    ui.add(egui::Label::new(RichText::new(&cur.label).strong().color(p.text)).truncate());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add_enabled(!busy, egui::Button::new(t!("Change"))).on_disabled_hover_text(t!("Stop the running task first")).clicked() {
                            self.rec_picker_open = true;
                        }
                    });
                });
            });
        } else {
            card(ui, |ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    ui.horizontal(|ui| {
                        let name = ui.label(RichText::new(t!("Drive")).strong()).id;
                        let label = sources.get(self.rec_sel).map_or(t!("no NTFS, FAT, exFAT or ext4 volume found").into(), |s| s.label.clone());
                        egui::ComboBox::from_id_salt("recsrc").width(460.0).selected_text(label).show_ui(ui, |ui| {
                            for (i, s) in sources.iter().enumerate() {
                                ui.selectable_value(&mut self.rec_sel, i, &s.label);
                            }
                        }).response.labelled_by(name);
                        if ui.add(theme::icon_button(icons::ARROW_CLOCKWISE, "")).on_hover_text(t!("Look for drives again")).clicked() {
                            self.rec_sources = Some(all_sources(disks));
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(t!("or an image file")).color(p.weak));
                        ui.add(egui::TextEdit::singleline(&mut self.rec_image).hint_text(t!("disk or partition image")).desired_width(340.0));
                        if ui.button(t!("Add")).clicked() {
                            self.open_image_sources();
                        }
                    });
                });
                ui.add_space(10.0);
                let sel = sources.get(self.rec_sel).cloned();
                let can_list = !busy && sel.as_ref().is_some_and(|s| !s.raw);
                let mut go = None;
                ui.columns(2, |cols| {
                    let quick = theme::choice_card(
                        &mut cols[0],
                        icons::LIGHTNING,
                        t!("Quick: read the file list"),
                        t!("Recently deleted files, with their names. Seconds."),
                        can_list,
                        if sel.as_ref().is_some_and(|s| s.raw) { t!("This source has no readable filesystem here: use the deep search.") } else { "" },
                    );
                    let deep = theme::choice_card(
                        &mut cols[1],
                        icons::MAGNIFYING_GLASS,
                        t!("Deep: search by content"),
                        t!("After formatting or a RAW drive. Finds photos, videos and documents; names are lost. Slower."),
                        !busy && sel.is_some(),
                        "",
                    );
                    if sel.as_ref().is_some_and(|s| !s.raw) {
                        cols[1].checkbox(&mut self.rec_free_only, t!("Free space only (faster; skips files that still exist)"));
                    }
                    go = if quick { Some(false) } else if deep { Some(true) } else { None };
                });
                if let (Some(deep), Some(src)) = (go, sel) {
                    if deep { self.start_carve(src) } else { self.start_list(src) }
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    egui::CollapsingHeader::new(RichText::new(t!("How does this work?")).small().color(p.weak)).id_salt("rec-how").show(ui, |ui| {
                        ui.label(
                            RichText::new(t!("Quick reads the filesystem's own table (NTFS, FAT, exFAT or ext4): every file it still describes, deleted ones included, with names and folders. Deep reads the whole drive looking for the start of photos, videos and documents, so it works after formatting or on a \"RAW\" drive, but names are lost and it takes as long as reading the drive. Either way the drive is only read; you copy what you pick to another drive."))
                                .small()
                                .color(p.weak),
                        );
                    });
                    if current.is_some() && ui.small_button(t!("Keep current results")).clicked() {
                        self.rec_picker_open = false;
                    }
                });
            });
        }
        if let Some((_, t)) = &self.rec_list {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.spinner();
                if self.rec_carving {
                    let (d, n) = (t.done.load(Relaxed), t.total.load(Relaxed));
                    let eta = disksight_core::units::time_left(d, n, t.elapsed_secs()).map(|e| format!(" · {e}")).unwrap_or_default();
                    ui.label(tf!("Searching by content… {} of {} · {} found{eta}", human(d), human(n), t.note()));
                } else {
                    ui.label(tf!("Reading the file table… {} records", t.done.load(Relaxed)));
                }
                ui.add(egui::ProgressBar::new(t.fraction()).desired_width(220.0).fill(p.accent));
                if ui.button(t!("Stop")).clicked() {
                    t.stop();
                }
            });
        }
        let shown = current.as_ref().or(sources.get(self.rec_sel));
        if shown.is_some_and(|s| s.ssd) && !self.rec_ssd_ok {
            ui.add_space(8.0);
            let mut ok = false;
            theme::callout(
                ui,
                YELLOW,
                icons::WARNING,
                t!("This is an SSD: deleted files may already be erased"),
                t!("TRIM wipes them soon after deletion: they read back as zeros (on BitLocker, as random bytes) even when rated Good. Check recovered files before relying on them."),
                |ui| ok = ui.button(t!("Got it")).clicked(),
            );
            self.rec_ssd_ok |= ok;
        }
        if let Some(e) = &self.list_error {
            ui.add_space(8.0);
            theme::callout(ui, RED, icons::X_CIRCLE, t!("Couldn't read this drive"), e, |_| {});
        }
        ui.add_space(12.0);

        let (src, listing) = self.listing.clone()?;
        let mut preview_pick = None;
        // Filtered, sorted view (recomputed when the filter changes, and as
        // content checks arrive while bad files are hidden).
        // Every 500 results, and once more when the check is over.
        let checked = if self.rec_hide_bad { self.rec_check.as_ref().map_or(0, |c| c.task.done.load(Relaxed) as usize / 500 * 2 + c.task.is_finished() as usize) } else { 0 };
        let kind = self.rec_type.map_or(usize::MAX, Category::index);
        let sort = self.rec_sort as usize * 2 + self.rec_sort_desc as usize;
        let key = (self.rec_filter.to_lowercase(), self.rec_all, self.rec_hide_bad, Arc::as_ptr(&listing) as usize, kind, checked, sort);
        if self.rec_view_key.as_ref() != Some(&key) {
            // One lock for the whole pass (the check keeps writing to it).
            let verdicts = self.rec_check.as_ref().map(|c| c.verdicts.clone());
            let guard = verdicts.as_ref().map(|v| v.lock().unwrap());
            let bad = |i: usize| guard.as_ref().and_then(|v| v.get(i).copied().flatten()).and_then(Verdict::good) == Some(false);
            let mut counts = [0usize; Category::COUNT];
            let mut damaged = 0;
            let mut v: Vec<usize> = Vec::new();
            for (i, it) in listing.items.iter().enumerate() {
                if !(key.1 || it.deleted) || (key.2 && (!it.condition.recoverable() || bad(i))) {
                    continue;
                }
                if !key.0.is_empty() && !it.name.to_lowercase().contains(&key.0) && !it.folder.to_lowercase().contains(&key.0) {
                    continue;
                }
                let cat = Category::of(&it.name);
                counts[cat.index()] += 1;
                damaged += matches!(it.condition, recover::Condition::Partial(_)) as usize;
                if self.rec_type.is_none_or(|t| t == cat) {
                    v.push(i);
                }
            }
            drop(guard);
            self.rec_counts = counts;
            self.rec_damaged = damaged;
            match self.rec_sort {
                Sort::Best => v.sort_by_key(|&i| {
                    let it = &listing.items[i];
                    (it.condition.rank(), std::cmp::Reverse(it.size))
                }),
                Sort::Size => v.sort_by_key(|&i| listing.items[i].size),
                Sort::Date => v.sort_by_key(|&i| listing.items[i].modified),
                Sort::Name => v.sort_by_cached_key(|&i| listing.items[i].name.to_lowercase()),
            }
            if self.rec_sort_desc {
                v.reverse();
            }
            self.rec_view = v;
            self.rec_view_key = Some(key);
        }
        ui.add_space(12.0);
        // The big answer, once the content check has something to say.
        if let Some(c) = &self.rec_check {
            let (done, good, gone) = c.tally();
            if c.planned > 0 && done > 0 {
                let (color, icon) = if good > 0 { (GREEN, icons::SHIELD_CHECK) } else { (YELLOW, icons::WARNING) };
                let title = if good == 1 { t!("1 file looks intact").to_string() } else { tf!("{good} files look intact") };
                let mut line = tf!("of {} deleted files found", listing.deleted);
                if gone > 0 {
                    line.push_str(&tf!(" · {gone} erased or overwritten"));
                }
                if !c.task.is_finished() {
                    line.push_str(&tf!(" · still checking ({done} of {})", c.planned));
                }
                theme::hero(ui, color, None, icon, &title, &line, true);
                ui.add_space(10.0);
            }
        }
        card(ui, |ui| {
            ui.horizontal(|ui| {
                let shown_files = if self.rec_all { listing.items.len() } else { listing.deleted };
                ui.label(RichText::new(if self.rec_all { tf!("{shown_files} files") } else { tf!("{shown_files} deleted files") }).size(16.0).strong().color(p.text));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.selectable_label(self.rec_grid, tf!("{}  Grid", icons::GRID_FOUR)).on_hover_text(t!("Thumbnails: see which photos are worth recovering")).clicked() {
                        self.rec_grid = true;
                    }
                    if ui.selectable_label(!self.rec_grid, tf!("{}  List", icons::ROWS)).clicked() {
                        self.rec_grid = false;
                    }
                    ui.menu_button(tf!("{}  Options", icons::GEAR_SIX), |ui| {
                        ui.checkbox(&mut self.rec_all, t!("Include existing files"));
                        ui.checkbox(&mut self.rec_hide_bad, t!("Hide unrecoverable"));
                        ui.separator();
                        let what = self.rec_type.map_or(t!("shown").to_string(), |t| t.label().to_lowercase());
                        if ui.button(tf!("Select all {what}")).on_hover_text(t!("Leaves out files the content check found erased or overwritten")).clicked() {
                            let verdicts = self.rec_check.as_ref().map(|c| c.verdicts.lock().unwrap());
                            let bad = |i: usize| verdicts.as_ref().and_then(|v| v.get(i).copied().flatten()).and_then(Verdict::good) == Some(false);
                            self.rec_checked.extend(self.rec_view.iter().copied().filter(|&i| listing.items[i].condition.recoverable() && !bad(i)));
                            ui.close();
                        }
                        if ui.button(t!("Select none")).clicked() {
                            self.rec_checked.clear();
                            ui.close();
                        }
                    });
                    ui.add(egui::TextEdit::singleline(&mut self.rec_filter).hint_text(tf!("{}  Filter by name or folder", icons::MAGNIFYING_GLASS)).desired_width(200.0));
                });
            });
            ui.add_space(4.0);
            // Kinds of file, with counts: one click shows one kind.
            ui.horizontal_wrapped(|ui| {
                let total: usize = self.rec_counts.iter().sum();
                if ui.selectable_label(self.rec_type.is_none(), tf!("All {total}")).clicked() {
                    self.rec_type = None;
                }
                for c in Category::ALL {
                    let n = self.rec_counts[c.index()];
                    if n > 0 && ui.selectable_label(self.rec_type == Some(c), format!("{} {n}", c.label())).clicked() {
                        self.rec_type = if self.rec_type == Some(c) { None } else { Some(c) };
                        if self.rec_type == Some(Category::Images) {
                            self.rec_grid = true; // photos are easiest to judge by eye
                        }
                    }
                }
            });
            // What the content check found, as the same pills the files carry.
            ui.add_space(2.0);
            ui.horizontal_wrapped(|ui| {
                if let Some(c) = &self.rec_check {
                    let (done, _, gone) = c.tally();
                    if !c.task.is_finished() {
                        ui.add(egui::Spinner::new().size(12.0));
                        ui.label(RichText::new(tf!("Checking contents… {done} of {}", c.planned)).small().color(p.weak));
                    }
                    if c.planned > 0 {
                        if self.rec_damaged > 0 {
                            theme::pill(ui, &tf!("{} damaged", self.rec_damaged), YELLOW);
                        }
                        if gone > 0 {
                            theme::pill(ui, &tf!("{gone} erased or overwritten"), RED);
                            if !self.rec_hide_bad && c.task.is_finished() && ui.small_button(t!("Hide them")).clicked() {
                                self.rec_hide_bad = true;
                            }
                        }
                    }
                }
            });
            if let Some(n) = &listing.note {
                ui.add_space(6.0);
                theme::callout(ui, p.accent, icons::INFO, t!("About this filesystem"), n, |_| {});
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                // Column headings over the list; a compact "Sort by" row over the grid.
                let grid = self.rec_grid;
                if grid {
                    ui.label(RichText::new(t!("Sort by")).small().color(p.weak));
                }
                let w = |w: f32| if grid { 0.0 } else { w };
                let (sort, desc) = (&mut self.rec_sort, &mut self.rec_sort_desc);
                sort_head(ui, w(LEAD_W), t!("Best"), Sort::Best, false, sort, desc);
                sort_head(ui, w(SIZE_W), t!("Size"), Sort::Size, true, sort, desc);
                sort_head(ui, w(DATE_W), if grid { t!("Date") } else { t!("Modified") }, Sort::Date, true, sort, desc);
                sort_head(ui, 0.0, t!("Name"), Sort::Name, false, sort, desc);
            });
            if self.rec_grid {
                let side = 150.0;
                let gap = ui.spacing().item_spacing.x;
                let per_row = (((ui.available_width() + gap) / (side + gap)).floor() as usize).max(1);
                let rows = self.rec_view.len().div_ceil(per_row);
                let row_h = side + 36.0;
                let height = (rows as f32 * (row_h + ui.spacing().item_spacing.y)).clamp(row_h, 3.0 * row_h + 60.0);
                let mut visible = Vec::new();
                egui::ScrollArea::vertical().id_salt("recover-grid").max_height(height).auto_shrink([false, true]).show_rows(ui, row_h, rows, |ui, range| {
                    for r in range {
                        ui.horizontal(|ui| {
                            for k in r * per_row..((r + 1) * per_row).min(self.rec_view.len()) {
                                let i = self.rec_view[k];
                                visible.push(i);
                                let verdict = self.rec_check.as_ref().and_then(|c| c.get(i));
                                let (toggled, open) = tile(ui, i, &listing.items[i], self.thumbs.get(i), verdict, self.rec_checked.contains(&i), self.preview.selected() == Some(i), side);
                                match toggled {
                                    Some(true) => {
                                        self.rec_checked.insert(i);
                                    }
                                    Some(false) => {
                                        self.rec_checked.remove(&i);
                                    }
                                    None => {}
                                }
                                if open {
                                    preview_pick = Some(i);
                                }
                            }
                        });
                    }
                });
                let ctx = ui.ctx().clone();
                self.thumbs.update(&ctx, &src, &listing, &visible);
            } else {
                // Rows are as tall as a control (tick box), whatever the density.
                let row_h = ui.spacing().interact_size.y.max(26.0);
                // The page scrolls; the list gets its own room (up to ~16 rows).
                let height = (self.rec_view.len() as f32 * (row_h + ui.spacing().item_spacing.y) + 4.0).clamp(row_h * 3.0, 420.0);
                egui::ScrollArea::vertical().max_height(height).auto_shrink([false, true]).show_rows(ui, row_h, self.rec_view.len(), |ui, range| {
                    for k in range {
                        let i = self.rec_view[k];
                        let it = &listing.items[i];
                        ui.horizontal(|ui| {
                            ui.set_height(row_h);
                            ui.allocate_ui_with_layout(vec2(LEAD_W, row_h), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                ui.set_width(LEAD_W);
                                let mut on = self.rec_checked.contains(&i);
                                let tick = ui.add_enabled(it.condition.recoverable(), egui::Checkbox::without_text(&mut on));
                                tick.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, it.condition.recoverable(), on, tf!("Recover {}", it.name)));
                                if tick.changed() {
                                    if on {
                                        self.rec_checked.insert(i);
                                    } else {
                                        self.rec_checked.remove(&i);
                                    }
                                }
                                let verdict = self.rec_check.as_ref().and_then(|ch| ch.get(i));
                                let (label, c) = condition_pill(it, verdict, p.weak);
                                let r = paint_pill(ui, label, c);
                                ui.interact(r, ui.scope_id().with(("cond", i)), Sense::hover()).on_hover_text(verdict.map_or_else(|| it.condition.label(), |v| format!("{}\n{}", it.condition.label(), v.message())));
                            });
                            ui.add_sized([SIZE_W, row_h], egui::Label::new(RichText::new(human(it.size)).color(p.text)));
                            ui.add_sized([DATE_W, row_h], egui::Label::new(RichText::new(date(it.modified)).small().color(p.weak)));
                            let name = if it.deleted { RichText::new(&it.name).color(p.text) } else { RichText::new(&it.name).color(p.weak) };
                            let name = if self.preview.selected() == Some(i) { name.underline() } else { name };
                            let resp = ui.add(egui::Label::new(name).truncate().sense(Sense::click()));
                            if resp.clicked() {
                                preview_pick = Some(i);
                            }
                            resp.on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(tf!("{}\n{} · {}\nClick to preview", it.path(), it.condition.label(), format!("{}{}", if it.deleted { t!("deleted") } else { t!("exists") }, if it.modified != 0 { tf!(" · modified {}", date(it.modified)) } else { String::new() })));
                            if !it.folder.is_empty() {
                                ui.add(egui::Label::new(RichText::new(format!("{}  {}", icons::FOLDER_SIMPLE, it.folder.replace('/', std::path::MAIN_SEPARATOR_STR))).small().color(p.weak)).truncate());
                            }
                        });
                    }
                });
            }
            if self.rec_view.is_empty() {
                ui.add_space(8.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new(icons::MAGNIFYING_GLASS).size(30.0).color(p.weak));
                    ui.label(RichText::new(if listing.deleted == 0 && !self.rec_all { t!("No deleted files are recorded here") } else { t!("No files match") }).strong().color(p.text));
                    ui.label(
                        RichText::new(if listing.deleted == 0 && !self.rec_all { t!("Try the deep search: it finds photos and documents by their content.") } else { t!("Clear the filter or pick another kind.") })
                            .small()
                            .color(p.weak),
                    );
                });
                ui.add_space(8.0);
            }
            ui.label(RichText::new(if self.rec_grid { t!("Click a picture to preview it; tick it to recover.") } else { t!("Click a name to preview it before recovering.") }).small().color(p.weak));
        });
        if let Some(i) = preview_pick {
            self.preview.request(i, src.clone(), listing.clone());
        }
        if self.preview.show(ui, &listing, self.rec_job.is_none())
            && let Some(i) = self.preview.selected()
        {
            self.start_recover(vec![i], src.clone(), listing.clone(), disks);
        }
        ui.add_space(12.0);

        None
    }

    /// Copies `picks` to the Save to folder in the background, unless the
    /// folder has a problem (shown in the bar).
    fn start_recover(&mut self, picks: Vec<usize>, src: recover::Source, listing: Arc<Listing>, disks: &[Disk]) {
        let bytes: u64 = picks.iter().map(|&i| listing.items[i].size).sum();
        let dest = PathBuf::from(self.rec_dest.trim());
        self.rec_problems = recover::dest_problems(&dest, &src, bytes, disks);
        if !self.rec_problems.is_empty() {
            return;
        }
        self.rec_job_bytes = bytes;
        self.used_dest = Some(dest.display().to_string());
        self.rec_job = Some(Task::spawn(move |t| {
            recover::with_volume(&src, |vol| {
                recover::recover(vol, &listing, &picks, &dest, |b| {
                    t.done.store(b, Relaxed);
                    !t.cancelled()
                })
            })
            .map_err(|e| e.to_string())
        }));
        self.rec_result = None;
    }

    /// The bar pinned under Recover files: what is ticked, where it goes,
    /// and the Recover button, without scrolling past the list.
    fn action_bar(&mut self, ui: &mut egui::Ui, disks: &[Disk]) {
        let p = pal(ui);
        let Some((src, listing)) = self.listing.clone() else { return };
        let picks: Vec<usize> = self.rec_checked.iter().copied().collect();
        let bytes: u64 = picks.iter().map(|&i| listing.items[i].size).sum();
        // Finished: say so plainly, with the next two things to do.
        if let Some(Ok(o)) = &self.rec_result
            && self.rec_checked.is_empty()
            && self.rec_job.is_none()
        {
            let (o, mut open, mut more) = (o.clone(), false, false);
            let (c, title) = if o.failed.is_empty() { (GREEN, tf!("{} file(s) saved to {}", o.saved, o.dest.display())) } else { (YELLOW, tf!("{} saved, {} could not be read", o.saved, o.failed.len())) };
            let mut body = tf!("{} in all.", human(o.bytes));
            if !o.partial.is_empty() {
                body += &tf!(" Damaged parts were filled with zeros in: {}.", o.partial.iter().take(3).cloned().collect::<Vec<_>>().join(", "));
            }
            if !o.failed.is_empty() {
                body += &tf!(" Not saved: {}.", o.failed.iter().take(3).cloned().collect::<Vec<_>>().join(", "));
            }
            theme::callout(ui, c, icons::CHECK_CIRCLE, &title, &body, |ui| {
                more = ui.button(t!("Recover more")).clicked();
                open = ui.add(theme::icon_button(icons::FOLDER_OPEN, t!("Open folder"))).on_hover_text(tf!("Show in {}", platform::file_manager_name())).clicked();
            });
            if open {
                let _ = platform::reveal(&o.dest);
            }
            if more {
                self.rec_result = None;
            }
            return;
        }
        // Is Save to usable? Checked when the folder or the size changes.
        let dest = self.rec_dest.trim().to_string();
        let key = (dest.clone(), bytes);
        if !dest.is_empty() && self.rec_dest_check.as_ref().map(|(k, _)| k) != Some(&key) {
            let found = recover::dest_problems(Path::new(&dest), &src, bytes, disks);
            self.rec_dest_check = Some((key, found));
        }
        let dest_ok = !dest.is_empty() && self.rec_dest_check.as_ref().is_some_and(|(_, v)| v.is_empty());
        ui.horizontal(|ui| {
            ui.label(RichText::new(tf!("{} selected", picks.len())).strong().color(if picks.is_empty() { p.weak } else { p.text }));
            ui.label(RichText::new(format!("· {}", human(bytes))).color(p.weak));
            ui.add_space(12.0);
            ui.label(t!("Save to"));
            ui.add(egui::TextEdit::singleline(&mut self.rec_dest).hint_text(t!("a folder on a different drive")).desired_width(300.0));
            if dest_ok {
                ui.label(RichText::new(tf!("{} different drive", icons::CHECK)).small().color(GREEN));
            } else if !dest.is_empty()
                && let Some((_, v)) = &self.rec_dest_check
                && let Some(first) = v.first()
            {
                ui.label(RichText::new(icons::WARNING).color(YELLOW)).on_hover_text(first);
            }
            if ui.button(t!("Suggest")).clicked()
                && let Some((dir, _)) = suggest_dir(disks, src.disk.as_deref())
            {
                self.rec_dest = dir.join("Recovered files").display().to_string();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if let Some(t) = &self.rec_job {
                    if ui.button(t!("Stop")).clicked() {
                        t.stop();
                    }
                    ui.label(tf!("Copying… {} of {}", human(t.done.load(Relaxed)), human(self.rec_job_bytes)));
                    ui.spinner();
                } else if accent_button(ui, !picks.is_empty(), icons::ARROW_U_UP_LEFT, &tf!("Recover {} file{}", picks.len(), if picks.len() == 1 { "" } else { "s" })) {
                    self.start_recover(picks.clone(), src.clone(), listing.clone(), disks);
                }
            });
        });
        problems(ui, &self.rec_problems);
        match &self.rec_result {
            Some(Ok(o)) => {
                ui.label(RichText::new(o.summary()).small().color(if o.failed.is_empty() { GREEN } else { YELLOW }));
            }
            Some(Err(e)) => {
                theme::note(ui, RED, icons::X_CIRCLE, t!("Recovery failed"), e);
            }
            None => {}
        }
    }

    // ------------------------------------------------------------ report

    fn report_page(&mut self, ui: &mut egui::Ui, disks: &[Disk], health: &HashMap<String, Result<Health, String>>, extras: &[Extra]) {
        let p = pal(ui);
        if self.rep_path.is_empty() {
            self.rep_path = report::default_path().display().to_string();
        }
        card(ui, |ui| {
            theme::intro(ui, "report", t!("One HTML file with every drive's health, details and storage map, to keep or send to someone helping you. It also has the SMART attributes and the scans run in this session. It includes serial numbers; share it only with people you trust."));
            ui.horizontal(|ui| {
                ui.label(t!("Save as"));
                ui.add(egui::TextEdit::singleline(&mut self.rep_path).desired_width(460.0));
            });
            ui.add_space(6.0);
            let mut all: Vec<Extra> = extras.to_vec();
            all.extend(self.done.iter().cloned());
            if !all.is_empty() {
                ui.label(RichText::new(tf!("Also includes: {}", all.iter().map(|e| e.title.clone()).collect::<Vec<_>>().join(", "))).small().color(p.weak));
            }
            ui.horizontal(|ui| {
                if self.rep_job.is_some() {
                    ui.spinner();
                    ui.label(t!("Reading every drive…"));
                } else if accent_button(ui, true, icons::CLIPBOARD_TEXT, t!("Create report")) {
                    let (d, h, path) = (disks.to_vec(), health.clone(), PathBuf::from(self.rep_path.trim()));
                    self.rep_result = None;
                    self.rep_job = Some(Task::spawn(move |_| {
                        let infos = report::gather(&d, &h);
                        let html = report::html(&infos, &all);
                        report::save(&path, &html).map_err(|e| format!("{}: {e}", path.display()))?;
                        Ok(path)
                    }));
                }
            });
            match &self.rep_result {
                Some(Ok(path)) => {
                    ui.add_space(6.0);
                    let mut show = false;
                    theme::callout(ui, GREEN, icons::CHECK_CIRCLE, t!("Report saved"), &path.display().to_string(), |ui| {
                        show = ui.add(theme::icon_button(icons::FOLDER_OPEN, &tf!("Show in {}", platform::file_manager_name()))).clicked();
                    });
                    if show {
                        let _ = platform::reveal(path);
                    }
                    // Next report gets a fresh name.
                    if Path::new(&self.rep_path) == path.as_path() && path.exists() {
                        self.rep_path = report::default_path().display().to_string();
                        if Path::new(&self.rep_path).exists() {
                            self.rep_path = self.rep_path.replace(".html", "-2.html");
                        }
                    }
                }
                Some(Err(e)) => {
                    ui.add_space(6.0);
                    theme::note(ui, RED, icons::X_CIRCLE, t!("Couldn't create the report"), e);
                }
                None => {}
            }
        });
    }
}

fn disk_combo(ui: &mut egui::Ui, id: &str, disks: &[Disk], sel: &mut usize) {
    let label = disks.get(*sel).map_or("—".into(), |d| format!("{}  {}  {}", d.name, d.model, human(d.size)));
    egui::ComboBox::from_id_salt(id).width(360.0).selected_text(label).show_ui(ui, |ui| {
        for (i, d) in disks.iter().enumerate() {
            ui.selectable_value(sel, i, format!("{}  {}  {}{}", d.name, d.model, human(d.size), if d.is_system { "  (system)" } else { "" }));
        }
    });
}

/// Volumes with a filesystem first, then whole disks for a content search.
pub fn all_sources(disks: &[Disk]) -> Vec<recover::Source> {
    let mut v = recover::sources(disks);
    v.extend(recover::disk_sources(disks));
    v
}

type ViewKey = (String, bool, bool, usize, usize, usize, usize);

/// Order of the Recover files list.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sort {
    /// Most likely to come back whole first, then largest.
    Best,
    Size,
    Date,
    Name,
}

/// Width of the tick, condition dot and content mark at the start of a row.
const LEAD_W: f32 = 132.0;
const SIZE_W: f32 = 70.0;
const DATE_W: f32 = 84.0;

/// A column heading that sorts by it; clicking the active one flips the
/// order. `first_desc`: the first click sorts largest / newest first.
fn sort_head(ui: &mut egui::Ui, width: f32, label: &str, by: Sort, first_desc: bool, sort: &mut Sort, desc: &mut bool) {
    let p = pal(ui);
    let on = *sort == by;
    let text = if on { format!("{label} {}", if *desc { icons::CARET_DOWN } else { icons::CARET_UP }) } else { label.to_string() };
    let b = egui::Button::new(RichText::new(text).small().strong().color(if on { p.accent } else { p.weak })).frame(false);
    let r = if width > 0.0 { ui.add_sized([width, 18.0], b) } else { ui.add(b) };
    if r.on_hover_text(t!("Sort by this; click again to reverse")).clicked() {
        if on {
            *desc = !*desc;
        } else {
            *sort = by;
            *desc = first_desc;
        }
    }
}

/// One line of text cut to `width` with "…".
fn one_line(ui: &egui::Ui, text: &str, size: f32, color: Color32, width: f32) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::single_section(text.to_owned(), egui::TextFormat::simple(egui::FontId::proportional(size), color));
    job.wrap = egui::text::TextWrapping { max_width: width, max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    ui.painter().layout_job(job)
}

/// One tile of the photo grid: the thumbnail (or why there is none), a
/// tick box, the content mark, name, size and date. Returns the new tick
/// state if it was clicked, and whether the picture was clicked (preview).
/// The three steps of Recover files; `current` 1..=3, 4 = all done.
fn steps(ui: &mut egui::Ui, current: usize) {
    let p = pal(ui);
    let names = [t!("Pick the drive"), t!("Find files"), t!("Save them")];
    ui.horizontal(|ui| {
        let line_w = ((ui.available_width() - 3.0 * 140.0) / 2.0).max(16.0);
        for (k, name) in names.iter().enumerate() {
            let n = k + 1;
            let (done, now) = (n < current, n == current);
            let c = if done { GREEN } else if now { p.accent } else { p.weak };
            let (r, _) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::hover());
            if done || now {
                ui.painter().circle_filled(r.center(), 12.0, c.gamma_multiply(0.18));
            } else {
                ui.painter().circle_stroke(r.center(), 11.5, egui::Stroke::new(1.0, p.border));
            }
            let mark = if done { icons::CHECK.to_string() } else { n.to_string() };
            ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, mark, egui::FontId::proportional(13.0), c);
            let text = RichText::new(*name).color(if done || now { p.text } else { p.weak });
            ui.label(if now { text.strong() } else { text });
            if n < 3 {
                let (l, _) = ui.allocate_exact_size(vec2(line_w, 24.0), Sense::hover());
                ui.painter().hline(l.x_range(), l.center().y, egui::Stroke::new(1.0, if done { GREEN.gamma_multiply(0.5) } else { p.border }));
            }
        }
    });
}

/// Icon and colour of a situation card in the Assistant.
fn situation_look(s: Situation) -> (&'static str, Color32) {
    match s {
        Situation::DeletedFiles => (icons::TRASH, Color32::from_rgb(0x4f, 0x9c, 0xf9)),
        Situation::PartitionMissing => (icons::SQUARES_FOUR, Color32::from_rgb(0xa7, 0x7b, 0xf3)),
        Situation::DriveFailing => (icons::HEARTBEAT, RED),
        Situation::NotDetected => (icons::USB, YELLOW),
        Situation::CheckDrive => (icons::SHIELD_CHECK, GREEN),
    }
}

/// Short condition word and colour: the content check wins when it found
/// the data gone.
fn condition_pill(it: &recover::Item, verdict: Option<Verdict>, weak: Color32) -> (&'static str, Color32) {
    if verdict.and_then(Verdict::good) == Some(false) {
        return (t!("Erased"), RED);
    }
    match it.condition {
        recover::Condition::Good => (t!("Good"), GREEN),
        recover::Condition::Partial(_) => (t!("Damaged"), YELLOW),
        recover::Condition::Empty => (t!("Empty"), weak),
        recover::Condition::Overwritten => (t!("Overwritten"), RED),
        recover::Condition::Incomplete => (t!("Incomplete"), YELLOW),
        recover::Condition::Unsupported(_) => (t!("Unsupported"), weak),
    }
}

/// A pill in the row, taking its own room.
fn paint_pill(ui: &mut egui::Ui, text: &str, color: Color32) -> egui::Rect {
    let g = ui.painter().layout_no_wrap(text.to_string(), egui::FontId::proportional(11.5), color);
    let (r, _) = ui.allocate_exact_size(vec2(g.size().x + 16.0, 18.0), Sense::hover());
    ui.painter().rect_filled(r, 9.0, color.gamma_multiply(0.16));
    ui.painter().galley(r.center() - g.size() / 2.0, g, color);
    r
}

/// A pill painted with its right edge and vertical centre at `right`;
/// returns its width.
fn pill_at(ui: &egui::Ui, right: egui::Pos2, text: &str, color: Color32) -> f32 {
    let g = ui.painter().layout_no_wrap(text.to_string(), egui::FontId::proportional(11.0), color);
    let r = egui::Rect::from_min_max(egui::pos2(right.x - g.size().x - 14.0, right.y - 9.0), egui::pos2(right.x, right.y + 9.0));
    ui.painter().rect_filled(r, 9.0, color.gamma_multiply(0.16));
    ui.painter().galley(r.center() - g.size() / 2.0, g, color);
    r.width()
}

#[allow(clippy::too_many_arguments)]
fn tile(ui: &mut egui::Ui, id: usize, it: &recover::Item, thumb: Option<&crate::thumbs::Thumb>, verdict: Option<Verdict>, ticked: bool, previewed: bool, side: f32) -> (Option<bool>, bool) {
    use crate::thumbs::Thumb;
    let p = pal(ui);
    let (rect, resp) = ui.allocate_exact_size(vec2(side, side + 36.0), Sense::click());
    let pic = egui::Rect::from_min_size(rect.min, vec2(side, side));
    let hovered = resp.hovered();
    let stroke = if ticked || previewed {
        egui::Stroke::new(2.0, p.accent)
    } else if hovered {
        egui::Stroke::new(1.0, p.accent.gamma_multiply(0.6))
    } else {
        egui::Stroke::new(1.0, p.border)
    };
    ui.painter().rect(pic, 8.0, p.track, stroke, egui::StrokeKind::Inside);
    let bad = verdict.and_then(Verdict::good) == Some(false) || matches!(thumb, Some(Thumb::None(Some(v))) if v.good() == Some(false));
    match thumb {
        Some(Thumb::Image(t)) => {
            let s = t.resolution_vec2();
            let scale = ((side - 10.0) / s.x).min((side - 10.0) / s.y);
            let r = egui::Rect::from_center_size(pic.center(), s * scale);
            egui::Image::new((t.id(), r.size())).corner_radius(4).paint_at(ui, r);
        }
        Some(Thumb::Loading) => {
            // A child Ui: placing it must not move this row's cursor.
            ui.new_child(egui::UiBuilder::new().max_rect(egui::Rect::from_center_size(pic.center(), vec2(22.0, 22.0)))).add(egui::Spinner::new());
        }
        _ => {
            let ext = it.name.rsplit_once('.').map(|(_, e)| e.to_uppercase()).unwrap_or_default();
            let (icon, c, text) = if bad {
                (icons::WARNING, RED, t!("Erased or overwritten").to_string())
            } else if disksight_core::preview::shows_picture(&it.name) {
                (icons::IMAGE, p.weak, t!("No preview").to_string())
            } else {
                (icons::FILE, p.weak, ext)
            };
            ui.painter().text(pic.center() - vec2(0.0, 10.0), egui::Align2::CENTER_CENTER, icon, egui::FontId::proportional(34.0), c);
            let g = one_line(ui, &text, 11.0, c, side - 12.0);
            ui.painter().galley(pic.center() + vec2(-g.size().x / 2.0, 18.0), g, c);
        }
    }
    // The tick box, drawn here so it shows on dark and busy pictures alike
    // (and takes no room in the row).
    let tick = egui::Rect::from_min_size(pic.min + vec2(7.0, 7.0), vec2(20.0, 20.0));
    let can = it.condition.recoverable();
    let t = ui.interact(tick.expand(3.0), ui.scope_id().with(("tile-tick", id)), if can { Sense::click() } else { Sense::hover() });
    let edge = if t.hovered() && can { p.accent } else { p.weak };
    if ticked {
        ui.painter().rect(tick, 5.0, p.accent, egui::Stroke::NONE, egui::StrokeKind::Inside);
        ui.painter().text(tick.center(), egui::Align2::CENTER_CENTER, icons::CHECK, egui::FontId::proportional(14.0), theme::text_on(p.accent));
    } else if hovered || t.hovered() {
        // Shown on hover only, so the pictures stay clean.
        ui.painter().rect(tick, 5.0, p.card.gamma_multiply(if can { 0.9 } else { 0.5 }), egui::Stroke::new(1.5, edge), egui::StrokeKind::Inside);
    }
    t.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, can, ticked, tf!("Recover {}", it.name)));
    let toggled = t.on_hover_text(if can { t!("Tick to recover") } else { t!("Nothing left to recover") }).clicked().then_some(!ticked);
    let name = one_line(ui, &it.name, 12.5, if it.deleted { p.text } else { p.weak }, side);
    ui.painter().galley(egui::pos2(rect.min.x, pic.max.y + 4.0), name, p.text);
    let (label, c) = condition_pill(it, verdict, p.weak);
    let pill_w = pill_at(ui, egui::pos2(rect.max.x, pic.max.y + 27.0), label, c);
    let sub = one_line(ui, &format!("{} · {}", human(it.size), date(it.modified)), 11.0, p.weak, side - pill_w - 6.0);
    ui.painter().galley(egui::pos2(rect.min.x, pic.max.y + 20.0), sub, p.weak);
    let open = resp.clicked();
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tf!("Preview {}", it.name)));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tf!("{}\n{}\nClick to preview",
        it.path(),
        format!("{}{}", it.condition.label(), verdict.map(|v| format!("\n{}", v.message())).unwrap_or_default())
    ));
    (toggled, open)
}

/// "Does this file still look like itself?" for the listed files, filled
/// in the background, best-rated files first.
struct Check {
    verdicts: Arc<Mutex<Vec<Option<Verdict>>>>,
    /// Running totals: (look intact, erased or overwritten).
    good: Arc<AtomicUsize>,
    gone: Arc<AtomicUsize>,
    task: Arc<Task<()>>,
    /// How many files are being checked.
    planned: usize,
}

/// At most this many files are checked (the best-rated deleted ones).
const CHECK_MAX: usize = 20_000;

impl Check {
    fn start(src: recover::Source, l: Arc<Listing>) -> Check {
        let mut order: Vec<usize> = (0..l.items.len()).filter(|&i| l.items[i].deleted && l.items[i].condition.recoverable() && l.items[i].size > 0).collect();
        order.sort_by_key(|&i| (l.items[i].condition.rank(), std::cmp::Reverse(l.items[i].size)));
        order.truncate(CHECK_MAX);
        let verdicts = Arc::new(Mutex::new(vec![None; l.items.len()]));
        let (v2, planned) = (verdicts.clone(), order.len());
        let (good, gone) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (g2, x2) = (good.clone(), gone.clone());
        let task = Task::spawn(move |t| {
            t.total.store(order.len() as u64, Relaxed);
            recover::with_volume(&src, |vol| {
                let mut n = 0;
                recover::check_items(vol, &l, &order, |i, v| {
                    v2.lock().unwrap()[i] = Some(v);
                    match v.good() {
                        Some(true) => g2.fetch_add(1, Relaxed),
                        Some(false) => x2.fetch_add(1, Relaxed),
                        None => 0,
                    };
                    n += 1;
                    t.done.store(n, Relaxed);
                    !t.cancelled()
                });
                Ok(())
            })
            .map_err(|e| e.to_string())
        });
        Check { verdicts, good, gone, task, planned }
    }

    fn get(&self, i: usize) -> Option<Verdict> {
        self.verdicts.lock().unwrap().get(i).copied().flatten()
    }

    /// (checked, look intact, erased or overwritten)
    fn tally(&self) -> (usize, usize, usize) {
        (self.task.done.load(Relaxed) as usize, self.good.load(Relaxed), self.gone.load(Relaxed))
    }
}

#[cfg(test)]
mod tests {
    //! Clicks through Recover files with egui_kittest: no window, the real
    //! widgets, background tasks reading a small image file.
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    /// An image file with three JPEGs of different sizes, and its listing
    /// (from Search by content, so no filesystem tools are needed).
    fn photos() -> (tempfile_dir::Dir, recover::Source, Arc<Listing>) {
        let dir = tempfile_dir::Dir::new("gui-recover");
        let mut img = vec![0u8; 4 << 20];
        for (k, (w, h)) in [(64u32, 48u32), (320, 240), (160, 120)].into_iter().enumerate() {
            let pic = image::RgbImage::from_fn(w, h, |x, y| image::Rgb([(x * 3) as u8, (y * 5) as u8, (k * 80) as u8]));
            let mut jpg = Vec::new();
            image::DynamicImage::ImageRgb8(pic).write_to(&mut std::io::Cursor::new(&mut jpg), image::ImageFormat::Jpeg).unwrap();
            let at = (k + 1) << 20;
            img[at..at + jpg.len()].copy_from_slice(&jpg);
        }
        let path = dir.path.join("card.img");
        std::fs::write(&path, &img).unwrap();
        let l = recover::carve::search(img.as_slice(), img.len() as u64, |_, _| true).unwrap();
        assert_eq!(l.items.len(), 3);
        let src = recover::Source {
            path: path.display().to_string(),
            offset: 0,
            len: img.len() as u64,
            label: "card.img".into(),
            disk: None,
            ssd: false,
            mount: None,
            raw: true,
        };
        (dir, src, Arc::new(l))
    }

    fn harness(src: recover::Source, l: Arc<Listing>) -> Harness<'static, RecoveryUi> {
        let mut r = RecoveryUi { page: Page::Files, ..Default::default() };
        r.rec_sources = Some(vec![src.clone()]);
        r.listing = Some((src, l));
        let health = HashMap::new();
        let mut fonts_in = false;
        let mut h = Harness::builder().with_size(vec2(1100.0, 1400.0)).build_ui_state(
            move |ui, r: &mut RecoveryUi| {
                // The app's fonts (icons included), as at startup.
                if !fonts_in {
                    theme::install(ui.ctx());
                    theme::apply(ui.ctx(), theme::ThemeName::Midnight);
                    fonts_in = true;
                }
                r.show(ui, &[], &mut 0, &health, None, &[]);
            },
            r,
        );
        h.run_steps(2);
        h
    }

    /// Steps the UI until `done` holds (background reads), at most 10 s.
    fn wait(h: &mut Harness<'_, RecoveryUi>, done: impl Fn(&RecoveryUi) -> bool) {
        let t = std::time::Instant::now();
        while !done(h.state()) {
            assert!(t.elapsed().as_secs() < 10, "timed out");
            std::thread::sleep(std::time::Duration::from_millis(20));
            h.step();
        }
        h.run_steps(2);
    }

    #[test]
    fn headings_sort_the_list() {
        let (_dir, src, l) = photos();
        let mut h = harness(src, l.clone());
        let sizes = |h: &Harness<'_, RecoveryUi>| h.state().rec_view.iter().map(|&i| l.items[i].size).collect::<Vec<_>>();
        h.get_by_label("Size").click();
        h.run_steps(2);
        let s = sizes(&h);
        assert!(s.windows(2).all(|w| w[0] >= w[1]), "largest first: {s:?}");
        h.get_by_label_contains("Size ").click(); // the active heading carries an arrow
        h.run_steps(2);
        let s = sizes(&h);
        assert!(s.windows(2).all(|w| w[0] <= w[1]), "then smallest first: {s:?}");
        h.get_by_label("Name").click();
        h.run_steps(2);
        let names: Vec<&str> = h.state().rec_view.iter().map(|&i| l.items[i].name.as_str()).collect();
        assert_eq!(names, ["found-000001.jpg", "found-000002.jpg", "found-000003.jpg"]);
    }

    #[test]
    fn the_drive_folds_away_and_comes_back() {
        let (_dir, src, l) = photos();
        let mut h = harness(src, l);
        // Results are shown: step 1 is one line with Change.
        assert_eq!(h.query_all_by_label("Quick: read the file list").count(), 0);
        h.get_by_label("Change").click();
        h.run_steps(2);
        assert!(h.query_all_by_label("Quick: read the file list").count() > 0);
        assert!(h.query_all_by_label("Deep: search by content").count() > 0);
        h.get_by_label("Keep current results").click();
        h.run_steps(2);
        assert_eq!(h.query_all_by_label("Quick: read the file list").count(), 0);
        assert_eq!(h.state().rec_view.len(), 3, "the results stayed");
    }

    #[test]
    fn grid_ticks_and_recovers_from_the_preview() {
        let (dir, src, l) = photos();
        let mut h = harness(src, l);
        h.get_by_label_contains("Grid").click();
        h.run_steps(2);
        assert!(h.state().rec_grid);
        // Thumbnails arrive from the background reader.
        wait(&mut h, |r| (0..3).all(|i| matches!(r.thumbs.get(i), Some(crate::thumbs::Thumb::Image(_)))));
        h.get_by_label("Recover found-000002.jpg").click();
        h.run_steps(2);
        assert_eq!(h.state().rec_checked.iter().copied().collect::<Vec<_>>(), [1]);
        assert!(h.query_by_label_contains("1 selected").is_some());
        h.get_by_label("Recover found-000002.jpg").click();
        h.run_steps(2);
        assert!(h.state().rec_checked.is_empty(), "a second click unticks");

        // Preview one photo and recover just that one.
        h.get_by_label("Preview found-000003.jpg").click();
        h.run_steps(2);
        assert_eq!(h.state().preview.selected(), Some(2));
        let out = dir.path.join("out");
        h.state_mut().rec_dest = out.display().to_string();
        wait(&mut h, |r| !r.preview.busy());
        h.get_by_label_contains("Recover this file").click();
        h.run_steps(1);
        wait(&mut h, |r| r.rec_job.is_none() && r.rec_result.is_some());
        assert!(matches!(h.state().rec_result, Some(Ok(_))), "{:?}", h.state().rec_result.as_ref().map(|r| r.as_ref().err()));
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 1, "just that file");
        h.run_steps(2);
        assert!(h.query_by_label_contains("Open folder").is_some(), "the finish card shows");
        assert!(h.query_by_label("Recover more").is_some());
        assert_eq!(h.state_mut().take_used_dest(), Some(out.display().to_string()), "remembered for next time");
    }

    /// A temporary folder removed on drop (no extra dependency).
    mod tempfile_dir {
        pub struct Dir {
            pub path: std::path::PathBuf,
        }
        impl Dir {
            pub fn new(name: &str) -> Dir {
                let path = std::env::temp_dir().join(format!("disksight-{name}-{}-{:?}", std::process::id(), std::thread::current().id()));
                let _ = std::fs::remove_dir_all(&path);
                std::fs::create_dir_all(&path).unwrap();
                Dir { path }
            }
        }
        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.path);
            }
        }
    }
}
