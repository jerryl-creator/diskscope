//! Recover files → photo grid: small thumbnails of the tiles on screen,
//! read from the disk in the background a few at a time.

use disksight_core::preview::{self, Verdict};
use disksight_core::recover::{self, Listing, Source};
use disksight_core::task::Task;
use eframe::egui;
use std::collections::HashMap;
use std::sync::Arc;

/// Longest side of a thumbnail, in pixels.
const SIDE: u32 = 256;
/// Pictures larger than this are not read for a thumbnail.
const READ_MAX: u64 = 48 << 20;
/// Pictures kept in (graphics) memory, ~260 KiB each: a few screens' worth
/// of tiles. Past this, those not on screen are dropped and read again if
/// scrolled back to. (Integrated graphics use normal RAM for them.)
const KEEP: usize = 300;
/// Thumbnails read per background task.
const BATCH: usize = 8;

pub enum Thumb {
    Loading,
    Image(egui::TextureHandle),
    /// Not a picture, too big, or not decodable; the content verdict if
    /// the bytes were read.
    None(Option<Verdict>),
}

type Pixels = (usize, usize, Vec<u8>);
type Batch = Vec<(usize, Result<Pixels, Option<Verdict>>)>;

#[derive(Default)]
pub struct Thumbs {
    /// The listing the cache belongs to (its address).
    listing: usize,
    cache: HashMap<usize, Thumb>,
    job: Option<Arc<Task<Batch>>>,
}

impl Thumbs {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    pub fn stop(&self) {
        if let Some(j) = &self.job {
            j.stop();
        }
    }

    pub fn clear(&mut self) {
        if let Some(j) = &self.job {
            j.stop();
        }
        *self = Thumbs::default();
    }

    pub fn get(&self, i: usize) -> Option<&Thumb> {
        self.cache.get(&i)
    }

    /// Turns a finished batch into textures, then starts reading the tiles
    /// in `want` (those on screen) that have no thumbnail yet.
    pub fn update(&mut self, ctx: &egui::Context, src: &Source, listing: &Arc<Listing>, want: &[usize]) {
        let key = Arc::as_ptr(listing) as usize;
        if key != self.listing {
            self.clear();
            self.listing = key;
        }
        if let Some(j) = &self.job {
            let Some(r) = j.take() else { return };
            for (i, t) in r.unwrap_or_default() {
                let thumb = match t {
                    Ok((w, h, px)) => {
                        let img = egui::ColorImage::from_rgba_unmultiplied([w, h], &px);
                        Thumb::Image(ctx.load_texture(format!("thumb-{key}-{i}"), img, egui::TextureOptions::LINEAR))
                    }
                    Err(v) => Thumb::None(v),
                };
                self.cache.insert(i, thumb);
            }
            // A stopped batch leaves tiles "loading": ask again.
            self.cache.retain(|_, t| !matches!(t, Thumb::Loading));
            self.job = None;
        }
        let todo: Vec<usize> = want.iter().copied().filter(|i| !self.cache.contains_key(i)).take(BATCH).collect();
        if todo.is_empty() {
            return;
        }
        let pictures = self.cache.values().filter(|t| matches!(t, Thumb::Image(_))).count();
        if pictures + todo.len() > KEEP {
            let on_screen: std::collections::HashSet<usize> = want.iter().copied().collect();
            self.cache.retain(|i, t| !matches!(t, Thumb::Image(_)) || on_screen.contains(i));
        }
        for &i in &todo {
            self.cache.insert(i, Thumb::Loading);
        }
        let (src, l) = (src.clone(), listing.clone());
        self.job = Some(Task::spawn(move |t| {
            recover::with_volume(&src, |v| {
                let mut out = Vec::new();
                for i in todo {
                    if t.cancelled() {
                        break;
                    }
                    let it = &l.items[i];
                    // RAW files are shown by the preview near their start.
                    let max = if preview::is_raw(&it.name) { preview::RAW_READ } else { READ_MAX };
                    let r = if !preview::shows_picture(&it.name) || it.size == 0 || (it.size > READ_MAX && !preview::is_raw(&it.name)) {
                        Err(None)
                    } else {
                        match recover::read_item(v, &l, i, max) {
                            Ok((bytes, _)) => decode(&it.name, &bytes),
                            Err(_) => Err(None),
                        }
                    };
                    out.push((i, r));
                }
                Ok(out)
            })
            .map_err(|e| e.to_string())
        }));
    }
}

/// A thumbnail, if the bytes still look like the picture the name says.
fn decode(name: &str, bytes: &[u8]) -> Result<Pixels, Option<Verdict>> {
    let v = preview::verdict(name, bytes);
    if !matches!(v, Verdict::Matches(_)) {
        return Err(Some(v));
    }
    let pic = preview::picture(name, bytes).ok_or(Some(v))?;
    let img = image::load_from_memory(pic).map_err(|_| Some(v))?;
    let t = img.thumbnail(SIDE, SIDE).to_rgba8();
    Ok((t.width() as usize, t.height() as usize, t.into_raw()))
}

#[cfg(test)]
mod tests {
    /// Manual check: DISKSIGHT_RAW_DIR=<folder of camera RAW files> makes a
    /// thumbnail of each from the first bytes, as the photo grid does.
    #[test]
    #[ignore]
    fn real_raw_thumbnails() {
        let Some(dir) = std::env::var_os("DISKSIGHT_RAW_DIR") else { return };
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            let name = p.file_name().unwrap().to_string_lossy().to_string();
            let mut b = std::fs::read(&p).unwrap();
            b.truncate(disksight_core::preview::RAW_READ as usize);
            let t = std::time::Instant::now();
            match super::decode(&name, &b) {
                Ok((w, h, _)) => println!("OK {name}: {w}x{h} in {:?}", t.elapsed()),
                Err(v) => panic!("{name}: no thumbnail ({v:?})"),
            }
        }
    }
}
