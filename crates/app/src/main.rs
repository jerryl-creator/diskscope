//! DiskSight with a web interface (Tauri + Svelte).
//!
//! The Rust side only hands data from `disksight-core` to the interface
//! (`ui/`) and runs the slow work on background threads; every page and
//! every look lives in the interface.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod dto;
mod health;
mod jobs;
mod clone;
mod files;
mod parts;
mod recovery;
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
    parts: parts::Parts,
    recovery: recovery::Recovery,
    files: files::Files,
    cloner: clone::Cloner,
    /// Health as read, for the report.
    health_raw: Mutex<HashMap<String, Result<disksight_core::smart::Health, String>>>,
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
    /// Languages to choose from: (code, own name).
    langs: Vec<(&'static str, &'static str)>,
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
        langs: i18n::Lang::ALL.iter().map(|l| (l.code(), l.name())).collect(),
    }
}

/// Switches the language (Rust's own text too) and saves it.
#[tauri::command]
fn set_language(lang: String) -> Result<HashMap<&'static str, &'static str>, String> {
    let l = i18n::Lang::parse(&lang).ok_or("unknown language")?;
    i18n::set(l);
    settings::set("language", l.code()).map_err(|e| e.to_string())?;
    Ok(i18n::pairs(l).into_iter().collect())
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
    let raw = tauri::async_runtime::spawn_blocking(move || history::read_smart(&disk).map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())?;
    job.finish();
    let r = raw.as_ref().map(Health::from).map_err(Clone::clone);
    app.health_raw.lock().unwrap().insert(name.clone(), raw);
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

/// Shows a file (a saved report, an image) in the file manager.
#[tauri::command]
fn reveal_file(path: String) -> Result<(), String> {
    disksight_core::platform::reveal(std::path::Path::new(&path))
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
    let job = app.jobs.add("TREE_STRUCTURE", i18n::tr("Reading the partition table…"), "health/map", None);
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
    // A page name like "recover/clone", nothing else: it goes on the
    // elevated copy's command line.
    if tab.is_empty() || tab.len() > 40 || !tab.chars().all(|c| c.is_ascii_lowercase() || c == '/' || c == '-') {
        return Err(format!("bad page name: {tab}"));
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

/// The drive `name`, when given and still connected.
fn disk_opt(name: Option<&str>) -> Option<drives::Disk> {
    name.and_then(|n| health::disk(n).ok())
}

#[tauri::command]
fn parts_open(app: State<'_, App>, disk: Option<String>, image: Option<String>, force: bool) -> parts::View {
    app.parts.open(disk_opt(disk.as_deref()).as_ref(), image, force)
}

#[tauri::command]
fn parts_view(app: State<'_, App>) -> parts::View {
    app.parts.view()
}

#[tauri::command]
fn parts_push(app: State<'_, App>, op: parts::OpSpec) -> Result<parts::View, String> {
    app.parts.push(op)
}

#[tauri::command]
fn parts_undo(app: State<'_, App>) -> parts::View {
    app.parts.undo()
}

#[tauri::command]
fn parts_clear(app: State<'_, App>) -> parts::View {
    app.parts.clear()
}

#[tauri::command]
fn parts_write_plan(app: State<'_, App>) -> Result<parts::Plan, String> {
    app.parts.write_plan()
}

#[tauri::command]
async fn parts_write(app: State<'_, App>, disk: Option<String>, token: u64) -> Result<parts::Done, String> {
    let d = disk_opt(disk.as_deref());
    app.parts.write(&app.jobs, d.as_ref(), token)
}

#[tauri::command]
fn parts_grow_status(app: State<'_, App>, disk: Option<String>) -> Option<parts::GrowView> {
    app.parts.grow_status(disk_opt(disk.as_deref()).as_ref())
}

#[tauri::command]
fn parts_restore_plan(app: State<'_, App>, disk: Option<String>, file: String) -> Result<parts::Plan, String> {
    app.parts.restore_plan(disk_opt(disk.as_deref()).as_ref(), &file)
}

#[tauri::command]
async fn parts_restore(app: State<'_, App>, disk: Option<String>, token: u64) -> Result<parts::Done, String> {
    let d = disk_opt(disk.as_deref());
    app.parts.restore(d.as_ref(), token)
}

#[tauri::command]
fn rec_situations() -> Vec<recovery::SituationView> {
    recovery::situations()
}

#[tauri::command]
async fn rec_steps(app: State<'_, App>, id: usize, disk: Option<String>) -> Result<Vec<recovery::StepView>, String> {
    let h = health_of(&app, disk.as_deref());
    tauri::async_runtime::spawn_blocking(move || {
        let d = disk_opt(disk.as_deref());
        // TRIM changes the advice for deleted files on an SSD.
        let trim = d.as_ref().and_then(|d| disksight_core::identity::read(d, None).trim);
        recovery::steps(id, d, h, trim)
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
fn img_sources() -> Vec<recovery::ImgSource> {
    recovery::img_sources()
}

#[tauri::command]
fn img_suggest(source: String) -> Option<String> {
    recovery::img_suggest(&source)
}

#[tauri::command]
async fn img_plan(app: State<'_, App>, source: String, dest: String, retries: u8) -> Result<recovery::Plan, String> {
    app.recovery.img_plan(&source, &dest, retries)
}

#[tauri::command]
fn img_start(app: State<'_, App>, token: u64) -> Result<(), String> {
    app.recovery.img_start(&app.jobs, token)
}

#[tauri::command]
fn img_stop(app: State<'_, App>) {
    app.recovery.img_stop()
}

#[tauri::command]
fn img_status(app: State<'_, App>, squares: usize) -> Option<recovery::ImgView> {
    app.recovery.img_status(squares)
}

#[tauri::command]
fn lost_start(app: State<'_, App>, disk: Option<String>, image: Option<String>, deep: bool) -> Result<(), String> {
    let d = disk_opt(disk.as_deref());
    app.recovery.lost_start(&app.jobs, d.as_ref(), image, deep)
}

#[tauri::command]
fn lost_stop(app: State<'_, App>) {
    app.recovery.lost_stop()
}

#[tauri::command]
fn lost_status(app: State<'_, App>) -> Option<recovery::LostView> {
    app.recovery.lost_status()
}

#[tauri::command]
fn lost_style(app: State<'_, App>, chosen: Vec<usize>, gpt: Option<bool>) -> Option<recovery::StyleHint> {
    app.recovery.lost_style(&chosen, gpt)
}

#[tauri::command]
fn lost_restore(app: State<'_, App>, chosen: Vec<usize>, gpt: bool) -> Result<Option<String>, String> {
    app.recovery.lost_restore(&app.parts, &chosen, gpt)
}

/// Tests and file recovery done this session, for the report.
fn extras(app: &App) -> Vec<disksight_core::report::Extra> {
    let mut v = app.tests.extras();
    if let Some(o) = app.files.outcome() {
        v.push(disksight_core::report::Extra { title: i18n::tr("File recovery").into(), lines: vec![o.summary()] });
    }
    v
}

#[tauri::command]
fn report_info(app: State<'_, App>) -> (String, Vec<String>) {
    (recovery::default_report_path(), app.recovery.extra_titles(&extras(&app)))
}

#[tauri::command]
fn report_start(app: State<'_, App>, path: String) -> Result<(), String> {
    let health = app.health_raw.lock().unwrap().clone();
    app.recovery.report_start(&app.jobs, &path, health, extras(&app))
}

#[tauri::command]
fn report_status(app: State<'_, App>) -> Option<recovery::ReportView> {
    app.recovery.report_status()
}

#[tauri::command]
async fn files_sources(app: State<'_, App>, refresh: bool, disk: Option<String>) -> Result<(Vec<files::SrcView>, Option<usize>), String> {
    let v = app.files.sources(refresh);
    Ok((v, disk.and_then(|d| app.files.source_for(&d))))
}

#[tauri::command]
fn files_add_image(app: State<'_, App>, path: String) -> Result<usize, String> {
    app.files.add_image(&path)
}

#[tauri::command]
fn files_start(app: State<'_, App>, idx: usize, deep: bool, free_only: bool) -> Result<(), String> {
    app.files.start(&app.jobs, idx, deep, free_only)
}

#[tauri::command]
fn files_stop(app: State<'_, App>) {
    app.files.stop()
}

#[tauri::command]
fn files_status(app: State<'_, App>) -> files::Status {
    app.files.status(&app.jobs)
}

#[tauri::command]
fn files_view(app: State<'_, App>, q: files::Query) -> files::Page {
    app.files.view(&q)
}

#[tauri::command]
fn files_tick(app: State<'_, App>, i: usize, on: bool) {
    app.files.tick(i, on)
}

#[tauri::command]
fn files_select(app: State<'_, App>, q: files::Query, none: bool) {
    app.files.select(&q, none)
}

#[tauri::command]
async fn files_preview(app: State<'_, App>, i: usize) -> Result<files::Preview, String> {
    app.files.preview(i)
}

/// Picture bytes, sent as raw binary (no JSON).
#[tauri::command]
async fn files_picture(app: State<'_, App>, i: usize) -> Result<tauri::ipc::Response, String> {
    app.files.picture(i).map(tauri::ipc::Response::new)
}

#[tauri::command]
async fn files_suggest_dest(app: State<'_, App>) -> Result<Option<String>, String> {
    Ok(app.files.suggest_dest())
}

#[tauri::command]
async fn files_dest_problems(app: State<'_, App>, dest: String, only: Option<usize>) -> Result<Vec<String>, String> {
    Ok(app.files.dest_problems(&dest, only))
}

#[tauri::command]
async fn files_recover(app: State<'_, App>, dest: String, only: Option<usize>) -> Result<(), String> {
    app.files.recover(&app.jobs, &dest, only)
}

#[tauri::command]
fn files_clear_result(app: State<'_, App>) {
    app.files.clear_result()
}

/// Health status per drive as last read, for the clone checks.
fn status_of(app: &App) -> impl Fn(&str) -> Option<disksight_core::smart::Status> + '_ {
    move |name| health_of(app, Some(name))
}

#[tauri::command]
async fn clone_sources(app: State<'_, App>) -> Result<Vec<clone::DiskOption>, String> {
    Ok(clone::sources(&status_of(&app)))
}

#[tauri::command]
async fn clone_dests(app: State<'_, App>, src: clone::Src) -> Result<(String, Vec<clone::DiskOption>), String> {
    clone::dests(&src, &status_of(&app))
}

#[tauri::command]
async fn clone_plan(app: State<'_, App>, src: clone::Src, dest: String, grow: bool) -> Result<clone::PlanView, String> {
    app.cloner.plan(&src, &dest, grow, &status_of(&app))
}

#[tauri::command]
fn clone_start(app: State<'_, App>, token: u64, typed: String) -> Result<(), String> {
    app.cloner.start(&app.jobs, token, &typed)
}

#[tauri::command]
fn clone_stop(app: State<'_, App>) {
    app.cloner.stop()
}

#[tauri::command]
fn clone_reset(app: State<'_, App>) {
    app.cloner.reset()
}

#[tauri::command]
fn clone_status(app: State<'_, App>) -> Option<clone::JobView> {
    app.cloner.status()
}

#[tauri::command]
async fn remap_plan(app: State<'_, App>, disk: String, refresh_slow: bool) -> Result<tests::RemapPlanView, String> {
    let h = health_of(&app, Some(&disk));
    // The drive as it is now: it may have been unmounted since the scan.
    let d = tauri::async_runtime::spawn_blocking(move || health::disk(&disk)).await.map_err(|e| e.to_string())??;
    app.tests.remap_plan(&d, refresh_slow, h)
}

#[tauri::command]
async fn remap_start(app: State<'_, App>, disk: String, token: u64, typed: String, understood: bool) -> Result<(), String> {
    let h = health_of(&app, Some(&disk));
    let d = tauri::async_runtime::spawn_blocking(move || health::disk(&disk)).await.map_err(|e| e.to_string())??;
    app.tests.remap_start(&app.jobs, &d, token, &typed, understood, h)
}

#[tauri::command]
fn remap_stop(app: State<'_, App>) {
    app.tests.remap_stop()
}

#[tauri::command]
fn remap_close(app: State<'_, App>) {
    app.tests.remap_close()
}

#[tauri::command]
fn remap_status(app: State<'_, App>) -> Option<tests::RemapView> {
    app.tests.remap_status()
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
        .setup(|a| {
            use tauri::{Emitter, Manager};
            let handle = a.handle().clone();
            a.state::<App>().jobs.set_on_add(move || {
                let _ = handle.emit("job-added", ());
            });
            disksight_core::elevate::signal_ready();
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            info, translations, set_setting, drives, health, jobs, scan_start, scan_cancel, scan_status, folder, cleanup, find_files,
            trash_plan, trash_apply, reveal, home, history, set_auto_check, identity, storage_map, restart_as_admin, elevate_available,
            test_volumes, surface_start, surface_stop, surface_status, bench_plan, bench_start, bench_stop, bench_status,
            verify_plan, verify_start, verify_stop, verify_status,
            parts_open, parts_view, parts_push, parts_undo, parts_clear, parts_write_plan, parts_write, parts_grow_status,
            parts_restore_plan, parts_restore,
            rec_situations, rec_steps, img_sources, img_suggest, img_plan, img_start, img_stop, img_status,
            lost_start, lost_stop, lost_status, lost_style, lost_restore, report_info, report_start, report_status, reveal_file, set_language,
            files_sources, files_add_image, files_start, files_stop, files_status, files_view, files_tick, files_select,
            files_preview, files_picture, files_suggest_dest, files_dest_problems, files_recover, files_clear_result,
            clone_sources, clone_dests, clone_plan, clone_start, clone_stop, clone_reset, clone_status,
            remap_plan, remap_start, remap_stop, remap_close, remap_status
        ])
        .run(tauri::generate_context!())
        .expect("error while running DiskSight");
}
