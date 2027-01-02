use super::*;

#[tauri::command]
pub fn publish_island_snapshot_command(
    app: AppHandle,
    snapshot: IslandSnapshotInput,
) -> Result<(), String> {
    store_snapshot(&app, snapshot);
    schedule_apply(&app);
    Ok(())
}

#[tauri::command]
pub fn island_set_hover_command(
    app: AppHandle,
    hovering: bool,
    sticky: Option<bool>,
) -> Result<(), String> {
    let left = !hovering && !sticky.unwrap_or(false);
    {
        let host = app.state::<IslandHost>();
        let mut guard = host.lock();
        if hovering {
            guard.folded = false;
            if sticky.unwrap_or(false) {
                guard.opened = true;
            }
        }
        guard.hovering = hovering;
        if left {
            guard.opened = false;
            guard.reading = false;
            guard.folded = guard.last_view.expanded;
        }
    }
    if left {
        #[cfg(target_os = "macos")]
        defer_ui(&app, release_island_keyboard);
    }
    schedule_apply(&app);
    Ok(())
}

#[tauri::command]
pub fn island_set_reading_command(app: AppHandle, reading: bool) -> Result<(), String> {
    {
        let host = app.state::<IslandHost>();
        let mut guard = host.lock();
        guard.reading = reading;
        if reading {
            guard.folded = false;
        }
    }
    schedule_apply(&app);
    Ok(())
}

#[tauri::command]
pub fn island_set_content_height_command(app: AppHandle, height: f64) -> Result<(), String> {
    if !height.is_finite() || height < 0.0 {
        return Ok(());
    }
    let changed = {
        let host = app.state::<IslandHost>();
        let mut guard = host.lock();
        if (guard.content_height - height).abs() < 2.0 {
            false
        } else {
            guard.content_height = height;
            true
        }
    };
    if changed {
        schedule_apply(&app);
    }
    Ok(())
}

#[tauri::command]
pub fn island_restore_command(app: AppHandle) -> Result<(), String> {
    schedule_restore(&app, false, None);
    Ok(())
}

#[tauri::command]
pub fn island_place_chip_command(
    app: AppHandle,
    label: String,
    x: f64,
    y: f64,
    commit: bool,
) -> Result<(), String> {
    #[cfg(windows)]
    {
        if !is_island_label(&label) || !x.is_finite() || !y.is_finite() {
            return Ok(());
        }
        if app
            .state::<IslandHost>()
            .lock()
            .queue_place(label, x, y, commit)
        {
            hop(&app, flush_ui);
        }
    }
    #[cfg(not(windows))]
    let _ = (app, label, x, y, commit);
    Ok(())
}

/// Follow the held pointer natively. Resolves on release with whether the
/// chip moved; an error tells the page to track the drag itself.
#[tauri::command]
pub async fn island_follow_drag_command(app: AppHandle, label: String) -> Result<bool, String> {
    #[cfg(windows)]
    {
        tauri::async_runtime::spawn_blocking(move || windows_drag::follow_drag(&app, &label))
            .await
            .map_err(|err| err.to_string())
    }
    #[cfg(not(windows))]
    {
        let _ = (app, label);
        Err("unsupported".into())
    }
}

#[tauri::command]
pub fn island_pin_command(app: AppHandle) -> Result<(), String> {
    schedule_restore(&app, true, None);
    Ok(())
}

pub(super) const ISLAND_SHOT_CAP: usize = 4;

pub(super) fn clear_island_shot(app: &AppHandle) {
    {
        let host = app.state::<IslandHost>();
        let mut guard = host.lock();
        guard.shot_paths.clear();
        fold_after_shot(&mut guard);
        guard.dirty = true;
    }
    let payload = serde_json::json!({ "path": "" });
    for window in island_windows(app) {
        let _ = window.emit("island-shot", &payload);
    }
}

#[tauri::command]
pub fn current_island_shot_command(app: AppHandle) -> Vec<String> {
    app.state::<IslandHost>().lock().shot_paths.clone()
}

/// One picture for the top-bar card. The page draws this directly, so the
/// preview does not depend on the file URL being allowed.
#[tauri::command]
pub fn island_shot_preview_command(app: AppHandle, path: Option<String>) -> String {
    let stored = app.state::<IslandHost>().lock().shot_paths.clone();
    let wanted = path.unwrap_or_default();
    let chosen = if wanted.is_empty() {
        stored.last().cloned().unwrap_or_default()
    } else if stored.iter().any(|item| item == &wanted) {
        wanted
    } else {
        String::new()
    };
    shot_preview_data_url(&chosen)
}

/// Drop one picture from the waiting set. The page already redrew the card.
#[tauri::command]
pub fn island_forget_shot_command(app: AppHandle, path: String) -> Result<(), String> {
    let path = path.trim().to_string();
    app.state::<IslandHost>()
        .lock()
        .shot_paths
        .retain(|item| item != &path);
    Ok(())
}

pub(super) fn shot_preview_data_url(path: &str) -> String {
    use base64::engine::general_purpose::STANDARD;
    use base64::Engine as _;

    if path.is_empty() {
        return String::new();
    }
    let Ok(bytes) = std::fs::read(path) else {
        return String::new();
    };
    if bytes.is_empty() || bytes.len() > 5_000_000 {
        return String::new();
    }
    format!("data:image/png;base64,{}", STANDARD.encode(bytes))
}

#[tauri::command]
pub fn island_clear_shot_command(app: AppHandle) -> Result<(), String> {
    defer_ui(&app, clear_island_shot);
    Ok(())
}

#[tauri::command]
pub fn island_send_text_command(
    app: AppHandle,
    session_id: String,
    text: String,
    paths: Option<Vec<String>>,
) -> Result<(), String> {
    island_send_text_with_source(app, session_id, text, paths, false)
}

pub(crate) fn island_send_text_with_source(
    app: AppHandle,
    session_id: String,
    text: String,
    paths: Option<Vec<String>>,
    from_voice: bool,
) -> Result<(), String> {
    let text = text.trim().to_string();
    if text.is_empty() {
        return Ok(());
    }
    let paths: Vec<String> = paths
        .unwrap_or_default()
        .into_iter()
        .map(|path| path.trim().to_string())
        .filter(|path| !path.is_empty())
        .collect();
    let window = app
        .get_webview_window("ask")
        .ok_or_else(|| "ask window is closed".to_string())?;
    let shot_path = paths.first().cloned();
    // `emit` runs script in the webview. Deferring through `flush_ui` keeps it
    // outside `WebMessageReceived` and outside any active `SetBounds` pump.
    let notice_text = text.clone();
    let notice_session = session_id.clone();
    defer_ui(&app, move |app| {
        let _ = window.emit(
            "island-send-text",
            serde_json::json!({
                "sessionId": session_id,
                "text": text,
                "paths": paths,
                "fromVoice": from_voice,
            }),
        );
        let Some(path) = shot_path else {
            return;
        };
        app.state::<IslandHost>().lock().shot_paths.clear();
        let notice = serde_json::json!({
            "path": path,
            "text": notice_text,
            "sessionId": notice_session,
        });
        for island in island_windows(app) {
            let _ = island.emit("island-shot-sent", &notice);
        }
    });
    Ok(())
}

#[tauri::command]
pub fn island_claim_keyboard_command(app: AppHandle) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        if objc2::MainThreadMarker::new().is_some() {
            claim_island_keyboard(&app);
        } else {
            let (tx, rx) = std::sync::mpsc::channel();
            let app = app.clone();
            let _ = app.clone().run_on_main_thread(move || {
                claim_island_keyboard(&app);
                let _ = tx.send(());
            });
            let _ = rx.recv_timeout(Duration::from_millis(400));
        }
    }
    #[cfg(windows)]
    {
        // Waiting on the UI thread here deadlocks it, and focusing inline
        // re-enters WebView2 while `WebMessageReceived` is still on the stack.
        if app.state::<IslandHost>().lock().request_focus() {
            hop(&app, flush_ui);
        }
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    let _ = app;
    Ok(())
}

#[tauri::command]
pub fn island_open_session_command(app: AppHandle, session_id: String) -> Result<(), String> {
    schedule_restore(&app, false, Some(session_id));
    Ok(())
}

#[tauri::command]
pub fn island_hide_when_idle_command(app: AppHandle) -> bool {
    ensure_hide_pref_loaded(&app);
    app.state::<IslandHost>().lock().snapshot.hide_when_idle
}

#[tauri::command]
pub fn island_enabled_command(app: AppHandle) -> bool {
    ensure_hide_pref_loaded(&app);
    app.state::<IslandHost>().lock().enabled
}

#[tauri::command]
pub fn island_set_enabled_command(app: AppHandle, enabled: bool) -> Result<(), String> {
    {
        let host = app.state::<IslandHost>();
        let mut guard = host.lock();
        guard.pref_loaded = true;
        guard.enabled = enabled;
        if !enabled {
            guard.hovering = false;
            guard.opened = false;
            guard.reading = false;
            guard.folded = false;
        }
    }
    write_enabled_pref(&app, enabled);
    schedule_apply(&app);
    Ok(())
}

#[tauri::command]
pub fn island_set_hide_when_idle_command(app: AppHandle, hide: bool) -> Result<(), String> {
    {
        let host = app.state::<IslandHost>();
        let mut guard = host.lock();
        guard.pref_loaded = true;
        guard.snapshot.hide_when_idle = hide;
    }
    write_hide_pref(&app, hide);
    schedule_apply(&app);
    Ok(())
}

#[tauri::command]
pub fn current_island_view_command(app: AppHandle) -> IslandView {
    app.state::<IslandHost>().lock().last_view.clone()
}
