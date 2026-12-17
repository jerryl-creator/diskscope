//! Drawing. Minimal palette: default text, one accent, dim for secondary,
//! green / yellow / red only for status.

use crate::app::{App, Modal, Tab};
use disksight_core::surface::Cell;
use disksight_core::units::human;
use disksight_core::{history, smart, surface};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Gauge, Paragraph, Wrap};
use std::sync::atomic::Ordering::Relaxed;

const ACCENT: Color = Color::Cyan;
const DIM: Style = Style::new().fg(Color::DarkGray);

pub fn draw(f: &mut Frame, app: &App) {
    let [head, body, foot] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .areas(f.area());

    draw_header(f, head, app);
    let body = body.inner(ratatui::layout::Margin::new(1, 0));
    match app.tab {
        Tab::Usage => draw_usage(f, body, app),
        Tab::Drives => draw_drives(f, body, app),
        Tab::Health => draw_health(f, body, app),
        Tab::Surface if app.checks.mode != crate::checks::Mode::Surface => app.checks.draw(f, body, &app.disks),
        Tab::Surface => draw_surface(f, body, app),
        Tab::Partitions => draw_partitions(f, body, app),
        Tab::Recovery => app.rescue.borrow_mut().draw(f, body, &app.disks, app.disk_sel, &app.health),
    }
    draw_footer(f, foot, app);

    match &app.modal {
        Some(Modal::Help) => draw_help(f),
        Some(Modal::Trash { plan, .. }) => {
            let hint = if plan.ok() { "y  move to trash    n / Esc  cancel" } else { "Esc  close" };
            dialog(f, "Move to trash?", &plan.describe(), hint, !plan.ok());
        }
        Some(Modal::Prealloc(form)) => draw_prealloc(f, form),
        None if app.tab == Tab::Partitions => draw_parts_dialog(f, app),
        None => {}
    }
}

fn draw_header(f: &mut Frame, area: Rect, app: &App) {
    let mut spans = vec![Span::from(" DiskSight ").bold().fg(ACCENT), Span::raw("  ")];
    for (i, t) in Tab::ALL.iter().enumerate() {
        let label = format!(" {} {} ", i + 1, t.title());
        spans.push(if *t == app.tab {
            Span::from(label).reversed()
        } else {
            Span::styled(label, DIM)
        });
        spans.push(Span::raw(" "));
    }
    let who = match disksight_core::is_elevated() {
        Some(true) => Line::from(Span::from("root ").fg(Color::Yellow)),
        Some(false) if disksight_core::elevate::available() => {
            Line::from(vec![Span::styled("user · ", DIM), Span::from("!").fg(ACCENT).bold(), Span::styled(" admin ", DIM)])
        }
        Some(false) => Line::from(Span::styled("user ", DIM)),
        None => Line::raw(""),
    };
    let [l, r] = Layout::horizontal([Constraint::Min(0), Constraint::Length(15)]).areas(area);
    f.render_widget(Paragraph::new(Line::from(spans)), l);
    f.render_widget(Paragraph::new(who).right_aligned(), r);
}

fn draw_footer(f: &mut Frame, area: Rect, app: &App) {
    if let Some((msg, _)) = &app.flash {
        f.render_widget(Paragraph::new(format!(" {msg}")).fg(ACCENT), area);
        return;
    }
    let keys: &[(&str, &str)] = match app.tab {
        Tab::Usage => &[("↑↓", "move"), ("→", "open"), ("←", "up"), ("d", "trash"), ("p", "prealloc"), ("n", "sort"), ("r", "rescan")],
        Tab::Drives => &[("↑↓", "disk"), ("⏎", "health"), ("s", "surface"), ("p", "prealloc"), ("r", "refresh")],
        Tab::Health => &[("←→", "disk"), ("r", "re-read")],
        Tab::Surface => app.checks.hints(),
        Tab::Partitions => &[("n", "new"), ("d", "del"), ("g", "grow"), ("t", "type"), ("e", "name"), ("T", "table"), ("u", "undo"), ("w", "write"), ("o", "image"), ("R", "restore")],
        Tab::Recovery => app.rescue.borrow().hints(),
    };
    let mut spans = vec![Span::raw(" ")];
    for (k, v) in keys.iter().chain(&[("?", "help"), ("q", "quit")]) {
        spans.push(Span::from(*k).fg(ACCENT));
        spans.push(Span::styled(format!(" {v}   "), DIM));
    }
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// Eighth-block bar of `width` cells filled to `frac`.
fn bar(frac: f64, width: usize) -> String {
    const PARTS: [char; 8] = [' ', '▏', '▎', '▍', '▌', '▋', '▊', '▉'];
    let eighths = (frac.clamp(0.0, 1.0) * width as f64 * 8.0).round() as usize;
    let mut s = "█".repeat(eighths / 8);
    if !eighths.is_multiple_of(8) {
        s.push(PARTS[eighths % 8]);
    }
    format!("{s:<width$}")
}

fn status_color(frac: f64) -> Color {
    if frac > 0.95 {
        Color::Red
    } else if frac > 0.85 {
        Color::Yellow
    } else {
        ACCENT
    }
}

// ---------------------------------------------------------------- usage

fn draw_usage(f: &mut Frame, area: Rect, app: &App) {
    let [title, list] = Layout::vertical([Constraint::Length(2), Constraint::Min(0)]).areas(area);

    if let Some(r) = &app.running {
        let files = r.progress.files.load(Relaxed);
        let bytes = r.progress.bytes.load(Relaxed);
        let spin = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
        let s = spin[(r.started.elapsed().as_millis() / 80) as usize % spin.len()];
        let text = vec![
            Line::from(format!("{s} Scanning {}", app.root_path.display())).bold(),
            Line::from(format!("  {files} files · {}", human(bytes))),
            Line::styled("  Esc to cancel", DIM),
        ];
        f.render_widget(Paragraph::new(text), area);
        return;
    }
    if let Some(e) = &app.scan_error {
        f.render_widget(
            Paragraph::new(vec![
                Line::from(format!("Could not scan {}", app.root_path.display())).fg(Color::Red),
                Line::from(e.as_str()),
                Line::styled("r to retry · ← to go to the parent folder", DIM),
            ]),
            area,
        );
        return;
    }
    let Some(node) = app.current() else { return };

    let mut head = vec![
        Span::from(tail(&app.current_path().display().to_string(), title.width as usize / 2 + 10)).bold(),
        Span::styled(format!("   {} · {} files", human(node.size), node.files), DIM),
    ];
    if node.partial {
        head.push(Span::from("  · some folders unreadable").fg(Color::Yellow));
    }
    f.render_widget(Paragraph::new(Line::from(head)), title);

    if node.children.is_empty() {
        f.render_widget(Paragraph::new(Line::styled("(empty)", DIM)), list);
        return;
    }
    let h = list.height as usize;
    let mut first = app.scroll.get().min(app.cursor);
    if app.cursor >= first + h {
        first = app.cursor + 1 - h;
    }
    app.scroll.set(first);
    let bar_w = ((list.width as usize).saturating_sub(30) / 3).clamp(8, 30);
    let lines: Vec<Line> = node
        .children
        .iter()
        .enumerate()
        .skip(first)
        .take(h)
        .map(|(i, c)| {
            let frac = if node.size == 0 { 0.0 } else { c.size as f64 / node.size as f64 };
            let name = if c.is_dir { format!("{}/", c.name) } else { c.name.clone() };
            let mut line = Line::from(vec![
                Span::raw(format!("{:>7}  ", human(c.size))),
                Span::from(bar(frac, bar_w)).fg(ACCENT),
                Span::styled(format!(" {:>5.1}%  ", frac * 100.0), DIM),
                if c.is_dir { Span::from(name).bold() } else { Span::raw(name) },
            ]);
            if i == app.cursor {
                line = line.reversed();
            }
            line
        })
        .collect();
    f.render_widget(Paragraph::new(lines), list);
}

// ---------------------------------------------------------------- drives

fn draw_drives(f: &mut Frame, area: Rect, app: &App) {
    if let Some(e) = &app.disk_error {
        f.render_widget(Paragraph::new(format!("Could not list drives: {e}")).fg(Color::Red), area);
        return;
    }
    if app.disks.is_empty() {
        f.render_widget(Paragraph::new("No disks found."), area);
        return;
    }
    let mut lines = Vec::new();
    let mut sel_line = 0;
    for (i, d) in app.disks.iter().enumerate() {
        if i == app.disk_sel {
            sel_line = lines.len();
        }
        let mut tags = String::new();
        if d.is_system {
            tags.push_str(" system");
        }
        if d.removable {
            tags.push_str(" removable");
        }
        let mut head = Line::from(vec![
            Span::from(format!("{:<10}", d.name)).bold(),
            Span::raw(format!(" {:<28}", truncate(&d.model, 28))),
            Span::styled(format!(" {:<9} {:<5}", d.kind(), d.bus.label()), DIM),
            Span::raw(format!(" {:>7}", human(d.size))),
            Span::styled(
                format!("  sector {}/{} B", d.logical_sector, d.physical_sector),
                DIM,
            ),
            Span::from(tags).fg(Color::Yellow),
        ]);
        if i == app.disk_sel {
            head = head.reversed();
        }
        lines.push(head);
        for p in &d.partitions {
            let mut spans = vec![
                Span::styled(format!("  └ {:<12}", truncate(&p.name, 12)), DIM),
                Span::raw(format!(" {:<6}", p.fs.as_deref().unwrap_or("-"))),
                Span::raw(format!(" {:>7}", human(p.size))),
                Span::raw(format!("  {:<16}", truncate(p.mount.as_deref().unwrap_or(""), 16))),
            ];
            if let (Some(u), Some(free)) = (p.used_fraction(), p.fs_free) {
                spans.push(Span::from(bar(u, 16)).fg(status_color(u)));
                spans.push(Span::styled(
                    format!(" {:>3.0}% used · {} free", u * 100.0, human(free)),
                    DIM,
                ));
            }
            lines.push(Line::from(spans));
        }
        lines.push(Line::raw(""));
    }
    let scroll = sel_line.saturating_sub(area.height as usize / 2) as u16;
    f.render_widget(Paragraph::new(lines).scroll((scroll, 0)), area);
}

/// Keeps the end of a long path: `…/projects/foo`.
fn tail(s: &str, n: usize) -> String {
    let len = s.chars().count();
    if len <= n {
        s.to_string()
    } else {
        std::iter::once('…').chain(s.chars().skip(len - n + 1)).collect()
    }
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        s.chars().take(n.saturating_sub(1)).chain(['…']).collect()
    }
}

fn disk_title(app: &App) -> Line<'static> {
    match app.disk() {
        Some(d) => Line::from(vec![
            Span::styled("◀ ", DIM),
            Span::from(d.name.clone()).bold(),
            Span::raw(format!("  {}  {}", d.model, human(d.size))),
            Span::styled(format!("  ({}/{}) ▶", app.disk_sel + 1, app.disks.len()), DIM),
        ]),
        None => Line::raw("No disks."),
    }
}

// ---------------------------------------------------------------- health

fn draw_health(f: &mut Frame, area: Rect, app: &App) {
    let mut lines = vec![disk_title(app), Line::raw("")];
    let Some(d) = app.disk() else {
        f.render_widget(Paragraph::new(lines), area);
        return;
    };
    match app.health.get(&d.name) {
        None => lines.push(Line::styled("Reading…", DIM)),
        Some(Err(e)) => {
            lines.push(Line::from(format!("SMART unavailable: {e}")).fg(Color::Yellow));
        }
        Some(Ok(h)) => {
            let color = match h.status {
                smart::Status::Good => Color::Green,
                smart::Status::Warning => Color::Yellow,
                smart::Status::Failing => Color::Red,
            };
            lines.push(Line::from(vec![
                Span::from("● ").fg(color),
                Span::from(h.status.label()).bold().fg(color),
            ]));
            for n in &h.notes {
                lines.push(Line::from(format!("  {n}")).fg(color));
            }
            lines.push(Line::raw(""));
            for (k, v) in &h.facts {
                lines.push(Line::from(vec![
                    Span::styled(format!("  {k:<20}"), DIM),
                    Span::raw(v.clone()),
                ]));
            }

            if !h.attributes.is_empty() {
                lines.push(Line::raw(""));
                lines.push(Line::styled(
                    format!("  {:>3}  {:<26} {:>5} {:>5} {:>6}  {:>12}", "ID", "Attribute", "Value", "Worst", "Thresh", "Raw"),
                    DIM,
                ));
                for a in &h.attributes {
                    let mut l = Line::raw(format!(
                        "  {:>3}  {:<26} {:>5} {:>5} {:>6}  {:>12}",
                        a.id,
                        a.name,
                        a.current,
                        a.worst,
                        a.threshold.map_or("-".into(), |t| t.to_string()),
                        a.raw
                    ));
                    if a.failing {
                        l = l.fg(Color::Red);
                    } else if a.watch && a.raw > 0 {
                        l = l.fg(Color::Yellow);
                    }
                    lines.push(l);
                }
            }
        }
    }
    // Saved readings are useful even when SMART can't be read right now.
    history_lines(&mut lines, app.history.get(&d.name));
    f.render_widget(Paragraph::new(lines).wrap(ratatui::widgets::Wrap { trim: false }), area);
}

/// History summary, trend alerts and a temperature sparkline.
fn history_lines(lines: &mut Vec<Line<'static>>, hist: Option<&(Vec<history::Sample>, Vec<history::Alert>)>) {
    let Some((samples, alerts)) = hist else { return };
    lines.push(Line::raw(""));
    lines.push(Line::from(vec![
        Span::styled(format!("  {:<20}", "History"), DIM),
        Span::raw(history::summary(samples)),
    ]));
    let temps = history::series(samples, history::Metric::Temperature);
    if temps.len() >= 2 {
        let recent = &temps[temps.len().saturating_sub(48)..];
        let (lo, hi) = recent.iter().fold((f64::MAX, f64::MIN), |(a, b), (_, v)| (a.min(*v), b.max(*v)));
        const BARS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
        let spark: String = recent
            .iter()
            .map(|(_, v)| BARS[if hi > lo { ((v - lo) / (hi - lo) * 7.0).round() as usize } else { 3 }])
            .collect();
        lines.push(Line::from(vec![
            Span::styled(format!("  {:<20}", "Temperature"), DIM),
            Span::from(spark).fg(ACCENT),
            Span::styled(format!("  {lo:.0}–{hi:.0} °C over {} readings", recent.len()), DIM),
        ]));
    }
    if samples.len() >= 2 && alerts.is_empty() {
        lines.push(Line::from("  No worrying trends: error counters are flat.").fg(Color::Green));
    }
    for a in alerts {
        let c = match a.level {
            smart::Status::Failing => Color::Red,
            smart::Status::Warning => Color::Yellow,
            smart::Status::Good => Color::Green,
        };
        lines.push(Line::from(format!("  ▲ {}", a.text)).fg(c));
    }
}

// ---------------------------------------------------------------- surface

fn cell_color(c: Cell) -> Color {
    match c {
        Cell::Unread => Color::DarkGray,
        Cell::Fast => Color::Green,
        Cell::Ok => Color::LightGreen,
        Cell::Slow => Color::Yellow,
        Cell::VerySlow => Color::LightRed,
        Cell::Error => Color::Red,
    }
}

fn draw_surface(f: &mut Frame, area: Rect, app: &App) {
    let [title, info, gauge, grid, legend] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Length(2),
        Constraint::Length(2),
        Constraint::Min(3),
        Constraint::Length(5),
    ])
    .areas(area);
    f.render_widget(Paragraph::new(disk_title(app)), title);

    let Some(s) = &app.surface else {
        let msg = match app.disk() {
            Some(d) => format!(
                "Enter starts a read-only surface scan of {} ({}). Nothing is written.\nEvery 1 MiB block is read and timed; failed blocks are re-read per sector.",
                d.name,
                human(d.size)
            ),
            None => String::new(),
        };
        f.render_widget(Paragraph::new(msg).wrap(Wrap { trim: false }), info.union(gauge));
        return;
    };

    let err = s.error.lock().unwrap().clone();
    let state = if let Some(e) = &err {
        Span::from(format!("Failed: {e}")).fg(Color::Red)
    } else if s.is_finished() {
        let bad = s.count(Cell::Error);
        if s.fraction() < 1.0 {
            Span::from("Stopped").fg(Color::Yellow)
        } else if bad == 0 {
            Span::from("Done — no read errors").fg(Color::Green)
        } else {
            Span::from(format!("Done — {bad} block(s) with read errors")).fg(Color::Red)
        }
    } else {
        Span::from("Scanning…").fg(ACCENT)
    };
    let eta = s.eta().map_or(String::new(), |d| format!(" · {} left", fmt_dur(d.as_secs())));
    f.render_widget(
        Paragraph::new(Line::from(vec![
            state,
            Span::styled(
                format!(
                    "   {} of {} · {}/s · {}{eta}",
                    human(s.done.load(Relaxed)),
                    human(s.total),
                    human(s.speed() as u64),
                    fmt_dur(s.elapsed().as_secs()),
                ),
                DIM,
            ),
        ])),
        info,
    );
    f.render_widget(
        Gauge::default()
            .ratio(s.fraction().clamp(0.0, 1.0))
            .gauge_style(Style::new().fg(ACCENT).bg(Color::Black))
            .label(format!("{:.1}%", s.fraction() * 100.0)),
        Rect { height: 1, ..gauge },
    );

    // Block map: each terminal cell covers an equal slice of the disk and
    // shows the worst result in it.
    let cells = (grid.width as usize * grid.height as usize).max(1);
    let per = s.chunks().div_ceil(cells).max(1);
    let mut lines = Vec::new();
    for row in 0..grid.height as usize {
        let mut spans = Vec::new();
        for col in 0..grid.width as usize {
            let i = (row * grid.width as usize + col) * per;
            if i >= s.chunks() {
                break;
            }
            let c = s.worst(i, i + per);
            spans.push(Span::from(if c == Cell::Unread { "·" } else { "■" }).fg(cell_color(c)));
        }
        lines.push(Line::from(spans));
    }
    f.render_widget(Paragraph::new(lines), grid);

    let mut leg = vec![Span::styled(format!("1 cell ≈ {}   ", human(per as u64 * surface::CHUNK)), DIM)];
    for c in &Cell::ALL[1..] {
        leg.push(Span::from("■ ").fg(cell_color(*c)));
        leg.push(Span::raw(format!("{} {}   ", c.label(), s.count(*c))));
    }
    let bad = s.bad.lock().unwrap();
    let mut legend_lines = vec![Line::raw(""), Line::from(leg)];
    if !bad.is_empty() {
        let list: Vec<String> = bad.iter().take(8).map(|l| l.to_string()).collect();
        legend_lines.push(
            Line::from(format!(
                "Bad LBAs ({}): {}{}",
                bad.len(),
                list.join(", "),
                if bad.len() > 8 { ", …" } else { "" }
            ))
            .fg(Color::Red),
        );
    }
    f.render_widget(Paragraph::new(legend_lines).wrap(Wrap { trim: true }), legend);
}

fn fmt_dur(s: u64) -> String {
    if s >= 3600 {
        format!("{}h{:02}m", s / 3600, s % 3600 / 60)
    } else {
        format!("{}m{:02}s", s / 60, s % 60)
    }
}

// ---------------------------------------------------------------- dialogs

fn centered(f: &Frame, w: u16, h: u16) -> Rect {
    let a = f.area();
    let w = w.min(a.width);
    let h = h.min(a.height);
    Rect::new(a.x + (a.width - w) / 2, a.y + (a.height - h) / 2, w, h)
}

fn dialog(f: &mut Frame, title: &str, body: &str, hint: &str, bad: bool) {
    let width = 84u16.min(f.area().width);
    let inner = width.saturating_sub(2).max(1) as usize;
    let lines: u16 = body
        .lines()
        .map(|l| (l.chars().count().max(1)).div_ceil(inner) as u16)
        .sum();
    let area = centered(f, width, lines + 4);
    f.render_widget(Clear, area);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::new().fg(if bad { Color::Red } else { ACCENT }))
        .title(format!(" {title} "));
    let mut text: Vec<Line> = body
        .lines()
        .map(|l| if l.starts_with('✗') { Line::from(l.to_string()).fg(Color::Red) } else { Line::raw(l.to_string()) })
        .collect();
    text.push(Line::raw(""));
    text.push(Line::styled(hint.to_string(), DIM));
    f.render_widget(
        Paragraph::new(text).block(block).wrap(Wrap { trim: false }),
        area.inner(ratatui::layout::Margin::new(0, 0)),
    );
}

fn draw_prealloc(f: &mut Frame, form: &crate::app::PreallocForm) {
    if let Some(plan) = &form.plan {
        let hint = if plan.ok() {
            "Dry run only so far.   y  create   e  edit   Esc  cancel"
        } else {
            "e  edit   Esc  cancel"
        };
        dialog(f, "Preallocate — dry run", &plan.describe(), hint, !plan.ok());
        return;
    }
    let area = centered(f, 72, 9);
    f.render_widget(Clear, area);
    let field = |label: &str, v: &str, active: bool| {
        let mut l = Line::from(vec![
            Span::styled(format!(" {label:<6}"), DIM),
            Span::raw(format!("{v}{}", if active { "▏" } else { "" })),
        ]);
        if active {
            l = l.bold();
        }
        l
    };
    let mut lines = vec![
        Line::styled(" Reserve disk blocks for a new file.", DIM),
        Line::raw(""),
        field("Path", &form.path, form.field == 0),
        field("Size", &form.size, form.field == 1),
        Line::raw(""),
    ];
    match &form.error {
        Some(e) => lines.push(Line::from(format!(" {e}")).fg(Color::Red)),
        None => lines.push(Line::styled(" Tab  switch field   ⏎  preview (dry run)   Esc  cancel", DIM)),
    }
    f.render_widget(
        Paragraph::new(lines).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::new().fg(ACCENT))
                .title(" Preallocate "),
        ),
        area,
    );
}

fn draw_help(f: &mut Frame) {
    let text = "\
1-6 / Tab     switch view
?             this help        q  quit        Ctrl+T  colour theme
!             restart as administrator (sudo / UAC), same folder

Usage         ↑↓ jk  move      → ⏎ l  open folder     ← h  up
              d  move to trash (asks first)     n  sort by name/size
              r  rescan        Esc  cancel scan

Drives        ↑↓  select disk  ⏎  health   s  surface scan   r  refresh
Health        ←→  other disk   r  read SMART again
Tests         s surface scan (read-only)  b speed test  v fill & verify
              ←→ disk / ↑↓ drive   ⏎ check, then ⏎ again to start   x stop

p (anywhere)  preallocate a file — shows a dry run before creating it

Partitions    n new (on free space)  d delete  g grow  t type  e name
              b boot flag (MBR)  T new table  u undo  c clear all
              w write… (dry run first)  o open image  O back  R restore backup

Recovery      a assistant  i drive info  m storage map  d image disk
              l lost partitions  f recover files (NTFS, FAT, exFAT, ext4; c = by content)  r report
              Everything here only reads the disk being rescued.

SMART and surface scans need root / Administrator.";
    dialog(f, "Keys", text, "any key to close", false);
}

// ---------------------------------------------------------------- partitions

fn draw_partitions(f: &mut Frame, area: Rect, app: &App) {
    use crate::parts::Row;
    let p = &app.parts;
    let title = match &p.image {
        Some(img) => Line::from(vec![
            Span::from("Image ").fg(Color::Yellow),
            Span::from(tail(&img.display().to_string(), (area.width as usize).saturating_sub(30))).bold(),
            Span::styled("   O returns to disks", DIM),
        ]),
        None => disk_title(app),
    };
    let mut lines = vec![title, Line::raw("")];
    match &p.editor {
        None => lines.push(Line::styled("Loading…", DIM)),
        Some(Err(e)) => {
            lines.push(Line::from(format!("Cannot read the partition table: {e}")).fg(Color::Yellow));
            if !p.blockers.is_empty() {
                lines.push(Line::from(format!("✗ Writing blocked: {}", p.blockers.join(" · "))).fg(Color::Red));
            }
            lines.push(Line::styled("o opens a disk-image file instead (safe for practice)", DIM));
        }
        Some(Ok(ed)) => {
            let t = &ed.current;
            lines.push(Line::from(vec![
                Span::from(t.style.map_or("No partition table", |s| s.label())).bold(),
                Span::styled(
                    format!(
                        "   {} · {} B sectors · {} partition(s)",
                        human(t.total_sectors * t.sector),
                        t.sector,
                        t.entries.len()
                    ),
                    DIM,
                ),
            ]));
            if let Some(r) = &t.read_only {
                lines.push(Line::from(format!("Read-only: {r}")).fg(Color::Yellow));
            }
            if p.blockers.is_empty() {
                lines.push(Line::from("✓ Writing allowed — changes stay a dry run until you press w and confirm").fg(Color::Green));
            } else {
                lines.push(Line::from(format!("✗ Writing blocked: {}", p.blockers.join(" · "))).fg(Color::Red));
            }
            lines.push(Line::raw(""));
            lines.push(Line::styled(
                format!("    {:>3}  {:>12}  {:>12}  {:>7}  {:<22} {}", "#", "Start", "End", "Size", "Type", "Name"),
                DIM,
            ));
            for (i, row) in p.rows().iter().enumerate() {
                let mut l = match row {
                    Row::Part(n) => {
                        let e = t.entry(*n).unwrap();
                        let (mark, color) = match ed.original.entry(*n) {
                            None => ("+", Some(Color::Green)),
                            Some(o) if o != e => ("~", Some(Color::Yellow)),
                            _ => (" ", None),
                        };
                        let l = Line::raw(format!(
                            "  {mark} {:>3}  {:>12}  {:>12}  {:>7}  {:<22} {}{}",
                            n,
                            e.start,
                            e.end,
                            human(e.sectors() * t.sector),
                            truncate(&e.ptype.label(), 22),
                            e.name,
                            if e.bootable { "  [boot]" } else { "" }
                        ));
                        match color {
                            Some(c) => l.fg(c),
                            None => l,
                        }
                    }
                    Row::Free(fr) => Line::styled(
                        format!(
                            "    {:>3}  {:>12}  {:>12}  {:>7}  free space",
                            "",
                            fr.start,
                            fr.end,
                            human(fr.sectors() * t.sector)
                        ),
                        DIM,
                    ),
                };
                if i == p.row {
                    l = l.reversed();
                }
                lines.push(l);
            }
            if t.style.is_some() && t.entries.is_empty() && t.free().is_empty() {
                lines.push(Line::styled("    (no partitions, no free space)", DIM));
            }
            if t.style.is_none() {
                lines.push(Line::styled("    T creates a partition table (GPT or MBR)", DIM));
            }
            lines.push(Line::raw(""));
            let ops = ed.describe_ops();
            if ops.is_empty() {
                lines.push(Line::styled("No pending changes.", DIM));
            } else {
                lines.push(Line::from("Pending changes — dry run, nothing written yet (w to review & write, u undo):").fg(Color::Yellow).bold());
                for (i, o) in ops.iter().enumerate() {
                    lines.push(Line::from(format!("  {}. {o}", i + 1)).fg(Color::Yellow));
                }
            }
        }
    }
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), area);
}

fn draw_parts_dialog(f: &mut Frame, app: &App) {
    use crate::parts::{Dialog, Field, FormKind};
    use disksight_core::partition as pt;
    let Some(d) = &app.parts.dialog else { return };
    match d {
        Dialog::Info { title, text, bad } => dialog(f, title, text, "any key to close", *bad),
        Dialog::Growing { task, text } => dialog(f, "Growing the filesystem", &format!("{text}\n\n{}", task.note()), "please wait: do not unplug the disk", false),
        Dialog::NewTable => dialog(
            f,
            "New partition table",
            "Replace the partition table with a new, empty one.\nData stays on the disk, but no partition will be listed any more.\nThis is only queued: nothing is written until you press w and confirm.",
            "g  GPT (recommended)    m  MBR (old BIOS, ≤ 2 TiB)    Esc  cancel",
            false,
        ),
        Dialog::Write(plan) => {
            let hint = if plan.ok() { "y  write now    n / Esc  cancel" } else { "Esc  close" };
            dialog(f, "Write partition table?", &plan.describe(), hint, !plan.ok());
        }
        Dialog::Restore(plan) => {
            let hint = if plan.ok() { "y  restore now    n / Esc  cancel" } else { "Esc  close" };
            dialog(f, "Restore partition table?", &plan.describe(), hint, !plan.ok());
        }
        Dialog::Path { restore, text, error } => {
            let (title, what) = if *restore {
                ("Restore backup", "Backup file (.ptbak) to restore onto the current disk/image:")
            } else {
                ("Open disk image", "Image file to edit instead of a physical disk:")
            };
            let mut body = format!("{what}\n{text}▏");
            if let Some(e) = error {
                body.push_str(&format!("\n✗ {e}"));
            }
            dialog(f, title, &body, "⏎  open    Esc  cancel", error.is_some());
        }
        Dialog::Form(form) => {
            let Some(ed) = app.parts.ed() else { return };
            let t = &ed.current;
            let Some(style) = t.style else { return };
            let kinds = pt::kinds_for(style);
            let fields = form.fields(style);
            let mut body = match form.kind {
                FormKind::New(fr) => format!("Free space: {} (\"max\" uses all of it)\n", human(fr.sectors() * t.sector)),
                FormKind::Grow(n) => {
                    let max = t.max_end(n).unwrap_or(0);
                    let e = t.entry(n);
                    format!(
                        "Now {}; can grow to {} (\"max\").\nShrinking is not offered — it would cut off data.\nAn ext2/3/4 or NTFS filesystem inside is grown too.\n",
                        e.map_or(String::new(), |e| human(e.sectors() * t.sector)),
                        e.map_or(String::new(), |e| human((max - e.start + 1) * t.sector)),
                    )
                }
                _ => String::new(),
            };
            for (i, fl) in fields.iter().enumerate() {
                let active = i == form.field;
                let cur = if active { "▏" } else { "" };
                let arrow = if active { "›" } else { " " };
                body.push_str(&match fl {
                    Field::Size => format!("{arrow} Size  {}{cur}\n", form.size),
                    Field::Name => format!("{arrow} Name  {}{cur}\n", form.name),
                    Field::Type => format!("{arrow} Type  ◀ {} ▶\n", kinds[form.type_idx % kinds.len()].label),
                });
            }
            if let Some(e) = &form.error {
                body.push_str(&format!("✗ {e}"));
            }
            dialog(
                f,
                &form.title(),
                body.trim_end(),
                "Tab  next field    ←→  type    ⏎  queue (dry run)    Esc  cancel",
                form.error.is_some(),
            );
        }
    }
}
