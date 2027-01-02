//! L1 hot reload and L2 staged frontend commands.

use agent_doctor_core::frontend_release::{
    effective_agent_doctor_home, publish_frontend_dist, read_frontend_current,
};
use std::path::PathBuf;
use tauri::AppHandle;

use crate::frontend_load::{
    clear_staged_and_reload, navigate_open_windows_to_staged_bundle, rollback_lkg_and_reload,
    staged_dist_root,
};
use crate::l1_watcher::reload_l1_paths_now;

#[derive(serde::Serialize)]
pub struct FrontendReleaseStatus {
    pub active: Option<String>,
    pub lkg: Option<String>,
    pub staged_dist: Option<String>,
    pub bundled_fallback: bool,
}

#[tauri::command]
pub async fn frontend_release_status_command() -> Result<FrontendReleaseStatus, String> {
    let home = effective_agent_doctor_home();
    let state = read_frontend_current(&home).map_err(|e| e.to_string())?;
    let staged = staged_dist_root().map(|p| p.to_string_lossy().into_owned());
    let bundled_fallback = staged.is_none();
    Ok(FrontendReleaseStatus {
        active: state.active,
        lkg: state.lkg,
        staged_dist: staged,
        bundled_fallback,
    })
}

#[tauri::command]
pub async fn frontend_release_rollback_lkg_command(app: AppHandle) -> Result<(), String> {
    let app_for_ui = app.clone();
    crate::windows::run_on_main_thread(&app, move || rollback_lkg_and_reload(&app_for_ui)).await
}

#[tauri::command]
pub async fn frontend_release_use_bundled_command(app: AppHandle) -> Result<(), String> {
    let app_for_ui = app.clone();
    crate::windows::run_on_main_thread(&app, move || clear_staged_and_reload(&app_for_ui)).await
}

/// Publish a built `desktop/dist` tree (path optional — defaults to repo layout).
#[tauri::command]
pub async fn frontend_release_publish_command(
    app: AppHandle,
    dist_path: Option<String>,
) -> Result<String, String> {
    let dist = resolve_dist_path(dist_path)?;
    let home = effective_agent_doctor_home();
    let result = tauri::async_runtime::spawn_blocking(move || publish_frontend_dist(&home, &dist))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    crate::windows::run_on_main_thread(&app, {
        let app = app.clone();
        move || navigate_open_windows_to_staged_bundle(&app)
    })
    .await?;
    Ok(result.generation_id)
}

#[tauri::command]
pub async fn l1_reload_now_command(app: AppHandle) -> Result<(), String> {
    let paths = collect_l1_snapshot_paths();
    tauri::async_runtime::spawn_blocking(move || {
        reload_l1_paths_now(&app, &paths);
        Ok::<(), String>(())
    })
    .await
    .map_err(|e| e.to_string())?
}

fn resolve_dist_path(dist_path: Option<String>) -> Result<PathBuf, String> {
    if let Some(raw) = dist_path {
        return Ok(PathBuf::from(raw));
    }
    std::env::current_dir()
        .map(|cwd| cwd.join("desktop").join("dist"))
        .map_err(|e| e.to_string())
}

fn collect_l1_snapshot_paths() -> Vec<PathBuf> {
    use agent_doctor_core::l1_reload::l1_watch_roots;
    l1_watch_roots().into_iter().map(|r| r.path).collect()
}
