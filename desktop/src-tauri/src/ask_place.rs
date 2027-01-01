//! Remember where the Ask window sat, and put it back on the next launch.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, LogicalPosition, LogicalSize, Manager, WebviewWindow, WindowEvent};

#[path = "ask_place_physical.rs"]
mod physical;
use physical::{
    apply_physical_place, current_physical, monitor_info, monitor_infos, physical_restore,
    PhysicalAskPlace,
};
#[cfg(test)]
use physical::{clamp_physical, MonitorInfo};

use crate::windows::{ASK_WINDOW_HEIGHT, ASK_WINDOW_WIDTH};

const PLACE_FILE: &str = "ask-window-place.json";
const ASK_MIN_WIDTH: f64 = 720.0;
const ASK_MIN_HEIGHT: f64 = 480.0;
pub(crate) const ASK_MARGIN: f64 = 16.0;
const VISIBLE_SLIVER: f64 = 80.0;

static RESTORED: AtomicBool = AtomicBool::new(false);
/// Set while a saved rectangle is being put back. Windows delivers the
/// intermediate `Moved`/`Resized` (and `ScaleFactorChanged`) messages of that
/// restore after the call returns, so saving stays paused until the window
/// reports the restored rectangle, or until the user focuses or closes it.
static RESTORING: AtomicBool = AtomicBool::new(false);
/// The rectangle the restore asked for, in logical pixels.
static RESTORE_TARGET: Mutex<Option<AskPlace>> = Mutex::new(None);
/// Expected size while the window follows the screen. A different size means
/// the user (or a shared layout) chose another size.
static ADAPTIVE_SIZE: Mutex<Option<(f64, f64)>> = Mutex::new(None);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct SavedAskPlace {
    #[serde(flatten)]
    place: AskPlace,
    /// Absent in files written before screen-adaptive sizing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    adaptive: Option<bool>,
    /// Absent in files written before physical-pixel restore.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    physical: Option<PhysicalAskPlace>,
}

fn set_adaptive_size(size: Option<(f64, f64)>) {
    *ADAPTIVE_SIZE.lock().unwrap_or_else(|e| e.into_inner()) = size;
}

fn adaptive_size() -> Option<(f64, f64)> {
    *ADAPTIVE_SIZE.lock().unwrap_or_else(|e| e.into_inner())
}

fn same_size(a: (f64, f64), b: (f64, f64)) -> bool {
    // Allow rounding at fractional display scales.
    (a.0 - b.0).abs() <= 2.0 && (a.1 - b.1).abs() <= 2.0
}

pub(crate) fn uses_adaptive_size(window: &WebviewWindow) -> bool {
    let Some(expected) = adaptive_size() else {
        return false;
    };
    let Some(current) = current_place(window) else {
        return true;
    };
    same_size((current.w, current.h), expected)
}

fn saved_place(place: AskPlace, physical: Option<PhysicalAskPlace>) -> SavedAskPlace {
    SavedAskPlace {
        place,
        adaptive: Some(adaptive_size().is_some_and(|size| same_size(size, (place.w, place.h)))),
        physical,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct AskPlace {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct WorkArea {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

pub fn ask_place_restored() -> bool {
    RESTORED.load(Ordering::SeqCst)
}

pub(crate) fn default_ask_size(work_w: f64, work_h: f64) -> (f64, f64) {
    let w = ASK_WINDOW_WIDTH
        .max(work_w * 0.75)
        .min(1400.0)
        .min((work_w - ASK_MARGIN * 2.0).max(ASK_MIN_WIDTH));
    let h = ASK_WINDOW_HEIGHT
        .max(work_h * 0.84)
        .min(920.0)
        .min((work_h - ASK_MARGIN * 2.0).max(ASK_MIN_HEIGHT));
    (w, h)
}

pub(crate) fn default_ask_size_beside_dock(
    work_w: f64,
    work_h: f64,
    available_w: f64,
) -> (f64, f64) {
    let (w, h) = default_ask_size(work_w, work_h);
    (w.min(available_w.max(ASK_MIN_WIDTH)), h)
}

pub fn half_screen_size(work_w: f64, work_h: f64) -> (f64, f64) {
    default_ask_size(work_w, work_h)
}

pub fn half_screen_origin(work: WorkArea, width: f64, height: f64) -> (f64, f64) {
    let x = (work.x + work.w - ASK_MARGIN - width).max(work.x + ASK_MARGIN);
    let y = (work.y + ASK_MARGIN)
        .min(work.y + work.h - ASK_MARGIN - height)
        .max(work.y);
    (x, y)
}

fn overlaps(place: AskPlace, work: WorkArea) -> bool {
    let left = place.x.max(work.x);
    let top = place.y.max(work.y);
    let right = (place.x + place.w).min(work.x + work.w);
    let bottom = (place.y + place.h).min(work.y + work.h);
    right - left >= VISIBLE_SLIVER && bottom - top >= VISIBLE_SLIVER
}

/// Keep a restored rectangle inside the monitor work area it overlaps.
///
/// Unlike the first-time default placement, a restored rectangle keeps a
/// position the user chose flush with a screen edge: it is clamped to the
/// work area itself, not pushed inward by `ASK_MARGIN`.
pub fn clamp_ask_place(place: AskPlace, monitors: &[WorkArea]) -> AskPlace {
    let width = place.w.max(ASK_MIN_WIDTH);
    let height = place.h.max(ASK_MIN_HEIGHT);
    let sized = AskPlace {
        x: place.x,
        y: place.y,
        w: width,
        h: height,
    };
    if let Some(work) = monitors.iter().copied().find(|work| overlaps(sized, *work)) {
        let w = sized.w.min(work.w.max(ASK_MIN_WIDTH));
        let h = sized.h.min(work.h.max(ASK_MIN_HEIGHT));
        let x = sized.x.min(work.x + work.w - w).max(work.x);
        let y = sized.y.min(work.y + work.h - h).max(work.y);
        return AskPlace { x, y, w, h };
    }
    let work = monitors.first().copied().unwrap_or(WorkArea {
        x: 0.0,
        y: 0.0,
        w: 1280.0,
        h: 800.0,
    });
    let (w, h) = half_screen_size(work.w, work.h);
    let (x, y) = half_screen_origin(work, w, h);
    AskPlace { x, y, w, h }
}

fn saved_is_adaptive(saved: &SavedAskPlace) -> bool {
    saved.adaptive.unwrap_or_else(|| {
        (saved.place.w - 980.0).abs() <= 8.0 && (saved.place.h - 640.0).abs() <= 8.0
    })
}

fn resolve_saved_place(saved: SavedAskPlace, monitors: &[WorkArea]) -> SavedAskPlace {
    if !saved_is_adaptive(&saved) {
        return SavedAskPlace {
            place: clamp_ask_place(saved.place, monitors),
            adaptive: Some(false),
            physical: saved.physical,
        };
    }
    let mut place = saved.place;
    if let Some(work) = monitors
        .iter()
        .copied()
        .find(|work| overlaps(saved.place, *work))
    {
        (place.w, place.h) = default_ask_size(work.w, work.h);
    }
    SavedAskPlace {
        place: clamp_ask_place(place, monitors),
        adaptive: Some(true),
        physical: saved.physical,
    }
}

fn place_path(app: &AppHandle) -> Option<std::path::PathBuf> {
    app.path()
        .app_config_dir()
        .ok()
        .map(|dir| dir.join(PLACE_FILE))
}

fn read_place(app: &AppHandle) -> Option<SavedAskPlace> {
    let raw = std::fs::read_to_string(place_path(app)?).ok()?;
    serde_json::from_str(&raw).ok()
}

fn write_place(app: &AppHandle, place: SavedAskPlace) {
    let Some(path) = place_path(app) else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(raw) = serde_json::to_string(&place) {
        let _ = std::fs::write(path, raw);
    }
}

fn preferred_work_area(window: &WebviewWindow) -> WorkArea {
    let app = window.app_handle();
    let visible = |label: &str| {
        app.get_webview_window(label)
            .filter(|w| w.is_visible().unwrap_or(false))
    };
    let dock = if visible("main").is_none() {
        visible(crate::dock::DOCK_WINDOW_LABEL)
    } else {
        None
    };
    let monitor = dock
        .and_then(|d| d.current_monitor().ok().flatten())
        .or_else(|| window.current_monitor().ok().flatten())
        .or_else(|| window.primary_monitor().ok().flatten());
    monitor
        .as_ref()
        .map(|monitor| monitor_info(monitor).work)
        .or_else(|| monitor_infos(window).first().map(|monitor| monitor.work))
        .unwrap_or(WorkArea {
            x: 0.0,
            y: 0.0,
            w: 1280.0,
            h: 800.0,
        })
}

fn current_place(window: &WebviewWindow) -> Option<AskPlace> {
    let scale = window.scale_factor().ok()?;
    let pos = window.outer_position().ok()?;
    let size = window.inner_size().ok()?;
    Some(AskPlace {
        x: pos.x as f64 / scale,
        y: pos.y as f64 / scale,
        w: size.width as f64 / scale,
        h: size.height as f64 / scale,
    })
}

fn restoring() -> bool {
    RESTORING.load(Ordering::SeqCst)
}

fn finish_restore() {
    RESTORING.store(false, Ordering::SeqCst);
    *RESTORE_TARGET.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// While a restore settles, only the restored rectangle itself may be saved.
fn restore_settled_at(current: AskPlace) -> bool {
    let target = *RESTORE_TARGET.lock().unwrap_or_else(|e| e.into_inner());
    match target {
        Some(target) => {
            (current.x - target.x).abs() <= 2.0
                && (current.y - target.y).abs() <= 2.0
                && same_size((current.w, current.h), (target.w, target.h))
        }
        None => true,
    }
}

pub fn save_ask_place(window: &WebviewWindow) {
    if !window.is_visible().unwrap_or(false) {
        return;
    }
    if window.is_minimized().unwrap_or(false) {
        return;
    }
    if window.is_maximized().unwrap_or(false) {
        return;
    }
    let Some(place) = current_place(window) else {
        return;
    };
    if place.w < 100.0 || place.h < 100.0 {
        return;
    }
    if restoring() {
        if !restore_settled_at(place) {
            return;
        }
        finish_restore();
    }
    write_place(
        window.app_handle(),
        saved_place(place, current_physical(window)),
    );
}

/// Put the window at `place`. Position first: moving onto a monitor with
/// another scale changes the window's DPI, and a size set before that move
/// would be rescaled by Windows.
fn apply_place(window: &WebviewWindow, place: AskPlace) {
    let _ = window.set_position(LogicalPosition::new(place.x, place.y));
    let _ = window.set_size(LogicalSize::new(place.w, place.h));
}

/// Restore a saved rectangle. Returns true when the window should keep that place.
///
/// Saving is paused from before the first move until the window reports the
/// restored rectangle (or the user focuses or closes it), so intermediate
/// rectangles Windows reports during the restore never reach the file.
pub fn restore_ask_place(window: &WebviewWindow) -> bool {
    set_adaptive_size(None);
    let Some(saved) = read_place(window.app_handle()) else {
        RESTORED.store(false, Ordering::SeqCst);
        return false;
    };
    let monitors = monitor_infos(window);
    let areas: Vec<WorkArea> = monitors.iter().map(|monitor| monitor.work).collect();
    let restored = resolve_saved_place(saved.clone(), &areas);
    let physical = physical_restore(&saved, &restored, &monitors);
    let place = restored.place;
    set_adaptive_size(
        restored
            .adaptive
            .unwrap_or(false)
            .then_some((place.w, place.h)),
    );
    *RESTORE_TARGET.lock().unwrap_or_else(|e| e.into_inner()) = Some(place);
    RESTORING.store(true, Ordering::SeqCst);
    match physical {
        Some(physical) => apply_physical_place(window, &physical),
        None => apply_place(window, place),
    }
    if saved.adaptive.is_none() && !areas.is_empty() {
        // Record the migration once, so a later manual resize to the old
        // dimensions remains a custom size.
        write_place(window.app_handle(), restored);
    }
    RESTORED.store(true, Ordering::SeqCst);
    true
}

pub fn place_ask_half_screen(window: &WebviewWindow) {
    let work = preferred_work_area(window);
    let (w, h) = default_ask_size(work.w, work.h);
    let (x, y) = half_screen_origin(work, w, h);
    set_adaptive_size(Some((w, h)));
    apply_place(window, AskPlace { x, y, w, h });
}

/// Fit an uncustomized Ask window to the monitor beside the Dock.
/// Returns the outer size to use for anchoring, even if resizing is asynchronous.
pub(crate) fn fit_adaptive_ask(
    window: &WebviewWindow,
    work: WorkArea,
    available_w: f64,
) -> Option<(f64, f64)> {
    let expected = adaptive_size()?;
    let current = current_place(window)?;
    if !same_size((current.w, current.h), expected) {
        return None;
    }
    let scale = window.scale_factor().ok()?;
    if scale <= 0.0 {
        return None;
    }
    let (deco_w, deco_h) = match (window.outer_size(), window.inner_size()) {
        (Ok(outer), Ok(inner)) => (
            ((outer.width as f64 - inner.width as f64) / scale).max(0.0),
            ((outer.height as f64 - inner.height as f64) / scale).max(0.0),
        ),
        _ => (0.0, 0.0),
    };
    let size = default_ask_size_beside_dock(work.w, work.h, available_w - deco_w);
    // Apply the exact width so rounding tolerance cannot reduce the gap.
    if (expected.0 - size.0).abs() > 0.01
        || !same_size(expected, size)
        || (current.w - size.0).abs() > 0.5
    {
        set_adaptive_size(Some(size));
        let _ = window.set_size(LogicalSize::new(size.0, size.1));
    }
    Some((size.0 + deco_w, size.1 + deco_h))
}

pub fn attach_ask_place_save(window: &WebviewWindow) {
    let win = window.clone();
    window.on_window_event(move |event| match event {
        WindowEvent::Moved(_)
        | WindowEvent::Resized(_)
        | WindowEvent::ScaleFactorChanged { .. } => save_ask_place(&win),
        // Once the user is in the window, later moves are theirs to save.
        WindowEvent::Focused(true) => finish_restore(),
        WindowEvent::CloseRequested { .. } | WindowEvent::Destroyed => {
            finish_restore();
            save_ask_place(&win);
        }
        _ => {}
    });
}

#[cfg(test)]
#[path = "ask_place_tests.rs"]
mod tests;
