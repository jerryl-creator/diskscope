//! A background job with progress, cancel and a result, polled by the UI.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub struct Task<T> {
    pub done: AtomicU64,
    pub total: AtomicU64,
    pub cancel: AtomicBool,
    finished: AtomicBool,
    result: Mutex<Option<Result<T, String>>>,
    /// What the job is doing right now.
    pub note: Mutex<String>,
    started: Instant,
}

impl<T: Send + 'static> Task<T> {
    /// Runs `f` on a new thread.
    pub fn spawn(f: impl FnOnce(&Task<T>) -> Result<T, String> + Send + 'static) -> Arc<Task<T>> {
        let t = Arc::new(Task {
            done: AtomicU64::new(0),
            total: AtomicU64::new(0),
            cancel: AtomicBool::new(false),
            finished: AtomicBool::new(false),
            result: Mutex::new(None),
            note: Mutex::new(String::new()),
            started: Instant::now(),
        });
        let t2 = t.clone();
        std::thread::spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&t2)))
                .unwrap_or_else(|_| Err(crate::t!("internal error (see log)").into()));
            *t2.result.lock().unwrap() = Some(r);
            t2.finished.store(true, Relaxed);
        });
        t
    }
}

impl<T> Task<T> {
    pub fn is_finished(&self) -> bool {
        self.finished.load(Relaxed)
    }
    pub fn stop(&self) {
        self.cancel.store(true, Relaxed);
    }
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Relaxed)
    }
    pub fn fraction(&self) -> f32 {
        let t = self.total.load(Relaxed);
        if t == 0 { 0.0 } else { (self.done.load(Relaxed) as f64 / t as f64).min(1.0) as f32 }
    }
    pub fn set_note(&self, s: impl Into<String>) {
        *self.note.lock().unwrap() = s.into();
    }
    pub fn note(&self) -> String {
        self.note.lock().unwrap().clone()
    }
    pub fn elapsed_secs(&self) -> u64 {
        self.started.elapsed().as_secs()
    }
    /// Takes the result once the job has finished.
    pub fn take(&self) -> Option<Result<T, String>> {
        if self.is_finished() { self.result.lock().unwrap().take() } else { None }
    }
}
