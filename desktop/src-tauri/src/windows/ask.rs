//! Ask window creation, runtime switching, presentation, and closing.

use tauri::{
    AppHandle, Emitter, LogicalSize, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent,
};

use super::layout::{
    another_secondary_is_visible, layout_main_and_ask_side_by_side, main_window_logical_size,
    position_main_window_left, restore_standalone_home, show_secondary_window,
};
#[cfg(target_os = "macos")]
use super::main::apply_content_window_chrome;
use super::main::{dismiss_secondary_window, run_on_main_thread, with_content_chrome};
use super::{
    ASK_WINDOW_HEIGHT, ASK_WINDOW_LABEL, ASK_WINDOW_MIN_HEIGHT, ASK_WINDOW_MIN_WIDTH,
    ASK_WINDOW_WIDTH,
};

fn attach_ask_window_close_behavior(window: &tauri::WebviewWindow) {
    let win = window.clone();
    let app = window.app_handle().clone();
    window.on_window_event(move |event| match event {
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            dismiss_secondary_window(&win, false);
            restore_standalone_home(&app, ASK_WINDOW_LABEL);
        }
        WindowEvent::Destroyed => crate::island::on_ask_closed(&app),
        WindowEvent::Focused(_) => crate::dock::ask_focus_changed(&app),
        _ => {}
    });
}

fn create_ask_window(
    app: &AppHandle,
    runtime: &str,
    visible: bool,
) -> Result<tauri::WebviewWindow, String> {
    let init_script = format!(
        "window.__AD_ASK_RUNTIME__ = {};",
        serde_json::Value::String(runtime.to_string())
    );
    // Load chat.html with no query string. WebView2 custom-protocol + `?query`
    // often produces a titled, permanently blank Ask window.
    let window = with_content_chrome(
        WebviewWindowBuilder::new(app, ASK_WINDOW_LABEL, WebviewUrl::App("chat.html".into()))
            .title("Agent Doctor — Ask")
            .inner_size(ASK_WINDOW_WIDTH, ASK_WINDOW_HEIGHT)
            .min_inner_size(ASK_WINDOW_MIN_WIDTH, ASK_WINDOW_MIN_HEIGHT)
            .resizable(true)
            .closable(true)
            .minimizable(true)
            .visible(visible)
            // Hidden Ask must not steal taskbar restore from the main window.
            .skip_taskbar(!visible)
            .initialization_script(&init_script),
    )
    .build()
    .map_err(|err| format!("failed to open ask window: {err}"))?;
    // Builder already set Windows decorations; macOS still needs NSAppearance.
    #[cfg(target_os = "macos")]
    apply_content_window_chrome(&window);
    attach_ask_window_close_behavior(&window);
    // Restore before listening: the moves and resizes of the restore itself
    // must not overwrite the saved rectangle.
    if !crate::ask_place::restore_ask_place(&window) {
        crate::ask_place::place_ask_half_screen(&window);
    }
    crate::ask_place::attach_ask_place_save(&window);
    Ok(window)
}

pub(crate) fn ensure_ask_window(
    app: &AppHandle,
    runtime: &str,
) -> Result<tauri::WebviewWindow, String> {
    if let Some(existing) = app.get_webview_window(ASK_WINDOW_LABEL) {
        return Ok(existing);
    }
    create_ask_window(app, runtime, false)
}

fn apply_ask_runtime_in_webview(window: &tauri::WebviewWindow, runtime: &str) {
    // Ask is pre-created (often as claude-code) and reused across agents.
    crate::dock::record_ask_runtime(window.app_handle(), runtime);
    // Also persist to localStorage so a soft-reload cannot fall back to the
    // create-time initialization_script (which is stuck on the first runtime).
    let runtime_json = serde_json::Value::String(runtime.to_string()).to_string();
    let script = format!(
        "(function(){{\
            window.__AD_ASK_RUNTIME__ = {runtime};\
            try {{ localStorage.setItem('ad.ask.pendingRuntime', {runtime}); }} catch (e) {{}}\
            if (typeof window.__AD_ASK_APPLY_RUNTIME__ === 'function') {{\
                window.__AD_ASK_APPLY_RUNTIME__({runtime});\
            }}\
        }})();",
        runtime = runtime_json
    );
    let _ = window.eval(&script);
}

fn ask_still_at_create_size(window: &tauri::WebviewWindow) -> bool {
    let Ok((width, height)) = main_window_logical_size(window) else {
        return true;
    };
    if width < 1.0 || height < 1.0 {
        return true;
    }
    (width - ASK_WINDOW_WIDTH).abs() < 8.0 && (height - ASK_WINDOW_HEIGHT).abs() < 8.0
}

/// Default chat runtime: the first installed ask agent in recommended order,
/// else the built-in doctor agent so an empty machine can still chat.
pub(crate) fn default_ask_runtime() -> String {
    const PREFERRED: [&str; 8] = [
        "claude-code",
        "hermes",
        "openclaw",
        "pi",
        "codex",
        "deepseek-harness",
        "zcode",
        "antigravity",
    ];
    let installed: Vec<String> = agent_doctor_prompt::installed_ask_agents()
        .into_iter()
        .map(|agent| agent.id)
        .collect();
    PREFERRED
        .into_iter()
        .find(|runtime| installed.iter().any(|id| id == runtime))
        .map(str::to_string)
        .unwrap_or_else(|| agent_doctor_repair::OFFICIAL_AGENT_RUNTIME_ID.to_string())
}

/// Show the conversation only. A minimized or tray-hidden home window stays that way.
pub(crate) fn present_ask_window(app: &AppHandle) {
    let Ok(window) = ensure_ask_window(app, &default_ask_runtime()) else {
        return;
    };
    let _ = window.set_skip_taskbar(false);
    let _ = window.unminimize();
    let place = !crate::ask_place::ask_place_restored() && ask_still_at_create_size(&window);
    crate::dock::show_window(&window);
    if crate::ask_place::ask_place_restored() {
        // Keep the rectangle restored at create. A later show must not dock it again.
    } else if place {
        crate::ask_place::place_ask_half_screen(&window);
    } else if let Ok((width, height)) = main_window_logical_size(&window) {
        // The page keeps the width it had while hidden and its right edge gets cut off.
        // A real size change makes it lay out again at the window width.
        let _ = window.set_size(LogicalSize::new(width + 1.0, height));
        let _ = window.set_size(LogicalSize::new(width, height));
    }
    let _ = window.set_focus();
}

pub(crate) fn open_or_focus_ask_window(
    app: &AppHandle,
    runtime: Option<&str>,
) -> Result<(), String> {
    let runtime = runtime
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("claude-code");

    let already_exists = app.get_webview_window(ASK_WINDOW_LABEL).is_some();
    let window = ensure_ask_window(app, runtime)?;
    apply_ask_runtime_in_webview(&window, runtime);
    // Ask / Resources / Diagnose can stay open together.
    show_secondary_window(
        app,
        ASK_WINDOW_LABEL,
        &window,
        layout_main_and_ask_side_by_side,
    );
    // Recover crashed Ask (blank/titled, never booted) with one soft reload. A healthy
    // page must not reload on every Agents click — dev builds load from Vite
    // (127.0.0.1:1420) and reload whitescreens when `npm run dev` is not running.
    if already_exists {
        let runtime_json = serde_json::Value::String(runtime.to_string()).to_string();
        let recover_or_switch = format!(
            "(function(){{\
                window.__AD_ASK_RUNTIME__ = {runtime};\
                try {{ localStorage.setItem('ad.ask.pendingRuntime', {runtime}); }} catch (e) {{}}\
                var shell = document.getElementById('chat-shell');\
                if (window.__AD_ASK_BOOTED__ && shell) {{\
                    if (typeof window.__AD_ASK_APPLY_RUNTIME__ === 'function') {{\
                        window.__AD_ASK_APPLY_RUNTIME__({runtime});\
                    }}\
                    return;\
                }}\
                location.reload();\
            }})();",
            runtime = runtime_json
        );
        let _ = window.eval(&recover_or_switch);
        let payload = serde_json::json!({ "runtime": runtime });
        let _ = window.emit("ask-window-focus", &payload);
        let _ = app.emit("ask-window-focus", &payload);
    } else {
        // Fresh window: still push runtime + focus event after show.
        apply_ask_runtime_in_webview(&window, runtime);
        let payload = serde_json::json!({ "runtime": runtime });
        let _ = window.emit("ask-window-focus", &payload);
        let _ = app.emit("ask-window-focus", &payload);
    }

    Ok(())
}

pub(crate) fn close_ask_window(app: &AppHandle, destroy: bool) -> Result<(), String> {
    let Some(window) = app.get_webview_window(ASK_WINDOW_LABEL) else {
        return Ok(());
    };
    dismiss_secondary_window(&window, destroy);
    crate::island::on_ask_closed(app);
    if !another_secondary_is_visible(app, ASK_WINDOW_LABEL) {
        if let Some(main) = app.get_webview_window("main") {
            position_main_window_left(&main);
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn open_ask_window_command(
    app: AppHandle,
    runtime: Option<String>,
) -> Result<(), String> {
    let app_for_ui = app.clone();
    run_on_main_thread(&app, move || {
        open_or_focus_ask_window(&app_for_ui, runtime.as_deref())
    })
    .await
}

#[tauri::command]
pub async fn close_ask_window_command(app: AppHandle, destroy: Option<bool>) -> Result<(), String> {
    let app_for_ui = app.clone();
    run_on_main_thread(&app, move || {
        close_ask_window(&app_for_ui, destroy.unwrap_or(false))
    })
    .await
}
