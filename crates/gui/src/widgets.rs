//! Custom painted widgets: the disk-layout bar and the capacity ring.

use crate::theme::{self, pal};
use diskscope_core::drives::Disk;
use diskscope_core::partition::Table;
use diskscope_core::units::human;
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, pos2, vec2};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    None,
    New,
    Changed,
}

/// One segment of a disk: a partition (`color` set) or free space.
pub struct Seg {
    pub start: u64,
    pub len: u64,
    pub color: Option<Color32>,
    pub label: String,
    pub tip: String,
    pub mark: Mark,
}

/// Segments for a disk from the drive listing (no admin needed).
pub fn segs_from_disk(d: &Disk) -> Vec<Seg> {
    let mut segs: Vec<Seg> = d
        .partitions
        .iter()
        .map(|p| {
            let fs = p.fs.clone().unwrap_or_default();
            let mount = p.mount.clone().unwrap_or_default();
            Seg {
                start: p.start,
                len: p.size,
                color: Some(if fs.is_empty() { Color32::from_rgb(0x64, 0x74, 0x8b) } else { theme::part_color(&fs) }),
                label: if mount.is_empty() || mount == "[swap]" { fs.clone() } else { mount.clone() },
                tip: format!(
                    "{}\n{} · {}{}",
                    p.name,
                    if fs.is_empty() { "unknown filesystem" } else { &fs },
                    human(p.size),
                    if mount.is_empty() { String::new() } else { format!("\nmounted at {mount}") }
                ),
                mark: Mark::None,
            }
        })
        .collect();
    // Hide alignment gaps: only show free space of at least 0.5% / 16 MiB.
    fill_gaps(&mut segs, d.size, (d.size / 200).max(16 << 20));
    segs
}

/// Segments for an edited partition table, marking new / changed ones.
pub fn segs_from_table(t: &Table, original: &Table) -> Vec<Seg> {
    let ss = t.sector;
    let mut segs: Vec<Seg> = t
        .entries
        .iter()
        .map(|e| {
            let label = e.ptype.label();
            let mark = match original.entry(e.number) {
                None => Mark::New,
                Some(o) if o != e => Mark::Changed,
                _ => Mark::None,
            };
            Seg {
                start: e.start * ss,
                len: e.sectors() * ss,
                color: Some(theme::part_color(&label)),
                label: format!("#{}", e.number),
                tip: format!(
                    "#{} {}{}\n{} · sectors {}–{}",
                    e.number,
                    label,
                    if e.name.is_empty() { String::new() } else { format!(" \"{}\"", e.name) },
                    human(e.sectors() * ss),
                    e.start,
                    e.end
                ),
                mark,
            }
        })
        .collect();
    // Free space exactly as the editor sees it (usable, 1 MiB aligned).
    segs.extend(t.free().into_iter().map(|f| Seg {
        start: f.start * ss,
        len: f.sectors() * ss,
        color: None,
        label: String::new(),
        tip: format!("Free space · {}", human(f.sectors() * ss)),
        mark: Mark::None,
    }));
    segs.sort_by_key(|s| s.start);
    segs
}

/// Adds free-space segments for gaps of at least `min` bytes.
pub fn fill_gaps(segs: &mut Vec<Seg>, total: u64, min: u64) {
    segs.sort_by_key(|s| s.start);
    let mut out = Vec::new();
    let mut cursor = 0u64;
    let free = |a: u64, b: u64| Seg {
        start: a,
        len: b - a,
        color: None,
        label: String::new(),
        tip: format!("Free space · {}", human(b - a)),
        mark: Mark::None,
    };
    for s in segs.drain(..) {
        if s.start > cursor + min {
            out.push(free(cursor, s.start));
        }
        cursor = cursor.max(s.start + s.len);
        out.push(s);
    }
    if total > cursor + min {
        out.push(free(cursor, total));
    }
    *segs = out;
}

/// Horizontal disk map. Tiny segments get a minimum width so they stay
/// visible; hovering shows details.
pub fn layout_bar(ui: &mut egui::Ui, segs: &[Seg], height: f32) {
    let p = pal(ui);
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    if segs.is_empty() {
        ui.painter().rect_filled(rect, 6.0, p.track);
        return;
    }
    let gap = 3.0;
    let usable = (width - gap * (segs.len() as f32 - 1.0)).max(1.0);
    let total: f64 = segs.iter().map(|s| s.len as f64).sum::<f64>().max(1.0);
    let min_w = 14.0f32.min(usable / segs.len() as f32);
    let raw: Vec<f32> = segs.iter().map(|s| (s.len as f64 / total) as f32 * usable).collect();
    let small: f32 = raw.iter().filter(|w| **w < min_w).count() as f32 * min_w;
    let big: f32 = raw.iter().filter(|w| **w >= min_w).sum();
    let scale = if big > 0.0 { ((usable - small) / big).max(0.0) } else { 1.0 };
    let widths: Vec<f32> = raw.iter().map(|w| if *w < min_w { min_w } else { w * scale }).collect();

    let mut x = rect.left();
    for (i, (s, w)) in segs.iter().zip(&widths).enumerate() {
        let r = Rect::from_min_size(pos2(x, rect.top()), vec2(*w, height));
        let painter = ui.painter();
        match s.color {
            Some(c) => {
                painter.rect_filled(r, 6.0, c);
            }
            None => {
                painter.rect_filled(r, 6.0, p.track);
                hatch(painter, r, p.border);
            }
        }
        match s.mark {
            Mark::New => dashed_rect(painter, r.shrink(1.0), Stroke::new(2.0, p.text)),
            Mark::Changed => {
                painter.rect_stroke(r.shrink(1.0), 6.0, Stroke::new(2.0, theme::YELLOW), egui::StrokeKind::Inside);
            }
            Mark::None => {}
        }
        if s.color.is_some() && !s.label.is_empty() {
            let font = FontId::proportional(12.0);
            let galley = painter.layout_no_wrap(s.label.clone(), font.clone(), Color32::WHITE);
            if galley.size().x + 10.0 < *w {
                painter.text(r.center(), Align2::CENTER_CENTER, &s.label, font, Color32::WHITE);
            }
        }
        ui.interact(r, ui.scope_id().with(("seg", i, s.start)), Sense::hover())
            .on_hover_text(&s.tip);
        x += w + gap;
    }
}

fn hatch(painter: &egui::Painter, r: Rect, color: Color32) {
    let painter = painter.with_clip_rect(r.shrink(1.0));
    let step = 7.0;
    let mut x = r.left() - r.height();
    while x < r.right() {
        painter.line_segment([pos2(x, r.bottom()), pos2(x + r.height(), r.top())], Stroke::new(1.0, color));
        x += step;
    }
}

fn dashed_rect(painter: &egui::Painter, r: Rect, stroke: Stroke) {
    let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
    painter.extend(Shape::dashed_line(&pts, stroke, 5.0, 3.0));
}

/// Capacity ring: `frac` filled, with a big centre label and a caption.
pub fn ring(ui: &mut egui::Ui, frac: Option<f32>, size: f32, color: Color32, center: &str, caption: &str) {
    let p = pal(ui);
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    let painter = ui.painter();
    let c = rect.center();
    let radius = size / 2.0 - 6.0;
    let width = 9.0;
    painter.circle_stroke(c, radius, Stroke::new(width, p.track));
    if let Some(f) = frac {
        let f = f.clamp(0.0, 1.0);
        if f > 0.0 {
            let n = (64.0 * f).ceil().max(2.0) as usize;
            let start = -std::f32::consts::FRAC_PI_2;
            let pts: Vec<Pos2> = (0..=n)
                .map(|i| {
                    let a = start + std::f32::consts::TAU * f * i as f32 / n as f32;
                    c + vec2(a.cos(), a.sin()) * radius
                })
                .collect();
            painter.add(Shape::line(pts, Stroke::new(width, color)));
        }
    }
    painter.text(c - vec2(0.0, 7.0), Align2::CENTER_CENTER, center, FontId::proportional(size * 0.2), p.text);
    painter.text(c + vec2(0.0, size * 0.14), Align2::CENTER_CENTER, caption, FontId::proportional(11.0), p.weak);
}

/// Green → yellow → red by how full something is.
pub fn fill_color(frac: f32, accent: Color32) -> Color32 {
    if frac > 0.95 {
        theme::RED
    } else if frac > 0.85 {
        theme::YELLOW
    } else {
        accent
    }
}

/// A row of pill-shaped choices; returns true when the choice changed.
pub fn segmented<T: PartialEq + Copy>(ui: &mut egui::Ui, current: &mut T, items: &[(T, &str, &str)]) -> bool {
    let p = pal(ui);
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for (value, icon, label) in items {
            let selected = *current == *value;
            let text = egui::RichText::new(format!("{icon}  {label}")).color(if selected { p.accent } else { p.text });
            let b = egui::Button::new(text)
                .fill(if selected { p.accent_soft } else { Color32::TRANSPARENT })
                .stroke(Stroke::new(1.0, if selected { p.accent.gamma_multiply(0.5) } else { p.border }))
                .corner_radius(16);
            if ui.add(b).clicked() && !selected {
                *current = *value;
                changed = true;
            }
        }
    });
    changed
}
