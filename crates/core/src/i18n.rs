//! Translations: English text is the key.
//!
//! `t!("Back")` gives the text in the current language (`&'static str`);
//! `tf!("Copying {src}")` formats like `format!` and then translates. Text
//! with no translation stays English, so a missing entry is never an error.
//!
//! Each language is one file in `i18n/`, built into the program:
//!
//! ```text
//! = Everything on {model} will be replaced
//! > {model} 上的所有内容都将被替换
//! ```
//!
//! `=` is the English text exactly as in the code, `>` its translation;
//! `\n` stands for a line break. A translation may reorder and reuse the
//! English placeholders: `{model}`, `{}` (the n-th `{}` in order), or `{0}`,
//! `{1}`… by position.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Lang {
    En = 0,
    ZhHans = 1,
    ZhHant = 2,
    Ms = 3,
}

impl Lang {
    pub const ALL: [Lang; 4] = [Lang::En, Lang::ZhHans, Lang::ZhHant, Lang::Ms];

    /// Saved in settings.
    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::ZhHans => "zh-Hans",
            Lang::ZhHant => "zh-Hant",
            Lang::Ms => "ms",
        }
    }

    /// The language's own name for itself.
    pub fn name(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::ZhHans => "简体中文",
            Lang::ZhHant => "繁體中文",
            Lang::Ms => "Bahasa Melayu",
        }
    }

    pub fn parse(code: &str) -> Option<Lang> {
        Lang::ALL.into_iter().find(|l| l.code().eq_ignore_ascii_case(code))
    }

    /// From a locale such as `zh_CN.UTF-8`, `zh-TW`, `zh-Hant-HK` or
    /// `ms_MY`; English for anything else.
    pub fn from_locale(locale: &str) -> Lang {
        let l = locale.split(['.', '@']).next().unwrap_or("").replace('_', "-").to_ascii_lowercase();
        let mut parts = l.split('-');
        match parts.next() {
            Some("zh") => {
                let rest: Vec<&str> = parts.collect();
                if rest.iter().any(|p| matches!(*p, "hant" | "tw" | "hk" | "mo")) { Lang::ZhHant } else { Lang::ZhHans }
            }
            Some("ms") => Lang::Ms,
            _ => Lang::En,
        }
    }

    /// The computer's display language.
    pub fn system() -> Lang {
        #[cfg(windows)]
        {
            use windows_sys::Win32::Globalization::GetUserDefaultLocaleName;
            let mut buf = [0u16; 85];
            // SAFETY: the buffer is LOCALE_NAME_MAX_LENGTH (85) wide chars.
            let n = unsafe { GetUserDefaultLocaleName(buf.as_mut_ptr(), buf.len() as i32) };
            if n > 1 {
                return Lang::from_locale(&String::from_utf16_lossy(&buf[..n as usize - 1]));
            }
            Lang::En
        }
        #[cfg(not(windows))]
        {
            // LANGUAGE is a priority list ("zh_TW:en"); the others one locale.
            for var in ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"] {
                if let Ok(v) = std::env::var(var)
                    && let Some(first) = v.split(':').find(|s| !s.is_empty())
                    && first != "C"
                    && first != "POSIX"
                {
                    return Lang::from_locale(first);
                }
            }
            Lang::En
        }
    }

    fn file(self) -> &'static str {
        match self {
            Lang::En => "",
            Lang::ZhHans => include_str!("i18n/zh-Hans.txt"),
            Lang::ZhHant => include_str!("i18n/zh-Hant.txt"),
            Lang::Ms => include_str!("i18n/ms.txt"),
        }
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

pub fn set(lang: Lang) {
    CURRENT.store(lang as u8, Relaxed);
}

pub fn current() -> Lang {
    Lang::ALL[CURRENT.load(Relaxed) as usize]
}

type Table = HashMap<&'static str, &'static str>;

fn unescape(s: &'static str) -> &'static str {
    if s.contains("\\n") { Box::leak(s.replace("\\n", "\n").into_boxed_str()) } else { s }
}

/// Every `(English, translation)` pair of a language (none for English).
pub fn pairs(lang: Lang) -> Vec<(&'static str, &'static str)> {
    entries(lang.file())
}

/// `(English, translation)` pairs of a translation file, in order.
pub fn entries(file: &'static str) -> Vec<(&'static str, &'static str)> {
    let mut out = Vec::new();
    let mut key: Option<&'static str> = None;
    for line in file.lines() {
        if let Some(k) = line.strip_prefix("= ") {
            key = Some(unescape(k));
        } else if let Some(v) = line.strip_prefix("> ")
            && let Some(k) = key.take()
            && !v.trim().is_empty()
        {
            out.push((k, unescape(v)));
        }
    }
    out
}

fn table(lang: Lang) -> &'static Table {
    static TABLES: [OnceLock<Table>; 4] = [OnceLock::new(), OnceLock::new(), OnceLock::new(), OnceLock::new()];
    TABLES[lang as usize].get_or_init(|| entries(lang.file()).into_iter().collect())
}

/// `english` in the current language.
pub fn tr(english: &'static str) -> &'static str {
    tr_in(current(), english)
}

/// Like [`tr`] for text that isn't `'static` (a name kept in English in
/// saved data, say).
pub fn tr_any(english: &str) -> &str {
    let lang = current();
    if lang == Lang::En {
        return english;
    }
    table(lang).get(english).copied().unwrap_or(english)
}

pub fn tr_in(lang: Lang, english: &'static str) -> &'static str {
    if lang == Lang::En {
        return english;
    }
    table(lang).get(english).copied().unwrap_or(english)
}

/// `formatted` (made from the `format!` string `template`) in the current
/// language: the values are taken back out of `formatted` and put into the
/// translated template. Stays English when they can't be told apart.
pub fn tr_fmt(template: &'static str, formatted: String) -> String {
    tr_fmt_in(current(), template, formatted)
}

pub fn tr_fmt_in(lang: Lang, template: &'static str, formatted: String) -> String {
    if lang == Lang::En {
        return formatted;
    }
    let Some(tl) = table(lang).get(template) else { return formatted };
    match fill(template, &formatted, tl) {
        Some(s) => s,
        None => formatted,
    }
}

enum Piece<'a> {
    Text(String),
    Hole(&'a str),
}

/// Splits a format string into text and `{…}` holes (`{{`/`}}` are text).
fn pieces(t: &str) -> Vec<Piece<'_>> {
    let mut out = Vec::new();
    let mut text = String::new();
    let b = t.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'{' if b.get(i + 1) == Some(&b'{') => {
                text.push('{');
                i += 2;
            }
            b'}' if b.get(i + 1) == Some(&b'}') => {
                text.push('}');
                i += 2;
            }
            b'{' => {
                let end = t[i..].find('}').map(|e| i + e + 1).unwrap_or(b.len());
                out.push(Piece::Text(std::mem::take(&mut text)));
                out.push(Piece::Hole(&t[i..end]));
                i = end;
            }
            _ => {
                let ch = t[i..].chars().next().unwrap();
                text.push(ch);
                i += ch.len_utf8();
            }
        }
    }
    out.push(Piece::Text(text));
    out
}

fn fill(template: &str, formatted: &str, translated: &str) -> Option<String> {
    // Take the values back out of the English text.
    let ps = pieces(template);
    let mut holes: Vec<&str> = Vec::new();
    let mut values: Vec<&str> = Vec::new();
    let mut rest = formatted;
    let mut iter = ps.iter().peekable();
    while let Some(p) = iter.next() {
        match p {
            Piece::Text(t) => rest = rest.strip_prefix(t.as_str())?,
            Piece::Hole(h) => {
                let next = match iter.peek() {
                    Some(Piece::Text(t)) => t.as_str(),
                    _ => "",
                };
                let is_last = iter.clone().nth(1).is_none();
                let end = if next.is_empty() {
                    if !is_last {
                        return None; // two holes in a row: can't split them
                    }
                    rest.len()
                } else if is_last {
                    rest.strip_suffix(next).map(|r| r.len())?
                } else {
                    rest.find(next)?
                };
                holes.push(h);
                values.push(&rest[..end]);
                rest = &rest[end..];
            }
        }
    }
    // Put them into the translation.
    let mut out = String::new();
    let mut used: HashMap<&str, usize> = HashMap::new();
    for p in pieces(translated) {
        match p {
            Piece::Text(t) => out.push_str(&t),
            Piece::Hole(h) => {
                let k = used.entry(h).or_insert(0);
                let by_name = holes.iter().enumerate().filter(|(_, x)| **x == h).map(|(i, _)| i).nth(*k).or_else(|| {
                    // Reused more often than in English: the last one.
                    holes.iter().rposition(|x| *x == h)
                });
                *k += 1;
                let idx = by_name.or_else(|| h.trim_matches(['{', '}']).parse::<usize>().ok())?;
                out.push_str(values.get(idx)?);
            }
        }
    }
    Some(out)
}

/// Text in the current language: `t!("Back")`.
#[macro_export]
macro_rules! t {
    ($s:literal) => {
        $crate::i18n::tr($s)
    };
}

/// `format!` in the current language: `tf!("Copying {src}")`.
#[macro_export]
macro_rules! tf {
    ($s:literal $(, $($a:tt)*)?) => {
        $crate::i18n::tr_fmt($s, format!($s $(, $($a)*)?))
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locales() {
        assert_eq!(Lang::from_locale("zh_CN.UTF-8"), Lang::ZhHans);
        assert_eq!(Lang::from_locale("zh-SG"), Lang::ZhHans);
        assert_eq!(Lang::from_locale("zh_TW.UTF-8"), Lang::ZhHant);
        assert_eq!(Lang::from_locale("zh-Hant-HK"), Lang::ZhHant);
        assert_eq!(Lang::from_locale("zh_HK"), Lang::ZhHant);
        assert_eq!(Lang::from_locale("ms_MY.UTF-8"), Lang::Ms);
        assert_eq!(Lang::from_locale("en_US.UTF-8"), Lang::En);
        assert_eq!(Lang::from_locale("de_DE"), Lang::En);
        for l in Lang::ALL {
            assert_eq!(Lang::parse(l.code()), Some(l));
        }
    }

    #[test]
    fn fills_named_positional_and_reordered_values() {
        let f = |t, en: String, tl| fill(t, &en, tl);
        let model = "Samsung SSD 870";
        assert_eq!(f("Everything on {model} will be replaced", format!("Everything on {model} will be replaced"), "{model} 上的所有内容都将被替换").unwrap(), "Samsung SSD 870 上的所有内容都将被替换");
        assert_eq!(f("{} of {} copied", format!("{} of {} copied", "1 GB", "4 GB"), "已复制 {}/{}").unwrap(), "已复制 1 GB/4 GB");
        assert_eq!(f("{} of {} copied", format!("{} of {} copied", "1 GB", "4 GB"), "{1} 中的 {0}").unwrap(), "4 GB 中的 1 GB");
        assert_eq!(f("{n:.1} GB free", format!("{n:.1} GB free", n = 2.25), "剩余 {n:.1} GB").unwrap(), "剩余 2.2 GB");
        assert_eq!(f("{{literal}} {x}", format!("{{literal}} {x}", x = 5), "{x} {{literal}}").unwrap(), "5 {literal}");
        assert_eq!(f("Line one\n{x}", "Line one\nok".into(), "第一行\n{x}").unwrap(), "第一行\nok");
        // Values that end the text, or that hold the next piece of it.
        assert_eq!(f("Copying {src}", "Copying a and b".into(), "正在复制 {src}").unwrap(), "正在复制 a and b");
        assert_eq!(f("{a} and {b}", "x and y and z".into(), "{b}，{a}").unwrap(), "y and z，x");
        // Can't be split: stays English.
        assert!(f("{a}{b}", "xy".into(), "{b}{a}").is_none());
        assert!(f("Copy {a}", "Something else".into(), "复制 {a}").is_none());
    }

    #[test]
    fn every_entry_with_values_fills_in() {
        // Values put back into each translation: no entry may fall back to
        // English because its placeholders can't be matched.
        let mut bad = Vec::new();
        for lang in [Lang::ZhHans, Lang::ZhHant, Lang::Ms] {
            for (en, tl) in entries(lang.file()) {
                if !pieces(en).iter().any(|p| matches!(p, Piece::Hole(_))) {
                    continue;
                }
                let mut n = 0;
                let formatted: String = pieces(en)
                    .into_iter()
                    .map(|p| match p {
                        Piece::Text(t) => t,
                        Piece::Hole(_) => {
                            n += 1;
                            format!("<v{n}>")
                        }
                    })
                    .collect();
                match fill(en, &formatted, tl) {
                    Some(out) => assert!(!out.contains('{') || tl.contains("{{"), "{}: {out:?}", lang.code()),
                    None => bad.push(format!("{}: {en:?}", lang.code())),
                }
            }
        }
        assert!(bad.is_empty(), "can't be filled:\n{}", bad.join("\n"));
    }

    #[test]
    fn files_parse_and_keep_their_placeholders() {
        for lang in [Lang::ZhHans, Lang::ZhHant, Lang::Ms] {
            let e = entries(lang.file());
            let mut seen = std::collections::HashSet::new();
            for (en, tl) in &e {
                assert!(seen.insert(*en), "{}: {en:?} is in the file twice", lang.code());
                let holes = |s: &str| -> Vec<String> {
                    let mut v: Vec<String> = pieces(s).into_iter().filter_map(|p| if let Piece::Hole(h) = p { Some(h.to_string()) } else { None }).collect();
                    v.sort();
                    v
                };
                let (a, b) = (holes(en), holes(tl));
                // Every placeholder of the translation must be one of the
                // English ones (by name, or by position).
                for h in &b {
                    let n = h.trim_matches(['{', '}']);
                    assert!(a.contains(h) || n.parse::<usize>().is_ok_and(|i| i < a.len()), "{}: {tl:?} has {h}, not in {en:?}", lang.code());
                }
            }
        }
    }
}
