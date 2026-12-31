//! Resources and Diagnose companion windows.

use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};

use super::layout::{
    layout_main_and_diagnose_side_by_side, layout_main_and_resources_side_by_side,
    restore_standalone_home, show_secondary_window,
};
#[cfg(target_os = "macos")]
use super::main::apply_content_window_chrome;
use super::main::{dismiss_secondary_window, run_on_main_thread, with_content_chrome};
use super::{
    ASK_WINDOW_HEIGHT, ASK_WINDOW_MIN_HEIGHT, ASK_WINDOW_MIN_WIDTH, ASK_WINDOW_WIDTH,
    DIAGNOSE_WINDOW_LABEL, RESOURCES_WINDOW_LABEL,
};

fn attach_resources_window_close_behavior(window: &tauri::WebviewWindow) {
    let win = window.clone();
    let app = window.app_handle().clone();
    window.on_window_event(move |event| {
        if let WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            dismiss_secondary_window(&win, false);
            restore_standalone_home(&app, RESOURCES_WINDOW_LABEL);
        }
    });
}

fn resources_section_token(section: Option<&str>) -> String {
    match section.map(str::trim) {
        Some(
            value @ ("agents" | "skills" | "mall" | "tools" | "browser" | "catalog" | "store"
            | "mcp"),
        ) => value.to_string(),
        _ => "catalog".to_string(),
    }
}

fn resources_section_bootstrap_script(section: &str, defer_boot_scan: bool) -> String {
    let section_json = serde_json::Value::String(section.to_string()).to_string();
    let defer = if defer_boot_scan { "true" } else { "false" };
    // A later open writes the real section into sessionStorage before reload.
    // Do not let a startup fallback overwrite that stored section.
    // Hidden pre-create sets defer so the page does not probe CLIs until shown.
    format!(
        "(function(){{\
            window.__AD_DEFER_BOOT_SCAN__ = {defer};\
            var fallback = {section};\
            var stored = null;\
            try {{ stored = sessionStorage.getItem('ad.resources.pendingSection'); }} catch (e) {{}}\
            if (stored && stored.trim()) {{\
                window.__AD_RESOURCES_SECTION__ = stored.trim();\
                try {{ sessionStorage.removeItem('ad.resources.pendingSection'); }} catch (e) {{}}\
            }} else {{\
                window.__AD_RESOURCES_SECTION__ = fallback;\
            }}\
        }})();",
        defer = defer,
        section = section_json
    )
}

fn create_resources_window(
    app: &AppHandle,
    visible: bool,
    section: &str,
    defer_boot_scan: bool,
) -> Result<tauri::WebviewWindow, String> {
    let window = WebviewWindowBuilder::new(
        app,
        RESOURCES_WINDOW_LABEL,
        WebviewUrl::App("resources.html".into()),
    )
    .initialization_script(resources_section_bootstrap_script(section, defer_boot_scan))
    .title("Agent Doctor — Resources")
    .inner_size(ASK_WINDOW_WIDTH, ASK_WINDOW_HEIGHT)
    .min_inner_size(ASK_WINDOW_MIN_WIDTH, ASK_WINDOW_MIN_HEIGHT)
    .resizable(true)
    .closable(true)
    .minimizable(true)
    .visible(visible)
    .skip_taskbar(!visible);
    let window = with_content_chrome(window)
        .build()
        .map_err(|err| format!("failed to open resources window: {err}"))?;
    #[cfg(target_os = "macos")]
    {
        apply_content_window_chrome(&window);
        // The chrome above pins light; follow the shared theme if one was reported.
        crate::app_theme::apply_saved_appearance(&window);
    }
    attach_resources_window_close_behavior(&window);
    Ok(window)
}

pub(crate) fn ensure_resources_window(
    app: &AppHandle,
    section: &str,
    defer_boot_scan: bool,
) -> Result<tauri::WebviewWindow, String> {
    if let Some(existing) = app.get_webview_window(RESOURCES_WINDOW_LABEL) {
        return Ok(existing);
    }
    create_resources_window(app, false, section, defer_boot_scan)
}

fn attach_diagnose_window_close_behavior(window: &tauri::WebviewWindow) {
    let win = window.clone();
    let app = window.app_handle().clone();
    window.on_window_event(move |event| {
        if let WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            dismiss_secondary_window(&win, false);
            restore_standalone_home(&app, DIAGNOSE_WINDOW_LABEL);
        }
    });
}

fn diagnose_runtime_bootstrap_script(runtime: &str, defer_boot_scan: bool) -> String {
    let runtime_json = serde_json::Value::String(runtime.to_string()).to_string();
    let defer = if defer_boot_scan { "true" } else { "false" };
    // Do not overwrite sessionStorage: the window is pre-created at startup with a
    // default runtime, and location.reload() re-runs this script. A later open
    // writes the real runtime into sessionStorage before reload.
    format!(
        "(function(){{\
            window.__AD_DEFER_BOOT_SCAN__ = {defer};\
            var fallback = {runtime};\
            var stored = null;\
            try {{ stored = sessionStorage.getItem('ad-diagnose-runtime'); }} catch (e) {{}}\
            if (stored && stored.trim()) {{\
                window.__AD_DIAGNOSE_RUNTIME__ = stored.trim();\
            }} else {{\
                window.__AD_DIAGNOSE_RUNTIME__ = fallback;\
                try {{ sessionStorage.setItem('ad-diagnose-runtime', fallback); }} catch (e) {{}}\
            }}\
        }})();",
        defer = defer,
        runtime = runtime_json
    )
}

fn create_diagnose_window(
    app: &AppHandle,
    runtime: &str,
    visible: bool,
    defer_boot_scan: bool,
) -> Result<tauri::WebviewWindow, String> {
    let init_script = diagnose_runtime_bootstrap_script(runtime, defer_boot_scan);
    // Same soft defaults as Ask / Resources; live size follows right-dock layout.
    let window = WebviewWindowBuilder::new(
        app,
        DIAGNOSE_WINDOW_LABEL,
        WebviewUrl::App("diagnose.html".into()),
    )
    .title("Agent Doctor — Diagnose")
    .inner_size(ASK_WINDOW_WIDTH, ASK_WINDOW_HEIGHT)
    .min_inner_size(ASK_WINDOW_MIN_WIDTH, ASK_WINDOW_MIN_HEIGHT)
    .resizable(true)
    .closable(true)
    .minimizable(true)
    .visible(visible)
    .skip_taskbar(!visible)
    .initialization_script(&init_script);
    let window = with_content_chrome(window)
        .build()
        .map_err(|err| format!("failed to open diagnose window: {err}"))?;
    #[cfg(target_os = "macos")]
    apply_content_window_chrome(&window);
    attach_diagnose_window_close_behavior(&window);
    Ok(window)
}

pub(crate) fn ensure_diagnose_window(
    app: &AppHandle,
    runtime: &str,
    defer_boot_scan: bool,
) -> Result<tauri::WebviewWindow, String> {
    if let Some(existing) = app.get_webview_window(DIAGNOSE_WINDOW_LABEL) {
        return Ok(existing);
    }
    create_diagnose_window(app, runtime, false, defer_boot_scan)
}

fn apply_diagnose_runtime_in_webview(window: &tauri::WebviewWindow, runtime: &str) {
    let runtime_json = serde_json::Value::String(runtime.to_string()).to_string();
    let script = format!(
        "(function(){{\
            try {{ sessionStorage.setItem('ad-diagnose-runtime', {runtime}); }} catch (e) {{}}\
            window.__AD_DIAGNOSE_RUNTIME__ = {runtime};\
            if (typeof window.__AD_DIAGNOSE_APPLY_RUNTIME__ === 'function') {{\
                window.__AD_DIAGNOSE_APPLY_RUNTIME__({runtime});\
            }}\
        }})();",
        runtime = runtime_json
    );
    let _ = window.eval(&script);
}

pub(crate) fn open_or_focus_diagnose_window(
    app: &AppHandle,
    runtime: Option<&str>,
) -> Result<(), String> {
    let runtime = runtime
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("openclaw");

    let already_exists = app.get_webview_window(DIAGNOSE_WINDOW_LABEL).is_some();
    let window = ensure_diagnose_window(app, runtime, false)?;
    // Ask / Resources / Diagnose can stay open together.
    show_secondary_window(
        app,
        DIAGNOSE_WINDOW_LABEL,
        &window,
        layout_main_and_diagnose_side_by_side,
    );
    if already_exists {
        // Prefer soft switch; reload only if the page has not registered yet.
        // Persist to sessionStorage first so a reload cannot fall back to the
        // startup init script (always baked as the first create runtime).
        let runtime_json = serde_json::Value::String(runtime.to_string()).to_string();
        let script = format!(
            "(function(){{\
                try {{ sessionStorage.setItem('ad-diagnose-runtime', {runtime}); }} catch (e) {{}}\
                window.__AD_DIAGNOSE_RUNTIME__ = {runtime};\
                if (typeof window.__AD_DIAGNOSE_APPLY_RUNTIME__ === 'function') {{\
                    window.__AD_DIAGNOSE_APPLY_RUNTIME__({runtime});\
                }} else {{\
                    location.reload();\
                }}\
            }})();",
            runtime = runtime_json
        );
        let _ = window.eval(&script);
    } else {
        apply_diagnose_runtime_in_webview(&window, runtime);
        let payload = serde_json::json!({ "runtime": runtime });
        let _ = window.emit("diagnose-window-focus", &payload);
        let _ = app.emit("diagnose-window-focus", &payload);
    }
    // Pre-created hidden windows skip the boot scan. Ask them to scan once shown.
    let _ = window
        .eval("window.__AD_DIAGNOSE_ENSURE_LOADED__ && window.__AD_DIAGNOSE_ENSURE_LOADED__()");

    Ok(())
}

pub(crate) fn close_diagnose_window(app: &AppHandle, destroy: bool) -> Result<(), String> {
    let Some(window) = app.get_webview_window(DIAGNOSE_WINDOW_LABEL) else {
        return Ok(());
    };
    dismiss_secondary_window(&window, destroy);
    Ok(())
}

pub(crate) fn open_or_focus_resources_window(
    app: &AppHandle,
    section: Option<&str>,
) -> Result<(), String> {
    let section = resources_section_token(section);
    let already_exists = app.get_webview_window(RESOURCES_WINDOW_LABEL).is_some();
    let window = ensure_resources_window(app, &section, false)?;
    // Ask / Resources / Diagnose can stay open together.
    show_secondary_window(
        app,
        RESOURCES_WINDOW_LABEL,
        &window,
        layout_main_and_resources_side_by_side,
    );
    if already_exists {
        let section_json = serde_json::Value::String(section.clone()).to_string();
        let script = format!(
            "(function(){{\
                try {{ sessionStorage.setItem('ad.resources.pendingSection', {section}); }} catch (e) {{}}\
                window.__AD_RESOURCES_SECTION__ = {section};\
                if (typeof window.__AD_RESOURCES_APPLY_SECTION__ === 'function') {{\
                    window.__AD_RESOURCES_APPLY_SECTION__({section});\
                }} else {{\
                    location.reload();\
                }}\
            }})();",
            section = section_json
        );
        let _ = window.eval(&script);
    }
    let _ = window.emit(
        "resources-window-focus",
        serde_json::json!({ "section": section }),
    );
    Ok(())
}

pub(crate) fn close_resources_window(app: &AppHandle, destroy: bool) -> Result<(), String> {
    let Some(window) = app.get_webview_window(RESOURCES_WINDOW_LABEL) else {
        return Ok(());
    };
    dismiss_secondary_window(&window, destroy);
    Ok(())
}

#[tauri::command]
pub async fn open_resources_window_command(
    app: AppHandle,
    section: Option<String>,
) -> Result<(), String> {
    let app_for_ui = app.clone();
    run_on_main_thread(&app, move || {
        open_or_focus_resources_window(&app_for_ui, section.as_deref())
    })
    .await
}

#[tauri::command]
pub async fn close_resources_window_command(
    app: AppHandle,
    destroy: Option<bool>,
) -> Result<(), String> {
    let app_for_ui = app.clone();
    run_on_main_thread(&app, move || {
        close_resources_window(&app_for_ui, destroy.unwrap_or(false))
    })
    .await
}

#[tauri::command]
pub async fn open_diagnose_window_command(
    app: AppHandle,
    runtime: Option<String>,
) -> Result<(), String> {
    let app_for_ui = app.clone();
    run_on_main_thread(&app, move || {
        open_or_focus_diagnose_window(&app_for_ui, runtime.as_deref())
    })
    .await
}

#[tauri::command]
pub async fn close_diagnose_window_command(
    app: AppHandle,
    destroy: Option<bool>,
) -> Result<(), String> {
    let app_for_ui = app.clone();
    run_on_main_thread(&app, move || {
        close_diagnose_window(&app_for_ui, destroy.unwrap_or(false))
    })
    .await
}
