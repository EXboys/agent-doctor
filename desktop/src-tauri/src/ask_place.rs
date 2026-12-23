//! Remember where the Ask window sat, and put it back on the next launch.

use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, LogicalPosition, LogicalSize, Manager, WebviewWindow, WindowEvent};

const PLACE_FILE: &str = "ask-window-place.json";
const ASK_MIN_WIDTH: f64 = 720.0;
const ASK_MIN_HEIGHT: f64 = 480.0;
const ASK_MARGIN: f64 = 16.0;
const VISIBLE_SLIVER: f64 = 80.0;

static RESTORED: AtomicBool = AtomicBool::new(false);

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

pub fn half_screen_size(work_w: f64, work_h: f64) -> (f64, f64) {
    let w = (work_w * 0.5)
        .max(ASK_MIN_WIDTH)
        .min((work_w - ASK_MARGIN * 2.0).max(ASK_MIN_WIDTH));
    let h = (work_h - ASK_MARGIN * 2.0)
        .max(ASK_MIN_HEIGHT)
        .min(work_h.max(ASK_MIN_HEIGHT));
    (w, h)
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
        let w = sized.w.min((work.w - ASK_MARGIN * 2.0).max(ASK_MIN_WIDTH));
        let h = sized.h.min((work.h - ASK_MARGIN * 2.0).max(ASK_MIN_HEIGHT));
        let x = sized
            .x
            .min(work.x + work.w - ASK_MARGIN - w)
            .max(work.x + ASK_MARGIN);
        let y = sized
            .y
            .min(work.y + work.h - ASK_MARGIN - h)
            .max(work.y + ASK_MARGIN);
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

fn place_path(app: &AppHandle) -> Option<std::path::PathBuf> {
    app.path()
        .app_config_dir()
        .ok()
        .map(|dir| dir.join(PLACE_FILE))
}

fn read_place(app: &AppHandle) -> Option<AskPlace> {
    let raw = std::fs::read_to_string(place_path(app)?).ok()?;
    serde_json::from_str(&raw).ok()
}

fn write_place(app: &AppHandle, place: AskPlace) {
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

fn monitor_areas(window: &WebviewWindow) -> Vec<WorkArea> {
    let Ok(monitors) = window.available_monitors() else {
        return Vec::new();
    };
    monitors
        .into_iter()
        .map(|monitor| {
            let scale = monitor.scale_factor();
            let work = monitor.work_area();
            WorkArea {
                x: work.position.x as f64 / scale,
                y: work.position.y as f64 / scale,
                w: work.size.width as f64 / scale,
                h: work.size.height as f64 / scale,
            }
        })
        .collect()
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

pub fn save_ask_place(window: &WebviewWindow) {
    if !window.is_visible().unwrap_or(false) {
        return;
    }
    if window.is_minimized().unwrap_or(false) {
        return;
    }
    let Some(place) = current_place(window) else {
        return;
    };
    if place.w < 100.0 || place.h < 100.0 {
        return;
    }
    write_place(window.app_handle(), place);
}

fn apply_place(window: &WebviewWindow, place: AskPlace) {
    let _ = window.set_size(LogicalSize::new(place.w, place.h));
    let _ = window.set_position(LogicalPosition::new(place.x, place.y));
}

/// Restore a saved rectangle. Returns true when the window should keep that place.
pub fn restore_ask_place(window: &WebviewWindow) -> bool {
    let Some(saved) = read_place(window.app_handle()) else {
        RESTORED.store(false, Ordering::SeqCst);
        return false;
    };
    let monitors = monitor_areas(window);
    let place = clamp_ask_place(saved, &monitors);
    apply_place(window, place);
    RESTORED.store(true, Ordering::SeqCst);
    true
}

pub fn place_ask_half_screen(window: &WebviewWindow) {
    let monitors = monitor_areas(window);
    let work = monitors.first().copied().unwrap_or(WorkArea {
        x: 0.0,
        y: 0.0,
        w: 1280.0,
        h: 800.0,
    });
    let (w, h) = half_screen_size(work.w, work.h);
    let (x, y) = half_screen_origin(work, w, h);
    apply_place(window, AskPlace { x, y, w, h });
}

pub fn attach_ask_place_save(window: &WebviewWindow) {
    let win = window.clone();
    window.on_window_event(move |event| match event {
        WindowEvent::Moved(_) | WindowEvent::Resized(_) => save_ask_place(&win),
        WindowEvent::CloseRequested { .. } | WindowEvent::Destroyed => save_ask_place(&win),
        _ => {}
    });
}

#[cfg(test)]
mod tests {
    use super::{clamp_ask_place, half_screen_size, AskPlace, WorkArea};

    fn screen(x: f64) -> WorkArea {
        WorkArea {
            x,
            y: 0.0,
            w: 1440.0,
            h: 900.0,
        }
    }

    #[test]
    fn first_open_is_about_half_the_work_area() {
        let (w, h) = half_screen_size(1440.0, 900.0);
        assert!((w - 720.0).abs() < 1.0);
        assert!(h > 800.0);
    }

    #[test]
    fn a_place_on_a_missing_screen_comes_back_to_the_remaining_one() {
        let saved = AskPlace {
            x: 1600.0,
            y: 40.0,
            w: 800.0,
            h: 600.0,
        };
        let place = clamp_ask_place(saved, &[screen(0.0)]);
        assert!(place.x >= 0.0);
        assert!(place.x + place.w <= 1440.0);
        assert!(place.y >= 0.0);
    }

    #[test]
    fn a_place_still_on_the_second_screen_stays_there() {
        let saved = AskPlace {
            x: 1500.0,
            y: 40.0,
            w: 800.0,
            h: 600.0,
        };
        let place = clamp_ask_place(saved, &[screen(0.0), screen(1440.0)]);
        assert!((place.x - 1500.0).abs() < 1.0);
        assert!((place.w - 800.0).abs() < 1.0);
    }
}
