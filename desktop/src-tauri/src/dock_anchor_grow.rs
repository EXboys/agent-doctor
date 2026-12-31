//! Toolbox (\`main\`) growth out of the side capsule, as a GPU layer transform.
//!
//! The NSWindow stays at its final full frame for the whole animation, so
//! WKWebView never resizes or reflows and never shows untiled white gaps.
//! The frame view's layer is scaled and translated onto the capsule's live
//! rectangle, then grows to full size. AppKit's own anchor and position are
//! only read, never changed.

use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use block2::RcBlock;
use objc2::encode::{Encode, Encoding, RefEncode};
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2_app_kit::{NSView, NSWindow};
use objc2_foundation::{NSPoint, NSRect, NSString};

use super::{animate_group, ns_window, reduce_motion};

const GROW_UNFOLD_SECS: f64 = 0.22;
const GROW_FOLD_SECS: f64 = 0.16;
/// Transparent margin between the dock window edge and the visible capsule.
const CAPSULE_INSET: f64 = 8.0;
const GROW_KEY: &str = "dock-toolbox-grow";

#[derive(Clone, Copy)]
struct Growth {
    opaque: bool,
    shadow: bool,
}

static GROWTH: Mutex<Option<Growth>> = Mutex::new(None);
/// Bumped by every toolbox animation, so a stale completion never settles a newer one.
static GROWTH_GEN: AtomicU64 = AtomicU64::new(0);

thread_local! {
    /// Original window background, restored after the transparent animation.
    static BACKGROUND: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
}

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

fn remove_grow_animation(layer: &AnyObject) {
    unsafe {
        let key = NSString::from_str(GROW_KEY);
        let _: () = msg_send![layer, removeAnimationForKey: &*key];
    }
}

fn play_transform(layer: &AnyObject, from: Transform3D, to: Transform3D, duration: f64) {
    without_implicit_actions(|| unsafe {
        remove_grow_animation(layer);
        set_layer_transform(layer, to);
        let (Some(anim_cls), Some(value_cls)) = (
            AnyClass::get(c"CABasicAnimation"),
            AnyClass::get(c"NSValue"),
        ) else {
            return;
        };
        let key = NSString::from_str("transform");
        let anim: *mut AnyObject = msg_send![anim_cls, animationWithKeyPath: &*key];
        if anim.is_null() {
            return;
        }
        let from_value: *mut AnyObject = msg_send![value_cls, valueWithCATransform3D: from];
        let to_value: *mut AnyObject = msg_send![value_cls, valueWithCATransform3D: to];
        let _: () = msg_send![anim, setFromValue: from_value];
        let _: () = msg_send![anim, setToValue: to_value];
        let _: () = msg_send![anim, setDuration: duration];
        if let Some(timing_cls) = AnyClass::get(c"CAMediaTimingFunction") {
            let timing = timing_function(timing_cls);
            if !timing.is_null() {
                let _: () = msg_send![anim, setTimingFunction: timing];
            }
        }
        let backwards = NSString::from_str("backwards");
        let _: () = msg_send![anim, setFillMode: &*backwards];
        let grow_key = NSString::from_str(GROW_KEY);
        let _: () = msg_send![layer, addAnimation: anim, forKey: &*grow_key];
    });
}

unsafe fn timing_function(timing_cls: &AnyClass) -> *mut AnyObject {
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
    send(
        timing_cls,
        objc2::sel!(functionWithControlPoints::::),
        0.22,
        1.0,
        0.36,
        1.0,
    )
}

fn begin_growth(ns: &NSWindow) {
    if growth().is_some() {
        return;
    }
    set_growth(Some(Growth {
        opaque: ns.isOpaque(),
        shadow: ns.hasShadow(),
    }));
    unsafe {
        let previous: *mut AnyObject = msg_send![ns, backgroundColor];
        BACKGROUND.with(|bg| *bg.borrow_mut() = Retained::retain(previous));
        ns.setOpaque(false);
        if let Some(cls) = AnyClass::get(c"NSColor") {
            let clear: *mut AnyObject = msg_send![cls, clearColor];
            let _: () = msg_send![ns, setBackgroundColor: clear];
        }
    }
    if growth().is_some_and(|state| state.shadow) {
        ns.setHasShadow(false);
    }
}

/// Put back the resting layer transform, opacity, background and shadow.
pub(super) fn settle_growth(ns: &NSWindow) {
    GROWTH_GEN.fetch_add(1, Ordering::SeqCst);
    let Some(state) = growth() else {
        return;
    };
    without_implicit_actions(|| {
        if let Some(layer) = frame_layer(ns) {
            remove_grow_animation(&layer);
            set_layer_transform(&layer, Transform3D::identity());
        }
    });
    ns.setOpaque(state.opaque);
    if let Some(background) = BACKGROUND.with(|bg| bg.borrow_mut().take()) {
        unsafe {
            let _: () = msg_send![ns, setBackgroundColor: &*background];
        }
    }
    if state.shadow {
        ns.setHasShadow(true);
        ns.invalidateShadow();
    }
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
    let layer = frame_layer(ns);
    let start = layer
        .as_ref()
        .and_then(|layer| live_collapsed_transform(window, ns, layer));
    let (Some(layer), Some(start), false) = (layer, start, reduce_motion()) else {
        ns.setAlphaValue(1.0);
        return;
    };
    begin_growth(ns);
    let gen = GROWTH_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    play_transform(&layer, start, Transform3D::identity(), GROW_UNFOLD_SECS);
    ns.setAlphaValue(0.0);

    let window = window.clone();
    let completion = RcBlock::new(move || {
        if GROWTH_GEN.load(Ordering::SeqCst) != gen {
            return;
        }
        if let Some(ns) = ns_window(&window) {
            settle_growth(ns);
        }
    });
    animate_group(
        ns,
        GROW_UNFOLD_SECS,
        true,
        |animator| unsafe {
            let _: () = msg_send![animator, setAlphaValue: 1.0_f64];
        },
        Some(completion),
    );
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
        presented_transform(&layer)
    } else {
        Transform3D::identity()
    };
    begin_growth(ns);
    play_transform(&layer, from, end, GROW_FOLD_SECS);
    animate_group(
        ns,
        GROW_FOLD_SECS,
        true,
        |animator| unsafe {
            let _: () = msg_send![animator, setAlphaValue: 0.0_f64];
        },
        None,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_foundation::NSSize;

    fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
        NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
    }

    fn map(t: Transform3D, bounds: NSRect, anchor: NSPoint, x: f64, y: f64) -> (f64, f64) {
        let px = bounds.origin.x + anchor.x * bounds.size.width;
        let py = bounds.origin.y + anchor.y * bounds.size.height;
        (
            t.m[0] * (x - px) + px + t.m[12],
            t.m[5] * (y - py) + py + t.m[13],
        )
    }

    #[test]
    fn unfold_starts_exactly_on_the_live_capsule() {
        let target = rect(18.0, 60.0, 420.0, 800.0);
        let bounds = rect(0.0, 0.0, 420.0, 800.0);
        let capsules = [
            (18.0, 570.0),   // top-left
            (18.0, 68.0),    // bottom-left
            (300.0, 320.0),  // middle-left
            (1400.0, 570.0), // top-right
            (1400.0, 68.0),  // bottom-right
        ];
        for (cx, cy) in capsules {
            for flipped in [false, true] {
                for anchor in [NSPoint::new(0.0, 0.0), NSPoint::new(0.5, 0.5)] {
                    let capsule = rect(cx, cy, 56.0, 282.0);
                    let t = collapsed_transform(target, capsule, bounds, anchor, flipped);
                    let dx = cx - target.origin.x;
                    let dy = if flipped {
                        860.0 - (cy + 282.0)
                    } else {
                        cy - 60.0
                    };
                    let a = map(t, bounds, anchor, 0.0, 0.0);
                    let b = map(t, bounds, anchor, 420.0, 800.0);
                    for (actual, expected) in
                        [(a.0, dx), (a.1, dy), (b.0, dx + 56.0), (b.1, dy + 282.0)]
                    {
                        assert!((actual - expected).abs() < 1e-6, "{actual} != {expected}");
                    }
                }
            }
        }
    }
}
