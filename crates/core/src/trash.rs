//! Move a file or folder to the OS trash / Recycle Bin (recoverable).
//! [`plan`] is the dry run; [`apply`] performs it.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Plan {
    pub path: PathBuf,
    pub size: u64,
    pub files: u64,
    pub problems: Vec<String>,
}

impl Plan {
    pub fn ok(&self) -> bool {
        self.problems.is_empty()
    }
    pub fn describe(&self) -> String {
        let mut s = crate::tf!("Move to trash: {}\n{} in {} file(s). Recoverable from the trash.",
            self.path.display(),
            crate::units::human(self.size),
            self.files
        );
        for p in &self.problems {
            s.push_str("\n✗ ");
            s.push_str(p);
        }
        s
    }
}

fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

/// Dry run. Refuses filesystem roots and the home folder itself.
pub fn plan(path: &Path, size: u64, files: u64) -> Plan {
    let mut problems = Vec::new();
    if path.parent().is_none() || path.components().count() <= 1 {
        problems.push(crate::t!("refusing to trash a filesystem root").into());
    }
    if home().is_some_and(|h| h == path) {
        problems.push(crate::t!("refusing to trash your home folder").into());
    }
    if std::fs::symlink_metadata(path).is_err() {
        problems.push(crate::t!("path no longer exists").into());
    }
    Plan {
        path: path.to_path_buf(),
        size,
        files,
        problems,
    }
}

pub fn apply(plan: &Plan) -> Result<(), String> {
    if !plan.ok() {
        return Err(plan.problems.join("; "));
    }
    ::trash::delete(&plan.path).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refuses_roots() {
        assert!(!plan(Path::new("/"), 0, 0).ok());
        if let Some(h) = home() {
            assert!(!plan(&h, 0, 0).ok());
        }
    }
}
