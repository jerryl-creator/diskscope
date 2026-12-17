//! Visual identity: one accent colour, quiet surfaces, rounded cards,
//! the system UI font and Phosphor icons. Dark and light palettes.

use disksight_core::t;
use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, RichText,
    Stroke, TextStyle, Theme, vec2,
};
use disksight_core::category::Category;
use std::sync::{Arc, RwLock};
use egui::Sense;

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
    Aurora,
    Midnight,
    Graphite,
    Frost,
    Ocean,
    Forest,
    Ember,
    Paper,
    Sand,
    Mint,
    HighContrast,
}

impl ThemeName {
    pub const ALL: [ThemeName; 11] = [
        ThemeName::Aurora,
        ThemeName::Midnight,
        ThemeName::Graphite,
        ThemeName::Frost,
        ThemeName::Ocean,
        ThemeName::Forest,
        ThemeName::Ember,
        ThemeName::Paper,
        ThemeName::Sand,
        ThemeName::Mint,
        ThemeName::HighContrast,
    ];

    /// English name, as saved in settings.
    pub fn name(self) -> &'static str {
        match self {
            ThemeName::Midnight => t!("Midnight"),
            ThemeName::Graphite => t!("Graphite"),
            ThemeName::Frost => t!("Frost"),
            ThemeName::Paper => t!("Paper"),
            ThemeName::Aurora => t!("Aurora"),
            ThemeName::Ocean => t!("Ocean"),
            ThemeName::Forest => t!("Forest"),
            ThemeName::Ember => t!("Ember"),
            ThemeName::Sand => t!("Sand"),
            ThemeName::Mint => t!("Mint"),
            ThemeName::HighContrast => t!("High contrast"),
        }
    }

    pub fn label(self) -> &'static str {
        disksight_core::i18n::tr(self.name())
    }

    pub fn parse(s: &str) -> Option<ThemeName> {
        match s.trim().to_ascii_lowercase().as_str() {
            "midnight" | "dark" => Some(ThemeName::Midnight),
            "graphite" | "mono" => Some(ThemeName::Graphite),
            "frost" => Some(ThemeName::Frost),
            "paper" | "light" => Some(ThemeName::Paper),
            "aurora" => Some(ThemeName::Aurora),
            "ocean" => Some(ThemeName::Ocean),
            "forest" => Some(ThemeName::Forest),
            "ember" => Some(ThemeName::Ember),
            "sand" => Some(ThemeName::Sand),
            "mint" => Some(ThemeName::Mint),
            "high contrast" | "high-contrast" | "contrast" => Some(ThemeName::HighContrast),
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
            ThemeName::Aurora => Palette {
                dark: true,
                accent: rgb(0xb1, 0x8c, 0xff),
                accent_soft: rgb(0x3a, 0x2d, 0x6b),
                bg: rgb(0x16, 0x13, 0x2a),
                sidebar: rgb(0x11, 0x0f, 0x21),
                card: rgb(0x20, 0x1c, 0x3a),
                border: rgb(0x30, 0x2a, 0x52),
                track: rgb(0x2d, 0x28, 0x4d),
                text: rgb(0xec, 0xe8, 0xff),
                weak: rgb(0x9a, 0x93, 0xc0),
                cat: [
                    rgb(0xb1, 0x8c, 0xff), rgb(0x4e, 0xe6, 0xc3), rgb(0xff, 0x7a, 0xb6), rgb(0xff, 0xd1, 0x66),
                    rgb(0x7a, 0xa2, 0xff), rgb(0xff, 0x9f, 0x6b), rgb(0x6b, 0xe0, 0xff), rgb(0x47, 0x42, 0x6a),
                ],
            },
            ThemeName::Ocean => Palette {
                dark: true,
                accent: rgb(0x4c, 0xc9, 0xf0),
                accent_soft: rgb(0x17, 0x3f, 0x5a),
                bg: rgb(0x0d, 0x1b, 0x2a),
                sidebar: rgb(0x0a, 0x16, 0x22),
                card: rgb(0x13, 0x26, 0x3a),
                border: rgb(0x1f, 0x37, 0x50),
                track: rgb(0x1c, 0x33, 0x4b),
                text: rgb(0xe3, 0xee, 0xf8),
                weak: rgb(0x8a, 0xa3, 0xbc),
                cat: [
                    rgb(0x4c, 0xc9, 0xf0), rgb(0x80, 0xed, 0x99), rgb(0xf7, 0x25, 0x85), rgb(0xff, 0xd1, 0x66),
                    rgb(0x7b, 0x8c, 0xff), rgb(0xff, 0x9e, 0x64), rgb(0x56, 0xcf, 0xe1), rgb(0x2f, 0x44, 0x59),
                ],
            },
            ThemeName::Forest => Palette {
                dark: true,
                accent: rgb(0x4f, 0xd1, 0x8b),
                accent_soft: rgb(0x1f, 0x44, 0x34),
                bg: rgb(0x11, 0x1a, 0x16),
                sidebar: rgb(0x0d, 0x15, 0x11),
                card: rgb(0x18, 0x24, 0x1e),
                border: rgb(0x25, 0x36, 0x2d),
                track: rgb(0x24, 0x33, 0x2b),
                text: rgb(0xe6, 0xf2, 0xec),
                weak: rgb(0x8f, 0xa8, 0x9b),
                cat: [
                    rgb(0x4f, 0xd1, 0x8b), rgb(0xa3, 0xe6, 0x35), rgb(0xf4, 0x72, 0xb6), rgb(0xfa, 0xcc, 0x15),
                    rgb(0x60, 0xa5, 0xfa), rgb(0xfb, 0x92, 0x3c), rgb(0x2d, 0xd4, 0xbf), rgb(0x3a, 0x4a, 0x42),
                ],
            },
            ThemeName::Ember => Palette {
                dark: true,
                accent: rgb(0xff, 0x7a, 0x45),
                accent_soft: rgb(0x4a, 0x24, 0x16),
                bg: rgb(0x1a, 0x14, 0x12),
                sidebar: rgb(0x14, 0x10, 0x0e),
                card: rgb(0x24, 0x1b, 0x18),
                border: rgb(0x38, 0x2a, 0x25),
                track: rgb(0x33, 0x27, 0x22),
                text: rgb(0xf5, 0xeb, 0xe6),
                weak: rgb(0xa8, 0x96, 0x8e),
                cat: [
                    rgb(0xff, 0x7a, 0x45), rgb(0xf2, 0xc1, 0x4e), rgb(0xe8, 0x5d, 0x75), rgb(0xd9, 0xb0, 0x8c),
                    rgb(0xc7, 0x7d, 0xff), rgb(0xff, 0xa0, 0x7a), rgb(0x8f, 0xbf, 0x9f), rgb(0x4a, 0x3d, 0x38),
                ],
            },
            ThemeName::Sand => Palette {
                dark: false,
                accent: rgb(0xc2, 0x41, 0x0c),
                accent_soft: rgb(0xf6, 0xdc, 0xc8),
                bg: rgb(0xf4, 0xef, 0xe6),
                sidebar: rgb(0xeb, 0xe4, 0xd6),
                card: rgb(0xff, 0xfa, 0xf2),
                border: rgb(0xe0, 0xd6, 0xc4),
                track: rgb(0xe8, 0xdf, 0xcf),
                text: rgb(0x2a, 0x24, 0x20),
                weak: rgb(0x7a, 0x6f, 0x63),
                cat: [
                    rgb(0xc2, 0x41, 0x0c), rgb(0x4d, 0x7c, 0x0f), rgb(0xbe, 0x18, 0x5d), rgb(0xb4, 0x53, 0x09),
                    rgb(0x6d, 0x28, 0xd9), rgb(0xea, 0x58, 0x0c), rgb(0x0e, 0x74, 0x90), rgb(0xd6, 0xcd, 0xbd),
                ],
            },
            ThemeName::Mint => Palette {
                dark: false,
                accent: rgb(0x0f, 0x9f, 0x6e),
                accent_soft: rgb(0xd3, 0xf0, 0xe3),
                bg: rgb(0xf2, 0xf8, 0xf5),
                sidebar: rgb(0xe6, 0xf1, 0xeb),
                card: rgb(0xff, 0xff, 0xff),
                border: rgb(0xd6, 0xe6, 0xdd),
                track: rgb(0xe0, 0xec, 0xe5),
                text: rgb(0x16, 0x23, 0x1d),
                weak: rgb(0x5f, 0x73, 0x69),
                cat: [
                    rgb(0x0f, 0x9f, 0x6e), rgb(0x25, 0x63, 0xeb), rgb(0xdb, 0x27, 0x77), rgb(0xd9, 0x77, 0x06),
                    rgb(0x7c, 0x3a, 0xed), rgb(0xea, 0x58, 0x0c), rgb(0x08, 0x91, 0xb2), rgb(0xc8, 0xd6, 0xcf),
                ],
            },
            ThemeName::HighContrast => Palette {
                dark: true,
                accent: rgb(0xff, 0xd4, 0x00),
                accent_soft: rgb(0x3a, 0x31, 0x00),
                bg: rgb(0x00, 0x00, 0x00),
                sidebar: rgb(0x00, 0x00, 0x00),
                card: rgb(0x0d, 0x0d, 0x0d),
                border: rgb(0x80, 0x80, 0x80),
                track: rgb(0x26, 0x26, 0x26),
                text: rgb(0xff, 0xff, 0xff),
                weak: rgb(0xd0, 0xd0, 0xd0),
                cat: [
                    rgb(0xff, 0xd4, 0x00), rgb(0x00, 0xe5, 0xff), rgb(0xff, 0x4f, 0xd8), rgb(0x7c, 0xff, 0x4f),
                    rgb(0xff, 0x8c, 0x00), rgb(0xff, 0xff, 0xff), rgb(0x4f, 0x9d, 0xff), rgb(0x66, 0x66, 0x66),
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

static CURRENT: RwLock<ThemeName> = RwLock::new(ThemeName::Aurora);
/// Custom accent colour replacing the theme's own.
static ACCENT: RwLock<Option<Color32>> = RwLock::new(None);

/// Accent presets offered in the Appearance dialog.
pub const ACCENTS: [Color32; 8] = [
    rgb(0x3b, 0x82, 0xf6), // blue
    rgb(0x8b, 0x5c, 0xf6), // violet
    rgb(0xec, 0x48, 0x99), // pink
    rgb(0xef, 0x44, 0x44), // red
    rgb(0xf9, 0x73, 0x16), // orange
    rgb(0xea, 0xb3, 0x08), // amber
    rgb(0x22, 0xc5, 0x5e), // green
    rgb(0x14, 0xb8, 0xa6), // teal
];

impl Palette {
    /// The palette with `c` as its accent; the soft accent is mixed into
    /// the background so it stays a quiet highlight in dark and light themes.
    pub fn with_accent(mut self, c: Color32) -> Palette {
        let mix = |a: u8, b: u8, t: f32| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
        let t = if self.dark { 0.30 } else { 0.20 };
        self.accent = c;
        self.accent_soft = rgb(mix(self.bg.r(), c.r(), t), mix(self.bg.g(), c.g(), t), mix(self.bg.b(), c.b(), t));
        self
    }
}

pub fn accent() -> Option<Color32> {
    *ACCENT.read().unwrap()
}

/// Sets or clears the custom accent and restyles egui.
pub fn set_accent(ctx: &egui::Context, c: Option<Color32>) {
    *ACCENT.write().unwrap() = c;
    apply(ctx, current());
}

/// "#rrggbb" for the settings file.
pub fn to_hex(c: Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())
}

pub fn from_hex(s: &str) -> Option<Color32> {
    let h = s.trim().strip_prefix('#')?;
    if h.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(h, 16).ok()?;
    Some(rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

/// Palette in use: the current theme with the custom accent, if any.
pub fn palette() -> Palette {
    let p = current().palette();
    match accent() {
        Some(c) => p.with_accent(c),
        None => p,
    }
}
static COMPACT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn compact() -> bool {
    COMPACT.load(std::sync::atomic::Ordering::Relaxed)
}

/// Comfortable or compact spacing.
pub fn set_density(ctx: &egui::Context, compact: bool) {
    COMPACT.store(compact, std::sync::atomic::Ordering::Relaxed);
    for theme in [Theme::Dark, Theme::Light] {
        ctx.style_mut_of(theme, |s| {
            s.spacing.item_spacing = if compact { vec2(6.0, 4.0) } else { vec2(8.0, 7.0) };
            s.spacing.button_padding = if compact { vec2(9.0, 3.0) } else { vec2(12.0, 6.0) };
            s.spacing.interact_size.y = if compact { 24.0 } else { 30.0 };
        });
    }
}

pub fn current() -> ThemeName {
    *CURRENT.read().unwrap()
}

/// Palette of the active theme.
pub fn pal(_ui: &egui::Ui) -> Palette {
    palette()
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

/// A Chinese font from the computer for `lang` (Simplified or
/// Traditional glyph shapes): its bytes and face index in a collection.
fn cjk_font(lang: disksight_core::i18n::Lang) -> Option<(Vec<u8>, u32)> {
    use disksight_core::i18n::Lang;
    let hant = lang == Lang::ZhHant;
    // (file, face index for Simplified, for Traditional)
    let candidates: &[(&str, u32, u32)] = if cfg!(windows) {
        if hant {
            &[(r"C:\Windows\Fonts\msjh.ttc", 0, 0), (r"C:\Windows\Fonts\mingliu.ttc", 0, 0), (r"C:\Windows\Fonts\msyh.ttc", 0, 0)]
        } else {
            &[(r"C:\Windows\Fonts\msyh.ttc", 0, 0), (r"C:\Windows\Fonts\simsun.ttc", 0, 0), (r"C:\Windows\Fonts\msjh.ttc", 0, 0)]
        }
    } else {
        // Noto Sans CJK collections: JP, KR, SC, TC, HK faces in that order.
        &[
            ("/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc", 2, 3),
            ("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc", 2, 3),
            ("/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc", 2, 3),
            ("/usr/share/fonts/noto-cjk/NotoSansCJKsc-Regular.otf", 0, 0),
            ("/usr/share/fonts/wenquanyi/wqy-microhei/wqy-microhei.ttc", 0, 0),
            ("/usr/share/fonts/truetype/wqy/wqy-microhei.ttc", 0, 0),
        ]
    };
    candidates.iter().find_map(|(p, sc, tc)| std::fs::read(p).ok().map(|b| (b, if hant { *tc } else { *sc })))
}

fn font_definitions(lang: disksight_core::i18n::Lang) -> FontDefinitions {
    use disksight_core::i18n::Lang;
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
    // Chinese: a system font after the UI font, only when it is chosen
    // (one is ~20 MB in memory).
    if matches!(lang, Lang::ZhHans | Lang::ZhHant)
        && let Some((bytes, index)) = cjk_font(lang)
    {
        let mut data = FontData::from_owned(bytes);
        data.index = index;
        fonts.font_data.insert("cjk".into(), Arc::new(data));
        for fam in [FontFamily::Proportional, FontFamily::Monospace] {
            let list = fonts.families.entry(fam).or_default();
            let at = list.iter().position(|f| f == "phosphor").unwrap_or(list.len());
            list.insert(at, "cjk".into());
        }
    }
    fonts
}

/// Sets the language and the fonts it needs.
pub fn set_language(ctx: &egui::Context, lang: disksight_core::i18n::Lang) {
    disksight_core::i18n::set(lang);
    ctx.set_fonts(font_definitions(lang));
}

pub fn install(ctx: &egui::Context) {
    ctx.set_fonts(font_definitions(disksight_core::i18n::current()));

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

/// Switches to `name` and restyles egui.
pub fn apply(ctx: &egui::Context, name: ThemeName) {
    *CURRENT.write().unwrap() = name;
    let p = palette();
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
        .stroke(Stroke::new(1.0, p.border.gamma_multiply(0.6)))
        .corner_radius(16)
        .shadow(shadow(&p))
        .inner_margin(if compact() { 12 } else { 18 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

static PLAIN_TITLES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Leave out the big icon and title of `page_title` (the page sits under
/// a header that already names it); the subtitle stays.
pub fn set_plain_titles(on: bool) {
    PLAIN_TITLES.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// The page sits under the drives layout's drive header, which already
/// names the page and picks the drive.
pub fn under_drive_tabs() -> bool {
    PLAIN_TITLES.load(std::sync::atomic::Ordering::Relaxed)
}

/// Page title with an icon and an optional subtitle.
pub fn page_title(ui: &mut egui::Ui, icon: &str, title: &str, subtitle: &str) {
    let p = pal(ui);
    if PLAIN_TITLES.load(std::sync::atomic::Ordering::Relaxed) {
        if !subtitle.is_empty() {
            ui.label(RichText::new(subtitle).color(p.weak));
            ui.add_space(8.0);
        }
        return;
    }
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

/// A big clickable choice: icon, title, one line. Returns true when picked.
pub fn choice_card(ui: &mut egui::Ui, icon: &str, title: &str, body: &str, enabled: bool, why_not: &str) -> bool {
    let p = pal(ui);
    let id = ui.scope_id().with(("choice", title));
    let hovered = enabled && ui.ctx().read_response(id).is_some_and(|r| r.hovered());
    let resp = egui::Frame::new()
        .fill(if hovered { p.accent.gamma_multiply(0.10) } else { p.card })
        .stroke(egui::Stroke::new(if hovered { 1.5 } else { 1.0 }, if hovered { p.accent } else { p.border }))
        .corner_radius(12)
        .inner_margin(egui::Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(58.0);
            // Left-aligned text: the columns' justified layout would space words out.
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                let tc = if enabled { p.text } else { p.weak };
                ui.horizontal(|ui| {
                    ui.label(RichText::new(icon).size(20.0).color(if enabled { p.accent } else { p.weak }));
                    ui.label(RichText::new(title).strong().color(tc));
                });
                ui.label(RichText::new(if enabled || why_not.is_empty() { body } else { why_not }).small().color(p.weak));
            });
        })
        .response;
    let r = ui.interact(resp.rect, id, if enabled { Sense::click() } else { Sense::hover() });
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, title));
    r.on_hover_cursor(if enabled { egui::CursorIcon::PointingHand } else { egui::CursorIcon::NotAllowed }).clicked()
}

/// A tinted note: icon, bold title, one or two lines, buttons on the right.
pub fn callout(ui: &mut egui::Ui, color: Color32, icon: &str, title: &str, body: &str, buttons: impl FnOnce(&mut egui::Ui)) {
    let p = pal(ui);
    egui::Frame::new()
        .fill(color.gamma_multiply(0.12))
        .stroke(egui::Stroke::new(1.0, color.gamma_multiply(0.35)))
        .corner_radius(12)
        .inner_margin(egui::Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            // Light themes: a darker shade, so yellow and green titles stay readable.
            let ink = if p.dark { color } else { color.lerp_to_gamma(Color32::BLACK, 0.35) };
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon).size(18.0).color(ink));
                let text_w = (ui.available_width() - 110.0).max(200.0);
                ui.vertical(|ui| {
                    ui.set_max_width(text_w);
                    ui.label(RichText::new(title).strong().color(ink));
                    ui.label(RichText::new(body).small().color(p.text));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), buttons);
            });
        });
}

/// A short note in a callout's colour, without buttons.
pub fn note(ui: &mut egui::Ui, color: Color32, icon: &str, title: &str, body: &str) {
    callout(ui, color, icon, title, body, |_| {});
}

/// A tool's explanation: the first sentence shown, the rest folded under
/// "How does this work?".
pub fn intro(ui: &mut egui::Ui, id: &str, text: &str) {
    let p = pal(ui);
    let (first, rest) = match text.find(". ") {
        Some(i) => (&text[..=i], text[i + 2..].trim()),
        None => (text, ""),
    };
    ui.label(RichText::new(first).color(p.weak));
    if !rest.is_empty() {
        egui::CollapsingHeader::new(RichText::new(t!("How does this work?")).small().color(p.weak)).id_salt(("intro", id)).show(ui, |ui| {
            ui.label(RichText::new(rest).small().color(p.weak));
        });
    }
    ui.add_space(6.0);
}

/// A dry-run plan from core (`describe()`): its plain lines in a quiet box,
/// then lines starting with ✗ (blocking) and ! (caution) as callouts.
pub fn plan(ui: &mut egui::Ui, text: &str) {
    let p = pal(ui);
    let clean = |l: &str| l.trim_start_matches(['✗', '!', ' ']).to_string();
    let bad: Vec<String> = text.lines().filter(|l| l.starts_with('✗')).map(clean).collect();
    let warn: Vec<String> = text.lines().filter(|l| l.starts_with('!')).map(clean).collect();
    egui::Frame::new().fill(p.track).corner_radius(10).inner_margin(12).show(ui, |ui| {
        ui.set_width(ui.available_width());
        for line in text.lines().filter(|l| !l.starts_with('✗') && !l.starts_with('!')) {
            ui.label(line);
        }
    });
    if !bad.is_empty() {
        ui.add_space(6.0);
        note(ui, RED, crate::icons::X_CIRCLE, t!("Can't start yet"), &bad.join("\n"));
    }
    if !warn.is_empty() {
        ui.add_space(6.0);
        note(ui, YELLOW, crate::icons::WARNING, t!("Before you start"), &warn.join("\n"));
    }
}

/// The soft drop shadow under cards and the floating sidebar.
pub fn shadow(p: &Palette) -> egui::Shadow {
    egui::Shadow { offset: [0, 4], blur: 18, spread: 0, color: Color32::from_black_alpha(if p.dark { 90 } else { 20 }) }
}

/// Text in a status colour, darkened on light themes so it stays readable.
pub fn ink(p: &Palette, color: Color32) -> Color32 {
    if p.dark { color } else { color.lerp_to_gamma(Color32::BLACK, 0.35) }
}

/// The big answer at the top of a page: a ring (`fraction` filled) or an
/// icon tile, a large title and one sentence, on a tint of `color`.
/// `compact` is a slimmer version for pages that need the height.
pub fn hero(ui: &mut egui::Ui, color: Color32, fraction: Option<f32>, icon: &str, title: &str, line: &str, compact: bool) {
    let p = pal(ui);
    let ink = ink(&p, color);
    let side = if compact { 44.0 } else { 84.0 };
    egui::Frame::new()
        .fill(p.card.lerp_to_gamma(color, if p.dark { 0.16 } else { 0.12 }))
        .stroke(Stroke::new(1.0, color.gamma_multiply(0.25)))
        .corner_radius(16)
        .shadow(shadow(&p))
        .inner_margin(if compact { Margin::symmetric(14, 10) } else { Margin::same(18) })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(side, side), Sense::hover());
                let painter = ui.painter();
                match fraction {
                    Some(f) => {
                        let w = if compact { 5.0 } else { 9.0 };
                        let rad = side / 2.0 - w / 2.0 - 1.0;
                        painter.circle_stroke(r.center(), rad, Stroke::new(w, color.gamma_multiply(0.22)));
                        let f = f.clamp(0.0, 1.0);
                        if f > 0.0 {
                            let n = (f * 90.0).ceil().max(2.0) as usize;
                            let pts: Vec<egui::Pos2> = (0..=n)
                                .map(|k| {
                                    let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * f * k as f32 / n as f32;
                                    r.center() + vec2(a.cos(), a.sin()) * rad
                                })
                                .collect();
                            painter.add(egui::Shape::line(pts, Stroke::new(w, color)));
                        }
                    }
                    None => {
                        painter.rect_filled(r, if compact { 12.0 } else { 20.0 }, color.gamma_multiply(0.2));
                    }
                }
                painter.text(r.center(), egui::Align2::CENTER_CENTER, icon, FontId::proportional(if compact { 22.0 } else { 30.0 }), ink);
                ui.add_space(if compact { 6.0 } else { 12.0 });
                ui.vertical(|ui| {
                    if !compact {
                        ui.add_space(14.0);
                    }
                    ui.label(RichText::new(title).size(if compact { 19.0 } else { 26.0 }).strong().color(ink));
                    if !line.is_empty() {
                        ui.label(RichText::new(line).color(p.text));
                    }
                });
            });
        });
}

/// A row of small cards with an icon, a label and a big value.
pub fn stat_tiles(ui: &mut egui::Ui, items: &[(&str, &str, String)]) {
    if items.is_empty() {
        return;
    }
    let p = pal(ui);
    ui.columns(items.len(), |cols| {
        for (ui, (icon, label, value)) in cols.iter_mut().zip(items) {
            egui::Frame::new()
                .fill(p.card)
                .stroke(Stroke::new(1.0, p.border.gamma_multiply(0.6)))
                .corner_radius(14)
                .shadow(shadow(&p))
                .inner_margin(Margin::symmetric(14, 12))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.label(RichText::new(format!("{icon}  {label}")).small().color(p.weak));
                        ui.label(RichText::new(value).size(20.0).strong().color(p.text));
                    });
                });
        }
    });
}
