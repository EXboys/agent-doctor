use std::path::PathBuf;

use agent_doctor_core::{
    ensure_default_workspace, init_workspace, list_runtime_agent_memory, load_workspaces,
    remove_workspace, set_workspace_title, use_workspace_with_options, workspace_doctor,
    workspace_fix, workspace_status, AgentMemoryReport, InitWorkspaceReport, UseWorkspaceOptions,
    UseWorkspaceReport, WorkspaceDoctorReport, WorkspaceFixOptions, WorkspaceFixReport,
    WorkspaceStatusReport, WorkspacesDocument,
};

use tauri::Emitter;

use crate::{rebuild_tray_menu, update_tray_tooltip};

#[tauri::command]
pub async fn list_workspaces_command() -> WorkspacesDocument {
    // `ensure_default_workspace` touches the filesystem (and may create the
    // default entry); a sync command would run it on the UI thread.
    tauri::async_runtime::spawn_blocking(|| {
        ensure_default_workspace().unwrap_or_else(|_| load_workspaces().unwrap_or_default())
    })
    .await
    .unwrap_or_default()
}

#[tauri::command]
pub async fn init_workspace_command(
    path: String,
    name: Option<String>,
    git_root: bool,
    activate: Option<bool>,
    app: tauri::AppHandle,
) -> Result<InitWorkspaceReport, String> {
    // Registering a project runs git and writes the workspace file. A sync
    // command would do that on the UI thread.
    let report = tauri::async_runtime::spawn_blocking(move || {
        let report = init_workspace(Some(PathBuf::from(path)), name, git_root)
            .map_err(|error| error.to_string())?;
        if activate.unwrap_or(true) {
            let _ = use_workspace_with_options(
                &report.name,
                &UseWorkspaceOptions {
                    backup: true,
                    restart_gateways: false,
                },
            );
        }
        Ok::<_, String>(report)
    })
    .await
    .map_err(|error| error.to_string())??;
    // The tray menu is AppKit / Win32. Build it back on the UI thread, and
    // finish before this command returns so the menu matches the new project.
    let (tx, rx) = tokio::sync::oneshot::channel();
    let app_for_ui = app.clone();
    let workspace_name = report.name.clone();
    if app
        .run_on_main_thread(move || {
            update_tray_tooltip(&app_for_ui);
            rebuild_tray_menu(&app_for_ui);
            let _ = app_for_ui.emit("workspace-changed", &workspace_name);
            let _ = tx.send(());
        })
        .is_ok()
    {
        let _ = rx.await;
    }
    Ok(report)
}

#[tauri::command]
pub async fn use_workspace_command(
    name: String,
    app: tauri::AppHandle,
) -> Result<UseWorkspaceReport, String> {
    let target = name.clone();
    let report = tauri::async_runtime::spawn_blocking(move || {
        use_workspace_with_options(
            &target,
            &UseWorkspaceOptions {
                backup: true,
                restart_gateways: false,
            },
        )
        .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())??;
    update_tray_tooltip(&app);
    rebuild_tray_menu(&app);
    let _ = app.emit("workspace-changed", &name);
    Ok(report)
}

#[tauri::command]
pub fn set_workspace_title_command(
    name: String,
    title: String,
) -> Result<WorkspacesDocument, String> {
    set_workspace_title(&name, &title).map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn remove_workspace_command(name: String, app: tauri::AppHandle) -> Result<(), String> {
    let target = name.clone();
    tauri::async_runtime::spawn_blocking(move || {
        remove_workspace(&target, false).map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())??;
    update_tray_tooltip(&app);
    rebuild_tray_menu(&app);
    let _ = app.emit("workspace-changed", &name);
    Ok(())
}

#[tauri::command]
pub async fn workspace_status_command() -> Result<WorkspaceStatusReport, String> {
    tauri::async_runtime::spawn_blocking(|| {
        workspace_status(None).map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn workspace_doctor_command() -> Result<WorkspaceDoctorReport, String> {
    tauri::async_runtime::spawn_blocking(|| workspace_doctor().map_err(|error| error.to_string()))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn workspace_fix_command(migrate_claude_mcp: bool) -> Result<WorkspaceFixReport, String> {
    tauri::async_runtime::spawn_blocking(move || {
        workspace_fix(&WorkspaceFixOptions {
            dry_run: false,
            restart_gateways: false,
            migrate_claude_mcp,
        })
        .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn list_agent_memory_command(
    runtime: String,
    workspace_name: Option<String>,
) -> Result<AgentMemoryReport, String> {
    tauri::async_runtime::spawn_blocking(move || {
        list_runtime_agent_memory(&runtime, workspace_name.as_deref())
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn compare_agent_memory_command(
    workspace_name: Option<String>,
) -> Result<agent_doctor_core::AgentMemoryCompareReport, String> {
    tauri::async_runtime::spawn_blocking(move || {
        agent_doctor_core::compare_agent_memory(workspace_name.as_deref())
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn preview_agent_memory_sync_command(
    request: agent_doctor_core::AgentMemorySyncRequest,
) -> Result<agent_doctor_core::AgentMemorySyncPreview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        agent_doctor_core::preview_agent_memory_sync(&request)
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn apply_agent_memory_sync_command(
    request: agent_doctor_core::AgentMemorySyncRequest,
) -> Result<agent_doctor_core::AgentMemorySyncResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        agent_doctor_core::apply_agent_memory_sync(&request)
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(|error| error.to_string())
}
