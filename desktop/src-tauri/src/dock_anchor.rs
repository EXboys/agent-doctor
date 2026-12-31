//! Places the toolbox and Ask beside the side capsule so they unfold from the dock.

#[cfg(target_os = "macos")]
#[path = "dock_anchor_macos.rs"]
mod macos;

#[cfg(not(target_os = "macos"))]
#[path = "dock_anchor_css.rs"]
mod css;

#[cfg(not(target_os = "macos"))]
#[path = "dock_anchor_overlay.rs"]
mod overlay;

#[cfg(not(target_os = "macos"))]
pub(crate) fn overlay_unfold_pending() -> bool {
    overlay::unfold_pending()
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn defer_main_show_for_overlay(defer: bool) {
    overlay::defer_main_show(defer);
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn main_show_deferred() -> bool {
    overlay::main_show_deferred()
}

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
#[cfg(not(target_os = "macos"))]
use tauri::Emitter;
use tauri::{AppHandle, LogicalPosition, Manager, WebviewWindow};

const ANCHOR_GAP: f64 = 12.0;
/// Transparent margin between the dock window edge and the visible capsule.
const CAPSULE_INSET: f64 = 8.0;
const FOLD_MS: u64 = 180;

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
    let y = work.y + (work.h - toolbox_h) * 0.5;
    let min_x = work.x + ANCHOR_GAP;
    let max_x = (work.x + work.w - toolbox_w - ANCHOR_GAP).max(min_x);
    let min_y = work.y + ANCHOR_GAP;
    let max_y = (work.y + work.h - toolbox_h - ANCHOR_GAP).max(min_y);
    (x.clamp(min_x, max_x), y.clamp(min_y, max_y), dock_on_left)
}

fn logical_outer(window: &WebviewWindow) -> Option<Rect> {
    let scale = window.scale_factor().ok()?;
    if scale <= 0.0 {
        return None;
    }
    let pos = window.outer_position().ok()?;
    let outer = window.outer_size().ok()?;
    let inner = window.inner_size().ok();
    let w = (outer.width as f64 / scale).max(inner.map_or(0.0, |s| s.width as f64 / scale));
    let h = (outer.height as f64 / scale).max(inner.map_or(0.0, |s| s.height as f64 / scale));
    // The AppKit frame already has the restored size while the window is
    // hidden, even when Tauri still reports the create-time size.
    #[cfg(target_os = "macos")]
    let (w, h) = {
        let native = macos::frame_size(window);
        (w.max(native.0), h.max(native.1))
    };
    Some(Rect {
        x: pos.x as f64 / scale,
        y: pos.y as f64 / scale,
        w,
        h,
    })
}

fn work_area(window: &WebviewWindow) -> Option<Rect> {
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

fn apply_beside_dock(app: &AppHandle, label: &str) -> Option<bool> {
    let dock = app.get_webview_window(super::dock::DOCK_WINDOW_LABEL)?;
    let target = app.get_webview_window(label)?;
    let dock_rect = logical_outer(&dock)?;
    let target_rect = logical_outer(&target)?;
    let work = work_area(&dock).or_else(|| work_area(&target))?;
    let (mut x, y, dock_on_left) =
        anchor_toolbox_beside_dock(dock_rect, target_rect.w, target_rect.h, work);
    // The toolbox grows out of the capsule itself, so its capsule-facing edge
    // lines up with the capsule's visible edge (the dock window has a
    // transparent margin around the pill). The capsule hides while it is open.
    if label == "main" {
        x = if dock_on_left {
            dock_rect.x + CAPSULE_INSET
        } else {
            dock_rect.x + dock_rect.w - CAPSULE_INSET - target_rect.w
        };
        let max_x = (work.x + work.w - target_rect.w).max(work.x);
        x = x.clamp(work.x, max_x);
    }
    let _ = target.set_position(LogicalPosition::new(x, y));
    Some(dock_on_left)
}

fn place_beside_dock(app: &AppHandle, label: &str) -> Option<bool> {
    #[cfg(target_os = "macos")]
    return apply_beside_dock(app, label);
    // Restore-time resizing can finish after show() on Windows/Linux.
    // macOS already reads the native frame; a late move would interrupt its slide.
    #[cfg(not(target_os = "macos"))]
    {
        let before_h = app
            .get_webview_window(label)
            .and_then(|w| logical_outer(&w))
            .map(|r| r.h);
        let side = apply_beside_dock(app, label);
        let (app, label) = (app.clone(), label.to_string());
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            let ui = app.clone();
            let _ = app.run_on_main_thread(move || {
                let after_h = ui
                    .get_webview_window(&label)
                    .and_then(|w| logical_outer(&w))
                    .map(|r| r.h);
                if before_h != after_h {
                    let _ = apply_beside_dock(&ui, &label);
                }
            });
        });
        side
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AnchorTarget {
    Main,
    Ask,
}

struct AnchorSlot {
    label: &'static str,
    #[cfg(not(target_os = "macos"))]
    events: (&'static str, &'static str), // (unfold, fold)
    gen: AtomicU64,
    folding: AtomicBool,
    hide: fn(&WebviewWindow),
}

static MAIN: AnchorSlot = AnchorSlot {
    label: "main",
    #[cfg(not(target_os = "macos"))]
    events: ("dock-toolbox-unfold", "dock-toolbox-fold"),
    gen: AtomicU64::new(0),
    folding: AtomicBool::new(false),
    hide: super::dock::close_main,
};
static ASK: AnchorSlot = AnchorSlot {
    label: "ask",
    #[cfg(not(target_os = "macos"))]
    events: ("dock-ask-unfold", "dock-ask-fold"),
    gen: AtomicU64::new(0),
    folding: AtomicBool::new(false),
    hide: super::dock::hide_ask_window,
};

pub(super) const CLEAR_FOCUS_JS: &str = "(function(){var r=document.documentElement;r.classList.remove('dock-unfold-prep','dock-unfolding','dock-folding');r.classList.add('dock-opened-by-pointer');var a=document.activeElement;if(a instanceof HTMLElement&&a!==document.body&&!a.matches('input,textarea,select,[contenteditable=true],:focus-visible'))a.blur();})()";

impl AnchorTarget {
    fn slot(self) -> &'static AnchorSlot {
        match self {
            Self::Main => &MAIN,
            Self::Ask => &ASK,
        }
    }

    pub(crate) fn is_folding(self) -> bool {
        self.slot().folding.load(Ordering::SeqCst)
    }

    /// Place beside the capsule unless a companion window needs the existing
    /// side-by-side layout.
    pub(crate) fn place(self, app: &AppHandle) -> Option<bool> {
        let companions: &[&str] = match self {
            Self::Main => &[
                "ask",
                "resources",
                "diagnose",
                "cluster-board",
                "llama-board",
            ],
            Self::Ask => &["main"],
        };
        let shared = companions.iter().any(|label| {
            app.get_webview_window(label)
                .and_then(|window| window.is_visible().ok())
                .unwrap_or(false)
        });
        if shared {
            None
        } else {
            place_beside_dock(app, self.slot().label)
        }
    }

    /// Hide the content before showing the window, and cancel any pending fold.
    pub(crate) fn prepare(self, app: &AppHandle) {
        let slot = self.slot();
        slot.gen.fetch_add(1, Ordering::SeqCst);
        slot.folding.store(false, Ordering::SeqCst);
        #[cfg(not(target_os = "macos"))]
        if self == Self::Main {
            overlay::cancel(app);
            overlay::prewarm(app);
        }
        #[cfg(not(target_os = "macos"))]
        if self == Self::Ask {
            set_pending(None);
        }
        if let Some(window) = app.get_webview_window(slot.label) {
            #[cfg(target_os = "macos")]
            macos::prepare_hidden_alpha(&window);
            #[cfg(not(target_os = "macos"))]
            let _ = window.eval(
                "document.documentElement.classList.add('dock-unfold-prep');document.documentElement.classList.remove('dock-folding');",
            );
        }
    }

    pub(crate) fn unfold(self, app: &AppHandle, dock_on_left: Option<bool>) {
        let slot = self.slot();
        #[cfg(not(target_os = "macos"))]
        if self == Self::Ask {
            set_pending(dock_on_left);
        }
        let Some(window) = app.get_webview_window(slot.label) else {
            return;
        };
        #[cfg(target_os = "macos")]
        {
            macos::animate_unfold(&window, dock_on_left);
            let _ = window.eval(CLEAR_FOCUS_JS);
        }
        #[cfg(not(target_os = "macos"))]
        {
            if self == Self::Main && overlay::request_unfold(app, dock_on_left) {
                return;
            }
            // The capsule open kept the toolbox hidden for the overlay. When the
            // overlay does not take over, show it now for the CSS unfold.
            if self == Self::Main && !window.is_visible().unwrap_or(true) {
                let _ = window.show();
                let _ = window.set_focus();
            }
            emit_css(&window, slot.events.0, dock_on_left);
            let _ = window.eval(
                "setTimeout(function(){document.documentElement.classList.remove('dock-unfold-prep')},400)",
            );
        }
    }

    /// Play the collapse animation, then hide. A later open cancels the hide.
    pub(crate) fn close(self, window: &WebviewWindow) {
        let slot = self.slot();
        if self == Self::Main && !window.is_visible().unwrap_or(false) {
            // A Windows/Linux overlay unfold keeps the toolbox hidden until it ends.
            // During an overlay fold the toolbox is already hidden; let that shrink finish.
            #[cfg(not(target_os = "macos"))]
            if !overlay::fold_pending() {
                overlay::cancel(window.app_handle());
            }
            (slot.hide)(window);
            return;
        }
        let gen = slot.gen.fetch_add(1, Ordering::SeqCst) + 1;
        slot.folding.store(true, Ordering::SeqCst);
        #[cfg(target_os = "macos")]
        macos::animate_fold(window, dock_side_of(window));
        #[cfg(not(target_os = "macos"))]
        let overlay_fold = self == Self::Main && overlay::request_fold(window);
        #[cfg(not(target_os = "macos"))]
        if !overlay_fold {
            if self == Self::Main {
                let payload = serde_json::json!({ "capsule": css::capsule_payload(window) });
                let _ = window.emit(slot.events.1, payload);
            } else {
                let _ = window.emit(slot.events.1, ());
            }
        }
        let window = window.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(FOLD_MS));
            #[cfg(not(target_os = "macos"))]
            if overlay_fold {
                return;
            }
            if slot.gen.load(Ordering::SeqCst) != gen {
                return;
            }
            let hide = window.clone();
            let _ = window.run_on_main_thread(move || {
                if slot.gen.load(Ordering::SeqCst) != gen {
                    return;
                }
                slot.folding.store(false, Ordering::SeqCst);
                (slot.hide)(&hide);
                ensure_visible_alpha(&hide);
            });
        });
    }
}

/// Side of the capsule relative to the window, for the slide direction.
#[cfg(target_os = "macos")]
fn dock_side_of(window: &WebviewWindow) -> Option<bool> {
    let app = window.app_handle();
    let dock = logical_outer(&app.get_webview_window(super::dock::DOCK_WINDOW_LABEL)?)?;
    let target = logical_outer(window)?;
    Some(dock.x + dock.w * 0.5 <= target.x + target.w * 0.5)
}
#[cfg(not(target_os = "macos"))]
fn dock_close_main(window: &WebviewWindow) {
    MAIN.folding.store(false, Ordering::SeqCst);
    (MAIN.hide)(window);
}

/// Make sure a window shown from the tray, menu or a shortcut is opaque,
/// even if an earlier capsule fold left it transparent.
pub(crate) fn ensure_visible_alpha(window: &WebviewWindow) {
    #[cfg(target_os = "macos")]
    macos::restore_alpha(window);
    #[cfg(not(target_os = "macos"))]
    let _ = window;
}

#[cfg(not(target_os = "macos"))]
static PENDING_ASK_UNFOLD: std::sync::Mutex<Option<(Option<bool>, std::time::Instant)>> =
    std::sync::Mutex::new(None);

#[cfg(not(target_os = "macos"))]
fn set_pending(side: Option<bool>) {
    if let Ok(mut pending) = PENDING_ASK_UNFOLD.lock() {
        *pending = Some((side, std::time::Instant::now()));
    }
}

#[cfg(not(target_os = "macos"))]
fn emit_css(window: &WebviewWindow, event: &str, side: Option<bool>) {
    let side = match side {
        Some(true) => "left",
        Some(false) => "right",
        None => "none",
    };
    let mut payload = serde_json::json!({ "dockSide": side });
    if window.label() == MAIN.label {
        payload["capsule"] = css::capsule_payload(window).unwrap_or(serde_json::Value::Null);
    }
    let _ = window.emit(event, payload);
}

/// Replay a recent unfold when a freshly created Ask webview finishes booting.
#[cfg(not(target_os = "macos"))]
pub(crate) fn replay_ask_unfold_if_pending(app: &AppHandle) {
    let Ok(mut pending) = PENDING_ASK_UNFOLD.lock() else {
        return;
    };
    let Some((side, at)) = pending.take() else {
        return;
    };
    drop(pending);
    if at.elapsed() <= Duration::from_secs(4) {
        if let Some(ask) = app.get_webview_window(ASK.label) {
            emit_css(&ask, ASK.events.0, side);
        }
    }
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

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect { x, y, w, h }
    }

    #[test]
    fn left_dock_opens_toolbox_on_its_right() {
        let dock = rect(10.0, 280.0, 72.0, 320.0);
        let (x, y, left) = anchor_toolbox_beside_dock(dock, 420.0, 800.0, work());
        assert!(left);
        assert_eq!(x, 10.0 + 72.0 + ANCHOR_GAP);
        // Vertically centered within the screen work area.
        assert_eq!(y, 25.0 + (875.0 - 800.0) * 0.5);
    }

    #[test]
    fn right_dock_opens_toolbox_on_its_left() {
        let dock = rect(1440.0 - 72.0 - 10.0, 300.0, 72.0, 300.0);
        let (x, _, left) = anchor_toolbox_beside_dock(dock, 420.0, 640.0, work());
        assert!(!left);
        assert_eq!(x, dock.x - ANCHOR_GAP - 420.0);
    }

    #[test]
    fn short_toolbox_centers_vertically_in_work_area() {
        let expected_y = 25.0 + (875.0 - 520.0) * 0.5;
        for dock_y in [40.0, 360.0, 680.0] {
            let (_, y, _) =
                anchor_toolbox_beside_dock(rect(10.0, dock_y, 72.0, 200.0), 420.0, 520.0, work());
            assert_eq!(y, expected_y);
        }
    }

    #[test]
    fn narrow_work_area_clamps_horizontally() {
        let work = rect(100.0, 0.0, 500.0, 700.0);
        let dock = rect(100.0 + 500.0 - 82.0, 100.0, 72.0, 240.0);
        let (x, _, left) = anchor_toolbox_beside_dock(dock, 460.0, 600.0, work);
        assert!(!left);
        assert_eq!(x, 100.0 + ANCHOR_GAP);
    }
}

#[cfg(target_os = "macos")]
#[tauri::command]
pub fn dock_toolbox_overlay_ready() {}

#[cfg(not(target_os = "macos"))]
#[tauri::command]
pub fn dock_toolbox_overlay_ready() {
    overlay::dock_toolbox_overlay_ready();
}

#[cfg(target_os = "macos")]
#[tauri::command]
pub fn dock_toolbox_snapshot_result() {}

#[cfg(not(target_os = "macos"))]
#[tauri::command]
pub async fn dock_toolbox_snapshot_result(
    app: AppHandle,
    id: u64,
    image: Option<String>,
    reduced_motion: Option<bool>,
) -> Result<(), String> {
    overlay::dock_toolbox_snapshot_result(app, id, image, reduced_motion).await
}

#[cfg(target_os = "macos")]
#[tauri::command]
pub fn dock_toolbox_overlay_done() {}

#[cfg(not(target_os = "macos"))]
#[tauri::command]
pub async fn dock_toolbox_overlay_done(app: AppHandle, id: u64) -> Result<(), String> {
    overlay::dock_toolbox_overlay_done(app, id).await
}
