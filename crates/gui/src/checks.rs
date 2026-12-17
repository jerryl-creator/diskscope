//! Speed test and free-space fill & verify pages of the Tests tab. Both
//! only write their own test files on a mounted drive, and delete them.

use disksight_core::{t, tf};
use crate::icons;
use crate::theme::{self, GREEN, RED, YELLOW, card, pal};
use disksight_core::bench::{self, Bench};
use disksight_core::drives::Disk;
use disksight_core::report::Extra;
use disksight_core::smart::{Health, Status};
use disksight_core::units::{self, human};
use disksight_core::verify::{self, Cell, Verify};
use eframe::egui::{self, Color32, RichText, Sense, pos2, vec2};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;

const SIZES: [(&str, u64); 4] = [("256 MiB", 256 << 20), ("1 GiB", 1 << 30), ("4 GiB", 4 << 30), ("16 GiB", 16 << 30)];

/// A mounted volume to test on.
#[derive(Clone)]
struct Vol {
    label: String,
    path: PathBuf,
    disk: String,
}

/// Mounted volumes, removable drives first, then other drives, then the
/// system drive; boot / EFI partitions are left out.
fn volumes(disks: &[Disk]) -> Vec<Vol> {
    let mut v = Vec::new();
    for d in disks {
        for p in &d.partitions {
            let Some(m) = p.mount.clone().filter(|m| m != "[swap]" && !m.starts_with("/boot") && m != "/efi") else { continue };
            let free = p.fs_free.map_or(String::new(), |f| tf!(" · {} free", human(f)));
            let tag = if d.removable { "removable, " } else { "" };
            let key = (!d.removable, d.is_system, std::cmp::Reverse(p.fs_free.unwrap_or(0)));
            v.push((key, Vol { label: format!("{m}  ({tag}{}, {}{free})", d.model, p.fs.clone().unwrap_or_default()), path: verify::test_dir_for(std::path::Path::new(&m)), disk: d.name.clone() }));
        }
    }
    v.sort_by_key(|x| x.0);
    v.into_iter().map(|x| x.1).collect()
}

pub struct ChecksUi {
    b_vol: usize,
    b_custom: String,
    b_size: usize,
    b_plan: Option<bench::Plan>,
    bench: Option<Arc<Bench>>,

    v_vol: usize,
    v_custom: String,
    v_amount: String,
    v_keep: bool,
    v_plan: Option<verify::Plan>,
    verify: Option<Arc<Verify>>,
}

impl Default for ChecksUi {
    fn default() -> Self {
        ChecksUi {
            b_vol: 0,
            b_custom: String::new(),
            b_size: 1,
            b_plan: None,
            bench: None,
            v_vol: 0,
            v_custom: String::new(),
            v_amount: String::new(),
            v_keep: false,
            v_plan: None,
            verify: None,
        }
    }
}

fn vol_picker(ui: &mut egui::Ui, id: &str, vols: &[Vol], sel: &mut usize, custom: &mut String) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(t!("Drive"));
        let label = if !custom.trim().is_empty() { t!("custom folder").to_string() } else { vols.get(*sel).map_or(t!("no mounted drive").into(), |v| v.label.clone()) };
        egui::ComboBox::from_id_salt(id).width(440.0).selected_text(label).show_ui(ui, |ui| {
            for (i, v) in vols.iter().enumerate() {
                if ui.selectable_value(sel, i, &v.label).changed() {
                    custom.clear();
                    changed = true;
                }
            }
        });
    });
    ui.horizontal(|ui| {
        ui.label(t!("or folder"));
        changed |= ui.add(egui::TextEdit::singleline(custom).hint_text(t!("any folder on the drive to test")).desired_width(380.0)).changed();
    });
    changed
}

fn chosen_dir(vols: &[Vol], sel: usize, custom: &str) -> Option<PathBuf> {
    if !custom.trim().is_empty() { Some(PathBuf::from(custom.trim())) } else { vols.get(sel).map(|v| v.path.clone()) }
}

fn plan_lines(ui: &mut egui::Ui, text: &str) {
    theme::plan(ui, text);
}

fn start_button(ui: &mut egui::Ui, enabled: bool, text: &str) -> bool {
    let p = pal(ui);
    let b = egui::Button::new(RichText::new(format!("{}  {text}", icons::PLAY)).color(if enabled { Color32::WHITE } else { p.weak })).fill(if enabled { p.accent } else { p.track });
    ui.add_enabled(enabled, b).clicked()
}

impl ChecksUi {
    pub fn busy(&self) -> bool {
        self.bench.as_ref().is_some_and(|b| !b.is_finished()) || self.verify.as_ref().is_some_and(|v| !v.is_finished())
    }

    /// Running tests, for the job tray: (is the speed test, fraction).
    pub fn progress(&self) -> Vec<(bool, f64)> {
        let mut v = Vec::new();
        if let Some(b) = self.bench.as_ref().filter(|b| !b.is_finished()) {
            v.push((true, b.fraction() as f64));
        }
        if let Some(x) = self.verify.as_ref().filter(|x| !x.is_finished()) {
            v.push((false, x.fraction() as f64));
        }
        v
    }

    pub fn stop_all(&self) {
        if let Some(b) = &self.bench {
            b.stop();
        }
        if let Some(v) = &self.verify {
            v.stop();
        }
    }

    /// Finished results for the diagnostics report.
    pub fn extras(&self) -> Vec<Extra> {
        let mut out = Vec::new();
        if let Some(b) = self.bench.as_ref().filter(|b| b.is_finished() && !b.rows.lock().unwrap().is_empty()) {
            out.push(Extra { title: t!("Speed test").into(), lines: b.summary() });
        }
        if let Some(v) = self.verify.as_ref().filter(|v| v.is_finished()) {
            out.push(Extra { title: t!("Fill & verify").into(), lines: vec![v.plan.dir.display().to_string(), v.verdict().text] });
        }
        out
    }

    // ------------------------------------------------------------ speed

    pub fn speed(&mut self, ui: &mut egui::Ui, disks: &[Disk]) {
        let p = pal(ui);
        let vols = volumes(disks);
        let running = self.bench.as_ref().is_some_and(|b| !b.is_finished());
        card(ui, |ui| {
            theme::intro(ui, "speed", t!("Measures how fast the drive reads and writes, with a temporary test file. It runs sequential and random reads and writes, bypassing the system cache. Only the test file is written; it is deleted at the end."));
            ui.add_enabled_ui(!running, |ui| {
                if vol_picker(ui, "bvol", &vols, &mut self.b_vol, &mut self.b_custom) {
                    self.b_plan = None;
                }
                ui.horizontal(|ui| {
                    ui.label(t!("Test file size"));
                    for (i, (l, _)) in SIZES.iter().enumerate() {
                        if ui.selectable_value(&mut self.b_size, i, *l).changed() {
                            self.b_plan = None;
                        }
                    }
                    ui.label(RichText::new(t!("larger shows when an SSD's fast cache runs out")).small().color(p.weak));
                });
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if running {
                    if ui.add(theme::icon_button(icons::STOP, t!("Stop"))).clicked() {
                        self.bench.as_ref().unwrap().stop();
                    }
                } else {
                    let dir = chosen_dir(&vols, self.b_vol, &self.b_custom);
                    let plan = dir.map(|d| bench::plan(&d, SIZES[self.b_size].1));
                    let ok = plan.as_ref().is_some_and(bench::Plan::ok);
                    if start_button(ui, ok, t!("Start speed test")) {
                        self.bench = Some(bench::start(plan.clone().unwrap()));
                    }
                    self.b_plan = plan;
                }
            });
            if !running && let Some(pl) = &self.b_plan {
                ui.add_space(6.0);
                plan_lines(ui, &pl.describe());
            }
        });
        ui.add_space(12.0);
        let Some(b) = self.bench.clone() else { return };
        card(ui, |ui| {
            if let Some(e) = b.error.lock().unwrap().clone() {
                theme::note(ui, RED, icons::X_CIRCLE, t!("The test failed"), &e);
                ui.add_space(6.0);
            }
            ui.horizontal(|ui| {
                if !b.is_finished() {
                    ui.spinner();
                }
                ui.label(RichText::new(b.phase()).strong().color(p.text));
                if b.is_finished() && !b.uncached.load(Relaxed) {
                    ui.colored_label(YELLOW, t!("· this filesystem does not allow bypassing the cache: read results may be too high"));
                }
            });
            if !b.is_finished() {
                ui.add(egui::ProgressBar::new(b.fraction()).fill(p.accent).corner_radius(6));
            }
            ui.add_space(8.0);
            let rows = b.rows.lock().unwrap().clone();
            let max = rows.iter().map(|r| r.speed).fold(1.0, f64::max);
            let w = ui.available_width();
            for r in &rows {
                ui.horizontal(|ui| {
                    ui.add_sized([200.0, 22.0], egui::Label::new(RichText::new(r.name).color(p.text)));
                    let bar_w = (w - 460.0).max(120.0);
                    let (rect, _) = ui.allocate_exact_size(vec2(bar_w, 16.0), Sense::hover());
                    ui.painter().rect_filled(rect, 4.0, p.track);
                    let f = egui::Rect::from_min_size(rect.min, vec2((bar_w * (r.speed / max) as f32).max(3.0), 16.0));
                    ui.painter().rect_filled(f, 4.0, if r.name.contains("write") { YELLOW } else { p.accent });
                    ui.label(RichText::new(format!("{}/s", human(r.speed as u64))).strong().color(p.text));
                    if let (Some(i), Some(l)) = (r.iops, r.latency_us) {
                        ui.label(RichText::new(tf!("{i:.0} IOPS · {l:.0} µs")).color(p.weak));
                    }
                });
            }
            // Sequential write over time.
            let curve = b.curve.lock().unwrap().clone();
            if curve.len() >= 3 {
                ui.add_space(10.0);
                ui.label(RichText::new(t!("Sequential write speed over the test file")).strong().color(p.text));
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 110.0), Sense::hover());
                let painter = ui.painter();
                painter.rect_filled(rect, 8.0, p.track.gamma_multiply(0.5));
                let top = curve.iter().copied().fold(1.0, f64::max) * 1.1;
                let pts: Vec<egui::Pos2> = curve
                    .iter()
                    .enumerate()
                    .map(|(i, &s)| pos2(rect.left() + rect.width() * i as f32 / (curve.len() - 1) as f32, rect.bottom() - rect.height() * (s / top) as f32))
                    .collect();
                painter.add(egui::Shape::line(pts, egui::Stroke::new(2.0, YELLOW)));
                painter.text(rect.left_top() + vec2(8.0, 6.0), egui::Align2::LEFT_TOP, format!("{}/s", human(top as u64)), egui::FontId::proportional(11.0), p.weak);
                let low = curve.iter().copied().fold(f64::MAX, f64::min);
                let first = curve[..curve.len().min(3)].iter().sum::<f64>() / curve.len().min(3) as f64;
                if low < first * 0.5 {
                    ui.label(RichText::new(tf!("Speed dropped from about {}/s to {}/s: the drive's fast write cache filled up. That is normal for many SSDs and USB sticks.", human(first as u64), human(low as u64))).small().color(p.weak));
                }
            }
        });
    }

    // ------------------------------------------------------------ verify

    pub fn verify(&mut self, ui: &mut egui::Ui, disks: &[Disk], health: &HashMap<String, Result<Health, String>>) {
        let p = pal(ui);
        let vols = volumes(disks);
        let running = self.verify.as_ref().is_some_and(|v| !v.is_finished());
        card(ui, |ui| {
            ui.label(
                RichText::new(t!("Fills free space with test files, reads everything back and checks every byte. Catches fake-capacity USB sticks and SD cards, bad areas and data that changes after writing. Existing files are not touched; the test files are deleted at the end."))
                    .color(p.weak),
            );
            ui.add_space(8.0);
            ui.add_enabled_ui(!running, |ui| {
                if vol_picker(ui, "vvol", &vols, &mut self.v_vol, &mut self.v_custom) {
                    self.v_plan = None;
                }
                ui.horizontal(|ui| {
                    ui.label(t!("Amount"));
                    ui.add(egui::TextEdit::singleline(&mut self.v_amount).hint_text(t!("all free space")).desired_width(120.0));
                    ui.label(RichText::new(t!("e.g. 8G; empty = all free space (a small safety margin is kept)")).small().color(p.weak));
                });
                ui.checkbox(&mut self.v_keep, t!("Keep the test files afterwards (to check them again later)"));
            });
            ui.add_space(6.0);
            let amount = if self.v_amount.trim().is_empty() { Ok(None) } else { units::parse(&self.v_amount).map(Some).ok_or(()) };
            ui.horizontal(|ui| {
                if running {
                    if ui.add(theme::icon_button(icons::STOP, t!("Stop"))).clicked() {
                        self.verify.as_ref().unwrap().stop();
                    }
                } else {
                    let dir = chosen_dir(&vols, self.v_vol, &self.v_custom);
                    let disk = if self.v_custom.trim().is_empty() { vols.get(self.v_vol).map(|v| v.disk.clone()) } else { None };
                    let status: Option<Status> = disk.and_then(|d| health.get(&d)).and_then(|h| h.as_ref().ok()).map(|h| h.status);
                    let plan = match (&dir, &amount) {
                        (Some(d), Ok(a)) => Some(verify::plan(d, *a, disks, status)),
                        _ => None,
                    };
                    let ok = plan.as_ref().is_some_and(verify::Plan::ok);
                    if start_button(ui, ok, t!("Start fill & verify")) {
                        self.verify = Some(verify::start(plan.clone().unwrap(), self.v_keep));
                    }
                    self.v_plan = plan;
                }
            });
            if amount.is_err() {
                ui.colored_label(RED, t!("Amount not understood (try 8G or 500M)."));
            }
            if !running && let Some(pl) = &self.v_plan {
                ui.add_space(6.0);
                plan_lines(ui, &pl.describe());
            }
        });
        ui.add_space(12.0);
        let Some(v) = self.verify.clone() else { return };
        card(ui, |ui| {
            let done = v.is_finished();
            ui.horizontal(|ui| {
                if !done {
                    ui.spinner();
                }
                ui.label(RichText::new(v.phase()).strong().color(p.text));
                let ws = v.write_speed.lock().unwrap().map_or(String::new(), |s| tf!(" · write {}/s", human(s as u64)));
                let rs = v.read_speed.lock().unwrap().map_or(String::new(), |s| tf!(" · read {}/s", human(s as u64)));
                let speeds = format!("{ws}{rs}");
                ui.label(RichText::new(tf!("{} written · {} checked{speeds} · {}", human(v.written.load(Relaxed)), human(v.checked.load(Relaxed)), crate::fmt_dur(v.elapsed_secs()))).color(p.weak));
            });
            if !done {
                ui.add(egui::ProgressBar::new(v.fraction()).show_percentage().fill(p.accent).corner_radius(6));
            }
            if let Some(e) = v.error.lock().unwrap().clone() {
                ui.colored_label(YELLOW, e);
            }
            ui.add_space(8.0);
            // Map: one square per slice of the test data.
            let (cell, gap) = (10.0, 2.0);
            let width = ui.available_width();
            let cols = ((width + gap) / (cell + gap)).floor().max(1.0) as usize;
            let n = v.map.len();
            let rows = n.div_ceil(cols).clamp(1, 14);
            let per = n.div_ceil(cols * rows).max(1);
            let used = n.div_ceil(per);
            let (rect, _) = ui.allocate_exact_size(vec2(width, used.div_ceil(cols) as f32 * (cell + gap)), Sense::hover());
            for k in 0..used {
                let min = rect.min + vec2((k % cols) as f32 * (cell + gap), (k / cols) as f32 * (cell + gap));
                ui.painter().rect_filled(egui::Rect::from_min_size(min, vec2(cell, cell)), 2.0, color(v.worst(k * per, (k + 1) * per), p.track));
            }
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(tf!("1 square ≈ {}", human(per as u64 * (1 << 20)))).weak());
                for c in [Cell::Written, Cell::Ok, Cell::Corrupt, Cell::Unreadable] {
                    let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                    ui.painter().rect_filled(r, 2.0, color(c, p.track));
                    ui.label(c.label());
                }
            });
            if done {
                let verdict = v.verdict();
                ui.add_space(8.0);
                let c = if verdict.text.starts_with("PASSED") {
                    GREEN
                } else if verdict.text.starts_with("Stopped") {
                    YELLOW
                } else {
                    RED
                };
                ui.add(egui::Label::new(RichText::new(verdict.text).strong().color(c)).wrap());
                if v.keep_files {
                    ui.label(RichText::new(tf!("Test files kept in {}", v.plan.folder.display())).small().color(p.weak));
                }
            }
        });
    }
}

fn color(c: Cell, track: Color32) -> Color32 {
    match c {
        Cell::Pending => track,
        Cell::Written => Color32::from_rgb(0x60, 0x8f, 0xd8),
        Cell::Ok => GREEN,
        Cell::Corrupt => RED,
        Cell::Unreadable | Cell::WriteFailed => Color32::from_rgb(0xb0, 0x20, 0x20),
    }
}
