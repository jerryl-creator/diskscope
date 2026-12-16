//! Recovery tab: assistant, drive info, storage map, disk imaging, lost
//! partitions, file recovery and the diagnostics report. Pages are picked
//! with a i m d l f r. The source disk is only ever read; restoring
//! partitions is handed to the Partitions tab (dry run + backup).

use diskscope_core::assistant::{self, Situation, Tool};
use diskscope_core::drives::Disk;
use diskscope_core::identity::{self, Identity};
use diskscope_core::imaging::{self, St};
use diskscope_core::layout::{self, RowKind, StorageMap};
use diskscope_core::lost;
use diskscope_core::partition::{Op, Style, Target};
use diskscope_core::recover::{self, Listing};
use diskscope_core::report::{self, Extra};
use diskscope_core::smart::Health;
use diskscope_core::task::Task;
use diskscope_core::units::human;
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style as TStyle, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Gauge, Paragraph, Wrap};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;

const ACCENT: Color = Color::Cyan;
const DIM: TStyle = TStyle::new().fg(Color::DarkGray);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Assistant,
    Info,
    Map,
    Image,
    Lost,
    Files,
    Report,
}

const PAGES: [(Page, char, &str); 7] = [
    (Page::Assistant, 'a', "Assistant"),
    (Page::Info, 'i', "Drive info"),
    (Page::Map, 'm', "Storage map"),
    (Page::Image, 'd', "Image disk"),
    (Page::Lost, 'l', "Lost partitions"),
    (Page::Files, 'f', "Recover files"),
    (Page::Report, 'r', "Report"),
];

/// Text being typed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Input {
    ImageDest,
    LostImage,
    RecImage,
    RecDest,
    Filter,
    ReportPath,
}

impl Input {
    fn label(self) -> &'static str {
        match self {
            Input::ImageDest => "Save image as",
            Input::LostImage => "Image file to scan (empty = selected disk)",
            Input::RecImage => "Disk or partition image",
            Input::RecDest => "Save recovered files in",
            Input::Filter => "Filter by name or folder",
            Input::ReportPath => "Save report as",
        }
    }
}

/// What the tab asks the app to do.
pub enum Out {
    Restore { image: Option<PathBuf>, ops: Vec<Op> },
}

pub struct Rescue {
    pub page: Page,
    pub input: Option<Input>,
    buf: String,
    sit: usize,
    sit_open: bool,
    info: Option<(String, Identity)>,
    map: Option<(String, StorageMap)>,

    img_src: usize,
    img_dest: String,
    img_plan: Option<imaging::Plan>,
    pub img_job: Option<Arc<imaging::Job>>,

    lost_image: String,
    pub lost_scan: Option<Arc<lost::Scan>>,
    lost_chosen: BTreeSet<usize>,
    lost_cursor: usize,
    lost_seeded: bool,
    lost_style: Option<Style>,

    rec_sources: Option<Vec<recover::Source>>,
    rec_sel: usize,
    rec_image: String,
    rec_list: Option<(recover::Source, Arc<Task<Listing>>)>,
    listing: Option<(recover::Source, Arc<Listing>)>,
    rec_all: bool,
    filter: String,
    view: Vec<usize>,
    view_key: Option<(String, bool, usize)>,
    rec_cursor: usize,
    /// The running list task is a search by content.
    carving: bool,
    /// "v": preview of one file (index, verdict text, good?, lines).
    peek: Option<Peek>,
    /// The "v" preview being read in the background.
    peek_job: Option<Arc<Task<Peek>>>,
    checked: BTreeSet<usize>,
    rec_dest: String,
    rec_job: Option<Arc<Task<recover::Outcome>>>,

    rep_path: String,
    rep_job: Option<Arc<Task<PathBuf>>>,

    /// Last result or error, shown on the page.
    msg: Option<(String, bool)>,
    done: Vec<Extra>,
}

impl Default for Rescue {
    fn default() -> Self {
        Rescue {
            page: Page::Assistant,
            input: None,
            buf: String::new(),
            sit: 0,
            sit_open: false,
            info: None,
            map: None,
            img_src: 0,
            img_dest: String::new(),
            img_plan: None,
            img_job: None,
            lost_image: String::new(),
            lost_scan: None,
            lost_chosen: BTreeSet::new(),
            lost_cursor: 0,
            lost_seeded: false,
            lost_style: None,
            rec_sources: None,
            rec_sel: 0,
            rec_image: String::new(),
            rec_list: None,
            listing: None,
            rec_all: false,
            filter: String::new(),
            view: Vec::new(),
            view_key: None,
            rec_cursor: 0,
            carving: false,
            peek: None,
            peek_job: None,
            checked: BTreeSet::new(),
            rec_dest: String::new(),
            rec_job: None,
            rep_path: report::default_path().display().to_string(),
            rep_job: None,
            msg: None,
            done: Vec::new(),
        }
    }
}

fn sources(disks: &[Disk]) -> Vec<imaging::Source> {
    disks
        .iter()
        .flat_map(|d| std::iter::once(imaging::Source::disk(d)).chain(d.partitions.iter().map(|x| imaging::Source::partition(d, x))))
        .filter(imaging::Source::openable)
        .collect()
}

/// A folder on a mounted drive other than `exclude`, with the most free space.
fn suggest_dir(disks: &[Disk], exclude: Option<&str>) -> Option<PathBuf> {
    disks
        .iter()
        .filter(|d| Some(d.name.as_str()) != exclude)
        .flat_map(|d| &d.partitions)
        .filter(|p| p.mount.as_deref().is_some_and(|m| m != "[swap]" && !m.starts_with("/boot") && m != "/efi"))
        .filter_map(|p| Some((PathBuf::from(p.mount.clone()?), p.fs_free?)))
        .max_by_key(|x| x.1)
        .map(|x| x.0)
}

fn tool_key(t: Tool) -> &'static str {
    match t {
        Tool::Health => "3",
        Tool::Overview => "2",
        Tool::Surface => "4",
        Tool::DriveInfo => "i",
        Tool::StorageMap => "m",
        Tool::Image => "d",
        Tool::LostPartitions => "l",
        Tool::Recover => "f",
        Tool::Report => "r",
    }
}

impl Rescue {
    pub fn stop_all(&self) {
        if let Some(j) = &self.img_job {
            j.stop();
        }
        if let Some(s) = &self.lost_scan {
            s.stop();
        }
        if let Some((_, t)) = &self.rec_list {
            t.stop();
        }
        if let Some(t) = &self.rec_job {
            t.stop();
        }
        if let Some(t) = &self.peek_job {
            t.stop();
        }
    }

    pub fn hints(&self) -> &'static [(&'static str, &'static str)] {
        if self.input.is_some() {
            return &[("⏎", "ok"), ("Esc", "cancel")];
        }
        match self.page {
            Page::Assistant if self.sit_open => &[("Esc", "back"), ("←→", "disk"), ("a i m d l f r", "pages")],
            Page::Assistant => &[("↑↓", "choose"), ("⏎", "open"), ("i m d l f r", "pages")],
            Page::Info | Page::Map => &[("←→", "disk"), ("g", "re-read"), ("a i m d l f r", "pages")],
            Page::Image => &[("↑↓", "source"), ("e", "destination"), ("S", "suggest"), ("⏎", "preview/start"), ("x", "stop")],
            Page::Lost => &[("←→", "disk"), ("o", "image file"), ("⏎", "scan"), ("space", "tick"), ("t", "GPT/MBR"), ("w", "restore"), ("x", "stop")],
            Page::Files => &[("←→", "volume"), ("o", "image"), ("⏎", "read list"), ("space", "tick"), ("v", "preview"), ("c", "content search"), ("/", "filter"), ("A", "all files"), ("e", "folder"), ("s", "recover")],
            Page::Report => &[("e", "path"), ("⏎", "create report")],
        }
    }

    pub fn tick(&mut self) {
        if let Some(t) = &self.peek_job
            && let Some(r) = t.take()
        {
            if let Ok(p) = r
                && self.peek.as_ref().is_some_and(|q| q.0 == p.0)
            {
                self.peek = Some(p);
            }
            self.peek_job = None;
        }
        if let Some((src, t)) = &self.rec_list
            && let Some(r) = t.take()
        {
            match r {
                Ok(l) => {
                    self.msg = Some((format!("{} files, {} deleted", l.items.len(), l.deleted), false));
                    self.listing = Some((src.clone(), Arc::new(l)));
                }
                Err(e) => self.msg = Some((e, true)),
            }
            self.rec_list = None;
            self.checked.clear();
            self.view_key = None;
            self.rec_cursor = 0;
            self.peek = None; // it was for the previous list
        }
        if let Some(t) = &self.rec_job
            && let Some(r) = t.take()
        {
            self.msg = Some(match r {
                Ok(o) => {
                    self.done.push(Extra { title: "File recovery".into(), lines: vec![o.summary()] });
                    (o.summary(), !o.failed.is_empty())
                }
                Err(e) => (format!("Recovery failed: {e}"), true),
            });
            self.rec_job = None;
        }
        if let Some(t) = &self.rep_job
            && let Some(r) = t.take()
        {
            self.msg = Some(match r {
                Ok(p) => {
                    self.rep_path = report::default_path().display().to_string();
                    (format!("Saved {}", p.display()), false)
                }
                Err(e) => (e, true),
            });
            self.rep_job = None;
        }
        if let Some(s) = &self.lost_scan
            && s.is_finished()
            && !self.lost_seeded
        {
            let found = s.found.lock().unwrap().clone();
            self.lost_chosen = lost::default_selection(&found).into_iter().collect();
            self.lost_seeded = true;
        }
        if let Some(j) = &self.img_job
            && j.is_finished()
            && !self.done.iter().any(|e| e.title == "Disk imaging")
        {
            self.done.push(Extra { title: "Disk imaging".into(), lines: vec![format!("{} → {}", j.plan.source.label, j.plan.dest.display()), j.summary()] });
        }
    }

    fn start_input(&mut self, i: Input) {
        self.buf = match i {
            Input::ImageDest => self.img_dest.clone(),
            Input::LostImage => self.lost_image.clone(),
            Input::RecImage => self.rec_image.clone(),
            Input::RecDest => self.rec_dest.clone(),
            Input::Filter => self.filter.clone(),
            Input::ReportPath => self.rep_path.clone(),
        };
        self.input = Some(i);
    }

    fn finish_input(&mut self, i: Input) {
        let v = std::mem::take(&mut self.buf).trim().to_string();
        match i {
            Input::ImageDest => {
                self.img_dest = v;
                self.img_plan = None;
            }
            Input::LostImage => self.lost_image = v,
            Input::RecImage => {
                self.rec_image = v;
                self.open_image_sources();
            }
            Input::RecDest => self.rec_dest = v,
            Input::Filter => {
                self.filter = v;
                self.rec_cursor = 0;
            }
            Input::ReportPath => self.rep_path = v,
        }
    }

    fn open_image_sources(&mut self) {
        let path = PathBuf::from(&self.rec_image);
        match recover::sources_in_image(&path) {
            Ok(v) if v.is_empty() => self.msg = Some((format!("No NTFS, FAT, exFAT or ext4 volume found in {}", path.display()), true)),
            Ok(v) => {
                let list = self.rec_sources.get_or_insert_with(Vec::new);
                for s in v {
                    if !list.contains(&s) {
                        list.push(s);
                    }
                }
                self.rec_sel = list.len() - 1;
                self.msg = None;
            }
            Err(e) => self.msg = Some((format!("{}: {e}", path.display()), true)),
        }
    }

    /// Handles a key on the Recovery tab. `disk_sel` may change.
    pub fn key(&mut self, k: KeyEvent, disks: &[Disk], disk_sel: &mut usize, health: &HashMap<String, Result<Health, String>>, extras: &[Extra]) -> Option<Out> {
        if let Some(i) = self.input {
            match k.code {
                KeyCode::Esc => {
                    self.input = None;
                    self.buf.clear();
                }
                KeyCode::Enter => {
                    self.input = None;
                    self.finish_input(i);
                }
                KeyCode::Backspace => {
                    self.buf.pop();
                }
                KeyCode::Char(c) => self.buf.push(c),
                _ => {}
            }
            return None;
        }
        if let KeyCode::Char(c) = k.code
            && let Some((p, _, _)) = PAGES.iter().find(|x| x.1 == c)
        {
            self.page = *p;
            self.msg = None;
            if *p == Page::Files && self.rec_sources.is_none() {
                self.rec_sources = Some(all_sources(disks));
            }
            return None;
        }
        let n = disks.len().max(1);
        let mut move_disk = |d: isize| *disk_sel = (*disk_sel as isize + d).rem_euclid(n as isize) as usize;
        match self.page {
            Page::Assistant => {
                if self.sit_open {
                    match k.code {
                        KeyCode::Esc | KeyCode::Backspace => self.sit_open = false,
                        KeyCode::Left => move_disk(-1),
                        KeyCode::Right => move_disk(1),
                        _ => {}
                    }
                } else {
                    match k.code {
                        KeyCode::Up | KeyCode::Char('k') => self.sit = self.sit.saturating_sub(1),
                        KeyCode::Down | KeyCode::Char('j') => self.sit = (self.sit + 1).min(Situation::ALL.len() - 1),
                        KeyCode::Enter => self.sit_open = true,
                        _ => {}
                    }
                }
            }
            Page::Info | Page::Map => match k.code {
                KeyCode::Left | KeyCode::Char('h') => move_disk(-1),
                KeyCode::Right | KeyCode::Char('l') => move_disk(1),
                KeyCode::Char('g') => {
                    self.info = None;
                    self.map = None;
                }
                KeyCode::Enter if self.page == Page::Map => {
                    self.page = Page::Lost;
                    self.lost_image.clear();
                }
                _ => {}
            },
            Page::Image => {
                let src = sources(disks);
                let running = self.img_job.as_ref().is_some_and(|j| !j.is_finished());
                match k.code {
                    KeyCode::Up | KeyCode::Char('k') if !running => {
                        self.img_src = self.img_src.saturating_sub(1);
                        self.img_plan = None;
                    }
                    KeyCode::Down | KeyCode::Char('j') if !running => {
                        self.img_src = (self.img_src + 1).min(src.len().saturating_sub(1));
                        self.img_plan = None;
                    }
                    KeyCode::Char('e') if !running => self.start_input(Input::ImageDest),
                    KeyCode::Char('S') if !running => {
                        if let Some(s) = src.get(self.img_src) {
                            match suggest_dir(disks, s.disk.as_deref()) {
                                Some(d) => {
                                    let name = Path::new(&s.path).file_name().map_or("disk".into(), |n| n.to_string_lossy().replace([':', '\\'], ""));
                                    self.img_dest = d.join(format!("{name}-rescue.img")).display().to_string();
                                    self.img_plan = None;
                                }
                                None => self.msg = Some(("Connect another drive to save the image on.".into(), true)),
                            }
                        }
                    }
                    KeyCode::Enter if !running => match self.img_plan.take() {
                        Some(p) if p.ok() => self.img_job = Some(imaging::start(p)),
                        _ => {
                            if let Some(s) = src.get(self.img_src) {
                                self.img_plan = Some(imaging::plan(s, Path::new(&self.img_dest), 1, disks));
                            }
                        }
                    },
                    KeyCode::Char('x') | KeyCode::Esc => {
                        if let Some(j) = &self.img_job {
                            j.stop();
                        }
                        self.img_plan = None;
                    }
                    _ => {}
                }
            }
            Page::Lost => {
                let running = self.lost_scan.as_ref().is_some_and(|s| !s.is_finished());
                let found = self.lost_scan.as_ref().map(|s| s.found.lock().unwrap().clone()).unwrap_or_default();
                match k.code {
                    KeyCode::Left | KeyCode::Char('h') if !running => move_disk(-1),
                    KeyCode::Right if !running => move_disk(1),
                    KeyCode::Char('o') if !running => self.start_input(Input::LostImage),
                    KeyCode::Enter if !running => {
                        let target = if self.lost_image.is_empty() {
                            disks.get(*disk_sel).map(Target::disk).ok_or_else(|| "no disk".to_string())
                        } else {
                            Target::image(Path::new(&self.lost_image)).map_err(|e| format!("{}: {e}", self.lost_image))
                        };
                        match target {
                            Ok(t) => {
                                self.lost_scan = Some(lost::start(t, true));
                                self.lost_seeded = false;
                                self.lost_cursor = 0;
                                self.lost_style = None;
                                self.msg = None;
                            }
                            Err(e) => self.msg = Some((e, true)),
                        }
                    }
                    KeyCode::Up | KeyCode::Char('k') => self.lost_cursor = self.lost_cursor.saturating_sub(1),
                    KeyCode::Down | KeyCode::Char('j') => self.lost_cursor = (self.lost_cursor + 1).min(found.len().saturating_sub(1)),
                    KeyCode::Char(' ') if !running && !found.is_empty() => {
                        if !self.lost_chosen.remove(&self.lost_cursor) {
                            self.lost_chosen.insert(self.lost_cursor);
                        }
                    }
                    KeyCode::Char('t') => {
                        let cur = self.current_style();
                        self.lost_style = Some(if cur == Some(Style::Gpt) { Style::Mbr } else { Style::Gpt });
                    }
                    KeyCode::Char('x') | KeyCode::Esc => {
                        if let Some(s) = &self.lost_scan {
                            s.stop();
                        }
                    }
                    KeyCode::Char('w') if !running => {
                        let Some(scan) = &self.lost_scan else { return None };
                        let table = scan.table.lock().unwrap().clone()?;
                        let chosen: Vec<usize> = self.lost_chosen.iter().copied().filter(|&i| i < found.len()).collect();
                        if chosen.is_empty() {
                            self.msg = Some(("Tick at least one partition (space).".into(), true));
                            return None;
                        }
                        let style = self.current_style().unwrap_or(Style::Gpt);
                        match lost::restore_ops(&scan.target.path, &table, &found, &chosen, style) {
                            Ok(ops) => {
                                self.done.push(Extra { title: "Lost partition scan".into(), lines: chosen.iter().map(|&i| found[i].describe()).collect() });
                                let image = (!self.lost_image.is_empty()).then(|| PathBuf::from(&self.lost_image));
                                return Some(Out::Restore { image, ops });
                            }
                            Err(e) => self.msg = Some((e, true)),
                        }
                    }
                    _ => {}
                }
            }
            Page::Files => {
                let busy = self.rec_list.is_some() || self.rec_job.is_some();
                let nsrc = self.rec_sources.as_ref().map_or(0, Vec::len);
                match k.code {
                    KeyCode::Left if !busy && nsrc > 0 => self.rec_sel = (self.rec_sel + nsrc - 1) % nsrc,
                    KeyCode::Right if !busy && nsrc > 0 => self.rec_sel = (self.rec_sel + 1) % nsrc,
                    KeyCode::Char('o') if !busy => self.start_input(Input::RecImage),
                    KeyCode::Char('g') if !busy => self.rec_sources = Some(all_sources(disks)),
                    KeyCode::Char('c') if !busy => {
                        if let Some(src) = self.rec_sources.as_ref().and_then(|l| l.get(self.rec_sel)).cloned() {
                            let s2 = src.clone();
                            let t = Task::spawn(move |t| {
                                recover::with_volume(&s2, |vol| {
                                    t.total.store(s2.len, Relaxed);
                                    // A readable volume: free space only (existing files are skipped).
                                    recover::carve::search_volume(vol, s2.len, !s2.raw, |d, n| {
                                        t.done.store(d, Relaxed);
                                        *t.note.lock().unwrap() = n.to_string();
                                        !t.cancelled()
                                    })
                                })
                                .map_err(|e| diskscope_core::rawio::denied(e).to_string())
                            });
                            self.rec_list = Some((src, t));
                            self.carving = true;
                            self.msg = None;
                        }
                    }
                    KeyCode::Enter if !busy => {
                        if let Some(src) = self.rec_sources.as_ref().and_then(|l| l.get(self.rec_sel)).filter(|s| !s.raw).cloned() {
                            self.carving = false;
                            let s2 = src.clone();
                            let t = Task::spawn(move |t| {
                                recover::with_volume(&s2, |vol| {
                                    recover::list(vol, |d, total| {
                                        t.done.store(d, Relaxed);
                                        t.total.store(total, Relaxed);
                                        !t.cancelled()
                                    })
                                })
                                .map_err(|e| diskscope_core::rawio::denied(e).to_string())
                            });
                            self.rec_list = Some((src, t));
                            self.msg = None;
                        }
                    }
                    KeyCode::Up | KeyCode::Char('k') => self.rec_cursor = self.rec_cursor.saturating_sub(1),
                    KeyCode::Down | KeyCode::Char('j') => self.rec_cursor = (self.rec_cursor + 1).min(self.view.len().saturating_sub(1)),
                    KeyCode::PageUp => self.rec_cursor = self.rec_cursor.saturating_sub(15),
                    KeyCode::PageDown => self.rec_cursor = (self.rec_cursor + 15).min(self.view.len().saturating_sub(1)),
                    KeyCode::Char(' ') => {
                        if let (Some(&i), Some((_, l))) = (self.view.get(self.rec_cursor), &self.listing)
                            && l.items[i].condition.recoverable()
                            && !self.checked.remove(&i)
                        {
                            self.checked.insert(i);
                        }
                        self.rec_cursor = (self.rec_cursor + 1).min(self.view.len().saturating_sub(1));
                    }
                    KeyCode::Char('v') => {
                        let cur = self.view.get(self.rec_cursor).copied();
                        if self.peek.as_ref().map(|p| p.0) == cur {
                            self.peek = None;
                        } else if let (Some(i), Some((src, l))) = (cur, &self.listing) {
                            // Read in the background: a failing disk can take
                            // seconds per sector.
                            if let Some(t) = &self.peek_job {
                                t.stop();
                            }
                            let (src, l) = (src.clone(), l.clone());
                            self.peek = Some((i, "Reading…".into(), None, Vec::new()));
                            self.peek_job = Some(Task::spawn(move |_| Ok(peek(&src, &l, i))));
                        }
                    }
                    KeyCode::Char('/') => self.start_input(Input::Filter),
                    KeyCode::Char('A') => {
                        self.rec_all = !self.rec_all;
                        self.rec_cursor = 0;
                    }
                    KeyCode::Char('e') => self.start_input(Input::RecDest),
                    KeyCode::Char('S') => {
                        let ex = self.listing.as_ref().and_then(|(s, _)| s.disk.clone());
                        if let Some(d) = suggest_dir(disks, ex.as_deref()) {
                            self.rec_dest = d.join("Recovered files").display().to_string();
                        }
                    }
                    KeyCode::Char('x') | KeyCode::Esc => {
                        if let Some((_, t)) = &self.rec_list {
                            t.stop();
                        }
                        if let Some(t) = &self.rec_job {
                            t.stop();
                        }
                    }
                    KeyCode::Char('s') if !busy => {
                        let (src, l) = self.listing.clone()?;
                        let picks: Vec<usize> = self.checked.iter().copied().collect();
                        if picks.is_empty() {
                            self.msg = Some(("Tick files with space first.".into(), true));
                            return None;
                        }
                        let bytes = picks.iter().map(|&i| l.items[i].size).sum();
                        let dest = PathBuf::from(&self.rec_dest);
                        let problems = recover::dest_problems(&dest, &src, bytes, disks);
                        if !problems.is_empty() {
                            self.msg = Some((problems.join("; "), true));
                            return None;
                        }
                        self.rec_job = Some(Task::spawn(move |t| {
                            recover::with_volume(&src, |vol| {
                                recover::recover(vol, &l, &picks, &dest, |b| {
                                    t.done.store(b, Relaxed);
                                    !t.cancelled()
                                })
                            })
                            .map_err(|e| e.to_string())
                        }));
                    }
                    _ => {}
                }
            }
            Page::Report => match k.code {
                KeyCode::Char('e') => self.start_input(Input::ReportPath),
                KeyCode::Enter if self.rep_job.is_none() => {
                    let (d, h, path) = (disks.to_vec(), health.clone(), PathBuf::from(&self.rep_path));
                    let mut all = extras.to_vec();
                    all.extend(self.done.iter().cloned());
                    self.rep_job = Some(Task::spawn(move |_| {
                        let infos = report::gather(&d, &h);
                        report::save(&path, &report::html(&infos, &all)).map_err(|e| format!("{}: {e}", path.display()))?;
                        Ok(path)
                    }));
                    self.msg = None;
                }
                _ => {}
            },
        }
        None
    }

    fn current_style(&self) -> Option<Style> {
        if self.lost_style.is_some() {
            return self.lost_style;
        }
        let scan = self.lost_scan.as_ref()?;
        let table = scan.table.lock().unwrap().clone()?;
        let found = scan.found.lock().unwrap().clone();
        let chosen: Vec<usize> = self.lost_chosen.iter().copied().filter(|&i| i < found.len()).collect();
        Some(lost::suggested_style(&table, &found, &chosen))
    }

    // ------------------------------------------------------------ drawing

    pub fn draw(&mut self, f: &mut Frame, area: Rect, disks: &[Disk], disk_sel: usize, health: &HashMap<String, Result<Health, String>>) {
        let [bar, body, input] = Layout::vertical([Constraint::Length(2), Constraint::Min(0), Constraint::Length(if self.input.is_some() || self.msg.is_some() { 2 } else { 0 })]).areas(area);
        let mut spans = Vec::new();
        for (p, k, label) in PAGES {
            let text = format!(" {k} {label} ");
            spans.push(if p == self.page { Span::from(text).fg(ACCENT).reversed() } else { Span::styled(text, DIM) });
            spans.push(Span::raw(" "));
        }
        f.render_widget(Paragraph::new(Line::from(spans)), bar);
        let disk = disks.get(disk_sel);
        let lines = match self.page {
            Page::Assistant => self.assistant_lines(disk, health),
            Page::Info => self.info_lines(disk, health),
            Page::Map => self.map_lines(disk),
            Page::Image => self.image_lines(disks, body),
            Page::Lost => self.lost_lines(disk, body.height as usize),
            Page::Files => self.files_lines(body.height as usize),
            Page::Report => self.report_lines(),
        };
        let gauge = match self.page {
            Page::Image => self.img_job.as_ref().filter(|j| !j.is_finished()).map(|j| j.fraction()),
            Page::Lost => self.lost_scan.as_ref().filter(|s| !s.is_finished()).map(|s| s.fraction()),
            Page::Files => self.rec_list.as_ref().map(|(_, t)| t.fraction() as f64),
            _ => None,
        };
        let body = if let Some(frac) = gauge {
            let [g, rest] = Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(body);
            f.render_widget(Gauge::default().ratio(frac.clamp(0.0, 1.0)).gauge_style(TStyle::new().fg(ACCENT)), g);
            rest
        } else {
            body
        };
        f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), body);
        if let Some(i) = self.input {
            f.render_widget(Paragraph::new(Line::from(vec![Span::from(format!("{}: ", i.label())).fg(ACCENT), Span::raw(format!("{}▏", self.buf))])), input);
        } else if let Some((m, bad)) = &self.msg {
            f.render_widget(Paragraph::new(Span::from(m.clone()).fg(if *bad { Color::Red } else { Color::Green })).wrap(Wrap { trim: true }), input);
        }
    }

    fn assistant_lines(&self, disk: Option<&Disk>, health: &HashMap<String, Result<Health, String>>) -> Vec<Line<'static>> {
        let mut out = Vec::new();
        if !self.sit_open {
            out.push(Line::from("What happened?").bold());
            out.push(Line::raw(""));
            for (i, s) in Situation::ALL.iter().enumerate() {
                let sel = i == self.sit;
                out.push(Line::from(vec![Span::raw(if sel { "▸ " } else { "  " }), if sel { Span::from(s.title()).fg(ACCENT).bold() } else { Span::raw(s.title()) }]));
                out.push(Line::styled(format!("    {}", s.blurb()), DIM));
            }
            return out;
        }
        let sit = Situation::ALL[self.sit];
        out.push(Line::from(sit.title()).bold());
        if let Some(d) = disk.filter(|_| sit != Situation::NotDetected) {
            out.push(Line::styled(format!("Drive: {} {} {} (←→ to change)", d.name, d.model, human(d.size)), DIM));
        }
        out.push(Line::raw(""));
        let ctx = assistant::Context {
            health: disk.and_then(|d| health.get(&d.name)).and_then(|h| h.as_ref().ok()).map(|h| h.status),
            trim: self.info.as_ref().filter(|(n, _)| disk.is_some_and(|d| &d.name == n)).and_then(|(_, i)| i.trim),
            disk: disk.cloned().filter(|_| sit != Situation::NotDetected),
        };
        let mut n = 0;
        for st in assistant::steps(sit, &ctx) {
            let head = if st.caution {
                Span::from(format!(" ! {}", st.title)).fg(Color::Yellow).bold()
            } else {
                n += 1;
                Span::from(format!(" {n}. {}", st.title)).bold()
            };
            let mut l = vec![head];
            if let Some(t) = st.tool {
                l.push(Span::from(format!("   → {} [{}]", t.label(), tool_key(t))).fg(ACCENT));
            }
            out.push(Line::from(l));
            out.push(Line::styled(format!("    {}", st.detail), DIM));
        }
        out
    }

    fn info_lines(&mut self, disk: Option<&Disk>, health: &HashMap<String, Result<Health, String>>) -> Vec<Line<'static>> {
        let Some(d) = disk else { return vec![Line::raw("No disk.")] };
        if self.info.as_ref().is_none_or(|(n, _)| n != &d.name) {
            let h = health.get(&d.name).and_then(|h| h.as_ref().ok());
            self.info = Some((d.name.clone(), identity::read(d, h)));
        }
        let id = &self.info.as_ref().unwrap().1;
        let mut out = vec![Line::from(format!("{}  {}  (←→ disk)", d.name, d.model)).bold(), Line::raw("")];
        for n in &id.notes {
            out.push(Line::from(format!("! {n}")).fg(Color::Yellow));
        }
        for s in &id.sections {
            out.push(Line::raw(""));
            out.push(Line::from(s.title).fg(ACCENT).bold());
            for (k, v) in &s.facts {
                out.push(Line::from(vec![Span::styled(format!("  {k:<24}"), DIM), Span::raw(v.clone())]));
            }
        }
        out
    }

    fn map_lines(&mut self, disk: Option<&Disk>) -> Vec<Line<'static>> {
        let Some(d) = disk else { return vec![Line::raw("No disk.")] };
        if self.map.as_ref().is_none_or(|(n, _)| n != &d.name) {
            self.map = Some((d.name.clone(), layout::read(d)));
        }
        let m = &self.map.as_ref().unwrap().1;
        let mut out = vec![
            Line::from(format!("{}  {}  ·  {} table{}  (←→ disk, ⏎ find lost partitions)", d.name, d.model, m.style, m.disk_id.as_ref().map_or(String::new(), |i| format!(" · {i}")))).bold(),
            Line::raw(""),
        ];
        for w in &m.warnings {
            out.push(Line::from(format!("! {w}")).fg(Color::Yellow));
        }
        for r in &m.rows {
            let title = match (r.kind, r.number) {
                (RowKind::Free, _) => "free".to_string(),
                (RowKind::Whole, _) => "whole".to_string(),
                (_, Some(n)) => format!("#{n}"),
                _ => r.name.clone(),
            };
            let label = r.probe.as_ref().and_then(|p| p.label.clone()).map_or(String::new(), |l| format!(" \"{l}\""));
            let style = if r.kind == RowKind::Free { DIM } else { TStyle::new() };
            out.push(Line::styled(
                format!(
                    "{title:<7}{:>9} at {:>9}  {:<12}{label}  {}  {}",
                    human(r.size),
                    human(r.start),
                    r.fs_label(),
                    r.mount.clone().unwrap_or_default(),
                    if r.kind == RowKind::Partition { r.align.label() } else { "" }
                ),
                style,
            ));
            if r.kind == RowKind::Partition && m.detailed {
                out.push(Line::styled(format!("       {}{}", r.type_label, if r.name.is_empty() { String::new() } else { format!(" · \"{}\"", r.name) }), DIM));
            }
            for s in &r.stack {
                out.push(Line::styled(format!("       ↳ {}", s.trim()), DIM));
            }
            for n in &r.notes {
                out.push(Line::from(format!("       ! {n}")).fg(Color::Yellow));
            }
        }
        if !m.detailed {
            out.push(Line::raw(""));
            out.push(Line::styled(format!("Filesystem details need admin ({}).", diskscope_core::ELEVATE_HINT), DIM));
        }
        out
    }

    fn image_lines(&self, disks: &[Disk], area: Rect) -> Vec<Line<'static>> {
        let src = sources(disks);
        let mut out = vec![
            Line::styled("Copies a disk to an image: readable areas first, bad areas later, sector by sector. Resumable; the map file works with GNU ddrescue.", DIM),
            Line::raw(""),
            Line::from("Copy from (↑↓):").bold(),
        ];
        for (i, s) in src.iter().enumerate() {
            let sel = i == self.img_src;
            out.push(Line::from(vec![Span::raw(if sel { " ▸ " } else { "   " }), if sel { Span::from(s.label.clone()).fg(ACCENT) } else { Span::raw(s.label.clone()) }]));
        }
        out.push(Line::raw(""));
        out.push(Line::from(vec![Span::from("Save as (e, S suggest): ").bold(), Span::raw(if self.img_dest.is_empty() { "—".to_string() } else { self.img_dest.clone() })]));
        if let Some(p) = &self.img_plan {
            out.push(Line::raw(""));
            for l in p.describe().lines() {
                out.push(if l.starts_with('✗') {
                    Line::from(l.to_string()).fg(Color::Red)
                } else if l.starts_with('!') {
                    Line::from(l.to_string()).fg(Color::Yellow)
                } else {
                    Line::raw(l.to_string())
                });
            }
            out.push(Line::from(if p.ok() { "Press ⏎ again to start." } else { "Fix the problems above, then ⏎ to check again." }).fg(ACCENT));
        }
        if let Some(j) = &self.img_job {
            out.push(Line::raw(""));
            if let Some(e) = j.error.lock().unwrap().clone() {
                out.push(Line::from(format!("Imaging failed: {e}")).fg(Color::Red));
            } else {
                out.push(Line::from(format!("{} · {} · {}/s · {} read errors", if j.is_finished() { "Finished" } else { j.phase() }, j.summary(), human(j.speed() as u64), j.read_errors.load(Relaxed))).bold());
                // One character per slice of the disk.
                let map = j.map.lock().unwrap().clone();
                let w = area.width.saturating_sub(2).max(10) as u64;
                let per = map.size.div_ceil(w * 2).max(1);
                for row in 0..2 {
                    let spans: Vec<Span> = (0..w)
                        .map(|c| {
                            let a = (row * w + c) * per;
                            let st = if a >= map.size { St::Finished } else { map.worst(a, (a + per).min(map.size)) };
                            let col = match st {
                                St::Finished => Color::Green,
                                St::NonTried => Color::DarkGray,
                                St::Bad => Color::Red,
                                _ => Color::Yellow,
                            };
                            Span::from("█").fg(col)
                        })
                        .collect();
                    out.push(Line::from(spans));
                }
                if j.is_finished() {
                    out.push(Line::styled(format!("Next: l (lost partitions) or f (recover files) with image {}", j.plan.dest.display()), DIM));
                }
            }
        }
        out
    }

    fn lost_lines(&self, disk: Option<&Disk>, height: usize) -> Vec<Line<'static>> {
        let target = if self.lost_image.is_empty() { disk.map_or("—".into(), |d| format!("{} {} {} (←→)", d.name, d.model, human(d.size))) } else { format!("image {} (o)", self.lost_image) };
        let mut out = vec![
            Line::styled("Finds partitions missing from the table: backup GPT, filesystem headers, NTFS backup boot sectors. Only reads.", DIM),
            Line::from(vec![Span::from("Scan: ").bold(), Span::raw(target)]),
            Line::raw(""),
        ];
        let Some(s) = &self.lost_scan else {
            out.push(Line::from("Press ⏎ to scan.").fg(ACCENT));
            return out;
        };
        if let Some(e) = s.error.lock().unwrap().clone() {
            out.push(Line::from(format!("Scan failed: {e}")).fg(Color::Red));
            return out;
        }
        let found = s.found.lock().unwrap().clone();
        if !s.is_finished() {
            out.push(Line::raw(format!("Scanning… {} of {}", human(s.done.load(Relaxed)), human(s.total))));
        } else if let Some(t) = s.table.lock().unwrap().as_ref()
            && let Some(r) = &t.read_only
        {
            out.push(Line::from(format!("Current table: {r}")).fg(Color::Yellow));
        }
        let skip = self.lost_cursor.saturating_sub(height.saturating_sub(12));
        for (i, x) in found.iter().enumerate().skip(skip).take(height.saturating_sub(9)) {
            let mark = if self.lost_chosen.contains(&i) { "[x]" } else { "[ ]" };
            let status = if x.listed { "in table" } else { "missing" };
            let line = format!("{} {mark} {}  — {status}", if i == self.lost_cursor { "▸" } else { " " }, x.describe());
            out.push(if i == self.lost_cursor { Line::from(line).fg(ACCENT) } else { Line::raw(line) });
        }
        if s.is_finished() {
            out.push(Line::raw(""));
            if found.is_empty() {
                out.push(Line::raw("Nothing found."));
            } else {
                let style = self.current_style().map_or("GPT", Style::label);
                out.push(Line::from(format!("Table to write: {style} (t to switch).  w = review the restore in the Partitions tab (dry run, table backed up first)")).fg(ACCENT));
            }
        }
        out
    }

    fn files_lines(&mut self, height: usize) -> Vec<Line<'static>> {
        let srcs = self.rec_sources.clone().unwrap_or_default();
        let src = srcs.get(self.rec_sel);
        let mut out = vec![Line::from(vec![
            Span::from("Volume (←→, g refresh, o image): ").bold(),
            Span::raw(src.map_or("no NTFS, FAT, exFAT or ext4 volume found".into(), |s| s.label.clone())),
        ])];
        if src.is_some_and(|s| s.ssd) {
            out.push(Line::from("! SSD: with TRIM, deleted files are usually erased (zeros, or random bytes on BitLocker), even when rated Good.").fg(Color::Yellow));
        }
        if let Some((_, t)) = &self.rec_list {
            out.push(Line::raw(if self.carving {
{
                let (d, n) = (t.done.load(Relaxed), t.total.load(Relaxed));
                let eta = diskscope_core::units::time_left(d, n, t.elapsed_secs()).map(|e| format!(" · {e}")).unwrap_or_default();
                format!("Searching by content… {} of {} · {} found{eta} (x stops)", human(d), human(n), t.note())
            }
            } else {
                format!("Reading the file table… {} records", t.done.load(Relaxed))
            }));
            return out;
        }
        let Some((_, l)) = self.listing.clone() else {
            out.push(Line::from(if src.is_some_and(|s| s.raw) {
                "No readable filesystem: press c to search by content (photos, videos, documents)."
            } else if src.is_some() {
                "Press ⏎ to read the file list, or c to search by content."
            } else { "No NTFS, FAT, exFAT or ext4 volume found here (unmounted ones need admin). Press o to open a disk or partition image." }).fg(ACCENT));
            return out;
        };
        let key = (self.filter.to_lowercase(), self.rec_all, Arc::as_ptr(&l) as usize);
        if self.view_key.as_ref() != Some(&key) {
            let mut v: Vec<usize> = (0..l.items.len())
                .filter(|&i| {
                    let it = &l.items[i];
                    (key.1 || it.deleted) && (key.0.is_empty() || it.name.to_lowercase().contains(&key.0) || it.folder.to_lowercase().contains(&key.0))
                })
                .collect();
            v.sort_by_key(|&i| (l.items[i].condition.rank(), std::cmp::Reverse(l.items[i].size)));
            self.view = v;
            self.view_key = Some(key);
            self.rec_cursor = self.rec_cursor.min(self.view.len().saturating_sub(1));
        }
        let bytes: u64 = self.checked.iter().map(|&i| l.items[i].size).sum();
        out.push(Line::from(format!(
            "{} shown of {} files ({} deleted){}  ·  {} ticked, {}",
            self.view.len(),
            l.items.len(),
            l.deleted,
            if self.filter.is_empty() { String::new() } else { format!(" · filter \"{}\"", self.filter) },
            self.checked.len(),
            human(bytes)
        )));
        let cur = self.view.get(self.rec_cursor).copied();
        let peek = self.peek.as_ref().filter(|p| Some(p.0) == cur);
        let peek_rows = peek.map_or(0, |p| p.3.len() + 2);
        let rows = height.saturating_sub(8 + peek_rows).max(3);
        let skip = self.rec_cursor.saturating_sub(rows.saturating_sub(1));
        for (k, &i) in self.view.iter().enumerate().skip(skip).take(rows) {
            let it = &l.items[i];
            let mark = if self.checked.contains(&i) { "[x]" } else if it.condition.recoverable() { "[ ]" } else { " - " };
            let col = match it.condition {
                recover::Condition::Good => Color::Green,
                recover::Condition::Partial(_) | recover::Condition::Empty => Color::Yellow,
                _ => Color::Red,
            };
            let sel = k == self.rec_cursor;
            out.push(Line::from(vec![
                Span::raw(if sel { "▸" } else { " " }),
                Span::raw(format!("{mark} ")),
                Span::from("● ").fg(col),
                Span::raw(format!("{:>9}  ", human(it.size))),
                if sel { Span::from(it.path()).fg(ACCENT) } else { Span::raw(it.path()) },
                Span::styled(format!("  {}{}", it.condition.label(), if it.deleted { "" } else { " · exists" }), DIM),
            ]));
        }
        if let Some((_, verdict, good, lines)) = peek {
            let c = match good {
                Some(true) => Color::Green,
                Some(false) => Color::Red,
                None => Color::DarkGray,
            };
            out.push(Line::from(format!("  {verdict}")).fg(c));
            for l in lines {
                out.push(Line::styled(format!("  {l}"), DIM));
            }
            out.push(Line::raw(""));
        }
        out.push(Line::from(vec![Span::from("Save to (e, S suggest): ").bold(), Span::raw(if self.rec_dest.is_empty() { "—".into() } else { self.rec_dest.clone() }), Span::styled("   s = recover ticked files", DIM)]));
        if let Some(t) = &self.rec_job {
            out.push(Line::raw(format!("Copying… {}", human(t.done.load(Relaxed)))));
        }
        out
    }

    fn report_lines(&self) -> Vec<Line<'static>> {
        let mut out = vec![
            Line::styled("One HTML file with every drive's health, SMART attributes, details and storage map, plus scans from this session. Includes serial numbers.", DIM),
            Line::raw(""),
            Line::from(vec![Span::from("Save as (e): ").bold(), Span::raw(self.rep_path.clone())]),
            Line::raw(""),
        ];
        out.push(if self.rep_job.is_some() { Line::raw("Reading every drive…") } else { Line::from("Press ⏎ to create the report.").fg(ACCENT) });
        out
    }
}

/// A "v" preview: file index, verdict text, good news?, lines to show.
type Peek = (usize, String, Option<bool>, Vec<String>);

/// The verdict and first lines (text or hex) of file `i`: 64 KiB at most.
fn peek(src: &recover::Source, l: &Listing, i: usize) -> Peek {
    use diskscope_core::preview;
    let it = &l.items[i];
    match recover::with_volume(src, |v| recover::read_item(v, l, i, 64 << 10)) {
        Ok((bytes, _)) => {
            let v = preview::verdict(&it.name, &bytes);
            let body = if v == preview::Verdict::Text { preview::text(&bytes, 8) } else { preview::hex(&bytes, 128) };
            (i, v.message(), v.good(), body.lines().map(str::to_string).collect())
        }
        Err(e) => (i, format!("Could not read it: {e}"), Some(false), Vec::new()),
    }
}

/// Volumes with a filesystem first, then whole disks for a content search.
fn all_sources(disks: &[diskscope_core::drives::Disk]) -> Vec<recover::Source> {
    let mut v = recover::sources(disks);
    v.extend(recover::disk_sources(disks));
    v
}

