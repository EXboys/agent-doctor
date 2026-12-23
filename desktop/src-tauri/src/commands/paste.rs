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

const PASTE_TEXT_MAX: usize = 2 * 1024 * 1024;

fn pasted_text_dir(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    Ok(app
        .path()
        .app_cache_dir()
        .map_err(|error| error.to_string())?
        .join("pasted-texts"))
}

fn pasted_text_path(app: &AppHandle, path: &str) -> Result<std::path::PathBuf, String> {
    let dir = pasted_text_dir(app)?
        .canonicalize()
        .unwrap_or_else(|_| pasted_text_dir(app).unwrap_or_default());
    let found = std::path::PathBuf::from(path.trim())
        .canonicalize()
        .map_err(|error| error.to_string())?;
    if !found.starts_with(&dir) {
        return Err("只能读取这次贴上的长文".into());
    }
    Ok(found)
}

#[tauri::command]
pub fn save_pasted_text_command(app: AppHandle, text: String) -> Result<String, String> {
    if text.is_empty() {
        return Err("empty text".into());
    }
    if text.len() > PASTE_TEXT_MAX {
        return Err("text too large".into());
    }
    let dir = pasted_text_dir(&app)?;
    fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_millis())
        .unwrap_or(0);
    let path = dir.join(format!("paste-{stamp}.txt"));
    fs::write(&path, text.as_bytes()).map_err(|error| error.to_string())?;
    Ok(path.display().to_string())
}

#[tauri::command]
pub fn read_pasted_text_command(app: AppHandle, path: String) -> Result<String, String> {
    let found = pasted_text_path(&app, &path)?;
    fs::read_to_string(found).map_err(|error| error.to_string())
}
