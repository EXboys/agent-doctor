use std::fs;
use std::path::{Path, PathBuf};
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

/// Files currently on the clipboard. Empty when the person copied words or a picture.
#[tauri::command]
pub fn clipboard_file_paths_command(app: AppHandle) -> Result<Vec<String>, String> {
    #[cfg(target_os = "macos")]
    {
        if objc2::MainThreadMarker::new().is_some() {
            return Ok(read_macos_clipboard_files());
        }
        let (tx, rx) = std::sync::mpsc::channel();
        app.run_on_main_thread(move || {
            let _ = tx.send(read_macos_clipboard_files());
        })
        .map_err(|error| error.to_string())?;
        rx.recv().map_err(|error| error.to_string())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
        Ok(read_clipboard_file_paths())
    }
}

/// Keep only the paths that are still on this computer.
#[tauri::command]
pub fn existing_local_paths_command(paths: Vec<String>) -> Vec<String> {
    paths
        .into_iter()
        .filter_map(|path| existing_local_path(&path))
        .collect()
}

fn existing_local_path(path: &str) -> Option<String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return None;
    }
    let found = PathBuf::from(trimmed);
    if found.exists() {
        Some(found.to_string_lossy().into_owned())
    } else {
        None
    }
}

#[cfg(not(target_os = "macos"))]
fn read_clipboard_file_paths() -> Vec<String> {
    #[cfg(target_os = "windows")]
    {
        return read_windows_clipboard_files();
    }
    #[cfg(not(target_os = "windows"))]
    {
        Vec::new()
    }
}

#[cfg(target_os = "macos")]
fn read_macos_clipboard_files() -> Vec<String> {
    use std::ffi::{c_char, CStr};

    use objc2::runtime::{AnyClass, AnyObject};
    use objc2::{msg_send, MainThreadMarker};

    if MainThreadMarker::new().is_none() {
        return Vec::new();
    }
    unsafe {
        let Some(class) = AnyClass::get(c"NSPasteboard") else {
            return Vec::new();
        };
        let board: *mut AnyObject = msg_send![class, generalPasteboard];
        if board.is_null() {
            return Vec::new();
        }
        let Some(url_class) = AnyClass::get(c"NSURL") else {
            return Vec::new();
        };
        let Some(array_class) = AnyClass::get(c"NSArray") else {
            return Vec::new();
        };
        let classes: *mut AnyObject = msg_send![array_class, arrayWithObject: url_class];
        let Some(dict_class) = AnyClass::get(c"NSDictionary") else {
            return Vec::new();
        };
        let Some(string_class) = AnyClass::get(c"NSString") else {
            return Vec::new();
        };
        let Some(number_class) = AnyClass::get(c"NSNumber") else {
            return Vec::new();
        };
        let key: *mut AnyObject = msg_send![
            string_class,
            stringWithUTF8String: c"NSPasteboardURLReadingFileURLsOnlyKey".as_ptr()
        ];
        let yes: *mut AnyObject = msg_send![number_class, numberWithBool: true];
        let options: *mut AnyObject = msg_send![dict_class, dictionaryWithObject: yes, forKey: key];
        let urls: *mut AnyObject =
            msg_send![board, readObjectsForClasses: classes, options: options];
        if urls.is_null() {
            return Vec::new();
        }
        let count: usize = msg_send![urls, count];
        let mut paths = Vec::new();
        for index in 0..count {
            let url: *mut AnyObject = msg_send![urls, objectAtIndex: index];
            if url.is_null() {
                continue;
            }
            let path_obj: *mut AnyObject = msg_send![url, path];
            if path_obj.is_null() {
                continue;
            }
            let bytes: *const c_char = msg_send![path_obj, UTF8String];
            if bytes.is_null() {
                continue;
            }
            let path = CStr::from_ptr(bytes).to_string_lossy().into_owned();
            if Path::new(&path).exists() {
                paths.push(path);
            }
        }
        paths
    }
}

#[cfg(target_os = "windows")]
fn read_windows_clipboard_files() -> Vec<String> {
    use agent_doctor_core::exec::command_for_path;
    let output = command_for_path(Path::new("powershell"))
        .args([
            "-NoProfile",
            "-Command",
            "Get-Clipboard -Format FileDropList | ForEach-Object { $_.FullName }",
        ])
        .output();
    let Ok(output) = output else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && Path::new(line).exists())
        .map(ToOwned::to_owned)
        .collect()
}
