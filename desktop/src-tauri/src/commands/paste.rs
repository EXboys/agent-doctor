use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

use tauri::{AppHandle, Manager};

#[tauri::command]
pub fn save_pasted_image_command(
    app: AppHandle,
    bytes: Vec<u8>,
    mime: String,
) -> Result<String, String> {
    if bytes.is_empty() {
        return Err("empty image".into());
    }
    if bytes.len() > 20 * 1024 * 1024 {
        return Err("image too large".into());
    }
    let ext = match mime.as_str() {
        "image/jpeg" | "image/jpg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        _ => "png",
    };
    let dir = app
        .path()
        .app_cache_dir()
        .map_err(|error| error.to_string())?
        .join("pasted-images");
    fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_millis())
        .unwrap_or(0);
    let path = dir.join(format!("paste-{stamp}.{ext}"));
    fs::write(&path, bytes).map_err(|error| error.to_string())?;
    Ok(path.display().to_string())
}
