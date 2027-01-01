//! Toolbox (\`main\`) growth out of the side capsule, as a GPU layer transform.
//!
//! The NSWindow stays at its final full frame for the whole animation, so
//! WKWebView never resizes or reflows and never shows untiled white gaps.
//! The frame view's layer is scaled and translated onto the capsule's live
//! rectangle, then grows to full size. AppKit's own anchor and position are
//! only read, never changed.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use block2::RcBlock;
use objc2::encode::{Encode, Encoding, RefEncode};
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2_app_kit::{NSView, NSWindow};
use objc2_foundation::{NSPoint, NSRect, NSString};

use super::{ns_window, reduce_motion};

const GROW_UNFOLD_SECS: f64 = 0.22;
const GROW_FOLD_SECS: f64 = crate::dock_anchor::FOLD_MS as f64 / 1000.0;
/// Transparent margin between the dock window edge and the visible capsule.
const CAPSULE_INSET: f64 = 8.0;
const GROW_KEY: &str = "dock-toolbox-grow";

#[derive(Clone, Copy)]
struct Growth {
    shadow: bool,
}

static GROWTH: Mutex<Option<Growth>> = Mutex::new(None);
/// Bumped by every toolbox animation, so a stale completion never settles a newer one.
static GROWTH_GEN: AtomicU64 = AtomicU64::new(0);

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Transform3D {
    m: [f64; 16],
}

unsafe impl Encode for Transform3D {
    const ENCODING: Encoding = Encoding::Struct("CATransform3D", &[<f64 as Encode>::ENCODING; 16]);
}

unsafe impl RefEncode for Transform3D {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Self::ENCODING);
}

impl Transform3D {
    fn identity() -> Self {
        let mut m = [0.0; 16];
        m[0] = 1.0;
        m[5] = 1.0;
        m[10] = 1.0;
        m[15] = 1.0;
        Self { m }
    }
}

pub(super) fn is_toolbox(window: &tauri::WebviewWindow) -> bool {
    window.label() == "main"
}

fn growth() -> Option<Growth> {
    GROWTH.lock().ok().and_then(|guard| *guard)
}

fn set_growth(value: Option<Growth>) {
    if let Ok(mut guard) = GROWTH.lock() {
        *guard = value;
    }
}

/// The window's frame view (theme frame): it holds the rounded chrome, the
/// traffic lights and the web view, so scaling it scales the whole window.
fn frame_layer(ns: &NSWindow) -> Option<Retained<AnyObject>> {
    let content = ns.contentView()?;
    let frame_view = unsafe { content.superview() }.unwrap_or(content);
    let view: &NSView = &frame_view;
    unsafe {
        let mut layer: *mut AnyObject = msg_send![view, layer];
        if layer.is_null() {
            view.setWantsLayer(true);
            layer = msg_send![view, layer];
        }
        Retained::retain(layer)
    }
}

/// Apply model changes without Core Animation's implicit default animation.
fn without_implicit_actions(body: impl FnOnce()) {
    let cls = AnyClass::get(c"CATransaction");
    unsafe {
        if let Some(cls) = cls {
            let _: () = msg_send![cls, begin];
            let _: () = msg_send![cls, setDisableActions: true];
        }
        body();
        if let Some(cls) = cls {
            let _: () = msg_send![cls, commit];
        }
    }
}

fn set_layer_transform(layer: &AnyObject, transform: Transform3D) {
    unsafe {
        let _: () = msg_send![layer, setTransform: transform];
    }
}

/// Transform the layer is showing right now, mid-animation if one is running.
fn presented_transform(layer: &AnyObject) -> Transform3D {
    unsafe {
        let presented: *mut AnyObject = msg_send![layer, presentationLayer];
        if presented.is_null() {
            msg_send![layer, transform]
        } else {
            msg_send![presented, transform]
        }
    }
}

fn presented_opacity(layer: &AnyObject) -> f32 {
    unsafe {
        let presented: *mut AnyObject = msg_send![layer, presentationLayer];
        if presented.is_null() {
            msg_send![layer, opacity]
        } else {
            msg_send![presented, opacity]
        }
    }
}

fn remove_grow_animation(layer: &AnyObject) {
    unsafe {
        let key = NSString::from_str(GROW_KEY);
        let _: () = msg_send![layer, removeAnimationForKey: &*key];
    }
}

#[derive(Clone, Copy)]
struct Pose {
    transform: Transform3D,
    opacity: f32,
}

impl Pose {
    fn rest() -> Self {
        Self {
            transform: Transform3D::identity(),
            opacity: 1.0,
        }
    }

    fn capsule(transform: Transform3D) -> Self {
        Self {
            transform,
            opacity: 0.0,
        }
    }
}

/// Transform and opacity share one Core Animation clock and one timing curve.
/// Must be called inside a CATransaction.
unsafe fn play_animation(layer: &AnyObject, from: Pose, to: Pose, folding: bool) {
    unsafe {
        remove_grow_animation(layer);
        set_layer_transform(layer, to.transform);
        let _: () = msg_send![layer, setOpacity: to.opacity];
        let (Some(anim_cls), Some(group_cls), Some(value_cls), Some(number_cls), Some(array_cls)) = (
            AnyClass::get(c"CABasicAnimation"),
            AnyClass::get(c"CAAnimationGroup"),
            AnyClass::get(c"NSValue"),
            AnyClass::get(c"NSNumber"),
            AnyClass::get(c"NSArray"),
        ) else {
            return;
        };
        let duration = if folding {
            GROW_FOLD_SECS
        } else {
            GROW_UNFOLD_SECS
        };
        let transform_key = NSString::from_str("transform");
        let opacity_key = NSString::from_str("opacity");
        let transform: *mut AnyObject = msg_send![anim_cls, animationWithKeyPath: &*transform_key];
        let opacity: *mut AnyObject = msg_send![anim_cls, animationWithKeyPath: &*opacity_key];
        let group: *mut AnyObject = msg_send![group_cls, animation];
        if transform.is_null() || opacity.is_null() || group.is_null() {
            return;
        }
        let from_transform: *mut AnyObject =
            msg_send![value_cls, valueWithCATransform3D: from.transform];
        let to_transform: *mut AnyObject =
            msg_send![value_cls, valueWithCATransform3D: to.transform];
        let from_opacity: *mut AnyObject = msg_send![number_cls, numberWithFloat: from.opacity];
        let to_opacity: *mut AnyObject = msg_send![number_cls, numberWithFloat: to.opacity];
        for (anim, start, end) in [
            (transform, from_transform, to_transform),
            (opacity, from_opacity, to_opacity),
        ] {
            let _: () = msg_send![anim, setFromValue: start];
            let _: () = msg_send![anim, setToValue: end];
            let _: () = msg_send![anim, setDuration: duration];
        }
        let items = [transform, opacity];
        let animations: *mut AnyObject =
            msg_send![array_cls, arrayWithObjects: items.as_ptr(), count: items.len()];
        let _: () = msg_send![group, setAnimations: animations];
        let _: () = msg_send![group, setDuration: duration];
        if let Some(timing_cls) = AnyClass::get(c"CAMediaTimingFunction") {
            let timing = timing_function(timing_cls, folding);
            if !timing.is_null() {
                let _: () = msg_send![group, setTimingFunction: timing];
            }
        }
        let fill = NSString::from_str("both");
        let _: () = msg_send![group, setFillMode: &*fill];
        if folding {
            // Keep the folded window invisible until it has been hidden.
            let _: () = msg_send![group, setRemovedOnCompletion: false];
        }
        let grow_key = NSString::from_str(GROW_KEY);
        let _: () = msg_send![layer, addAnimation: group, forKey: &*grow_key];
    }
}

unsafe fn timing_function(timing_cls: &AnyClass, folding: bool) -> *mut AnyObject {
    type FunctionWithControlPoints = unsafe extern "C" fn(
        *const AnyClass,
        objc2::runtime::Sel,
        f32,
        f32,
        f32,
        f32,
    ) -> *mut AnyObject;
    extern "C" {
        fn objc_msgSend();
    }
    // The selector has four Objective-C arguments, three of them unnamed.
    let send: FunctionWithControlPoints =
        std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
    // Unfold decelerates into place; fold moves smoothly into the capsule
    // without a long decelerating tail.
    let (x1, y1, x2, y2) = if folding {
        (0.4, 0.0, 0.2, 1.0)
    } else {
        (0.22, 1.0, 0.36, 1.0)
    };
    send(
        timing_cls,
        objc2::sel!(functionWithControlPoints::::),
        x1,
        y1,
        x2,
        y2,
    )
}

/// Keep the backing surface transparent for the lifetime of the toolbox.
/// The web content paints the opaque page, and the native shadow follows it.
/// Avoid switching surfaces when a visible window starts to fold.
pub(super) fn prepare_surface(ns: &NSWindow) {
    unsafe {
        if ns.isOpaque() {
            ns.setOpaque(false);
        }
        if let Some(cls) = AnyClass::get(c"NSColor") {
            let clear: *mut AnyObject = msg_send![cls, clearColor];
            let current: *mut AnyObject = msg_send![ns, backgroundColor];
            let same: bool = if current.is_null() {
                false
            } else {
                msg_send![current, isEqual: clear]
            };
            if !same {
                let _: () = msg_send![ns, setBackgroundColor: clear];
            }
        }
    }
}

/// Begin an animation inside the caller's CATransaction. Only the native
/// shadow changes: it would otherwise remain at the full window size.
fn begin_growth(ns: &NSWindow) {
    if growth().is_some() {
        return;
    }
    prepare_surface(ns);
    let shadow = ns.hasShadow();
    set_growth(Some(Growth { shadow }));
    if shadow {
        ns.setHasShadow(false);
    }
}

/// Restore the resting layer and native shadow, keeping the surface transparent.
pub(super) fn settle_growth(ns: &NSWindow) {
    GROWTH_GEN.fetch_add(1, Ordering::SeqCst);
    let Some(state) = growth() else {
        return;
    };
    without_implicit_actions(|| {
        if let Some(layer) = frame_layer(ns) {
            remove_grow_animation(&layer);
            set_layer_transform(&layer, Transform3D::identity());
            unsafe {
                let _: () = msg_send![&*layer, setOpacity: 1.0_f32];
            }
        }
        if state.shadow {
            ns.setHasShadow(true);
            ns.invalidateShadow();
        }
    });
    set_growth(None);
}

/// Visible capsule rect in AppKit screen coordinates (origin bottom-left).
/// Read on every animation; a hidden Dock window keeps its current frame.
fn capsule_rect(window: &tauri::WebviewWindow) -> Option<NSRect> {
    use tauri::Manager;
    let dock = window
        .app_handle()
        .get_webview_window(crate::dock::DOCK_WINDOW_LABEL)?;
    let frame = ns_window(&dock)?.frame();
    let mut rect = frame;
    rect.origin.x += CAPSULE_INSET;
    rect.origin.y += CAPSULE_INSET;
    rect.size.width = (frame.size.width - CAPSULE_INSET * 2.0).max(1.0);
    rect.size.height = (frame.size.height - CAPSULE_INSET * 2.0).max(1.0);
    Some(rect)
}

/// Map the full layer onto the capsule rectangle. Core Animation applies a
/// layer transform around the layer's existing anchor point.
fn collapsed_transform(
    target: NSRect,
    capsule: NSRect,
    bounds: NSRect,
    anchor: NSPoint,
    flipped: bool,
) -> Transform3D {
    let (w, h) = (bounds.size.width, bounds.size.height);
    let dx = bounds.origin.x + capsule.origin.x - target.origin.x;
    let dy = bounds.origin.y
        + if flipped {
            (target.origin.y + target.size.height) - (capsule.origin.y + capsule.size.height)
        } else {
            capsule.origin.y - target.origin.y
        };
    let sx = (capsule.size.width / w.max(1.0)).clamp(0.05, 1.0);
    let sy = (capsule.size.height / h.max(1.0)).clamp(0.05, 1.0);
    let pivot_x = bounds.origin.x + anchor.x * w;
    let pivot_y = bounds.origin.y + anchor.y * h;
    let mut t = Transform3D::identity();
    t.m[0] = sx;
    t.m[5] = sy;
    t.m[12] = dx - bounds.origin.x - (pivot_x - bounds.origin.x) * (1.0 - sx);
    t.m[13] = dy - bounds.origin.y - (pivot_y - bounds.origin.y) * (1.0 - sy);
    t
}

fn live_collapsed_transform(
    window: &tauri::WebviewWindow,
    ns: &NSWindow,
    layer: &AnyObject,
) -> Option<Transform3D> {
    let capsule = capsule_rect(window)?;
    unsafe {
        let bounds: NSRect = msg_send![layer, bounds];
        let anchor: NSPoint = msg_send![layer, anchorPoint];
        // contentsAreFlipped includes flips inherited from ancestor layers.
        let flipped: bool = msg_send![layer, contentsAreFlipped];
        Some(collapsed_transform(
            ns.frame(),
            capsule,
            bounds,
            anchor,
            flipped,
        ))
    }
}

pub(super) fn grow_unfold(window: &tauri::WebviewWindow) {
    let Some(ns) = ns_window(window) else {
        return;
    };
    settle_growth(ns);
    prepare_surface(ns);
    let layer = frame_layer(ns);
    let start = layer
        .as_ref()
        .and_then(|layer| live_collapsed_transform(window, ns, layer));
    let (Some(layer), Some(start), false) = (layer, start, reduce_motion()) else {
        ns.setAlphaValue(1.0);
        return;
    };
    let gen = GROWTH_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let window = window.clone();
    let completion = RcBlock::new(move || {
        if GROWTH_GEN.load(Ordering::SeqCst) != gen {
            return;
        }
        if let Some(ns) = ns_window(&window) {
            settle_growth(ns);
        }
    });
    without_implicit_actions(|| unsafe {
        if let Some(cls) = AnyClass::get(c"CATransaction") {
            let _: () = msg_send![cls, setCompletionBlock: &*completion];
        }
        begin_growth(ns);
        play_animation(&layer, Pose::capsule(start), Pose::rest(), false);
        // The layer is already fully transparent, so revealing the window
        // here cannot flash the full-size toolbox.
        ns.setAlphaValue(1.0);
    });
}

pub(super) fn grow_fold(window: &tauri::WebviewWindow) {
    let Some(ns) = ns_window(window) else {
        return;
    };
    GROWTH_GEN.fetch_add(1, Ordering::SeqCst);
    let layer = frame_layer(ns);
    let end = layer
        .as_ref()
        .and_then(|layer| live_collapsed_transform(window, ns, layer));
    let (Some(layer), Some(end), false) = (layer, end, reduce_motion()) else {
        ns.setAlphaValue(0.0);
        return;
    };
    let from = if growth().is_some() {
        Pose {
            transform: presented_transform(&layer),
            opacity: presented_opacity(&layer),
        }
    } else {
        Pose::rest()
    };
    without_implicit_actions(|| unsafe {
        begin_growth(ns);
        play_animation(&layer, from, Pose::capsule(end), true);
    });
}

#[cfg(test)]
#[path = "dock_anchor_grow_tests.rs"]
mod tests;
