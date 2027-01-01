//! Native AppKit unfold/fold for windows opened from the side capsule.
//!
//! A hidden NSWindow does not let WKWebView commit a transparent CSS frame
//! before macOS shows it, so a CSS opacity animation flashes the opaque
//! window first. Animating the NSWindow's own alpha and frame is composited
//! by WindowServer, so the window is transparent before it ever appears.
//!
//! The Ask window slides a short distance out of the capsule edge. The
//! toolbox (`main`) grows out of the capsule with a GPU layer transform:
//! the NSWindow stays at its final full frame, so WKWebView never resizes,
//! reflows or shows untiled white gaps while the content scales.

use std::collections::HashMap;
use std::sync::Mutex;

use block2::RcBlock;
use objc2::msg_send;
use objc2::runtime::{AnyClass, AnyObject};

#[path = "dock_anchor_grow.rs"]
mod grow;
use grow::{grow_fold, grow_unfold, is_toolbox, settle_growth};
use objc2_app_kit::NSWindow;
use objc2_foundation::NSRect;

const UNFOLD_SECS: f64 = 0.22;
const FOLD_SECS: f64 = 0.16;
const UNFOLD_SHIFT: f64 = 28.0;
const FOLD_SHIFT: f64 = 22.0;

/// Resting (unshifted) frame of each Ask window, so an interrupted fold never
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
fn animate_group(
    ns: &NSWindow,
    duration: f64,
    ease_out: bool,
    body: impl FnOnce(*mut AnyObject),
    completion: Option<RcBlock<dyn Fn()>>,
) {
    let Some(cls) = AnyClass::get(c"NSAnimationContext") else {
        return;
    };
    unsafe {
        let _: () = msg_send![cls, beginGrouping];
        let context: *mut AnyObject = msg_send![cls, currentContext];
        if !context.is_null() {
            let _: () = msg_send![context, setDuration: duration];
            if ease_out {
                if let Some(timing_cls) = AnyClass::get(c"CAMediaTimingFunction") {
                    let name = objc2_foundation::NSString::from_str("easeOut");
                    let timing: *mut AnyObject = msg_send![timing_cls, functionWithName: &*name];
                    if !timing.is_null() {
                        let _: () = msg_send![context, setTimingFunction: timing];
                    }
                }
            }
            if let Some(block) = completion.as_ref() {
                let _: () = msg_send![context, setCompletionHandler: &**block];
            }
        }
        let animator: *mut AnyObject = msg_send![ns, animator];
        if !animator.is_null() {
            body(animator);
        }
        let _: () = msg_send![cls, endGrouping];
    }
}

fn slide_group(ns: &NSWindow, duration: f64, body: impl FnOnce(*mut AnyObject)) {
    animate_group(ns, duration, false, body, None);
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

/// Tao queues resizing and moving for a later turn of the main queue.
/// Apply the intended outer frame now so placement and unfolding agree.
pub(crate) fn sync_frame(window: &tauri::WebviewWindow, x: f64, y: f64, w: f64, h: f64) {
    if objc2::MainThreadMarker::new().is_none() {
        return;
    }
    let Some(ns) = ns_window(window) else {
        return;
    };
    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGMainDisplayID() -> u32;
        fn CGDisplayPixelsHigh(display: u32) -> usize;
    }
    // Match tao's conversion between top-left and AppKit screen coordinates.
    let primary_h = unsafe { CGDisplayPixelsHigh(CGMainDisplayID()) as f64 };
    let frame = NSRect::new(
        objc2_foundation::NSPoint::new(x, primary_h - y - h),
        objc2_foundation::NSSize::new(w, h),
    );
    if ns.frame() != frame {
        ns.setFrame_display(frame, false);
    }
}

/// Configure the toolbox surface before it is first shown, including when
/// the user folds a toolbox that was opened from the tray.
pub(crate) fn prepare_main_surface(window: &tauri::WebviewWindow) {
    if objc2::MainThreadMarker::new().is_none() {
        let target = window.clone();
        let _ = window.run_on_main_thread(move || prepare_main_surface(&target));
        return;
    }
    if let Some(ns) = ns_window(window) {
        grow::prepare_surface(ns);
    }
}

pub(super) fn prepare_hidden_alpha(window: &tauri::WebviewWindow) {
    let Some(ns) = ns_window(window) else {
        return;
    };
    if is_toolbox(window) {
        settle_growth(ns);
        grow::prepare_surface(ns);
    } else if let Some(rest) = take_rest(window.label()) {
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
    if is_toolbox(window) {
        settle_growth(ns);
    } else if let Some(rest) = take_rest(window.label()) {
        ns.setFrame_display(rest, false);
    }
    ns.setAlphaValue(1.0);
}

/// Slide and fade the window in from the capsule edge into its current frame.
/// The toolbox grows from the capsule instead.
pub(super) fn animate_unfold(window: &tauri::WebviewWindow, dock_on_left: Option<bool>) {
    if is_toolbox(window) {
        grow_unfold(window);
        return;
    }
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
    slide_group(ns, UNFOLD_SECS, |animator| unsafe {
        let _: () = msg_send![animator, setAlphaValue: 1.0_f64];
        let _: () = msg_send![animator, setFrame: target, display: true];
    });
}

/// Slide and fade the window toward the capsule edge. The caller hides it
/// afterwards and then calls `restore_alpha`.
pub(super) fn animate_fold(window: &tauri::WebviewWindow, dock_on_left: Option<bool>) {
    if is_toolbox(window) {
        grow_fold(window);
        return;
    }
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
    slide_group(ns, FOLD_SECS, |animator| unsafe {
        let _: () = msg_send![animator, setAlphaValue: 0.0_f64];
        let _: () = msg_send![animator, setFrame: end, display: true];
    });
}
