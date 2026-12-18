//! Recovery → Clone: copy a drive (or an Image disk file) onto another
//! drive. Three questions, then the copy: which drive, onto which drive,
//! check the plan and type the new drive's model to confirm.

use disksight_core::{t, tf};
use crate::guide::{dots, option, question};
use crate::icons;
use crate::theme::{self, GREEN, RED, YELLOW, pal};
use disksight_core::cloning::{self, Health as CHealth, Job, Outcome, Plan, Side};
use disksight_core::drives::{Bus, Disk};
use disksight_core::smart::{Health, Status};
use disksight_core::units::{human, time_left};
use eframe::egui::{self, RichText};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{Receiver, channel};
use std::time::Instant;

#[derive(Clone, Debug, PartialEq)]
enum Src {
    Disk(String),
    Image(PathBuf),
}

type Key = (Src, String, bool);

#[derive(Default)]
pub struct CloneUi {
    source: Option<Src>,
    dest: Option<String>,
    image_text: String,
    image_error: Option<String>,
    grow: Option<bool>,
    /// The plan being made, and the last one made, with what they are
    /// for: (source, destination disk, grow).
    planning: Option<(Key, Receiver<Plan>)>,
    plan: Option<(Key, Plan)>,
    confirm: String,
    job: Option<Arc<Job>>,
    /// When checking started, for its time left.
    verify_since: Option<(Instant, u64)>,
}

fn status(h: &HashMap<String, Result<Health, String>>, name: &str) -> Option<Status> {
    h.get(name).and_then(|r| r.as_ref().ok()).map(|h| h.status)
}

fn disk_desc(d: &Disk) -> String {
    let mut s = format!("{} · {} · {}", d.kind(), human(d.size), d.bus.label());
    let n = d.partitions.len();
    if n > 0 {
        s.push_str(&tf!(" · {n} partition{}", if n == 1 { "" } else { "s" }));
    }
    let used: u64 = d.partitions.iter().filter_map(|p| Some(p.fs_total?.saturating_sub(p.fs_free?))).sum();
    if used > 0 {
        s.push_str(&tf!(" · {} used", human(used)));
    }
    s
}

fn icon_for(d: &Disk) -> &'static str {
    if d.bus == Bus::Usb || d.removable { icons::USB } else { icons::HARD_DRIVE }
}

fn title_for(d: &Disk) -> String {
    let m = d.model.trim();
    if m.is_empty() { d.name.clone() } else { format!("{m} ({})", d.name) }
}

impl CloneUi {
    pub fn busy(&self) -> bool {
        self.job.as_ref().is_some_and(|j| !j.is_finished()) || self.planning.is_some()
    }

    /// What the running clone is doing, for the job tray.
    pub fn progress(&self) -> Option<(String, Option<f64>)> {
        let j = self.job.as_ref().filter(|j| !j.is_finished())?;
        let frac = if j.phase_index() >= 6 { j.verify_fraction() } else { j.copy_fraction() };
        Some((tf!("Cloning: {}", disksight_core::i18n::tr(j.phase())), Some(frac)))
    }

    pub fn stop(&self) {
        if let Some(j) = &self.job {
            j.stop();
        }
    }

    fn reset(&mut self) {
        *self = CloneUi { image_text: std::mem::take(&mut self.image_text), ..Default::default() };
    }

    pub fn show(&mut self, ui: &mut egui::Ui, disks: &[Disk], health: &HashMap<String, Result<Health, String>>) {
        if let Some(j) = self.job.clone() {
            self.running(ui, &j);
            return;
        }
        let p = pal(ui);
        // Back / step line, as on the guided start.
        let step = if self.source.is_none() { 0 } else if self.dest.is_none() { 1 } else { 2 };
        ui.horizontal(|ui| {
            if step > 0 && ui.add(theme::icon_button(icons::ARROW_LEFT, t!("Back"))).clicked() {
                if step == 2 {
                    self.dest = None;
                    self.plan = None;
                    self.planning = None;
                    self.confirm.clear();
                } else {
                    self.source = None;
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(tf!("Step {} of 3", step + 1)).color(p.weak));
            });
        });
        let w = ui.available_width().min(680.0);
        ui.vertical_centered(|ui| {
            ui.allocate_ui_with_layout(egui::vec2(w, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.set_width(w);
                ui.add_space(8.0);
                match step {
                    0 => self.pick_source(ui, disks, health),
                    1 => self.pick_dest(ui, disks, health),
                    _ => self.review(ui, disks, health),
                }
                ui.add_space(16.0);
                dots(ui, step, 3);
            });
        });
    }

    fn pick_source(&mut self, ui: &mut egui::Ui, disks: &[Disk], health: &HashMap<String, Result<Health, String>>) {
        let p = pal(ui);
        question(ui, t!("Which drive should be copied?"), t!("It is only read. Unreadable spots are retried, then skipped and reported."));
        for d in disks {
            let mut desc = disk_desc(d);
            let warn = match status(health, &d.name) {
                Some(Status::Failing) => Some(t!("Reports that it is failing: copy it soon.")),
                Some(Status::Warning) => Some(t!("Reports a health warning.")),
                _ => None,
            };
            if d.is_system {
                desc = t!("Running the operating system now, so it keeps changing. To copy it, start the computer from a live USB (copying the running system is planned).").into();
                ui.add_enabled_ui(false, |ui| option(ui, icons::LOCK_SIMPLE, p.weak, &title_for(d), &desc, None));
            } else if option(ui, icon_for(d), p.accent, &title_for(d), &desc, warn).clicked() {
                self.source = Some(Src::Disk(d.name.clone()));
            }
            ui.add_space(8.0);
        }
        // Restore an image made with Image disk.
        egui::Frame::new().fill(p.card).corner_radius(16).stroke(egui::Stroke::new(1.0, p.border.gamma_multiply(0.6))).inner_margin(egui::Margin::symmetric(16, 12)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(tf!("{}  Or an image file", icons::FILE)).strong().color(p.text));
            ui.label(RichText::new(t!("Puts a copy made with Image disk back onto a drive.")).small().color(p.weak));
            ui.horizontal(|ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut self.image_text).hint_text(t!("path to a .img file")).desired_width(ui.available_width() - 70.0));
                let go = ui.button(t!("Use")).clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                if go {
                    let path = PathBuf::from(self.image_text.trim());
                    match Side::image(&path) {
                        Ok(_) => {
                            self.image_error = None;
                            self.source = Some(Src::Image(path));
                        }
                        Err(e) => self.image_error = Some(format!("{}: {e}", path.display())),
                    }
                }
            });
            if let Some(e) = &self.image_error {
                ui.label(RichText::new(e).small().color(theme::ink(&p, RED)));
            }
        });
    }

    fn source_side(&self, disks: &[Disk]) -> Option<Side> {
        match self.source.as_ref()? {
            Src::Disk(n) => disks.iter().find(|d| &d.name == n).map(Side::disk),
            Src::Image(p) => Side::image(p).ok(),
        }
    }

    fn pick_dest(&mut self, ui: &mut egui::Ui, disks: &[Disk], health: &HashMap<String, Result<Health, String>>) {
        let p = pal(ui);
        let Some(src) = self.source_side(disks) else {
            self.source = None;
            return;
        };
        question(ui, t!("Copy it onto which drive?"), t!("Everything on that drive is replaced."));
        ui.vertical_centered(|ui| {
            ui.label(RichText::new(tf!("{}  Copying {}", icons::COPY, src.label)).color(p.weak));
        });
        ui.add_space(10.0);
        let mut any = false;
        for d in disks {
            if src.disk.as_ref().is_some_and(|s| s.name == d.name) {
                continue;
            }
            any = true;
            let title = title_for(d);
            if d.is_system {
                ui.add_enabled_ui(false, |ui| option(ui, icons::LOCK_SIMPLE, p.weak, &title, t!("Holds the running operating system: never a target."), None));
            } else if d.logical_sector.max(512) as u64 != src.sector {
                let why = tf!("Uses {}-byte sectors, the source {}: partitions would land in the wrong place.", d.logical_sector, src.sector);
                ui.add_enabled_ui(false, |ui| option(ui, icon_for(d), p.weak, &title, &why, None));
            } else {
                let mut desc = disk_desc(d);
                if d.size < src.size {
                    desc.push_str(&tf!(" · smaller than the source ({}): fits only if its partitions end in time", human(src.size)));
                }
                let warn = match status(health, &d.name) {
                    Some(Status::Failing) => Some(t!("Reports that it is failing.")),
                    Some(Status::Warning) => Some(t!("Reports a health warning.")),
                    _ if !d.partitions.is_empty() => Some(t!("Has partitions: they will be erased.")),
                    _ => None,
                };
                if option(ui, icon_for(d), RED, &title, &desc, warn).clicked() {
                    self.dest = Some(d.name.clone());
                    self.grow.get_or_insert(true);
                }
            }
            ui.add_space(8.0);
        }
        if !any {
            theme::note(ui, YELLOW, icons::USB, t!("Connect the new drive"), t!("No other drive is connected. Plug in the drive to copy onto; it shows up here."));
        }
    }

    fn review(&mut self, ui: &mut egui::Ui, disks: &[Disk], health: &HashMap<String, Result<Health, String>>) {
        let p = pal(ui);
        let (Some(src), Some(dst)) = (self.source_side(disks), self.dest.as_ref().and_then(|n| disks.iter().find(|d| &d.name == n)).map(Side::disk)) else {
            self.dest = None;
            return;
        };
        let grow = self.grow.unwrap_or(true);
        let key = (self.source.clone().unwrap(), dst.disk.as_ref().unwrap().name.clone(), grow);

        // Make (or remake) the plan in the background: reading NTFS
        // bitmaps takes a moment.
        if let Some((k, rx)) = &self.planning
            && let Ok(pl) = rx.try_recv()
        {
            let k = k.clone();
            self.planning = None;
            if k == key {
                self.plan = Some((k, pl));
            }
        }
        let have = self.plan.as_ref().is_some_and(|(k, _)| *k == key);
        let pending = self.planning.as_ref().is_some_and(|(k, _)| *k == key);
        if !have && !pending {
            let (tx, rx) = channel();
            let h = CHealth { source: src.disk.as_ref().and_then(|d| status(health, &d.name)), dest: status(health, &key.1) };
            let (s, d) = (src.clone(), dst.clone());
            let ctx = ui.ctx().clone();
            std::thread::spawn(move || {
                let _ = tx.send(cloning::plan(&s, &d, grow, h));
                ctx.request_repaint();
            });
            self.planning = Some((key.clone(), rx));
        }

        question(ui, t!("Check the plan"), t!("Read it once. Nothing is written until you confirm below."));
        ui.horizontal(|ui| {
            ui.add_space(((ui.available_width() - 520.0) / 2.0).max(0.0));
            theme::pill(ui, &format!("{}  {}", icons::HARD_DRIVE, src.label), p.accent);
            ui.label(RichText::new(icons::ARROW_RIGHT).size(18.0).color(p.accent));
            theme::pill(ui, &format!("{}  {}", icons::HARD_DRIVE, dst.label), RED);
        });
        ui.add_space(10.0);
        let Some(plan) = self.plan.as_ref().filter(|(k, _)| *k == key).map(|(_, pl)| pl.clone()) else {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new(t!("Reading the partition table and how much space each partition uses…")).color(p.weak));
            });
            return;
        };
        theme::plan(ui, &plan.describe());
        ui.horizontal(|ui| {
            if ui.add(theme::icon_button(icons::ARROW_CLOCKWISE, t!("Check again"))).on_hover_text(t!("Read both drives again (after plugging, unmounting or closing something)")).clicked() {
                self.plan = None;
            }
            if !plan.ok() {
                crate::elevation::button(ui);
            }
        });
        ui.add_space(8.0);
        let mut g = grow;
        ui.checkbox(&mut g, t!("Grow the last partition to fill the new drive (when it is safe to)"));
        if g != grow {
            self.grow = Some(g);
        }
        if !plan.after.is_empty() {
            ui.add_space(8.0);
            theme::callout(ui, p.accent, icons::INFO, t!("Afterwards"), &plan.after.iter().map(|a| format!("• {a}")).collect::<Vec<_>>().join("\n"), |_| {});
        }
        if !plan.ok() {
            return;
        }
        ui.add_space(12.0);
        let model = plan.confirm_text();
        let typed_ok = self.confirm.trim().eq_ignore_ascii_case(model.trim());
        egui::Frame::new()
            .fill(p.card.lerp_to_gamma(RED, if p.dark { 0.14 } else { 0.08 }))
            .stroke(egui::Stroke::new(1.0, RED.gamma_multiply(0.4)))
            .corner_radius(14)
            .inner_margin(egui::Margin::same(14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(tf!("{}  Everything on {model} will be replaced", icons::WARNING)).strong().color(theme::ink(&p, RED)));
                ui.label(RichText::new(t!("Type its name to confirm:")).color(p.text));
                ui.label(RichText::new(&model).monospace().color(p.text));
                let id = ui.label(RichText::new(t!("Confirmation")).small().color(p.weak)).id;
                ui.add(egui::TextEdit::singleline(&mut self.confirm).hint_text(&model).desired_width(f32::INFINITY)).labelled_by(id);
                ui.add_space(6.0);
                let b = egui::Button::new(RichText::new(tf!("{}  Erase {model} and copy", icons::COPY)).strong().color(egui::Color32::WHITE)).fill(RED);
                if ui.add_enabled(typed_ok, b).on_disabled_hover_text(t!("Type the new drive's name above first")).clicked() {
                    self.job = Some(cloning::start(plan.clone()));
                    self.confirm.clear();
                }
            });
    }

    fn running(&mut self, ui: &mut egui::Ui, j: &Arc<Job>) {
        let p = pal(ui);
        let plan = &j.plan;
        let src = plan.source.label.clone();
        let dst = plan.dest.label.clone();
        let w = ui.available_width().min(680.0);
        ui.vertical_centered(|ui| {
            ui.allocate_ui_with_layout(egui::vec2(w, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.set_width(w);
                if let Some(out) = j.outcome() {
                    self.result(ui, j, out);
                    return;
                }
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
                question(ui, t!("Copying"), &format!("{src}  {}  {dst}", icons::ARROW_RIGHT));
                ui.label(RichText::new(j.phase()).strong().color(p.text));
                ui.add_space(4.0);
                let copied = j.copied.load(Relaxed);
                let secs = j.elapsed().as_secs();
                let copy_line = tf!("{} of {} · {}/s{}",
                    human(copied),
                    human(plan.copy_bytes),
                    human((copied as f64 / j.elapsed().as_secs_f64().max(0.1)) as u64),
                    time_left(copied, plan.copy_bytes, secs).map(|t| format!(" · {t}")).unwrap_or_default()
                );
                ui.label(RichText::new(t!("Copy")).color(p.weak));
                ui.add(egui::ProgressBar::new(j.copy_fraction() as f32).fill(p.accent).corner_radius(6));
                ui.label(RichText::new(copy_line).small().color(p.weak));
                ui.add_space(8.0);
                ui.label(RichText::new(t!("Check (read back from the new drive)")).color(p.weak));
                let vt = j.verify_total.load(Relaxed);
                let vd = j.verified.load(Relaxed);
                if j.phase_index() >= 6 && vt > 0 {
                    let (since, base) = *self.verify_since.get_or_insert((Instant::now(), vd));
                    ui.add(egui::ProgressBar::new(j.verify_fraction() as f32).fill(GREEN).corner_radius(6));
                    let left = time_left(vd - base, vt - base, since.elapsed().as_secs()).unwrap_or_default();
                    ui.label(RichText::new(tf!("{} of {} {left}", human(vd), human(vt))).small().color(p.weak));
                } else {
                    ui.add(egui::ProgressBar::new(0.0).corner_radius(6));
                    ui.label(RichText::new(t!("waiting for the copy")).small().color(p.weak));
                }
                ui.add_space(8.0);
                let errs = j.read_errors.load(Relaxed);
                if errs == 0 {
                    theme::note(ui, GREEN, icons::SHIELD_CHECK, t!("No unreadable spots so far"), "");
                } else {
                    theme::note(
                        ui,
                        YELLOW,
                        icons::WARNING,
                        &tf!("{errs} read error(s) so far"),
                        t!("The copy keeps going and comes back to them: first per sector, then once more. What stays unreadable is written as zeros and listed at the end."),
                    );
                }
                ui.add_space(8.0);
                theme::note(ui, p.accent, icons::INFO, t!("Keep both drives connected"), t!("Unplugging either one ends the copy. Stopping is safe: the new drive is then left empty (no partition table)."));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if j.stopping() {
                        ui.spinner();
                        ui.label(RichText::new(t!("Stopping…")).color(p.weak));
                    } else if ui.add(theme::icon_button(icons::STOP, t!("Stop"))).clicked() {
                        j.stop();
                    }
                });
            });
        });
    }

    fn result(&mut self, ui: &mut egui::Ui, j: &Arc<Job>, out: Outcome) {
        let p = pal(ui);
        let plan = &j.plan;
        let took = j.elapsed().as_secs();
        let took = if took >= 120 { tf!("{} min", took.div_ceil(60)) } else { format!("{took} s") };
        match out {
            Outcome::Done { bad, reload } => {
                if bad.is_empty() {
                    theme::callout(ui, GREEN, icons::SHIELD_CHECK, t!("The copy is complete and checked"), &tf!("{} copied onto {} in {took}, and read back without a difference.", human(plan.copy_bytes), plan.dest.label), |_| {});
                } else {
                    let total: u64 = bad.iter().map(|b| b.len).sum();
                    let mut list: Vec<String> = bad.iter().take(12).map(|b| tf!("• {} at {} ({})", human(b.len), human(b.start), b.place)).collect();
                    if bad.len() > 12 {
                        list.push(tf!("• and {} more", bad.len() - 12));
                    }
                    theme::callout(
                        ui,
                        YELLOW,
                        icons::WARNING,
                        &tf!("Copied, but {} could not be read", human(total)),
                        &tf!("Those spots are zeros on the new drive. Files that used them are damaged there; the rest is fine. Check the filesystem before using the new drive (Windows: chkdsk /f; Linux: fsck).\n{}",
                            list.join("\n")
                        ),
                        |_| {},
                    );
                }
                if let Some(Err(e)) = reload {
                    ui.add_space(8.0);
                    theme::note(ui, YELLOW, icons::ARROW_CLOCKWISE, t!("The new partitions show up after a restart"), &e);
                }
                if !plan.after.is_empty() {
                    ui.add_space(8.0);
                    theme::callout(ui, p.accent, icons::INFO, t!("What to do now"), &plan.after.iter().map(|a| format!("• {a}")).collect::<Vec<_>>().join("\n"), |_| {});
                }
            }
            Outcome::Stopped { state } => theme::callout(ui, YELLOW, icons::STOP, t!("Stopped"), &state, |_| {}),
            Outcome::Failed { error, state } => theme::callout(ui, RED, icons::X_CIRCLE, t!("The copy failed"), &format!("{error}\n{state}"), |_| {}),
        }
        ui.add_space(12.0);
        if ui.button(tf!("{}  Copy another drive", icons::COPY)).clicked() {
            self.reset();
        }
    }
}


#[cfg(test)]
mod tests {
    //! Clicks through Clone with egui_kittest, copying between image files.
    use super::*;
    use disksight_core::drives::Bus;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    fn disk(name: &str, model: &str, path: &std::path::Path, size: u64) -> Disk {
        Disk {
            name: name.into(),
            path: path.display().to_string(),
            model: model.into(),
            serial: None,
            bus: Bus::Usb,
            size,
            logical_sector: 512,
            physical_sector: 512,
            rotational: Some(false),
            removable: true,
            is_system: false,
            partitions: Vec::new(),
        }
    }

    fn files() -> (PathBuf, PathBuf, PathBuf) {
        let d = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/clonegui").join(format!("{}-{:?}", std::process::id(), std::thread::current().id()));
        std::fs::create_dir_all(&d).unwrap();
        let (a, b) = (d.join("old.img"), d.join("new.img"));
        // A filesystem-less 4 MiB "drive" with a pattern, onto a bigger one.
        std::fs::write(&a, (0..4u32 << 20).map(|i| (i % 253) as u8).collect::<Vec<u8>>()).unwrap();
        std::fs::write(&b, vec![0xABu8; 8 << 20]).unwrap();
        (d, a, b)
    }

    fn harness(disks: Vec<Disk>, ui_state: CloneUi) -> Harness<'static, CloneUi> {
        let health = HashMap::new();
        let mut fonts_in = false;
        let mut h = Harness::builder().with_size(egui::vec2(900.0, 1300.0)).build_ui_state(
            move |ui, c: &mut CloneUi| {
                if !fonts_in {
                    theme::install(ui.ctx());
                    theme::apply(ui.ctx(), theme::ThemeName::Midnight);
                    fonts_in = true;
                }
                egui::ScrollArea::vertical().show(ui, |ui| c.show(ui, &disks, &health));
            },
            ui_state,
        );
        h.run_steps(2);
        h
    }

    fn step_until(h: &mut Harness<'_, CloneUi>, done: impl Fn(&CloneUi) -> bool) {
        let t = Instant::now();
        while !done(h.state()) {
            assert!(t.elapsed().as_secs() < 20, "timed out");
            std::thread::sleep(std::time::Duration::from_millis(20));
            h.run_steps(1);
        }
        h.run_steps(2);
    }

    #[test]
    fn pick_both_drives_then_the_plan_shows() {
        let (d, a, b) = files();
        let disks = vec![disk("sdy", "Old Stick", &a, 4 << 20), disk("sdz", "New SSD", &b, 8 << 20)];
        let mut h = harness(disks, CloneUi::default());
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Old Stick (sdy)").click();
        h.run_steps(2);
        assert!(h.query_by_label("Old Stick (sdy)").is_none(), "the source is not offered as a target");
        h.get_by_role_and_label(egui::accesskit::Role::Button, "New SSD (sdz)").click();
        h.run_steps(2);
        step_until(&mut h, |c| c.plan.is_some());
        let plan = h.state().plan.clone().unwrap().1;
        if disksight_core::is_elevated() == Some(false) {
            assert!(!plan.ok() && plan.problems.iter().any(|p| p.contains("admin")), "{:?}", plan.problems);
            assert!(h.query_by_label_contains("Erase").is_none(), "no way to start without admin");
        }
        h.get_by_label_contains("Back").click();
        h.run_steps(2);
        assert!(h.state().dest.is_none());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn typing_the_name_unlocks_the_copy_and_it_finishes_checked() {
        let (d, a, b) = files();
        let disks = vec![disk("sdy", "Old Stick", &a, 4 << 20), disk("sdz", "New SSD", &b, 8 << 20)];
        // A plan between the image files (no admin needed), as if made.
        let plan = cloning::plan(&Side::image(&a).unwrap(), &Side::image(&b).unwrap(), true, CHealth::default());
        assert!(plan.ok(), "{:?}", plan.problems);
        let key = (Src::Disk("sdy".into()), "sdz".into(), true);
        let state = CloneUi { source: Some(key.0.clone()), dest: Some("sdz".into()), grow: Some(true), plan: Some((key, plan.clone())), ..Default::default() };
        let mut h = harness(disks, state);
        let erase = format!("Erase {} and copy", plan.confirm_text());
        let locked = |h: &Harness<'_, CloneUi>| h.get_by_label_contains(&erase).accesskit_node().is_disabled();
        assert!(locked(&h), "locked until the name is typed");
        h.state_mut().confirm = "wrong name".into();
        h.run_steps(2);
        assert!(locked(&h));
        h.state_mut().confirm = plan.confirm_text().to_uppercase(); // case doesn't matter
        h.run_steps(2);
        h.get_by_label_contains(&erase).click();
        h.run_steps(2);
        assert!(h.state().job.is_some());
        step_until(&mut h, |c| c.job.as_ref().is_some_and(|j| j.is_finished()));
        assert!(h.query_by_label_contains("The copy is complete and checked").is_some());
        let (old, new) = (std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap());
        assert_eq!(new[..old.len()], old[..], "whole-drive filesystem copied byte for byte");
        h.get_by_label_contains("Copy another drive").click();
        h.run_steps(2);
        assert!(h.state().job.is_none() && h.state().source.is_none());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
