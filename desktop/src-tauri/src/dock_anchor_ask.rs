//! Geometry for opening Ask beside the visible capsule.

use super::{Rect, ANCHOR_GAP, CAPSULE_INSET};

#[cfg(test)]
pub(crate) type TestAskPlacement = (f64, f64, f64, (f64, f64));

/// Horizontal bounds available to Ask, measured from the visible capsule.
pub(super) fn ask_bounds_beside_dock(dock: Rect, work: Rect) -> (f64, f64, bool) {
    let dock_on_left = dock.x + dock.w * 0.5 <= work.x + work.w * 0.5;
    let margin = crate::ask_place::ASK_MARGIN;
    if dock_on_left {
        (
            dock.x + dock.w - CAPSULE_INSET + ANCHOR_GAP,
            work.x + work.w - margin,
            true,
        )
    } else {
        (work.x + margin, dock.x + CAPSULE_INSET - ANCHOR_GAP, false)
    }
}

#[cfg(test)]
pub(crate) fn ask_bounds_beside_dock_for_test(dock: Rect, work: Rect) -> TestAskPlacement {
    let (left, right, _) = ask_bounds_beside_dock(dock, work);
    let size = crate::ask_place::default_ask_size_beside_dock(work.w, work.h, right - left);
    (
        left,
        right,
        anchor_ask_beside_dock(dock, size.0, work),
        size,
    )
}

pub(super) fn anchor_ask_beside_dock(dock: Rect, width: f64, work: Rect) -> f64 {
    let (left, right, dock_on_left) = ask_bounds_beside_dock(dock, work);
    if dock_on_left {
        left
    } else {
        // Keep the capsule-facing edge fixed even if the window cannot shrink further.
        right - width
    }
}
