//! Cleanup suggestions, found from a scan tree (no extra disk access).
//!
//! Only things that are safe to remove are suggested: caches and temp
//! files that programs recreate, build output that is rebuilt, crash
//! dumps, and old installers / archives in a Downloads folder. Removal
//! always goes through the trash, so it can be undone.

use crate::scan::Node;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Temp,
    BrowserCache,
    AppCache,
    CrashDumps,
    BuildOutput,
    OldDownload,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Temp => crate::t!("Temp files"),
            Kind::BrowserCache => crate::t!("Browser cache"),
            Kind::AppCache => crate::t!("App cache"),
            Kind::CrashDumps => crate::t!("Crash dumps"),
            Kind::BuildOutput => crate::t!("Build output"),
            Kind::OldDownload => crate::t!("Old download"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    /// Index path from the scanned root.
    pub path: Vec<usize>,
    pub size: u64,
    pub kind: Kind,
    /// One line explaining why this is safe to remove.
    pub why: String,
}

/// Smallest item worth suggesting.
const MIN_SIZE: u64 = 1 << 20;
/// Downloads untouched for this long count as old.
const OLD_DAYS: u32 = 30;

const INSTALLER_EXT: [&str; 12] = ["exe", "msi", "iso", "zip", "7z", "rar", "dmg", "deb", "rpm", "appimage", "pkg", "msix"];

fn ext(name: &str) -> String {
    name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default()
}

fn has_child(n: &Node, name: &str) -> bool {
    n.children.iter().any(|c| c.name.eq_ignore_ascii_case(name))
}

/// Decides whether folder `n` (with lowercase ancestor names `up`, nearest
/// last, and its parent folder) is a cleanup target.
fn classify_dir(n: &Node, up: &[String], parent: Option<&Node>) -> Option<(Kind, String)> {
    // Every name below is ASCII: compare without lowercasing (no
    // allocation; this runs for every folder of a scan).
    let is = |s: &str| n.name.eq_ignore_ascii_case(s);
    let p1 = up.last().map(String::as_str).unwrap_or("");
    let p2 = up.len().checked_sub(2).map_or("", |i| up[i].as_str());
    let under = |s: &str| up.iter().any(|u| u == s);

    // Windows user temp: AppData\Local\Temp; system temp: Windows\Temp.
    if is("temp") && ((p1 == "local" && p2 == "appdata") || p1 == "windows") {
        return Some((Kind::Temp, crate::t!("Temporary files left by installers and apps").into()));
    }
    if is("crashdumps") && p1 == "local" || is("minidump") && p1 == "windows" {
        return Some((Kind::CrashDumps, crate::t!("Crash reports, only useful for debugging a past crash").into()));
    }
    // Chromium browsers (Chrome, Edge, Brave…): caches inside a profile.
    if ["cache", "code cache", "gpucache", "shadercache", "grshadercache"].into_iter().any(is)
        && under("user data")
    {
        return Some((Kind::BrowserCache, crate::t!("Browser cache; the browser downloads it again when needed").into()));
    }
    // Firefox profile cache.
    if is("cache2") && (under("profiles") || under("firefox")) {
        return Some((Kind::BrowserCache, crate::t!("Firefox cache; downloaded again when needed").into()));
    }
    // Linux/XDG user cache folder.
    if is(".cache") && !up.is_empty() {
        return Some((Kind::AppCache, crate::t!("App caches in your home folder; apps rebuild them").into()));
    }
    // Build output next to its project file.
    if let Some(parent) = parent {
        if is("target") && has_child(parent, "Cargo.toml") {
            return Some((Kind::BuildOutput, crate::t!("Rust build output; `cargo build` recreates it").into()));
        }
        if is("node_modules") && has_child(parent, "package.json") {
            return Some((Kind::BuildOutput, crate::t!("Node packages; `npm install` restores them").into()));
        }
    }
    if is("__pycache__") {
        return Some((Kind::BuildOutput, crate::t!("Compiled Python files; recreated automatically").into()));
    }
    None
}

/// A folder still to look at: it, its index path, and the lowercase
/// names of its ancestors.
type Folder<'a> = (&'a Node, Vec<usize>, std::rc::Rc<Vec<String>>);

/// Finds cleanup suggestions in `root`, largest first. `now` is the
/// current Unix time (for the age of downloads).
pub fn suggest(root: &Node, now: u32) -> Vec<Suggestion> {
    use std::rc::Rc;
    let mut out = Vec::new();
    // (folder, its index path, lowercase names of its ancestors). The
    // ancestor list is built once per folder and shared by its subfolders:
    // this walks every file of a scan, so nothing is allocated per file.
    let mut stack: Vec<Folder> = vec![(root, Vec::new(), Rc::new(Vec::new()))];
    let old_before = now.saturating_sub(OLD_DAYS * 86_400);
    while let Some((n, path, up)) = stack.pop() {
        let in_downloads = n.name.eq_ignore_ascii_case("downloads");
        let mut here: Option<Rc<Vec<String>>> = None;
        let child = |i: usize| {
            let mut p = Vec::with_capacity(path.len() + 1);
            p.extend_from_slice(&path);
            p.push(i);
            p
        };
        for (i, c) in n.children.iter().enumerate() {
            if c.is_dir {
                let here = here.get_or_insert_with(|| Rc::new(up_with(&up, &n.name)));
                if let Some((kind, why)) = classify_dir(c, here, Some(n)) {
                    if c.size >= MIN_SIZE {
                        out.push(Suggestion { path: child(i), size: c.size, kind, why });
                    }
                    continue; // never suggest something inside a suggestion
                }
                if !c.children.is_empty() {
                    stack.push((c, child(i), here.clone()));
                }
            } else if in_downloads
                && c.size >= MIN_SIZE
                && c.modified != 0
                && c.modified < old_before
                && INSTALLER_EXT.contains(&ext(&c.name).as_str())
            {
                let days = (now.saturating_sub(c.modified)) / 86_400;
                out.push(Suggestion {
                    path: child(i),
                    size: c.size,
                    kind: Kind::OldDownload,
                    why: crate::tf!("Installer or archive in Downloads, untouched for {days} days"),
                });
            }
        }
    }
    out.sort_by_key(|s| std::cmp::Reverse(s.size));
    out
}

fn up_with(up: &[String], name: &str) -> Vec<String> {
    let mut v = up.to_vec();
    v.push(name.to_lowercase());
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1 << 20;
    const DAY: u32 = 86_400;
    const NOW: u32 = 1_800_000_000;

    fn f(name: &str, size: u64, modified: u32) -> Node {
        Node::file(name.into(), size, modified)
    }
    fn d(name: &str, children: Vec<Node>) -> Node {
        Node::dir(name.into(), children, false)
    }

    fn tree() -> Node {
        d(
            "C:\\",
            vec![
                d("Windows", vec![d("Temp", vec![f("a.tmp", 40 * MB, 0)]), d("System32", vec![f("big.dll", 900 * MB, 0)])]),
                d(
                    "Users",
                    vec![d(
                        "jerry",
                        vec![
                            d(
                                "AppData",
                                vec![d(
                                    "Local",
                                    vec![
                                        d("Temp", vec![f("setup.log", 5 * MB, 0)]),
                                        d("CrashDumps", vec![f("game.dmp", 300 * MB, 0)]),
                                        d(
                                            "Google",
                                            vec![d(
                                                "Chrome",
                                                vec![d("User Data", vec![d("Default", vec![d("Cache", vec![f("data_1", 120 * MB, 0)])])])],
                                            )],
                                        ),
                                    ],
                                )],
                            ),
                            d(
                                "Downloads",
                                vec![
                                    f("old-setup.exe", 80 * MB, NOW - 90 * DAY),
                                    f("new-setup.exe", 80 * MB, NOW - 2 * DAY),
                                    f("photo.jpg", 10 * MB, NOW - 400 * DAY),
                                    f("tiny.zip", 1000, NOW - 400 * DAY),
                                ],
                            ),
                            d(
                                "project",
                                vec![
                                    f("Cargo.toml", 1000, 0),
                                    d("target", vec![f("app", 2000 * MB, 0)]),
                                    d("src", vec![d("target", vec![f("not-build", 50 * MB, 0)])]),
                                ],
                            ),
                            d("web", vec![f("package.json", 500, 0), d("node_modules", vec![d("x", vec![d("node_modules", vec![f("y.js", 9 * MB, 0)])]), f("z.js", 30 * MB, 0)])]),
                        ],
                    )],
                ),
            ],
        )
    }

    #[test]
    fn finds_safe_targets_only() {
        let t = tree();
        let s = suggest(&t, NOW);
        let names: Vec<(String, Kind)> = s.iter().map(|x| (t.at(&x.path).unwrap().name.clone(), x.kind)).collect();
        let has = |n: &str, k: Kind| names.iter().any(|(a, b)| a == n && *b == k);

        assert!(has("target", Kind::BuildOutput), "{names:?}");
        assert!(has("node_modules", Kind::BuildOutput));
        assert!(has("CrashDumps", Kind::CrashDumps));
        assert!(has("Cache", Kind::BrowserCache));
        assert!(has("old-setup.exe", Kind::OldDownload));
        assert_eq!(names.iter().filter(|(_, k)| *k == Kind::Temp).count(), 2, "both temp folders");

        // Not suggested: recent download, non-installer, tiny files,
        // a "target" folder that is not next to Cargo.toml, system files,
        // and nothing nested inside an existing suggestion.
        assert!(!names.iter().any(|(n, _)| n == "new-setup.exe" || n == "photo.jpg" || n == "tiny.zip"));
        assert!(!names.iter().any(|(n, _)| n == "System32" || n == "big.dll"));
        assert_eq!(names.iter().filter(|(n, _)| n == "target").count(), 1);
        assert_eq!(names.iter().filter(|(n, _)| n == "node_modules").count(), 1);

        // Largest first, sizes match the tree.
        assert!(s.windows(2).all(|w| w[0].size >= w[1].size));
        assert_eq!(t.at(&s[0].path).unwrap().size, s[0].size);
    }
}
