//! Click-through transparent guide overlay for `screen_point`.
//!
//! Draws a glowing ring (and optional short plain-language hint pill) over a
//! target control without stealing focus or blocking clicks, then fades away
//! automatically after `duration_sec`.

use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::Result;

#[cfg(target_os = "macos")]
use std::thread;
#[cfg(target_os = "macos")]
use std::time::Duration;

// Layout helpers are exercised on every OS in unit tests; the live overlay
// window is macOS-only, so non-macOS lib builds would otherwise flag them dead.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
const RING_SIZE: f64 = 48.0;
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
const RING_PAD: f64 = 10.0;
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
const HINT_HEIGHT: f64 = 28.0;
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
const HINT_GAP: f64 = 8.0;
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
const HINT_MIN_WIDTH: f64 = 84.0;
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
const HINT_MAX_WIDTH: f64 = 280.0;
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
const MAX_HINT_CHARS: usize = 32;

static OVERLAY_GEN: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub struct OverlayLayout {
    /// Window frame in AppKit bottom-left screen coordinates.
    pub panel: Rect,
    /// Ring view frame inside the panel (AppKit view coordinates).
    pub ring: Rect,
    /// Optional hint pill frame inside the panel.
    pub hint: Option<Rect>,
    /// Cleaned, length-bounded hint label.
    pub hint_text: String,
}

/// Clean and bound the hint label so the pill stays a compact single line.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub fn clean_hint(raw: &str) -> String {
    let joined: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = joined.chars();
    let head: String = chars.by_ref().take(MAX_HINT_CHARS).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

/// Compute panel and subview frames from top-left Quartz global coordinates.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub fn compute_overlay_layout(
    global_x: f64,
    global_y: f64,
    primary_screen_h: f64,
    raw_hint: &str,
) -> OverlayLayout {
    let hint_text = clean_hint(raw_hint);
    let ring_box = RING_SIZE + RING_PAD * 2.0;

    if hint_text.is_empty() {
        let appkit_center_y = primary_screen_h - global_y;
        return OverlayLayout {
            panel: Rect {
                x: global_x - ring_box / 2.0,
                y: appkit_center_y - ring_box / 2.0,
                w: ring_box,
                h: ring_box,
            },
            ring: Rect {
                x: RING_PAD,
                y: RING_PAD,
                w: RING_SIZE,
                h: RING_SIZE,
            },
            hint: None,
            hint_text,
        };
    }

    // Estimate width generously for CJK (wide) + Latin glyphs.
    let approx_px: f64 = hint_text
        .chars()
        .map(|c| if c.is_ascii() { 8.5 } else { 14.5 })
        .sum::<f64>()
        + 24.0;
    let hint_w = approx_px.clamp(HINT_MIN_WIDTH, HINT_MAX_WIDTH);
    let panel_w = ring_box.max(hint_w);
    let panel_h = ring_box + HINT_GAP + HINT_HEIGHT;

    let appkit_center_y = primary_screen_h - global_y;
    let place_above = appkit_center_y - ring_box / 2.0 - HINT_GAP - HINT_HEIGHT < 16.0;

    let (panel_y, ring_y, hint_y) = if place_above {
        (
            appkit_center_y - ring_box / 2.0,
            RING_PAD,
            ring_box + HINT_GAP,
        )
    } else {
        (
            appkit_center_y - ring_box / 2.0 - HINT_GAP - HINT_HEIGHT,
            HINT_HEIGHT + HINT_GAP + RING_PAD,
            0.0,
        )
    };

    OverlayLayout {
        panel: Rect {
            x: global_x - panel_w / 2.0,
            y: panel_y,
            w: panel_w,
            h: panel_h,
        },
        ring: Rect {
            x: (panel_w - RING_SIZE) / 2.0,
            y: ring_y,
            w: RING_SIZE,
            h: RING_SIZE,
        },
        hint: Some(Rect {
            x: (panel_w - hint_w) / 2.0,
            y: hint_y,
            w: hint_w,
            h: HINT_HEIGHT,
        }),
        hint_text,
    }
}

/// Visual state of the click-through companion ring overlay.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OverlayState {
    #[default]
    Point,
    Working,
    Done,
    Paused,
    Error,
    Listening,
    Thinking,
}

#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub type Rgba = (f64, f64, f64, f64);

impl OverlayState {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "working" => Self::Working,
            "done" => Self::Done,
            "paused" => Self::Paused,
            "error" => Self::Error,
            "listening" => Self::Listening,
            "thinking" => Self::Thinking,
            _ => Self::Point,
        }
    }

    #[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
    pub fn ring_rgba(self) -> (Rgba, Rgba) {
        match self {
            Self::Point => ((1.0, 0.35, 0.21, 0.96), (1.0, 0.35, 0.21, 0.14)),
            Self::Working => ((0.20, 0.56, 1.0, 0.96), (0.20, 0.56, 1.0, 0.16)),
            Self::Done => ((0.18, 0.78, 0.45, 0.96), (0.18, 0.78, 0.45, 0.16)),
            Self::Paused => ((0.96, 0.68, 0.14, 0.96), (0.96, 0.68, 0.14, 0.18)),
            Self::Error => ((0.94, 0.24, 0.24, 0.96), (0.94, 0.24, 0.24, 0.20)),
            Self::Listening => ((0.10, 0.72, 0.92, 0.96), (0.10, 0.72, 0.92, 0.16)),
            Self::Thinking => ((0.58, 0.42, 0.96, 0.96), (0.58, 0.42, 0.96, 0.16)),
        }
    }
}

/// Show a click-through guide ring at global top-left coordinates `(global_x, global_y)`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn show_point(global_x: f64, global_y: f64, hint: &str, duration_sec: f64) -> Result<()> {
    show_status(
        "point",
        global_x,
        global_y,
        hint,
        duration_sec.clamp(2.0, 15.0),
    );
    Ok(())
}

/// Show a multi-state click-through companion ring at global top-left coordinates.
pub fn show_status(state: &str, global_x: f64, global_y: f64, hint: &str, duration_sec: f64) {
    let parsed = OverlayState::parse(state);
    let duration_sec = duration_sec.clamp(0.5, 15.0);
    let gen = OVERLAY_GEN.fetch_add(1, Ordering::SeqCst) + 1;

    #[cfg(target_os = "macos")]
    {
        mac::show(parsed, global_x, global_y, hint);
        thread::spawn(move || {
            thread::sleep(Duration::from_secs_f64(duration_sec));
            if OVERLAY_GEN.load(Ordering::SeqCst) == gen {
                mac::hide();
            }
        });
    }

    #[cfg(not(target_os = "macos"))]
    {
        let _ = (parsed, global_x, global_y, hint, duration_sec, gen);
    }
}

/// Immediately hide any visible guide ring.
pub fn dismiss() {
    OVERLAY_GEN.fetch_add(1, Ordering::SeqCst);
    #[cfg(target_os = "macos")]
    mac::hide();
}

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::{c_void, CString};
    use std::sync::atomic::{AtomicUsize, Ordering};

    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2::{msg_send, MainThreadMarker};
    use objc2_app_kit::{NSPanel, NSView, NSWindow, NSWindowStyleMask};
    use objc2_foundation::{NSPoint as CGPoint, NSRect as CGRect, NSSize as CGSize};

    use super::{compute_overlay_layout, OverlayLayout, Rect};

    static PANEL_PTR: AtomicUsize = AtomicUsize::new(0);

    struct ShowPayload {
        state: super::OverlayState,
        global_x: f64,
        global_y: f64,
        hint: String,
    }

    pub fn show(state: super::OverlayState, global_x: f64, global_y: f64, hint: &str) {
        let payload = Box::new(ShowPayload {
            state,
            global_x,
            global_y,
            hint: hint.to_string(),
        });
        unsafe {
            dispatch_async_f(
                &_dispatch_main_q as *const _ as *mut c_void,
                Box::into_raw(payload).cast(),
                show_on_main,
            );
        }
    }

    pub fn hide() {
        unsafe {
            dispatch_async_f(
                &_dispatch_main_q as *const _ as *mut c_void,
                std::ptr::null_mut(),
                hide_on_main,
            );
        }
    }

    fn cg_rect(r: &Rect) -> CGRect {
        CGRect::new(CGPoint::new(r.x, r.y), CGSize::new(r.w, r.h))
    }

    fn primary_screen_height() -> f64 {
        #[link(name = "ApplicationServices", kind = "framework")]
        extern "C" {
            fn CGMainDisplayID() -> u32;
            fn CGDisplayBounds(display: u32) -> CGRect;
        }
        let bounds = unsafe { CGDisplayBounds(CGMainDisplayID()) };
        if bounds.size.height > 0.0 {
            bounds.size.height
        } else {
            900.0
        }
    }

    fn ensure_panel(mtm: MainThreadMarker) -> *mut NSPanel {
        let existing = PANEL_PTR.load(Ordering::SeqCst);
        if existing != 0 {
            return existing as *mut NSPanel;
        }
        let panel: Retained<NSPanel> = unsafe {
            let alloc = objc2::MainThreadOnly::alloc(mtm);
            msg_send![
                alloc,
                initWithContentRect: CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(64.0, 64.0)),
                styleMask: NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
                backing: 2usize, // NSBackingStoreBuffered
                defer: false
            ]
        };
        let win: &NSWindow = unsafe { &*(&*panel as *const NSPanel as *const NSWindow) };
        panel.setFloatingPanel(true);
        panel.setWorksWhenModal(true);
        win.setHidesOnDeactivate(false);
        win.setCanHide(false);
        win.setOpaque(false);
        win.setHasShadow(false);
        win.setMovable(false);
        win.setIgnoresMouseEvents(true);
        unsafe {
            // NSStatusWindowLevel (25) floats above normal app windows and menus.
            let _: () = msg_send![win, setLevel: 25isize];
            // CanJoinAllSpaces (1<<0) | Stationary (1<<4) | IgnoresCycle (1<<6) | FullScreenAuxiliary (1<<8)
            // so the ring remains visible on fullscreen apps and secondary macOS Spaces.
            let behavior: usize = (1 << 0) | (1 << 4) | (1 << 6) | (1 << 8);
            let _: () = msg_send![win, setCollectionBehavior: behavior];
            if let Some(color_cls) = AnyClass::get(c"NSColor") {
                let clear: *mut AnyObject = msg_send![color_cls, clearColor];
                let _: () = msg_send![win, setBackgroundColor: clear];
            }
        }
        let raw = Retained::into_raw(panel);
        PANEL_PTR.store(raw as usize, Ordering::SeqCst);
        raw
    }

    unsafe fn make_color_cg(r: f64, g: f64, b: f64, a: f64) -> *mut c_void {
        let Some(color_cls) = AnyClass::get(c"NSColor") else {
            return std::ptr::null_mut();
        };
        let ns_color: *mut AnyObject =
            msg_send![color_cls, colorWithSRGBRed: r, green: g, blue: b, alpha: a];
        if ns_color.is_null() {
            return std::ptr::null_mut();
        }
        msg_send![ns_color, CGColor]
    }

    unsafe fn make_ns_string(text: &str) -> *mut AnyObject {
        let Some(str_cls) = AnyClass::get(c"NSString") else {
            return std::ptr::null_mut();
        };
        let Ok(cstr) = CString::new(text) else {
            return std::ptr::null_mut();
        };
        msg_send![str_cls, stringWithUTF8String: cstr.as_ptr()]
    }

    fn build_content_view(
        mtm: MainThreadMarker,
        layout: &OverlayLayout,
        state: super::OverlayState,
    ) -> Retained<NSView> {
        let root_rect = CGRect::new(
            CGPoint::new(0.0, 0.0),
            CGSize::new(layout.panel.w, layout.panel.h),
        );
        let root: Retained<NSView> =
            unsafe { msg_send![objc2::MainThreadOnly::alloc(mtm), initWithFrame: root_rect] };

        // Glowing guide ring
        let ring: Retained<NSView> = unsafe {
            msg_send![objc2::MainThreadOnly::alloc(mtm), initWithFrame: cg_rect(&layout.ring)]
        };
        unsafe {
            let _: () = msg_send![&*ring, setWantsLayer: true];
            let layer: *mut AnyObject = msg_send![&*ring, layer];
            if !layer.is_null() {
                let radius = layout.ring.w / 2.0;
                let ((br, bg, bb, ba), (fr, fg, fb, fa)) = state.ring_rgba();
                let border_cg = make_color_cg(br, bg, bb, ba);
                let fill_cg = make_color_cg(fr, fg, fb, fa);
                let _: () = msg_send![layer, setCornerRadius: radius];
                let _: () = msg_send![layer, setBorderWidth: 3.5f64];
                if !border_cg.is_null() {
                    let _: () = msg_send![layer, setBorderColor: border_cg];
                }
                if !fill_cg.is_null() {
                    let _: () = msg_send![layer, setBackgroundColor: fill_cg];
                }
            }
            let _: () = msg_send![&*root, addSubview: &*ring];
        }

        // Optional plain-language hint pill
        if let Some(hint_rect) = &layout.hint {
            let pill: Retained<NSView> = unsafe {
                msg_send![objc2::MainThreadOnly::alloc(mtm), initWithFrame: cg_rect(hint_rect)]
            };
            unsafe {
                let _: () = msg_send![&*pill, setWantsLayer: true];
                let layer: *mut AnyObject = msg_send![&*pill, layer];
                if !layer.is_null() {
                    let bg_cg = make_color_cg(0.11, 0.11, 0.12, 0.92);
                    let border_cg = make_color_cg(1.0, 1.0, 1.0, 0.16);
                    let _: () = msg_send![layer, setCornerRadius: 10.0f64];
                    let _: () = msg_send![layer, setBorderWidth: 1.0f64];
                    if !bg_cg.is_null() {
                        let _: () = msg_send![layer, setBackgroundColor: bg_cg];
                    }
                    if !border_cg.is_null() {
                        let _: () = msg_send![layer, setBorderColor: border_cg];
                    }
                }
                if let Some(tf_cls) = AnyClass::get(c"NSTextField") {
                    let label_rect = CGRect::new(
                        CGPoint::new(8.0, 4.0),
                        CGSize::new((hint_rect.w - 16.0).max(10.0), hint_rect.h - 8.0),
                    );
                    let tf: *mut AnyObject = msg_send![tf_cls, alloc];
                    let tf: *mut AnyObject = msg_send![tf, initWithFrame: label_rect];
                    if !tf.is_null() {
                        let ns_text = make_ns_string(&layout.hint_text);
                        if !ns_text.is_null() {
                            let _: () = msg_send![tf, setStringValue: ns_text];
                        }
                        let _: () = msg_send![tf, setBezeled: false];
                        let _: () = msg_send![tf, setDrawsBackground: false];
                        let _: () = msg_send![tf, setEditable: false];
                        let _: () = msg_send![tf, setSelectable: false];
                        let _: () = msg_send![tf, setAlignment: 1isize]; // NSTextAlignmentCenter
                        if let Some(color_cls) = AnyClass::get(c"NSColor") {
                            let white: *mut AnyObject = msg_send![color_cls, whiteColor];
                            let _: () = msg_send![tf, setTextColor: white];
                        }
                        if let Some(font_cls) = AnyClass::get(c"NSFont") {
                            let font: *mut AnyObject =
                                msg_send![font_cls, systemFontOfSize: 13.0f64, weight: 0.23f64];
                            if !font.is_null() {
                                let _: () = msg_send![tf, setFont: font];
                            }
                        }
                        let _: () = msg_send![&*pill, addSubview: tf];
                    }
                }
                let _: () = msg_send![&*root, addSubview: &*pill];
            }
        }

        root
    }

    extern "C" fn show_on_main(ctx: *mut c_void) {
        if ctx.is_null() {
            return;
        }
        let payload = unsafe { Box::from_raw(ctx.cast::<ShowPayload>()) };
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let screen_h = primary_screen_height();
        let layout =
            compute_overlay_layout(payload.global_x, payload.global_y, screen_h, &payload.hint);
        let panel_ptr = ensure_panel(mtm);
        if panel_ptr.is_null() {
            return;
        }
        let win: &NSWindow = unsafe { &*(panel_ptr as *const NSWindow) };
        let content = build_content_view(mtm, &layout, payload.state);
        win.setContentView(Some(&content));
        unsafe {
            let _: () = msg_send![win, setFrame: cg_rect(&layout.panel), display: true];
            let _: () = msg_send![win, orderFrontRegardless];
        }
    }

    extern "C" fn hide_on_main(_ctx: *mut c_void) {
        let ptr = PANEL_PTR.load(Ordering::SeqCst);
        if ptr == 0 {
            return;
        }
        let win: &NSWindow = unsafe { &*(ptr as *const NSWindow) };
        win.orderOut(None);
    }

    #[link(name = "System")]
    extern "C" {
        static _dispatch_main_q: c_void;
        fn dispatch_async_f(
            queue: *mut c_void,
            context: *mut c_void,
            work: extern "C" fn(*mut c_void),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_hint_trims_and_caps_long_text() {
        assert_eq!(clean_hint("  点这里   打开  "), "点这里 打开");
        let long = "这是一段非常非常非常非常非常非常非常非常非常非常非常非常非常长的提示语";
        let cleaned = clean_hint(long);
        assert!(cleaned.ends_with('…'));
        assert_eq!(cleaned.chars().count(), MAX_HINT_CHARS + 1);
    }

    #[test]
    fn ring_only_layout_centers_on_target_point() {
        let layout = compute_overlay_layout(300.0, 200.0, 900.0, "");
        assert!(layout.hint.is_none());
        let center_x = layout.panel.x + layout.ring.x + layout.ring.w / 2.0;
        let center_y = layout.panel.y + layout.ring.y + layout.ring.h / 2.0;
        assert!((center_x - 300.0).abs() < 0.01);
        assert!((center_y - 700.0).abs() < 0.01);
    }

    #[test]
    fn hint_layout_places_pill_below_or_above_near_bottom_edge() {
        let normal = compute_overlay_layout(400.0, 300.0, 900.0, "点这里打开深色模式");
        let hint = normal.hint.as_ref().expect("hint rect");
        assert!(
            hint.y < normal.ring.y,
            "normally pill sits below ring in AppKit coords"
        );

        // Near bottom of screen (global_y = 885 on 900pt screen => appkit_y = 15)
        let near_bottom = compute_overlay_layout(400.0, 885.0, 900.0, "点这里");
        let hint_above = near_bottom.hint.as_ref().expect("hint rect");
        assert!(
            hint_above.y > near_bottom.ring.y,
            "near bottom edge pill flips above ring"
        );
    }
}
