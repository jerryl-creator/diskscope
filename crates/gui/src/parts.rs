//! Partitions view (egui). Edits are queued in a core `Editor` (dry run);
//! only the Write dialog's button touches the disk.

use disksight_core::{t, tf};
use disksight_core::drives::Disk;
use disksight_core::partition::{self as pt, Editor, Op, Style, Target, io as ptio};
use disksight_core::units::human;
use eframe::egui::{self, RichText};
use std::path::PathBuf;
use std::sync::Arc;
use disksight_core::task::Task;

use crate::icons;
use crate::theme::{self, GREEN, RED, YELLOW, card, pal};
use crate::widgets;

#[derive(Clone, Copy)]
enum FormKind {
    New(pt::Free),
    Grow(u32),
    Rename(u32),
    Type(u32),
}

enum Dialog {
    Form { kind: FormKind, size: String, name: String, type_idx: usize, error: Option<String> },
    NewTable,
    Write(Box<pt::WritePlan>),
    RestorePath { text: String, error: Option<String> },
    Restore(Box<ptio::RestorePlan>),
    Info { title: String, text: String, bad: bool },
    /// Filesystems being grown after a table write: the write's report so far.
    Growing { task: Arc<Task<Vec<String>>>, text: String },
}

#[derive(Default)]
pub struct PartsUi {
    image_input: String,
    image: Option<PathBuf>,
    editor: Option<Result<Editor, String>>,
    loaded_for: Option<String>,
    blockers: Vec<String>,
    dialog: Option<Dialog>,
    message: Option<String>,
}

enum Action {
    Push(Op),
    Open(Dialog),
    Undo,
    Clear,
}

impl PartsUi {
    /// Starts on a disk-image file instead of a physical disk.
    pub fn set_image(&mut self, p: PathBuf) {
        self.image_input = p.display().to_string();
        self.image = Some(p);
        self.editor = None;
    }

    /// Loads a disk (or an image) and queues `ops` as a dry run: used by
    /// the lost-partition scan to hand over a restore for review.
    pub fn queue(&mut self, disk: Option<&Disk>, image: Option<PathBuf>, ops: Vec<Op>) {
        match image {
            Some(p) => self.set_image(p),
            None => self.image = None,
        }
        self.load(disk);
        let mut errors = Vec::new();
        if let Some(Ok(ed)) = &mut self.editor {
            ed.clear();
            for op in ops {
                if let Err(e) = ed.push(op) {
                    errors.push(e);
                }
            }
        }
        self.message = Some(if errors.is_empty() {
            t!("Restore queued from the lost-partition scan. Review the result, then Write.").into()
        } else {
            format!("✗ {}", errors.join("; "))
        });
    }

    fn target(&self, disk: Option<&Disk>) -> Result<Target, String> {
        match &self.image {
            Some(p) => Target::image(p).map_err(|e| format!("{}: {e}", p.display())),
            None => disk.map(Target::disk).ok_or_else(|| t!("no disk selected").into()),
        }
    }

    fn load(&mut self, disk: Option<&Disk>) {
        match self.target(disk) {
            Ok(t) => {
                self.loaded_for = Some(t.path.clone());
                self.blockers = pt::safety::blockers(&t);
                self.editor = Some(Editor::open(t).map_err(|e| e.to_string()));
            }
            Err(e) => {
                self.loaded_for = None;
                self.blockers.clear();
                self.editor = Some(Err(e));
            }
        }
    }

    fn ed(&self) -> Option<&Editor> {
        self.editor.as_ref()?.as_ref().ok()
    }

    /// The page's own drive picker is locked: edits queued, or an image open.
    fn locked(&self) -> bool {
        self.pending() || self.image.is_some()
    }

    /// Edits are queued and not yet applied or discarded.
    pub fn pending(&self) -> bool {
        self.ed().is_some_and(|e| !e.ops.is_empty())
    }

    fn push(&mut self, op: Op) {
        if let Some(Ok(ed)) = &mut self.editor {
            let desc = op.describe(&ed.current);
            self.message = Some(match ed.push(op) {
                Ok(()) => tf!("Queued: {desc}"),
                Err(e) => format!("✗ {e}"),
            });
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, disks: &[Disk], disk_sel: &mut usize) {
        let disk = disks.get(*disk_sel);
        let want = self.target(disk).ok().map(|t| t.path);
        if self.editor.is_none() || (want != self.loaded_for && !self.pending()) {
            self.load(disk);
        }

        let p = pal(ui);
        theme::page_title(
            ui,
            icons::SQUARES_FOUR,
            t!("Partitions"),
            t!("Changes are queued as a dry run. Nothing is written until you review and confirm."),
        );
        ui.horizontal(|ui| {
            let locked = self.locked();
            // Under the drives layout the drive list picks the drive.
            if !theme::under_drive_tabs() {
                ui.add_enabled_ui(!locked, |ui| {
                    let label = disk.map_or("—".into(), |d| format!("{}  {}  {}", d.name, d.model, human(d.size)));
                    egui::ComboBox::from_id_salt("pdisk").width(320.0).selected_text(label).show_ui(ui, |ui| {
                        for (i, d) in disks.iter().enumerate() {
                            ui.selectable_value(disk_sel, i, format!("{}  {}  {}", d.name, d.model, human(d.size)));
                        }
                    });
                });
            }
            if ui.add_enabled(!self.pending(), theme::icon_button(icons::ARROW_CLOCKWISE, t!("Reload"))).clicked() {
                self.load(disk);
            }
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new(tf!("{}  Disk image", icons::FLOPPY_DISK)).color(p.weak));
            ui.add(egui::TextEdit::singleline(&mut self.image_input).hint_text("/path/to/disk.img").desired_width(360.0));
            if ui.add_enabled(!self.pending(), theme::icon_button(icons::FOLDER_SIMPLE, t!("Open"))).clicked() {
                let p = PathBuf::from(self.image_input.trim());
                match Target::image(&p) {
                    Ok(_) => {
                        self.image = Some(p);
                        self.load(disk);
                    }
                    Err(e) => self.message = Some(format!("✗ {e}")),
                }
            }
            if self.image.is_some() && ui.add_enabled(!self.pending(), egui::Button::new(t!("Back to disks"))).clicked() {
                self.image = None;
                self.load(disk);
            }
        });
        ui.add_space(6.0);

        let ed = match &self.editor {
            Some(Ok(ed)) => ed,
            Some(Err(e)) => {
                let mut body = e.to_string();
                for b in &self.blockers {
                    body += &format!("\n• {b}");
                }
                theme::note(ui, YELLOW, icons::LOCK_SIMPLE, t!("This disk's partition table can't be read here"), &body);
                ui.add_space(8.0);
                theme::note(ui, p.accent, icons::LIGHTBULB, t!("Want to practise?"), t!("Open a disk-image file above: changes to an image never touch a real disk."));
                return;
            }
            None => return,
        };
        let t = &ed.current;

        let mut action: Option<Action> = None;
        card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(t.style.map_or(t!("No partition table"), Style::label)).strong().size(17.0).color(p.text));
            ui.label(
                RichText::new(tf!("{} · {} B sectors · {} partition(s){}",
                    human(t.total_sectors * t.sector),
                    t.sector,
                    t.entries.len(),
                    if self.image.is_some() { t!(" · image file") } else { "" }
                ))
                .weak(),
            );
        });
        ui.add_space(8.0);
        widgets::layout_bar(ui, &widgets::segs_from_table(t, &ed.original), 30.0);
        ui.add_space(8.0);
        if let Some(r) = &t.read_only {
            theme::note(ui, YELLOW, icons::WARNING, t!("Read-only"), r);
            ui.add_space(6.0);
        }
        if self.blockers.is_empty() {
            theme::note(ui, GREEN, icons::CHECK_CIRCLE, t!("Changes allowed"), t!("Still a dry run: nothing is written until you review and confirm."));
        } else {
            theme::note(ui, RED, icons::LOCK_SIMPLE, t!("Changes are locked on this disk"), &self.blockers.join("\n"));
        }
        });
        ui.add_space(12.0);

        ui.horizontal(|ui| {
            if ui.add(theme::icon_button(icons::FILE_PLUS, t!("New table…"))).clicked() {
                action = Some(Action::Open(Dialog::NewTable));
            }
            if ui.add_enabled(!ed.ops.is_empty(), theme::icon_button(icons::ARROW_U_UP_LEFT, t!("Undo"))).clicked() {
                action = Some(Action::Undo);
            }
            if ui.add_enabled(!ed.ops.is_empty(), theme::icon_button(icons::X_CIRCLE, t!("Clear all"))).clicked() {
                action = Some(Action::Clear);
            }
            if ui.add(theme::icon_button(icons::CLOCK_COUNTER_CLOCKWISE, t!("Restore backup…"))).clicked() {
                action = Some(Action::Open(Dialog::RestorePath {
                    text: format!("{}{}", ptio::backup_dir().display(), std::path::MAIN_SEPARATOR),
                    error: None,
                }));
            }
            let label = RichText::new(tf!("{}  Review & write…", icons::FLOPPY_DISK)).strong();
            let write = if ed.ops.is_empty() {
                egui::Button::new(label)
            } else {
                egui::Button::new(label.color(egui::Color32::WHITE)).fill(p.accent)
            };
            if ui.add_enabled(!ed.ops.is_empty(), write).clicked() {
                action = Some(Action::Open(Dialog::Write(Box::new(ed.plan()))));
            }
        });
        ui.add_space(6.0);

        // Rows: partitions and free space in disk order.
        let mut rows: Vec<(u64, Option<&pt::Entry>, Option<pt::Free>)> = t
            .entries
            .iter()
            .map(|e| (e.start, Some(e), None))
            .chain(t.free().into_iter().map(|f| (f.start, None, Some(f))))
            .collect();
        rows.sort_by_key(|r| r.0);
        let style = t.style;

        ui.scope(|ui| {
            egui::Grid::new("ptable").striped(true).num_columns(8).spacing([14.0, 6.0]).show(ui, |ui| {
                for h in ["", "#", t!("Start"), t!("End"), t!("Size"), t!("Type"), t!("Name"), ""] {
                    ui.label(RichText::new(h).weak());
                }
                ui.end_row();
                for (_, e, free) in &rows {
                    if let Some(e) = e {
                        let (mark, color) = match ed.original.entry(e.number) {
                            None => ("+", GREEN),
                            Some(o) if o != *e => ("~", YELLOW),
                            _ => ("", p.text),
                        };
                        ui.colored_label(color, mark);
                        ui.colored_label(color, e.number.to_string());
                        ui.colored_label(color, e.start.to_string());
                        ui.colored_label(color, e.end.to_string());
                        ui.colored_label(color, human(e.sectors() * t.sector));
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                            ui.painter().rect_filled(r, 3.0, theme::part_color(&e.ptype.label()));
                            ui.colored_label(color, e.ptype.label());
                        });
                        ui.colored_label(color, format!("{}{}", e.name, if e.bootable { "  [boot]" } else { "" }));
                        ui.horizontal(|ui| {
                            let n = e.number;
                            if ui.small_button(icons::ARROWS_OUT_LINE_HORIZONTAL).on_hover_text(t!("Grow…")).clicked() {
                                action = Some(Action::Open(form(FormKind::Grow(n), "max", "")));
                            }
                            if ui.small_button(icons::TAG).on_hover_text(t!("Change type…")).clicked() {
                                action = Some(Action::Open(form(FormKind::Type(n), "", "")));
                            }
                            if style == Some(Style::Gpt) && ui.small_button(icons::PENCIL_SIMPLE).on_hover_text(t!("Rename…")).clicked() {
                                action = Some(Action::Open(form(FormKind::Rename(n), "", &e.name)));
                            }
                            if style == Some(Style::Mbr) && ui.small_button(icons::LIGHTNING).on_hover_text(t!("Toggle boot flag")).clicked() {
                                action = Some(Action::Push(Op::SetBootable { number: n, on: !e.bootable }));
                            }
                            if ui.small_button(RichText::new(icons::TRASH).color(RED)).on_hover_text(t!("Delete")).clicked() {
                                action = Some(Action::Push(Op::Delete { number: n }));
                            }
                        });
                    } else if let Some(f) = free {
                        ui.label("");
                        ui.label("");
                        ui.label(RichText::new(f.start.to_string()).weak());
                        ui.label(RichText::new(f.end.to_string()).weak());
                        ui.label(RichText::new(human(f.sectors() * t.sector)).weak());
                        ui.label(RichText::new(t!("free space")).weak().italics());
                        ui.label("");
                        if ui.small_button(tf!("{} New partition", icons::PLUS)).clicked() {
                            action = Some(Action::Open(form(FormKind::New(*f), "max", "")));
                        }
                    }
                    ui.end_row();
                }
            });
            if style.is_none() {
                ui.label(RichText::new(t!("No partition table: use \"New table…\" to create one.")).weak());
            }
        });

        ui.add_space(8.0);
        let ops = ed.describe_ops();
        if ops.is_empty() {
            ui.label(RichText::new(t!("No pending changes.")).color(p.weak));
        } else {
            card(ui, |ui| {
                let list: Vec<String> = ops.iter().enumerate().map(|(i, o)| format!("{}. {o}", i + 1)).collect();
                theme::note(ui, YELLOW, icons::CLOCK_COUNTER_CLOCKWISE, t!("Pending changes (dry run, nothing written yet)"), &list.join("\n"));
            });
        }
        if let Some(m) = &self.message {
            ui.add_space(4.0);
            ui.label(RichText::new(m).color(if m.starts_with('✗') { RED } else { ui.visuals().weak_text_color() }));
        }

        match action {
            Some(Action::Undo) => {
                if let Some(Ok(ed)) = &mut self.editor {
                    ed.undo();
                }
            }
            Some(Action::Clear) => {
                if let Some(Ok(ed)) = &mut self.editor {
                    ed.clear();
                }
            }
            Some(Action::Push(op)) => self.push(op),
            Some(Action::Open(d)) => self.dialog = Some(d),
            None => {}
        }
    }

    pub fn modal(&mut self, ctx: &egui::Context, disk: Option<&Disk>) {
        let Some(d) = self.dialog.take() else { return };
        let esc = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let mut keep = !esc;
        let mut next: Option<Dialog> = None;
        let style = self.ed().and_then(|e| e.current.style);
        match d {
            Dialog::Growing { task, text } => {
                if let Some(r) = task.take() {
                    let lines = r.unwrap_or_else(|e| vec![format!("✗ {e}")]);
                    next = Some(Dialog::Info { title: t!("Written").into(), text: format!("{text}\n\n{}", lines.join("\n")), bad: false });
                    self.load(disk);
                } else {
                    egui::Modal::new(egui::Id::unique("pgrow")).show(ctx, |ui| {
                        ui.set_width(520.0);
                        ui.heading(t!("Growing the filesystem"));
                        lines(ui, &text, false);
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new());
                            ui.label(task.note());
                        });
                        ui.label(RichText::new(t!("Do not unplug the disk or turn off the computer.")).weak());
                    });
                    ctx.request_repaint_after(std::time::Duration::from_millis(250));
                    // Not closable while it runs.
                    next = Some(Dialog::Growing { task, text });
                }
            }
            Dialog::Info { title, text, bad } => {
                egui::Modal::new(egui::Id::unique("pinfo")).show(ctx, |ui| {
                    ui.set_width(520.0);
                    ui.heading(&title);
                    lines(ui, &text, bad);
                    if ui.button("OK").clicked() {
                        keep = false;
                    }
                });
                if keep {
                    next = Some(Dialog::Info { title, text, bad });
                }
            }
            Dialog::NewTable => {
                let mut pick = None;
                egui::Modal::new(egui::Id::unique("pnew")).show(ctx, |ui| {
                    ui.set_width(480.0);
                    ui.heading(t!("New partition table"));
                    ui.label(t!("Replaces the table with a new, empty one. Data stays on the disk, but no partition will be listed any more."));
                    ui.label(RichText::new(t!("This is only queued; nothing is written until you review and confirm.")).weak());
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button(t!("GPT (recommended)")).clicked() {
                            pick = Some(Style::Gpt);
                        }
                        if ui.button(t!("MBR (old BIOS, ≤ 2 TiB)")).clicked() {
                            pick = Some(Style::Mbr);
                        }
                        if ui.button(t!("Cancel")).clicked() {
                            keep = false;
                        }
                    });
                });
                match pick {
                    Some(s) => self.push(Op::NewTable(s)),
                    None if keep => next = Some(Dialog::NewTable),
                    None => {}
                }
            }
            Dialog::Form { kind, mut size, mut name, mut type_idx, mut error } => {
                let Some(style) = style else { return };
                let kinds = pt::kinds_for(style);
                let mut submit = false;
                let t = self.ed().unwrap().current.clone();
                egui::Modal::new(egui::Id::unique("pform")).show(ctx, |ui| {
                    ui.set_width(460.0);
                    ui.heading(match kind {
                        FormKind::New(_) => t!("New partition").to_string(),
                        FormKind::Grow(n) => tf!("Grow partition #{n}"),
                        FormKind::Rename(n) => tf!("Rename partition #{n}"),
                        FormKind::Type(n) => tf!("Type of partition #{n}"),
                    });
                    match kind {
                        FormKind::New(f) => {
                            ui.label(RichText::new(tf!("Free space: {}. \"max\" uses all of it.", human(f.sectors() * t.sector))).weak());
                        }
                        FormKind::Grow(n) => {
                            if let (Some(e), Some(max)) = (t.entry(n), t.max_end(n)) {
                                ui.label(RichText::new(tf!("Now {}; can grow to {} (\"max\"). Shrinking is not offered — it would cut off data. An ext2/3/4 or NTFS filesystem inside is grown too.",
                                    human(e.sectors() * t.sector),
                                    human((max - e.start + 1) * t.sector)
                                )).weak());
                            }
                        }
                        _ => {}
                    }
                    ui.add_space(6.0);
                    egui::Grid::new("pf").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                        if matches!(kind, FormKind::New(_) | FormKind::Grow(_)) {
                            ui.label(t!("Size"));
                            ui.add(egui::TextEdit::singleline(&mut size).hint_text(t!("max, 20G, 512M")).desired_width(140.0));
                            ui.end_row();
                        }
                        if matches!(kind, FormKind::New(_) | FormKind::Type(_)) {
                            ui.label(t!("Type"));
                            egui::ComboBox::from_id_salt("ptype")
                                .width(240.0)
                                .selected_text(kinds[type_idx % kinds.len()].label)
                                .show_index(ui, &mut type_idx, kinds.len(), |i| kinds[i].label);
                            ui.end_row();
                        }
                        let named = matches!(kind, FormKind::Rename(_)) || (matches!(kind, FormKind::New(_)) && style == Style::Gpt);
                        if named {
                            ui.label(t!("Name"));
                            ui.add(egui::TextEdit::singleline(&mut name).desired_width(240.0));
                            ui.end_row();
                        }
                    });
                    if let Some(e) = &error {
                        ui.colored_label(RED, e);
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button(t!("Queue change (dry run)")).clicked() {
                            submit = true;
                        }
                        if ui.button(t!("Cancel")).clicked() {
                            keep = false;
                        }
                    });
                });
                if submit {
                    let kind_sel = kinds[type_idx % kinds.len()];
                    let op = match kind {
                        FormKind::New(f) => t.create_op(f, &size, kind_sel, &name),
                        FormKind::Grow(n) => t.grow_op(n, &size),
                        FormKind::Rename(n) => Ok(Op::Rename { number: n, name: name.trim().to_string() }),
                        FormKind::Type(n) => Ok(Op::SetType { number: n, kind: kind_sel }),
                    };
                    let res = op.and_then(|op| match &mut self.editor {
                        Some(Ok(ed)) => {
                            let desc = op.describe(&ed.current);
                            ed.push(op).map(|_| desc)
                        }
                        _ => Err(t!("no partition table loaded").into()),
                    });
                    match res {
                        Ok(desc) => {
                            self.message = Some(tf!("Queued: {desc}"));
                            keep = false;
                        }
                        Err(e) => {
                            error = Some(e);
                            keep = true;
                        }
                    }
                }
                if keep {
                    next = Some(Dialog::Form { kind, size, name, type_idx, error });
                }
            }
            Dialog::Write(plan) => {
                let mut go = false;
                egui::Modal::new(egui::Id::unique("pwrite")).show(ctx, |ui| {
                    ui.set_width(620.0);
                    ui.heading(t!("Write partition table?"));
                    egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| lines(ui, &plan.describe(), false));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        let b = egui::Button::new(RichText::new(t!("Write now")).color(if plan.ok() { RED } else { ui.visuals().weak_text_color() }));
                        if ui.add_enabled(plan.ok(), b).clicked() {
                            go = true;
                        }
                        if ui.button(t!("Cancel")).clicked() {
                            keep = false;
                        }
                    });
                });
                if go {
                    let r = ptio::apply(&plan);
                    self.load(disk);
                    let ok = r.is_ok();
                    next = Some(report(t!("Written"), t!("The new partition table was written and verified."), r));
                    if ok && !plan.grow.is_empty() {
                        let Some(Dialog::Info { text, .. }) = next.take() else { unreachable!() };
                        next = Some(grow(*plan, text));
                    }
                } else if keep {
                    next = Some(Dialog::Write(plan));
                }
            }
            Dialog::RestorePath { mut text, mut error } => {
                let mut go = false;
                egui::Modal::new(egui::Id::unique("prpath")).show(ctx, |ui| {
                    ui.set_width(560.0);
                    ui.heading(t!("Restore backup"));
                    ui.label(t!("Backup file (.ptbak) to restore onto the current disk or image:"));
                    ui.add(egui::TextEdit::singleline(&mut text).desired_width(540.0));
                    if let Some(e) = &error {
                        ui.colored_label(RED, e);
                    }
                    ui.horizontal(|ui| {
                        if ui.button(t!("Preview (dry run)")).clicked() {
                            go = true;
                        }
                        if ui.button(t!("Cancel")).clicked() {
                            keep = false;
                        }
                    });
                });
                if go {
                    match self.target(disk).and_then(|t| ptio::restore_plan(std::path::Path::new(text.trim()), &t).map_err(|e| e.to_string())) {
                        Ok(p) => next = Some(Dialog::Restore(Box::new(p))),
                        Err(e) => {
                            error = Some(e);
                            next = Some(Dialog::RestorePath { text, error });
                        }
                    }
                } else if keep {
                    next = Some(Dialog::RestorePath { text, error });
                }
            }
            Dialog::Restore(plan) => {
                let mut go = false;
                egui::Modal::new(egui::Id::unique("prestore")).show(ctx, |ui| {
                    ui.set_width(620.0);
                    ui.heading(t!("Restore partition table?"));
                    egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| lines(ui, &plan.describe(), false));
                    ui.horizontal(|ui| {
                        if ui.add_enabled(plan.ok(), egui::Button::new(RichText::new(t!("Restore now")).color(RED))).clicked() {
                            go = true;
                        }
                        if ui.button(t!("Cancel")).clicked() {
                            keep = false;
                        }
                    });
                });
                if go {
                    let r = ptio::restore(&plan);
                    self.load(disk);
                    next = Some(report(t!("Restored"), t!("The partition table was restored and verified."), r));
                } else if keep {
                    next = Some(Dialog::Restore(plan));
                }
            }
        }
        self.dialog = next;
    }
}

fn form(kind: FormKind, size: &str, name: &str) -> Dialog {
    Dialog::Form { kind, size: size.into(), name: name.into(), type_idx: 0, error: None }
}

/// Grows the filesystems of a written plan in the background; the steps
/// that cannot run are listed with what to do instead.
fn grow(plan: pt::WritePlan, text: String) -> Dialog {
    let task = Task::spawn(move |t| Ok(pt::fsgrow::run_all(&plan, &mut |n| t.set_note(n))));
    Dialog::Growing { task, text }
}

fn report(title: &str, ok: &str, r: Result<ptio::Report, String>) -> Dialog {
    match r {
        Ok(r) => Dialog::Info {
            title: title.into(),
            text: tf!("{ok}\nThe previous table was backed up to {}",
                format!("{}{}", r.backup.display(), match r.reloaded {
                    None => String::new(),
                    Some(Ok(())) => t!("\nThe OS has re-read the table.").into(),
                    Some(Err(e)) => format!("\n✗ {e}"),
                })
            ),
            bad: false,
        },
        Err(e) => Dialog::Info { title: tf!("{title}: failed"), text: format!("✗ {e}"), bad: true },
    }
}

fn lines(ui: &mut egui::Ui, text: &str, bad: bool) {
    for l in text.lines() {
        if l.starts_with('✗') || bad {
            ui.colored_label(RED, l);
        } else {
            ui.label(l);
        }
    }
}
