//! Disk usage scan speed:
//!     cargo run --release -p diskscope-core --example scanbench -- PATH
use diskscope_core::scan::{Progress, ScanOptions, scan};
use std::sync::atomic::Ordering::Relaxed;

fn main() {
    let path = std::env::args().nth(1).expect("usage: scanbench PATH");
    let progress = Progress::default();
    let t = std::time::Instant::now();
    let root = scan(std::path::Path::new(&path), &ScanOptions::default(), &progress).expect("scan");
    println!("{} files, {} bytes, {:.2?}", progress.files.load(Relaxed), root.size, t.elapsed());
}
