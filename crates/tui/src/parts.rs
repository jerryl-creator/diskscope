//! Partitions tab: state, dialogs and keys. Every edit is queued in the
//! editor (dry run); only the Write dialog's `y` touches the disk.

use disksight_core::drives::Disk;
use disksight_core::partition::{self as pt, Editor, Op, Style, Target, io as ptio};
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use disksight_core::task::Task;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Row {
    Part(u32),
    Free(pt::Free),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Size,
    Type,
    Name,
}

pub enum FormKind {
    New(pt::Free),
    Grow(u32),
    Rename(u32),
    Type(u32),
}

pub struct Form {
    pub kind: FormKind,
    pub size: String,
    pub name: String,
    pub type_idx: usize,
    pub field: usize,
    pub error: Option<String>,
}

impl Form {
    pub fn fields(&self, style: Style) -> Vec<Field> {
        match self.kind {
            FormKind::New(_) if style == Style::Gpt => vec![Field::Size, Field::Type, Field::Name],
            FormKind::New(_) => vec![Field::Size, Field::Type],
            FormKind::Grow(_) => vec![Field::Size],
            FormKind::Rename(_) => vec![Field::Name],
            FormKind::Type(_) => vec![Field::Type],
        }
    }
    pub fn title(&self) -> String {
        match self.kind {
            FormKind::New(_) => "New partition".into(),
            FormKind::Grow(n) => format!("Grow partition #{n}"),
            FormKind::Rename(n) => format!("Rename partition #{n}"),
            FormKind::Type(n) => format!("Type of partition #{n}"),
        }
    }
}

pub enum Dialog {
    Form(Form),
    NewTable,
    Write(Box<pt::WritePlan>),
    Restore(Box<ptio::RestorePlan>),
    /// Path prompt: open an image (`restore == false`) or pick a backup.
    Path { restore: bool, text: String, error: Option<String> },
    Info { title: String, text: String, bad: bool },
    /// Filesystems being grown after a table write: the write's report.
    Growing { task: Arc<Task<Vec<String>>>, text: String },
}

#[derive(Default)]
pub struct Parts {
    /// When set, the tab edits this image file instead of a disk.
    pub image: Option<PathBuf>,
    pub editor: Option<Result<Editor, String>>,
    pub blockers: Vec<String>,
    pub row: usize,
    pub dialog: Option<Dialog>,
}

impl Parts {
    /// Loads a disk (or image) and queues `ops` as a dry run (restore
    /// from the lost-partition scan). Returns a message for the status line.
    pub fn queue(&mut self, disk: Option<&Disk>, image: Option<PathBuf>, ops: Vec<Op>) -> String {
        self.image = image;
        self.load(disk);
        let Some(Ok(ed)) = &mut self.editor else { return "could not open the partition table".into() };
        ed.clear();
        let errors: Vec<String> = ops.into_iter().filter_map(|op| ed.push(op).err()).collect();
        if errors.is_empty() {
            "Restore queued: review it, then press w to write".into()
        } else {
            format!("✗ {}", errors.join("; "))
        }
    }

    pub fn target(&self, disk: Option<&Disk>) -> Result<Target, String> {
        match &self.image {
            Some(p) => Target::image(p).map_err(|e| format!("{}: {e}", p.display())),
            None => disk.map(Target::disk).ok_or_else(|| "no disk selected".to_string()),
        }
    }

    pub fn load(&mut self, disk: Option<&Disk>) {
        self.row = 0;
        match self.target(disk) {
            Ok(t) => {
                self.blockers = pt::safety::blockers(&t);
                self.editor = Some(Editor::open(t).map_err(|e| e.to_string()));
            }
            Err(e) => {
                self.blockers.clear();
                self.editor = Some(Err(e));
            }
        }
    }

    pub fn ed(&self) -> Option<&Editor> {
        self.editor.as_ref()?.as_ref().ok()
    }
    fn ed_mut(&mut self) -> Option<&mut Editor> {
        self.editor.as_mut()?.as_mut().ok()
    }

    pub fn pending(&self) -> bool {
        self.ed().is_some_and(|e| !e.ops.is_empty())
    }

    pub fn rows(&self) -> Vec<Row> {
        let Some(ed) = self.ed() else { return Vec::new() };
        let t = &ed.current;
        let mut rows: Vec<(u64, Row)> = t
            .entries
            .iter()
            .map(|e| (e.start, Row::Part(e.number)))
            .chain(t.free().into_iter().map(|f| (f.start, Row::Free(f))))
            .collect();
        rows.sort_by_key(|r| r.0);
        rows.into_iter().map(|r| r.1).collect()
    }

    fn selected(&self) -> Option<Row> {
        self.rows().get(self.row).copied()
    }

    fn push(&mut self, op: Op) -> Result<(), String> {
        let ed = self.ed_mut().ok_or("no partition table loaded")?;
        ed.push(op)?;
        let n = self.rows().len();
        self.row = self.row.min(n.saturating_sub(1));
        Ok(())
    }

    /// Main-view keys. Returns a status message to flash.
    pub fn key(&mut self, k: KeyEvent, disk: Option<&Disk>) -> Option<String> {
        if self.dialog.is_some() {
            return self.dialog_key(k, disk);
        }
        let n = self.rows().len();
        let style = self.ed().and_then(|e| e.current.style);
        match k.code {
            KeyCode::Up | KeyCode::Char('k') => self.row = self.row.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => self.row = (self.row + 1).min(n.saturating_sub(1)),
            KeyCode::Char('n') => match self.selected() {
                Some(Row::Free(f)) => {
                    self.dialog = Some(Dialog::Form(Form {
                        kind: FormKind::New(f),
                        size: "max".into(),
                        name: String::new(),
                        type_idx: 0,
                        field: 0,
                        error: None,
                    }))
                }
                _ => return Some("Select a free-space row to create a partition".into()),
            },
            KeyCode::Char('d') | KeyCode::Delete => {
                if let Some(Row::Part(num)) = self.selected() {
                    return Some(match self.push(Op::Delete { number: num }) {
                        Ok(()) => format!("Queued: delete #{num} (not written yet)"),
                        Err(e) => e,
                    });
                }
            }
            KeyCode::Char('g') | KeyCode::Char('e') | KeyCode::Char('t') => {
                let Some(Row::Part(num)) = self.selected() else {
                    return Some("Select a partition first".into());
                };
                let kind = match k.code {
                    KeyCode::Char('g') => FormKind::Grow(num),
                    KeyCode::Char('e') => {
                        if style == Some(Style::Mbr) {
                            return Some("MBR partitions cannot have names".into());
                        }
                        FormKind::Rename(num)
                    }
                    _ => FormKind::Type(num),
                };
                let name = self
                    .ed()
                    .and_then(|e| e.current.entry(num))
                    .map(|e| e.name.clone())
                    .unwrap_or_default();
                self.dialog = Some(Dialog::Form(Form {
                    kind,
                    size: "max".into(),
                    name,
                    type_idx: 0,
                    field: 0,
                    error: None,
                }));
            }
            KeyCode::Char('b') => {
                if let Some(Row::Part(num)) = self.selected() {
                    let on = !self
                        .ed()
                        .and_then(|e| e.current.entry(num))
                        .is_some_and(|e| e.bootable);
                    return self.push(Op::SetBootable { number: num, on }).err();
                }
            }
            KeyCode::Char('T') => self.dialog = Some(Dialog::NewTable),
            KeyCode::Char('u') => {
                if let Some(ed) = self.ed_mut() {
                    ed.undo();
                    return Some("Undid last change".into());
                }
            }
            KeyCode::Char('c') => {
                if let Some(ed) = self.ed_mut() {
                    ed.clear();
                    return Some("Cleared all pending changes".into());
                }
            }
            KeyCode::Char('w') => {
                if let Some(ed) = self.ed() {
                    self.dialog = Some(Dialog::Write(Box::new(ed.plan())));
                }
            }
            KeyCode::Char('o') => {
                self.dialog = Some(Dialog::Path {
                    restore: false,
                    text: self.image.as_ref().map_or(String::new(), |p| p.display().to_string()),
                    error: None,
                })
            }
            KeyCode::Char('O') => {
                if self.image.take().is_some() {
                    self.load(disk);
                    return Some("Back to physical disks".into());
                }
            }
            KeyCode::Char('R') => {
                let dir = ptio::backup_dir();
                self.dialog = Some(Dialog::Path {
                    restore: true,
                    text: format!("{}{}", dir.display(), std::path::MAIN_SEPARATOR),
                    error: None,
                })
            }
            KeyCode::Char('r') => {
                if self.pending() {
                    return Some("Pending changes: press c to clear them before reloading".into());
                }
                self.load(disk);
                return Some("Reloaded partition table".into());
            }
            _ => {}
        }
        None
    }

    /// Called every tick: shows the result of a finished filesystem grow.
    pub fn tick(&mut self) {
        if let Some(Dialog::Growing { task, text }) = &self.dialog
            && let Some(r) = task.take()
        {
            let lines = r.unwrap_or_else(|e| vec![format!("✗ {e}")]);
            let text = format!("{text}\n\n{}", lines.join("\n"));
            self.dialog = Some(Dialog::Info { title: "Written".into(), text, bad: false });
        }
    }

    fn dialog_key(&mut self, k: KeyEvent, disk: Option<&Disk>) -> Option<String> {
        let dialog = self.dialog.take()?;
        if matches!(dialog, Dialog::Growing { .. }) {
            self.dialog = Some(dialog); // not closable while it runs
            return None;
        }
        if k.code == KeyCode::Esc {
            return None;
        }
        match dialog {
            Dialog::Info { .. } | Dialog::Growing { .. } => None,
            Dialog::NewTable => {
                let style = match k.code {
                    KeyCode::Char('g') => Style::Gpt,
                    KeyCode::Char('m') => Style::Mbr,
                    _ => {
                        self.dialog = Some(Dialog::NewTable);
                        return None;
                    }
                };
                Some(match self.push(Op::NewTable(style)) {
                    Ok(()) => format!("Queued: new {} table (not written yet)", style.label()),
                    Err(e) => e,
                })
            }
            Dialog::Write(plan) => {
                if k.code == KeyCode::Char('y') && plan.ok() {
                    let report = ptio::apply(&plan);
                    self.load(disk);
                    self.dialog = Some(match report {
                        Ok(r) => Dialog::Info {
                            title: "Written".into(),
                            text: format!(
                                "The new partition table was written and verified.\nBackup of the old table: {}\n{}",
                                r.backup.display(),
                                match r.reloaded {
                                    None => String::new(),
                                    Some(Ok(())) => "The OS has re-read the table.".to_string(),
                                    Some(Err(e)) => format!("✗ {e}"),
                                }
                            ),
                            bad: false,
                        },
                        Err(e) => Dialog::Info { title: "Not written".into(), text: format!("✗ {e}"), bad: true },
                    });
                    if !plan.grow.is_empty()
                        && let Some(Dialog::Info { text, bad: false, .. }) = self.dialog.take()
                    {
                        let task = Task::spawn(move |t| Ok(pt::fsgrow::run_all(&plan, &mut |n| t.set_note(n))));
                        self.dialog = Some(Dialog::Growing { task, text });
                    }
                } else if k.code != KeyCode::Char('n') {
                    self.dialog = Some(Dialog::Write(plan));
                }
                None
            }
            Dialog::Restore(plan) => {
                if k.code == KeyCode::Char('y') && plan.ok() {
                    let report = ptio::restore(&plan);
                    self.load(disk);
                    self.dialog = Some(match report {
                        Ok(r) => Dialog::Info {
                            title: "Restored".into(),
                            text: format!(
                                "The partition table was restored and verified.\nThe table it replaced was backed up to {}",
                                r.backup.display()
                            ),
                            bad: false,
                        },
                        Err(e) => Dialog::Info { title: "Not restored".into(), text: format!("✗ {e}"), bad: true },
                    });
                } else if k.code != KeyCode::Char('n') {
                    self.dialog = Some(Dialog::Restore(plan));
                }
                None
            }
            Dialog::Path { restore, mut text, mut error } => {
                match k.code {
                    KeyCode::Backspace => {
                        text.pop();
                    }
                    KeyCode::Char(c) => text.push(c),
                    KeyCode::Enter => {
                        let p = PathBuf::from(text.trim());
                        if restore {
                            match self.target(disk).and_then(|t| {
                                ptio::restore_plan(&p, &t).map_err(|e| e.to_string())
                            }) {
                                Ok(plan) => {
                                    self.dialog = Some(Dialog::Restore(Box::new(plan)));
                                    return None;
                                }
                                Err(e) => error = Some(e),
                            }
                        } else {
                            match Target::image(&p) {
                                Ok(_) => {
                                    self.image = Some(p);
                                    self.load(disk);
                                    return Some("Opened image (O returns to disks)".into());
                                }
                                Err(e) => error = Some(e.to_string()),
                            }
                        }
                    }
                    _ => {}
                }
                self.dialog = Some(Dialog::Path { restore, text, error });
                None
            }
            Dialog::Form(mut f) => {
                let Some(style) = self.ed().and_then(|e| e.current.style) else {
                    return Some("Create a partition table first (T)".into());
                };
                let fields = f.fields(style);
                let kinds = pt::kinds_for(style);
                let field = fields[f.field.min(fields.len() - 1)];
                match k.code {
                    KeyCode::Tab | KeyCode::Down => f.field = (f.field + 1) % fields.len(),
                    KeyCode::BackTab | KeyCode::Up => f.field = (f.field + fields.len() - 1) % fields.len(),
                    KeyCode::Left if field == Field::Type => {
                        f.type_idx = (f.type_idx + kinds.len() - 1) % kinds.len()
                    }
                    KeyCode::Right if field == Field::Type => f.type_idx = (f.type_idx + 1) % kinds.len(),
                    KeyCode::Backspace => {
                        match field {
                            Field::Size => f.size.pop(),
                            Field::Name => f.name.pop(),
                            Field::Type => None,
                        };
                    }
                    KeyCode::Char(c) => match field {
                        Field::Size => f.size.push(c),
                        Field::Name => f.name.push(c),
                        Field::Type => {}
                    },
                    KeyCode::Enter => match self.submit(&f, &kinds) {
                        Ok(msg) => return Some(msg),
                        Err(e) => f.error = Some(e),
                    },
                    _ => {}
                }
                self.dialog = Some(Dialog::Form(f));
                None
            }
        }
    }

    fn submit(&mut self, f: &Form, kinds: &[pt::Kind]) -> Result<String, String> {
        let t = &self.ed().ok_or("no partition table loaded")?.current;
        let kind = kinds[f.type_idx % kinds.len()];
        let op = match f.kind {
            FormKind::New(free) => t.create_op(free, &f.size, kind, &f.name)?,
            FormKind::Grow(n) => t.grow_op(n, &f.size)?,
            FormKind::Rename(n) => Op::Rename { number: n, name: f.name.trim().to_string() },
            FormKind::Type(n) => Op::SetType { number: n, kind },
        };
        let desc = op.describe(t);
        self.push(op)?;
        Ok(format!("Queued: {desc} (not written yet)"))
    }
}
