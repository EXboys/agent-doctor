//! Monitor work areas and placement and sizing of the desktop windows.

use serde::Serialize;
use tauri::{AppHandle, LogicalPosition, LogicalSize, Manager};

use super::main::run_on_main_thread;
use super::{
    ASK_WINDOW_LABEL, ASK_WINDOW_MARGIN, ASK_WINDOW_MIN_HEIGHT, ASK_WINDOW_MIN_WIDTH,
    CLUSTER_BOARD_WINDOW_LABEL, DIAGNOSE_WINDOW_LABEL, LLAMA_BOARD_WINDOW_LABEL,
    MAIN_WINDOW_HEIGHT, MAIN_WINDOW_MARGIN, MAIN_WINDOW_MIN_HEIGHT, MAIN_WINDOW_MIN_WIDTH,
    RESOURCES_WINDOW_LABEL,
};

/// Kept so the old design-height cap stays covered by a unit test.
/// Live layout uses [`docked_inner_height`] and fills the work area.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn fit_main_inner_height(work_h: f64, limit_to_design: bool) -> f64 {
    let available = (work_h - MAIN_WINDOW_MARGIN * 2.0).max(MAIN_WINDOW_MIN_HEIGHT);
    if limit_to_design {
        // Do not apply a second fraction. 72% of a scaled 1080p work area is
        // shorter than the agent home, so the main page had to scroll.
        available.min(MAIN_WINDOW_HEIGHT)
    } else {
        available
    }
}

/// Windows first open already fills the work area. A vertical margin only
/// appeared after Ask opened, so the home looked shorter. Mac keeps the inset.
fn vertical_inset() -> f64 {
    #[cfg(target_os = "windows")]
    {
        0.0
    }
    #[cfg(not(target_os = "windows"))]
    {
        MAIN_WINDOW_MARGIN
    }
}

/// Outer height shared by the home and the window beside it.
pub(crate) fn docked_outer_height(work_h: f64) -> f64 {
    (work_h - vertical_inset() * 2.0).max(MAIN_WINDOW_MIN_HEIGHT)
}

/// `set_size` is the webview. Subtract only this window's title bar so both
/// outer edges land on `docked_outer_height`.
pub(super) fn docked_inner_height(work_h: f64, decoration_h: f64, min_inner: f64) -> f64 {
    (docked_outer_height(work_h) - decoration_h.max(0.0)).max(min_inner)
}

pub(super) fn monitor_work_area(
    window: &tauri::WebviewWindow,
) -> Option<(f64, f64, f64, f64, f64)> {
    let monitor = window
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| window.primary_monitor().ok().flatten())?;
    let scale = monitor.scale_factor();
    let work = monitor.work_area();
    let work_x = work.position.x as f64 / scale;
    let work_y = work.position.y as f64 / scale;
    let work_w = work.size.width as f64 / scale;
    let work_h = work.size.height as f64 / scale;
    Some((work_x, work_y, work_w, work_h, scale))
}

fn window_decoration_height(window: &tauri::WebviewWindow, scale: f64) -> f64 {
    let Ok(outer) = window.outer_size() else {
        return 0.0;
    };
    let Ok(inner) = window.inner_size() else {
        return 0.0;
    };
    ((outer.height as f64 - inner.height as f64) / scale).max(0.0)
}

fn window_decoration_width(window: &tauri::WebviewWindow, scale: f64) -> f64 {
    let Ok(outer) = window.outer_size() else {
        return 0.0;
    };
    let Ok(inner) = window.inner_size() else {
        return 0.0;
    };
    ((outer.width as f64 - inner.width as f64) / scale).max(0.0)
}

// The home window keeps one height whether it stands alone or is docked
// beside Ask. Fitting a standalone home to its content made the window jump
// taller the moment Ask opened; the page fills the work area on every OS now.

/// Dock main (left) + secondary (right: Ask / Resources / Diagnose).
/// Windows stays the first-open height. Mac keeps its top and bottom inset.
fn layout_main_and_secondary_side_by_side(app: &AppHandle, secondary_label: &str) {
    let Some(main) = app.get_webview_window("main") else {
        return;
    };
    let Some(secondary) = app.get_webview_window(secondary_label) else {
        return;
    };
    let Some((work_x, work_y, work_w, work_h, scale)) = monitor_work_area(&main) else {
        return;
    };
    let gap = ASK_WINDOW_MARGIN;
    let y = work_y + vertical_inset();
    let (current_main_w, _) =
        main_window_logical_size(&main).unwrap_or((420.0, MAIN_WINDOW_HEIGHT));
    let main_outer_w = current_main_w.clamp(
        MAIN_WINDOW_MIN_WIDTH,
        (work_w * 0.38).clamp(MAIN_WINDOW_MIN_WIDTH, 480.0),
    );

    let secondary_deco_w = window_decoration_width(&secondary, scale);
    let secondary_deco_h = window_decoration_height(&secondary, scale);
    let main_deco_h = window_decoration_height(&main, scale);
    let main_h = docked_inner_height(work_h, main_deco_h, MAIN_WINDOW_MIN_HEIGHT);
    let room = work_w - MAIN_WINDOW_MARGIN * 2.0 - gap - main_outer_w;
    let max_outer_w = (work_w - MAIN_WINDOW_MARGIN * 2.0).max(360.0);
    // A 720-wide window beside the main window runs off a narrow Windows screen
    // and looks like the click did nothing. Shrink to the work area instead.
    let secondary_outer_w = if room >= ASK_WINDOW_MIN_WIDTH {
        room.min(max_outer_w)
    } else {
        room.max(360.0).min(max_outer_w)
    };
    let secondary_inner_w = (secondary_outer_w - secondary_deco_w).max(360.0);
    let secondary_inner_h = docked_inner_height(work_h, secondary_deco_h, ASK_WINDOW_MIN_HEIGHT);
    if !main.is_visible().unwrap_or(false) {
        crate::dock::place_secondary_beside_dock(&secondary);
        return;
    }
    let main_x = work_x + MAIN_WINDOW_MARGIN;
    let secondary_x = (main_x + main_outer_w + gap)
        .min(work_x + work_w - MAIN_WINDOW_MARGIN - secondary_outer_w)
        .max(work_x + MAIN_WINDOW_MARGIN);
    if secondary_inner_w < ASK_WINDOW_MIN_WIDTH {
        let _ = secondary.set_min_size(Some(LogicalSize::new(
            secondary_inner_w,
            ASK_WINDOW_MIN_HEIGHT,
        )));
    }
    crate::dock_main_autofold::relocating(main_x, y);
    let _ = main.set_size(LogicalSize::new(main_outer_w, main_h));
    let _ = main.set_position(LogicalPosition::new(main_x, y));
    let _ = secondary.set_size(LogicalSize::new(secondary_inner_w, secondary_inner_h));
    let _ = secondary.set_position(LogicalPosition::new(secondary_x, y));
}

pub(crate) fn layout_main_and_ask_side_by_side(app: &AppHandle) {
    layout_main_and_secondary_side_by_side(app, ASK_WINDOW_LABEL);
}

pub(crate) fn layout_main_and_resources_side_by_side(app: &AppHandle) {
    layout_main_and_secondary_side_by_side(app, RESOURCES_WINDOW_LABEL);
}

pub(crate) fn layout_main_and_diagnose_side_by_side(app: &AppHandle) {
    layout_main_and_secondary_side_by_side(app, DIAGNOSE_WINDOW_LABEL);
}

pub(crate) fn layout_main_and_cluster_board_side_by_side(app: &AppHandle) {
    layout_main_and_secondary_side_by_side(app, CLUSTER_BOARD_WINDOW_LABEL);
}

pub(crate) fn layout_main_and_llama_board_side_by_side(app: &AppHandle) {
    layout_main_and_secondary_side_by_side(app, LLAMA_BOARD_WINDOW_LABEL);
}

pub(super) fn secondary_is_visible(app: &AppHandle, label: &str) -> bool {
    app.get_webview_window(label)
        .and_then(|window| window.is_visible().ok())
        .unwrap_or(false)
}

pub(super) fn another_secondary_is_visible(app: &AppHandle, except: &str) -> bool {
    [
        ASK_WINDOW_LABEL,
        RESOURCES_WINDOW_LABEL,
        DIAGNOSE_WINDOW_LABEL,
        CLUSTER_BOARD_WINDOW_LABEL,
        LLAMA_BOARD_WINDOW_LABEL,
    ]
    .into_iter()
    .any(|label| label != except && secondary_is_visible(app, label))
}

/// The home window stands alone again once the window beside it is closed.
///
/// Windows lets the home window take the whole work area, so a home window
/// that keeps the shared height ends in a blank gap under a short page. Put
/// it back and let the page fit its content again.
pub(super) fn restore_standalone_home(app: &AppHandle, closed_label: &str) {
    if !cfg!(target_os = "windows") {
        return;
    }
    if another_secondary_is_visible(app, closed_label) {
        return;
    }
    if let Some(main) = app.get_webview_window("main") {
        position_main_window_left(&main);
    }
}

/// When Ask / Resources / Diagnose already share the screen, open the next one
/// slightly offset so it stays visible instead of replacing the others.
fn place_secondary_cascaded(app: &AppHandle, window: &tauri::WebviewWindow) {
    let Some(main) = app.get_webview_window("main") else {
        return;
    };
    let Some((work_x, work_y, work_w, work_h, scale)) = monitor_work_area(&main) else {
        return;
    };
    let deco_w = window_decoration_width(window, scale);
    let deco_h = window_decoration_height(window, scale);
    let (main_w, _) = main_window_logical_size(&main).unwrap_or((420.0, 720.0));
    let gap = ASK_WINDOW_MARGIN;
    let open_count = [
        ASK_WINDOW_LABEL,
        RESOURCES_WINDOW_LABEL,
        DIAGNOSE_WINDOW_LABEL,
        CLUSTER_BOARD_WINDOW_LABEL,
        LLAMA_BOARD_WINDOW_LABEL,
    ]
    .into_iter()
    .filter(|label| secondary_is_visible(app, label))
    .count()
    .saturating_sub(1);
    let step = 36.0 * open_count as f64;
    let outer_w = ((work_w - MAIN_WINDOW_MARGIN * 2.0 - gap - main_w) * 0.92)
        .max(ASK_WINDOW_MIN_WIDTH)
        .min(work_w - MAIN_WINDOW_MARGIN * 2.0);
    let outer_h = ((work_h - MAIN_WINDOW_MARGIN * 2.0) * 0.88).max(ASK_WINDOW_MIN_HEIGHT);
    let inner_w = (outer_w - deco_w).max(ASK_WINDOW_MIN_WIDTH);
    let inner_h = (outer_h - deco_h).max(ASK_WINDOW_MIN_HEIGHT);
    let x = (work_x + MAIN_WINDOW_MARGIN + main_w + gap + step)
        .min(work_x + work_w - MAIN_WINDOW_MARGIN - outer_w);
    let y =
        (work_y + MAIN_WINDOW_MARGIN + step).min(work_y + work_h - MAIN_WINDOW_MARGIN - outer_h);
    let _ = window.set_size(LogicalSize::new(inner_w, inner_h));
    let _ = window.set_position(LogicalPosition::new(x, y));
}

pub(super) fn show_secondary_window(
    app: &AppHandle,
    label: &str,
    window: &tauri::WebviewWindow,
    dock: fn(&AppHandle),
) {
    let was_visible = window.is_visible().unwrap_or(false);
    if let Some(main) = app.get_webview_window("main") {
        if main.is_visible().unwrap_or(false) {
            let _ = main.unminimize();
        }
    }
    let _ = window.set_skip_taskbar(false);
    let _ = window.unminimize();
    crate::dock::show_window(window);
    if !was_visible {
        if label == ASK_WINDOW_LABEL && crate::ask_place::ask_place_restored() {
            // The last rectangle is already on the window. Docking would overwrite it.
        } else if another_secondary_is_visible(app, label) {
            place_secondary_cascaded(app, window);
        } else if label == ASK_WINDOW_LABEL
            && !secondary_is_visible(app, "main")
            && crate::ask_place::uses_adaptive_size(window)
        {
            // Keep the screen-adaptive default outside the shared side-by-side layout.
            crate::ask_place::place_ask_half_screen(window);
        } else {
            dock(app);
            // Second pass after chrome metrics are valid.
            dock(app);
        }
    }
    let _ = window.set_focus();
    // A new WebView2 window often stays behind the main window, so the click
    // looks like it did nothing.
    #[cfg(target_os = "windows")]
    {
        let _ = window.set_always_on_top(true);
        let _ = window.set_always_on_top(false);
    }
}

pub(super) fn position_main_window_left(window: &tauri::WebviewWindow) {
    let Some((work_x, work_y, work_w, work_h, scale)) = monitor_work_area(window) else {
        return;
    };
    let (current_w, _) = main_window_logical_size(window).unwrap_or((420.0, MAIN_WINDOW_HEIGHT));
    let width = current_w.clamp(
        MAIN_WINDOW_MIN_WIDTH,
        (work_w * 0.38).clamp(MAIN_WINDOW_MIN_WIDTH, 480.0),
    );
    let decoration_h = window_decoration_height(window, scale);
    let height = docked_inner_height(work_h, decoration_h, MAIN_WINDOW_MIN_HEIGHT);
    let x = work_x + MAIN_WINDOW_MARGIN;
    let y = work_y + vertical_inset();
    crate::dock_main_autofold::relocating(x, y);
    let _ = window.set_size(LogicalSize::new(width, height));
    let _ = window.set_position(LogicalPosition::new(x, y));
    // Show the window at its final frame instead of the create-time size.
    #[cfg(target_os = "macos")]
    crate::dock_anchor::sync_main_frame(
        window,
        x,
        y,
        width + window_decoration_width(window, scale),
        height + decoration_h,
    );
}

/// The outer height requested for the toolbox, independent of a pending resize.
pub(crate) fn docked_main_outer_height(window: &tauri::WebviewWindow, work_h: f64) -> f64 {
    let scale = window
        .scale_factor()
        .ok()
        .filter(|scale| *scale > 0.0)
        .unwrap_or(1.0);
    let decoration_h = window_decoration_height(window, scale);
    docked_inner_height(work_h, decoration_h, MAIN_WINDOW_MIN_HEIGHT) + decoration_h
}

#[derive(Debug, Serialize)]
pub struct WindowSizeReport {
    width: f64,
    height: f64,
}

pub(super) fn main_window_logical_size(
    window: &tauri::WebviewWindow,
) -> Result<(f64, f64), String> {
    let scale = window.scale_factor().map_err(|error| error.to_string())?;
    let inner = window.inner_size().map_err(|error| error.to_string())?;
    Ok((inner.width as f64 / scale, inner.height as f64 / scale))
}

/// Resize the main window; omit width/height to only report the current size.
/// Clamps to the monitor work area and shifts left if expanding would overflow.
#[tauri::command]
pub async fn resize_main_window_command(
    app: AppHandle,
    width: Option<f64>,
    height: Option<f64>,
) -> Result<WindowSizeReport, String> {
    let app_for_ui = app.clone();
    run_on_main_thread(&app, move || resize_main_window(&app_for_ui, width, height)).await
}

fn resize_main_window(
    app: &AppHandle,
    width: Option<f64>,
    height: Option<f64>,
) -> Result<WindowSizeReport, String> {
    let window = app
        .get_webview_window("main")
        .ok_or_else(|| "main window missing".to_string())?;
    let (current_w, current_h) = main_window_logical_size(&window)?;
    if width.is_none() && height.is_none() {
        return Ok(WindowSizeReport {
            width: current_w,
            height: current_h,
        });
    }

    let monitor = window
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| window.primary_monitor().ok().flatten());
    let (max_w, max_h, work_x, work_y, work_w, work_h, scale) = if let Some(monitor) = monitor {
        let scale = monitor.scale_factor();
        let work = monitor.work_area();
        let work_x = work.position.x as f64 / scale;
        let work_y = work.position.y as f64 / scale;
        let work_w = work.size.width as f64 / scale;
        let work_h = work.size.height as f64 / scale;
        (
            (work_w - MAIN_WINDOW_MARGIN * 2.0).max(MAIN_WINDOW_MIN_WIDTH),
            (work_h - MAIN_WINDOW_MARGIN * 2.0).max(MAIN_WINDOW_MIN_HEIGHT),
            work_x,
            work_y,
            work_w,
            work_h,
            scale,
        )
    } else {
        (
            1600.0,
            1200.0,
            0.0,
            0.0,
            1600.0,
            1200.0,
            window.scale_factor().unwrap_or(1.0),
        )
    };

    let new_w = width
        .unwrap_or(current_w)
        .clamp(MAIN_WINDOW_MIN_WIDTH, max_w.min(900.0));
    let new_h = height
        .unwrap_or(current_h)
        .clamp(MAIN_WINDOW_MIN_HEIGHT, max_h);

    window
        .set_size(LogicalSize::new(new_w, new_h))
        .map_err(|error| error.to_string())?;

    if let Ok(pos) = window.outer_position() {
        let x = pos.x as f64 / scale;
        let y = pos.y as f64 / scale;
        let mut nx = x;
        let mut ny = y;
        if x + new_w > work_x + work_w - MAIN_WINDOW_MARGIN {
            nx = (work_x + work_w - MAIN_WINDOW_MARGIN - new_w).max(work_x + MAIN_WINDOW_MARGIN);
        }
        if y + new_h > work_y + work_h - MAIN_WINDOW_MARGIN {
            ny = (work_y + work_h - MAIN_WINDOW_MARGIN - new_h).max(work_y + MAIN_WINDOW_MARGIN);
        }
        if (nx - x).abs() > 0.5 || (ny - y).abs() > 0.5 {
            crate::dock_main_autofold::relocating(nx, ny);
            let _ = window.set_position(LogicalPosition::new(nx, ny));
        }
    }

    let (final_w, final_h) = main_window_logical_size(&window).unwrap_or((new_w, new_h));
    Ok(WindowSizeReport {
        width: final_w,
        height: final_h,
    })
}
