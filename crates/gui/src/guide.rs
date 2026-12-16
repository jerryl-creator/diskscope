//! The guided start: "What would you like to do?", then one question per
//! screen with big buttons. Each path ends by handing over to the normal
//! page (Recover files, Health or Usage) with the choice already made;
//! "All tools" leaves for the full app at any point.

use disksight_core::{t, tf};
use crate::icons;
use crate::theme::{self, GREEN, YELLOW, pal};
use disksight_core::drives::{Bus, Disk};
use disksight_core::recover::Source;
use disksight_core::units::human;
use eframe::egui::{self, Color32, RichText, Sense, vec2};
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Goal {
    Recover,
    Health,
    Space,
}

#[derive(Default)]
pub struct Guide {
    pub goal: Option<Goal>,
}

/// Where the guide hands over.
#[derive(Debug, Clone)]
pub enum Out {
    /// Recover files on this source (file list, or search by content).
    Recover(Source),
    /// Health of `disks[i]`.
    Health(usize),
    /// Scan this folder in Usage.
    Space(PathBuf),
    /// Recovery → Clone.
    Clone,
    /// Leave for the full app.
    AllTools,
}

const COLUMN: f32 = 620.0;
const VIOLET: Color32 = Color32::from_rgb(0x9b, 0x7b, 0xe8);

impl Guide {
    /// `show_at_start`: the "Show this screen when DiskSight opens" box.
    pub fn show(&mut self, ui: &mut egui::Ui, disks: &[Disk], sources: &[Source], home: PathBuf, show_at_start: &mut bool) -> Option<Out> {
        let p = pal(ui);
        let mut out = None;
        // Top bar: Back (or the name) on the left, All tools on the right.
        ui.horizontal(|ui| {
            if self.goal.is_some() {
                if ui.add(theme::icon_button(icons::ARROW_LEFT, t!("Back"))).clicked() {
                    self.goal = None;
                }
            } else {
                ui.label(RichText::new(icons::HARD_DRIVES).size(22.0).color(p.accent));
                ui.label(RichText::new("disksight").size(19.0).strong().color(p.text));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(theme::icon_button(icons::SIDEBAR_SIMPLE, t!("All tools"))).on_hover_text(t!("The full app, with every tool")).clicked() {
                    out = Some(Out::AllTools);
                }
                if self.goal.is_some() {
                    ui.label(RichText::new(t!("Step 2 of 2")).color(p.weak));
                }
            });
        });
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let w = ui.available_width().min(COLUMN);
            ui.vertical_centered(|ui| {
                ui.allocate_ui_with_layout(vec2(w, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.set_width(w);
                    ui.add_space(if ui.available_height() > 640.0 { 48.0 } else { 20.0 });
                    let picked = match self.goal {
                        None => self.home(ui, show_at_start),
                        Some(Goal::Recover) => recover(ui, disks, sources),
                        Some(Goal::Health) => health(ui, disks),
                        Some(Goal::Space) => space(ui, disks, home),
                    };
                    if picked.is_some() {
                        out = picked;
                    }
                    ui.add_space(18.0);
                    dots(ui, if self.goal.is_some() { 1 } else { 0 }, 2);
                    ui.add_space(12.0);
                });
            });
        });
        if matches!(out, Some(Out::Recover(_) | Out::Health(_) | Out::Space(_) | Out::Clone)) {
            self.goal = None; // the next visit starts at the beginning
        }
        out
    }

    fn home(&mut self, ui: &mut egui::Ui, show_at_start: &mut bool) -> Option<Out> {
        let p = pal(ui);
        question(ui, t!("What would you like to do?"), t!("Nothing is changed on your drives until you say so."));
        let goals = [
            (Goal::Recover, icons::TRASH, p.accent, t!("Get deleted files back"), t!("Photos, documents, a formatted card or USB stick.")),
            (Goal::Health, icons::HEARTBEAT, GREEN, t!("Check a drive's health"), t!("Is it safe to trust? What does it report about itself?")),
            (Goal::Space, icons::CHART_PIE_SLICE, VIOLET, t!("Free up space"), t!("See what fills a drive, biggest first.")),
        ];
        for (g, icon, c, title, desc) in goals {
            if option(ui, icon, c, title, desc, None).clicked() {
                self.goal = Some(g);
            }
            ui.add_space(10.0);
        }
        if option(ui, icons::COPY, YELLOW, t!("Move to a new drive"), t!("Copy a whole drive onto another one, e.g. before the old one fails."), None).clicked() {
            return Some(Out::Clone);
        }
        ui.add_space(16.0);
        ui.vertical_centered(|ui| {
            ui.checkbox(show_at_start, RichText::new(t!("Show this screen when DiskSight opens")).color(p.weak));
        });
        None
    }
}

fn recover(ui: &mut egui::Ui, disks: &[Disk], sources: &[Source]) -> Option<Out> {
    let p = pal(ui);
    question(ui, t!("Where were the files?"), t!("Pick the drive, card or USB stick they were on. It is only read."));
    let mut out = None;
    if sources.is_empty() {
        theme::note(ui, YELLOW, icons::WARNING, t!("No drives to read"), t!("No NTFS, FAT, exFAT or ext4 volume or readable disk was found. Reading whole disks may need admin."));
    }
    for s in sources {
        let disk = s.disk.as_ref().and_then(|n| disks.iter().find(|d| &d.name == n));
        let usb = disk.is_some_and(|d| d.bus == Bus::Usb || d.removable);
        let icon = if s.disk.is_none() { icons::FILE } else if usb { icons::USB } else { icons::HARD_DRIVE };
        let desc = if s.raw { t!("No readable file list here: search it by content (slower; names are lost).") } else { t!("Read its file list: deleted files with their names, in seconds.") };
        let warn = s.ssd.then_some(t!("SSD: deleted files are often already erased."));
        if option(ui, icon, if usb { p.accent } else { p.weak }, &s.label, desc, warn).clicked() {
            out = Some(Out::Recover(s.clone()));
        }
        ui.add_space(8.0);
    }
    out
}

fn health(ui: &mut egui::Ui, disks: &[Disk]) -> Option<Out> {
    let p = pal(ui);
    question(ui, t!("Which drive?"), t!("Health is read from the drive itself. Nothing is written."));
    let mut out = None;
    for (i, d) in disks.iter().enumerate() {
        let usb = d.bus == Bus::Usb || d.removable;
        let icon = if usb { icons::USB } else { icons::HARD_DRIVE };
        let mut desc = format!("{} · {} · {}", d.kind(), human(d.size), d.bus.label());
        if d.is_system {
            desc.push_str(t!(" · this computer's system drive"));
        }
        let title = if d.model.trim().is_empty() { d.name.clone() } else { d.model.clone() };
        if option(ui, icon, if usb { p.accent } else { p.weak }, &title, &desc, None).clicked() {
            out = Some(Out::Health(i));
        }
        ui.add_space(8.0);
    }
    out
}

fn space(ui: &mut egui::Ui, disks: &[Disk], home: PathBuf) -> Option<Out> {
    let p = pal(ui);
    question(ui, t!("Where should we look?"), t!("Your own files, or a whole drive. Scanning only reads."));
    let mut out = None;
    if option(ui, icons::HOUSE, p.accent, t!("Your files"), &home.display().to_string(), None).clicked() {
        out = Some(Out::Space(home.clone()));
    }
    ui.add_space(8.0);
    for part in disks.iter().flat_map(|d| &d.partitions) {
        let (Some(m), Some(t), Some(f)) = (&part.mount, part.fs_total, part.fs_free) else { continue };
        if t < 1 << 30 {
            continue; // boot and recovery partitions
        }
        let desc = tf!("{} free of {}", human(f), human(t));
        let used = 1.0 - f as f32 / t as f32;
        let c = if used > 0.9 { YELLOW } else { p.weak };
        if option(ui, icons::HARD_DRIVE, c, m, &desc, None).clicked() {
            out = Some(Out::Space(PathBuf::from(m)));
        }
        ui.add_space(8.0);
    }
    out
}

/// The screen's question, large and centred, with one line under it.
pub(crate) fn question(ui: &mut egui::Ui, q: &str, sub: &str) {
    let p = pal(ui);
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(q).size(26.0).strong().color(p.text));
        ui.add_space(2.0);
        ui.label(RichText::new(sub).color(p.weak));
    });
    ui.add_space(20.0);
}

/// A big button card: tinted icon square, title, one line, a caret; it
/// lifts a little under the mouse.
pub(crate) fn option(ui: &mut egui::Ui, icon: &str, color: Color32, title: &str, desc: &str, warn: Option<&str>) -> egui::Response {
    let p = pal(ui);
    let id = ui.next_auto_id();
    let hovered = ui.ctx().read_response(id).is_some_and(|r| r.hovered());
    let mut shadow = theme::shadow(&p);
    if hovered {
        shadow.blur = 26;
        shadow.offset = [0, 7];
    }
    let frame = egui::Frame::new()
        .fill(p.card)
        .stroke(egui::Stroke::new(1.0, if hovered { p.accent.gamma_multiply(0.6) } else { p.border.gamma_multiply(0.6) }))
        .corner_radius(16)
        .shadow(shadow)
        .inner_margin(egui::Margin::symmetric(16, 14));
    let inner = frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(46.0, 46.0), Sense::hover());
            ui.painter().rect_filled(r, 13.0, color.gamma_multiply(0.18));
            ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, icon, egui::FontId::proportional(24.0), theme::ink(&p, color));
            ui.add_space(8.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(icons::CARET_RIGHT).size(18.0).color(p.weak));
                ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.add_space(2.0);
                    ui.add(egui::Label::new(RichText::new(title).size(16.0).strong().color(p.text)).truncate());
                    ui.add(egui::Label::new(RichText::new(desc).color(p.weak)).wrap());
                    if let Some(w) = warn {
                        ui.label(RichText::new(format!("{}  {w}", icons::WARNING)).small().color(theme::ink(&p, YELLOW)));
                    }
                });
            });
        });
    });
    let r = ui.interact(inner.response.rect, id, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, title));
    r
}

/// Progress dots, the current one drawn as a short bar.
pub(crate) fn dots(ui: &mut egui::Ui, current: usize, n: usize) {
    let p = pal(ui);
    let w = n as f32 * 14.0 + 12.0;
    ui.vertical_centered(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(w, 8.0), Sense::hover());
        let mut x = r.left();
        for k in 0..n {
            let len = if k == current { 20.0 } else { 8.0 };
            let rect = egui::Rect::from_min_size(egui::pos2(x, r.top()), vec2(len, 8.0));
            ui.painter().rect_filled(rect, 4.0, if k == current { p.accent } else { p.border });
            x += len + 6.0;
        }
    });
}

#[cfg(test)]
mod tests {
    //! Clicks through the guide with egui_kittest.
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    fn disk(name: &str, model: &str, bus: Bus) -> Disk {
        Disk {
            name: name.into(),
            path: format!("/dev/{name}"),
            model: model.into(),
            serial: None,
            bus,
            size: 256 << 30,
            logical_sector: 512,
            physical_sector: 512,
            rotational: Some(false),
            removable: bus == Bus::Usb,
            is_system: false,
            partitions: Vec::new(),
        }
    }

    /// The card itself, not the title text inside it.
    fn button<'a>(h: &'a Harness<'_, State>, label: &'a str) -> egui_kittest::Node<'a> {
        h.get_by_role_and_label(egui::accesskit::Role::Button, label)
    }

    struct State {
        guide: Guide,
        out: Option<Out>,
        at_start: bool,
    }

    fn harness(disks: Vec<Disk>, sources: Vec<Source>) -> Harness<'static, State> {
        let mut fonts_in = false;
        let mut h = Harness::builder().with_size(vec2(900.0, 900.0)).build_ui_state(
            move |ui, s: &mut State| {
                if !fonts_in {
                    theme::install(ui.ctx());
                    theme::apply(ui.ctx(), theme::ThemeName::Midnight);
                    fonts_in = true;
                }
                if let Some(o) = s.guide.show(ui, &disks, &sources, PathBuf::from("/home/demo"), &mut s.at_start) {
                    s.out = Some(o);
                }
            },
            State { guide: Guide::default(), out: None, at_start: true },
        );
        h.run_steps(2);
        h
    }

    #[test]
    fn health_path_hands_over_the_picked_drive() {
        let mut h = harness(vec![disk("sda", "Fast SSD", Bus::Sata), disk("sdb", "Pocket Drive", Bus::Usb)], Vec::new());
        button(&h, "Check a drive's health").click();
        h.run_steps(2);
        assert_eq!(h.state().guide.goal, Some(Goal::Health));
        button(&h, "Pocket Drive").click();
        h.run_steps(2);
        assert!(matches!(h.state().out, Some(Out::Health(1))));
        assert_eq!(h.state().guide.goal, None, "the next visit starts over");
    }

    #[test]
    fn recover_path_back_and_all_tools() {
        let src = Source {
            path: "/dev/sdb1".into(),
            offset: 0,
            len: 1 << 30,
            label: "sdb1 · Pocket Drive · exFAT".into(),
            disk: Some("sdb".into()),
            ssd: false,
            mount: None,
            raw: false,
        };
        let mut h = harness(vec![disk("sdb", "Pocket Drive", Bus::Usb)], vec![src]);
        button(&h, "Get deleted files back").click();
        h.run_steps(2);
        h.get_by_label_contains("Back").click();
        h.run_steps(2);
        assert_eq!(h.state().guide.goal, None);
        button(&h, "Get deleted files back").click();
        h.run_steps(2);
        button(&h, "sdb1 · Pocket Drive · exFAT").click();
        h.run_steps(2);
        assert!(matches!(&h.state().out, Some(Out::Recover(s)) if s.path == "/dev/sdb1"));
        h.get_by_label_contains("All tools").click();
        h.run_steps(2);
        assert!(matches!(h.state().out, Some(Out::AllTools)));
    }

    #[test]
    fn the_start_screen_box_can_be_turned_off() {
        let mut h = harness(Vec::new(), Vec::new());
        h.get_by_label("Show this screen when DiskSight opens").click();
        h.run_steps(2);
        assert!(!h.state().at_start);
    }
}
