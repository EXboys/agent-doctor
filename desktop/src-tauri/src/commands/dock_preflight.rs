use agent_doctor_core::dock_preflight::{run_dock_preflight, DockPreflightReport};
use tauri::AppHandle;

#[tauri::command]
pub async fn dock_preflight_command(force: bool) -> Result<DockPreflightReport, String> {
    tauri::async_runtime::spawn_blocking(move || {
        run_dock_preflight(force).map_err(|e| format!("{e:#}"))
    })
    .await
    .map_err(|e| format!("preflight join: {e}"))?
}

/// Open/focus the diagnose (repair preview) window for a runtime.
#[tauri::command]
pub async fn dock_open_repair_preview_command(
    app: AppHandle,
    runtime: String,
) -> Result<(), String> {
    let runtime = runtime.trim().to_string();
    if runtime.is_empty() {
        return Err("runtime required".into());
    }
    crate::windows::open_diagnose_window_command(app, Some(runtime)).await
}
