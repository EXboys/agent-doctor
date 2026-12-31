//! Places the toolbox beside the side capsule so it unfolds from the dock.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tauri::{AppHandle, Emitter, LogicalPosition, Manager};

const ANCHOR_GAP: f64 = 12.0;
const FOLD_MS: u64 = 180;
static CLOSE_GEN: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug)]
pub(crate) struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Returns the toolbox origin and whether the dock sits on the left half.
#[allow(clippy::too_many_arguments)]
pub(crate) fn anchor_toolbox_beside_dock(
    dock: Rect,
    toolbox_w: f64,
    toolbox_h: f64,
    work: Rect,
) -> (f64, f64, bool) {
    let dock_on_left = dock.x + dock.w * 0.5 <= work.x + work.w * 0.5;
    let x = if dock_on_left {
        dock.x + dock.w + ANCHOR_GAP
    } else {
        dock.x - ANCHOR_GAP - toolbox_w
    };
    let y = dock.y + dock.h * 0.5 - toolbox_h * 0.5;
    let min_x = work.x + ANCHOR_GAP;
    let max_x = (work.x + work.w - toolbox_w - ANCHOR_GAP).max(min_x);
    let min_y = work.y + ANCHOR_GAP;
    let max_y = (work.y + work.h - toolbox_h - ANCHOR_GAP).max(min_y);
    (x.clamp(min_x, max_x), y.clamp(min_y, max_y), dock_on_left)
}

fn logical_outer(window: &tauri::WebviewWindow) -> Option<Rect> {
    let scale = window.scale_factor().ok()?;
    if scale <= 0.0 {
        return None;
    }
    let pos = window.outer_position().ok()?;
    let size = window.outer_size().ok()?;
    Some(Rect {
        x: pos.x as f64 / scale,
        y: pos.y as f64 / scale,
        w: size.width as f64 / scale,
        h: size.height as f64 / scale,
    })
}

fn work_area(window: &tauri::WebviewWindow) -> Option<Rect> {
    let monitor = window
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| window.primary_monitor().ok().flatten())?;
    let scale = monitor.scale_factor();
    let work = monitor.work_area();
    Some(Rect {
        x: work.position.x as f64 / scale,
        y: work.position.y as f64 / scale,
        w: work.size.width as f64 / scale,
        h: work.size.height as f64 / scale,
    })
}

fn secondary_visible(app: &AppHandle) -> bool {
    [
        "ask",
        "resources",
        "diagnose",
        "cluster-board",
        "llama-board",
    ]
    .into_iter()
    .any(|label| {
        app.get_webview_window(label)
            .and_then(|window| window.is_visible().ok())
            .unwrap_or(false)
    })
}

/// Move the toolbox next to the capsule. Skipped while Ask or another
/// companion window already shares the screen with the toolbox.
pub(crate) fn place_main_beside_dock(app: &AppHandle) -> Option<bool> {
    if secondary_visible(app) {
        return None;
    }
    let dock = app.get_webview_window(super::dock::DOCK_WINDOW_LABEL)?;
    let main = app.get_webview_window("main")?;
    let dock_rect = logical_outer(&dock)?;
    let main_rect = logical_outer(&main)?;
    let work = work_area(&dock).or_else(|| work_area(&main))?;
    let (x, y, dock_on_left) =
        anchor_toolbox_beside_dock(dock_rect, main_rect.w, main_rect.h, work);
    let _ = main.set_position(LogicalPosition::new(x, y));
    Some(dock_on_left)
}

pub(crate) fn prepare_unfold(app: &AppHandle) {
    CLOSE_GEN.fetch_add(1, Ordering::SeqCst);
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.eval(
            "document.documentElement.classList.add('dock-unfold-prep');document.documentElement.classList.remove('dock-folding');",
        );
    }
}

pub(crate) fn emit_unfold(app: &AppHandle, dock_on_left: Option<bool>) {
    let Some(main) = app.get_webview_window("main") else {
        return;
    };
    let side = match dock_on_left {
        Some(true) => "left",
        Some(false) => "right",
        None => "none",
    };
    let _ = main.emit(
        "dock-toolbox-unfold",
        serde_json::json!({ "dockSide": side }),
    );
    let _ = main.eval(
        "setTimeout(function(){document.documentElement.classList.remove('dock-unfold-prep')},400)",
    );
}

/// Play the collapse animation, then hide. A later open cancels the hide.
pub(crate) fn close_main_animated(window: &tauri::WebviewWindow) {
    if !window.is_visible().unwrap_or(false) {
        super::dock::close_main(window);
        return;
    }
    let gen = CLOSE_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let _ = window.emit("dock-toolbox-fold", ());
    let window = window.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(FOLD_MS));
        if CLOSE_GEN.load(Ordering::SeqCst) != gen {
            return;
        }
        let hide = window.clone();
        let _ = window.run_on_main_thread(move || {
            if CLOSE_GEN.load(Ordering::SeqCst) != gen {
                return;
            }
            super::dock::close_main(&hide);
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work() -> Rect {
        Rect {
            x: 0.0,
            y: 25.0,
            w: 1440.0,
            h: 875.0,
        }
    }

    #[test]
    fn left_dock_opens_toolbox_on_its_right() {
        let dock = Rect {
            x: 10.0,
            y: 280.0,
            w: 72.0,
            h: 320.0,
        };
        let (x, y, left) = anchor_toolbox_beside_dock(dock, 420.0, 800.0, work());
        assert!(left);
        assert_eq!(x, 10.0 + 72.0 + ANCHOR_GAP);
        // Centered on the capsule (440) and still inside the work area.
        assert_eq!(y, 40.0);
    }

    #[test]
    fn right_dock_opens_toolbox_on_its_left() {
        let dock = Rect {
            x: 1440.0 - 72.0 - 10.0,
            y: 300.0,
            w: 72.0,
            h: 300.0,
        };
        let (x, _, left) = anchor_toolbox_beside_dock(dock, 420.0, 640.0, work());
        assert!(!left);
        assert_eq!(x, dock.x - ANCHOR_GAP - 420.0);
    }

    #[test]
    fn short_toolbox_centers_on_capsule_and_stays_inside() {
        let dock = Rect {
            x: 10.0,
            y: 40.0,
            w: 72.0,
            h: 200.0,
        };
        let (_, y, _) = anchor_toolbox_beside_dock(dock, 420.0, 520.0, work());
        assert_eq!(y, 25.0 + ANCHOR_GAP);
        let dock = Rect {
            x: 10.0,
            y: 360.0,
            w: 72.0,
            h: 200.0,
        };
        let (_, y, _) = anchor_toolbox_beside_dock(dock, 420.0, 520.0, work());
        assert_eq!(y, 360.0 + 100.0 - 260.0);
        let dock = Rect {
            x: 10.0,
            y: 680.0,
            w: 72.0,
            h: 200.0,
        };
        let (_, y, _) = anchor_toolbox_beside_dock(dock, 420.0, 520.0, work());
        assert_eq!(y, 25.0 + 875.0 - 520.0 - ANCHOR_GAP);
    }

    #[test]
    fn narrow_work_area_clamps_horizontally() {
        let work = Rect {
            x: 100.0,
            y: 0.0,
            w: 500.0,
            h: 700.0,
        };
        let dock = Rect {
            x: 100.0 + 500.0 - 82.0,
            y: 100.0,
            w: 72.0,
            h: 240.0,
        };
        let (x, _, left) = anchor_toolbox_beside_dock(dock, 460.0, 600.0, work);
        assert!(!left);
        assert_eq!(x, 100.0 + ANCHOR_GAP);
    }
}
