//! Side vertical capsule HUD ("dock") — the lightweight always-available entry
//! point for Agent Doctor. Shows AI runtime status rings and a bottom toggle
//! for the full toolbox (`main`) window.

use std::path::PathBuf;
use tauri::{
    AppHandle, LogicalPosition, LogicalSize, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent,
};

#[path = "dock_windows.rs"]
mod control;
pub(crate) use control::{
    ask_focus_changed, close_main, close_main_event, hide_ask_window, main_shown, on_exit,
    open_ask_for_handoff, publish_companion_state, record_ask_runtime, show_window,
};

pub(crate) const DOCK_WINDOW_LABEL: &str = "dock";
const DOCK_WIDTH: f64 = 72.0;
const DOCK_DEFAULT_HEIGHT: f64 = 320.0;
const DOCK_MIN_HEIGHT: f64 = 96.0;
const DOCK_MAX_HEIGHT: f64 = 600.0;
const DOCK_EDGE_MARGIN: f64 = 10.0;

fn dock_place_path(app: &AppHandle) -> Option<PathBuf> {
    app.path()
        .app_config_dir()
        .ok()
        .map(|dir| dir.join("dock-place"))
}

fn dock_startup_ready_path(app: &AppHandle) -> Option<PathBuf> {
    app.path()
        .app_config_dir()
        .ok()
        .map(|dir| dir.join("dock-startup-ready"))
}

pub(crate) fn parse_dock_place(raw: &str) -> Option<(f64, f64)> {
    let mut parts = raw.trim().split(',');
    let x: f64 = parts.next()?.trim().parse().ok()?;
    let y: f64 = parts.next()?.trim().parse().ok()?;
    if x.is_finite() && y.is_finite() {
        Some((x, y))
    } else {
        None
    }
}

pub(crate) fn format_dock_place(x: f64, y: f64) -> String {
    format!("{:.1},{:.1}", x, y)
}

fn read_dock_place(app: &AppHandle) -> Option<(f64, f64)> {
    let raw = std::fs::read_to_string(dock_place_path(app)?).ok()?;
    parse_dock_place(&raw)
}

fn write_dock_place(app: &AppHandle, x: f64, y: f64) {
    let Some(path) = dock_place_path(app) else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, format_dock_place(x, y));
}

pub(crate) fn mark_startup_ready(app: &AppHandle) {
    let Some(path) = dock_startup_ready_path(app) else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, "1");
}

/// Returning users (who already completed first-run or already have saved
/// workspaces/mode/prefs) start directly into the lightweight side capsule.
/// Brand-new installs still open `main` for the 30-second first-run guide.
pub(crate) fn should_start_with_dock(app: &AppHandle) -> bool {
    if let Some(path) = dock_startup_ready_path(app) {
        if path.exists() {
            return true;
        }
    }
    if let Ok(dir) = app.path().app_config_dir() {
        if dir.join("island-hide").exists()
            || dir.join("island-enabled").exists()
            || dir.join("dock-place").exists()
        {
            return true;
        }
    }
    if let Ok(mode) = agent_doctor_core::load_mode_status() {
        if matches!(mode.mode.as_str(), "personal" | "team") {
            return true;
        }
    }
    if let Ok(ws) = agent_doctor_core::load_workspaces() {
        if !ws.workspaces.is_empty() {
            return true;
        }
    }
    false
}

pub(crate) fn clamp_dock_height(height: f64) -> f64 {
    if !height.is_finite() {
        return DOCK_DEFAULT_HEIGHT;
    }
    height.clamp(DOCK_MIN_HEIGHT, DOCK_MAX_HEIGHT)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn clamp_dock_position(
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    work_x: f64,
    work_y: f64,
    work_w: f64,
    work_h: f64,
) -> (f64, f64) {
    let min_x = work_x + DOCK_EDGE_MARGIN;
    let max_x = (work_x + work_w - width - DOCK_EDGE_MARGIN).max(min_x);
    let min_y = work_y + DOCK_EDGE_MARGIN;
    let max_y = (work_y + work_h - height - DOCK_EDGE_MARGIN).max(min_y);
    (x.clamp(min_x, max_x), y.clamp(min_y, max_y))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn snap_to_nearest_edge(
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    work_x: f64,
    work_y: f64,
    work_w: f64,
    work_h: f64,
) -> (f64, f64) {
    let center = x + width * 0.5;
    let mid = work_x + work_w * 0.5;
    let target_x = if center <= mid {
        work_x + DOCK_EDGE_MARGIN
    } else {
        work_x + work_w - width - DOCK_EDGE_MARGIN
    };
    clamp_dock_position(target_x, y, width, height, work_x, work_y, work_w, work_h)
}

fn monitor_work_area(window: &tauri::WebviewWindow) -> Option<(f64, f64, f64, f64, f64)> {
    let monitor = window
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| window.primary_monitor().ok().flatten())?;
    let scale = monitor.scale_factor();
    let work = monitor.work_area();
    Some((
        work.position.x as f64 / scale,
        work.position.y as f64 / scale,
        work.size.width as f64 / scale,
        work.size.height as f64 / scale,
        scale,
    ))
}

fn place_dock_window(app: &AppHandle, window: &tauri::WebviewWindow, height: f64) {
    let Some((work_x, work_y, work_w, work_h, _scale)) = monitor_work_area(window) else {
        return;
    };
    let (raw_x, raw_y) = read_dock_place(app)
        .unwrap_or((work_x + DOCK_EDGE_MARGIN, work_y + (work_h - height) * 0.5));
    let (x, y) = clamp_dock_position(
        raw_x, raw_y, DOCK_WIDTH, height, work_x, work_y, work_w, work_h,
    );
    let _ = window.set_position(LogicalPosition::new(x, y));
}

pub(crate) fn ensure_dock_window(app: &AppHandle) -> Result<tauri::WebviewWindow, String> {
    if let Some(window) = app.get_webview_window(DOCK_WINDOW_LABEL) {
        return Ok(window);
    }
    let builder =
        WebviewWindowBuilder::new(app, DOCK_WINDOW_LABEL, WebviewUrl::App("dock.html".into()))
            .title("Agent Doctor Dock")
            .inner_size(DOCK_WIDTH, DOCK_DEFAULT_HEIGHT)
            .decorations(false)
            .transparent(true)
            .shadow(false)
            .focused(false)
            .accept_first_mouse(true)
            .background_color(tauri::webview::Color(0, 0, 0, 0))
            .resizable(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .visible(false);

    let window = builder
        .build()
        .map_err(|err| format!("failed to create dock window: {err}"))?;

    #[cfg(target_os = "macos")]
    {
        let _ = window.set_visible_on_all_workspaces(true);
    }
    control::clear_native(&window);
    control::listen_runtime(app);
    control::watch(app);

    place_dock_window(app, &window, DOCK_DEFAULT_HEIGHT);

    let win_close = window.clone();
    let app_move = app.clone();
    let win_move = window.clone();
    window.on_window_event(move |event| match event {
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            let _ = win_close.hide();
        }
        WindowEvent::Focused(_) => control::dock_event(&app_move, event),
        WindowEvent::Moved(pos) => {
            // Dragging persists once, after the release snap.
            if crate::dock_drag::is_dragging() {
                return;
            }
            if let Ok(scale) = win_move.scale_factor() {
                if scale > 0.0 {
                    write_dock_place(&app_move, pos.x as f64 / scale, pos.y as f64 / scale);
                }
            }
        }
        _ => {}
    });

    Ok(window)
}

pub(crate) fn show_dock_window(app: &AppHandle) {
    if !control::can_show_dock(app) {
        return;
    }
    if let Ok(window) = ensure_dock_window(app) {
        control::clear_native(&window);
        let _ = window.unminimize();
        let _ = window.show();
    }
}

pub(crate) fn place_secondary_beside_dock(secondary: &tauri::WebviewWindow) {
    let Some((work_x, work_y, work_w, work_h, scale)) = monitor_work_area(secondary) else {
        return;
    };
    let (deco_w, deco_h) = match (secondary.outer_size(), secondary.inner_size()) {
        (Ok(o), Ok(i)) => (
            ((o.width as f64 - i.width as f64) / scale).max(0.0),
            ((o.height as f64 - i.height as f64) / scale).max(0.0),
        ),
        _ => (0.0, 0.0),
    };
    let max_outer_w = (work_w - 32.0).max(360.0);
    let outer_w = (work_w - 108.0).min(max_outer_w).max(620.0);
    let inner_w = (outer_w - deco_w).max(360.0);
    let inner_h = (work_h - 32.0 - deco_h).max(520.0);
    let x = (work_x + 92.0)
        .min(work_x + work_w - 16.0 - outer_w)
        .max(work_x + 16.0);
    let _ = secondary.set_size(LogicalSize::new(inner_w, inner_h));
    let _ = secondary.set_position(LogicalPosition::new(x, work_y + 16.0));
}

pub(crate) fn show_startup_window(app: &AppHandle) {
    // Listen before Ask is pre-created, even when the app starts in the toolbox.
    control::listen_runtime(app);
    control::watch(app);
    if should_start_with_dock(app) {
        show_dock_window(app);
    } else {
        crate::windows::show_main_window(app);
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.set_focus();
        }
    }
}

pub(crate) fn toggle_dock_window(app: &AppHandle) {
    if control::toggle_from_tray(app) {
        return;
    }
    if let Some(window) = app.get_webview_window(DOCK_WINDOW_LABEL) {
        if window.is_visible().unwrap_or(false) {
            let _ = window.hide();
            return;
        }
    }
    show_dock_window(app);
}

#[tauri::command]
pub async fn dock_toggle_command(app: AppHandle) -> Result<bool, String> {
    let app_for_ui = app.clone();
    crate::windows::run_on_main_thread(&app, move || {
        toggle_dock_window(&app_for_ui);
        let visible = app_for_ui
            .get_webview_window(DOCK_WINDOW_LABEL)
            .and_then(|w| w.is_visible().ok())
            .unwrap_or(false);
        Ok(visible)
    })
    .await
}

#[tauri::command]
pub async fn dock_toggle_main_command(app: AppHandle) -> Result<bool, String> {
    let app_for_ui = app.clone();
    crate::windows::run_on_main_thread(&app, move || {
        if control::main_open(&app_for_ui) {
            if let Some(main) = app_for_ui.get_webview_window("main") {
                crate::dock_anchor::AnchorTarget::Main.close(&main);
                return Ok(false);
            }
        }
        crate::dock_anchor::AnchorTarget::Main.prepare(&app_for_ui);
        #[cfg(not(target_os = "macos"))]
        crate::dock_anchor::defer_main_show_for_overlay(true);
        crate::windows::show_main_window(&app_for_ui);
        #[cfg(not(target_os = "macos"))]
        crate::dock_anchor::defer_main_show_for_overlay(false);
        let side = crate::dock_anchor::AnchorTarget::Main.place(&app_for_ui);
        crate::dock_main_autofold::arm(&app_for_ui);
        crate::dock_anchor::AnchorTarget::Main.unfold(&app_for_ui, side);
        Ok(true)
    })
    .await
}

#[tauri::command]
pub async fn dock_companion_state_command(
    app: AppHandle,
) -> Result<control::DockCompanionState, String> {
    let app_for_ui = app.clone();
    crate::windows::run_on_main_thread(&app, move || Ok(control::snapshot(&app_for_ui))).await
}

#[tauri::command]
pub async fn dock_open_ask_command(app: AppHandle, runtime: Option<String>) -> Result<(), String> {
    let app_for_ui = app.clone();
    crate::windows::run_on_main_thread(&app, move || {
        control::toggle_ask(&app_for_ui, runtime.as_deref())
    })
    .await
}

#[tauri::command]
pub async fn dock_resize_command(app: AppHandle, height: f64) -> Result<(), String> {
    let app_for_ui = app.clone();
    let clamped = clamp_dock_height(height);
    crate::windows::run_on_main_thread(&app, move || {
        let Some(window) = app_for_ui.get_webview_window(DOCK_WINDOW_LABEL) else {
            return Ok(());
        };
        let _ = window.set_size(LogicalSize::new(DOCK_WIDTH, clamped));
        // While the capsule is being dragged the pointer owns its position.
        if crate::dock_drag::is_dragging() {
            return Ok(());
        }
        if let Some((work_x, work_y, work_w, work_h, scale)) = monitor_work_area(&window) {
            if let Ok(pos) = window.outer_position() {
                let (x, y) = clamp_dock_position(
                    pos.x as f64 / scale,
                    pos.y as f64 / scale,
                    DOCK_WIDTH,
                    clamped,
                    work_x,
                    work_y,
                    work_w,
                    work_h,
                );
                let _ = window.set_position(LogicalPosition::new(x, y));
            }
        }
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn dock_snap_edge_command(app: AppHandle) -> Result<(), String> {
    let app_for_ui = app.clone();
    crate::windows::run_on_main_thread(&app, move || {
        let Some(window) = app_for_ui.get_webview_window(DOCK_WINDOW_LABEL) else {
            crate::dock_drag::finish_drag();
            return Ok(());
        };
        let Some((work_x, work_y, work_w, work_h, scale)) = monitor_work_area(&window) else {
            crate::dock_drag::finish_drag();
            return Ok(());
        };
        let Ok(pos) = window.outer_position() else {
            crate::dock_drag::finish_drag();
            return Ok(());
        };
        let height = window
            .inner_size()
            .map(|s| s.height as f64 / scale)
            .unwrap_or(DOCK_DEFAULT_HEIGHT);
        let (x, y) = snap_to_nearest_edge(
            pos.x as f64 / scale,
            pos.y as f64 / scale,
            DOCK_WIDTH,
            height,
            work_x,
            work_y,
            work_w,
            work_h,
        );
        let _ = window.set_position(LogicalPosition::new(x, y));
        write_dock_place(&app_for_ui, x, y);
        crate::dock_drag::finish_drag();
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn mark_first_run_done_command(app: AppHandle) -> Result<(), String> {
    mark_startup_ready(&app);
    let app_for_ui = app.clone();
    crate::windows::run_on_main_thread(&app, move || {
        show_dock_window(&app_for_ui);
        Ok(())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn place_roundtrip_and_invalid() {
        assert_eq!(parse_dock_place("12.5, 240.0"), Some((12.5, 240.0)));
        assert_eq!(
            parse_dock_place(&format_dock_place(10.0, 300.5)),
            Some((10.0, 300.5))
        );
        assert_eq!(parse_dock_place("bad"), None);
        assert_eq!(parse_dock_place("NaN,10"), None);
    }

    #[test]
    fn height_and_position_clamp() {
        assert_eq!(clamp_dock_height(50.0), DOCK_MIN_HEIGHT);
        assert_eq!(clamp_dock_height(104.0), 104.0);
        assert_eq!(clamp_dock_height(999.0), DOCK_MAX_HEIGHT);
        assert_eq!(clamp_dock_height(f64::NAN), DOCK_DEFAULT_HEIGHT);
        let (x, y) = clamp_dock_position(-50.0, 900.0, 72.0, 300.0, 0.0, 25.0, 1440.0, 875.0);
        assert_eq!(x, DOCK_EDGE_MARGIN);
        assert_eq!(y, 25.0 + 875.0 - 300.0 - DOCK_EDGE_MARGIN);
    }

    #[test]
    fn snap_picks_nearest_horizontal_edge() {
        let (lx, _) = snap_to_nearest_edge(200.0, 200.0, 72.0, 300.0, 0.0, 0.0, 1440.0, 900.0);
        assert_eq!(lx, DOCK_EDGE_MARGIN);
        let (rx, _) = snap_to_nearest_edge(1100.0, 200.0, 72.0, 300.0, 0.0, 0.0, 1440.0, 900.0);
        assert_eq!(rx, 1440.0 - 72.0 - DOCK_EDGE_MARGIN);
    }
}
