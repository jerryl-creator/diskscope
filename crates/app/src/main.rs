//! DiskSight with a web interface (Tauri + Svelte).
//!
//! The Rust side only hands data from `disksight-core` to the interface
//! (`ui/`) and runs the slow work on background threads; every page and
//! every look lives in the interface.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod dto;
mod health;
mod jobs;
mod settings;
mod tests;
mod space;

use disksight_core::{drives, history, i18n, tf};
use dto::{Drive, Health};
use jobs::Jobs;
use std::collections::HashMap;
use std::sync::Mutex;
use tauri::State;

#[derive(Default)]
struct App {
    jobs: Jobs,
    space: space::Space,
    /// Health per drive name, read once unless asked again.
    health: Mutex<HashMap<String, Result<Health, String>>>,
    tests: tests::Tests,
}

/// Facts the interface needs once at start.
#[derive(serde::Serialize)]
struct Info {
    version: &'static str,
    /// Some(true) admin/root, Some(false) a normal user, None unknown.
    elevated: Option<bool>,
    elevate_hint: &'static str,
    lang: &'static str,
    settings: HashMap<String, String>,
    /// `--tab NAME`: the page to open on.
    start_tab: Option<String>,
    /// A folder given on the command line, to scan at start.
    start_path: Option<String>,
    /// Debug builds, for screenshots: DISKSIGHT_DEMO=list|files|cleanup|trash.
    demo: Option<String>,
}

/// `--tab NAME` and a folder path from the command line.
fn args() -> (Option<String>, Option<String>) {
    let (mut tab, mut path) = (None, None);
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        if a == "--tab" {
            tab = it.next();
        } else if !a.starts_with('-') {
            path = Some(a);
        }
    }
    (tab, path)
}

#[tauri::command]
fn info() -> Info {
    let settings = settings::load();
    let lang = settings
        .get("language")
        .and_then(|l| i18n::Lang::parse(l))
        .unwrap_or_else(i18n::Lang::system);
    i18n::set(lang);
    let (start_tab, start_path) = args();
    Info {
        start_tab,
        start_path,
        demo: if cfg!(debug_assertions) { std::env::var("DISKSIGHT_DEMO").ok() } else { None },
        version: env!("CARGO_PKG_VERSION"),
        elevated: disksight_core::is_elevated(),
        elevate_hint: disksight_core::elevate_hint(),
        lang: lang.code(),
        settings,
    }
}

/// `(English, translation)` pairs for a language code.
#[tauri::command]
fn translations(lang: String) -> HashMap<&'static str, &'static str> {
    i18n::Lang::parse(&lang).map(|l| i18n::pairs(l).into_iter().collect()).unwrap_or_default()
}

#[tauri::command]
fn set_setting(key: String, value: String) -> Result<(), String> {
    settings::set(&key, &value).map_err(|e| e.to_string())
}

#[tauri::command]
fn drives() -> Result<Vec<Drive>, String> {
    drives::list().map(|d| d.iter().map(Drive::from).collect()).map_err(|e| e.to_string())
}

/// SMART health of one drive; cached unless `force`.
#[tauri::command]
async fn health(app: State<'_, App>, name: String, force: bool) -> Result<Health, String> {
    if !force && let Some(h) = app.health.lock().unwrap().get(&name) {
        return h.clone();
    }
    let disk = drives::list()
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|d| d.name == name)
        .ok_or_else(|| i18n::tr("That drive is no longer connected.").to_string())?;
    let job = app.jobs.add("HEARTBEAT", i18n::tr("Reading drive health"), "health", None);
    let r = tauri::async_runtime::spawn_blocking(move || history::read_smart(&disk).map(|h| Health::from(&h)).map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())?;
    job.finish();
    app.health.lock().unwrap().insert(name, r.clone());
    r
}

#[tauri::command]
fn jobs(app: State<'_, App>) -> Vec<jobs::JobView> {
    app.jobs.list()
}

#[tauri::command]
fn scan_start(app: State<'_, App>, path: String) -> Result<(), String> {
    app.space.start(&app.jobs, path)
}

#[tauri::command]
fn scan_cancel(app: State<'_, App>) {
    app.space.cancel();
}

#[tauri::command]
fn scan_status(app: State<'_, App>) -> space::Status {
    app.space.status()
}

#[tauri::command]
fn folder(app: State<'_, App>, path: Vec<usize>) -> Result<space::Folder, String> {
    app.space.folder(path)
}

#[tauri::command]
fn cleanup(app: State<'_, App>) -> Vec<space::Suggestion> {
    app.space.cleanup()
}

#[tauri::command]
fn find_files(app: State<'_, App>, path: Vec<usize>, text: String, category: Option<usize>, older_days: Option<u32>) -> Result<space::Found, String> {
    app.space.find(path, text, category, older_days)
}

#[tauri::command]
fn trash_plan(app: State<'_, App>, items: Vec<Vec<usize>>) -> (u64, Vec<space::TrashPlan>) {
    app.space.trash_plan(items)
}

#[tauri::command]
fn trash_apply(app: State<'_, App>, generation: u64, items: Vec<Vec<usize>>) -> Result<Vec<String>, String> {
    app.space.trash_apply(generation, items)
}

#[tauri::command]
fn reveal(app: State<'_, App>, path: Vec<usize>) -> Result<(), String> {
    app.space.reveal(path)
}

#[tauri::command]
async fn history(name: String) -> Result<health::History, String> {
    tauri::async_runtime::spawn_blocking(move || health::history(&name)).await.map_err(|e| e.to_string())?
}

#[tauri::command]
async fn set_auto_check(on: bool) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || health::set_auto(on)).await.map_err(|e| e.to_string())?
}

#[tauri::command]
async fn identity(name: String) -> Result<health::Identity, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let d = health::disk(&name)?;
        // The identity adds SMART facts when they can be read.
        let h = disksight_core::smart::read(&d).ok();
        health::identity(&name, h.as_ref())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn storage_map(app: State<'_, App>, name: String) -> Result<health::Map, String> {
    let job = app.jobs.add("TREE_STRUCTURE", i18n::tr("Reading the partition table…"), "health", None);
    let r = tauri::async_runtime::spawn_blocking(move || health::storage_map(&name)).await.map_err(|e| e.to_string())?;
    job.finish();
    r
}

/// Starts the app again with administrator rights on page `tab`, then
/// closes this one once the new window is open. Waits for the password
/// prompt (or UAC) to be answered.
#[tauri::command]
async fn restart_as_admin(handle: tauri::AppHandle, tab: String) -> Result<(), String> {
    use disksight_core::elevate;
    if !elevate::available() {
        return Err(i18n::tr_fmt("Needs administrator rights: {}", format!("Needs administrator rights: {}", elevate::manual_command(true))));
    }
    let args = vec!["--tab".to_string(), tab];
    let r = tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
        #[cfg(unix)]
        {
            let ready = std::env::temp_dir().join(format!("disksight-ready-{}", std::process::id()));
            let mut child = elevate::spawn_gui(&args, &ready).map_err(|e| e.to_string())?;
            loop {
                if ready.exists() {
                    let _ = std::fs::remove_file(&ready);
                    return Ok(());
                }
                match child.try_wait() {
                    Ok(None) => std::thread::sleep(std::time::Duration::from_millis(200)),
                    Ok(Some(s)) if matches!(s.code(), Some(126 | 127)) => return Err(i18n::tr("Not restarted: permission was not given.").into()),
                    Ok(Some(s)) => return Err(tf!("The administrator window closed before it opened ({s}).")),
                    Err(e) => return Err(e.to_string()),
                }
            }
        }
        #[cfg(windows)]
        {
            elevate::runas(&args).map_err(|e| {
                if e.kind() == std::io::ErrorKind::PermissionDenied {
                    i18n::tr("Not restarted: the administrator prompt was declined.").to_string()
                } else {
                    tf!("Could not restart as administrator: {e}")
                }
            })
        }
    })
    .await
    .map_err(|e| e.to_string())?;
    r?;
    handle.exit(0);
    Ok(())
}

#[tauri::command]
fn elevate_available() -> bool {
    disksight_core::elevate::available()
}

fn health_of(app: &App, disk: Option<&str>) -> Option<disksight_core::smart::Status> {
    use disksight_core::smart::Status;
    let h = app.health.lock().unwrap();
    match disk.and_then(|d| h.get(d))?.as_ref().ok()?.status {
        "good" => Some(Status::Good),
        "warning" => Some(Status::Warning),
        _ => Some(Status::Failing),
    }
}

#[tauri::command]
fn test_volumes() -> Vec<tests::Vol> {
    tests::volumes(&drives::list().unwrap_or_default())
}

#[tauri::command]
fn surface_start(app: State<'_, App>, name: String) -> Result<(), String> {
    let d = health::disk(&name)?;
    app.tests.surface_start(&app.jobs, &d)
}

#[tauri::command]
fn surface_stop(app: State<'_, App>) {
    app.tests.surface_stop()
}

#[tauri::command]
fn surface_status(app: State<'_, App>, squares: usize) -> Option<tests::SurfaceView> {
    app.tests.surface_status(squares)
}

#[tauri::command]
fn bench_plan(dir: String, size: usize) -> tests::PlanView {
    tests::Tests::bench_plan(&dir, size)
}

#[tauri::command]
fn bench_start(app: State<'_, App>, dir: String, size: usize) -> Result<(), String> {
    app.tests.bench_start(&app.jobs, &dir, size)
}

#[tauri::command]
fn bench_stop(app: State<'_, App>) {
    app.tests.bench_stop()
}

#[tauri::command]
fn bench_status(app: State<'_, App>) -> Option<tests::BenchView> {
    app.tests.bench_status()
}

#[tauri::command]
async fn verify_plan(app: State<'_, App>, dir: String, amount: String, disk: Option<String>) -> Result<tests::PlanView, String> {
    let h = health_of(&app, disk.as_deref());
    tauri::async_runtime::spawn_blocking(move || tests::Tests::verify_plan(&dir, &amount, disk.as_deref(), h)).await.map_err(|e| e.to_string())
}

#[tauri::command]
fn verify_start(app: State<'_, App>, dir: String, amount: String, disk: Option<String>, keep: bool) -> Result<(), String> {
    let h = health_of(&app, disk.as_deref());
    app.tests.verify_start(&app.jobs, &dir, &amount, disk.as_deref(), h, keep)
}

#[tauri::command]
fn verify_stop(app: State<'_, App>) {
    app.tests.verify_stop()
}

#[tauri::command]
fn verify_status(app: State<'_, App>, squares: usize) -> Option<tests::VerifyView> {
    app.tests.verify_status(squares)
}

/// Home folder, for the Folders page's first scan.
#[tauri::command]
fn home() -> String {
    disksight_core::userdirs::home().display().to_string()
}

fn main() {
    disksight_core::userdirs::migrate_old_name();
    tauri::Builder::default()
        .manage(App::default())
        // An elevated copy tells the one that started it that its window is up.
        .setup(|_| {
            disksight_core::elevate::signal_ready();
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            info, translations, set_setting, drives, health, jobs, scan_start, scan_cancel, scan_status, folder, cleanup, find_files,
            trash_plan, trash_apply, reveal, home, history, set_auto_check, identity, storage_map, restart_as_admin, elevate_available,
            test_volumes, surface_start, surface_stop, surface_status, bench_plan, bench_start, bench_stop, bench_status,
            verify_plan, verify_start, verify_stop, verify_status
        ])
        .run(tauri::generate_context!())
        .expect("error while running DiskSight");
}
