//! Recover files → preview of one file: a thumbnail for photos, the first
//! lines of text or a hex dump, and whether the content still looks like
//! what the name says (the honest answer to "will this file be any good?").

use disksight_core::{t, tf};
use crate::icons;
use crate::theme::{GREEN, RED, YELLOW, card, pal};
use disksight_core::preview::{self, Verdict};
use disksight_core::recover::{self, Listing, Source};
use disksight_core::task::Task;
use disksight_core::units::human;
use eframe::egui::{self, RichText};
use std::sync::Arc;

/// Pictures larger than this are not read for a thumbnail.
const IMAGE_MAX: u64 = 48 << 20;

pub struct Loaded {
    verdict: Verdict,
    /// Text lines or a hex dump.
    body: String,
    /// Thumbnail pixels (RGBA) and size.
    image: Option<(usize, usize, Vec<u8>)>,
    read: usize,
    damaged: bool,
}

#[derive(Default)]
pub struct PreviewUi {
    item: Option<usize>,
    task: Option<Arc<Task<Loaded>>>,
    shown: Option<(Loaded, Option<egui::TextureHandle>)>,
    error: Option<String>,
}

impl PreviewUi {
    pub fn busy(&self) -> bool {
        self.task.is_some()
    }

    pub fn clear(&mut self) {
        if let Some(t) = &self.task {
            t.stop();
        }
        *self = PreviewUi::default();
    }

    pub fn selected(&self) -> Option<usize> {
        self.item
    }

    /// Starts reading file `i` of `listing` in the background.
    pub fn request(&mut self, i: usize, src: Source, listing: Arc<Listing>) {
        self.clear();
        self.item = Some(i);
        self.task = Some(Task::spawn(move |_| load(&src, &listing, i).map_err(|e| e.to_string())));
    }

    /// Shows the preview card; true when "Recover this file" was clicked
    /// (enabled when `can_recover`).
    pub fn show(&mut self, ui: &mut egui::Ui, listing: &Listing, can_recover: bool) -> bool {
        let Some(i) = self.item else { return false };
        let Some(it) = listing.items.get(i) else { return false };
        let mut recover = false;
        if let Some(t) = &self.task
            && let Some(r) = t.take()
        {
            match r {
                Ok(l) => {
                    let tex = l.image.as_ref().map(|(w, h, px)| {
                        let img = egui::ColorImage::from_rgba_unmultiplied([*w, *h], px);
                        ui.ctx().load_texture(format!("preview-{i}"), img, egui::TextureOptions::LINEAR)
                    });
                    self.shown = Some((l, tex));
                }
                Err(e) => self.error = Some(e),
            }
            self.task = None;
        }
        let p = pal(ui);
        ui.add_space(12.0);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(icons::MAGNIFYING_GLASS).color(p.accent));
                ui.label(RichText::new(&it.name).strong());
                ui.label(RichText::new(format!("{} · {}", human(it.size), it.condition.label())).color(p.weak));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button(t!("Close")).clicked() {
                        self.item = None;
                    }
                    if ui
                        .add_enabled(can_recover && it.condition.recoverable(), egui::Button::new(tf!("{}  Recover this file", icons::ARROW_U_UP_LEFT)))
                        .on_hover_text(t!("Copies just this file to the Save to folder"))
                        .clicked()
                    {
                        recover = true;
                    }
                });
            });
            if self.task.is_some() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(t!("Reading…"));
                });
                return;
            }
            if let Some(e) = &self.error {
                ui.colored_label(RED, tf!("Could not read it: {e}"));
                return;
            }
            let Some((l, tex)) = &self.shown else { return };
            let (c, icon) = match l.verdict.good() {
                Some(true) => (GREEN, icons::SHIELD_CHECK),
                Some(false) => (RED, icons::WARNING),
                None => (p.weak, icons::MAGNIFYING_GLASS),
            };
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(icon).color(c));
                ui.label(RichText::new(l.verdict.message()).color(c));
            });
            if l.damaged {
                ui.colored_label(YELLOW, t!("Some parts could not be read and show as zeros."));
            }
            ui.add_space(6.0);
            if let Some(t) = tex {
                let size = t.resolution_vec2();
                let scale = (360.0 / size.y).min(ui.available_width() / size.x).min(1.0);
                ui.image((t.id(), size * scale));
            } else if !l.body.is_empty() {
                egui::ScrollArea::vertical().max_height(220.0).id_salt("preview-body").show(ui, |ui| {
                    ui.add(egui::Label::new(RichText::new(&l.body).monospace().size(12.0)).wrap_mode(egui::TextWrapMode::Extend));
                });
            }
            ui.label(RichText::new(tf!("First {} read from the disk; nothing is written.", human(l.read as u64))).small().color(p.weak));
        });
        recover
    }
}

fn load(src: &Source, listing: &Listing, i: usize) -> std::io::Result<Loaded> {
    let it = &listing.items[i];
    let raw = preview::is_raw(&it.name);
    let image = raw || (preview::is_image(&it.name) && it.size <= IMAGE_MAX);
    let max = if raw { preview::RAW_READ } else if image { IMAGE_MAX } else { 64 << 10 };
    let (bytes, damaged) = recover::with_volume(src, |v| {
        let idx = listing.items.iter().position(|x| x.record == it.record && x.name == it.name).unwrap_or(i);
        recover::read_item(v, listing, idx, max)
    })?;
    let verdict = preview::verdict(&it.name, &bytes);
    let mut out = Loaded { verdict, body: String::new(), image: None, read: bytes.len(), damaged };
    if image
        && matches!(verdict, Verdict::Matches(_))
        && let Some(pic) = preview::picture(&it.name, &bytes)
        && let Ok(img) = image::load_from_memory(pic)
    {
        let t = img.thumbnail(720, 480).to_rgba8();
        out.image = Some((t.width() as usize, t.height() as usize, t.into_raw()));
        return Ok(out);
    }
    out.body = if verdict == Verdict::Text { preview::text(&bytes, 40) } else { preview::hex(&bytes, 512) };
    Ok(out)
}
