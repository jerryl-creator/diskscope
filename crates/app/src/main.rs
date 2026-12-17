//! DiskSight with a web interface (Tauri + Svelte).
//!
//! The Rust side only hands data from `disksight-core` to the interface
//! (`ui/`) and runs the slow work on background threads; every page and
//! every look lives in the interface.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod dto;
mod jobs;
mod settings;

use disksight_core::{drives, history, i18n};
use dto::{Drive, Health};
use jobs::Jobs;
use std::collections::HashMap;
use std::sync::Mutex;
use tauri::State;

#[derive(Default)]
struct App {
    jobs: Jobs,
    /// Health per drive name, read once unless asked again.
    health: Mutex<HashMap<String, Result<Health, String>>>,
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
}

#[tauri::command]
fn info() -> Info {
    let settings = settings::load();
    let lang = settings
        .get("language")
        .and_then(|l| i18n::Lang::parse(l))
        .unwrap_or_else(i18n::Lang::system);
    i18n::set(lang);
    Info {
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

fn main() {
    disksight_core::userdirs::migrate_old_name();
    tauri::Builder::default()
        .manage(App::default())
        .invoke_handler(tauri::generate_handler![info, translations, set_setting, drives, health, jobs])
        .run(tauri::generate_context!())
        .expect("error while running DiskSight");
}
