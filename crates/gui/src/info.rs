//! Drive info (identity) and storage map pages of the Health tab. Both
//! are read on a background thread and cached per disk.

use diskscope_core::{t, tf};
use crate::icons;
use crate::theme::{self, RED, YELLOW, card, pal};
use crate::widgets::{self, Seg};
use diskscope_core::drives::Disk;
use diskscope_core::identity::{self, Identity};
use diskscope_core::layout::{self, RowKind, StorageMap};
use diskscope_core::smart::Health;
use diskscope_core::task::Task;
use diskscope_core::units::human;
use eframe::egui::{self, Color32, RichText};
use std::collections::HashMap;
use std::sync::Arc;

enum Slot<T> {
    Running(Arc<Task<T>>),
    Done(Result<T, String>),
}

impl<T: Send + 'static> Slot<T> {
    fn poll(&mut self) {
        if let Slot::Running(t) = self
            && let Some(r) = t.take()
        {
            *self = Slot::Done(r);
        }
    }
}

#[derive(Default)]
pub struct InfoCache {
    ids: HashMap<String, Slot<Identity>>,
    maps: HashMap<String, Slot<StorageMap>>,
}

pub enum InfoAction {
    FindLost,
}

impl InfoCache {
    pub fn busy(&self) -> bool {
        self.ids.values().any(|s| matches!(s, Slot::Running(_))) || self.maps.values().any(|s| matches!(s, Slot::Running(_)))
    }

    pub fn forget(&mut self, disk: &str) {
        self.ids.remove(disk);
        self.maps.remove(disk);
    }

    /// The identity, reading it in the background the first time.
    pub fn identity(&mut self, d: &Disk, h: Option<&Health>) -> Option<&Result<Identity, String>> {
        let slot = self.ids.entry(d.name.clone()).or_insert_with(|| {
            let (d, h) = (d.clone(), h.cloned());
            Slot::Running(Task::spawn(move |_| Ok(identity::read(&d, h.as_ref()))))
        });
        slot.poll();
        match slot {
            Slot::Done(r) => Some(r),
            Slot::Running(_) => None,
        }
    }

    /// TRIM support, if the identity was read already.
    pub fn trim(&self, disk: &str) -> Option<bool> {
        match self.ids.get(disk) {
            Some(Slot::Done(Ok(i))) => i.trim,
            _ => None,
        }
    }

    pub fn map(&mut self, d: &Disk) -> Option<&Result<StorageMap, String>> {
        let slot = self.maps.entry(d.name.clone()).or_insert_with(|| {
            let d = d.clone();
            Slot::Running(Task::spawn(move |_| Ok(layout::read(&d))))
        });
        slot.poll();
        match slot {
            Slot::Done(r) => Some(r),
            Slot::Running(_) => None,
        }
    }
}

/// Notes about a drive as callouts: "Title: detail" splits into both.
/// TRIM is worth knowing, not a fault, so it is shown as information.
fn notes(ui: &mut egui::Ui, notes: &[String]) {
    let p = pal(ui);
    for n in notes {
        let (title, body) = n.split_once(": ").unwrap_or((n.as_str(), ""));
        let info = title.starts_with("TRIM");
        theme::note(ui, if info { p.accent } else { YELLOW }, if info { icons::INFO } else { icons::WARNING }, title, body);
        ui.add_space(6.0);
    }
}

/// Firmware, features, link, endurance, namespaces, power states.
pub fn identity_view(ui: &mut egui::Ui, cache: &mut InfoCache, d: &Disk, h: Option<&Health>) {
    let p = pal(ui);
    let Some(r) = cache.identity(d, h) else {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(RichText::new(t!("Reading drive details…")).color(p.weak));
        });
        return;
    };
    let id = match r {
        Ok(id) => id.clone(),
        Err(e) => {
            ui.colored_label(RED, e);
            return;
        }
    };
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        if !id.notes.is_empty() {
            notes(ui, &id.notes);
            ui.add_space(12.0);
        }
        let cols = if ui.available_width() > 900.0 { 2 } else { 1 };
        let w = (ui.available_width() - 16.0 * (cols as f32 - 1.0)) / cols as f32;
        for row in id.sections.chunks(cols) {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                for s in row {
                    ui.allocate_ui_with_layout(egui::vec2(w, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                        card(ui, |ui| {
                            let icon = match s.title {
                                "Drive" => icons::HARD_DRIVE,
                                "Connection" => icons::LIGHTNING,
                                "Features" => icons::CPU,
                                "Endurance" => icons::GAUGE,
                                "Namespaces" => icons::DATABASE,
                                "Power states" => icons::LIGHTNING,
                                _ => icons::INFO,
                            };
                            ui.label(RichText::new(format!("{icon}  {}", s.title)).strong().color(p.text));
                            ui.add_space(4.0);
                            egui::Grid::new(("idsec", s.title)).num_columns(2).spacing([18.0, 5.0]).show(ui, |ui| {
                                for (k, v) in &s.facts {
                                    ui.label(RichText::new(diskscope_core::i18n::tr_any(k)).color(p.weak));
                                    ui.add(egui::Label::new(RichText::new(diskscope_core::i18n::tr_any(v)).color(p.text)).wrap());
                                    ui.end_row();
                                }
                            });
                        });
                    });
                }
            });
            ui.add_space(14.0);
        }
    });
}

fn fs_color(fs: &str) -> Color32 {
    if fs.is_empty() || fs == "unknown" { Color32::from_rgb(0x64, 0x74, 0x8b) } else { theme::part_color(fs) }
}

/// Partitions, filesystems, alignment and the layers above them.
pub fn map_view(ui: &mut egui::Ui, cache: &mut InfoCache, d: &Disk) -> Option<InfoAction> {
    let p = pal(ui);
    let Some(r) = cache.map(d) else {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(RichText::new(t!("Reading the partition table…")).color(p.weak));
        });
        return None;
    };
    let m = match r {
        Ok(m) => m.clone(),
        Err(e) => {
            ui.colored_label(RED, e);
            return None;
        }
    };
    let mut act = None;
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                theme::pill(ui, &tf!("{} table", m.style), p.accent);
                if let Some(id) = &m.disk_id {
                    ui.label(RichText::new(tf!("disk ID {id}")).small().color(p.weak));
                }
                let free = m.unallocated();
                if free >= 16 << 20 {
                    theme::pill(ui, &tf!("{} unallocated", human(free)), p.weak);
                }
            });
            ui.add_space(8.0);
            let mut segs: Vec<Seg> = m
                .rows
                .iter()
                .filter(|r| r.kind != RowKind::Free)
                .map(|r| {
                    let fs = r.fs_label();
                    Seg {
                        start: r.start,
                        len: r.size,
                        color: Some(fs_color(&fs)),
                        label: r.mount.clone().filter(|m| m != "[swap]").unwrap_or_else(|| fs.clone()),
                        tip: format!("{}\n{} · {}", r.type_label, fs, human(r.size)),
                        mark: widgets::Mark::None,
                    }
                })
                .collect();
            widgets::fill_gaps(&mut segs, d.size, (d.size / 200).max(16 << 20));
            widgets::layout_bar(ui, &segs, 26.0);
            for w in &m.warnings {
                ui.add_space(6.0);
                let (title, body) = w.split_once(": ").unwrap_or((w.as_str(), ""));
                theme::note(ui, YELLOW, icons::WARNING, title, body);
            }
            if !m.detailed {
                ui.add_space(6.0);
                theme::callout(
                    ui,
                    p.accent,
                    icons::LOCK_SIMPLE,
                    t!("Showing only what the system lists"),
                    &tf!("Filesystem details need admin ({}).", diskscope_core::elevate_hint()),
                    |ui| {
                        crate::elevation::button(ui);
                    },
                );
            }
        });
        ui.add_space(12.0);

        for r in &m.rows {
            card(ui, |ui| {
                let fs = r.fs_label();
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                    ui.painter().rect_filled(rect, 3.0, if r.kind == RowKind::Free { p.track } else { fs_color(&fs) });
                    let title = match (r.kind, r.number) {
                        (RowKind::Free, _) => t!("Unallocated space").to_string(),
                        (RowKind::Whole, _) => t!("Whole disk").to_string(),
                        (_, Some(n)) => tf!("Partition {n}"),
                        _ => r.name.clone(),
                    };
                    ui.label(RichText::new(title).strong().color(p.text));
                    ui.label(RichText::new(human(r.size)).color(p.text));
                    if r.kind != RowKind::Free {
                        ui.label(RichText::new(&fs).color(fs_color(&fs)));
                        if let Some(l) = r.probe.as_ref().and_then(|x| x.label.clone()) {
                            ui.label(RichText::new(format!("\"{l}\"")).color(p.text));
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if let Some(mt) = &r.mount {
                            theme::pill(ui, &format!("{} {mt}", icons::FOLDER_OPEN), p.accent);
                        }
                        if r.kind == RowKind::Partition {
                            let c = match r.align {
                                layout::Align::Misaligned => RED,
                                layout::Align::Physical => YELLOW,
                                layout::Align::MiB => p.weak,
                            };
                            theme::pill(ui, r.align.label(), c);
                        }
                    });
                });
                let mut facts: Vec<String> = vec![tf!("starts at {}", human(r.start))];
                if !r.type_label.is_empty() && r.kind == RowKind::Partition {
                    facts.push(r.type_label.clone());
                }
                if !r.name.is_empty() && r.kind == RowKind::Partition && m.detailed {
                    facts.push(tf!("name \"{}\"", r.name));
                }
                if let Some(id) = r.probe.as_ref().and_then(|x| x.id.clone()) {
                    facts.push(tf!("ID {id}"));
                }
                if let Some(sz) = r.probe.as_ref().and_then(|x| x.size) {
                    facts.push(tf!("filesystem size {}", human(sz)));
                }
                if let Some(g) = &r.guid {
                    facts.push(tf!("GUID {g}"));
                }
                ui.label(RichText::new(facts.join(" · ")).small().color(p.weak));
                for s in &r.stack {
                    let depth = s.len() - s.trim_start().len();
                    ui.label(RichText::new(format!("{}↳ {}", " ".repeat(depth * 2), s.trim())).small().color(p.text));
                }
                for n in &r.notes {
                    ui.colored_label(YELLOW, RichText::new(format!("{}  {n}", icons::WARNING)).small());
                }
            });
            ui.add_space(8.0);
        }
        let suspicious = !m.warnings.is_empty() || m.rows.iter().any(|r| !r.notes.is_empty()) || m.unallocated() > 1 << 30 || m.style == "none";
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let b = theme::icon_button(icons::MAGNIFYING_GLASS, t!("Find lost partitions on this disk"));
            if ui.add(b).clicked() {
                act = Some(InfoAction::FindLost);
            }
            if suspicious {
                ui.label(RichText::new(t!("Something looks missing or damaged: a scan only reads the disk.")).small().color(p.weak));
            }
        });
    });
    act
}
