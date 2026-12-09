//! Search by content speed on an image file:
//!     cargo run --release -p diskscope-core --example carvebench -- IMAGE [LIST]
//! Prints files found, time, throughput and how much was read from the
//! image (1.0x = every byte once); LIST saves the names and sizes found.
use diskscope_core::rawio::Volume;
use diskscope_core::recover::carve;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

struct Counted<'a>(&'a std::fs::File, AtomicU64);

impl Volume for Counted<'_> {
    fn read_at(&self, off: u64, buf: &mut [u8]) -> std::io::Result<()> {
        self.1.fetch_add(buf.len() as u64, Relaxed);
        self.0.read_at(off, buf)
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("usage: carvebench IMAGE [LIST]");
    let f = std::fs::File::open(&path).expect("open the image");
    let len = f.metadata().expect("image size").len();
    let v = Counted(&f, AtomicU64::new(0));
    let t = std::time::Instant::now();
    let l = carve::search(&v, len, |_, _| true).expect("search");
    let s = t.elapsed().as_secs_f64();
    if let Some(out) = args.next() {
        let found: Vec<String> = l.items.iter().map(|i| format!("{}\t{}", i.name, i.size)).collect();
        std::fs::write(out, found.join("\n")).expect("write the list");
    }
    println!("{} found, {s:.2} s, {:.0} MB/s, read {:.2}x the image", l.items.len(), len as f64 / s / 1e6, v.1.load(Relaxed) as f64 / len as f64);
}
