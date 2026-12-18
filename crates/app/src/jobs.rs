//! Background jobs, listed for the job tray.

use serde::Serialize;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

/// How far a job is, 0..=1; None when it can't tell.
pub type Progress = Box<dyn Fn() -> Option<f64> + Send + Sync>;

struct Entry {
    id: u64,
    icon: &'static str,
    label: Box<dyn Fn() -> String + Send + Sync>,
    /// The page that shows the job (the interface's route name).
    page: &'static str,
    progress: Option<Progress>,
    done: Arc<AtomicBool>,
}

#[derive(Default)]
pub struct Jobs {
    next: AtomicU64,
    list: Mutex<Vec<Entry>>,
    /// Tells the interface a job started, so it shows without waiting for
    /// its next (slow, while idle) look at the list.
    on_add: OnceLock<Box<dyn Fn() + Send + Sync>>,
}

/// Ends its job when finished or dropped.
pub struct Handle(Arc<AtomicBool>);

impl Handle {
    pub fn finish(self) {}
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.0.store(true, Relaxed);
    }
}

#[derive(Serialize)]
pub struct JobView {
    id: u64,
    icon: &'static str,
    label: String,
    page: &'static str,
    frac: Option<f64>,
}

impl Jobs {
    pub fn add(&self, icon: &'static str, label: impl Into<String>, page: &'static str, progress: Option<Progress>) -> Handle {
        let label = label.into();
        self.add_live(icon, Box::new(move || label.clone()), page, progress)
    }

    /// A job whose label changes while it runs (counts, the current step).
    pub fn add_live(&self, icon: &'static str, label: Box<dyn Fn() -> String + Send + Sync>, page: &'static str, progress: Option<Progress>) -> Handle {
        let done = Arc::new(AtomicBool::new(false));
        let id = self.next.fetch_add(1, Relaxed);
        self.list.lock().unwrap().push(Entry { id, icon, label, page, progress, done: done.clone() });
        if let Some(f) = self.on_add.get() {
            f();
        }
        Handle(done)
    }

    pub fn set_on_add(&self, f: impl Fn() + Send + Sync + 'static) {
        let _ = self.on_add.set(Box::new(f));
    }

    /// Running jobs; finished ones are dropped from the list.
    pub fn list(&self) -> Vec<JobView> {
        let mut list = self.list.lock().unwrap();
        list.retain(|e| !e.done.load(Relaxed));
        list.iter()
            .map(|e| JobView {
                id: e.id,
                icon: e.icon,
                label: (e.label)(),
                page: e.page,
                frac: e.progress.as_ref().and_then(|p| p()).map(|f| f.clamp(0.0, 1.0)),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finished_jobs_leave_the_list() {
        let jobs = Jobs::default();
        let a = jobs.add("x", "a", "p", Some(Box::new(|| Some(1.5))));
        let b = jobs.add("y", "b", "p", None);
        let l = jobs.list();
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].frac, Some(1.0));
        assert_eq!(l[1].frac, None);
        a.finish();
        drop(b);
        assert!(jobs.list().is_empty());
    }
}
