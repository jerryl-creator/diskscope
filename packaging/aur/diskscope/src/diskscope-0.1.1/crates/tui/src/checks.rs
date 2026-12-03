//! Tests tab modes besides the surface scan: speed test (b) and
//! free-space fill & verify (v). Both write only their own test files.

use diskscope_core::bench::{self, Bench};
use diskscope_core::drives::Disk;
use diskscope_core::report::Extra;
use diskscope_core::smart::Health;
use diskscope_core::units::{self, human};
use diskscope_core::verify::{self, Cell, Verify};
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Gauge, Paragraph, Wrap};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;

const ACCENT: Color = Color::Cyan;
const DIM: Style = Style::new().fg(Color::DarkGray);
const SIZES: [(&str, u64); 4] = [("256M", 256 << 20), ("1G", 1 << 30), ("4G", 4 << 30), ("16G", 16 << 30)];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Surface,
    Speed,
    Verify,
}

pub struct Checks {
    pub mode: Mode,
    vol: usize,
    size: usize,
    /// Typing the fill amount.
    pub typing: bool,
    amount: String,
    buf: String,
    /// Dry run waiting for a second ⏎.
    bench_plan: Option<bench::Plan>,
    verify_plan: Option<verify::Plan>,
    bench: Option<Arc<Bench>>,
    verify: Option<Arc<Verify>>,
}

impl Default for Checks {
    fn default() -> Self {
        Checks { mode: Mode::Surface, vol: 0, size: 1, typing: false, amount: String::new(), buf: String::new(), bench_plan: None, verify_plan: None, bench: None, verify: None }
    }
}

/// (label, mount path, disk name): removable first, system last, no boot partitions.
fn volumes(disks: &[Disk]) -> Vec<(String, PathBuf, String)> {
    let mut v = Vec::new();
    for d in disks {
        for p in &d.partitions {
            let Some(m) = p.mount.clone().filter(|m| m != "[swap]" && !m.starts_with("/boot") && m != "/efi") else { continue };
            let free = p.fs_free.map_or(String::new(), |f| format!(", {} free", human(f)));
            let key = (!d.removable, d.is_system, std::cmp::Reverse(p.fs_free.unwrap_or(0)));
            v.push((key, (format!("{m}  ({}{}{free})", if d.removable { "removable, " } else { "" }, d.model), verify::test_dir_for(std::path::Path::new(&m)), d.name.clone())));
        }
    }
    v.sort_by_key(|x| x.0);
    v.into_iter().map(|x| x.1).collect()
}

impl Checks {
    pub fn stop_all(&self) {
        if let Some(b) = &self.bench {
            b.stop();
        }
        if let Some(v) = &self.verify {
            v.stop();
        }
    }

    pub fn extras(&self) -> Vec<Extra> {
        let mut out = Vec::new();
        if let Some(b) = self.bench.as_ref().filter(|b| b.is_finished() && !b.rows.lock().unwrap().is_empty()) {
            out.push(Extra { title: "Speed test".into(), lines: b.summary() });
        }
        if let Some(v) = self.verify.as_ref().filter(|v| v.is_finished()) {
            out.push(Extra { title: "Fill & verify".into(), lines: vec![v.plan.dir.display().to_string(), v.verdict().text] });
        }
        out
    }

    fn running(&self) -> bool {
        self.bench.as_ref().is_some_and(|b| !b.is_finished()) || self.verify.as_ref().is_some_and(|v| !v.is_finished())
    }

    pub fn hints(&self) -> &'static [(&'static str, &'static str)] {
        if self.typing {
            return &[("⏎", "ok"), ("Esc", "cancel")];
        }
        match self.mode {
            Mode::Surface => &[("←→", "disk"), ("⏎", "start"), ("x", "stop"), ("b", "speed"), ("v", "fill & verify")],
            Mode::Speed => &[("↑↓", "drive"), ("z", "size"), ("⏎", "check / start"), ("x", "stop"), ("s", "surface"), ("v", "verify")],
            Mode::Verify => &[("↑↓", "drive"), ("a", "amount"), ("⏎", "check / start"), ("x", "stop"), ("s", "surface"), ("b", "speed")],
        }
    }

    /// Keys in speed / verify mode.
    pub fn key(&mut self, k: KeyEvent, disks: &[Disk], health: &HashMap<String, Result<Health, String>>) {
        if self.typing {
            match k.code {
                KeyCode::Esc => self.typing = false,
                KeyCode::Enter => {
                    self.typing = false;
                    self.amount = self.buf.trim().to_string();
                    self.verify_plan = None;
                }
                KeyCode::Backspace => {
                    self.buf.pop();
                }
                KeyCode::Char(c) => self.buf.push(c),
                _ => {}
            }
            return;
        }
        let vols = volumes(disks);
        let running = self.running();
        match k.code {
            KeyCode::Up | KeyCode::Char('k') if !running => {
                self.vol = self.vol.saturating_sub(1);
                self.bench_plan = None;
                self.verify_plan = None;
            }
            KeyCode::Down | KeyCode::Char('j') if !running => {
                self.vol = (self.vol + 1).min(vols.len().saturating_sub(1));
                self.bench_plan = None;
                self.verify_plan = None;
            }
            KeyCode::Char('z') if !running && self.mode == Mode::Speed => {
                self.size = (self.size + 1) % SIZES.len();
                self.bench_plan = None;
            }
            KeyCode::Char('a') if !running && self.mode == Mode::Verify => {
                self.buf = self.amount.clone();
                self.typing = true;
            }
            KeyCode::Char('x') | KeyCode::Esc => {
                self.stop_all();
                self.bench_plan = None;
                self.verify_plan = None;
            }
            KeyCode::Enter if !running => {
                let Some((_, dir, disk)) = vols.get(self.vol).cloned() else { return };
                match self.mode {
                    Mode::Speed => match self.bench_plan.take() {
                        Some(p) if p.ok() => self.bench = Some(bench::start(p)),
                        _ => self.bench_plan = Some(bench::plan(&dir, SIZES[self.size].1)),
                    },
                    Mode::Verify => match self.verify_plan.take() {
                        Some(p) if p.ok() => self.verify = Some(verify::start(p, false)),
                        _ => {
                            let amount = if self.amount.is_empty() { None } else { units::parse(&self.amount) };
                            let status = health.get(&disk).and_then(|h| h.as_ref().ok()).map(|h| h.status);
                            self.verify_plan = Some(verify::plan(&dir, amount, disks, status));
                        }
                    },
                    Mode::Surface => {}
                }
            }
            _ => {}
        }
    }

    pub fn draw(&self, f: &mut Frame, area: Rect, disks: &[Disk]) {
        let vols = volumes(disks);
        let mut out: Vec<Line> = Vec::new();
        let title = match self.mode {
            Mode::Speed => "Speed test: a temporary test file is written and read back uncached, then deleted.",
            _ => "Fill & verify: fills free space with test files and checks every byte back. Finds fake-capacity sticks. Existing files untouched; test files deleted after.",
        };
        out.push(Line::styled(title, DIM));
        out.push(Line::raw(""));
        out.push(Line::from("Drive (↑↓):").bold());
        if vols.is_empty() {
            out.push(Line::raw("  no mounted drive"));
        }
        for (i, (l, _, _)) in vols.iter().enumerate() {
            let sel = i == self.vol;
            out.push(Line::from(vec![Span::raw(if sel { " ▸ " } else { "   " }), if sel { Span::from(l.clone()).fg(ACCENT) } else { Span::raw(l.clone()) }]));
        }
        out.push(Line::raw(""));
        match self.mode {
            Mode::Speed => {
                out.push(Line::from(vec![Span::from("Test file size (z): ").bold(), Span::raw(SIZES[self.size].0)]));
                if let Some(p) = &self.bench_plan {
                    plan_lines(&mut out, &p.describe(), p.ok());
                }
                if let Some(b) = &self.bench {
                    out.push(Line::raw(""));
                    out.push(Line::from(b.phase()).bold());
                    if let Some(e) = b.error.lock().unwrap().clone() {
                        out.push(Line::from(format!("Test failed: {e}")).fg(Color::Red));
                    }
                    let rows = b.rows.lock().unwrap().clone();
                    let max = rows.iter().map(|r| r.speed).fold(1.0, f64::max);
                    for r in rows {
                        let w = (30.0 * r.speed / max).round() as usize;
                        let extra = r.iops.map_or(String::new(), |i| format!("  {i:.0} IOPS"));
                        out.push(Line::from(vec![
                            Span::raw(format!("  {:<27}", r.name)),
                            Span::from("█".repeat(w.max(1))).fg(if r.name.contains("write") { Color::Yellow } else { ACCENT }),
                            Span::raw(format!(" {}/s{extra}", human(r.speed as u64))),
                        ]));
                    }
                    if b.is_finished() && !b.uncached.load(Relaxed) {
                        out.push(Line::from("! This filesystem does not allow bypassing the cache: read results may be too high.").fg(Color::Yellow));
                    }
                }
            }
            _ => {
                out.push(Line::from(vec![
                    Span::from("Amount (a): ").bold(),
                    Span::raw(if self.typing { format!("{}▏", self.buf) } else if self.amount.is_empty() { "all free space".into() } else { self.amount.clone() }),
                ]));
                if let Some(p) = &self.verify_plan {
                    plan_lines(&mut out, &p.describe(), p.ok());
                }
                if let Some(v) = &self.verify {
                    out.push(Line::raw(""));
                    out.push(Line::from(format!("{} · {} written · {} checked", v.phase(), human(v.written.load(Relaxed)), human(v.checked.load(Relaxed)))).bold());
                    if let Some(e) = v.error.lock().unwrap().clone() {
                        out.push(Line::from(e).fg(Color::Yellow));
                    }
                    let w = area.width.saturating_sub(4).max(10) as usize;
                    let n = v.map.len();
                    let per = n.div_ceil(w * 2).max(1);
                    for row in 0..2 {
                        let spans: Vec<Span> = (0..w)
                            .filter(|c| (row * w + c) * per < n)
                            .map(|c| {
                                let a = (row * w + c) * per;
                                let col = match v.worst(a, a + per) {
                                    Cell::Pending => Color::DarkGray,
                                    Cell::Written => Color::Blue,
                                    Cell::Ok => Color::Green,
                                    _ => Color::Red,
                                };
                                Span::from("█").fg(col)
                            })
                            .collect();
                        out.push(Line::from(spans));
                    }
                    if v.is_finished() {
                        let verdict = v.verdict();
                        let c = if verdict.text.starts_with("PASSED") { Color::Green } else if verdict.text.starts_with("Stopped") { Color::Yellow } else { Color::Red };
                        out.push(Line::from(verdict.text).fg(c).bold());
                    }
                }
            }
        }
        let gauge = self
            .bench
            .as_ref()
            .filter(|b| self.mode == Mode::Speed && !b.is_finished())
            .map(|b| b.fraction())
            .or_else(|| self.verify.as_ref().filter(|v| self.mode == Mode::Verify && !v.is_finished()).map(|v| v.fraction()));
        let body = if let Some(fr) = gauge {
            let [g, rest] = Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(area);
            f.render_widget(Gauge::default().ratio(fr as f64).gauge_style(Style::new().fg(ACCENT)), g);
            rest
        } else {
            area
        };
        f.render_widget(Paragraph::new(out).wrap(Wrap { trim: false }), body);
    }
}

fn plan_lines(out: &mut Vec<Line<'static>>, text: &str, ok: bool) {
    out.push(Line::raw(""));
    for l in text.lines() {
        out.push(if l.starts_with('✗') {
            Line::from(l.to_string()).fg(Color::Red)
        } else if l.starts_with('!') {
            Line::from(l.to_string()).fg(Color::Yellow)
        } else {
            Line::raw(l.to_string())
        });
    }
    out.push(Line::from(if ok { "Press ⏎ again to start." } else { "Fix the problems above first." }).fg(ACCENT));
}
