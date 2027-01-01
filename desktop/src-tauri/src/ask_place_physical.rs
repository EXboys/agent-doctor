//! Physical-pixel geometry for restoring the Ask window on the same monitor
//! and scale, used by `ask_place`.

use serde::{Deserialize, Serialize};
use tauri::{PhysicalPosition, PhysicalSize, WebviewWindow};

use super::{SavedAskPlace, WorkArea};

/// The same rectangle in physical pixels, plus the monitor it sat on.
///
/// Logical pixels are physical pixels divided by the window's scale factor.
/// On Windows with 125%/150% scaling that division and the later multiply
/// round, and a logical position is converted with the scale of the monitor
/// the window is on *before* the move. Restoring the physical rectangle on the
/// same monitor at the same scale avoids both.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct PhysicalAskPlace {
    pub(super) x: i32,
    pub(super) y: i32,
    pub(super) w: u32,
    pub(super) h: u32,
    pub(super) scale: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) monitor: Option<String>,
    pub(super) monitor_x: i32,
    pub(super) monitor_y: i32,
}

/// A monitor as the restore logic sees it.
#[derive(Clone, Debug)]
pub(super) struct MonitorInfo {
    pub(super) name: Option<String>,
    pub(super) scale: f64,
    /// Top-left of the monitor in physical pixels.
    pub(super) phys_x: i32,
    pub(super) phys_y: i32,
    /// Work area in physical pixels.
    pub(super) work_phys: (i32, i32, u32, u32),
    /// Work area in logical pixels (physical / this monitor's scale).
    pub(super) work: WorkArea,
}

pub(super) fn same_scale(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.01
}

pub(super) fn same_monitor(saved: &PhysicalAskPlace, monitor: &MonitorInfo) -> bool {
    match (saved.monitor.as_deref(), monitor.name.as_deref()) {
        (Some(a), Some(b)) if a != b => return false,
        _ => {}
    }
    saved.monitor_x == monitor.phys_x && saved.monitor_y == monitor.phys_y
}

/// Physical rectangle to restore with, when the saved monitor is still there
/// at the same scale and the logical restore did not move or resize anything.
/// Otherwise `None`, and the caller restores the logical rectangle.
pub(super) fn physical_restore(
    saved: &SavedAskPlace,
    restored: &SavedAskPlace,
    monitors: &[MonitorInfo],
) -> Option<PhysicalAskPlace> {
    let physical = saved.physical.as_ref()?;
    if physical.scale <= 0.0 || physical.w == 0 || physical.h == 0 {
        return None;
    }
    let unchanged = (saved.place.x - restored.place.x).abs() <= 1.0
        && (saved.place.y - restored.place.y).abs() <= 1.0
        && (saved.place.w - restored.place.w).abs() <= 1.0
        && (saved.place.h - restored.place.h).abs() <= 1.0;
    if !unchanged {
        return None;
    }
    let monitor = monitors
        .iter()
        .find(|monitor| same_monitor(physical, monitor))?;
    if !same_scale(monitor.scale, physical.scale) {
        return None;
    }
    Some(clamp_physical(physical.clone(), monitor.work_phys))
}

/// Keep a physical rectangle inside the physical work area, with no margin.
pub(super) fn clamp_physical(
    mut place: PhysicalAskPlace,
    (wx, wy, ww, wh): (i32, i32, u32, u32),
) -> PhysicalAskPlace {
    place.w = place.w.min(ww.max(1));
    place.h = place.h.min(wh.max(1));
    let max_x = wx + ww as i32 - place.w as i32;
    let max_y = wy + wh as i32 - place.h as i32;
    place.x = place.x.min(max_x).max(wx);
    place.y = place.y.min(max_y).max(wy);
    place
}

pub(super) fn monitor_info(monitor: &tauri::Monitor) -> MonitorInfo {
    let scale = monitor.scale_factor();
    let work = monitor.work_area();
    MonitorInfo {
        name: monitor.name().cloned(),
        scale,
        phys_x: monitor.position().x,
        phys_y: monitor.position().y,
        work_phys: (
            work.position.x,
            work.position.y,
            work.size.width,
            work.size.height,
        ),
        work: WorkArea {
            x: work.position.x as f64 / scale,
            y: work.position.y as f64 / scale,
            w: work.size.width as f64 / scale,
            h: work.size.height as f64 / scale,
        },
    }
}

pub(super) fn monitor_infos(window: &WebviewWindow) -> Vec<MonitorInfo> {
    let Ok(monitors) = window.available_monitors() else {
        return Vec::new();
    };
    monitors.iter().map(monitor_info).collect()
}

pub(super) fn current_physical(window: &WebviewWindow) -> Option<PhysicalAskPlace> {
    let scale = window.scale_factor().ok()?;
    let pos = window.outer_position().ok()?;
    let size = window.inner_size().ok()?;
    let monitor = window.current_monitor().ok().flatten()?;
    Some(PhysicalAskPlace {
        x: pos.x,
        y: pos.y,
        w: size.width,
        h: size.height,
        scale,
        monitor: monitor.name().cloned(),
        monitor_x: monitor.position().x,
        monitor_y: monitor.position().y,
    })
}

pub(super) fn apply_physical_place(window: &WebviewWindow, place: &PhysicalAskPlace) {
    let _ = window.set_position(PhysicalPosition::new(place.x, place.y));
    let _ = window.set_size(PhysicalSize::new(place.w, place.h));
}
