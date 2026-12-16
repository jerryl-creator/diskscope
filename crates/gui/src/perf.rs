//! `DISKSIGHT_PERF=1`: startup timeline and frame times on stderr, for
//! finding what makes the app slow. `DISKSIGHT_PERF=N` (a number) also
//! draws N frames as fast as it can and then quits, for timing runs.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

static START: OnceLock<Instant> = OnceLock::new();

fn on() -> Option<&'static str> {
    static ON: OnceLock<Option<String>> = OnceLock::new();
    ON.get_or_init(|| std::env::var("DISKSIGHT_PERF").ok()).as_deref()
}

/// Call first thing in main.
pub fn start() {
    START.get_or_init(Instant::now);
}

/// A step of startup, with the time since the process started.
pub fn mark(what: &str) {
    if on().is_some() {
        eprintln!("perf {:>8.1} ms  {what}", START.get_or_init(Instant::now).elapsed().as_secs_f64() * 1e3);
    }
}

#[derive(Default)]
pub struct Frames {
    times: Vec<Duration>,
    done: bool,
}

impl Frames {
    /// After each frame's UI code: records it; returns true to quit.
    pub fn frame(&mut self, ctx: &eframe::egui::Context, took: Duration) -> bool {
        let Some(v) = on() else { return false };
        if self.done {
            return true;
        }
        if self.times.is_empty() {
            mark(&format!("first frame built in {:.1} ms", took.as_secs_f64() * 1e3));
        }
        if took > Duration::from_millis(20) {
            mark(&format!("slow frame #{}: {:.1} ms", self.times.len(), took.as_secs_f64() * 1e3));
        }
        self.times.push(took);
        let Ok(n) = v.parse::<usize>() else { return false };
        ctx.request_repaint();
        if self.times.len() < n.max(2) {
            return false;
        }
        let mut t: Vec<f64> = self.times[1..].iter().map(|d| d.as_secs_f64() * 1e3).collect();
        t.sort_by(f64::total_cmp);
        let avg = t.iter().sum::<f64>() / t.len() as f64;
        eprintln!("perf frames {}: avg {avg:.2} ms, median {:.2}, p95 {:.2}, max {:.2} (UI code only, first frame excluded)", t.len(), t[t.len() / 2], t[t.len() * 95 / 100], t[t.len() - 1]);
        mark("done");
        self.done = true;
        true
    }
}
