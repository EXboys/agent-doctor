//! Geometry for the Windows/Linux CSS animation of the toolbox.
//! Emitted fresh on every unfold and fold, including when the dock is hidden.

use tauri::{Manager, WebviewWindow};

use super::{Rect, CAPSULE_INSET};

pub(super) fn capsule_payload(window: &WebviewWindow) -> Option<serde_json::Value> {
    let dock = window
        .app_handle()
        .get_webview_window(crate::dock::DOCK_WINDOW_LABEL)?;
    let dock_scale = dock.scale_factor().ok()?;
    let main_scale = window.scale_factor().ok()?;
    if dock_scale <= 0.0 || main_scale <= 0.0 {
        return None;
    }
    let dock_pos = dock.inner_position().ok()?;
    let dock_size = dock.inner_size().ok()?;
    let main_pos = window.inner_position().ok()?;
    let main_size = window.inner_size().ok()?;

    // Desktop coordinates are physical pixels; only the padding depends on
    // the dock monitor's scale. Express the result in the main web view's pixels.
    let inset = CAPSULE_INSET * dock_scale;
    let dock_w = f64::from(dock_size.width);
    let dock_h = f64::from(dock_size.height);
    let capsule = Rect {
        x: (f64::from(dock_pos.x) + inset) / main_scale,
        y: (f64::from(dock_pos.y) + inset) / main_scale,
        w: (dock_w - 2.0 * inset).max(1.0) / main_scale,
        h: (dock_h - 2.0 * inset).max(1.0) / main_scale,
    };
    let content = Rect {
        x: f64::from(main_pos.x) / main_scale,
        y: f64::from(main_pos.y) / main_scale,
        w: f64::from(main_size.width) / main_scale,
        h: f64::from(main_size.height) / main_scale,
    };
    relative_capsule(capsule, content)
}

fn relative_capsule(capsule: Rect, content: Rect) -> Option<serde_json::Value> {
    if content.w <= 0.0 || content.h <= 0.0 || capsule.w <= 0.0 || capsule.h <= 0.0 {
        return None;
    }
    // Fractions of the web view keep the mapping independent of page zoom.
    Some(serde_json::json!({
        "x": (capsule.x - content.x) / content.w,
        "y": (capsule.y - content.y) / content.h,
        "width": capsule.w / content.w,
        "height": capsule.h / content.h,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capsule_is_relative_to_the_content_area() {
        let content = Rect {
            x: -500.0,
            y: 100.0,
            w: 400.0,
            h: 800.0,
        };
        let capsule = Rect {
            x: -140.0,
            y: 600.0,
            w: 56.0,
            h: 280.0,
        };
        let value = relative_capsule(capsule, content).unwrap();
        assert_eq!(value["x"], 0.9);
        assert_eq!(value["y"], 0.625);
        assert_eq!(value["width"], 0.14);
        assert_eq!(value["height"], 0.35);
        assert!(relative_capsule(capsule, Rect { w: 0.0, ..content }).is_none());
    }
}
