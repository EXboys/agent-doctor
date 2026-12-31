//! Pointer-driven Dock capsule dragging.
//!
//! The Dock page moves the capsule itself through pointer events (one path on
//! macOS, Windows and Linux). These commands set the window position on the UI
//! thread and keep a "dragging" flag so `dock_resize_command` does not write
//! the position back and `WindowEvent::Moved` does not persist `dock-place`
//! on every move. The flag is cleared by `dock_snap_edge_command`, which
//! persists the final snapped position once.
//!
//! Every call carries a gesture generation so a late `begin`/`move` from a
//! finished gesture can never re-enter the dragging state or move the window
//! after the snap.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use tauri::{AppHandle, LogicalPosition, Manager};

static DRAGGING: AtomicBool = AtomicBool::new(false);
static ACTIVE_GENERATION: AtomicU64 = AtomicU64::new(0);
static ENDED_GENERATION: AtomicU64 = AtomicU64::new(0);

pub(crate) fn is_dragging() -> bool {
    DRAGGING.load(Ordering::SeqCst)
}

/// Marks `generation` as the active drag unless it already finished.
fn begin(generation: u64) -> bool {
    if generation == 0 || generation <= ENDED_GENERATION.load(Ordering::SeqCst) {
        return false;
    }
    let active = ACTIVE_GENERATION.load(Ordering::SeqCst);
    if generation < active {
        return false;
    }
    ACTIVE_GENERATION.store(generation, Ordering::SeqCst);
    DRAGGING.store(true, Ordering::SeqCst);
    true
}

/// Called after the snap has positioned the window and persisted `dock-place`.
pub(crate) fn finish_drag() {
    let active = ACTIVE_GENERATION.load(Ordering::SeqCst);
    ENDED_GENERATION.fetch_max(active, Ordering::SeqCst);
    DRAGGING.store(false, Ordering::SeqCst);
}

/// Ends `generation` without snapping (the drag never produced a position).
fn cancel(generation: u64) {
    ENDED_GENERATION.fetch_max(generation, Ordering::SeqCst);
    if generation >= ACTIVE_GENERATION.load(Ordering::SeqCst) {
        DRAGGING.store(false, Ordering::SeqCst);
    }
}

fn set_dock_position(app: &AppHandle, x: f64, y: f64) {
    if !x.is_finite() || !y.is_finite() {
        return;
    }
    if let Some(window) = app.get_webview_window(crate::dock::DOCK_WINDOW_LABEL) {
        let _ = window.set_position(LogicalPosition::new(x.round(), y.round()));
    }
}

#[tauri::command]
pub async fn dock_drag_begin_command(generation: u64) -> Result<(), String> {
    begin(generation);
    Ok(())
}

/// Moves the dock. A move may arrive before `dock_drag_begin_command`, so it
/// starts the drag itself; stale and finished generations are rejected.
#[tauri::command]
pub async fn dock_drag_move_command(
    app: AppHandle,
    generation: u64,
    x: f64,
    y: f64,
) -> Result<(), String> {
    let app_for_ui = app.clone();
    crate::windows::run_on_main_thread(&app, move || {
        if begin(generation) {
            set_dock_position(&app_for_ui, x, y);
        }
        Ok(())
    })
    .await
}

/// Applies the final pointer position. The dragging flag stays set until the
/// following `dock_snap_edge_command` finishes.
#[tauri::command]
pub async fn dock_drag_end_command(
    app: AppHandle,
    generation: u64,
    x: f64,
    y: f64,
) -> Result<(), String> {
    let app_for_ui = app.clone();
    crate::windows::run_on_main_thread(&app, move || {
        if begin(generation) {
            set_dock_position(&app_for_ui, x, y);
        }
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn dock_drag_cancel_command(generation: u64) -> Result<(), String> {
    cancel(generation);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    // The drag flag is process-global; serialize the tests that touch it.
    static LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn late_begin_or_move_after_snap_is_ignored() {
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = ENDED_GENERATION
            .load(Ordering::SeqCst)
            .max(ACTIVE_GENERATION.load(Ordering::SeqCst));
        let g = base + 1;
        assert!(begin(g));
        assert!(begin(g));
        finish_drag();
        assert!(!is_dragging());
        assert!(!begin(g), "late begin must not restart a finished drag");
        assert!(!is_dragging());
        assert!(!begin(g), "late move must not apply after snap");
    }

    #[test]
    fn stale_generation_cannot_move_newer_drag() {
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = ENDED_GENERATION
            .load(Ordering::SeqCst)
            .max(ACTIVE_GENERATION.load(Ordering::SeqCst));
        let old = base + 1;
        let new = base + 2;
        assert!(begin(old));
        finish_drag();
        assert!(begin(new));
        assert!(!begin(old));
        assert!(begin(new));
        cancel(old);
        assert!(
            is_dragging(),
            "cancelling an older gesture keeps the active drag"
        );
        cancel(new);
        assert!(!is_dragging());
    }
    #[test]
    fn move_starts_fresh_drag_without_begin_and_is_rejected_after_snap() {
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = ENDED_GENERATION
            .load(Ordering::SeqCst)
            .max(ACTIVE_GENERATION.load(Ordering::SeqCst));
        let g = base + 1;
        assert!(!is_dragging());
        assert!(begin(g), "move without a prior begin starts the drag");
        assert!(is_dragging());
        assert_eq!(ACTIVE_GENERATION.load(Ordering::SeqCst), g);
        assert!(begin(g), "late begin keeps the same drag active");
        finish_drag();
        assert!(!is_dragging());
        assert!(!begin(g), "move after finish is rejected");
        assert!(!is_dragging());
    }
}
