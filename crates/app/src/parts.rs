//! The Partitions page. Edits are queued in a core `Editor` (a dry run)
//! held here; the interface only ever sees descriptions. Writing takes a
//! token from the dry run it showed, so a plan is written only if it is
//! still exactly what was reviewed. The core write path re-checks the
//! safety blockers and the table on disk, and saves a backup first.

use crate::jobs::Jobs;
use disksight_core::drives::Disk;
use disksight_core::partition::{self as pt, Editor, Op, Style, Target, io as ptio};
use disksight_core::task::Task;
use disksight_core::units::human;
use disksight_core::{i18n, tf};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub struct Parts {
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    image: Option<PathBuf>,
    editor: Option<Result<Editor, String>>,
    loaded_for: Option<String>,
    blockers: Vec<String>,
    message: Option<String>,
    /// Bumped on every change, so a reviewed plan goes stale.
    generation: u64,
    plan: Option<(u64, pt::WritePlan)>,
    restore: Option<(u64, ptio::RestorePlan)>,
    grow: Option<Grow>,
}

struct Grow {
    task: Arc<Task<Vec<String>>>,
    text: String,
}

/// A change asked for by the interface.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OpSpec {
    /// In the `free`-th free area of the current table.
    New { free: usize, size: String, type_idx: usize, name: String },
    Grow { number: u32, size: String },
    Rename { number: u32, name: String },
    SetType { number: u32, type_idx: usize },
    Boot { number: u32, on: bool },
    Delete { number: u32 },
    NewTable { gpt: bool },
}

#[derive(Serialize)]
pub struct Row {
    /// "part" or "free".
    pub(crate) kind: &'static str,
    /// "+" new, "~" changed, "" as on disk.
    pub(crate) mark: &'static str,
    pub(crate) number: u32,
    pub(crate) start: u64,
    pub(crate) end: u64,
    pub(crate) size: String,
    pub(crate) type_label: String,
    pub(crate) name: String,
    pub(crate) bootable: bool,
    /// For free rows: its index in the table's free list.
    pub(crate) free: usize,
    /// Grow form: "Now X; can grow to Y…".
    pub(crate) grow_hint: String,
    /// New-partition form: "Free space: X…".
    pub(crate) free_hint: String,
}

#[derive(Serialize)]
pub struct Seg {
    start: u64,
    len: u64,
    /// Partition type label for its colour; empty for free space.
    type_label: String,
    label: String,
    tip: String,
    mark: &'static str,
}

#[derive(Serialize, Default)]
pub struct View {
    pub(crate) image: Option<String>,
    /// The table couldn't be read (with the reasons it is locked).
    pub(crate) error: Option<String>,
    pub(crate) blockers: Vec<String>,
    pub(crate) title: String,
    pub(crate) info: String,
    pub(crate) read_only: Option<String>,
    pub(crate) style: Option<&'static str>,
    pub(crate) kinds: Vec<&'static str>,
    pub(crate) rows: Vec<Row>,
    pub(crate) segs: Vec<Seg>,
    pub(crate) total: u64,
    pub(crate) ops: Vec<String>,
    pub(crate) message: Option<String>,
    pub(crate) pending: bool,
    pub(crate) backup_dir: String,
}

#[derive(Serialize)]
pub struct Plan {
    pub(crate) ok: bool,
    pub(crate) text: String,
    pub(crate) token: u64,
}

#[derive(Serialize)]
pub struct GrowView {
    finished: bool,
    note: String,
    text: String,
}

impl Inner {
    fn target(&self, disk: Option<&Disk>) -> Result<Target, String> {
        match &self.image {
            Some(p) => Target::image(p).map_err(|e| format!("{}: {e}", p.display())),
            None => disk.map(Target::disk).ok_or_else(|| i18n::tr("no disk selected").to_string()),
        }
    }

    fn load(&mut self, disk: Option<&Disk>) {
        self.generation += 1;
        self.plan = None;
        self.restore = None;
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

    fn ed_mut(&mut self) -> Option<&mut Editor> {
        self.editor.as_mut()?.as_mut().ok()
    }

    fn pending(&self) -> bool {
        self.ed().is_some_and(|e| !e.ops.is_empty())
    }

    fn changed(&mut self) {
        self.generation += 1;
        self.plan = None;
    }

    fn view(&self) -> View {
        let mut v = View {
            image: self.image.as_ref().map(|p| p.display().to_string()),
            blockers: self.blockers.clone(),
            message: self.message.clone(),
            pending: self.pending(),
            backup_dir: format!("{}{}", ptio::backup_dir().display(), std::path::MAIN_SEPARATOR),
            ..View::default()
        };
        let ed = match &self.editor {
            Some(Ok(ed)) => ed,
            Some(Err(e)) => {
                v.error = Some(e.clone());
                return v;
            }
            None => return v,
        };
        let t = &ed.current;
        let ss = t.sector;
        v.title = t.style.map_or(i18n::tr("No partition table"), Style::label).to_string();
        v.info = tf!(
            "{} · {} B sectors · {} partition(s){}",
            human(t.total_sectors * t.sector),
            t.sector,
            t.entries.len(),
            if self.image.is_some() { i18n::tr(" · image file") } else { "" }
        );
        v.read_only = t.read_only.clone();
        v.style = t.style.map(|s| if s == Style::Gpt { "gpt" } else { "mbr" });
        v.kinds = t.style.map(|s| pt::kinds_for(s).iter().map(|k| k.label).collect()).unwrap_or_default();
        v.total = t.total_sectors * ss;
        v.ops = ed.describe_ops();
        let mark = |e: &pt::Entry| match ed.original.entry(e.number) {
            None => "+",
            Some(o) if o != e => "~",
            _ => "",
        };
        let free = t.free();
        let mut rows: Vec<Row> = t
            .entries
            .iter()
            .map(|e| Row {
                kind: "part",
                mark: mark(e),
                number: e.number,
                start: e.start,
                end: e.end,
                size: human(e.sectors() * ss),
                type_label: e.ptype.label(),
                name: e.name.clone(),
                bootable: e.bootable,
                free: 0,
                grow_hint: t
                    .max_end(e.number)
                    .map(|max| {
                        tf!("Now {}; can grow to {} (\"max\"). Shrinking is not offered — it would cut off data. An ext2/3/4 or NTFS filesystem inside is grown too.",
                            human(e.sectors() * ss),
                            human((max - e.start + 1) * ss)
                        )
                    })
                    .unwrap_or_default(),
                free_hint: String::new(),
            })
            .chain(free.iter().enumerate().map(|(i, f)| Row {
                kind: "free",
                mark: "",
                number: 0,
                start: f.start,
                end: f.end,
                size: human(f.sectors() * ss),
                type_label: String::new(),
                name: String::new(),
                bootable: false,
                free: i,
                grow_hint: String::new(),
                free_hint: tf!("Free space: {}. \"max\" uses all of it.", human(f.sectors() * ss)),
            }))
            .collect();
        rows.sort_by_key(|r| r.start);
        v.rows = rows;
        let mut segs: Vec<Seg> = t
            .entries
            .iter()
            .map(|e| {
                let label = e.ptype.label();
                let named = if e.name.is_empty() { String::new() } else { format!(" \"{}\"", e.name) };
                Seg {
                    start: e.start * ss,
                    len: e.sectors() * ss,
                    tip: tf!("#{} {}\n{} · sectors {}–{}", e.number, format!("{label}{named}"), human(e.sectors() * ss), e.start, e.end),
                    type_label: label,
                    label: format!("#{}", e.number),
                    mark: mark(e),
                }
            })
            .chain(free.iter().map(|f| Seg {
                start: f.start * ss,
                len: f.sectors() * ss,
                type_label: String::new(),
                label: String::new(),
                tip: tf!("Free space · {}", human(f.sectors() * ss)),
                mark: "",
            }))
            .collect();
        segs.sort_by_key(|s| s.start);
        v.segs = segs;
        v
    }

    fn op(&self, spec: OpSpec) -> Result<Op, String> {
        let ed = self.ed().ok_or_else(|| i18n::tr("no partition table loaded").to_string())?;
        let t = &ed.current;
        let kind = |i: usize| {
            let style = t.style.ok_or_else(|| i18n::tr("No partition table").to_string())?;
            let kinds = pt::kinds_for(style);
            kinds.get(i).copied().ok_or_else(|| "unknown type".to_string())
        };
        match spec {
            OpSpec::New { free, size, type_idx, name } => {
                let f = *t.free().get(free).ok_or_else(|| "free space changed; try again".to_string())?;
                t.create_op(f, &size, kind(type_idx)?, &name)
            }
            OpSpec::Grow { number, size } => t.grow_op(number, &size),
            OpSpec::Rename { number, name } => Ok(Op::Rename { number, name: name.trim().to_string() }),
            OpSpec::SetType { number, type_idx } => Ok(Op::SetType { number, kind: kind(type_idx)? }),
            OpSpec::Boot { number, on } => Ok(Op::SetBootable { number, on }),
            OpSpec::Delete { number } => Ok(Op::Delete { number }),
            OpSpec::NewTable { gpt } => Ok(Op::NewTable(if gpt { Style::Gpt } else { Style::Mbr })),
        }
    }
}

fn report(ok: &str, r: &Result<ptio::Report, String>) -> (bool, String) {
    match r {
        Ok(r) => (
            true,
            tf!("{ok}\nThe previous table was backed up to {}",
                format!("{}{}", r.backup.display(), match &r.reloaded {
                    None => String::new(),
                    Some(Ok(())) => i18n::tr("\nThe OS has re-read the table.").to_string(),
                    Some(Err(e)) => format!("\n✗ {e}"),
                })
            ),
        ),
        Err(e) => (false, format!("✗ {e}")),
    }
}

#[derive(Serialize)]
pub struct Done {
    pub(crate) ok: bool,
    pub(crate) text: String,
    /// Filesystems are being grown: poll `grow_status`.
    pub(crate) growing: bool,
}

impl Parts {
    /// Opens a drive, or an image file when `image` is set. While edits
    /// are queued the open target stays (the interface shows it locked),
    /// unless `force` (Reload, Back to disks after discarding).
    pub fn open(&self, disk: Option<&Disk>, image: Option<String>, force: bool) -> View {
        let mut s = self.inner.lock().unwrap();
        let image = image.filter(|p| !p.trim().is_empty()).map(|p| PathBuf::from(p.trim()));
        if let Some(p) = &image
            && let Err(e) = Target::image(p)
        {
            s.message = Some(format!("✗ {}: {e}", p.display()));
            return s.view();
        }
        let same = s.image == image && s.loaded_for.is_some() && s.target(disk).ok().map(|t| t.path) == s.loaded_for;
        if s.pending() && !force {
            return s.view();
        }
        if !same || force || s.editor.is_none() {
            s.image = image;
            s.message = None;
            s.load(disk);
        }
        s.view()
    }

    pub fn view(&self) -> View {
        self.inner.lock().unwrap().view()
    }

    /// Queues one change (dry run).
    pub fn push(&self, spec: OpSpec) -> Result<View, String> {
        let mut s = self.inner.lock().unwrap();
        let op = s.op(spec)?;
        let ed = s.ed_mut().ok_or_else(|| i18n::tr("no partition table loaded").to_string())?;
        let desc = op.describe(&ed.current);
        ed.push(op)?;
        s.message = Some(tf!("Queued: {desc}"));
        s.changed();
        Ok(s.view())
    }

    pub fn undo(&self) -> View {
        let mut s = self.inner.lock().unwrap();
        if let Some(ed) = s.ed_mut() {
            ed.undo();
        }
        s.message = None;
        s.changed();
        s.view()
    }

    pub fn clear(&self) -> View {
        let mut s = self.inner.lock().unwrap();
        if let Some(ed) = s.ed_mut() {
            ed.clear();
        }
        s.message = None;
        s.changed();
        s.view()
    }

    /// Loads a drive or image and queues `ops`: the lost-partition scan
    /// hands a restore over for review this way.
    pub fn queue(&self, disk: Option<&Disk>, image: Option<PathBuf>, ops: Vec<Op>) {
        let mut s = self.inner.lock().unwrap();
        s.image = image;
        s.load(disk);
        let mut errors = Vec::new();
        if let Some(ed) = s.ed_mut() {
            ed.clear();
            for op in ops {
                if let Err(e) = ed.push(op) {
                    errors.push(e);
                }
            }
        }
        s.message = Some(if errors.is_empty() {
            i18n::tr("Restore queued from the lost-partition scan. Review the result, then Write.").to_string()
        } else {
            format!("✗ {}", errors.join("; "))
        });
        s.changed();
    }

    /// The dry run of the queued changes, with a token to write it.
    pub fn write_plan(&self) -> Result<Plan, String> {
        let mut s = self.inner.lock().unwrap();
        let plan = s.ed().ok_or_else(|| i18n::tr("no partition table loaded").to_string())?.plan();
        let token = s.generation;
        let out = Plan { ok: plan.ok(), text: plan.describe(), token };
        s.plan = Some((token, plan));
        Ok(out)
    }

    /// Writes the plan last shown, if nothing changed since.
    pub fn write(&self, jobs: &Jobs, disk: Option<&Disk>, token: u64) -> Result<Done, String> {
        let mut s = self.inner.lock().unwrap();
        let plan = match s.plan.take() {
            Some((t, p)) if t == token && t == s.generation => p,
            _ => return Err(i18n::tr("The changes were edited after this review. Review them again.").into()),
        };
        if !plan.ok() {
            return Err(plan.blockers.join("\n"));
        }
        let r = ptio::apply(&plan);
        s.load(disk);
        let (ok, text) = report(i18n::tr("The new partition table was written and verified."), &r);
        s.message = Some(if ok { i18n::tr("Written").to_string() } else { text.clone() });
        let growing = ok && !plan.grow.is_empty();
        if growing {
            let task = Task::spawn(move |t| Ok(pt::fsgrow::run_all(&plan, &mut |n| t.set_note(n))));
            let (a, b) = (task.clone(), task.clone());
            let job = jobs.add_live("ARROWS_OUT_LINE_HORIZONTAL", Box::new(move || tf!("Growing the filesystem · {}", a.note())), "partitions", None);
            std::thread::spawn(move || {
                while !b.is_finished() {
                    std::thread::sleep(std::time::Duration::from_millis(300));
                }
                drop(job);
            });
            s.grow = Some(Grow { task, text: text.clone() });
        }
        Ok(Done { ok, text, growing })
    }

    pub fn grow_status(&self, disk: Option<&Disk>) -> Option<GrowView> {
        let mut s = self.inner.lock().unwrap();
        let g = s.grow.as_ref()?;
        if !g.task.is_finished() {
            return Some(GrowView { finished: false, note: g.task.note(), text: g.text.clone() });
        }
        let g = s.grow.take()?;
        let lines = g.task.take().map(|r| r.unwrap_or_else(|e| vec![format!("✗ {e}")])).unwrap_or_default();
        s.load(disk);
        Some(GrowView { finished: true, note: String::new(), text: format!("{}\n\n{}", g.text, lines.join("\n")) })
    }

    pub fn restore_plan(&self, disk: Option<&Disk>, file: &str) -> Result<Plan, String> {
        let mut s = self.inner.lock().unwrap();
        if s.pending() {
            return Err(i18n::tr("Write or clear the queued changes first.").into());
        }
        let t = s.target(disk)?;
        let plan = ptio::restore_plan(Path::new(file.trim()), &t).map_err(|e| e.to_string())?;
        let token = s.generation;
        let out = Plan { ok: plan.ok(), text: plan.describe(), token };
        s.restore = Some((token, plan));
        Ok(out)
    }

    pub fn restore(&self, disk: Option<&Disk>, token: u64) -> Result<Done, String> {
        let mut s = self.inner.lock().unwrap();
        let plan = match s.restore.take() {
            Some((t, p)) if t == token && t == s.generation => p,
            _ => return Err(i18n::tr("The disk was reloaded after this review. Review it again.").into()),
        };
        if !plan.ok() {
            return Err(i18n::tr("This backup can't be restored here.").into());
        }
        let r = ptio::restore(&plan);
        s.load(disk);
        let (ok, text) = report(i18n::tr("The partition table was restored and verified."), &r);
        Ok(Done { ok, text, growing: false })
    }
}

#[cfg(test)]
mod unit {
    use super::*;

    fn image(name: &str, size: u64) -> PathBuf {
        let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
        // Table backups go here, not to the user's data folder (the same
        // value as the core's tests, which run in parallel).
        unsafe { std::env::set_var("DISKSIGHT_BACKUP_DIR", target.join("ptest/backups")) };
        let p = target.join(format!("parts-{name}-{}.img", std::process::id()));
        let f = std::fs::File::create(&p).unwrap();
        f.set_len(size).unwrap();
        p
    }

    /// On an image: new table, a partition, a stale token refused, the
    /// write lands and reads back, and the backup restores the old table.
    #[test]
    fn edit_write_and_restore_an_image() {
        let img = image("edit", 64 << 20);
        let parts = Parts::default();
        let jobs = Jobs::default();
        let v = parts.open(None, Some(img.display().to_string()), false);
        assert!(v.error.is_none(), "{:?}", v.error);
        assert!(v.blockers.is_empty(), "{:?}", v.blockers);
        assert!(v.style.is_none());

        let v = parts.push(OpSpec::NewTable { gpt: true }).unwrap();
        assert_eq!(v.style, Some("gpt"));
        let free = v.rows.iter().find(|r| r.kind == "free").unwrap().free;
        let plan = parts.write_plan().unwrap();
        // A change after the review makes its token stale.
        parts.push(OpSpec::New { free, size: "16M".into(), type_idx: 0, name: "data".into() }).unwrap();
        assert!(parts.write(&jobs, None, plan.token).is_err());

        let plan = parts.write_plan().unwrap();
        assert!(plan.ok, "{}", plan.text);
        let done = parts.write(&jobs, None, plan.token).unwrap();
        assert!(done.ok, "{}", done.text);
        // The same token can't be used twice.
        assert!(parts.write(&jobs, None, plan.token).is_err());

        let v = parts.view();
        assert!(!v.pending);
        let p = v.rows.iter().find(|r| r.kind == "part").unwrap();
        assert_eq!(p.name, "data");
        assert_eq!(p.mark, "");

        // The backup of the empty disk restores it.
        let backup = done.text.lines().find_map(|l| l.split(" to ").nth(1)).unwrap().trim().to_string();
        let r = parts.restore_plan(None, &backup).unwrap();
        assert!(r.ok, "{}", r.text);
        assert!(parts.restore(None, r.token).unwrap().ok);
        assert!(parts.view().style.is_none());
        std::fs::remove_file(&img).unwrap();
    }
}
