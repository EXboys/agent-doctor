//! Native AppKit unfold/fold for windows opened from the side capsule.
//!
//! A hidden NSWindow does not let WKWebView commit a transparent CSS frame
//! before macOS shows it, so a CSS opacity animation flashes the opaque
//! window first. Animating the NSWindow's own alpha and frame is composited
//! by WindowServer, so the window is transparent before it ever appears.

use std::collections::HashMap;
use std::sync::Mutex;

use objc2::msg_send;
use objc2::runtime::{AnyClass, AnyObject};
use objc2_app_kit::NSWindow;
use objc2_foundation::NSRect;

const UNFOLD_SECS: f64 = 0.22;
const FOLD_SECS: f64 = 0.16;
const UNFOLD_SHIFT: f64 = 28.0;
const FOLD_SHIFT: f64 = 22.0;

/// Resting (unshifted) frame of each window, so an interrupted fold never
/// leaves the next open offset toward the capsule.
static REST_FRAMES: Mutex<Option<HashMap<String, NSRect>>> = Mutex::new(None);

fn ns_window(window: &tauri::WebviewWindow) -> Option<&NSWindow> {
    let ptr = window.ns_window().ok()?;
    if ptr.is_null() {
        return None;
    }
    // The NSWindow lives as long as the Tauri window, which the caller holds.
    Some(unsafe { &*ptr.cast::<NSWindow>() })
}

fn reduce_motion() -> bool {
    let Some(cls) = AnyClass::get(c"NSWorkspace") else {
        return false;
    };
    unsafe {
        let workspace: *mut AnyObject = msg_send![cls, sharedWorkspace];
        if workspace.is_null() {
            return false;
        }
        msg_send![workspace, accessibilityDisplayShouldReduceMotion]
    }
}

fn shift_for(dock_on_left: Option<bool>, amount: f64) -> f64 {
    match dock_on_left {
        Some(true) => -amount,
        Some(false) => amount,
        None => 0.0,
    }
}

fn shifted(frame: NSRect, dx: f64) -> NSRect {
    let mut next = frame;
    next.origin.x += dx;
    next
}

fn remember_rest(label: &str, frame: NSRect) {
    if let Ok(mut guard) = REST_FRAMES.lock() {
        guard
            .get_or_insert_with(HashMap::new)
            .insert(label.to_string(), frame);
    }
}

fn take_rest(label: &str) -> Option<NSRect> {
    REST_FRAMES
        .lock()
        .ok()
        .and_then(|mut guard| guard.as_mut().and_then(|map| map.remove(label)))
}

/// Run `body` with the animator proxy inside an NSAnimationContext group.
fn animate_group(ns: &NSWindow, duration: f64, body: impl FnOnce(*mut AnyObject)) {
    let Some(cls) = AnyClass::get(c"NSAnimationContext") else {
        return;
    };
    unsafe {
        let _: () = msg_send![cls, beginGrouping];
        let context: *mut AnyObject = msg_send![cls, currentContext];
        if !context.is_null() {
            let _: () = msg_send![context, setDuration: duration];
        }
        let animator: *mut AnyObject = msg_send![ns, animator];
        if !animator.is_null() {
            body(animator);
        }
        let _: () = msg_send![cls, endGrouping];
    }
}

/// Logical (point) size of the AppKit window frame.
pub(super) fn frame_size(window: &tauri::WebviewWindow) -> (f64, f64) {
    match ns_window(window) {
        Some(ns) => {
            let size = ns.frame().size;
            (size.width, size.height)
        }
        None => (0.0, 0.0),
    }
}

/// Make the window fully transparent while it is still hidden, before `show()`.
/// Also puts back the resting frame if a fold was interrupted mid-slide.
pub(super) fn prepare_hidden_alpha(window: &tauri::WebviewWindow) {
    let Some(ns) = ns_window(window) else {
        return;
    };
    if let Some(rest) = take_rest(window.label()) {
        ns.setFrame_display(rest, false);
    }
    ns.setAlphaValue(0.0);
}

/// Undo the transparent state after the window is hidden, or when it is
/// opened from a path that does not animate (tray, menu, shortcut).
pub(super) fn restore_alpha(window: &tauri::WebviewWindow) {
    let Some(ns) = ns_window(window) else {
        return;
    };
    if let Some(rest) = take_rest(window.label()) {
        ns.setFrame_display(rest, false);
    }
    ns.setAlphaValue(1.0);
}

/// Slide and fade the window in from the capsule edge into its current frame.
pub(super) fn animate_unfold(window: &tauri::WebviewWindow, dock_on_left: Option<bool>) {
    let Some(ns) = ns_window(window) else {
        return;
    };
    let _ = take_rest(window.label());
    let target = ns.frame();
    if reduce_motion() {
        ns.setFrame_display(target, true);
        ns.setAlphaValue(1.0);
        return;
    }
    let start = shifted(target, shift_for(dock_on_left, UNFOLD_SHIFT));
    ns.setFrame_display(start, false);
    ns.setAlphaValue(0.0);
    animate_group(ns, UNFOLD_SECS, |animator| unsafe {
        let _: () = msg_send![animator, setAlphaValue: 1.0_f64];
        let _: () = msg_send![animator, setFrame: target, display: true];
    });
}

/// Slide and fade the window toward the capsule edge. The caller hides it
/// afterwards and then calls `restore_alpha`.
pub(super) fn animate_fold(window: &tauri::WebviewWindow, dock_on_left: Option<bool>) {
    let Some(ns) = ns_window(window) else {
        return;
    };
    let start = ns.frame();
    remember_rest(window.label(), start);
    if reduce_motion() {
        ns.setAlphaValue(0.0);
        return;
    }
    let end = shifted(start, shift_for(dock_on_left, FOLD_SHIFT));
    animate_group(ns, FOLD_SECS, |animator| unsafe {
        let _: () = msg_send![animator, setAlphaValue: 0.0_f64];
        let _: () = msg_send![animator, setFrame: end, display: true];
    });
}
