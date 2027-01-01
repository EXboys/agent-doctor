//! Tauri commands for lightweight desktop context memory ("记住最近看过的内容").
//!
//! Text-only memory is enabled by default; visual access remains opt-in.
//! Independent of computer-use control authorization.

use agent_doctor_computer::desktop_context::{self, DesktopContextStatus};
use tauri::AppHandle;

#[tauri::command]
pub fn desktop_context_get_status_command() -> DesktopContextStatus {
    desktop_context::get_status()
}

#[tauri::command]
pub fn desktop_context_set_enabled_command(
    app: AppHandle,
    enabled: bool,
) -> Result<DesktopContextStatus, String> {
    let status = desktop_context::set_enabled(enabled).map_err(|e| format!("保存开关失败：{e:#}"));
    if status.is_ok() {
        crate::desktop_context_tray::notify_changed(&app);
    }
    status
}

#[tauri::command]
pub fn desktop_context_set_paused_command(
    app: AppHandle,
    paused: bool,
) -> Result<DesktopContextStatus, String> {
    let status =
        desktop_context::set_paused(paused).map_err(|e| format!("切换暂停状态失败：{e:#}"));
    if status.is_ok() {
        crate::desktop_context_tray::notify_changed(&app);
    }
    status
}

#[tauri::command]
pub fn desktop_context_set_retention_command(
    app: AppHandle,
    minutes: u32,
) -> Result<DesktopContextStatus, String> {
    let status = desktop_context::set_retention_minutes(minutes)
        .map_err(|e| format!("更新保留时长失败：{e:#}"));
    if status.is_ok() {
        crate::desktop_context_tray::notify_changed(&app);
    }
    status
}

#[tauri::command]
pub fn desktop_context_set_allow_visual_command(
    app: AppHandle,
    allow: bool,
) -> Result<DesktopContextStatus, String> {
    let status = desktop_context::set_allow_visual(allow)
        .map_err(|e| format!("保存画面读取开关失败：{e:#}"));
    if status.is_ok() {
        crate::desktop_context_tray::notify_changed(&app);
    }
    status
}

#[tauri::command]
pub fn desktop_context_set_exclude_apps_command(
    app: AppHandle,
    apps: Vec<String>,
) -> Result<DesktopContextStatus, String> {
    let status =
        desktop_context::set_exclude_apps(apps).map_err(|e| format!("保存排除应用列表失败：{e:#}"));
    if status.is_ok() {
        crate::desktop_context_tray::notify_changed(&app);
    }
    status
}

#[tauri::command]
pub fn desktop_context_clear_history_command(
    app: AppHandle,
) -> Result<DesktopContextStatus, String> {
    let status = desktop_context::clear_history().map_err(|e| format!("清空最近记录失败：{e:#}"));
    if status.is_ok() {
        crate::desktop_context_tray::notify_changed(&app);
    }
    status
}
