//! Parallel directory-size scanner.
//!
//! Sizes are *on-disk* usage (allocated blocks) on Unix and file length on
//! Windows. Symlinks are never followed, hard links are counted once, and by
//! default the scan stays on the starting filesystem.

use crate::category::Category;
use rayon::prelude::*;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

#[derive(Debug, Clone)]
pub struct Node {
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
    /// Number of files below (1 for a file).
    pub files: u64,
    /// Some entries below could not be read.
    pub partial: bool,
    /// Sorted largest first.
    pub children: Vec<Node>,
    /// Bytes per [`Category`] below this folder (`None` for files, whose
    /// category comes from their name).
    pub cats: Option<Box<[u64; Category::COUNT]>>,
    /// Last modified, Unix seconds (0 = unknown). Folders: newest below.
    pub modified: u32,
}

impl Node {
    /// A file entry.
    pub fn file(name: String, size: u64, modified: u32) -> Node {
        let mut name = name;
        name.shrink_to_fit();
        Node {
            name,
            size,
            is_dir: false,
            files: 1,
            partial: false,
            children: Vec::new(),
            cats: None,
            modified,
        }
    }

    /// A folder from its children: totals, category sizes and newest
    /// modified time are summed up, children sorted largest first.
    pub fn dir(mut name: String, mut children: Vec<Node>, partial: bool) -> Node {
        children.sort_by_key(|c| std::cmp::Reverse(c.size));
        // A big scan keeps every entry: no spare room left over from
        // growing the list while the folder was read (up to half of it).
        children.shrink_to_fit();
        name.shrink_to_fit();
        let mut n = Node {
            name,
            size: 0,
            is_dir: true,
            files: 0,
            partial,
            children: Vec::new(),
            cats: None,
            modified: 0,
        };
        let mut cats = [0u64; Category::COUNT];
        for c in &children {
            n.size += c.size;
            n.files += c.files;
            n.partial |= c.partial;
            n.modified = n.modified.max(c.modified);
            for (a, b) in cats.iter_mut().zip(c.category_sizes()) {
                *a += b;
            }
        }
        n.cats = Some(Box::new(cats));
        n.children = children;
        n
    }

    /// Bytes per category for this node.
    pub fn category_sizes(&self) -> [u64; Category::COUNT] {
        match &self.cats {
            Some(c) => **c,
            None => {
                let mut c = [0; Category::COUNT];
                c[Category::of(&self.name).index()] = self.size;
                c
            }
        }
    }

    /// The category holding most of this node's bytes.
    pub fn dominant(&self) -> Category {
        if self.cats.is_none() {
            return Category::of(&self.name);
        }
        let c = self.category_sizes();
        Category::ALL.into_iter().max_by_key(|k| c[k.index()]).unwrap_or(Category::Other)
    }

    /// Follows a path of child indices from this node.
    pub fn at(&self, path: &[usize]) -> Option<&Node> {
        path.iter().try_fold(self, |n, &i| n.children.get(i))
    }

    /// Removes the child at `path` and subtracts its size and file count
    /// from every ancestor. Returns the removed node.
    pub fn remove(&mut self, path: &[usize]) -> Option<Node> {
        let (&first, rest) = path.split_first()?;
        let removed = if rest.is_empty() {
            if first >= self.children.len() {
                return None;
            }
            self.children.remove(first)
        } else {
            self.children.get_mut(first)?.remove(rest)?
        };
        self.size = self.size.saturating_sub(removed.size);
        self.files = self.files.saturating_sub(removed.files);
        if let Some(c) = &mut self.cats {
            for (a, b) in c.iter_mut().zip(removed.category_sizes()) {
                *a = a.saturating_sub(b);
            }
        }
        Some(removed)
    }

    pub fn sort_by_name(&mut self) {
        self.children.sort_by_key(|c| c.name.to_lowercase());
        self.children.iter_mut().for_each(Node::sort_by_name);
    }

    pub fn sort_by_size(&mut self) {
        self.children.sort_by_key(|c| std::cmp::Reverse(c.size));
        self.children.iter_mut().for_each(Node::sort_by_size);
    }
}

#[derive(Debug, Clone)]
pub struct ScanOptions {
    /// Stay on the filesystem of the root (Unix only).
    pub one_filesystem: bool,
    /// Windows: read the NTFS master file table directly when running as
    /// Administrator (much faster); falls back to walking on any problem.
    pub fast_ntfs: bool,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self { one_filesystem: true, fast_ntfs: true }
    }
}

/// Live counters a UI can poll while a scan runs on another thread.
#[derive(Default)]
pub struct Progress {
    pub files: AtomicU64,
    pub bytes: AtomicU64,
    pub errors: AtomicU64,
    pub cancel: AtomicBool,
    /// Set when the fast NTFS (MFT) scan was used.
    pub fast: AtomicBool,
    /// Why the fast scan was not used, when it was tried and failed.
    pub note: Mutex<Option<String>>,
}

impl Progress {
    pub fn cancel(&self) {
        self.cancel.store(true, Relaxed);
    }
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Relaxed)
    }
}

struct Ctx<'a> {
    #[cfg_attr(not(unix), allow(dead_code))]
    opts: &'a ScanOptions,
    progress: &'a Progress,
    #[allow(dead_code)]
    root_dev: u64,
    seen_inodes: Mutex<HashSet<(u64, u64)>>,
}

/// Scans `root` and returns its size tree, sorted largest first.
/// Returns `Err` only if `root` itself cannot be read or the scan was cancelled.
pub fn scan(root: &Path, opts: &ScanOptions, progress: &Progress) -> std::io::Result<Node> {
    #[cfg(windows)]
    if opts.fast_ntfs {
        match crate::ntfs::try_scan(root, progress) {
            Ok(Some(node)) => {
                progress.fast.store(true, Relaxed);
                return Ok(node);
            }
            Ok(None) => {}
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => return Err(e),
            Err(e) => {
                *progress.note.lock().unwrap() = Some(crate::tf!("fast NTFS scan not used: {e}"));
                progress.files.store(0, Relaxed);
                progress.bytes.store(0, Relaxed);
            }
        }
    }
    let meta = fs::symlink_metadata(root)?;
    let ctx = Ctx {
        opts,
        progress,
        root_dev: dev_of(&meta),
        seen_inodes: Mutex::new(HashSet::new()),
    };
    let name = root.to_string_lossy().into_owned();
    let mut node = if meta.is_dir() {
        fs::read_dir(root)?; // surface permission errors on the root itself
        scan_dir(root.to_path_buf(), name, &ctx)
    } else {
        file_node(name, &meta, &ctx)
    };
    if progress.cancelled() {
        return Err(std::io::Error::new(std::io::ErrorKind::Interrupted, crate::t!("scan cancelled")));
    }
    node.sort_by_size();
    Ok(node)
}

fn scan_dir(path: PathBuf, name: String, ctx: &Ctx) -> Node {
    if ctx.progress.cancelled() {
        return Node::dir(name, Vec::new(), false);
    }
    let entries = match fs::read_dir(&path) {
        Ok(rd) => rd,
        Err(_) => {
            ctx.progress.errors.fetch_add(1, Relaxed);
            return Node::dir(name, Vec::new(), true);
        }
    };
    let mut children = Vec::new();
    let mut partial = false;

    let mut subdirs = Vec::new();
    for entry in entries {
        let Ok(entry) = entry else {
            partial = true;
            continue;
        };
        let child_name = entry.file_name().to_string_lossy().into_owned();
        let Ok(meta) = entry.metadata() else {
            // DirEntry::metadata does not follow symlinks.
            partial = true;
            ctx.progress.errors.fetch_add(1, Relaxed);
            continue;
        };
        if meta.is_dir() {
            if crosses_fs(&meta, ctx) {
                continue;
            }
            subdirs.push((entry.path(), child_name));
        } else {
            children.push(file_node(child_name, &meta, ctx));
        }
    }

    let dirs: Vec<Node> = subdirs
        .into_par_iter()
        .map(|(p, n)| scan_dir(p, n, ctx))
        .collect();
    children.extend(dirs);
    Node::dir(name, children, partial)
}

fn file_node(name: String, meta: &fs::Metadata, ctx: &Ctx) -> Node {
    let size = if is_duplicate_hardlink(meta, ctx) {
        0
    } else {
        disk_usage(meta)
    };
    ctx.progress.files.fetch_add(1, Relaxed);
    ctx.progress.bytes.fetch_add(size, Relaxed);
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs().min(u32::MAX as u64) as u32);
    Node::file(name, size, modified)
}

#[cfg(unix)]
fn disk_usage(meta: &fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    meta.blocks() * 512
}
#[cfg(not(unix))]
fn disk_usage(meta: &fs::Metadata) -> u64 {
    meta.len()
}

#[cfg(unix)]
fn dev_of(meta: &fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    meta.dev()
}
#[cfg(not(unix))]
fn dev_of(_: &fs::Metadata) -> u64 {
    0
}

fn crosses_fs(meta: &fs::Metadata, ctx: &Ctx) -> bool {
    #[cfg(unix)]
    {
        ctx.opts.one_filesystem && dev_of(meta) != ctx.root_dev
    }
    #[cfg(not(unix))]
    {
        let _ = (meta, ctx);
        false
    }
}

fn is_duplicate_hardlink(meta: &fs::Metadata, ctx: &Ctx) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() > 1 {
            let key = (meta.dev(), meta.ino());
            return !ctx.seen_inodes.lock().unwrap().insert(key);
        }
        false
    }
    #[cfg(not(unix))]
    {
        let _ = (meta, &ctx.seen_inodes);
        false
    }
}

/// What to look for in [`find_files`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filter {
    /// Case-insensitive part of the file name ("" = any).
    pub text: String,
    pub category: Option<Category>,
    /// Only files last modified before this Unix time.
    pub modified_before: Option<u32>,
}

impl Filter {
    fn matches(&self, n: &Node, text_lower: &str) -> bool {
        if n.is_dir {
            return false;
        }
        if let Some(c) = self.category
            && Category::of(&n.name) != c
        {
            return false;
        }
        if let Some(t) = self.modified_before
            && (n.modified == 0 || n.modified >= t)
        {
            return false;
        }
        text_lower.is_empty() || n.name.to_lowercase().contains(text_lower)
    }
}

/// One match: index path below the searched node, plus its size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub path: Vec<usize>,
    pub size: u64,
}

/// Result of [`find_files`].
#[derive(Debug, Clone, Default)]
pub struct Found {
    /// Largest matches first, at most `limit`.
    pub hits: Vec<Hit>,
    /// All matches (may be more than `hits`).
    pub count: u64,
    pub bytes: u64,
}

/// Finds the largest files below `node` that match `f`.
pub fn find_files(node: &Node, f: &Filter, limit: usize) -> Found {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;
    let text = f.text.trim().to_lowercase();
    let mut heap: BinaryHeap<Reverse<(u64, Vec<usize>)>> = BinaryHeap::new();
    let mut found = Found::default();
    let mut stack: Vec<(&Node, Vec<usize>)> = vec![(node, Vec::new())];
    while let Some((n, path)) = stack.pop() {
        for (i, c) in n.children.iter().enumerate() {
            if c.is_dir {
                let mut p = path.clone();
                p.push(i);
                stack.push((c, p));
            } else if f.matches(c, &text) {
                found.count += 1;
                found.bytes += c.size;
                if heap.len() < limit || heap.peek().is_some_and(|Reverse((s, _))| c.size > *s) {
                    let mut p = path.clone();
                    p.push(i);
                    heap.push(Reverse((c.size, p)));
                    if heap.len() > limit {
                        heap.pop();
                    }
                }
            }
        }
    }
    found.hits = heap.into_sorted_vec().into_iter().map(|Reverse((size, path))| Hit { path, size }).collect();
    found
}

/// Strips the `\\?\` prefix Windows adds to canonical paths
/// (`\\?\D:\Games` → `D:\Games`), keeping UNC paths as they are.
pub fn clean_path(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => p,
    }
}

/// Builds the absolute path of the node at `idx_path` below `root`.
pub fn path_of(root_path: &Path, root: &Node, idx_path: &[usize]) -> PathBuf {
    let mut p = root_path.to_path_buf();
    let mut n = root;
    for &i in idx_path {
        n = &n.children[i];
        p.push(&n.name);
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_largest_matching_files() {
        let f = |n: &str, s, m| Node::file(n.into(), s, m);
        let tree = Node::dir(
            "root".into(),
            vec![
                Node::dir("Videos".into(), vec![f("trip.mkv", 900, 100), f("clip.mp4", 50, 900)], false),
                Node::dir("Docs".into(), vec![f("Trip-notes.pdf", 10, 100), f("big.iso", 700, 500)], false),
                f("trip.jpg", 30, 100),
            ],
            false,
        );
        // Largest first, limited, with totals over all matches.
        let all = find_files(&tree, &Filter::default(), 2);
        assert_eq!(all.count, 5);
        assert_eq!(all.bytes, 1690);
        assert_eq!(all.hits.iter().map(|h| h.size).collect::<Vec<_>>(), vec![900, 700]);
        let p = &all.hits[0].path;
        assert_eq!(tree.at(p).unwrap().name, "trip.mkv");

        // Name (case-insensitive), type and age filters combine.
        let trip = Filter { text: "TRIP".into(), ..Default::default() };
        assert_eq!(find_files(&tree, &trip, 10).count, 3);
        let video = Filter { category: Some(Category::Video), ..trip.clone() };
        assert_eq!(find_files(&tree, &video, 10).count, 1);
        let old = Filter { modified_before: Some(200), ..Default::default() };
        assert_eq!(find_files(&tree, &old, 10).count, 3);
    }

    #[test]
    fn cleans_verbatim_paths() {
        assert_eq!(clean_path(PathBuf::from(r"\\?\D:\Games")), PathBuf::from(r"D:\Games"));
        assert_eq!(clean_path(PathBuf::from(r"\\?\UNC\srv\x")), PathBuf::from(r"\\?\UNC\srv\x"));
        assert_eq!(clean_path(PathBuf::from("/home")), PathBuf::from("/home"));
    }

    #[test]
    fn scans_and_removes() {
        let dir = std::env::temp_dir().join(format!("diskscope-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("a/b")).unwrap();
        fs::write(dir.join("a/b/big"), vec![1u8; 200_000]).unwrap();
        fs::write(dir.join("small"), b"hi").unwrap();

        let mut tree = scan(&dir, &ScanOptions::default(), &Progress::default()).unwrap();
        assert_eq!(tree.files, 2);
        assert_eq!(tree.children[0].name, "a"); // largest first
        let a_size = tree.children[0].size;
        assert!(a_size >= 200_000);
        assert_eq!(path_of(&dir, &tree, &[0, 0]), dir.join("a/b"));

        assert_eq!(tree.category_sizes().iter().sum::<u64>(), tree.size);
        let total = tree.size;
        tree.remove(&[0, 0]).unwrap();
        assert_eq!(tree.category_sizes().iter().sum::<u64>(), tree.size);
        assert_eq!(tree.size, total - a_size);
        assert_eq!(tree.files, 1);
        fs::remove_dir_all(&dir).unwrap();
    }
}
