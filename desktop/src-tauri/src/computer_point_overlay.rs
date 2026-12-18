//! Click-through companion overlay ("The Drop") for computer-use & `screen_point`.
//!
//! Renders a glossy, state-colored teardrop cursor companion (plus an optional
//! frosted white floating pill with plain-language status text, expanding halos,
//! and a target ring in `point` / preview mode) without stealing focus, blocking
//! clicks, or appearing in verification screenshots (`NSWindowSharingNone`).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

use anyhow::Result;

#[cfg(target_os = "macos")]
use std::thread;
#[cfg(target_os = "macos")]
use std::time::Duration;
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
const RING_SIZE: f64 = 48.0;
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
const DROP_SIZE: f64 = 28.0;
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
const PANEL_PAD: f64 = 20.0;
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
const HINT_HEIGHT: f64 = 30.0;
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
const HINT_GAP: f64 = 10.0;
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
const HINT_OVERLAP: f64 = 12.0;
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
const HINT_MIN_WIDTH: f64 = 76.0;
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
const HINT_MAX_WIDTH: f64 = 272.0;
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
const MAX_HINT_CHARS: usize = 28;
/// Small offset so the companion drop sits neatly beside the system pointer hotspot.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
const CURSOR_NUDGE: f64 = 4.0;

static OVERLAY_GEN: AtomicU64 = AtomicU64::new(0);
static ARMED_KEEP_ALIVE: AtomicBool = AtomicBool::new(false);
static PIN_UNTIL_MS: AtomicU64 = AtomicU64::new(0);
static IDLE_HINT: Mutex<String> = Mutex::new(String::new());

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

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
    /// Optional target ring frame inside the panel (centered on the anchor).
    pub ring: Option<Rect>,
    /// Teardrop glyph frame inside the panel (AppKit view coordinates).
    pub drop: Rect,
    /// Optional frosted white hint pill frame inside the panel.
    pub hint: Option<Rect>,
    /// True when the companion pill was placed to the left of the drop.
    pub pill_left: bool,
    /// Anchor coordinates inside the panel's AppKit view (used for lightweight `move_to`).
    pub anchor_x: f64,
    pub anchor_y: f64,
    /// Cleaned, length-bounded hint label.
    pub hint_text: String,
}

/// Visual state of the click-through companion overlay.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OverlayState {
    #[default]
    Point,
    Idle,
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
            "idle" => Self::Idle,
            "working" => Self::Working,
            "done" => Self::Done,
            "paused" => Self::Paused,
            "error" => Self::Error,
            "listening" => Self::Listening,
            "thinking" => Self::Thinking,
            _ => Self::Point,
        }
    }

    /// `(primary_fill, soft_tint, glow_shadow)` for the teardrop & rings.
    #[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
    pub fn palette(self) -> (Rgba, Rgba, Rgba) {
        match self {
            Self::Point | Self::Working | Self::Idle => (
                (1.0, 0.353, 0.173, 1.0),
                (1.0, 0.353, 0.173, 0.14),
                (1.0, 0.31, 0.12, 0.48),
            ),
            Self::Thinking => (
                (0.486, 0.361, 1.0, 1.0),
                (0.486, 0.361, 1.0, 0.14),
                (0.42, 0.28, 0.96, 0.44),
            ),
            Self::Listening => (
                (0.055, 0.647, 0.914, 1.0),
                (0.055, 0.647, 0.914, 0.14),
                (0.02, 0.56, 0.86, 0.46),
            ),
            Self::Paused => (
                (0.961, 0.620, 0.043, 1.0),
                (0.961, 0.620, 0.043, 0.16),
                (0.88, 0.52, 0.0, 0.42),
            ),
            Self::Done => (
                (0.133, 0.773, 0.369, 1.0),
                (0.133, 0.773, 0.369, 0.15),
                (0.08, 0.68, 0.30, 0.44),
            ),
            Self::Error => (
                (0.937, 0.267, 0.267, 1.0),
                (0.937, 0.267, 0.267, 0.18),
                (0.86, 0.16, 0.16, 0.46),
            ),
        }
    }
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

#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn estimate_pill_width(text: &str, extra_pad: f64) -> f64 {
    let approx: f64 = text
        .chars()
        .map(|c| if c.is_ascii() { 7.8 } else { 13.8 })
        .sum::<f64>()
        + extra_pad;
    approx.clamp(HINT_MIN_WIDTH, HINT_MAX_WIDTH)
}

/// Compute panel and subview frames from top-left Quartz global coordinates.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub fn compute_overlay_layout(
    state: OverlayState,
    global_x: f64,
    global_y: f64,
    screen_w: f64,
    screen_h: f64,
    raw_hint: &str,
) -> OverlayLayout {
    let hint_text = clean_hint(raw_hint);
    let appkit_y = screen_h - global_y;

    if state == OverlayState::Point {
        let ring_box = RING_SIZE + PANEL_PAD * 2.0;
        let (panel_w, panel_h, ring_y, hint_rect) = if hint_text.is_empty() {
            (ring_box, ring_box, PANEL_PAD, None)
        } else {
            let hint_w = estimate_pill_width(&hint_text, 28.0);
            let pw = ring_box.max(hint_w + PANEL_PAD * 2.0);
            let ph = ring_box + HINT_GAP + HINT_HEIGHT;
            let place_above = appkit_y - ring_box / 2.0 - HINT_GAP - HINT_HEIGHT < 16.0;
            let (ry, hy) = if place_above {
                (PANEL_PAD, PANEL_PAD + RING_SIZE + HINT_GAP)
            } else {
                (PANEL_PAD + HINT_HEIGHT + HINT_GAP, PANEL_PAD)
            };
            (
                pw,
                ph,
                ry,
                Some(Rect {
                    x: (pw - hint_w) / 2.0,
                    y: hy,
                    w: hint_w,
                    h: HINT_HEIGHT,
                }),
            )
        };
        let ring_x = (panel_w - RING_SIZE) / 2.0;
        let anchor_x = ring_x + RING_SIZE / 2.0;
        let anchor_y = ring_y + RING_SIZE / 2.0;
        // Perch the teardrop at the bottom-right rim pointing straight into the ring center.
        let drop = Rect {
            x: anchor_x + RING_SIZE * 0.22,
            y: anchor_y - RING_SIZE * 0.22 - DROP_SIZE + 6.0,
            w: DROP_SIZE,
            h: DROP_SIZE,
        };
        return OverlayLayout {
            panel: Rect {
                x: global_x - anchor_x,
                y: appkit_y - anchor_y,
                w: panel_w,
                h: panel_h,
            },
            ring: Some(Rect {
                x: ring_x,
                y: ring_y,
                w: RING_SIZE,
                h: RING_SIZE,
            }),
            drop,
            hint: hint_rect,
            pill_left: false,
            anchor_x,
            anchor_y,
            hint_text,
        };
    }

    // Companion layout: teardrop tip anchored right beside (global_x, global_y),
    // with an optional frosted white floating pill nestled behind its side.
    let tip_in_drop_x = DROP_SIZE * 0.16;
    let tip_in_drop_y = DROP_SIZE * 0.84;

    if hint_text.is_empty() {
        let body = RING_SIZE.max(DROP_SIZE);
        let size = body + PANEL_PAD * 2.0;
        let drop_x = PANEL_PAD + (body - DROP_SIZE) / 2.0;
        let drop_y = PANEL_PAD + (body - DROP_SIZE) / 2.0;
        let anchor_x = drop_x + tip_in_drop_x;
        let anchor_y = drop_y + tip_in_drop_y;
        return OverlayLayout {
            panel: Rect {
                x: global_x + CURSOR_NUDGE - anchor_x,
                y: appkit_y - CURSOR_NUDGE - anchor_y,
                w: size,
                h: size,
            },
            ring: Some(Rect {
                x: anchor_x - RING_SIZE / 2.0,
                y: anchor_y - RING_SIZE / 2.0,
                w: RING_SIZE,
                h: RING_SIZE,
            }),
            drop: Rect {
                x: drop_x,
                y: drop_y,
                w: DROP_SIZE,
                h: DROP_SIZE,
            },
            hint: None,
            pill_left: false,
            anchor_x,
            anchor_y,
            hint_text,
        };
    }

    let hint_w = estimate_pill_width(&hint_text, 34.0 + HINT_OVERLAP * 0.5);
    let content_w = DROP_SIZE + hint_w - HINT_OVERLAP;
    let content_h = RING_SIZE.max(HINT_HEIGHT).max(DROP_SIZE);
    let panel_w = content_w + PANEL_PAD * 2.0;
    let panel_h = content_h + PANEL_PAD * 2.0;

    let flip_left = screen_w > 0.0 && (global_x + CURSOR_NUDGE + content_w + 16.0 > screen_w);
    let (drop_x, pill_x) = if flip_left {
        (PANEL_PAD + hint_w - HINT_OVERLAP, PANEL_PAD)
    } else {
        (PANEL_PAD, PANEL_PAD + DROP_SIZE - HINT_OVERLAP)
    };
    let drop_y = PANEL_PAD + (content_h - DROP_SIZE) / 2.0;
    let pill_y = PANEL_PAD + (content_h - HINT_HEIGHT) / 2.0;
    let anchor_x = drop_x + tip_in_drop_x;
    let anchor_y = drop_y + tip_in_drop_y;

    OverlayLayout {
        panel: Rect {
            x: global_x + CURSOR_NUDGE - anchor_x,
            y: appkit_y - CURSOR_NUDGE - anchor_y,
            w: panel_w,
            h: panel_h,
        },
        ring: Some(Rect {
            x: anchor_x - RING_SIZE / 2.0,
            y: anchor_y - RING_SIZE / 2.0,
            w: RING_SIZE,
            h: RING_SIZE,
        }),
        drop: Rect {
            x: drop_x,
            y: drop_y,
            w: DROP_SIZE,
            h: DROP_SIZE,
        },
        hint: Some(Rect {
            x: pill_x,
            y: pill_y,
            w: hint_w,
            h: HINT_HEIGHT,
        }),
        pill_left: flip_left,
        anchor_x,
        anchor_y,
        hint_text,
    }
}

/// Control whether timed overlays revert to the calm `thinking` companion
/// instead of vanishing completely while a computer-use run is still armed.
pub fn set_armed_keep_alive(armed: bool, idle_hint: &str) {
    ARMED_KEEP_ALIVE.store(armed, Ordering::SeqCst);
    if let Ok(mut guard) = IDLE_HINT.lock() {
        guard.clear();
        guard.push_str(idle_hint);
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

/// Show a multi-state click-through companion overlay at global top-left coordinates.
pub fn show_status(state: &str, global_x: f64, global_y: f64, hint: &str, duration_sec: f64) {
    let parsed = OverlayState::parse(state);
    let duration_sec = duration_sec.clamp(0.45, 15.0);
    let gen = OVERLAY_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let pin_ms = (duration_sec * 1000.0) as u64;
    PIN_UNTIL_MS.store(now_epoch_ms().saturating_add(pin_ms), Ordering::SeqCst);

    #[cfg(target_os = "macos")]
    {
        mac::show(parsed, global_x, global_y, hint);
        thread::spawn(move || {
            thread::sleep(Duration::from_secs_f64(duration_sec));
            if OVERLAY_GEN.load(Ordering::SeqCst) != gen {
                return;
            }
            if ARMED_KEEP_ALIVE.load(Ordering::SeqCst) && !matches!(parsed, OverlayState::Paused) {
                let fallback = IDLE_HINT.lock().map(|g| g.clone()).unwrap_or_default();
                PIN_UNTIL_MS.store(0, Ordering::SeqCst);
                let (cx, cy) = mac::current_cursor_pos().unwrap_or((global_x, global_y));
                mac::show(OverlayState::Thinking, cx, cy, &fallback);
            } else {
                mac::hide();
            }
        });
    }

    #[cfg(not(target_os = "macos"))]
    {
        let _ = (parsed, global_x, global_y, hint, duration_sec, gen);
    }
}

/// Show the companion overlay persistently until the next update or [`dismiss`].
pub fn show_persistent(state: &str, global_x: f64, global_y: f64, hint: &str) {
    let parsed = OverlayState::parse(state);
    OVERLAY_GEN.fetch_add(1, Ordering::SeqCst);
    PIN_UNTIL_MS.store(0, Ordering::SeqCst);

    #[cfg(target_os = "macos")]
    {
        mac::show(parsed, global_x, global_y, hint);
    }

    #[cfg(not(target_os = "macos"))]
    {
        let _ = (parsed, global_x, global_y, hint);
    }
}

/// Smoothly glide the already-visible companion overlay to track the cursor
/// without rebuilding layers or restarting animations. Ignored while pinned
/// to an explicit target action (e.g. a click or error badge).
pub fn move_to(global_x: f64, global_y: f64) {
    if now_epoch_ms() < PIN_UNTIL_MS.load(Ordering::SeqCst) {
        return;
    }
    #[cfg(target_os = "macos")]
    mac::move_to(global_x, global_y);

    #[cfg(not(target_os = "macos"))]
    let _ = (global_x, global_y);
}

/// Immediately hide any visible companion overlay.
pub fn dismiss() {
    OVERLAY_GEN.fetch_add(1, Ordering::SeqCst);
    PIN_UNTIL_MS.store(0, Ordering::SeqCst);
    #[cfg(target_os = "macos")]
    mac::hide();
}

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::{c_void, CString};
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2::{msg_send, MainThreadMarker};
    use objc2_app_kit::{NSPanel, NSView, NSWindow, NSWindowStyleMask};
    use objc2_foundation::{NSPoint as CGPoint, NSRect as CGRect, NSSize as CGSize};

    use super::{
        compute_overlay_layout, OverlayLayout, OverlayState, Rect, CURSOR_NUDGE, HINT_OVERLAP,
    };

    static PANEL_PTR: AtomicUsize = AtomicUsize::new(0);
    static PANEL_VISIBLE: AtomicBool = AtomicBool::new(false);
    static ANCHOR_X_BITS: AtomicU64 = AtomicU64::new(0);
    static ANCHOR_Y_BITS: AtomicU64 = AtomicU64::new(0);
    static PANEL_IS_POINT: AtomicBool = AtomicBool::new(false);

    struct ShowPayload {
        state: OverlayState,
        global_x: f64,
        global_y: f64,
        hint: String,
    }

    struct MovePayload {
        global_x: f64,
        global_y: f64,
    }

    pub fn show(state: OverlayState, global_x: f64, global_y: f64, hint: &str) {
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

    pub fn move_to(global_x: f64, global_y: f64) {
        if !PANEL_VISIBLE.load(Ordering::Relaxed) || PANEL_IS_POINT.load(Ordering::Relaxed) {
            return;
        }
        let payload = Box::new(MovePayload { global_x, global_y });
        unsafe {
            dispatch_async_f(
                &_dispatch_main_q as *const _ as *mut c_void,
                Box::into_raw(payload).cast(),
                move_on_main,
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

    pub fn current_cursor_pos() -> Option<(f64, f64)> {
        #[repr(C)]
        struct RawPoint {
            x: f64,
            y: f64,
        }
        #[link(name = "CoreGraphics", kind = "framework")]
        extern "C" {
            fn CGEventCreate(source: *const c_void) -> *const c_void;
            fn CGEventGetLocation(event: *const c_void) -> RawPoint;
        }
        #[link(name = "CoreFoundation", kind = "framework")]
        extern "C" {
            fn CFRelease(value: *const c_void);
        }
        unsafe {
            let ev = CGEventCreate(std::ptr::null());
            if ev.is_null() {
                return None;
            }
            let pt = CGEventGetLocation(ev);
            CFRelease(ev);
            Some((pt.x, pt.y))
        }
    }

    fn cg_rect(r: &Rect) -> CGRect {
        CGRect::new(CGPoint::new(r.x, r.y), CGSize::new(r.w, r.h))
    }

    fn primary_screen_size() -> (f64, f64) {
        #[link(name = "ApplicationServices", kind = "framework")]
        extern "C" {
            fn CGMainDisplayID() -> u32;
            fn CGDisplayBounds(display: u32) -> CGRect;
        }
        let bounds = unsafe { CGDisplayBounds(CGMainDisplayID()) };
        let w = if bounds.size.width > 0.0 {
            bounds.size.width
        } else {
            1440.0
        };
        let h = if bounds.size.height > 0.0 {
            bounds.size.height
        } else {
            900.0
        };
        (w, h)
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
            // CanJoinAllSpaces | Stationary | IgnoresCycle | FullScreenAuxiliary
            let behavior: usize = (1 << 0) | (1 << 4) | (1 << 6) | (1 << 8);
            let _: () = msg_send![win, setCollectionBehavior: behavior];
            // NSWindowSharingNone (0) keeps the companion out of verification screenshots.
            let _: () = msg_send![win, setSharingType: 0isize];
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

    unsafe fn center_layer_anchor(layer: *mut AnyObject, rect: &Rect) {
        let _: () = msg_send![layer, setAnchorPoint: CGPoint::new(0.5, 0.5)];
        let _: () = msg_send![
            layer,
            setPosition: CGPoint::new(rect.x + rect.w / 2.0, rect.y + rect.h / 2.0)
        ];
    }

    unsafe fn ns_number_f64(val: f64) -> *mut AnyObject {
        let Some(cls) = AnyClass::get(c"NSNumber") else {
            return std::ptr::null_mut();
        };
        msg_send![cls, numberWithDouble: val]
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn apply_basic_anim(
        layer: *mut AnyObject,
        key_path: &str,
        from: f64,
        to: f64,
        duration: f64,
        repeat: bool,
        autoreverses: bool,
        anim_key: &str,
    ) {
        let Some(anim_cls) = AnyClass::get(c"CABasicAnimation") else {
            return;
        };
        let kp = make_ns_string(key_path);
        let ak = make_ns_string(anim_key);
        let from_v = ns_number_f64(from);
        let to_v = ns_number_f64(to);
        if kp.is_null() || ak.is_null() || from_v.is_null() || to_v.is_null() {
            return;
        }
        let anim: *mut AnyObject = msg_send![anim_cls, animationWithKeyPath: kp];
        if anim.is_null() {
            return;
        }
        let _: () = msg_send![anim, setFromValue: from_v];
        let _: () = msg_send![anim, setToValue: to_v];
        let _: () = msg_send![anim, setDuration: duration];
        let _: () = msg_send![anim, setAutoreverses: autoreverses];
        if repeat {
            let _: () = msg_send![anim, setRepeatCount: f32::INFINITY];
        }
        if let Some(tf_cls) = AnyClass::get(c"CAMediaTimingFunction") {
            let name = make_ns_string("easeInEaseOut");
            if !name.is_null() {
                let tf: *mut AnyObject = msg_send![tf_cls, functionWithName: name];
                if !tf.is_null() {
                    let _: () = msg_send![anim, setTimingFunction: tf];
                }
            }
        }
        let _: () = msg_send![layer, addAnimation: anim, forKey: ak];
    }

    unsafe fn apply_error_shake(layer: *mut AnyObject) {
        let (Some(anim_cls), Some(arr_cls)) = (
            AnyClass::get(c"CAKeyframeAnimation"),
            AnyClass::get(c"NSMutableArray"),
        ) else {
            return;
        };
        let kp = make_ns_string("transform.translation.x");
        let ak = make_ns_string("dropShake");
        if kp.is_null() || ak.is_null() {
            return;
        }
        let values: *mut AnyObject = msg_send![arr_cls, array];
        if values.is_null() {
            return;
        }
        for offset in [0.0, -7.0, 7.0, -5.0, 5.0, -2.0, 2.0, 0.0] {
            let num = ns_number_f64(offset);
            if !num.is_null() {
                let _: () = msg_send![values, addObject: num];
            }
        }
        let anim: *mut AnyObject = msg_send![anim_cls, animationWithKeyPath: kp];
        if anim.is_null() {
            return;
        }
        let _: () = msg_send![anim, setValues: values];
        let _: () = msg_send![anim, setDuration: 0.36f64];
        let _: () = msg_send![layer, addAnimation: anim, forKey: ak];
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGPathCreateMutable() -> *mut c_void;
        fn CGPathMoveToPoint(path: *mut c_void, m: *const c_void, x: f64, y: f64);
        fn CGPathAddLineToPoint(path: *mut c_void, m: *const c_void, x: f64, y: f64);
        #[allow(clippy::too_many_arguments)]
        fn CGPathAddCurveToPoint(
            path: *mut c_void,
            m: *const c_void,
            cp1x: f64,
            cp1y: f64,
            cp2x: f64,
            cp2y: f64,
            x: f64,
            y: f64,
        );
        fn CGPathCloseSubpath(path: *mut c_void);
        fn CGPathRelease(path: *const c_void);
    }

    fn rot_drop(nx: f64, ny: f64, size: f64) -> (f64, f64) {
        // Rotate upright teardrop 40° CCW so the sharp tip points top-left (~10:30).
        const COS_T: f64 = 0.766_044_443_118_978;
        const SIN_T: f64 = 0.642_787_609_686_539_3;
        let rx = nx * COS_T - ny * SIN_T;
        let ry = nx * SIN_T + ny * COS_T;
        let half = size * 0.5;
        let scale = size * 0.48;
        (half + rx * scale, half + ry * scale)
    }

    unsafe fn teardrop_path(size: f64) -> *mut c_void {
        let p = CGPathCreateMutable();
        if p.is_null() {
            return p;
        }
        let m = std::ptr::null();
        let (x0, y0) = rot_drop(0.0, 1.0, size);
        let (c1x, c1y) = rot_drop(0.0, 0.50, size);
        let (c2x, c2y) = rot_drop(0.76, 0.08, size);
        let (x1, y1) = rot_drop(0.76, -0.30, size);
        let (c3x, c3y) = rot_drop(0.76, -0.74, size);
        let (c4x, c4y) = rot_drop(0.42, -1.0, size);
        let (x2, y2) = rot_drop(0.0, -1.0, size);
        let (c5x, c5y) = rot_drop(-0.42, -1.0, size);
        let (c6x, c6y) = rot_drop(-0.76, -0.74, size);
        let (x3, y3) = rot_drop(-0.76, -0.30, size);
        let (c7x, c7y) = rot_drop(-0.76, 0.08, size);
        let (c8x, c8y) = rot_drop(0.0, 0.50, size);

        CGPathMoveToPoint(p, m, x0, y0);
        CGPathAddCurveToPoint(p, m, c1x, c1y, c2x, c2y, x1, y1);
        CGPathAddCurveToPoint(p, m, c3x, c3y, c4x, c4y, x2, y2);
        CGPathAddCurveToPoint(p, m, c5x, c5y, c6x, c6y, x3, y3);
        CGPathAddCurveToPoint(p, m, c7x, c7y, c8x, c8y, x0, y0);
        CGPathCloseSubpath(p);
        p
    }

    unsafe fn new_shape_layer(bounds: CGRect) -> *mut AnyObject {
        let Some(cls) = AnyClass::get(c"CAShapeLayer") else {
            return std::ptr::null_mut();
        };
        let layer: *mut AnyObject = msg_send![cls, layer];
        if !layer.is_null() {
            let _: () = msg_send![layer, setFrame: bounds];
            let _: () = msg_send![layer, setContentsScale: 2.0f64];
        }
        layer
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn add_halo_ring(
        mtm: MainThreadMarker,
        root: &NSView,
        ring_rect: &Rect,
        color: (f64, f64, f64),
        duration: f64,
        from_scale: f64,
        to_scale: f64,
        delay: f64,
        suffix: &str,
    ) {
        let halo: Retained<NSView> =
            msg_send![objc2::MainThreadOnly::alloc(mtm), initWithFrame: cg_rect(ring_rect)];
        let _: () = msg_send![&*halo, setWantsLayer: true];
        let layer: *mut AnyObject = msg_send![&*halo, layer];
        if !layer.is_null() {
            center_layer_anchor(layer, ring_rect);
            let _: () = msg_send![layer, setCornerRadius: ring_rect.w / 2.0];
            let _: () = msg_send![layer, setBorderWidth: 2.0f64];
            let border_cg = make_color_cg(color.0, color.1, color.2, 0.72);
            if !border_cg.is_null() {
                let _: () = msg_send![layer, setBorderColor: border_cg];
            }
            if delay > 0.0 {
                let _: () = msg_send![layer, setTimeOffset: delay];
            }
            apply_basic_anim(
                layer,
                "transform.scale",
                from_scale,
                to_scale,
                duration,
                true,
                false,
                &format!("dropHaloScale{suffix}"),
            );
            apply_basic_anim(
                layer,
                "opacity",
                0.62,
                0.0,
                duration,
                true,
                false,
                &format!("dropHaloFade{suffix}"),
            );
        }
        let _: () = msg_send![root, addSubview: &*halo];
    }

    unsafe fn add_drop_detail_layer(
        parent: *mut AnyObject,
        bounds: CGRect,
        size: f64,
        state: OverlayState,
    ) {
        let glyph = new_shape_layer(bounds);
        if glyph.is_null() {
            return;
        }
        let path = CGPathCreateMutable();
        if path.is_null() {
            return;
        }
        let m = std::ptr::null();
        let (cx, cy) = (size * 0.56, size * 0.44);
        match state {
            OverlayState::Done => {
                CGPathMoveToPoint(path, m, cx - 4.2, cy - 0.2);
                CGPathAddLineToPoint(path, m, cx - 1.2, cy - 3.2);
                CGPathAddLineToPoint(path, m, cx + 4.4, cy + 2.8);
                let stroke = make_color_cg(1.0, 1.0, 1.0, 0.98);
                let _: () = msg_send![glyph, setStrokeColor: stroke];
                let _: () = msg_send![glyph, setFillColor: std::ptr::null::<c_void>()];
                let _: () = msg_send![glyph, setLineWidth: 2.2f64];
            }
            OverlayState::Error => {
                CGPathMoveToPoint(path, m, cx - 3.4, cy + 3.4);
                CGPathAddLineToPoint(path, m, cx + 3.4, cy - 3.4);
                CGPathMoveToPoint(path, m, cx + 3.4, cy + 3.4);
                CGPathAddLineToPoint(path, m, cx - 3.4, cy - 3.4);
                let stroke = make_color_cg(1.0, 1.0, 1.0, 0.98);
                let _: () = msg_send![glyph, setStrokeColor: stroke];
                let _: () = msg_send![glyph, setFillColor: std::ptr::null::<c_void>()];
                let _: () = msg_send![glyph, setLineWidth: 2.2f64];
            }
            OverlayState::Paused => {
                CGPathMoveToPoint(path, m, cx - 2.3, cy + 3.4);
                CGPathAddLineToPoint(path, m, cx - 2.3, cy - 3.4);
                CGPathMoveToPoint(path, m, cx + 2.3, cy + 3.4);
                CGPathAddLineToPoint(path, m, cx + 2.3, cy - 3.4);
                let stroke = make_color_cg(1.0, 1.0, 1.0, 0.98);
                let _: () = msg_send![glyph, setStrokeColor: stroke];
                let _: () = msg_send![glyph, setFillColor: std::ptr::null::<c_void>()];
                let _: () = msg_send![glyph, setLineWidth: 2.3f64];
            }
            _ => {
                // Glossy curved specular highlight inside the upper-left curve of the belly.
                let (s0x, s0y) = rot_drop(0.32, -0.02, size);
                let (sc1x, sc1y) = rot_drop(0.46, -0.26, size);
                let (sc2x, sc2y) = rot_drop(0.38, -0.52, size);
                let (s1x, s1y) = rot_drop(0.20, -0.62, size);
                CGPathMoveToPoint(path, m, s0x, s0y);
                CGPathAddCurveToPoint(path, m, sc1x, sc1y, sc2x, sc2y, s1x, s1y);
                let stroke = make_color_cg(1.0, 1.0, 1.0, 0.48);
                let _: () = msg_send![glyph, setStrokeColor: stroke];
                let _: () = msg_send![glyph, setFillColor: std::ptr::null::<c_void>()];
                let _: () = msg_send![glyph, setLineWidth: 2.0f64];
            }
        }
        let round = make_ns_string("round");
        if !round.is_null() {
            let _: () = msg_send![glyph, setLineCap: round];
            let _: () = msg_send![glyph, setLineJoin: round];
        }
        let _: () = msg_send![glyph, setPath: path as *const c_void];
        CGPathRelease(path as *const c_void);
        let _: () = msg_send![parent, addSublayer: glyph];
    }

    unsafe fn add_motion_streaks(parent: *mut AnyObject, drop: &Rect, color: (f64, f64, f64)) {
        let bounds = CGRect::new(
            CGPoint::new(drop.x - 4.0, drop.y + drop.h - 4.0),
            CGSize::new(drop.w + 8.0, 12.0),
        );
        let streaks = new_shape_layer(bounds);
        if streaks.is_null() {
            return;
        }
        let path = CGPathCreateMutable();
        if path.is_null() {
            return;
        }
        let m = std::ptr::null();
        // Three compact radiating dashes above the drop crown (Freefall-style motion feel).
        for (x0, y0, x1, y1) in [
            (drop.w * 0.36 + 4.0, 2.0, drop.w * 0.30 + 4.0, 7.2),
            (drop.w * 0.54 + 4.0, 3.0, drop.w * 0.56 + 4.0, 8.6),
            (drop.w * 0.72 + 4.0, 1.6, drop.w * 0.80 + 4.0, 6.2),
        ] {
            CGPathMoveToPoint(path, m, x0, y0);
            CGPathAddLineToPoint(path, m, x1, y1);
        }
        let stroke = make_color_cg(color.0, color.1, color.2, 0.9);
        let _: () = msg_send![streaks, setStrokeColor: stroke];
        let _: () = msg_send![streaks, setFillColor: std::ptr::null::<c_void>()];
        let _: () = msg_send![streaks, setLineWidth: 2.0f64];
        let round = make_ns_string("round");
        if !round.is_null() {
            let _: () = msg_send![streaks, setLineCap: round];
        }
        let _: () = msg_send![streaks, setPath: path as *const c_void];
        CGPathRelease(path as *const c_void);
        apply_basic_anim(
            streaks,
            "opacity",
            0.35,
            1.0,
            0.48,
            true,
            true,
            "dropStreakPulse",
        );
        let _: () = msg_send![parent, addSublayer: streaks];
    }

    fn build_content_view(
        mtm: MainThreadMarker,
        layout: &OverlayLayout,
        state: OverlayState,
    ) -> Retained<NSView> {
        let root_rect = CGRect::new(
            CGPoint::new(0.0, 0.0),
            CGSize::new(layout.panel.w, layout.panel.h),
        );
        let root: Retained<NSView> =
            unsafe { msg_send![objc2::MainThreadOnly::alloc(mtm), initWithFrame: root_rect] };
        unsafe {
            let _: () = msg_send![&*root, setWantsLayer: true];
            let root_layer: *mut AnyObject = msg_send![&*root, layer];
            if !root_layer.is_null() {
                let _: () = msg_send![root_layer, setMasksToBounds: false];
            }
        }

        let ((pr, pg, pb, pa), (tr, tg, tb, ta), (gr, gg, gb, ga)) = state.palette();

        // 1. Expanding outer halos & target ring (behind pill and drop).
        if let Some(ring_rect) = &layout.ring {
            unsafe {
                match state {
                    OverlayState::Point => {
                        let ring: Retained<NSView> = msg_send![
                            objc2::MainThreadOnly::alloc(mtm),
                            initWithFrame: cg_rect(ring_rect)
                        ];
                        let _: () = msg_send![&*ring, setWantsLayer: true];
                        let layer: *mut AnyObject = msg_send![&*ring, layer];
                        if !layer.is_null() {
                            center_layer_anchor(layer, ring_rect);
                            let _: () = msg_send![layer, setCornerRadius: ring_rect.w / 2.0];
                            let _: () = msg_send![layer, setBorderWidth: 3.0f64];
                            let bc = make_color_cg(pr, pg, pb, 0.92);
                            let fc = make_color_cg(tr, tg, tb, ta);
                            if !bc.is_null() {
                                let _: () = msg_send![layer, setBorderColor: bc];
                            }
                            if !fc.is_null() {
                                let _: () = msg_send![layer, setBackgroundColor: fc];
                            }
                            apply_basic_anim(
                                layer,
                                "transform.scale",
                                0.94,
                                1.12,
                                1.2,
                                true,
                                true,
                                "pointRingBreathe",
                            );
                        }
                        let _: () = msg_send![&*root, addSubview: &*ring];
                    }
                    OverlayState::Working => {
                        add_halo_ring(
                            mtm,
                            &root,
                            ring_rect,
                            (pr, pg, pb),
                            0.95,
                            0.45,
                            1.32,
                            0.0,
                            "A",
                        );
                    }
                    OverlayState::Listening => {
                        add_halo_ring(
                            mtm,
                            &root,
                            ring_rect,
                            (pr, pg, pb),
                            1.35,
                            0.48,
                            1.48,
                            0.0,
                            "A",
                        );
                        add_halo_ring(
                            mtm,
                            &root,
                            ring_rect,
                            (pr, pg, pb),
                            1.35,
                            0.48,
                            1.48,
                            0.67,
                            "B",
                        );
                    }
                    OverlayState::Thinking => {
                        add_halo_ring(
                            mtm,
                            &root,
                            ring_rect,
                            (pr, pg, pb),
                            1.6,
                            0.55,
                            1.28,
                            0.0,
                            "A",
                        );
                    }
                    _ => {}
                }
            }
        }

        // 2. Frosted white elevated floating pill (placed slightly behind the drop).
        if let Some(hint_rect) = &layout.hint {
            let pill: Retained<NSView> = unsafe {
                msg_send![objc2::MainThreadOnly::alloc(mtm), initWithFrame: cg_rect(hint_rect)]
            };
            unsafe {
                let _: () = msg_send![&*pill, setWantsLayer: true];
                let layer: *mut AnyObject = msg_send![&*pill, layer];
                if !layer.is_null() {
                    let bg_cg = make_color_cg(1.0, 1.0, 1.0, 0.96);
                    let border_cg = make_color_cg(0.06, 0.09, 0.16, 0.09);
                    let shadow_cg = make_color_cg(0.04, 0.06, 0.12, 0.22);
                    let _: () = msg_send![layer, setCornerRadius: hint_rect.h / 2.0];
                    let _: () = msg_send![layer, setBorderWidth: 1.0f64];
                    let _: () = msg_send![layer, setMasksToBounds: false];
                    if !bg_cg.is_null() {
                        let _: () = msg_send![layer, setBackgroundColor: bg_cg];
                    }
                    if !border_cg.is_null() {
                        let _: () = msg_send![layer, setBorderColor: border_cg];
                    }
                    if !shadow_cg.is_null() {
                        let _: () = msg_send![layer, setShadowColor: shadow_cg];
                        let _: () = msg_send![layer, setShadowOpacity: 1.0f32];
                        let _: () = msg_send![layer, setShadowRadius: 12.0f64];
                        let _: () = msg_send![layer, setShadowOffset: CGSize::new(0.0, -4.0)];
                    }
                }
                if let Some(tf_cls) = AnyClass::get(c"NSTextField") {
                    let (pad_left, pad_right, align) = if state == OverlayState::Point {
                        (12.0, 12.0, 1isize) // centered under target ring
                    } else if layout.pill_left {
                        (12.0, HINT_OVERLAP + 8.0, 0isize)
                    } else {
                        (HINT_OVERLAP + 8.0, 12.0, 0isize)
                    };
                    let label_rect = CGRect::new(
                        CGPoint::new(pad_left, 5.5),
                        CGSize::new(
                            (hint_rect.w - pad_left - pad_right).max(16.0),
                            hint_rect.h - 11.0,
                        ),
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
                        let _: () = msg_send![tf, setUsesSingleLineMode: true];
                        let _: () = msg_send![tf, setLineBreakMode: 4isize]; // TruncatingTail
                        let _: () = msg_send![tf, setAlignment: align];
                        if let Some(color_cls) = AnyClass::get(c"NSColor") {
                            let ink: *mut AnyObject = msg_send![
                                color_cls,
                                colorWithSRGBRed: 0.08f64,
                                green: 0.09f64,
                                blue: 0.12f64,
                                alpha: 0.96f64
                            ];
                            if !ink.is_null() {
                                let _: () = msg_send![tf, setTextColor: ink];
                            }
                        }
                        if let Some(font_cls) = AnyClass::get(c"NSFont") {
                            let font: *mut AnyObject =
                                msg_send![font_cls, systemFontOfSize: 12.5f64, weight: 0.23f64];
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

        // 3. Glossy tilted teardrop companion ("The Drop") on top.
        let drop_view: Retained<NSView> = unsafe {
            msg_send![objc2::MainThreadOnly::alloc(mtm), initWithFrame: cg_rect(&layout.drop)]
        };
        unsafe {
            let _: () = msg_send![&*drop_view, setWantsLayer: true];
            let layer: *mut AnyObject = msg_send![&*drop_view, layer];
            if !layer.is_null() {
                center_layer_anchor(layer, &layout.drop);
                let _: () = msg_send![layer, setMasksToBounds: false];
                let local_bounds = CGRect::new(
                    CGPoint::new(0.0, 0.0),
                    CGSize::new(layout.drop.w, layout.drop.h),
                );
                let shape = new_shape_layer(local_bounds);
                if !shape.is_null() {
                    let path = teardrop_path(layout.drop.w);
                    if !path.is_null() {
                        let fill_cg = make_color_cg(pr, pg, pb, pa);
                        let white_cg = make_color_cg(1.0, 1.0, 1.0, 0.98);
                        let glow_cg = make_color_cg(gr, gg, gb, ga);
                        let _: () = msg_send![shape, setPath: path as *const c_void];
                        if !fill_cg.is_null() {
                            let _: () = msg_send![shape, setFillColor: fill_cg];
                        }
                        if !white_cg.is_null() {
                            let _: () = msg_send![shape, setStrokeColor: white_cg];
                        }
                        let _: () = msg_send![shape, setLineWidth: 2.0f64];
                        let round = make_ns_string("round");
                        if !round.is_null() {
                            let _: () = msg_send![shape, setLineJoin: round];
                        }
                        if !glow_cg.is_null() {
                            let _: () = msg_send![shape, setShadowColor: glow_cg];
                            let _: () = msg_send![shape, setShadowOpacity: 1.0f32];
                            let _: () = msg_send![shape, setShadowRadius: 8.0f64];
                            let _: () = msg_send![shape, setShadowOffset: CGSize::new(0.0, -2.5)];
                        }
                        CGPathRelease(path as *const c_void);
                    }
                    let _: () = msg_send![layer, addSublayer: shape];
                }
                add_drop_detail_layer(layer, local_bounds, layout.drop.w, state);

                match state {
                    OverlayState::Point | OverlayState::Idle => {
                        apply_basic_anim(
                            layer,
                            "transform.scale",
                            0.97,
                            1.05,
                            1.35,
                            true,
                            true,
                            "dropBreathe",
                        );
                    }
                    OverlayState::Working | OverlayState::Listening => {
                        apply_basic_anim(
                            layer,
                            "transform.scale",
                            0.94,
                            1.08,
                            0.62,
                            true,
                            true,
                            "dropPulse",
                        );
                    }
                    OverlayState::Thinking => {
                        apply_basic_anim(
                            layer,
                            "opacity",
                            0.78,
                            1.0,
                            0.85,
                            true,
                            true,
                            "dropShimmer",
                        );
                    }
                    OverlayState::Done => {
                        apply_basic_anim(
                            layer,
                            "transform.scale",
                            0.74,
                            1.14,
                            0.18,
                            false,
                            true,
                            "dropPop",
                        );
                    }
                    OverlayState::Error => {
                        apply_error_shake(layer);
                    }
                    OverlayState::Paused => {}
                }
            }
            let _: () = msg_send![&*root, addSubview: &*drop_view];

            if state == OverlayState::Working {
                let root_layer: *mut AnyObject = msg_send![&*root, layer];
                if !root_layer.is_null() {
                    add_motion_streaks(root_layer, &layout.drop, (pr, pg, pb));
                }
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
        let (screen_w, screen_h) = primary_screen_size();
        let layout = compute_overlay_layout(
            payload.state,
            payload.global_x,
            payload.global_y,
            screen_w,
            screen_h,
            &payload.hint,
        );
        let panel_ptr = ensure_panel(mtm);
        if panel_ptr.is_null() {
            return;
        }
        ANCHOR_X_BITS.store(layout.anchor_x.to_bits(), Ordering::Relaxed);
        ANCHOR_Y_BITS.store(layout.anchor_y.to_bits(), Ordering::Relaxed);
        PANEL_IS_POINT.store(payload.state == OverlayState::Point, Ordering::Relaxed);

        let win: &NSWindow = unsafe { &*(panel_ptr as *const NSWindow) };
        let content = build_content_view(mtm, &layout, payload.state);
        win.setContentView(Some(&content));
        let target = cg_rect(&layout.panel);
        let was_visible = PANEL_VISIBLE.swap(true, Ordering::SeqCst);
        unsafe {
            if was_visible {
                if let Some(ctx_cls) = AnyClass::get(c"NSAnimationContext") {
                    let _: () = msg_send![ctx_cls, beginGrouping];
                    let ctx: *mut AnyObject = msg_send![ctx_cls, currentContext];
                    if !ctx.is_null() {
                        let _: () = msg_send![ctx, setDuration: 0.20f64];
                    }
                    let animator: *mut AnyObject = msg_send![win, animator];
                    let _: () = msg_send![animator, setFrame: target, display: true];
                    let _: () = msg_send![ctx_cls, endGrouping];
                } else {
                    let _: () = msg_send![win, setFrame: target, display: true];
                }
            } else {
                let _: () = msg_send![win, setFrame: target, display: true];
            }
            let _: () = msg_send![win, orderFrontRegardless];
        }
    }

    extern "C" fn move_on_main(ctx: *mut c_void) {
        if ctx.is_null() {
            return;
        }
        let payload = unsafe { Box::from_raw(ctx.cast::<MovePayload>()) };
        if !PANEL_VISIBLE.load(Ordering::Relaxed) || PANEL_IS_POINT.load(Ordering::Relaxed) {
            return;
        }
        let ptr = PANEL_PTR.load(Ordering::SeqCst);
        if ptr == 0 {
            return;
        }
        let (_, screen_h) = primary_screen_size();
        let anchor_x = f64::from_bits(ANCHOR_X_BITS.load(Ordering::Relaxed));
        let anchor_y = f64::from_bits(ANCHOR_Y_BITS.load(Ordering::Relaxed));
        let appkit_y = screen_h - payload.global_y;
        let origin = CGPoint::new(
            payload.global_x + CURSOR_NUDGE - anchor_x,
            appkit_y - CURSOR_NUDGE - anchor_y,
        );
        let win: &NSWindow = unsafe { &*(ptr as *const NSWindow) };
        unsafe {
            if let Some(ctx_cls) = AnyClass::get(c"NSAnimationContext") {
                let _: () = msg_send![ctx_cls, beginGrouping];
                let ctx: *mut AnyObject = msg_send![ctx_cls, currentContext];
                if !ctx.is_null() {
                    let _: () = msg_send![ctx, setDuration: 0.055f64];
                }
                let animator: *mut AnyObject = msg_send![win, animator];
                let _: () = msg_send![animator, setFrameOrigin: origin];
                let _: () = msg_send![ctx_cls, endGrouping];
            } else {
                let _: () = msg_send![win, setFrameOrigin: origin];
            }
        }
    }

    extern "C" fn hide_on_main(_ctx: *mut c_void) {
        PANEL_VISIBLE.store(false, Ordering::SeqCst);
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
    fn point_layout_centers_ring_on_target_point() {
        let layout = compute_overlay_layout(OverlayState::Point, 300.0, 200.0, 1440.0, 900.0, "");
        assert!(layout.hint.is_none());
        let ring = layout.ring.expect("point ring");
        let center_x = layout.panel.x + ring.x + ring.w / 2.0;
        let center_y = layout.panel.y + ring.y + ring.h / 2.0;
        assert!((center_x - 300.0).abs() < 0.01);
        assert!((center_y - 700.0).abs() < 0.01);
    }

    #[test]
    fn point_hint_flips_above_near_bottom_edge() {
        let normal = compute_overlay_layout(
            OverlayState::Point,
            400.0,
            300.0,
            1440.0,
            900.0,
            "点这里打开深色模式",
        );
        let hint = normal.hint.as_ref().expect("hint rect");
        let ring = normal.ring.as_ref().expect("ring rect");
        assert!(hint.y < ring.y);

        let near_bottom =
            compute_overlay_layout(OverlayState::Point, 400.0, 885.0, 1440.0, 900.0, "点这里");
        let hint_above = near_bottom.hint.as_ref().expect("hint rect");
        let ring_above = near_bottom.ring.as_ref().expect("ring rect");
        assert!(hint_above.y > ring_above.y);
    }

    #[test]
    fn companion_pill_flips_left_near_right_edge() {
        let normal = compute_overlay_layout(
            OverlayState::Working,
            400.0,
            300.0,
            1440.0,
            900.0,
            "点击「搜索」",
        );
        assert!(!normal.pill_left);

        let near_right = compute_overlay_layout(
            OverlayState::Working,
            1400.0,
            300.0,
            1440.0,
            900.0,
            "点击「搜索」",
        );
        assert!(near_right.pill_left);
        let pill = near_right.hint.expect("pill rect");
        assert!(pill.x < near_right.drop.x);
    }

    #[test]
    fn overlay_state_parses_all_variants() {
        assert_eq!(OverlayState::parse("idle"), OverlayState::Idle);
        assert_eq!(OverlayState::parse("working"), OverlayState::Working);
        assert_eq!(OverlayState::parse("thinking"), OverlayState::Thinking);
        assert_eq!(OverlayState::parse("listening"), OverlayState::Listening);
        assert_eq!(OverlayState::parse("paused"), OverlayState::Paused);
        assert_eq!(OverlayState::parse("done"), OverlayState::Done);
        assert_eq!(OverlayState::parse("error"), OverlayState::Error);
        assert_eq!(OverlayState::parse("unknown"), OverlayState::Point);
    }
}
