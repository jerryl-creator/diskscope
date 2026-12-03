//! Colour themes for the terminal UI.
//!
//! The views draw with a few named colours that carry meaning (cyan accent,
//! dark-grey hints, green/yellow/red for good/warning/bad). A theme recolours
//! the finished frame cell by cell, so the drawing code stays theme-free.
//! "Terminal" keeps the terminal's own palette; "No colour" keeps only bold,
//! underline and reverse (also chosen when `NO_COLOR` is set).

use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier};
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Look {
    Terminal,
    Dark,
    Light,
    HighContrast,
    NoColor,
}

/// Explicit colours of a full theme.
struct Colors {
    text: Color,
    bg: Color,
    accent: Color,
    dim: Color,
    good: Color,
    warn: Color,
    bad: Color,
    bad_soft: Color,
    good_soft: Color,
    blue: Color,
    track: Color,
}

const fn rgb(v: u32) -> Color {
    Color::Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

impl Look {
    pub const ALL: [Look; 5] = [Look::Terminal, Look::Dark, Look::Light, Look::HighContrast, Look::NoColor];

    pub fn label(self) -> &'static str {
        match self {
            Look::Terminal => "Terminal",
            Look::Dark => "Dark",
            Look::Light => "Light",
            Look::HighContrast => "High contrast",
            Look::NoColor => "No colour",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Look::Terminal => "terminal",
            Look::Dark => "dark",
            Look::Light => "light",
            Look::HighContrast => "high-contrast",
            Look::NoColor => "no-color",
        }
    }

    pub fn parse(s: &str) -> Option<Look> {
        match s.trim().to_ascii_lowercase().as_str() {
            "terminal" | "default" => Some(Look::Terminal),
            "dark" => Some(Look::Dark),
            "light" => Some(Look::Light),
            "high-contrast" | "contrast" | "high contrast" => Some(Look::HighContrast),
            "no-color" | "no-colour" | "nocolor" | "mono" | "none" => Some(Look::NoColor),
            _ => None,
        }
    }

    pub fn next(self) -> Look {
        let i = Look::ALL.iter().position(|l| *l == self).unwrap_or(0);
        Look::ALL[(i + 1) % Look::ALL.len()]
    }

    fn colors(self) -> Option<Colors> {
        Some(match self {
            Look::Dark => Colors {
                text: rgb(0xe6e8ee),
                bg: rgb(0x14161b),
                accent: rgb(0x7aa2ff),
                dim: rgb(0x7d8494),
                good: rgb(0x4fd18b),
                warn: rgb(0xe8b339),
                bad: rgb(0xf06a6a),
                bad_soft: rgb(0xff8a8a),
                good_soft: rgb(0x7ee2a8),
                blue: rgb(0x6e8eff),
                track: rgb(0x2a2e38),
            },
            Look::Light => Colors {
                text: rgb(0x1d1f23),
                bg: rgb(0xf6f5f1),
                accent: rgb(0x2f6fde),
                dim: rgb(0x80838a),
                good: rgb(0x1e8e4e),
                warn: rgb(0xa86a00),
                bad: rgb(0xc62828),
                bad_soft: rgb(0xd84343),
                good_soft: rgb(0x2e9e5e),
                blue: rgb(0x2f6fde),
                track: rgb(0xe2e0d9),
            },
            Look::HighContrast => Colors {
                text: rgb(0xffffff),
                bg: rgb(0x000000),
                accent: rgb(0x00e5ff),
                dim: rgb(0xc8c8c8),
                good: rgb(0x55ff55),
                warn: rgb(0xffd400),
                bad: rgb(0xff5555),
                bad_soft: rgb(0xff8080),
                good_soft: rgb(0x99ff99),
                blue: rgb(0x6fa8ff),
                track: rgb(0x333333),
            },
            Look::Terminal | Look::NoColor => return None,
        })
    }

    /// Recolours a finished frame.
    pub fn paint(self, buf: &mut Buffer) {
        match self {
            Look::Terminal => {}
            Look::NoColor => {
                for cell in buf.content.iter_mut() {
                    // A coloured background marked something (a bar, a
                    // highlight): keep it visible as reverse video.
                    if !matches!(cell.bg, Color::Reset) {
                        cell.modifier.insert(Modifier::REVERSED);
                    }
                    cell.fg = Color::Reset;
                    cell.bg = Color::Reset;
                }
            }
            _ => {
                let c = self.colors().expect("full theme");
                let map = |col: Color, default: Color| match col {
                    Color::Reset => default,
                    Color::Cyan | Color::LightCyan | Color::Magenta | Color::LightMagenta => c.accent,
                    Color::DarkGray => c.dim,
                    Color::Green => c.good,
                    Color::LightGreen => c.good_soft,
                    Color::Yellow | Color::LightYellow => c.warn,
                    Color::Red => c.bad,
                    Color::LightRed => c.bad_soft,
                    Color::Blue | Color::LightBlue => c.blue,
                    Color::Black => c.track,
                    Color::White | Color::Gray => c.text,
                    other => other,
                };
                for cell in buf.content.iter_mut() {
                    cell.fg = map(cell.fg, c.text);
                    cell.bg = map(cell.bg, c.bg);
                }
            }
        }
    }
}

/// `~/.config/diskscope/tui` (or `%APPDATA%\diskscope\tui`), one key=value per line.
fn file() -> Option<PathBuf> {
    #[cfg(windows)]
    let base = std::env::var_os("APPDATA").map(PathBuf::from);
    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
    base.map(|b| b.join("diskscope").join("tui"))
}

/// The saved theme; with none saved, "No colour" when `NO_COLOR` is set.
pub fn load() -> Look {
    let saved = file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .and_then(|t| t.lines().find_map(|l| l.strip_prefix("theme=").and_then(Look::parse)));
    saved.unwrap_or(if std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()) {
        Look::NoColor
    } else {
        Look::Terminal
    })
}

pub fn save(look: Look) {
    let Some(f) = file() else { return };
    if let Some(dir) = f.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = f.with_extension("tmp");
    if std::fs::write(&tmp, format!("theme={}\n", look.key())).is_ok() {
        let _ = std::fs::rename(tmp, f);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::layout::Rect;
    use ratatui::style::Style;

    #[test]
    fn themes_recolour_and_no_colour_keeps_highlights() {
        let mut b = Buffer::empty(Rect::new(0, 0, 3, 1));
        b[(0, 0)].set_style(Style::new().fg(Color::Cyan));
        b[(1, 0)].set_style(Style::new().fg(Color::Black).bg(Color::Cyan));
        let mut dark = b.clone();
        Look::Dark.paint(&mut dark);
        assert_eq!(dark[(0, 0)].fg, rgb(0x7aa2ff));
        assert_eq!(dark[(2, 0)].bg, rgb(0x14161b), "default background is set");
        let mut mono = b.clone();
        Look::NoColor.paint(&mut mono);
        assert!(mono.content.iter().all(|c| c.fg == Color::Reset && c.bg == Color::Reset));
        assert!(mono[(1, 0)].modifier.contains(Modifier::REVERSED));
        let mut term = b.clone();
        Look::Terminal.paint(&mut term);
        assert_eq!(term, b);
        for l in Look::ALL {
            assert_eq!(Look::parse(l.key()), Some(l));
        }
    }
}
