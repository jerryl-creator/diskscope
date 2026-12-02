//! Visual identity: one accent colour, quiet surfaces, rounded cards,
//! the system UI font and Phosphor icons. Dark and light palettes.

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, RichText,
    Stroke, TextStyle, Theme, vec2,
};
use diskscope_core::category::Category;
use std::sync::{Arc, RwLock};

pub const GREEN: Color32 = Color32::from_rgb(0x34, 0xc7, 0x59);
pub const YELLOW: Color32 = Color32::from_rgb(0xe8, 0xa3, 0x17);
pub const RED: Color32 = Color32::from_rgb(0xef, 0x4b, 0x4b);

/// Colours of one theme.
#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub accent: Color32,
    pub accent_soft: Color32,
    pub bg: Color32,
    pub sidebar: Color32,
    pub card: Color32,
    pub border: Color32,
    pub track: Color32,
    pub text: Color32,
    pub weak: Color32,
    /// Tile colours per file-type category, in `Category::ALL` order.
    pub cat: [Color32; Category::COUNT],
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ThemeName {
    Midnight,
    Graphite,
    Frost,
    Paper,
}

impl ThemeName {
    pub const ALL: [ThemeName; 4] = [ThemeName::Midnight, ThemeName::Graphite, ThemeName::Frost, ThemeName::Paper];

    pub fn label(self) -> &'static str {
        match self {
            ThemeName::Midnight => "Midnight",
            ThemeName::Graphite => "Graphite",
            ThemeName::Frost => "Frost",
            ThemeName::Paper => "Paper",
        }
    }

    pub fn parse(s: &str) -> Option<ThemeName> {
        match s.trim().to_ascii_lowercase().as_str() {
            "midnight" | "dark" => Some(ThemeName::Midnight),
            "graphite" | "mono" => Some(ThemeName::Graphite),
            "frost" => Some(ThemeName::Frost),
            "paper" | "light" => Some(ThemeName::Paper),
            _ => None,
        }
    }

    pub fn palette(self) -> Palette {
        match self {
            ThemeName::Midnight => Palette {
                dark: true,
                accent: rgb(0x6e, 0x8e, 0xff),
                accent_soft: rgb(0x26, 0x2f, 0x52),
                bg: rgb(0x13, 0x15, 0x1a),
                sidebar: rgb(0x0e, 0x10, 0x14),
                card: rgb(0x1b, 0x1e, 0x25),
                border: rgb(0x2a, 0x2e, 0x38),
                track: rgb(0x2a, 0x2e, 0x38),
                text: rgb(0xe7, 0xe9, 0xee),
                weak: rgb(0x8d, 0x94, 0xa3),
                cat: [
                    rgb(0x6e, 0x8e, 0xff), rgb(0x34, 0xc7, 0xa5), rgb(0xf4, 0x72, 0xb6), rgb(0xe8, 0xa3, 0x17),
                    rgb(0xa7, 0x8b, 0xfa), rgb(0xf9, 0x73, 0x16), rgb(0x38, 0xbd, 0xf8), rgb(0x4b, 0x52, 0x63),
                ],
            },
            ThemeName::Graphite => Palette {
                dark: true,
                accent: rgb(0xff, 0x8a, 0x3d),
                accent_soft: rgb(0x2e, 0x1e, 0x13),
                bg: rgb(0x0c, 0x0c, 0x0d),
                sidebar: rgb(0x0c, 0x0c, 0x0d),
                card: rgb(0x17, 0x17, 0x18),
                border: rgb(0x27, 0x27, 0x29),
                track: rgb(0x24, 0x24, 0x26),
                text: rgb(0xf2, 0xf2, 0xf2),
                weak: rgb(0x8a, 0x8a, 0x8c),
                cat: [
                    rgb(0xff, 0x8a, 0x3d), rgb(0xd9, 0xd9, 0xd9), rgb(0xc4, 0x6a, 0x2f), rgb(0xa6, 0xa6, 0xa6),
                    rgb(0x80, 0x80, 0x80), rgb(0xff, 0xb7, 0x80), rgb(0x5e, 0x5e, 0x60), rgb(0x33, 0x33, 0x35),
                ],
            },
            ThemeName::Frost => Palette {
                dark: true,
                accent: rgb(0x7c, 0xc4, 0xd8),
                accent_soft: rgb(0x2c, 0x46, 0x52),
                bg: rgb(0x1f, 0x26, 0x33),
                sidebar: rgb(0x1a, 0x20, 0x2b),
                card: rgb(0x27, 0x30, 0x41),
                border: rgb(0x34, 0x3e, 0x52),
                track: rgb(0x33, 0x3d, 0x50),
                text: rgb(0xe5, 0xec, 0xf4),
                weak: rgb(0x93, 0xa1, 0xb5),
                cat: [
                    rgb(0x7c, 0xc4, 0xd8), rgb(0x9f, 0xd3, 0xa8), rgb(0xc7, 0x9b, 0xd6), rgb(0xe6, 0xc2, 0x7a),
                    rgb(0x8f, 0xa9, 0xe0), rgb(0xe0, 0x9f, 0x8a), rgb(0x88, 0xc0, 0xb0), rgb(0x45, 0x50, 0x66),
                ],
            },
            ThemeName::Paper => Palette {
                dark: false,
                accent: rgb(0x2f, 0x6f, 0xde),
                accent_soft: rgb(0xe2, 0xeb, 0xfb),
                bg: rgb(0xf6, 0xf5, 0xf1),
                sidebar: rgb(0xee, 0xec, 0xe6),
                card: rgb(0xff, 0xff, 0xff),
                border: rgb(0xe2, 0xe0, 0xd9),
                track: rgb(0xe9, 0xe7, 0xe1),
                text: rgb(0x1d, 0x1f, 0x23),
                weak: rgb(0x6b, 0x6e, 0x75),
                cat: [
                    rgb(0x2f, 0x6f, 0xde), rgb(0x1f, 0x9e, 0x78), rgb(0xd6, 0x46, 0x7e), rgb(0xd9, 0x94, 0x18),
                    rgb(0x7c, 0x5c, 0xd6), rgb(0xe0, 0x62, 0x2b), rgb(0x0e, 0x93, 0xb8), rgb(0xc9, 0xcc, 0xd3),
                ],
            },
        }
    }
}

static CURRENT: RwLock<ThemeName> = RwLock::new(ThemeName::Midnight);

pub fn current() -> ThemeName {
    *CURRENT.read().unwrap()
}

/// Palette of the active theme.
pub fn pal(_ui: &egui::Ui) -> Palette {
    current().palette()
}

/// Tile colour for a file-type category.
pub fn cat_color(c: Category) -> Color32 {
    current().palette().cat[c.index()]
}

/// Black or white, whichever reads better on `bg`.
pub fn text_on(bg: Color32) -> Color32 {
    let l = 0.299 * bg.r() as f32 + 0.587 * bg.g() as f32 + 0.114 * bg.b() as f32;
    if l > 160.0 { rgb(0x1d, 0x1f, 0x23) } else { Color32::WHITE }
}

fn config_file() -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    let base = std::env::var_os("APPDATA").map(std::path::PathBuf::from);
    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config")));
    base.map(|b| b.join("diskscope").join("theme"))
}

/// Theme saved by an earlier run.
pub fn saved() -> Option<ThemeName> {
    ThemeName::parse(&std::fs::read_to_string(config_file()?).ok()?)
}

fn save(name: ThemeName) {
    if let Some(f) = config_file() {
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        let _ = std::fs::write(f, name.label());
    }
}

/// The OS UI font, if one can be found: Segoe UI on Windows; Inter,
/// Noto Sans or Cantarell on Linux. Falls back to egui's built-in font.
fn system_font() -> Option<Vec<u8>> {
    let candidates: &[&str] = if cfg!(windows) {
        &[r"C:\Windows\Fonts\segoeui.ttf", r"C:\Windows\Fonts\SegoeUIVF.ttf"]
    } else {
        &[
            "/usr/share/fonts/inter/InterVariable.ttf",
            "/usr/share/fonts/inter/Inter-Regular.ttf",
            "/usr/share/fonts/TTF/Inter-Regular.ttf",
            "/usr/share/fonts/noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/google-noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/cantarell/Cantarell-VF.otf",
        ]
    };
    candidates.iter().find_map(|p| std::fs::read(p).ok())
}

pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "phosphor".into(),
        Arc::new(FontData::from_static(include_bytes!("../assets/Phosphor.ttf"))),
    );
    let prop = fonts.families.entry(FontFamily::Proportional).or_default();
    if let Some(bytes) = system_font() {
        fonts.font_data.insert("system".into(), Arc::new(FontData::from_owned(bytes)));
        prop.insert(0, "system".into());
    }
    prop.push("phosphor".into());
    fonts.families.entry(FontFamily::Monospace).or_default().push("phosphor".into());
    ctx.set_fonts(fonts);

    for theme in [Theme::Dark, Theme::Light] {
        ctx.style_mut_of(theme, |s| {
            s.text_styles = [
                (TextStyle::Heading, FontId::proportional(22.0)),
                (TextStyle::Body, FontId::proportional(14.5)),
                (TextStyle::Button, FontId::proportional(14.0)),
                (TextStyle::Small, FontId::proportional(12.0)),
                (TextStyle::Monospace, FontId::monospace(13.0)),
            ]
            .into();
            s.spacing.item_spacing = vec2(8.0, 7.0);
            s.spacing.button_padding = vec2(12.0, 6.0);
            s.spacing.interact_size.y = 30.0;
            s.spacing.menu_margin = Margin::same(8);
        });
    }
}

/// Switches to `name`, restyles egui and remembers the choice.
pub fn apply(ctx: &egui::Context, name: ThemeName, remember: bool) {
    *CURRENT.write().unwrap() = name;
    if remember {
        save(name);
    }
    let p = name.palette();
    let theme = if p.dark { Theme::Dark } else { Theme::Light };
    ctx.style_mut_of(theme, |s| {
        let v = &mut s.visuals;
        v.panel_fill = p.bg;
        v.window_fill = p.card;
        v.window_stroke = Stroke::new(1.0, p.border);
        v.window_corner_radius = CornerRadius::same(14);
        v.menu_corner_radius = CornerRadius::same(10);
        v.extreme_bg_color = p.track;
        v.faint_bg_color = p.bg;
        v.hyperlink_color = p.accent;
        v.selection.bg_fill = p.accent_soft;
        v.selection.stroke = Stroke::new(1.5, p.accent);
        v.override_text_color = None;
        v.warn_fg_color = YELLOW;
        v.error_fg_color = RED;
        let r = CornerRadius::same(8);
        for (w, fill) in [
            (&mut v.widgets.noninteractive, p.card),
            (&mut v.widgets.inactive, p.track),
            (&mut v.widgets.hovered, p.border),
            (&mut v.widgets.active, p.accent_soft),
            (&mut v.widgets.open, p.accent_soft),
        ] {
            w.corner_radius = r;
            w.weak_bg_fill = fill;
            w.bg_fill = fill;
        }
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
        v.widgets.inactive.bg_stroke = Stroke::NONE;
        v.widgets.inactive.fg_stroke = Stroke::new(1.0, p.text);
        v.widgets.hovered.bg_stroke = Stroke::NONE;
        v.widgets.hovered.fg_stroke = Stroke::new(1.5, p.text);
        v.widgets.active.fg_stroke = Stroke::new(1.5, p.text);
        v.widgets.active.bg_stroke = Stroke::new(1.0, p.accent);
    });
    ctx.set_theme(theme);
}

/// A rounded content card.
pub fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let p = pal(ui);
    egui::Frame::new()
        .fill(p.card)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(14)
        .inner_margin(18)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// Page title with an icon and an optional subtitle.
pub fn page_title(ui: &mut egui::Ui, icon: &str, title: &str, subtitle: &str) {
    let p = pal(ui);
    ui.horizontal(|ui| {
        ui.label(RichText::new(icon).size(24.0).color(p.accent));
        ui.heading(RichText::new(title).strong());
    });
    if !subtitle.is_empty() {
        ui.label(RichText::new(subtitle).color(p.weak));
    }
    ui.add_space(10.0);
}

/// A small coloured label with a tinted background.
pub fn pill(ui: &mut egui::Ui, text: &str, color: Color32) {
    egui::Frame::new()
        .fill(color.gamma_multiply(0.16))
        .corner_radius(10)
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(12.0).color(color));
        });
}

/// Button with a leading icon.
pub fn icon_button(icon: &str, text: &str) -> egui::Button<'static> {
    egui::Button::new(format!("{icon}  {text}"))
}

/// Colour for a partition, from its type label or filesystem name.
pub fn part_color(label: &str) -> Color32 {
    let l = label.to_ascii_lowercase();
    let rgb = |r, g, b| Color32::from_rgb(r, g, b);
    if l.contains("efi") || l.contains("vfat") || l == "fat32" || l.contains("fat") {
        rgb(0xf5, 0x9e, 0x0b)
    } else if l.contains("microsoft basic") || l.contains("ntfs") || l.contains("exfat") {
        rgb(0x3b, 0x82, 0xf6)
    } else if l.contains("swap") {
        rgb(0xa8, 0x55, 0xf7)
    } else if l.contains("lvm") || l.contains("crypt") || l.contains("luks") {
        rgb(0x14, 0xb8, 0xa6)
    } else if l.contains("raid") {
        rgb(0xec, 0x48, 0x99)
    } else if l.contains("reserved") || l.contains("recovery") || l.contains("bios boot") {
        rgb(0x64, 0x74, 0x8b)
    } else if l.contains("linux") || l.contains("ext") || l.contains("btrfs") || l.contains("xfs") || l.contains("f2fs") {
        rgb(0x22, 0xc5, 0x5e)
    } else {
        rgb(0xf9, 0x73, 0x16)
    }
}
