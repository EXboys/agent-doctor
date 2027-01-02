use std::path::{Path, PathBuf};
use std::process::Command;

use agent_doctor_core::exec::command_for_path;
use tauri::{AppHandle, Manager};

fn host_command(program: &str) -> Command {
    command_for_path(Path::new(program))
}

const RASTER_EXTS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp"];
const VIDEO_EXTS: &[&str] = &["mp4", "webm", "mov", "m4v"];
const BLOCKED_OPEN_EXTS: &[&str] = &[
    "exe", "bat", "cmd", "com", "msi", "scr", "app", "apk", "sh", "ps1", "command",
];

fn ext_of(path: &Path) -> String {
    path.extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn canonical_existing(path: &str) -> Result<PathBuf, String> {
    let candidate = PathBuf::from(path.trim());
    candidate
        .canonicalize()
        .map_err(|err| format!("这个文件不在了（{err}）"))
}

fn under_dir(path: &Path, dir: &Path) -> bool {
    path.starts_with(dir)
}

fn allowed_image_roots(app: &AppHandle, project: &str) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let project = project.trim();
    if !project.is_empty() && project != "/" {
        if let Ok(root) = PathBuf::from(project).canonicalize() {
            roots.push(root);
        }
    }
    if let Ok(cache) = app.path().app_cache_dir() {
        if let Ok(pasted) = cache.join("pasted-images").canonicalize() {
            roots.push(pasted);
        } else {
            roots.push(cache.join("pasted-images"));
        }
    }
    // Media saved from agent replies (image / video blocks) lives in one app folder.
    if let Some(generated) = agent_doctor_prompt::generated_media_dir() {
        roots.push(generated.canonicalize().unwrap_or(generated));
    }
    if let Some(home) = dirs::home_dir() {
        for name in ["Desktop", "Downloads", "Documents"] {
            let folder = home.join(name);
            if let Ok(canon) = folder.canonicalize() {
                roots.push(canon);
            }
        }
    }
    roots
}

/// Resolve a local raster picture or video the chat may show. Remote, SVG, and
/// paths outside the allowed folders stay hidden.
#[tauri::command]
pub fn resolve_chat_image_command(
    app: AppHandle,
    project: String,
    path: String,
) -> Result<Option<String>, String> {
    let trimmed = path.trim();
    if trimmed.is_empty()
        || trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("data:")
        || trimmed.contains("..")
    {
        return Ok(None);
    }
    let Ok(found) = canonical_existing(trimmed) else {
        return Ok(None);
    };
    if !found.is_file() {
        return Ok(None);
    }
    let ext = ext_of(&found);
    if !RASTER_EXTS.contains(&ext.as_str()) && !VIDEO_EXTS.contains(&ext.as_str()) {
        return Ok(None);
    }
    let roots = allowed_image_roots(&app, &project);
    if roots.iter().any(|root| under_dir(&found, root)) {
        return Ok(Some(found.to_string_lossy().into_owned()));
    }
    Ok(None)
}

#[tauri::command]
pub fn reveal_chat_file_command(path: String) -> Result<(), String> {
    let found = canonical_existing(&path)?;
    #[cfg(target_os = "macos")]
    {
        let status = host_command("open")
            .args(["-R", &found.to_string_lossy()])
            .status()
            .map_err(|err| err.to_string())?;
        if status.success() {
            Ok(())
        } else {
            Err("没能在文件夹里显示这个文件".into())
        }
    }
    #[cfg(target_os = "windows")]
    {
        let status = host_command("explorer")
            .arg(format!("/select,{}", found.display()))
            .status()
            .map_err(|err| err.to_string())?;
        if status.success() {
            Ok(())
        } else {
            Err("没能在文件夹里显示这个文件".into())
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let folder = found.parent().unwrap_or(found.as_path());
        let status = host_command("xdg-open")
            .arg(folder)
            .status()
            .map_err(|err| err.to_string())?;
        if status.success() {
            return Ok(());
        }
        Err("没能在文件夹里显示这个文件".into())
    }
}

#[tauri::command]
pub fn open_chat_file_command(path: String, app: AppHandle) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let found = canonical_existing(&path)?;
    if found.is_file() {
        let ext = ext_of(&found);
        if BLOCKED_OPEN_EXTS.contains(&ext.as_str()) {
            return Err("这个文件不能直接打开。可以在文件夹里找到它。".into());
        }
    }
    app.opener()
        .open_path(found.to_string_lossy().into_owned(), None::<&str>)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn copy_chat_file_command(path: String) -> Result<(), String> {
    let found = canonical_existing(&path)?;
    let shown = found.to_string_lossy().into_owned();
    #[cfg(target_os = "macos")]
    {
        let script = format!(
            "set the clipboard to (POSIX file \"{}\")",
            shown.replace('\\', "\\\\").replace('"', "\\\"")
        );
        let status = host_command("osascript")
            .args(["-e", &script])
            .status()
            .map_err(|err| err.to_string())?;
        if status.success() {
            return Ok(());
        }
    }
    #[cfg(target_os = "windows")]
    {
        let status = host_command("powershell")
            .args(["-NoProfile", "-Command", "Set-Clipboard", "-Path", &shown])
            .status()
            .map_err(|err| err.to_string())?;
        if status.success() {
            return Ok(());
        }
    }
    // Path text is the fallback when the file itself cannot ride the clipboard.
    #[cfg(target_os = "macos")]
    {
        let mut child = host_command("pbcopy")
            .stdin(std::process::Stdio::piped())
            .spawn()
            .map_err(|err| err.to_string())?;
        if let Some(stdin) = child.stdin.as_mut() {
            use std::io::Write;
            stdin
                .write_all(shown.as_bytes())
                .map_err(|err| err.to_string())?;
        }
        let status = child.wait().map_err(|err| err.to_string())?;
        if status.success() {
            return Ok(());
        }
    }
    Err("没能复制这个文件".into())
}

#[tauri::command]
pub fn notify_chat_done_command(title: String, body: String) -> Result<(), String> {
    let title = title.trim();
    let body = body.trim();
    if title.is_empty() || body.is_empty() {
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        let script = format!(
            "display notification \"{}\" with title \"{}\"",
            body.replace('\\', "\\\\").replace('"', "\\\""),
            title.replace('\\', "\\\\").replace('"', "\\\"")
        );
        let _ = host_command("osascript").args(["-e", &script]).status();
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        let script = format!(
            "[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] > $null; \
             $xml = [Windows.UI.Notifications.ToastNotificationManager]::GetTemplateContent([Windows.UI.Notifications.ToastTemplateType]::ToastText02); \
             $xml.GetElementsByTagName('text').Item(0).AppendChild($xml.CreateTextNode('{}')) > $null; \
             $xml.GetElementsByTagName('text').Item(1).AppendChild($xml.CreateTextNode('{}')) > $null; \
             $toast = [Windows.UI.Notifications.ToastNotification]::new($xml); \
             [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('Agent Doctor').Show($toast);",
            title.replace('\'', "''"),
            body.replace('\'', "''")
        );
        let _ = host_command("powershell")
            .args(["-NoProfile", "-Command", &script])
            .status();
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = host_command("notify-send").args([title, body]).status();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{RASTER_EXTS, VIDEO_EXTS};

    #[test]
    fn chat_pictures_are_raster_only() {
        assert!(RASTER_EXTS.contains(&"png"));
        assert!(!RASTER_EXTS.contains(&"svg"));
    }

    #[test]
    fn chat_media_allows_videos_but_not_svg() {
        assert!(VIDEO_EXTS.contains(&"mp4"));
        assert!(VIDEO_EXTS.contains(&"webm"));
        assert!(VIDEO_EXTS.contains(&"mov"));
        assert!(!VIDEO_EXTS.contains(&"svg"));
        assert!(!RASTER_EXTS.contains(&"mp4"));
    }
}
