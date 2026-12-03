//! Human-readable sizes (binary units).

const UNITS: [&str; 7] = ["B", "K", "M", "G", "T", "P", "E"];

/// `1536` → `"1.5K"`, `0` → `"0B"`.
pub fn human(bytes: u64) -> String {
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{bytes}B")
    } else if v < 10.0 {
        format!("{v:.1}{}", UNITS[i])
    } else {
        format!("{v:.0}{}", UNITS[i])
    }
}

/// Parses `"10G"`, `"512m"`, `"1.5T"`, `"4096"`, `"2GiB"` into bytes.
pub fn parse(s: &str) -> Option<u64> {
    let s = s.trim();
    let split = s
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(s.len());
    let (num, unit) = s.split_at(split);
    let num: f64 = num.parse().ok()?;
    let unit = unit.trim().to_ascii_uppercase();
    let unit = unit.trim_end_matches("IB").trim_end_matches('B');
    let pow = match unit {
        "" => 0,
        "K" => 1,
        "M" => 2,
        "G" => 3,
        "T" => 4,
        "P" => 5,
        _ => return None,
    };
    let v = num * 1024f64.powi(pow);
    (v.is_finite() && v >= 0.0 && v < u64::MAX as f64).then_some(v as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        assert_eq!(human(0), "0B");
        assert_eq!(human(1536), "1.5K");
        assert_eq!(human(250 * 1024 * 1024 * 1024), "250G");
        assert_eq!(parse("10G"), Some(10 << 30));
        assert_eq!(parse("512 MiB"), Some(512 << 20));
        assert_eq!(parse("1.5k"), Some(1536));
        assert_eq!(parse("4096"), Some(4096));
        assert_eq!(parse("abc"), None);
        assert_eq!(parse("5X"), None);
    }
}
