use std::path::PathBuf;

use agent_doctor_core::task_backup::{BackupError, TaskBackupInfo, TaskBackups};

/// Copying a project can take a while, so it stays off the window's thread.
async fn run<T: Send + 'static>(
    work: impl FnOnce(TaskBackups) -> Result<T, BackupError> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(move || TaskBackups::open_default().and_then(work))
        .await
        .map_err(|_| BackupError::Failed.code().to_string())?
        .map_err(|error| error.code().to_string())
}

#[tauri::command]
pub async fn task_backup_create_command(
    project_path: String,
    session_id: String,
) -> Result<(), String> {
    run(move |backups| backups.create(&PathBuf::from(project_path), &session_id)).await
}

#[tauri::command]
pub async fn task_backup_finish_command(session_id: String) -> Result<(), String> {
    run(move |backups| backups.finish(&session_id)).await
}

#[tauri::command]
pub async fn task_backup_info_command(
    session_id: String,
) -> Result<Option<TaskBackupInfo>, String> {
    run(move |backups| backups.info(&session_id)).await
}

#[tauri::command]
pub async fn task_backup_restore_command(
    session_id: String,
    accept_changes: bool,
) -> Result<(), String> {
    run(move |backups| backups.restore(&session_id, accept_changes)).await
}
