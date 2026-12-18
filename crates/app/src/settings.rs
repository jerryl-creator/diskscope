//! The settings file shared with the egui app: `key=value` lines in the
//! user's config folder. Keys this app doesn't know are kept as they are.

use std::collections::HashMap;
use std::path::PathBuf;

fn path() -> PathBuf {
    disksight_core::userdirs::config_dir().join("settings")
}

pub fn load() -> HashMap<String, String> {
    std::fs::read_to_string(path()).map(|t| parse(&t)).unwrap_or_default()
}

fn parse(text: &str) -> HashMap<String, String> {
    text.lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect()
}

/// Sets one key, keeping every other line (and its order).
fn with(text: &str, key: &str, value: &str) -> String {
    let mut out = String::new();
    let mut found = false;
    for line in text.lines() {
        if line.split_once('=').is_some_and(|(k, _)| k.trim() == key) {
            if !found {
                out.push_str(&format!("{key}={value}\n"));
                found = true;
            }
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    if !found {
        out.push_str(&format!("{key}={value}\n"));
    }
    out
}

pub fn set(key: &str, value: &str) -> std::io::Result<()> {
    if key.contains(['=', '\n']) || value.contains('\n') {
        return Err(std::io::Error::other("bad setting"));
    }
    let text = std::fs::read_to_string(path()).unwrap_or_default();
    let dir = disksight_core::userdirs::config_dir();
    disksight_core::userdirs::create_dir(&dir)?;
    disksight_core::userdirs::write(&path(), with(&text, key, value).as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setting_a_key_keeps_the_rest() {
        let t = "theme=Aurora\nsidebar = rail\nzoom=1.2\n";
        let t = with(t, "sidebar", "drives");
        assert_eq!(t, "theme=Aurora\nsidebar=drives\nzoom=1.2\n");
        let t = with(&t, "language", "ms");
        assert_eq!(parse(&t)["language"], "ms");
        assert_eq!(parse(&t)["theme"], "Aurora");
    }
}
