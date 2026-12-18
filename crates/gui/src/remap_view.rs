//! Repair bad sectors: shown under a finished surface scan that found
//! unreadable sectors (or very slow blocks). Plan, warnings, a checkbox
//! and the drive's typed name before anything is written; then progress,
//! and what happened to each sector, with SMART counters before and after.

use crate::icons;
use crate::theme::{self, GREEN, RED, YELLOW, pal};
use disksight_core::remap::{self, Fate, Job, Plan};
use disksight_core::smart::Status;
use disksight_core::surface::{Cell, Scan};
use disksight_core::units::human;
use disksight_core::{drives, t, tf};
use eframe::egui::{self, RichText};
use std::sync::Arc;

#[derive(Default)]
pub struct RemapUi {
    open: bool,
    refresh_slow: bool,
    understood: bool,
    confirm: String,
    plan: Option<Plan>,
    job: Option<Arc<Job>>,
    /// Debug builds, for screenshots (DISKSIGHT_DEMO): 1 opens the panel,
    /// 2 also starts the repair without typing.
    pub demo: u8,
}

/// What the surface page should do after this frame.
pub enum Action {
    None,
    ScanAgain,
}

impl RemapUi {
    pub fn busy(&self) -> bool {
        self.job.as_ref().is_some_and(|j| !j.is_finished())
    }

    /// How far the running repair is, for the job tray.
    pub fn progress(&self) -> Option<f64> {
        self.job.as_ref().filter(|j| !j.is_finished()).map(|j| j.fraction())
    }

    /// Forget everything (a new scan or another drive).
    pub fn reset(&mut self) {
        if !self.busy() {
            *self = RemapUi { demo: self.demo, ..RemapUi::default() };
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, disk: Option<&drives::Disk>, scan: &Arc<Scan>, health: Option<Status>) -> Action {
        if let Some(j) = self.job.clone() {
            return self.running(ui, &j);
        }
        let Some(disk) = disk else { return Action::None };
        let bad = scan.bad.lock().unwrap().len();
        let slow = scan.count(Cell::VerySlow);
        if !scan.is_finished() || (bad == 0 && slow == 0) || scan.disk_name != disk.name {
            return Action::None;
        }
        let p = pal(ui);
        ui.add_space(10.0);
        if self.demo >= 1 {
            self.open = true;
        }
        if !self.open {
            let body = if bad > 0 {
                t!("A drive swaps an unreadable sector for a spare when the sector is written. DiskSight can write them for you: sectors that still read keep their data; the rest become zeros.")
            } else {
                t!("Very slow blocks can be read and written back unchanged, so the drive can move weak sectors before they fail.")
            };
            theme::callout(ui, p.accent, icons::SHIELD_CHECK, t!("Repair bad sectors"), body, |ui| {
                if ui.button(t!("Repair…")).clicked() {
                    self.open = true;
                    self.refresh_slow = bad == 0;
                    self.plan = None;
                }
            });
            return Action::None;
        }

        theme::card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(tf!("{}  Repair bad sectors", icons::SHIELD_CHECK)).size(16.0).strong().color(p.text));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(t!("Close")).clicked() {
                        self.open = false;
                        self.confirm.clear();
                        self.understood = false;
                    }
                });
            });
            ui.add_space(6.0);
            if slow > 0 {
                let mut r = self.refresh_slow;
                ui.checkbox(&mut r, tf!("Also refresh {slow} very slow block(s) (read and written back unchanged)"));
                if r != self.refresh_slow {
                    self.refresh_slow = r;
                    self.plan = None;
                }
            }
            if self.plan.is_none() {
                // The drive as it is now: it may have been unmounted since.
                let fresh = drives::list().ok().and_then(|l| l.into_iter().find(|d| d.path == disk.path)).unwrap_or_else(|| disk.clone());
                self.plan = Some(remap::plan(&fresh, scan, self.refresh_slow, health));
            }
            let plan = self.plan.clone().unwrap();
            theme::plan(ui, &plan.describe());
            ui.horizontal(|ui| {
                if ui.add(theme::icon_button(icons::ARROW_CLOCKWISE, t!("Check again"))).on_hover_text(t!("Read the drive again (after unmounting or closing something)")).clicked() {
                    self.plan = None;
                }
                if !plan.ok() {
                    crate::elevation::button(ui);
                }
            });
            if !plan.ok() {
                return;
            }
            if self.demo >= 2 {
                self.job = Some(remap::start(plan.clone()));
                return;
            }
            ui.add_space(10.0);
            let model = plan.confirm_text();
            let typed_ok = self.confirm.trim().eq_ignore_ascii_case(model.trim());
            egui::Frame::new()
                .fill(p.card.lerp_to_gamma(RED, if p.dark { 0.14 } else { 0.08 }))
                .stroke(egui::Stroke::new(1.0, RED.gamma_multiply(0.4)))
                .corner_radius(14)
                .inner_margin(egui::Margin::same(14))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(tf!("{}  This writes to {model}", icons::WARNING)).strong().color(theme::ink(&p, RED)));
                    if !plan.bad.is_empty() {
                        ui.checkbox(&mut self.understood, t!("I understand that data in sectors that can't be read is replaced with zeros, and that I have a copy of anything important"));
                    } else {
                        self.understood = true;
                    }
                    ui.label(RichText::new(t!("Type its name to confirm:")).color(p.text));
                    ui.label(RichText::new(&model).monospace().color(p.text));
                    let id = ui.label(RichText::new(t!("Confirmation")).small().color(p.weak)).id;
                    ui.add(egui::TextEdit::singleline(&mut self.confirm).hint_text(&model).desired_width(f32::INFINITY)).labelled_by(id);
                    ui.add_space(6.0);
                    let b = egui::Button::new(RichText::new(tf!("{}  Repair {model}", icons::SHIELD_CHECK)).strong().color(egui::Color32::WHITE)).fill(RED);
                    if ui
                        .add_enabled(typed_ok && self.understood, b)
                        .on_disabled_hover_text(t!("Tick the box and type the drive's name above first"))
                        .clicked()
                    {
                        self.job = Some(remap::start(plan.clone()));
                        self.confirm.clear();
                        self.understood = false;
                    }
                });
        });
        Action::None
    }

    fn running(&mut self, ui: &mut egui::Ui, j: &Arc<Job>) -> Action {
        let p = pal(ui);
        let mut action = Action::None;
        ui.add_space(10.0);
        theme::card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(tf!("{}  Repair bad sectors", icons::SHIELD_CHECK)).size(16.0).strong().color(p.text));
            ui.add_space(6.0);
            let s = j.summary();
            let logical = j.plan.target.logical;
            if !j.is_finished() {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(if j.stopping() { t!("Stopping…").to_string() } else { tf!("Writing and checking {} of {}", j.done.load(std::sync::atomic::Ordering::Relaxed), j.total) });
                    if !j.stopping() && ui.add(theme::icon_button(icons::STOP, t!("Stop"))).clicked() {
                        j.stop();
                    }
                });
                ui.add(egui::ProgressBar::new(j.fraction() as f32).show_percentage().fill(p.accent).corner_radius(6));
                ui.label(RichText::new(t!("Keep the drive connected. Stopping is safe: sectors already done stay done.")).small().color(p.weak));
                let line = remap::describe(&s, logical);
                if !line.is_empty() {
                    ui.label(RichText::new(line).color(p.weak));
                }
                return;
            }
            if let Some(e) = j.error.lock().unwrap().clone() {
                theme::note(ui, RED, icons::X_CIRCLE, t!("The repair failed"), &e);
            } else if s.still_bad == 0 && j.fraction() >= 1.0 {
                theme::note(ui, GREEN, icons::CHECK_CIRCLE, t!("Every listed sector reads again"), &remap::describe(&s, logical));
            } else if j.fraction() < 1.0 {
                theme::note(ui, YELLOW, icons::WARNING, t!("Stopped"), &remap::describe(&s, logical));
            } else {
                theme::note(ui, RED, icons::WARNING, t!("Some sectors could not be fixed"), &tf!("{}\nThe drive can't replace them (it may be out of spares). Copy your data off it and replace it.", remap::describe(&s, logical)));
            }
            let counters = j.counters.lock().unwrap().clone();
            if !counters.is_empty() {
                ui.add_space(6.0);
                ui.label(RichText::new(t!("What the drive reports (SMART), before → after")).strong().color(p.text));
                egui::Grid::new("remap_counters").num_columns(2).spacing([16.0, 4.0]).show(ui, |ui| {
                    for (name, before, after) in &counters {
                        ui.label(disksight_core::i18n::tr_any(name));
                        let f = |v: &Option<u64>| v.map_or("–".to_string(), |v| v.to_string());
                        ui.label(RichText::new(format!("{} → {}", f(before), f(after))).monospace());
                        ui.end_row();
                    }
                });
            }
            if s.zeroed > 0 {
                let list: Vec<String> = s.zeroed_lbas.iter().take(20).map(u64::to_string).collect();
                ui.add_space(6.0);
                theme::note(
                    ui,
                    YELLOW,
                    icons::INFO,
                    &tf!("{} sector(s) now hold zeros ({})", s.zeroed, human(s.zeroed * logical)),
                    &tf!("LBA {}\nFiles that used them are damaged. Check the filesystem before using the drive (Windows: chkdsk /f; Linux: fsck).", format!("{}{}", list.join(", "), if s.zeroed_lbas.len() > list.len() { ", …" } else { "" })),
                );
            }
            let failed: Vec<String> = j.log.lock().unwrap().iter().filter_map(|e| match &e.fate {
                Fate::StillBad(why) => Some(tf!("LBA {}: {why}", e.at / logical)),
                _ => None,
            }).take(10).collect();
            if !failed.is_empty() {
                ui.add_space(6.0);
                ui.label(RichText::new(failed.join("\n")).small().color(p.weak));
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.add(theme::icon_button(icons::PLAY, t!("Scan again"))).on_hover_text(t!("Read the whole drive again to check the repair")).clicked() {
                    action = Action::ScanAgain;
                }
                if ui.button(t!("Close")).clicked() {
                    *self = RemapUi { demo: 0, ..RemapUi::default() };
                }
            });
        });
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};
    use std::time::Instant;

    /// A simulated drive with two unreadable sectors (debug builds only),
    /// scanned, then repaired through the UI.
    #[cfg(debug_assertions)]
    #[test]
    fn repair_needs_the_box_and_the_name_then_fixes_only_bad_sectors() {
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/remapgui");
        std::fs::create_dir_all(&dir).unwrap();
        let img = dir.join(format!("drive-{}.img", std::process::id()));
        let data: Vec<u8> = (0..8u32 << 20).map(|i| (i % 251) as u8 | 1).collect();
        std::fs::write(&img, &data).unwrap();
        // SAFETY: set before any thread of this test reads it; other tests
        // never touch this file, so the simulated faults don't reach them.
        unsafe {
            std::env::set_var("DISKSIGHT_FAKE_DISK", &img);
            std::env::set_var("DISKSIGHT_FAKE_BAD", "5000,9001");
        }
        let disk = disksight_core::fault::disk().unwrap();
        let scan = disksight_core::surface::start(&disk);
        let t = Instant::now();
        while !scan.is_finished() {
            assert!(t.elapsed().as_secs() < 30);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        if let Some(e) = scan.error.lock().unwrap().clone() {
            eprintln!("skipped (no direct I/O here): {e}");
            return;
        }
        assert_eq!(*scan.bad.lock().unwrap(), vec![5000, 9001]);

        let mut fonts_in = false;
        let mut h = Harness::builder().with_size(egui::vec2(900.0, 1400.0)).build_ui_state(
            move |ui, r: &mut RemapUi| {
                if !fonts_in {
                    theme::install(ui.ctx());
                    fonts_in = true;
                }
                egui::ScrollArea::vertical().show(ui, |ui| r.show(ui, Some(&disk), &scan, None));
            },
            RemapUi::default(),
        );
        h.run_steps(2);
        h.get_by_label("Repair…").click();
        h.run_steps(3);
        let button = "Repair Test drive";
        let locked = |h: &Harness<'_, RemapUi>| h.get_by_label_contains(button).accesskit_node().is_disabled();
        assert!(locked(&h), "locked at first");
        h.state_mut().confirm = "test drive".into();
        h.run_steps(2);
        assert!(locked(&h), "still locked without the box");
        h.get_by_label_contains("I understand").click();
        h.run_steps(2);
        assert!(!locked(&h));
        h.get_by_label_contains(button).click();
        h.run_steps(2);
        let t = Instant::now();
        while !h.state().job.as_ref().is_some_and(|j| j.is_finished()) {
            assert!(t.elapsed().as_secs() < 30);
            std::thread::sleep(std::time::Duration::from_millis(20));
            h.run_steps(1);
        }
        h.run_steps(2);
        assert!(h.query_by_label_contains("Every listed sector reads again").is_some());
        let after = std::fs::read(&img).unwrap();
        for (i, (a, b)) in data.iter().zip(&after).enumerate() {
            let lba = i as u64 / 512;
            if lba == 5000 || lba == 9001 {
                assert_eq!(*b, 0);
            } else {
                assert_eq!(a, b, "byte {i} changed");
            }
        }
        std::fs::remove_file(img).unwrap();
    }
}
