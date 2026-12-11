//! Settings saved the moment they change, so a crash or power loss
//! does not lose them. File: `%APPDATA%\diskscope\settings` on Windows,
//! `~/.config/diskscope/settings` elsewhere. One `key=value` per line.
//! (Window size and position are saved by eframe on a normal close.)

use crate::theme::ThemeName;
use std::path::PathBuf;

#[derive(Default, Clone, PartialEq)]
pub struct Settings {
    pub theme: Option<ThemeName>,
    /// "treemap" or "list".
    pub usage_mode: Option<String>,
    pub last_path: Option<String>,
    /// "rail", "full" or "top".
    pub sidebar: Option<String>,
    /// "comfortable" or "compact".
    pub density: Option<String>,
    /// Details panel beside the treemap: "on" / "off".
    pub details: Option<String>,
    /// Match the system light/dark mode: "on" / "off".
    pub follow_system: Option<String>,
    /// Themes used in dark and light mode while following the system.
    pub theme_dark: Option<ThemeName>,
    pub theme_light: Option<ThemeName>,
    /// Custom accent colour, "#rrggbb".
    pub accent: Option<String>,
    /// UI zoom factor, e.g. "1.25".
    pub zoom: Option<String>,
    /// Recover files: the last Save to folder.
    pub recover_dest: Option<String>,
    /// "guide": open on "What would you like to do?"; "tools": the full app.
    pub start: Option<String>,
    /// "en", "zh-Hans", "zh-Hant" or "ms"; none: the system's language.
    pub language: Option<String>,
}

/// The user's config folder, also when running as administrator.
fn dir() -> Option<PathBuf> {
    Some(diskscope_core::userdirs::config_dir())
}

impl Settings {
    pub fn load() -> Settings {
        let mut s = Settings::default();
        let Some(dir) = dir() else { return s };
        if let Ok(text) = std::fs::read_to_string(dir.join("settings")) {
            for line in text.lines() {
                let Some((k, v)) = line.split_once('=') else { continue };
                let v = v.trim().to_string();
                match k.trim() {
                    "theme" => s.theme = ThemeName::parse(&v),
                    "usage_mode" => s.usage_mode = Some(v),
                    "last_path" if !v.is_empty() => s.last_path = Some(v),
                    "sidebar" => s.sidebar = Some(v),
                    "density" => s.density = Some(v),
                    "details" => s.details = Some(v),
                    "follow_system" => s.follow_system = Some(v),
                    "theme_dark" => s.theme_dark = ThemeName::parse(&v),
                    "theme_light" => s.theme_light = ThemeName::parse(&v),
                    "accent" => s.accent = Some(v),
                    "zoom" => s.zoom = Some(v),
                    "recover_dest" if !v.is_empty() => s.recover_dest = Some(v),
                    "start" => s.start = Some(v),
                    "language" => s.language = Some(v),
                    _ => {}
                }
            }
        }
        // Older versions kept only the theme, in its own file.
        if s.theme.is_none() {
            s.theme = std::fs::read_to_string(dir.join("theme")).ok().as_deref().and_then(ThemeName::parse);
        }
        s
    }

    pub fn save(&self) {
        let Some(dir) = dir() else { return };
        let mut out = String::new();
        if let Some(t) = self.theme {
            out.push_str(&format!("theme={}\n", t.name()));
        }
        for (k, t) in [("theme_dark", self.theme_dark), ("theme_light", self.theme_light)] {
            if let Some(t) = t {
                out.push_str(&format!("{k}={}\n", t.name()));
            }
        }
        if let Some(m) = &self.usage_mode {
            out.push_str(&format!("usage_mode={m}\n"));
        }
        for (k, v) in [
            ("sidebar", &self.sidebar),
            ("density", &self.density),
            ("details", &self.details),
            ("follow_system", &self.follow_system),
            ("accent", &self.accent),
            ("zoom", &self.zoom),
            ("language", &self.language),
        ] {
            if let Some(v) = v {
                out.push_str(&format!("{k}={v}\n"));
            }
        }
        if let Some(p) = &self.last_path {
            out.push_str(&format!("last_path={}\n", p.replace('\n', "")));
        }
        if let Some(p) = &self.recover_dest {
            out.push_str(&format!("recover_dest={}\n", p.replace('\n', "")));
        }
        if let Some(v) = &self.start {
            out.push_str(&format!("start={v}\n"));
        }
        // Written as the user even when running as administrator.
        let _ = diskscope_core::userdirs::write(&dir.join("settings"), out.as_bytes());
    }
}
