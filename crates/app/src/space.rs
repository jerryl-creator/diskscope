//! The Space page: scanning a folder and looking into the result.
//!
//! The tree stays here (it can hold millions of entries); the interface
//! asks for one folder at a time, by its path of child indices.

use crate::jobs::Jobs;
use disksight_core::category::Category;
use disksight_core::scan::{self, Node, Progress, ScanOptions};
use disksight_core::{cleanup, i18n, platform, tf, trash};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};

/// Tiles per folder level, as in the egui treemap; the rest is one tile.
const MAX_TILES: usize = 150;
/// Children sent inside each child folder (nested tiles).
const NESTED: usize = 40;

#[derive(Default)]
pub struct Space {
    inner: Arc<Mutex<Inner>>,
}

#[derive(Default)]
struct Inner {
    root: PathBuf,
    tree: Option<Node>,
    running: Option<Arc<Progress>>,
    error: Option<String>,
    /// Bumped whenever the tree changes (a new scan, items trashed).
    generation: u64,
}

#[derive(Serialize)]
pub struct Status {
    root: String,
    running: bool,
    files: u64,
    bytes: u64,
    errors: u64,
    error: Option<String>,
    has_tree: bool,
    generation: u64,
    /// Windows: the fast NTFS scan was used.
    fast: bool,
}

#[derive(Serialize)]
pub struct Tile {
    /// Child index; None for "everything else" merged into one tile.
    idx: Option<usize>,
    name: String,
    size: u64,
    files: u64,
    is_dir: bool,
    /// Index in `Category::ALL` (folders: what holds most of their bytes).
    cat: usize,
    modified: u32,
    partial: bool,
    /// Folders: their largest entries, for nested tiles.
    children: Vec<Tile>,
}

#[derive(Serialize)]
pub struct Folder {
    path: Vec<usize>,
    /// Absolute path of this folder.
    full: String,
    /// Names from the scanned root down to here.
    crumbs: Vec<String>,
    size: u64,
    files: u64,
    modified: u32,
    partial: bool,
    /// Bytes per category, in `Category::ALL` order.
    cats: Vec<u64>,
    cat_names: Vec<&'static str>,
    children: Vec<Tile>,
}

#[derive(Serialize)]
pub struct Suggestion {
    path: Vec<usize>,
    full: String,
    size: u64,
    kind: &'static str,
    why: String,
}

#[derive(Serialize)]
pub struct Hit {
    path: Vec<usize>,
    full: String,
    name: String,
    size: u64,
    modified: u32,
    cat: usize,
}

#[derive(Serialize)]
pub struct Found {
    hits: Vec<Hit>,
    count: u64,
    bytes: u64,
}

#[derive(Serialize)]
pub struct TrashPlan {
    path: Vec<usize>,
    full: String,
    size: u64,
    files: u64,
    problems: Vec<String>,
}

fn tiles(node: &Node, limit: usize, nested: usize) -> Vec<Tile> {
    let nonzero = node.children.partition_point(|c| c.size > 0);
    let shown = if nonzero <= limit { nonzero } else { limit - 1 };
    let mut out: Vec<Tile> = node.children[..shown]
        .iter()
        .enumerate()
        .map(|(i, c)| Tile {
            idx: Some(i),
            name: c.name.clone(),
            size: c.size,
            files: c.files,
            is_dir: c.is_dir,
            cat: c.dominant().index(),
            modified: c.modified,
            partial: c.partial,
            children: if c.is_dir && nested > 0 { tiles(c, nested, 0) } else { Vec::new() },
        })
        .collect();
    if shown < nonzero {
        let rest = node.size.saturating_sub(out.iter().map(|t| t.size).sum());
        out.push(Tile {
            idx: None,
            name: tf!("{} more", nonzero - shown),
            size: rest,
            files: 0,
            is_dir: false,
            cat: Category::Other.index(),
            modified: 0,
            partial: false,
            children: Vec::new(),
        });
    }
    out
}

fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn now() -> u32 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as u32)
}

impl Space {
    pub fn start(&self, jobs: &Jobs, path: String) -> Result<(), String> {
        let path = PathBuf::from(path.trim());
        let path = scan::clean_path(std::fs::canonicalize(&path).map_err(|e| format!("{}: {e}", path.display()))?);
        let progress = Arc::new(Progress::default());
        {
            let mut g = self.inner.lock().unwrap();
            if let Some(p) = g.running.take() {
                p.cancel();
            }
            g.root = path.clone();
            g.tree = None;
            g.error = None;
            g.running = Some(progress.clone());
            g.generation += 1;
        }
        let shown = path.display().to_string();
        let p2 = progress.clone();
        let job = jobs.add_live(
            "CHART_PIE_SLICE",
            Box::new(move || tf!("Scanning {} · {} files", shown, thousands(p2.files.load(Relaxed)))),
            "space",
            None,
        );
        let inner = self.inner.clone();
        std::thread::spawn(move || {
            let r = scan::scan(&path, &ScanOptions::default(), &progress);
            drop(job);
            let mut g = inner.lock().unwrap();
            // A newer scan replaced this one: drop the result.
            if !g.running.as_ref().is_some_and(|p| Arc::ptr_eq(p, &progress)) {
                return;
            }
            g.running = None;
            match r {
                Ok(t) => g.tree = Some(t),
                Err(_) if progress.cancelled() => {}
                Err(e) => g.error = Some(e.to_string()),
            }
            g.generation += 1;
        });
        Ok(())
    }

    pub fn cancel(&self) {
        if let Some(p) = &self.inner.lock().unwrap().running {
            p.cancel();
        }
    }

    pub fn status(&self) -> Status {
        let g = self.inner.lock().unwrap();
        let p = g.running.as_deref();
        Status {
            root: g.root.display().to_string(),
            running: p.is_some(),
            files: p.map_or_else(|| g.tree.as_ref().map_or(0, |t| t.files), |p| p.files.load(Relaxed)),
            bytes: p.map_or_else(|| g.tree.as_ref().map_or(0, |t| t.size), |p| p.bytes.load(Relaxed)),
            errors: p.map_or(0, |p| p.errors.load(Relaxed)),
            error: g.error.clone(),
            has_tree: g.tree.is_some(),
            generation: g.generation,
            fast: p.is_some_and(|p| p.fast.load(Relaxed)),
        }
    }

    pub fn folder(&self, path: Vec<usize>) -> Result<Folder, String> {
        let g = self.inner.lock().unwrap();
        let t = g.tree.as_ref().ok_or("no scan")?;
        let n = t.at(&path).ok_or("no such folder")?;
        let mut crumbs = vec![g.root.display().to_string()];
        let mut at = t;
        for &i in &path {
            at = &at.children[i];
            crumbs.push(at.name.clone());
        }
        Ok(Folder {
            full: scan::path_of(&g.root, t, &path).display().to_string(),
            path,
            crumbs,
            size: n.size,
            files: n.files,
            modified: n.modified,
            partial: n.partial,
            cats: n.category_sizes().to_vec(),
            cat_names: Category::ALL.iter().map(|c| c.label()).collect(),
            children: tiles(n, MAX_TILES, NESTED),
        })
    }

    pub fn cleanup(&self) -> Vec<Suggestion> {
        let g = self.inner.lock().unwrap();
        let Some(t) = &g.tree else { return Vec::new() };
        cleanup::suggest(t, now())
            .into_iter()
            .map(|s| Suggestion { full: scan::path_of(&g.root, t, &s.path).display().to_string(), path: s.path, size: s.size, kind: s.kind.label(), why: s.why })
            .collect()
    }

    pub fn find(&self, path: Vec<usize>, text: String, category: Option<usize>, older_days: Option<u32>) -> Result<Found, String> {
        let g = self.inner.lock().unwrap();
        let t = g.tree.as_ref().ok_or("no scan")?;
        let n = t.at(&path).ok_or("no such folder")?;
        let f = scan::Filter {
            text,
            category: category.and_then(|i| Category::ALL.get(i).copied()),
            modified_before: older_days.map(|d| now().saturating_sub(d * 86_400)),
        };
        let found = scan::find_files(n, &f, 500);
        let hits = found
            .hits
            .into_iter()
            .filter_map(|h| {
                let mut full_idx = path.clone();
                full_idx.extend(&h.path);
                let node = t.at(&full_idx)?;
                Some(Hit {
                    full: scan::path_of(&g.root, t, &full_idx).display().to_string(),
                    name: node.name.clone(),
                    size: h.size,
                    modified: node.modified,
                    cat: Category::of(&node.name).index(),
                    path: full_idx,
                })
            })
            .collect();
        Ok(Found { hits, count: found.count, bytes: found.bytes })
    }

    fn plans(g: &Inner, items: &[Vec<usize>]) -> Vec<TrashPlan> {
        let Some(t) = &g.tree else { return Vec::new() };
        items
            .iter()
            .filter_map(|idx| {
                let n = t.at(idx)?;
                let full = scan::path_of(&g.root, t, idx);
                let p = trash::plan(&full, n.size, n.files);
                Some(TrashPlan { path: idx.clone(), full: full.display().to_string(), size: p.size, files: p.files, problems: p.problems })
            })
            .collect()
    }

    /// The dry run: what moving these to the trash would do.
    pub fn trash_plan(&self, items: Vec<Vec<usize>>) -> (u64, Vec<TrashPlan>) {
        let g = self.inner.lock().unwrap();
        (g.generation, Self::plans(&g, &items))
    }

    /// Moves the planned items to the trash, if the tree is still the one
    /// the plan was made from. Returns one line per item.
    pub fn trash_apply(&self, generation: u64, items: Vec<Vec<usize>>) -> Result<Vec<String>, String> {
        let mut g = self.inner.lock().unwrap();
        if g.generation != generation || g.running.is_some() {
            return Err(i18n::tr("The folder changed since this was planned. Review it again.").to_string());
        }
        // Drop items inside other chosen items; remove from the end so
        // earlier indices stay valid.
        let mut items: Vec<Vec<usize>> = items.into_iter().collect();
        items.sort();
        items.dedup();
        let mut keep: Vec<Vec<usize>> = Vec::new();
        for i in items {
            if !keep.iter().any(|k| i.starts_with(k)) {
                keep.push(i);
            }
        }
        keep.sort_by(|a, b| b.cmp(a));
        let mut lines = Vec::new();
        for plan in Self::plans(&g, &keep) {
            let p = trash::Plan { path: PathBuf::from(&plan.full), size: plan.size, files: plan.files, problems: plan.problems };
            match trash::apply(&p) {
                Ok(()) => {
                    if let Some(t) = &mut g.tree {
                        t.remove(&plan.path);
                    }
                    lines.push(format!("✓ {}", plan.full));
                }
                Err(e) => lines.push(format!("✗ {}: {e}", plan.full)),
            }
        }
        g.generation += 1;
        Ok(lines)
    }

    pub fn reveal(&self, path: Vec<usize>) -> Result<(), String> {
        let g = self.inner.lock().unwrap();
        let t = g.tree.as_ref().ok_or("no scan")?;
        t.at(&path).ok_or("no such item")?;
        platform::reveal(&scan::path_of(&g.root, t, &path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thousands_groups_digits() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1000), "1,000");
        assert_eq!(thousands(1234567), "1,234,567");
    }

    /// Scans a temporary folder, looks into it, finds a file, and trashes
    /// nothing outside it.
    #[test]
    fn scan_folder_find_and_plan() {
        let dir = std::env::temp_dir().join(format!("disksight-app-space-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("big")).unwrap();
        std::fs::write(dir.join("big/a.mp4"), vec![1u8; 300_000]).unwrap();
        std::fs::write(dir.join("notes.txt"), b"hello").unwrap();
        let jobs = Jobs::default();
        let space = Space::default();
        space.start(&jobs, dir.display().to_string()).unwrap();
        let t0 = std::time::Instant::now();
        while space.status().running {
            assert!(t0.elapsed().as_secs() < 20, "scan took too long");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let st = space.status();
        assert!(st.has_tree && st.error.is_none());
        let f = space.folder(vec![]).unwrap();
        assert_eq!(f.children[0].name, "big");
        assert_eq!(f.children[0].children[0].name, "a.mp4");
        assert_eq!(f.files, 2);
        let found = space.find(vec![], "a.mp".into(), None, None).unwrap();
        assert_eq!(found.count, 1);
        assert_eq!(found.hits[0].path, vec![0, 0]);
        let (generation, plans) = space.trash_plan(vec![vec![0, 0]]);
        assert!(plans[0].problems.is_empty(), "{:?}", plans[0].problems);
        assert!(plans[0].full.ends_with("a.mp4"));
        // A plan made before the tree changed is refused.
        assert!(space.trash_apply(generation + 1, vec![vec![0, 0]]).is_err());
        assert!(space.folder(vec![9]).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
