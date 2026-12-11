//! "Files" view: the largest files below the current folder, with a name
//! search and file-type / age filters.

use diskscope_core::{t, tf};
use crate::icons;
use crate::theme::{self, pal};
use diskscope_core::category::Category;
use diskscope_core::scan::{Filter, Found, Node, find_files};
use diskscope_core::units::human;
use eframe::egui::{self, Align2, FontId, RichText, Sense, vec2};

const LIMIT: usize = 500;

const AGES: [(&str, Option<u32>); 5] = [
    ("Any age", None),
    ("Not changed in 1 month", Some(30)),
    ("Not changed in 6 months", Some(182)),
    ("Not changed in 1 year", Some(365)),
    ("Not changed in 3 years", Some(1095)),
];

/// Folder (index path), filter and tree generation the cache was built for.
type CacheKey = (Vec<usize>, Filter, u64);

pub enum Action {
    /// Index path below the shown folder.
    ShowInTreemap(Vec<usize>),
    Trash(Vec<usize>),
    Reveal(Vec<usize>),
}

#[derive(Default)]
pub struct FilesView {
    text: String,
    /// 0 = all types, otherwise `Category::ALL[i - 1]`.
    cat: usize,
    age: usize,
    selected: Option<usize>,
    cache: Option<(CacheKey, Found)>,
}

/// Unix seconds → "YYYY-MM-DD" (proleptic Gregorian).
pub fn date(unix: u32) -> String {
    if unix == 0 {
        return "—".into();
    }
    let z = unix as i64 / 86_400 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

fn now() -> u32 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as u32)
}

impl FilesView {
    fn filter(&self) -> Filter {
        Filter {
            text: self.text.clone(),
            category: self.cat.checked_sub(1).map(|i| Category::ALL[i]),
            modified_before: AGES[self.age].1.map(|days| now().saturating_sub(days * 86_400)),
        }
    }

    /// `nav` identifies the shown folder; `generation` changes whenever
    /// the tree changes (new scan, item trashed).
    pub fn show(&mut self, ui: &mut egui::Ui, node: &Node, nav: &[usize], generation: u64) -> Option<Action> {
        let p = pal(ui);
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.text)
                    .hint_text(tf!("{}  Search file names", icons::MAGNIFYING_GLASS))
                    .desired_width(260.0),
            );
            let cat_label = |i: usize| if i == 0 { t!("All types") } else { Category::ALL[i - 1].label() };
            egui::ComboBox::from_id_salt("ftype")
                .width(190.0)
                .selected_text(cat_label(self.cat))
                .show_index(ui, &mut self.cat, Category::COUNT + 1, cat_label);
            egui::ComboBox::from_id_salt("fage")
                .width(210.0)
                .selected_text(diskscope_core::i18n::tr(AGES[self.age].0))
                .show_index(ui, &mut self.age, AGES.len(), |i| diskscope_core::i18n::tr(AGES[i].0));
        });

        // Recompute only when the folder, filter or tree changed.
        let key = (nav.to_vec(), self.filter(), generation);
        if self.cache.as_ref().map(|c| &c.0) != Some(&key) {
            let found = find_files(node, &key.1, LIMIT);
            self.cache = Some((key, found));
            self.selected = None;
        }
        let found = &self.cache.as_ref().unwrap().1;

        ui.label(
            RichText::new(if found.count as usize > found.hits.len() {
                tf!("{} matching files · {} · showing the largest {}", found.count, human(found.bytes), found.hits.len())
            } else {
                tf!("{} matching files · {}", found.count, human(found.bytes))
            })
            .color(p.weak),
        );
        ui.add_space(4.0);
        if found.hits.is_empty() {
            ui.label(RichText::new(t!("No files match.")).color(p.weak));
            return None;
        }

        let sep = std::path::MAIN_SEPARATOR.to_string();
        let mut action = None;
        egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, 30.0, found.hits.len(), |ui, range| {
            for i in range {
                let hit = &found.hits[i];
                let Some(file) = node.at(&hit.path) else { continue };
                let folder: Vec<&str> = (1..hit.path.len())
                    .filter_map(|k| node.at(&hit.path[..k]).map(|n| n.name.as_str()))
                    .collect();
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
                let painter = ui.painter();
                if self.selected == Some(i) {
                    painter.rect_filled(rect, 8.0, ui.visuals().selection.bg_fill);
                } else if resp.hovered() {
                    painter.rect_filled(rect, 8.0, p.track);
                }
                let y = rect.center().y;
                let font = FontId::proportional(14.0);
                painter.text(egui::pos2(rect.left() + 72.0, y), Align2::RIGHT_CENTER, human(hit.size), font.clone(), p.text);
                let sq = egui::Rect::from_center_size(egui::pos2(rect.left() + 88.0, y), vec2(10.0, 10.0));
                painter.rect_filled(sq, 3.0, theme::cat_color(Category::of(&file.name)));
                let clip = painter.with_clip_rect(egui::Rect::from_min_max(
                    egui::pos2(rect.left() + 100.0, rect.top()),
                    egui::pos2(rect.right() - 100.0, rect.bottom()),
                ));
                let name = clip.text(egui::pos2(rect.left() + 102.0, y), Align2::LEFT_CENTER, &file.name, font, p.text);
                if !folder.is_empty() {
                    clip.text(
                        egui::pos2(name.right() + 12.0, y),
                        Align2::LEFT_CENTER,
                        format!("{}  {}", icons::FOLDER_SIMPLE, folder.join(&sep)),
                        FontId::proportional(12.5),
                        p.weak,
                    );
                }
                painter.text(egui::pos2(rect.right() - 8.0, y), Align2::RIGHT_CENTER, date(file.modified), FontId::proportional(12.5), p.weak);

                let resp = resp.on_hover_text(tf!("{}\n{} · {} · modified {}",
                    if folder.is_empty() { file.name.clone() } else { format!("{}{sep}{}", folder.join(&sep), file.name) },
                    human(hit.size),
                    Category::of(&file.name).label(),
                    date(file.modified)
                ));
                if resp.clicked() {
                    self.selected = Some(i);
                }
                if resp.double_clicked() {
                    action = Some(Action::ShowInTreemap(hit.path.clone()));
                }
                resp.context_menu(|ui| {
                    if ui.button(tf!("{}  Show in treemap", icons::SQUARES_FOUR)).clicked() {
                        action = Some(Action::ShowInTreemap(hit.path.clone()));
                    }
                    if ui.button(tf!("{}  Show in {}", icons::ARROW_SQUARE_OUT, crate::platform::file_manager_name())).clicked() {
                        action = Some(Action::Reveal(hit.path.clone()));
                    }
                    if ui.button(tf!("{}  Move to trash…", icons::TRASH)).clicked() {
                        action = Some(Action::Trash(hit.path.clone()));
                    }
                });
            }
        });
        if action.is_none()
            && !ui.ctx().egui_wants_keyboard_input()
            && ui.input(|i| i.key_pressed(egui::Key::Delete))
            && let Some(i) = self.selected
        {
            action = Some(Action::Trash(found.hits[i].path.clone()));
        }
        action
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn dates() {
        assert_eq!(super::date(0), "—");
        assert_eq!(super::date(86_400 * 365), "1971-01-01");
        assert_eq!(super::date(1_700_000_000), "2023-11-14");
        assert_eq!(super::date(951_782_400), "2000-02-29");
    }
}
