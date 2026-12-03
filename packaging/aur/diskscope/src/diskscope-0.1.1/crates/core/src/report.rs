//! Diagnostics report: one self-contained HTML file with every disk's
//! identity, health, SMART attributes and storage map, plus results of
//! scans run in this session. Useful to keep a record before repairs or
//! to send to whoever helps with a recovery. No serial numbers are
//! hidden, so the report says so at the top.

use crate::drives::Disk;
use crate::identity::{self, Identity};
use crate::layout::{self, RowKind, StorageMap};
use crate::smart::{Health, Status};
use crate::units::human;
use std::collections::HashMap;
use std::fmt::Write;
use std::path::{Path, PathBuf};

/// Extra results to include (surface scans, imaging, lost partitions…).
#[derive(Debug, Clone, Default)]
pub struct Extra {
    pub title: String,
    pub lines: Vec<String>,
}

/// Everything known about one disk.
pub struct DiskInfo {
    pub disk: Disk,
    pub health: Result<Health, String>,
    pub identity: Identity,
    pub map: StorageMap,
}

/// Reads identity and storage map for every disk (slow: run it on a
/// background thread). Health already read by the UI is reused.
pub fn gather(disks: &[Disk], health: &HashMap<String, Result<Health, String>>) -> Vec<DiskInfo> {
    disks
        .iter()
        .map(|d| {
            let h = health.get(&d.name).cloned().unwrap_or_else(|| crate::smart::read(d).map_err(|e| e.to_string()));
            DiskInfo { identity: identity::read(d, h.as_ref().ok()), map: layout::read(d), health: h, disk: d.clone() }
        })
        .collect()
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Unix seconds → "YYYY-MM-DD HH:MM" (UTC).
pub fn utc(unix: u64) -> String {
    let days = (unix / 86_400) as i64;
    let rem = unix % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", rem / 3600, rem % 3600 / 60)
}

pub fn now_unix() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Default place for a new report: Documents (or home), timestamped.
pub fn default_path() -> PathBuf {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    let docs = home.join("Documents");
    let dir = if docs.is_dir() { docs } else { home };
    let stamp = utc(now_unix()).replace(' ', "-").replace(':', "");
    dir.join(format!("diskscope-report-{stamp}UTC.html"))
}

fn os_line() -> String {
    let mut s = format!("{} {}", std::env::consts::OS, std::env::consts::ARCH);
    if let Ok(r) = std::fs::read_to_string("/proc/sys/kernel/osrelease") {
        s.push_str(&format!(", kernel {}", r.trim()));
    }
    s
}

fn status_class(s: Status) -> &'static str {
    match s {
        Status::Good => "good",
        Status::Warning => "warn",
        Status::Failing => "bad",
    }
}

/// Renders the report.
pub fn html(infos: &[DiskInfo], extras: &[Extra]) -> String {
    let mut h = String::new();
    let now = now_unix();
    let _ = write!(
        h,
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>diskscope report {}</title><style>
:root{{--bg:#fff;--fg:#1b1d22;--weak:#5d6470;--line:#e3e6ea;--card:#f7f8fa;--good:#1f8a4c;--warn:#b7791f;--bad:#c0392b}}
@media (prefers-color-scheme:dark){{:root{{--bg:#16181d;--fg:#e8eaee;--weak:#9aa3b0;--line:#2b2f37;--card:#1e2128}}}}
body{{font:14px/1.5 system-ui,-apple-system,"Segoe UI",sans-serif;background:var(--bg);color:var(--fg);max-width:1040px;margin:0 auto;padding:28px}}
h1{{font-size:24px;margin:0 0 4px}}h2{{font-size:19px;margin:34px 0 8px;padding-top:12px;border-top:1px solid var(--line)}}h3{{font-size:15px;margin:18px 0 6px}}
.weak{{color:var(--weak)}}.card{{background:var(--card);border:1px solid var(--line);border-radius:10px;padding:12px 16px;margin:8px 0}}
table{{border-collapse:collapse;width:100%;font-variant-numeric:tabular-nums}}td,th{{text-align:left;padding:4px 10px 4px 0;border-bottom:1px solid var(--line);vertical-align:top}}
th{{color:var(--weak);font-weight:600}}.kv td:first-child{{color:var(--weak);width:220px}}
.good{{color:var(--good)}}.warn{{color:var(--warn)}}.bad{{color:var(--bad)}}.pill{{font-weight:700}}
ul{{margin:4px 0;padding-left:20px}}@media print{{body{{padding:0}}h2{{break-before:auto}}}}
</style></head><body>
<h1>diskscope report</h1><div class="weak">{} UTC · diskscope {} · {} · {}</div>
<p class="weak">Contains drive models and serial numbers. Read-only: creating this report changed nothing on any disk.</p>"#,
        esc(&utc(now)),
        esc(&utc(now)),
        env!("CARGO_PKG_VERSION"),
        esc(&os_line()),
        match crate::is_elevated() {
            Some(true) => "run as admin",
            Some(false) => "run as a normal user (some details need admin)",
            None => "",
        }
    );

    // Summary table.
    h.push_str("<h2>Summary</h2><table><tr><th>Disk</th><th>Model</th><th>Size</th><th>Type</th><th>Health</th><th>Table</th></tr>");
    for i in infos {
        let health = match &i.health {
            Ok(x) => format!(r#"<span class="pill {}">{}</span>"#, status_class(x.status), x.status.label()),
            Err(_) => r#"<span class="weak">not read</span>"#.into(),
        };
        let _ = write!(
            h,
            "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{health}</td><td>{}</td></tr>",
            esc(&i.disk.name),
            esc(&i.disk.model),
            human(i.disk.size),
            esc(i.disk.kind()),
            esc(&i.map.style)
        );
    }
    h.push_str("</table>");

    for i in infos {
        let d = &i.disk;
        let _ = write!(h, "<h2>{} — {}</h2>", esc(&d.name), esc(&d.model));
        if d.is_system {
            h.push_str(r#"<div class="weak">Holds the running operating system.</div>"#);
        }

        // Health.
        h.push_str("<h3>Health</h3>");
        match &i.health {
            Ok(x) => {
                let _ = write!(h, r#"<div class="card"><span class="pill {}">{}</span>"#, status_class(x.status), x.status.label());
                if !x.notes.is_empty() {
                    h.push_str("<ul>");
                    for n in &x.notes {
                        let _ = write!(h, "<li>{}</li>", esc(n));
                    }
                    h.push_str("</ul>");
                }
                h.push_str(r#"<table class="kv">"#);
                for (k, v) in &x.facts {
                    let _ = write!(h, "<tr><td>{}</td><td>{}</td></tr>", esc(k), esc(v));
                }
                h.push_str("</table></div>");
                if !x.attributes.is_empty() {
                    h.push_str("<table><tr><th>ID</th><th>Attribute</th><th>Value</th><th>Worst</th><th>Threshold</th><th>Raw</th></tr>");
                    for a in &x.attributes {
                        let cls = if a.failing {
                            "bad"
                        } else if a.watch && a.raw > 0 && a.id != 199 {
                            "warn"
                        } else {
                            ""
                        };
                        let _ = write!(
                            h,
                            r#"<tr class="{cls}"><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>"#,
                            a.id,
                            esc(a.name),
                            a.current,
                            a.worst,
                            a.threshold.map_or("-".into(), |t| t.to_string()),
                            a.raw
                        );
                    }
                    h.push_str("</table>");
                }
            }
            Err(e) => {
                let _ = write!(h, r#"<div class="card weak">SMART not read: {}</div>"#, esc(e));
            }
        }

        // Identity.
        for s in &i.identity.sections {
            let _ = write!(h, r#"<h3>{}</h3><table class="kv">"#, esc(s.title));
            for (k, v) in &s.facts {
                let _ = write!(h, "<tr><td>{}</td><td>{}</td></tr>", esc(k), esc(v));
            }
            h.push_str("</table>");
        }
        if !i.identity.notes.is_empty() {
            h.push_str(r#"<div class="card"><ul>"#);
            for n in &i.identity.notes {
                let _ = write!(h, "<li>{}</li>", esc(n));
            }
            h.push_str("</ul></div>");
        }

        // Storage map.
        let m = &i.map;
        let _ = write!(
            h,
            "<h3>Storage map</h3><div class=\"weak\">Partition table: {}{}</div>",
            esc(&m.style),
            m.disk_id.as_ref().map_or(String::new(), |id| format!(" · disk ID {}", esc(id)))
        );
        h.push_str("<table><tr><th>#</th><th>Start</th><th>Size</th><th>Type</th><th>Filesystem</th><th>Label / name</th><th>Mounted</th><th>Alignment</th></tr>");
        for r in &m.rows {
            let label = r
                .probe
                .as_ref()
                .and_then(|p| p.label.clone())
                .into_iter()
                .chain((!r.name.is_empty()).then(|| r.name.clone()))
                .collect::<Vec<_>>()
                .join(" / ");
            let cls = if r.kind == RowKind::Free { " class=\"weak\"" } else { "" };
            let _ = write!(
                h,
                "<tr{cls}><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                r.number.map_or(String::new(), |n| n.to_string()),
                human(r.start),
                human(r.size),
                esc(&r.type_label),
                esc(&r.fs_label()),
                esc(&label),
                esc(&r.mount.clone().unwrap_or_default()),
                if r.kind == RowKind::Free { "" } else { r.align.label() }
            );
            for s in &r.stack {
                let _ = write!(h, r#"<tr><td></td><td colspan="7" class="weak">↳ {}</td></tr>"#, esc(s.trim()));
            }
            for n in &r.notes {
                let _ = write!(h, r#"<tr><td></td><td colspan="7" class="warn">! {}</td></tr>"#, esc(n));
            }
        }
        h.push_str("</table>");
        for w in &m.warnings {
            let _ = write!(h, r#"<div class="warn">! {}</div>"#, esc(w));
        }
    }

    for e in extras {
        let _ = write!(h, "<h2>{}</h2><div class=\"card\"><ul>", esc(&e.title));
        for l in &e.lines {
            let _ = write!(h, "<li>{}</li>", esc(l));
        }
        h.push_str("</ul></div>");
    }
    h.push_str("</body></html>\n");
    h
}

/// Writes the report to `path` (creating it; never overwriting).
pub fn save(path: &Path, html: &str) -> std::io::Result<()> {
    use std::io::Write as _;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(path)?;
    f.write_all(html.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_and_dates() {
        assert_eq!(esc("<a & \"b\">"), "&lt;a &amp; &quot;b&quot;&gt;");
        assert_eq!(utc(0), "1970-01-01 00:00");
        assert_eq!(utc(1_700_000_000), "2023-11-14 22:13");
    }

    #[test]
    fn renders_without_disks() {
        let h = html(&[], &[Extra { title: "Imaging <test>".into(), lines: vec!["1 GiB copied".into()] }]);
        assert!(h.starts_with("<!doctype html>"));
        assert!(h.contains("Imaging &lt;test&gt;"));
        assert!(h.ends_with("</html>\n"));
    }

    /// Writes a report of this machine: `DISKSCOPE_REPORT=out.html cargo test -- --ignored real_report`.
    #[test]
    #[ignore]
    fn real_report() {
        let out = std::env::var("DISKSCOPE_REPORT").expect("set DISKSCOPE_REPORT");
        let disks = crate::drives::list().unwrap();
        let infos = gather(&disks, &HashMap::new());
        let _ = std::fs::remove_file(&out);
        save(Path::new(&out), &html(&infos, &[Extra { title: "Surface scan".into(), lines: vec!["example line".into()] }])).unwrap();
    }
}
