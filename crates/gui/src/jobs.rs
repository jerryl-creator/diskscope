//! The job tray: every background job in one strip along the bottom of the
//! window, so a long scan keeps going (and stays visible) while you use
//! other pages.

use crate::theme::pal;
use eframe::egui::{self, RichText, Sense, vec2};

/// One running job, as the tray shows it.
pub struct Job<G> {
    pub icon: &'static str,
    pub label: String,
    /// 0..=1, or None when the job can't tell how far along it is.
    pub frac: Option<f32>,
    /// Where a click on the job goes.
    pub go: G,
}

impl<G> Job<G> {
    pub fn new(icon: &'static str, label: impl Into<String>, frac: Option<f64>, go: G) -> Self {
        Job { icon, label: label.into(), frac: frac.map(|f| f.clamp(0.0, 1.0) as f32), go }
    }
}

const BOX_W: f32 = 280.0;

/// Draws the tray; returns where to go when a job is clicked.
pub fn tray<G: Copy>(ui: &mut egui::Ui, jobs: &[Job<G>]) -> Option<G> {
    let p = pal(ui);
    let mut go = None;
    ui.horizontal(|ui| {
        ui.label(RichText::new(disksight_core::t!("Running")).small().strong().color(p.weak));
        ui.add_space(4.0);
        egui::ScrollArea::horizontal().auto_shrink([false, true]).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                for job in jobs {
                    let (rect, resp) = ui.allocate_exact_size(vec2(BOX_W, 38.0), Sense::click());
                    let painter = ui.painter_at(rect);
                    let fill = if resp.hovered() { p.track } else { p.card };
                    painter.rect(rect, 8.0, fill, egui::Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
                    let inner = rect.shrink2(vec2(10.0, 6.0));
                    painter.text(inner.left_top() + vec2(0.0, 7.0), egui::Align2::LEFT_CENTER, job.icon, egui::FontId::proportional(15.0), p.accent);
                    let pct = job.frac.map(|f| format!("{:.0}%", f * 100.0)).unwrap_or_default();
                    let pct_w = if pct.is_empty() { 0.0 } else { 40.0 };
                    let text_rect = egui::Rect::from_min_max(inner.left_top() + vec2(22.0, 0.0), egui::pos2(inner.right() - pct_w, inner.top() + 15.0));
                    let galley = painter.layout(job.label.clone(), egui::FontId::proportional(12.5), p.text, f32::INFINITY);
                    let galley = if galley.size().x > text_rect.width() {
                        let mut job_text = egui::text::LayoutJob::simple_singleline(job.label.clone(), egui::FontId::proportional(12.5), p.text);
                        job_text.wrap = egui::text::TextWrapping::truncate_at_width(text_rect.width());
                        painter.layout_job(job_text)
                    } else {
                        galley
                    };
                    painter.galley(egui::pos2(text_rect.left(), text_rect.center().y - galley.size().y / 2.0), galley, p.text);
                    if !pct.is_empty() {
                        painter.text(egui::pos2(inner.right(), inner.top() + 7.0), egui::Align2::RIGHT_CENTER, pct, egui::FontId::proportional(12.0), p.weak);
                    }
                    // Progress bar; a sliding stripe when the size is unknown.
                    let bar = egui::Rect::from_min_size(egui::pos2(inner.left(), inner.bottom() - 4.0), vec2(inner.width(), 4.0));
                    painter.rect_filled(bar, 2.0, p.track);
                    match job.frac {
                        Some(f) => {
                            let w = (bar.width() * f).max(4.0);
                            painter.rect_filled(egui::Rect::from_min_size(bar.min, vec2(w, bar.height())), 2.0, p.accent);
                        }
                        None => {
                            let t = ui.input(|i| i.time) as f32;
                            let seg = bar.width() * 0.25;
                            let x = (t * 0.6).fract() * (bar.width() + seg) - seg;
                            let r = egui::Rect::from_min_size(egui::pos2(bar.left() + x.max(0.0), bar.top()), vec2((seg + x.min(0.0)).min(bar.right() - bar.left() - x.max(0.0)), bar.height()));
                            painter.rect_filled(r, 2.0, p.accent);
                        }
                    }
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(&job.label).clicked() {
                        go = Some(job.go);
                    }
                }
            });
        });
    });
    go
}
