//! Windows/Linux overlay for the toolbox grow/shrink animation.
//!
//! The real toolbox stays opaque, at its final size and position. A temporary
//! transparent, undecorated, shadowless overlay covers the union of the
//! toolbox and the live capsule and animates a snapshot of the toolbox page
//! between the capsule rectangle and the toolbox rectangle.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};

use super::{Rect, CAPSULE_INSET};

const OVERLAY_LABEL: &str = "toolbox-overlay";
const SNAPSHOT_TIMEOUT_MS: u64 = 700;
const WATCHDOG_MS: u64 = 1200;
const FOLD_MS: u64 = 180;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Unfold,
    Fold,
}

struct Pending {
    id: u64,
    mode: Mode,
    dock_on_left: Option<bool>,
    image: Option<String>,
    overlay_shown: bool,
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);
static PENDING: Mutex<Option<Pending>> = Mutex::new(None);
static OVERLAY_READY: AtomicBool = AtomicBool::new(false);
static DEFER_SHOW: AtomicBool = AtomicBool::new(false);

fn pending_is(id: u64) -> bool {
    PENDING
        .lock()
        .ok()
        .is_some_and(|guard| guard.as_ref().is_some_and(|p| p.id == id))
}

/// True while an overlay unfold is pending and the real toolbox is still hidden.
pub(super) fn unfold_pending() -> bool {
    PENDING
        .lock()
        .ok()
        .is_some_and(|guard| guard.as_ref().is_some_and(|p| p.mode == Mode::Unfold))
}

/// True while an overlay fold is pending.
pub(super) fn fold_pending() -> bool {
    PENDING
        .lock()
        .ok()
        .is_some_and(|guard| guard.as_ref().is_some_and(|p| p.mode == Mode::Fold))
}

fn pending_empty() -> bool {
    PENDING.lock().ok().is_some_and(|guard| guard.is_none())
}

fn take_pending(id: u64) -> Option<Pending> {
    let mut guard = PENDING.lock().ok()?;
    if guard.as_ref().is_some_and(|p| p.id == id) {
        guard.take()
    } else {
        None
    }
}

/// Called around show_main_window for a capsule open on Windows/Linux.
pub(super) fn defer_main_show(defer: bool) {
    DEFER_SHOW.store(defer, Ordering::SeqCst);
}

pub(super) fn main_show_deferred() -> bool {
    DEFER_SHOW.load(Ordering::SeqCst)
}

fn hide_overlay(app: &AppHandle) {
    if let Some(overlay) = app.get_webview_window(OVERLAY_LABEL) {
        let _ = overlay.hide();
    }
}

fn ensure_overlay(app: &AppHandle) -> Option<WebviewWindow> {
    if let Some(overlay) = app.get_webview_window(OVERLAY_LABEL) {
        return Some(overlay);
    }
    let built = WebviewWindowBuilder::new(
        app,
        OVERLAY_LABEL,
        WebviewUrl::App("toolbox-overlay.html".into()),
    )
    .title("Agent Doctor")
    .decorations(false)
    .transparent(true)
    .shadow(false)
    .resizable(false)
    .maximizable(false)
    .minimizable(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .focused(false)
    .focusable(false)
    .background_color(tauri::webview::Color(0, 0, 0, 0))
    .visible(false)
    .build();
    match built {
        Ok(overlay) => {
            let _ = overlay.set_ignore_cursor_events(true);
            Some(overlay)
        }
        Err(err) => {
            eprintln!("toolbox overlay unavailable: {err}");
            None
        }
    }
}

/// Create the hidden overlay early so its page is ready for the first open.
pub(super) fn prewarm(app: &AppHandle) {
    let _ = ensure_overlay(app);
}

fn request(app: &AppHandle, mode: Mode, dock_on_left: Option<bool>) -> bool {
    let Some(main) = app.get_webview_window("main") else {
        return false;
    };
    if ensure_overlay(app).is_none() || !OVERLAY_READY.load(Ordering::SeqCst) {
        return false;
    }
    let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut guard) = PENDING.lock() {
        *guard = Some(Pending {
            id,
            mode,
            dock_on_left,
            image: None,
            overlay_shown: false,
        });
    }
    let kind = if mode == Mode::Unfold {
        "unfold"
    } else {
        "fold"
    };
    if main
        .emit(
            "dock-toolbox-snapshot",
            serde_json::json!({ "id": id, "mode": kind }),
        )
        .is_err()
    {
        take_pending(id);
        return false;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(SNAPSHOT_TIMEOUT_MS));
        if pending_is(id) {
            let ui = app.clone();
            let _ = app.run_on_main_thread(move || {
                let waiting = PENDING
                    .lock()
                    .ok()
                    .is_some_and(|g| g.as_ref().is_some_and(|p| p.id == id && !p.overlay_shown));
                if waiting {
                    if let Some(p) = take_pending(id) {
                        fallback(&ui, &p);
                    }
                }
            });
        }
    });
    true
}

pub(super) fn request_unfold(app: &AppHandle, dock_on_left: Option<bool>) -> bool {
    request(app, Mode::Unfold, dock_on_left)
}

/// Returns true when the overlay took over closing the toolbox.
pub(super) fn request_fold(window: &WebviewWindow) -> bool {
    request(window.app_handle(), Mode::Fold, None)
}

/// Cancel any overlay animation, for example when the toolbox is reopened
/// while it is folding.
pub(super) fn cancel(app: &AppHandle) {
    let taken = PENDING.lock().ok().and_then(|mut guard| guard.take());
    if let Some(p) = taken {
        if let Some(overlay) = app.get_webview_window(OVERLAY_LABEL) {
            let _ = overlay.emit("toolbox-overlay-cancel", p.id);
        }
        hide_overlay(app);
    }
}

fn show_main_now(app: &AppHandle) {
    if let Some(main) = app.get_webview_window("main") {
        // prepare() hid the page content (dock-unfold-prep); the overlay path
        // never runs the CSS unfold that would reveal it again.
        let _ = main.eval(super::CLEAR_FOCUS_JS);
        let _ = main.show();
        let _ = main.set_focus();
        crate::dock_main_autofold::overlay_shown(&main);
    }
}

fn fallback(app: &AppHandle, p: &Pending) {
    hide_overlay(app);
    let Some(main) = app.get_webview_window("main") else {
        return;
    };
    match p.mode {
        Mode::Unfold => {
            show_main_now(app);
            super::emit_css(&main, "dock-toolbox-unfold", p.dock_on_left);
            let _ = main.eval(
                "setTimeout(function(){document.documentElement.classList.remove('dock-unfold-prep')},400)",
            );
        }
        Mode::Fold => {
            let payload = serde_json::json!({ "capsule": super::css::capsule_payload(&main) });
            let _ = main.emit("dock-toolbox-fold", payload);
            let app = app.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(FOLD_MS));
                let ui = app.clone();
                let _ = app.run_on_main_thread(move || {
                    if pending_empty() && super::AnchorTarget::Main.is_folding() {
                        if let Some(main) = ui.get_webview_window("main") {
                            super::dock_close_main(&main);
                        }
                    }
                });
            });
        }
    }
}

fn logical_inner(window: &WebviewWindow) -> Option<(Rect, f64)> {
    let scale = window.scale_factor().ok()?;
    if scale <= 0.0 {
        return None;
    }
    let pos = window.inner_position().ok()?;
    let size = window.inner_size().ok()?;
    Some((
        Rect {
            x: f64::from(pos.x) / scale,
            y: f64::from(pos.y) / scale,
            w: f64::from(size.width) / scale,
            h: f64::from(size.height) / scale,
        },
        scale,
    ))
}

fn capsule_logical(app: &AppHandle, scale: f64) -> Option<Rect> {
    let dock = app.get_webview_window(crate::dock::DOCK_WINDOW_LABEL)?;
    let dock_scale = dock.scale_factor().ok()?;
    let pos = dock.inner_position().ok()?;
    let size = dock.inner_size().ok()?;
    let inset = CAPSULE_INSET * dock_scale;
    Some(Rect {
        x: (f64::from(pos.x) + inset) / scale,
        y: (f64::from(pos.y) + inset) / scale,
        w: (f64::from(size.width) - 2.0 * inset).max(1.0) / scale,
        h: (f64::from(size.height) - 2.0 * inset).max(1.0) / scale,
    })
}

/// Place the overlay over the union of the toolbox and capsule, and return
/// both rectangles in overlay CSS pixels.
fn place_overlay(app: &AppHandle, overlay: &WebviewWindow) -> Option<(Rect, Rect)> {
    let main = app.get_webview_window("main")?;
    let (toolbox, scale) = logical_inner(&main)?;
    let capsule = capsule_logical(app, scale)?;
    let left = toolbox.x.min(capsule.x);
    let top = toolbox.y.min(capsule.y);
    let right = (toolbox.x + toolbox.w).max(capsule.x + capsule.w);
    let bottom = (toolbox.y + toolbox.h).max(capsule.y + capsule.h);
    overlay
        .set_position(PhysicalPosition::new(
            (left * scale).round() as i32,
            (top * scale).round() as i32,
        ))
        .ok()?;
    overlay
        .set_size(PhysicalSize::new(
            ((right - left) * scale).round().max(1.0) as u32,
            ((bottom - top) * scale).round().max(1.0) as u32,
        ))
        .ok()?;
    let shift = |r: Rect| Rect {
        x: r.x - left,
        y: r.y - top,
        ..r
    };
    Some((shift(toolbox), shift(capsule)))
}

fn start_overlay(app: &AppHandle, id: u64) {
    let Some((mode, image)) = PENDING.lock().ok().and_then(|g| {
        g.as_ref()
            .filter(|p| p.id == id)
            .and_then(|p| p.image.clone().map(|image| (p.mode, image)))
    }) else {
        return;
    };
    let placed = ensure_overlay(app)
        .and_then(|overlay| place_overlay(app, &overlay).map(|rects| (overlay, rects)));
    let Some((overlay, (toolbox, capsule))) = placed else {
        if let Some(p) = take_pending(id) {
            fallback(app, &p);
        }
        return;
    };
    if mode == Mode::Fold {
        // Hide the real toolbox and bring the capsule back first, so the
        // snapshot shrinks onto the live capsule.
        if let Some(main) = app.get_webview_window("main") {
            super::dock_close_main(&main);
        }
    }
    let _ = overlay.show();
    if let Ok(mut guard) = PENDING.lock() {
        if let Some(p) = guard.as_mut().filter(|p| p.id == id) {
            p.overlay_shown = true;
        }
    }
    let _ = overlay.emit(
        "toolbox-overlay-play",
        serde_json::json!({
            "id": id,
            "mode": if mode == Mode::Unfold { "unfold" } else { "fold" },
            "image": image,
            "x": toolbox.x, "y": toolbox.y, "w": toolbox.w, "h": toolbox.h,
            "cx": capsule.x, "cy": capsule.y, "cw": capsule.w, "ch": capsule.h,
        }),
    );
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(WATCHDOG_MS));
        if pending_is(id) {
            let ui = app.clone();
            let _ = app.run_on_main_thread(move || finish(&ui, id));
        }
    });
}

fn finish(app: &AppHandle, id: u64) {
    let Some(p) = take_pending(id) else {
        return;
    };
    match p.mode {
        Mode::Unfold => {
            if !super::AnchorTarget::Main.is_folding() {
                show_main_now(app);
            }
            hide_overlay(app);
        }
        Mode::Fold => {
            hide_overlay(app);
            if super::AnchorTarget::Main.is_folding() {
                if let Some(main) = app.get_webview_window("main") {
                    super::dock_close_main(&main);
                }
            }
        }
    }
}

pub(super) fn dock_toolbox_overlay_ready() {
    OVERLAY_READY.store(true, Ordering::SeqCst);
}

pub(super) async fn dock_toolbox_snapshot_result(
    app: AppHandle,
    id: u64,
    image: Option<String>,
    reduced_motion: Option<bool>,
) -> Result<(), String> {
    let ui = app.clone();
    crate::windows::run_on_main_thread(&app, move || {
        if !pending_is(id) {
            return Ok(());
        }
        let reduced = reduced_motion.unwrap_or(false);
        let usable = image.filter(|img| img.starts_with("data:image/png"));
        if usable.is_none() || reduced {
            if let Some(p) = take_pending(id) {
                if reduced {
                    hide_overlay(&ui);
                    match p.mode {
                        Mode::Unfold => show_main_now(&ui),
                        Mode::Fold => {
                            if let Some(main) = ui.get_webview_window("main") {
                                super::dock_close_main(&main);
                            }
                        }
                    }
                } else {
                    fallback(&ui, &p);
                }
            }
            return Ok(());
        }
        if let Ok(mut guard) = PENDING.lock() {
            if let Some(p) = guard.as_mut().filter(|p| p.id == id) {
                p.image = usable;
            }
        }
        start_overlay(&ui, id);
        Ok(())
    })
    .await
}

pub(super) async fn dock_toolbox_overlay_done(app: AppHandle, id: u64) -> Result<(), String> {
    let ui = app.clone();
    crate::windows::run_on_main_thread(&app, move || {
        finish(&ui, id);
        Ok(())
    })
    .await
}
