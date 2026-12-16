//! Squarified treemap of a folder: one tile per entry, area = size,
//! colour = file type. Big folders show their own contents nested inside.

use disksight_core::{t, tf};
use crate::icons;
use crate::theme::{self, pal};
use disksight_core::category::Category;
use disksight_core::scan::Node;
use disksight_core::units::human;
use eframe::egui::{self, Align2, Color32, FontId, Rect, Sense, Stroke, StrokeKind, pos2, vec2};

/// Most tiles drawn at one level; the rest are merged into one tile.
const MAX_TILES: usize = 150;

pub enum Hit {
    Open(usize),
    Select(usize),
    Trash(usize),
    Reveal(usize),
}

/// Squarified layout (Bruls, Huizing & van Wijk). `values` must be sorted
/// largest first and positive. Returns one rect per value.
pub fn squarify(values: &[f64], rect: Rect) -> Vec<Rect> {
    let mut out = vec![Rect::NOTHING; values.len()];
    let total: f64 = values.iter().sum();
    if values.is_empty() || total <= 0.0 || rect.area() <= 0.0 {
        return out;
    }
    let scale = rect.area() as f64 / total;
    let areas: Vec<f64> = values.iter().map(|v| v * scale).collect();
    let (mut x, mut y) = (rect.left() as f64, rect.top() as f64);
    let (mut w, mut h) = (rect.width() as f64, rect.height() as f64);

    let worst = |sum: f64, min: f64, max: f64, side: f64| {
        let s2 = sum * sum;
        let side2 = side * side;
        (side2 * max / s2).max(s2 / (side2 * min))
    };

    let mut i = 0;
    while i < areas.len() {
        let side = w.min(h).max(1e-9);
        let mut j = i + 1;
        let (mut sum, mut min, mut max) = (areas[i], areas[i], areas[i]);
        while j < areas.len() {
            let a = areas[j];
            let (ns, nmin, nmax) = (sum + a, min.min(a), max.max(a));
            if worst(ns, nmin, nmax, side) > worst(sum, min, max, side) {
                break;
            }
            sum = ns;
            min = nmin;
            max = nmax;
            j += 1;
        }
        // Lay the row along the short side.
        if w >= h {
            let strip = sum / h.max(1e-9);
            let mut yy = y;
            for k in i..j {
                let hh = areas[k] / strip;
                out[k] = Rect::from_min_size(pos2(x as f32, yy as f32), vec2(strip as f32, hh as f32));
                yy += hh;
            }
            x += strip;
            w -= strip;
        } else {
            let strip = sum / w.max(1e-9);
            let mut xx = x;
            for k in i..j {
                let ww = areas[k] / strip;
                out[k] = Rect::from_min_size(pos2(xx as f32, y as f32), vec2(ww as f32, strip as f32));
                xx += ww;
            }
            y += strip;
            h -= strip;
        }
        i = j;
    }
    out
}

fn tile_color(n: &Node) -> Color32 {
    theme::cat_color(n.dominant())
}

/// Blend `a` toward `b` by `t` (0..1).
fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

/// Entries of `node` to draw: (child index or None for "the rest", size).
/// Children are sorted largest first by the scanner, so this only looks
/// at the first `MAX_TILES` (cheap even for folders with 100k files).
fn items(node: &Node) -> Vec<(Option<usize>, u64)> {
    let nonzero = node.children.partition_point(|c| c.size > 0);
    if nonzero <= MAX_TILES {
        return (0..nonzero).map(|i| (Some(i), node.children[i].size)).collect();
    }
    let mut v: Vec<(Option<usize>, u64)> = (0..MAX_TILES - 1).map(|i| (Some(i), node.children[i].size)).collect();
    let rest = node.size.saturating_sub(v.iter().map(|x| x.1).sum());
    v.push((None, rest));
    v
}

/// Corner radius that stays a rounded rectangle on small tiles.
fn radius(r: Rect, max: f32) -> f32 {
    (r.width().min(r.height()) / 4.0).min(max)
}

fn label(painter: &egui::Painter, r: Rect, title: &str, sub: &str, fg: Color32) {
    if r.width() < 38.0 || r.height() < 18.0 {
        return;
    }
    let p = painter.with_clip_rect(r.shrink(2.0));
    let tl = r.left_top() + vec2(7.0, 5.0);
    p.text(tl, Align2::LEFT_TOP, title, FontId::proportional(13.0), fg);
    if r.height() > 36.0 && !sub.is_empty() {
        p.text(tl + vec2(0.0, 17.0), Align2::LEFT_TOP, sub, FontId::proportional(11.5), fg.gamma_multiply(0.85));
    }
}

/// Draws the treemap of `node` filling `height` and reports clicks.
/// `selected` holds every selected child index (Ctrl+click selects more).
pub fn show(ui: &mut egui::Ui, node: &Node, selected: &[usize], height: f32) -> Option<Hit> {
    let p = pal(ui);
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let list = items(node);
    if list.is_empty() {
        ui.painter().rect_filled(area, 10.0, p.track);
        ui.painter().text(area.center(), Align2::CENTER_CENTER, t!("Empty folder"), FontId::proportional(14.0), p.weak);
        return None;
    }
    let total = node.size.max(1) as f64;
    let rects = squarify(&list.iter().map(|x| x.1 as f64).collect::<Vec<_>>(), area);
    let mut hit = None;

    for ((idx, size), r) in list.iter().zip(&rects) {
        let r = r.shrink(1.5);
        if r.width() < 1.0 || r.height() < 1.0 {
            continue;
        }
        let pct = *size as f64 / total * 100.0;
        let Some(i) = *idx else {
            // "N smaller items" tile.
            ui.painter().rect_filled(r, radius(r, 6.0), p.track);
            let n = node.children.partition_point(|c| c.size > 0) - (MAX_TILES - 1);
            label(ui.painter(), r, &tf!("{n} smaller items"), &human(*size), p.weak);
            continue;
        };
        let c = &node.children[i];
        let base = tile_color(c);
        let nested = c.is_dir && !c.children.is_empty() && r.width() > 120.0 && r.height() > 80.0;

        if nested {
            // Folder frame in a muted tone, its contents tiled inside.
            let frame = mix(base, p.card, 0.55);
            ui.painter().rect_filled(r, radius(r, 7.0), frame);
            let fg = theme::text_on(frame);
            let head = Rect::from_min_max(r.min, pos2(r.right(), r.top() + 24.0));
            let hp = ui.painter().with_clip_rect(head.shrink2(vec2(6.0, 0.0)));
            hp.text(
                head.left_center() + vec2(8.0, 0.0),
                Align2::LEFT_CENTER,
                format!("{}  {}   {}", icons::FOLDER_SIMPLE, c.name, human(c.size)),
                FontId::proportional(13.0),
                fg,
            );
            let inner = Rect::from_min_max(pos2(r.left() + 3.0, head.bottom()), r.max - vec2(3.0, 3.0));
            let sub = items(c);
            let sub_rects = squarify(&sub.iter().map(|x| x.1 as f64).collect::<Vec<_>>(), inner);
            for ((sidx, ssize), sr) in sub.iter().zip(&sub_rects) {
                let sr = sr.shrink(1.0);
                if sr.width() < 1.0 || sr.height() < 1.0 {
                    continue;
                }
                let col = match sidx {
                    Some(k) => tile_color(&c.children[*k]),
                    None => p.track,
                };
                ui.painter().rect_filled(sr, radius(sr, 4.0), col);
                // Most nested tiles are too small for a label: check
                // before building its text.
                if let Some(k) = sidx
                    && sr.width() >= 38.0
                    && sr.height() >= 18.0
                {
                    let cc = &c.children[*k];
                    let name = if cc.is_dir { format!("{}  {}", icons::FOLDER_SIMPLE, cc.name) } else { cc.name.clone() };
                    label(ui.painter(), sr, &name, &human(*ssize), theme::text_on(col));
                }
            }
        } else {
            ui.painter().rect_filled(r, radius(r, 7.0), base);
            let name = if c.is_dir { format!("{}  {}", icons::FOLDER_SIMPLE, c.name) } else { c.name.clone() };
            label(ui.painter(), r, &name, &format!("{} · {pct:.1}%", human(*size)), theme::text_on(base));
        }

        let resp = ui.interact(r, ui.scope_id().with(("tile", i)), Sense::click());
        if selected.contains(&i) {
            ui.painter().rect_stroke(r, radius(r, 7.0), Stroke::new(2.5, p.accent), StrokeKind::Inside);
        } else if resp.hovered() {
            ui.painter().rect_stroke(r, radius(r, 7.0), Stroke::new(2.0, theme::text_on(base)), StrokeKind::Inside);
        }
        // Built only while hovered, not for every tile every frame.
        let resp = resp.on_hover_ui(|ui| {
            let kind = if c.is_dir {
                tf!("Folder · mostly {}", c.dominant().label().to_lowercase())
            } else {
                Category::of(&c.name).label().to_string()
            };
            ui.label(tf!("{}\n{} · {pct:.1}% of this folder\n{} file(s) · {}",
                c.name,
                human(c.size),
                c.files,
                format!("{kind}{}", if c.is_dir && !c.children.is_empty() { t!("\nClick to open · Ctrl+click to select") } else { t!("\nCtrl+click to select more") })
            ));
        });
        if resp.clicked() {
            hit = Some(if c.is_dir && !c.children.is_empty() { Hit::Open(i) } else { Hit::Select(i) });
        }
        resp.context_menu(|ui| {
            if c.is_dir && !c.children.is_empty() && ui.button(tf!("{}  Open", icons::FOLDER_SIMPLE)).clicked() {
                hit = Some(Hit::Open(i));
            }
            if ui.button(tf!("{}  Show in {}", icons::ARROW_SQUARE_OUT, crate::platform::file_manager_name())).clicked() {
                hit = Some(Hit::Reveal(i));
            }
            let many = selected.len() > 1 && selected.contains(&i);
            let label = if many { tf!("{}  Move {} items to trash…", icons::TRASH, selected.len()) } else { tf!("{}  Move to trash…", icons::TRASH) };
            if ui.button(label).clicked() {
                hit = Some(Hit::Trash(i));
            }
        });
    }
    hit
}

/// Coloured chips: bytes per file type in `node`, largest first.
pub fn legend(ui: &mut egui::Ui, node: &Node) {
    let p = pal(ui);
    let sizes = node.category_sizes();
    let total = node.size.max(1) as f64;
    let mut cats: Vec<Category> = Category::ALL.into_iter().filter(|c| sizes[c.index()] > 0).collect();
    cats.sort_by_key(|c| std::cmp::Reverse(sizes[c.index()]));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for c in cats {
            let (r, _) = ui.allocate_exact_size(vec2(11.0, 11.0), Sense::hover());
            ui.painter().rect_filled(r, 3.0, theme::cat_color(c));
            ui.label(egui::RichText::new(c.label()).small().color(p.text));
            ui.label(
                egui::RichText::new(format!(
                    "{} · {:.0}%",
                    human(sizes[c.index()]),
                    sizes[c.index()] as f64 / total * 100.0
                ))
                .small()
                .color(p.weak),
            );
            ui.add_space(12.0);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn squarify_fills_the_area_without_overlap() {
        let area = Rect::from_min_size(pos2(0.0, 0.0), vec2(600.0, 400.0));
        let vals = [500.0, 300.0, 120.0, 60.0, 15.0, 5.0];
        let rs = squarify(&vals, area);
        let total: f32 = rs.iter().map(|r| r.area()).sum();
        assert!((total - area.area()).abs() < 1.0, "{total}");
        for (i, a) in rs.iter().enumerate() {
            assert!(area.expand(0.01).contains_rect(*a), "{a:?}");
            for b in &rs[i + 1..] {
                assert!(a.intersect(*b).area() < 0.01 || !a.intersects(*b));
            }
            // Proportional area.
            let want = vals[i] as f32 / 1000.0 * area.area();
            assert!((a.area() - want).abs() < 1.0);
        }
        // Squarified: the biggest tile is not a sliver.
        assert!(rs[0].aspect_ratio() < 3.0 && rs[0].aspect_ratio() > 0.33);
    }
}
