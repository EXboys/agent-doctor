use agent_doctor_core::custom_commands::{
    default_custom_commands_dir, list_custom_commands, CustomCommand,
};

/// List ~/.agent-doctor/custom/commands/*.md for the slash picker and quick buttons.
#[tauri::command]
pub async fn list_custom_commands_command() -> Result<Vec<CustomCommand>, String> {
    tauri::async_runtime::spawn_blocking(list_custom_commands)
        .await
        .map_err(|e| e.to_string())
}

/// Open (creating if needed) the custom commands folder in the file manager.
#[tauri::command]
pub async fn open_custom_commands_dir_command(app: tauri::AppHandle) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    tauri::async_runtime::spawn_blocking(move || {
        let dir = default_custom_commands_dir();
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        app.opener()
            .open_path(dir.to_string_lossy().to_string(), None::<&str>)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}
