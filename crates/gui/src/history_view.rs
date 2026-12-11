//! Health tab → History: trend alerts and a chart of one value over time.

use diskscope_core::{t, tf};
use crate::icons;
use crate::theme::{GREEN, RED, YELLOW, card, pal};
use diskscope_core::drives::Disk;
use diskscope_core::history::{self, Alert, Metric, Sample};
use diskscope_core::smart::Status;
use eframe::egui::{self, Align2, Color32, FontId, RichText, Sense, Stroke, pos2, vec2};
use std::path::PathBuf;
use std::time::SystemTime;

/// Readings of one drive, with the file's modification time.
type Cached = (PathBuf, Option<SystemTime>, Vec<Sample>, Vec<Alert>);

#[derive(Default)]
pub struct HistoryUi {
    metric: Option<Metric>,
    cache: Option<Cached>,
    /// Whether the background check is set up (asking Windows costs a
    /// process start, so it is checked once and after each change).
    auto: Option<bool>,
    /// Result of the last turn on / off.
    auto_msg: Option<(bool, String)>,
}

impl HistoryUi {
    /// Readings and alerts of `disk`, re-read when its file changes.
    pub fn data(&mut self, disk: &Disk) -> (&[Sample], &[Alert]) {
        let path = history::path_for(disk);
        let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        let stale = !matches!(&self.cache, Some((p, m, _, _)) if *p == path && *m == mtime);
        if stale {
            let samples = history::load(&path);
            let alerts = history::alerts(&samples);
            if self.cache.as_ref().is_none_or(|c| c.0 != path) {
                self.metric = None;
            }
            self.cache = Some((path, mtime, samples, alerts));
        }
        let c = self.cache.as_ref().unwrap();
        (&c.2, &c.3)
    }
}

pub fn level_style(level: Status) -> (Color32, &'static str) {
    match level {
        Status::Good => (GREEN, icons::SHIELD_CHECK),
        Status::Warning => (YELLOW, icons::WARNING),
        Status::Failing => (RED, icons::X_CIRCLE),
    }
}

fn day(t: u64) -> String {
    diskscope_core::report::utc(t).split(' ').next().unwrap_or_default().to_string()
}

pub fn view(ui: &mut egui::Ui, st: &mut HistoryUi, disk: &Disk) {
    let p = pal(ui);
    let (samples, alerts) = st.data(disk);
    let (samples, alerts) = (samples.to_vec(), alerts.to_vec());
    card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(icons::CHART_LINE_UP).size(20.0).color(p.accent));
            ui.label(RichText::new(history::summary(&samples)).strong());
        });
        ui.label(
            RichText::new(t!("A reading is saved each time health is read here, at most once an hour unless something changed. Reading SMART needs administrator rights."))
                .small()
                .color(p.weak),
        );
        ui.add_space(6.0);
        if samples.len() >= 2 && alerts.is_empty() {
            ui.label(RichText::new(tf!("{}  No worrying trends: error counters are flat.", icons::SHIELD_CHECK)).color(GREEN));
        }
        for a in &alerts {
            let (c, icon) = level_style(a.level);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(icon).color(c));
                ui.label(RichText::new(&a.text).color(c));
            });
        }
    });
    ui.add_space(12.0);
    auto_card(ui, st);
    if samples.is_empty() {
        return;
    }
    ui.add_space(12.0);
    let metrics = Metric::available(&samples);
    // Start on what an alert is about, else temperature.
    let mut metric = st.metric.filter(|m| metrics.contains(m)).unwrap_or_else(|| {
        metrics
            .iter()
            .copied()
            .find(|m| alerts.iter().any(|a| a.text.starts_with(m.label())))
            .or_else(|| metrics.first().copied())
            .unwrap_or(Metric::Temperature)
    });
    card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(t!("Show")).color(p.weak));
            egui::ComboBox::from_id_salt("history-metric").selected_text(metric.label()).width(220.0).show_ui(ui, |ui| {
                for m in &metrics {
                    ui.selectable_value(&mut metric, *m, m.label());
                }
            });
        });
        st.metric = Some(metric);
        ui.add_space(8.0);
        chart(ui, &history::series(&samples, metric), metric);
    });
    ui.add_space(12.0);
    card(ui, |ui| {
        ui.label(RichText::new(t!("Latest readings")).strong());
        // The charted value gets its own column unless it is already one.
        let extra = metric != Metric::Temperature;
        egui::Grid::new("history-rows").striped(true).num_columns(5).spacing([24.0, 6.0]).show(ui, |ui| {
            for h in [t!("When (UTC)"), t!("Status"), t!("Temperature"), t!("Power-on hours")] {
                ui.label(RichText::new(h).color(p.weak));
            }
            if extra {
                ui.label(RichText::new(metric.label()).color(p.weak));
            }
            ui.end_row();
            for s in samples.iter().rev().take(8) {
                let (c, _) = level_style(s.status);
                ui.label(diskscope_core::report::utc(s.t));
                ui.colored_label(c, s.status.text());
                ui.label(s.temp.map_or("-".into(), |t| format!("{t} °C")));
                ui.label(s.hours.map_or("-".into(), |h| h.to_string()));
                if extra {
                    ui.label(metric.value(s).map_or("-".into(), |v| metric.format(v)));
                }
                ui.end_row();
            }
        });
    });
}

/// A line chart of `pts` (time, value) with the range and dates labelled.
fn chart(ui: &mut egui::Ui, pts: &[(u64, f64)], metric: Metric) {
    let p = pal(ui);
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 220.0), Sense::hover());
    let painter = ui.painter_at(rect);
    let plot = egui::Rect::from_min_max(rect.min + vec2(64.0, 10.0), rect.max - vec2(12.0, 26.0));
    painter.rect_filled(plot, 6.0, p.bg);
    let Some((&(t0, _), &(t1, _))) = pts.first().zip(pts.last()) else {
        painter.text(plot.center(), Align2::CENTER_CENTER, t!("No values for this yet"), FontId::proportional(13.0), p.weak);
        return;
    };
    let (mut lo, mut hi) = pts.iter().fold((f64::MAX, f64::MIN), |(a, b), (_, v)| (a.min(*v), b.max(*v)));
    if matches!(metric, Metric::Counter(_)) {
        lo = lo.min(0.0);
    }
    if hi - lo < 1e-9 {
        hi = lo + 1.0;
        if lo > 0.0 {
            lo -= 1.0;
        }
    }
    let pad = (hi - lo) * 0.08;
    // Counters, wear and sizes are never negative: keep the axis at 0 or above.
    let (lo, hi) = (if lo >= 0.0 { (lo - pad).max(0.0) } else { lo - pad }, hi + pad);
    let x = |t: u64| {
        if t1 == t0 { plot.center().x } else { plot.left() + (t - t0) as f32 / (t1 - t0) as f32 * plot.width() }
    };
    let y = |v: f64| plot.bottom() - ((v - lo) / (hi - lo)) as f32 * plot.height();
    // Grid: three lines with values.
    for k in 0..=2 {
        let v = lo + (hi - lo) * k as f64 / 2.0;
        let yy = y(v);
        painter.line_segment([pos2(plot.left(), yy), pos2(plot.right(), yy)], Stroke::new(1.0, p.border));
        painter.text(pos2(plot.left() - 8.0, yy), Align2::RIGHT_CENTER, metric.format(v), FontId::proportional(11.0), p.weak);
    }
    painter.text(pos2(plot.left(), plot.bottom() + 6.0), Align2::LEFT_TOP, day(t0), FontId::proportional(11.0), p.weak);
    if t1 != t0 {
        painter.text(pos2(plot.right(), plot.bottom() + 6.0), Align2::RIGHT_TOP, day(t1), FontId::proportional(11.0), p.weak);
    }
    let line: Vec<egui::Pos2> = pts.iter().map(|(t, v)| pos2(x(*t), y(*v))).collect();
    painter.add(egui::Shape::line(line.clone(), Stroke::new(2.0, p.accent)));
    if line.len() <= 60 {
        for q in &line {
            painter.circle_filled(*q, 3.0, p.accent);
        }
    }
    // Hover: the nearest reading.
    if let Some(hp) = resp.hover_pos()
        && let Some((i, q)) = line.iter().enumerate().min_by(|a, b| (a.1.x - hp.x).abs().total_cmp(&(b.1.x - hp.x).abs()))
    {
        painter.line_segment([pos2(q.x, plot.top()), pos2(q.x, plot.bottom())], Stroke::new(1.0, p.weak));
        painter.circle_stroke(*q, 5.0, Stroke::new(2.0, p.text));
        let (t, v) = pts[i];
        let label = format!("{}  ·  {}", metric.format(v), diskscope_core::report::utc(t));
        let anchor = if q.x > plot.center().x { Align2::RIGHT_BOTTOM } else { Align2::LEFT_BOTTOM };
        let at = q.to_vec2() + vec2(if q.x > plot.center().x { -8.0 } else { 8.0 }, -8.0);
        painter.text(at.to_pos2(), anchor, label, FontId::proportional(12.0), p.text);
    }
}

/// "Automatic checks": a daily background SMART read with notifications.
fn auto_card(ui: &mut egui::Ui, st: &mut HistoryUi) {
    use diskscope_core::autocheck;
    let p = pal(ui);
    let on = *st.auto.get_or_insert_with(autocheck::installed);
    card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(icons::CLOCK_COUNTER_CLOCKWISE).size(18.0).color(if on { GREEN } else { p.weak }));
            ui.label(RichText::new(t!("Automatic checks")).strong());
        });
        ui.label(RichText::new(autocheck::describe()).color(p.weak));
        ui.add_space(4.0);
        if diskscope_core::is_elevated() == Some(true) {
            let label = if on { t!("Turn off") } else { t!("Turn on daily checks") };
            if ui.button(label).clicked() {
                let r = if on { autocheck::remove() } else { autocheck::install() };
                st.auto_msg = Some(match r {
                    Ok(()) => (true, if on { t!("Daily checks turned off.").into() } else { t!("Daily checks turned on.").into() }),
                    Err(e) => (false, e.to_string()),
                });
                st.auto = None;
            }
        } else {
            ui.label(RichText::new(t!("Turning this on or off needs administrator rights.")).small().color(p.weak));
            crate::elevation::button(ui);
        }
        if let Some((ok, m)) = &st.auto_msg {
            ui.label(RichText::new(m).color(if *ok { GREEN } else { YELLOW }));
        }
    });
}

