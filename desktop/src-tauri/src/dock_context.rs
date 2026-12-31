//! User-triggered frontmost external window context capture and Dock -> Ask handoff
//! (both "Ask with current window" and file drag-and-drop onto a Dock agent icon).
//!
//! Never polls or records in the background, and never overwrites the user's clipboard.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
#[cfg(target_os = "macos")]
use std::time::{SystemTime, UNIX_EPOCH};

use tauri::{AppHandle, Emitter, Manager};

#[path = "dock_context_platform.rs"]
mod platform;

pub(crate) const DOCK_PREFILL_ASK_EVENT: &str = "dock:prefill-ask";
#[cfg(target_os = "macos")]
pub(crate) const MAX_SELECTED_TEXT_CHARS: usize = 4000;

static NEXT_PREFILL_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrontmostWindowContext {
    pub app_name: Option<String>,
    pub window_title: Option<String>,
    pub selected_text: Option<String>,
    pub screenshot_path: Option<String>,
    pub screenshot_hint: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DockAskPrefillPayload {
    pub id: u64,
    pub runtime: Option<String>,
    pub app_name: Option<String>,
    pub window_title: Option<String>,
    pub selected_text: Option<String>,
    pub attachment_paths: Vec<String>,
    pub screenshot_hint: Option<String>,
    pub source: String,
}

fn pending_slot() -> &'static Mutex<Option<DockAskPrefillPayload>> {
    static SLOT: OnceLock<Mutex<Option<DockAskPrefillPayload>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

fn next_prefill_id() -> u64 {
    NEXT_PREFILL_ID.fetch_add(1, Ordering::Relaxed)
}

pub(crate) fn store_pending_prefill(payload: DockAskPrefillPayload) {
    let mut guard = pending_slot().lock().unwrap_or_else(|e| e.into_inner());
    *guard = Some(payload);
}

pub(crate) fn take_pending_prefill() -> Option<DockAskPrefillPayload> {
    let mut guard = pending_slot().lock().unwrap_or_else(|e| e.into_inner());
    guard.take()
}

pub(crate) fn is_self_app(name: &str, pid: Option<u32>, self_pid: u32) -> bool {
    if pid == Some(self_pid) {
        return true;
    }
    let normalized = name.trim().to_ascii_lowercase();
    matches!(
        normalized.as_str(),
        "agent doctor" | "agent doctor dev" | "agent-doctor" | "agent-doctor-desktop"
    )
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn is_ignored_system_owner(name: &str) -> bool {
    let normalized = name.trim().to_ascii_lowercase();
    matches!(
        normalized.as_str(),
        "" | "window server"
            | "dock"
            | "control center"
            | "notification center"
            | "spotlight"
            | "systemuiserver"
    )
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn sanitize_selected_text(raw: &str, max_chars: usize) -> Option<String> {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let trimmed = normalized.trim();
    if trimmed.is_empty() || max_chars == 0 {
        return None;
    }
    let mut chars = trimmed.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        Some(format!("{}…", collected.trim_end()))
    } else {
        Some(collected)
    }
}

pub(crate) fn validate_dropped_paths(paths: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw in paths {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let path = PathBuf::from(trimmed);
        if !path.exists() {
            continue;
        }
        let canonical_key = path
            .canonicalize()
            .unwrap_or_else(|_| path.clone())
            .to_string_lossy()
            .into_owned();
        if seen.insert(canonical_key) {
            out.push(trimmed.to_string());
        }
    }
    out
}

pub(crate) fn build_context_prefill(
    runtime: Option<String>,
    ctx: &FrontmostWindowContext,
) -> DockAskPrefillPayload {
    let attachment_paths = ctx
        .screenshot_path
        .as_ref()
        .map(|p| vec![p.clone()])
        .unwrap_or_default();
    DockAskPrefillPayload {
        id: next_prefill_id(),
        runtime: runtime
            .map(|r| r.trim().to_string())
            .filter(|r| !r.is_empty()),
        app_name: ctx.app_name.clone(),
        window_title: ctx.window_title.clone(),
        selected_text: ctx.selected_text.clone(),
        attachment_paths,
        screenshot_hint: ctx.screenshot_hint.clone(),
        source: "context".to_string(),
    }
}

pub(crate) fn build_file_drop_prefill(
    runtime: Option<String>,
    valid_paths: Vec<String>,
) -> DockAskPrefillPayload {
    DockAskPrefillPayload {
        id: next_prefill_id(),
        runtime: runtime
            .map(|r| r.trim().to_string())
            .filter(|r| !r.is_empty()),
        app_name: None,
        window_title: None,
        selected_text: None,
        attachment_paths: valid_paths,
        screenshot_hint: None,
        source: "file-drop".to_string(),
    }
}

#[cfg(target_os = "macos")]
pub(super) fn dock_screenshot_output_path() -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let pid = std::process::id();
    // Matches tauri.conf.json assetProtocol scope: /tmp/agent-doctor-screen-*.png
    #[cfg(target_os = "macos")]
    {
        PathBuf::from(format!("/tmp/agent-doctor-screen-dock-{stamp}-{pid}.png"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        std::env::temp_dir().join(format!("agent-doctor-screen-dock-{stamp}-{pid}.png"))
    }
}

fn deliver_prefill_to_ask(app: &AppHandle, payload: DockAskPrefillPayload) {
    store_pending_prefill(payload.clone());
    if let Some(ask) = app.get_webview_window("ask") {
        let _ = ask.emit(DOCK_PREFILL_ASK_EVENT, payload);
    } else {
        let _ = app.emit(DOCK_PREFILL_ASK_EVENT, payload);
    }
}

#[tauri::command]
pub async fn capture_frontmost_context_command() -> Result<FrontmostWindowContext, String> {
    tauri::async_runtime::spawn_blocking(platform::capture_frontmost_window_context)
        .await
        .map_err(|err| format!("failed to capture frontmost context: {err}"))
}

#[tauri::command]
pub async fn dock_ask_with_context_command(
    app: AppHandle,
    runtime: Option<String>,
) -> Result<FrontmostWindowContext, String> {
    // Capture BEFORE opening/focusing Ask so Ask never steals the frontmost slot.
    let ctx = tauri::async_runtime::spawn_blocking(platform::capture_frontmost_window_context)
        .await
        .map_err(|err| format!("failed to capture frontmost context: {err}"))?;

    let payload = build_context_prefill(runtime.clone(), &ctx);
    let app_for_ui = app.clone();
    let runtime_for_ui = runtime.clone();
    crate::windows::run_on_main_thread(&app, move || {
        crate::dock::open_ask_for_handoff(&app_for_ui, runtime_for_ui.as_deref())?;
        deliver_prefill_to_ask(&app_for_ui, payload);
        Ok(())
    })
    .await?;

    Ok(ctx)
}

#[tauri::command]
pub async fn dock_drop_files_command(
    app: AppHandle,
    runtime: Option<String>,
    paths: Vec<String>,
) -> Result<Vec<String>, String> {
    let valid = validate_dropped_paths(&paths);
    if valid.is_empty() {
        return Ok(Vec::new());
    }
    let payload = build_file_drop_prefill(runtime.clone(), valid.clone());
    let app_for_ui = app.clone();
    let runtime_for_ui = runtime.clone();
    crate::windows::run_on_main_thread(&app, move || {
        crate::dock::open_ask_for_handoff(&app_for_ui, runtime_for_ui.as_deref())?;
        deliver_prefill_to_ask(&app_for_ui, payload);
        Ok(())
    })
    .await?;
    Ok(valid)
}

#[tauri::command]
pub fn take_pending_dock_prefill_command() -> Option<DockAskPrefillPayload> {
    take_pending_prefill()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn self_app_detection_filters_pid_and_known_names() {
        assert!(is_self_app("Finder", Some(42), 42));
        assert!(is_self_app("Agent Doctor", Some(100), 42));
        assert!(is_self_app("Agent Doctor Dev", None, 42));
        assert!(is_self_app("  agent-doctor-desktop ", Some(99), 42));
        assert!(!is_self_app("Visual Studio Code", Some(99), 42));
        assert!(is_ignored_system_owner("Window Server"));
        assert!(is_ignored_system_owner("Dock"));
        assert!(!is_ignored_system_owner("Safari"));
    }

    #[test]
    fn sanitize_selected_text_trims_normalizes_and_truncates() {
        assert_eq!(sanitize_selected_text("   \r\n  ", 100), None);
        assert_eq!(
            sanitize_selected_text("  hello\r\nworld  ", 100),
            Some("hello\nworld".to_string())
        );
        assert_eq!(
            sanitize_selected_text("你好世界abc", 4),
            Some("你好世界…".to_string())
        );
    }

    #[test]
    fn validate_dropped_paths_filters_missing_and_deduplicates() {
        let dir = tempfile::tempdir().unwrap();
        let file_a = dir.path().join("a.txt");
        let file_b = dir.path().join("b.png");
        std::fs::write(&file_a, "hello").unwrap();
        std::fs::write(&file_b, "png").unwrap();
        let a_str = file_a.to_string_lossy().into_owned();
        let b_str = file_b.to_string_lossy().into_owned();
        let missing = dir.path().join("nope.txt").to_string_lossy().into_owned();

        let valid = validate_dropped_paths(&[
            "".into(),
            missing,
            format!("  {a_str}  "),
            a_str.clone(),
            b_str.clone(),
        ]);
        assert_eq!(valid, vec![a_str, b_str]);
    }

    #[test]
    fn prefill_payload_builders_and_pending_slot_work() {
        let ctx = FrontmostWindowContext {
            app_name: Some("Cursor".into()),
            window_title: Some("dock.rs".into()),
            selected_text: Some("let x = 1;".into()),
            screenshot_path: None,
            screenshot_hint: Some("missing_screen_recording_permission".into()),
        };
        let payload = build_context_prefill(Some(" codex ".into()), &ctx);
        assert_eq!(payload.runtime.as_deref(), Some("codex"));
        assert_eq!(payload.source, "context");
        assert!(payload.attachment_paths.is_empty());
        assert_eq!(
            payload.screenshot_hint.as_deref(),
            Some("missing_screen_recording_permission")
        );

        store_pending_prefill(payload.clone());
        assert_eq!(take_pending_prefill(), Some(payload));
        assert_eq!(take_pending_prefill(), None);

        let drop_payload = build_file_drop_prefill(Some("".into()), vec!["/tmp/a.txt".into()]);
        assert_eq!(drop_payload.runtime, None);
        assert_eq!(drop_payload.source, "file-drop");
        assert_eq!(
            drop_payload.attachment_paths,
            vec!["/tmp/a.txt".to_string()]
        );
    }
}
