//! Details panel beside the treemap: what the selected tile (or the
//! current folder) holds, by file type, and its largest files.

use diskscope_core::{t, tf};
use crate::files_view::date;
use crate::icons;
use crate::theme::{self, card, pal};
use diskscope_core::category::Category;
use diskscope_core::scan::{Filter, Found, Node, find_files};
use diskscope_core::units::human;
use eframe::egui::{self, RichText, Sense, vec2};
use std::collections::BTreeSet;

pub enum Act {
    Open(usize),
    /// Index path below the current folder (empty = the folder itself).
    Reveal(Vec<usize>),
    /// Child indices of the current folder.
    Trash(Vec<usize>),
}

/// Largest files of the shown item, keyed by (folder, selection, tree generation).
pub type Cache = Option<((Vec<usize>, Option<usize>, u64), Found)>;

#[allow(clippy::too_many_arguments)]
pub fn show(
    ui: &mut egui::Ui,
    node: &Node,
    nav: &[usize],
    selected: Option<usize>,
    multi: &BTreeSet<usize>,
    generation: u64,
    cache: &mut Cache,
) -> Option<Act> {
    let p = pal(ui);
    let mut act = None;
    egui::ScrollArea::vertical().id_salt("details").auto_shrink([false, false]).show(ui, |ui| {
        card(ui, |ui| {
            // Several tiles selected: a summary and one action.
            let mut all: BTreeSet<usize> = multi.clone();
            all.extend(selected);
            if all.len() > 1 {
                let items: Vec<&Node> = all.iter().filter_map(|&i| node.children.get(i)).collect();
                let total: u64 = items.iter().map(|n| n.size).sum();
                ui.label(RichText::new(tf!("{} items selected", items.len())).strong().size(16.0).color(p.text));
                ui.label(RichText::new(human(total)).size(24.0).color(p.text));
                ui.add_space(6.0);
                for n in items.iter().take(12) {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(human(n.size)).small().color(p.weak));
                        ui.label(RichText::new(&n.name).small().color(p.text));
                    });
                }
                if items.len() > 12 {
                    ui.label(RichText::new(tf!("…and {} more", items.len() - 12)).small().color(p.weak));
                }
                ui.add_space(8.0);
                if ui.add(theme::icon_button(icons::TRASH, &tf!("Move {} items to trash…", items.len()))).clicked() {
                    act = Some(Act::Trash(all.iter().copied().collect()));
                }
                ui.label(RichText::new(t!("Ctrl+click a tile to add or remove it.")).small().color(p.weak));
                return;
            }

            let (target, is_child) = match selected.and_then(|i| node.children.get(i)) {
                Some(c) => (c, true),
                None => (node, false),
            };
            let cat = target.dominant();
            ui.horizontal(|ui| {
                let icon = if target.is_dir { icons::FOLDER_SIMPLE } else { icons::FILE };
                ui.label(RichText::new(icon).size(20.0).color(theme::cat_color(cat)));
                ui.add(egui::Label::new(RichText::new(&target.name).strong().size(15.0).color(p.text)).wrap());
            });
            ui.label(RichText::new(human(target.size)).size(26.0).color(p.text));
            let mut facts = Vec::new();
            if is_child && node.size > 0 {
                facts.push(tf!("{:.1}% of {}", target.size as f64 / node.size as f64 * 100.0, node.name));
            }
            if target.is_dir {
                facts.push(tf!("{} files", target.files));
            } else {
                facts.push(Category::of(&target.name).label().to_string());
            }
            if target.modified != 0 {
                facts.push(tf!("changed {}", date(target.modified)));
            }
            for f in facts {
                ui.label(RichText::new(f).small().color(p.weak));
            }

            if target.is_dir && target.size > 0 {
                ui.add_space(10.0);
                ui.label(RichText::new(t!("What's inside")).strong().color(p.text));
                let sizes = target.category_sizes();
                let mut cats: Vec<Category> = Category::ALL.into_iter().filter(|c| sizes[c.index()] > 0).collect();
                cats.sort_by_key(|c| std::cmp::Reverse(sizes[c.index()]));
                let w = ui.available_width();
                for c in cats.into_iter().take(5) {
                    let frac = sizes[c.index()] as f32 / target.size as f32;
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(c.label()).small().color(p.text));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(RichText::new(human(sizes[c.index()])).small().color(p.weak));
                        });
                    });
                    let (r, _) = ui.allocate_exact_size(vec2(w, 5.0), Sense::hover());
                    ui.painter().rect_filled(r, 3.0, p.track);
                    let fill = egui::Rect::from_min_size(r.min, vec2((r.width() * frac).max(3.0), 5.0));
                    ui.painter().rect_filled(fill, 3.0, theme::cat_color(c));
                }

                // Largest files, cached per selection.
                let key = (nav.to_vec(), selected, generation);
                if cache.as_ref().map(|c| &c.0) != Some(&key) {
                    *cache = Some((key, find_files(target, &Filter::default(), 5)));
                }
                let found = &cache.as_ref().unwrap().1;
                if !found.hits.is_empty() {
                    ui.add_space(10.0);
                    ui.label(RichText::new(t!("Largest files")).strong().color(p.text));
                    for h in &found.hits {
                        if let Some(f) = target.at(&h.path) {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(human(h.size)).small().color(p.weak));
                                ui.add(egui::Label::new(RichText::new(&f.name).small().color(p.text)).truncate());
                            });
                        }
                    }
                }
            }

            ui.add_space(12.0);
            ui.horizontal_wrapped(|ui| {
                if is_child && target.is_dir && !target.children.is_empty() && ui.add(theme::icon_button(icons::FOLDER_OPEN, t!("Open"))).clicked() {
                    act = selected.map(Act::Open);
                }
                let rel = selected.filter(|_| is_child).map(|i| vec![i]).unwrap_or_default();
                if ui
                    .add(theme::icon_button(icons::ARROW_SQUARE_OUT, &tf!("Show in {}", crate::platform::file_manager_name())))
                    .clicked()
                {
                    act = Some(Act::Reveal(rel));
                }
                if is_child && ui.add(theme::icon_button(icons::TRASH, t!("Trash…"))).clicked() {
                    act = selected.map(|i| Act::Trash(vec![i]));
                }
            });
            if !is_child {
                ui.add_space(4.0);
                ui.label(RichText::new(t!("Click a tile for its details.")).small().color(p.weak));
            }
        });
    });
    act
}
