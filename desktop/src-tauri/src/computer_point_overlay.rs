//! Click-through companion overlay ("The Drop") for computer-use & `screen_point`.
//!
//! Renders a glossy, state-colored teardrop cursor companion (plus an optional
//! frosted white floating pill with plain-language status text, expanding halos,
//! and a target ring in `point` / preview mode) without stealing focus, blocking
//! clicks, or appearing in verification screenshots (`NSWindowSharingNone`).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

use anyhow::Result;

#[cfg(any(target_os = "macos", windows))]
use std::thread;
#[cfg(any(target_os = "macos", windows))]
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
/// Expanding rings stay on the hotspot; only the teardrop uses this nudge.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
const CURSOR_NUDGE: f64 = 4.0;

/// Largest scale any expanding halo grows to. The panel must hold that circle:
/// a window cuts off whatever is drawn past its edge.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
const HALO_MAX_SCALE: f64 = 1.48;

/// Local tip of the 40°-tilted teardrop (`rot_drop(0, 1)`), as a fraction of
/// [`DROP_SIZE`]. Expanding rings ignore this; companion `move_to` uses it.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn drop_tip_in_local(size: f64) -> (f64, f64) {
    // Keep in sync with `mac::rot_drop` / the Windows teardrop path.
    const COS_T: f64 = 0.766_044_443_118_978;
    const SIN_T: f64 = 0.642_787_609_686_539_3;
    let half = size * 0.5;
    let scale = size * 0.48;
    let rx = -SIN_T;
    let ry = COS_T;
    (half + rx * scale, half + ry * scale)
}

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
    /// Optional pulse/target ring inside the panel.
    /// Point mode: centered on the guide target. Companion modes: centered on
    /// the real cursor hotspot (the teardrop tip sits `CURSOR_NUDGE` beside it).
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

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub type Rgba = (f64, f64, f64, f64);

impl OverlayState {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "idle" => Self::Idle,
            "working" => Self::Working,
            "done" => Self::Done,
            "paused" | "confirm" => Self::Paused,
            "error" => Self::Error,
            "listening" => Self::Listening,
            "thinking" => Self::Thinking,
            _ => Self::Point,
        }
    }

    /// `(primary_fill, soft_tint, glow_shadow)` for the teardrop & rings.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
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

/// Grow the panel until the widest halo fits inside it. Everything keeps its
/// place on screen; only the empty margin changes.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn fit_halo(mut layout: OverlayLayout) -> OverlayLayout {
    let Some(ring) = layout.ring.as_mut() else {
        return layout;
    };
    let reach = ring.w / 2.0 * HALO_MAX_SCALE + 2.0;
    let (cx, cy) = (ring.x + ring.w / 2.0, ring.y + ring.h / 2.0);
    let left = (reach - cx).max(0.0);
    let bottom = (reach - cy).max(0.0);
    let right = (cx + reach - layout.panel.w).max(0.0);
    let top = (cy + reach - layout.panel.h).max(0.0);
    ring.x += left;
    ring.y += bottom;
    layout.drop.x += left;
    layout.drop.y += bottom;
    if let Some(hint) = layout.hint.as_mut() {
        hint.x += left;
        hint.y += bottom;
    }
    layout.anchor_x += left;
    layout.anchor_y += bottom;
    layout.panel.x -= left;
    layout.panel.y -= bottom;
    layout.panel.w += left + right;
    layout.panel.h += bottom + top;
    layout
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

    // Companion layout (Skydive-style): expanding rings sit on the real cursor
    // hotspot `(global_x, global_y)`. The teardrop tip perches `CURSOR_NUDGE`
    // down-right of that hotspot, with an optional frosted pill beside it.
    let (tip_in_drop_x, tip_in_drop_y) = drop_tip_in_local(DROP_SIZE);

    if hint_text.is_empty() {
        let body = RING_SIZE.max(DROP_SIZE);
        let size = body + PANEL_PAD * 2.0;
        let drop_x = PANEL_PAD + (body - DROP_SIZE) / 2.0;
        let drop_y = PANEL_PAD + (body - DROP_SIZE) / 2.0;
        // Anchor = tip inside the panel (used by lightweight `move_to`).
        let tip_x = drop_x + tip_in_drop_x;
        let tip_y = drop_y + tip_in_drop_y;
        // Hotspot is tip minus the companion nudge (AppKit y grows up).
        let hot_x = tip_x - CURSOR_NUDGE;
        let hot_y = tip_y + CURSOR_NUDGE;
        return fit_halo(OverlayLayout {
            panel: Rect {
                x: global_x + CURSOR_NUDGE - tip_x,
                y: appkit_y - CURSOR_NUDGE - tip_y,
                w: size,
                h: size,
            },
            ring: Some(Rect {
                x: hot_x - RING_SIZE / 2.0,
                y: hot_y - RING_SIZE / 2.0,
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
            anchor_x: tip_x,
            anchor_y: tip_y,
            hint_text,
        });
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
    let tip_x = drop_x + tip_in_drop_x;
    let tip_y = drop_y + tip_in_drop_y;
    let hot_x = tip_x - CURSOR_NUDGE;
    let hot_y = tip_y + CURSOR_NUDGE;

    fit_halo(OverlayLayout {
        panel: Rect {
            x: global_x + CURSOR_NUDGE - tip_x,
            y: appkit_y - CURSOR_NUDGE - tip_y,
            w: panel_w,
            h: panel_h,
        },
        ring: Some(Rect {
            x: hot_x - RING_SIZE / 2.0,
            y: hot_y - RING_SIZE / 2.0,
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
        anchor_x: tip_x,
        anchor_y: tip_y,
        hint_text,
    })
}

fn companion_overlay_on() -> bool {
    agent_doctor_core::computer_prefs::companion_overlay_enabled()
}

fn is_point_state(state: &str) -> bool {
    OverlayState::parse(state) == OverlayState::Point
}

/// Control whether timed overlays revert to the calm `thinking` companion
/// instead of vanishing completely while a computer-use run is still armed.
pub fn set_armed_keep_alive(armed: bool, idle_hint: &str) {
    let armed = armed && companion_overlay_on();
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
    if !is_point_state(state) && !companion_overlay_on() {
        return;
    }
    let parsed = OverlayState::parse(state);
    let duration_sec = duration_sec.clamp(0.45, 15.0);
    let gen = OVERLAY_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let pin_ms = (duration_sec * 1000.0) as u64;
    PIN_UNTIL_MS.store(now_epoch_ms().saturating_add(pin_ms), Ordering::SeqCst);

    #[cfg(target_os = "macos")]
    {
        if parsed == OverlayState::Point {
            mac::show_flight(
                OverlayState::Point,
                f64::NAN,
                f64::NAN,
                global_x,
                global_y,
                0.0,
            );
        }
        mac::show(parsed, global_x, global_y, hint);
        thread::spawn(move || {
            thread::sleep(Duration::from_secs_f64(duration_sec));
            if OVERLAY_GEN.load(Ordering::SeqCst) != gen {
                return;
            }
            if ARMED_KEEP_ALIVE.load(Ordering::SeqCst) && !matches!(parsed, OverlayState::Paused) {
                let fallback = IDLE_HINT.lock().map(|g| g.clone()).unwrap_or_default();
                PIN_UNTIL_MS.store(0, Ordering::SeqCst);
                let drive = agent_doctor_core::computer_prefs::effective_computer_mode()
                    == agent_doctor_core::computer_prefs::ComputerMode::Drive;
                let (cx, cy) = idle_drop_point(
                    drive,
                    mac::last_drop_pos(),
                    mac::current_cursor_pos(),
                    (global_x, global_y),
                );
                mac::show(OverlayState::Thinking, cx, cy, &fallback);
            } else {
                mac::hide();
            }
        });
    }

    #[cfg(windows)]
    {
        win::show(parsed, global_x, global_y, hint);
        thread::spawn(move || {
            thread::sleep(Duration::from_secs_f64(duration_sec));
            if OVERLAY_GEN.load(Ordering::SeqCst) != gen {
                return;
            }
            if ARMED_KEEP_ALIVE.load(Ordering::SeqCst) && !matches!(parsed, OverlayState::Paused) {
                let fallback = IDLE_HINT.lock().map(|g| g.clone()).unwrap_or_default();
                PIN_UNTIL_MS.store(0, Ordering::SeqCst);
                let drive = agent_doctor_core::computer_prefs::effective_computer_mode()
                    == agent_doctor_core::computer_prefs::ComputerMode::Drive;
                let (cx, cy) = idle_drop_point(
                    drive,
                    win::last_drop_pos(),
                    win::current_cursor_pos(),
                    (global_x, global_y),
                );
                win::show(OverlayState::Thinking, cx, cy, &fallback);
            } else {
                win::hide();
            }
        });
    }

    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = (parsed, global_x, global_y, hint, duration_sec, gen);
    }
}

/// Show the companion overlay persistently until the next update or [`dismiss`].
pub fn show_persistent(state: &str, global_x: f64, global_y: f64, hint: &str) {
    if !companion_overlay_on() {
        return;
    }
    let parsed = OverlayState::parse(state);
    OVERLAY_GEN.fetch_add(1, Ordering::SeqCst);
    PIN_UNTIL_MS.store(0, Ordering::SeqCst);

    #[cfg(target_os = "macos")]
    {
        mac::show(parsed, global_x, global_y, hint);
    }

    #[cfg(windows)]
    {
        win::show(parsed, global_x, global_y, hint);
    }

    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = (parsed, global_x, global_y, hint);
    }
}

/// Smoothly glide the already-visible companion overlay to track the cursor
/// without rebuilding layers or restarting animations. Ignored while pinned
/// to an explicit target action (e.g. a click or error badge).
pub fn move_to(global_x: f64, global_y: f64) {
    if !companion_overlay_on() {
        return;
    }
    if now_epoch_ms() < PIN_UNTIL_MS.load(Ordering::SeqCst) {
        return;
    }
    #[cfg(target_os = "macos")]
    mac::move_to(global_x, global_y);

    #[cfg(windows)]
    win::move_to(global_x, global_y);

    #[cfg(not(any(target_os = "macos", windows)))]
    let _ = (global_x, global_y);
}

/// Next flight starts here: an explicit point, otherwise the last landing,
/// otherwise the real cursor on the first move of a run.
fn flight_start_point(
    from_x: f64,
    from_y: f64,
    last_drop: Option<(f64, f64)>,
    cursor: Option<(f64, f64)>,
) -> Option<(f64, f64)> {
    if from_x.is_finite() && from_y.is_finite() {
        Some((from_x, from_y))
    } else {
        last_drop.or(cursor)
    }
}

/// Screen point the companion should use right now. Drive mode follows the
/// real pointer. Background stays on the last landing after the first move.
pub fn companion_anchor() -> Option<(f64, f64)> {
    let drive = agent_doctor_core::computer_prefs::effective_computer_mode()
        == agent_doctor_core::computer_prefs::ComputerMode::Drive;
    #[cfg(target_os = "macos")]
    {
        let last = mac::last_drop_pos();
        let cursor = mac::current_cursor_pos();
        if last.is_none() && cursor.is_none() {
            None
        } else {
            Some(idle_drop_point(drive, last, cursor, (0.0, 0.0)))
        }
    }
    #[cfg(windows)]
    {
        let last = win::last_drop_pos();
        let cursor = win::current_cursor_pos();
        if last.is_none() && cursor.is_none() {
            None
        } else {
            Some(idle_drop_point(drive, last, cursor, (0.0, 0.0)))
        }
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = drive;
        None
    }
}

/// Where the idle drop sits after a step. Drive mode stays beside the real
/// pointer. Background keeps the last landing, so the next flight continues
/// from there instead of jumping back to the person's mouse.
fn idle_drop_point(
    drive_mode: bool,
    last_drop: Option<(f64, f64)>,
    cursor: Option<(f64, f64)>,
    fallback: (f64, f64),
) -> (f64, f64) {
    if drive_mode {
        cursor.or(last_drop).unwrap_or(fallback)
    } else {
        last_drop.or(cursor).unwrap_or(fallback)
    }
}

/// Animate a curved dotted flight trail with a rotating teardrop from
/// `(from_x, from_y)` (pass `NaN` to start from the last drop / cursor) to
/// `(to_x, to_y)` in global top-left coordinates.
pub fn show_flight(state: &str, from_x: f64, from_y: f64, to_x: f64, to_y: f64, duration_sec: f64) {
    if !is_point_state(state) && !companion_overlay_on() {
        return;
    }
    let parsed = OverlayState::parse(state);
    #[cfg(target_os = "macos")]
    mac::show_flight(parsed, from_x, from_y, to_x, to_y, duration_sec);

    #[cfg(windows)]
    {
        let _ = duration_sec;
        win::show_flight(parsed, from_x, from_y, to_x, to_y);
    }

    #[cfg(not(any(target_os = "macos", windows)))]
    let _ = (parsed, from_x, from_y, to_x, to_y, duration_sec);
}

/// Immediately hide any visible companion overlay.
pub fn dismiss() {
    OVERLAY_GEN.fetch_add(1, Ordering::SeqCst);
    PIN_UNTIL_MS.store(0, Ordering::SeqCst);
    #[cfg(target_os = "macos")]
    mac::hide();
    #[cfg(windows)]
    win::hide();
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
        compute_overlay_layout, OverlayLayout, OverlayState, Rect, CURSOR_NUDGE, HALO_MAX_SCALE,
        HINT_OVERLAP,
    };

    static PANEL_PTR: AtomicUsize = AtomicUsize::new(0);
    static BORDER_PANEL_PTR: AtomicUsize = AtomicUsize::new(0);
    static PANEL_VISIBLE: AtomicBool = AtomicBool::new(false);
    static ANCHOR_X_BITS: AtomicU64 = AtomicU64::new(0);
    static ANCHOR_Y_BITS: AtomicU64 = AtomicU64::new(0);
    static PANEL_IS_POINT: AtomicBool = AtomicBool::new(false);
    static TRAIL_PANEL_PTR: AtomicUsize = AtomicUsize::new(0);
    static TRAIL_GEN: AtomicU64 = AtomicU64::new(0);
    static LAST_DROP_POS: std::sync::Mutex<Option<(f64, f64, u64)>> = std::sync::Mutex::new(None);

    struct FlightPayload {
        state: OverlayState,
        from_x: f64,
        from_y: f64,
        to_x: f64,
        to_y: f64,
        duration_sec: f64,
    }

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

    pub fn show_flight(
        state: OverlayState,
        from_x: f64,
        from_y: f64,
        to_x: f64,
        to_y: f64,
        duration_sec: f64,
    ) {
        let payload = Box::new(FlightPayload {
            state,
            from_x,
            from_y,
            to_x,
            to_y,
            duration_sec,
        });
        unsafe {
            dispatch_async_f(
                &_dispatch_main_q as *const _ as *mut c_void,
                Box::into_raw(payload).cast(),
                show_flight_on_main,
            );
        }
    }

    pub fn last_drop_pos() -> Option<(f64, f64)> {
        LAST_DROP_POS
            .lock()
            .ok()
            .and_then(|slot| *slot)
            .map(|(x, y, _)| (x, y))
    }

    pub fn hide() {
        if let Ok(mut slot) = LAST_DROP_POS.lock() {
            *slot = None;
        }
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

    fn edge_border_color(state: OverlayState) -> Option<super::Rgba> {
        match state {
            OverlayState::Working | OverlayState::Thinking | OverlayState::Listening => {
                // Crisp cobalt blue while the agent is actively working.
                Some((0.145, 0.388, 0.922, 0.78))
            }
            OverlayState::Paused => {
                // Warm amber when paused or waiting for user confirmation.
                Some((0.961, 0.620, 0.043, 0.86))
            }
            OverlayState::Error => Some((0.937, 0.267, 0.267, 0.75)),
            OverlayState::Idle | OverlayState::Done | OverlayState::Point => None,
        }
    }

    fn ensure_border_panel(mtm: MainThreadMarker) -> *mut NSPanel {
        let existing = BORDER_PANEL_PTR.load(Ordering::SeqCst);
        if existing != 0 {
            return existing as *mut NSPanel;
        }
        let style = NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel;
        let rect = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(100.0, 100.0));
        let panel: Retained<NSPanel> = unsafe {
            let alloc = objc2::MainThreadOnly::alloc(mtm);
            msg_send![
                alloc,
                initWithContentRect: rect,
                styleMask: style,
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
            // One level below the companion drop (25) so the drop always sits on top.
            let _: () = msg_send![win, setLevel: 24isize];
            let behavior: usize = (1 << 0) | (1 << 4) | (1 << 6) | (1 << 8);
            let _: () = msg_send![win, setCollectionBehavior: behavior];
            // NSWindowSharingNone (0) keeps the border invisible to screenshots.
            let _: () = msg_send![win, setSharingType: 0isize];
            if let Some(color_cls) = AnyClass::get(c"NSColor") {
                let clear: *mut AnyObject = msg_send![color_cls, clearColor];
                let _: () = msg_send![win, setBackgroundColor: clear];
            }
        }
        let raw = Retained::into_raw(panel);
        BORDER_PANEL_PTR.store(raw as usize, Ordering::SeqCst);
        raw
    }

    /// Find the AppKit `NSScreen` frame containing `(global_x, global_y)` (CG
    /// top-left coordinates), falling back to the primary display frame.
    fn screen_frame_for_point(
        global_x: f64,
        global_y: f64,
        primary_w: f64,
        primary_h: f64,
    ) -> CGRect {
        let fallback = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(primary_w, primary_h));
        if !global_x.is_finite() || !global_y.is_finite() {
            return fallback;
        }
        let appkit_x = global_x;
        let appkit_y = primary_h - global_y;
        unsafe {
            let Some(screen_cls) = AnyClass::get(c"NSScreen") else {
                return fallback;
            };
            let screens: *mut AnyObject = msg_send![screen_cls, screens];
            if screens.is_null() {
                return fallback;
            }
            let count: usize = msg_send![screens, count];
            for i in 0..count {
                let screen: *mut AnyObject = msg_send![screens, objectAtIndex: i];
                if screen.is_null() {
                    continue;
                }
                let frame: CGRect = msg_send![screen, frame];
                let inside_x =
                    appkit_x >= frame.origin.x && appkit_x <= frame.origin.x + frame.size.width;
                let inside_y =
                    appkit_y >= frame.origin.y && appkit_y <= frame.origin.y + frame.size.height;
                if inside_x && inside_y {
                    return frame;
                }
            }
        }
        fallback
    }

    fn update_edge_border_on_main(
        mtm: MainThreadMarker,
        state: OverlayState,
        global_x: f64,
        global_y: f64,
        screen_w: f64,
        screen_h: f64,
    ) {
        let Some((r, g, b, a)) = edge_border_color(state) else {
            let existing = BORDER_PANEL_PTR.load(Ordering::SeqCst);
            if existing != 0 {
                let win: &NSWindow = unsafe { &*(existing as *const NSWindow) };
                win.orderOut(None);
            }
            return;
        };
        let panel_ptr = ensure_border_panel(mtm);
        if panel_ptr.is_null() {
            return;
        }
        let win: &NSWindow = unsafe { &*(panel_ptr as *const NSWindow) };
        let frame = screen_frame_for_point(global_x, global_y, screen_w, screen_h);
        let local_bounds = CGRect::new(CGPoint::new(0.0, 0.0), frame.size);
        let view = NSView::initWithFrame(mtm.alloc::<NSView>(), local_bounds);
        view.setWantsLayer(true);
        unsafe {
            let layer: *mut AnyObject = msg_send![&*view, layer];
            if !layer.is_null() {
                let clear = make_color_cg(0.0, 0.0, 0.0, 0.0);
                let stroke = make_color_cg(r, g, b, a);
                let _: () = msg_send![layer, setBackgroundColor: clear];
                let _: () = msg_send![layer, setBorderColor: stroke];
                let _: () = msg_send![layer, setBorderWidth: 4.0f64];
                let _: () = msg_send![layer, setCornerRadius: 10.0f64];
            }
            win.setContentView(Some(&view));
            win.setFrame_display(frame, true);
            win.orderFrontRegardless();
        }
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

    /// Layer to animate inside `view`. AppKit moves the anchor of a view's own
    /// layer back to its corner, so scaling that one grows from the corner
    /// instead of the middle. A plain layer inside it keeps its centre.
    unsafe fn centered_layer(view: &NSView, rect: &Rect) -> *mut AnyObject {
        let _: () = msg_send![view, setWantsLayer: true];
        let host: *mut AnyObject = msg_send![view, layer];
        let Some(cls) = AnyClass::get(c"CALayer") else {
            return std::ptr::null_mut();
        };
        let layer: *mut AnyObject = msg_send![cls, layer];
        if host.is_null() || layer.is_null() {
            return std::ptr::null_mut();
        }
        let _: () = msg_send![host, setMasksToBounds: false];
        let bounds = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(rect.w, rect.h));
        let _: () = msg_send![layer, setFrame: bounds];
        let _: () = msg_send![layer, setContentsScale: 2.0f64];
        let _: () = msg_send![host, addSublayer: layer];
        layer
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
        fn CGPathAddQuadCurveToPoint(
            path: *mut c_void,
            m: *const c_void,
            cpx: f64,
            cpy: f64,
            x: f64,
            y: f64,
        );
        fn CGPathAddEllipseInRect(path: *mut c_void, m: *const c_void, rect: CGRect);
    }

    #[link(name = "QuartzCore", kind = "framework")]
    extern "C" {
        fn CACurrentMediaTime() -> f64;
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
        let layer = centered_layer(&halo, ring_rect);
        if !layer.is_null() {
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
                        let layer = centered_layer(&ring, ring_rect);
                        if !layer.is_null() {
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
                            HALO_MAX_SCALE,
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
                            HALO_MAX_SCALE,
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
            let layer = centered_layer(&drop_view, &layout.drop);
            if !layer.is_null() {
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
        if matches!(
            payload.state,
            OverlayState::Point
                | OverlayState::Working
                | OverlayState::Done
                | OverlayState::Thinking
        ) {
            if let Ok(mut slot) = LAST_DROP_POS.lock() {
                *slot = Some((payload.global_x, payload.global_y, super::now_epoch_ms()));
            }
        }

        let win: &NSWindow = unsafe { &*(panel_ptr as *const NSWindow) };
        update_edge_border_on_main(
            mtm,
            payload.state,
            payload.global_x,
            payload.global_y,
            screen_w,
            screen_h,
        );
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

    unsafe fn reduce_motion_enabled() -> bool {
        let Some(ws_cls) = AnyClass::get(c"NSWorkspace") else {
            return false;
        };
        let ws: *mut AnyObject = msg_send![ws_cls, sharedWorkspace];
        if ws.is_null() {
            return false;
        }
        let enabled: bool = msg_send![ws, accessibilityDisplayShouldReduceMotion];
        enabled
    }

    fn ensure_trail_panel(mtm: MainThreadMarker) -> *mut NSPanel {
        let existing = TRAIL_PANEL_PTR.load(Ordering::SeqCst);
        if existing != 0 {
            return existing as *mut NSPanel;
        }
        let panel: Retained<NSPanel> = unsafe {
            let alloc = objc2::MainThreadOnly::alloc(mtm);
            msg_send![
                alloc,
                initWithContentRect: CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(64.0, 64.0)),
                styleMask: NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
                backing: 2usize,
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
            // Sit just beneath the companion Drop pill (25) so hints stay crisp on top.
            let _: () = msg_send![win, setLevel: 24isize];
            let behavior: usize = (1 << 0) | (1 << 4) | (1 << 6) | (1 << 8);
            let _: () = msg_send![win, setCollectionBehavior: behavior];
            let _: () = msg_send![win, setSharingType: 0isize];
            if let Some(color_cls) = AnyClass::get(c"NSColor") {
                let clear: *mut AnyObject = msg_send![color_cls, clearColor];
                let _: () = msg_send![win, setBackgroundColor: clear];
            }
        }
        let raw = Retained::into_raw(panel);
        TRAIL_PANEL_PTR.store(raw as usize, Ordering::SeqCst);
        raw
    }

    /// Teardrop oriented with its sharp tip pointing along `+X` so CoreAnimation's
    /// `rotationMode = "rotateAuto"` steers the tip dead-ahead along the Bézier curve.
    unsafe fn teardrop_flight_path(size: f64) -> *mut c_void {
        let p = CGPathCreateMutable();
        if p.is_null() {
            return p;
        }
        let half = size * 0.5;
        let scale = size * 0.46;
        let pt = |nx: f64, ny: f64| -> (f64, f64) { (half + ny * scale, half - nx * scale) };
        let m = std::ptr::null();
        let (x0, y0) = pt(0.0, 1.0);
        let (c1x, c1y) = pt(0.0, 0.50);
        let (c2x, c2y) = pt(0.76, 0.08);
        let (x1, y1) = pt(0.76, -0.30);
        let (c3x, c3y) = pt(0.76, -0.74);
        let (c4x, c4y) = pt(0.42, -1.0);
        let (x2, y2) = pt(0.0, -1.0);
        let (c5x, c5y) = pt(-0.42, -1.0);
        let (c6x, c6y) = pt(-0.76, -0.74);
        let (x3, y3) = pt(-0.76, -0.30);
        let (c7x, c7y) = pt(-0.76, 0.08);
        let (c8x, c8y) = pt(0.0, 0.50);
        CGPathMoveToPoint(p, m, x0, y0);
        CGPathAddCurveToPoint(p, m, c1x, c1y, c2x, c2y, x1, y1);
        CGPathAddCurveToPoint(p, m, c3x, c3y, c4x, c4y, x2, y2);
        CGPathAddCurveToPoint(p, m, c5x, c5y, c6x, c6y, x3, y3);
        CGPathAddCurveToPoint(p, m, c7x, c7y, c8x, c8y, x0, y0);
        CGPathCloseSubpath(p);
        p
    }

    unsafe fn make_ease_out_tf() -> *mut AnyObject {
        let Some(tf_cls) = AnyClass::get(c"CAMediaTimingFunction") else {
            return std::ptr::null_mut();
        };
        let sel = objc2::runtime::Sel::register(c"functionWithControlPoints::::");
        let send: unsafe extern "C-unwind" fn(
            *const AnyClass,
            objc2::runtime::Sel,
            f32,
            f32,
            f32,
            f32,
        ) -> *mut AnyObject = std::mem::transmute(objc2::ffi::objc_msgSend as *const c_void);
        send(tf_cls as *const AnyClass, sel, 0.22, 1.0, 0.36, 1.0)
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn apply_delayed_anim(
        layer: *mut AnyObject,
        key_path: &str,
        from: f64,
        to: f64,
        begin_time: f64,
        duration: f64,
        tf: *mut AnyObject,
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
        let _: () = msg_send![anim, setBeginTime: begin_time];
        let _: () = msg_send![anim, setDuration: duration];
        let fill = make_ns_string("both");
        if !fill.is_null() {
            let _: () = msg_send![anim, setFillMode: fill];
        }
        let _: () = msg_send![anim, setRemovedOnCompletion: false];
        if !tf.is_null() {
            let _: () = msg_send![anim, setTimingFunction: tf];
        }
        let _: () = msg_send![layer, addAnimation: anim, forKey: ak];
    }

    unsafe fn make_dash_array(dot: f64, gap: f64) -> *mut AnyObject {
        let Some(arr_cls) = AnyClass::get(c"NSMutableArray") else {
            return std::ptr::null_mut();
        };
        let arr: *mut AnyObject = msg_send![arr_cls, array];
        if arr.is_null() {
            return arr;
        }
        let a = ns_number_f64(dot);
        let b = ns_number_f64(gap);
        if !a.is_null() && !b.is_null() {
            let _: () = msg_send![arr, addObject: a];
            let _: () = msg_send![arr, addObject: b];
        }
        arr
    }

    extern "C" fn show_flight_on_main(ctx: *mut c_void) {
        if ctx.is_null() {
            return;
        }
        let payload = unsafe { Box::from_raw(ctx.cast::<FlightPayload>()) };
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        if unsafe { reduce_motion_enabled() } {
            return;
        }
        let now_ms = super::now_epoch_ms();
        let Some(start) = super::flight_start_point(
            payload.from_x,
            payload.from_y,
            last_drop_pos(),
            current_cursor_pos(),
        ) else {
            return;
        };
        if let Ok(mut slot) = LAST_DROP_POS.lock() {
            *slot = Some((payload.to_x, payload.to_y, now_ms));
        }

        let (screen_w, screen_h) = primary_screen_size();
        let arc = agent_doctor_computer::BezierArc::compute(
            start,
            (payload.to_x, payload.to_y),
            (0.0, 0.0, screen_w, screen_h),
        );
        let dur = if payload.duration_sec > 0.0 {
            payload.duration_sec.clamp(0.12, 0.75)
        } else {
            agent_doctor_computer::BezierArc::flight_duration_sec(arc.distance, false)
        };
        if dur <= 0.0 || arc.distance < agent_doctor_computer::BezierArc::MIN_DISTANCE {
            return;
        }

        let gen = TRAIL_GEN.fetch_add(1, Ordering::SeqCst) + 1;

        // Avoid showing a second idle companion drop during a working flight.
        if payload.state != OverlayState::Point && !PANEL_IS_POINT.load(Ordering::Relaxed) {
            let main_ptr = PANEL_PTR.load(Ordering::SeqCst);
            if main_ptr != 0 {
                let main_win: &NSWindow = unsafe { &*(main_ptr as *const NSWindow) };
                main_win.orderOut(None);
                PANEL_VISIBLE.store(false, Ordering::SeqCst);
            }
        }

        // Convert Quartz top-left coordinates into AppKit bottom-left coordinates.
        let s_ak = (arc.start.0, screen_h - arc.start.1);
        let c_ak = (arc.ctrl.0, screen_h - arc.ctrl.1);
        let e_ak = (arc.end.0, screen_h - arc.end.1);
        let pad = 76.0;
        let min_x = s_ak.0.min(c_ak.0).min(e_ak.0) - pad;
        let min_y = s_ak.1.min(c_ak.1).min(e_ak.1) - pad;
        let max_x = s_ak.0.max(c_ak.0).max(e_ak.0) + pad;
        let max_y = s_ak.1.max(c_ak.1).max(e_ak.1) + pad;
        let box_w = (max_x - min_x).max(64.0);
        let box_h = (max_y - min_y).max(64.0);
        let sx = s_ak.0 - min_x;
        let sy = s_ak.1 - min_y;
        let cx = c_ak.0 - min_x;
        let cy = c_ak.1 - min_y;
        let ex = e_ak.0 - min_x;
        let ey = e_ak.1 - min_y;

        let panel_ptr = ensure_trail_panel(mtm);
        if panel_ptr.is_null() {
            return;
        }
        let win: &NSWindow = unsafe { &*(panel_ptr as *const NSWindow) };
        let local_frame = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(box_w, box_h));
        let root = NSView::initWithFrame(objc2::MainThreadOnly::alloc(mtm), local_frame);
        root.setWantsLayer(true);

        unsafe {
            let root_layer: *mut AnyObject = msg_send![&*root, layer];
            if root_layer.is_null() {
                return;
            }
            let (pr, pg, pb, _) = payload.state.palette().0;
            let now = CACurrentMediaTime();
            let ease_out = make_ease_out_tf();
            let quad = CGPathCreateMutable();
            if quad.is_null() {
                return;
            }
            CGPathMoveToPoint(quad, std::ptr::null(), sx, sy);
            CGPathAddQuadCurveToPoint(quad, std::ptr::null(), cx, cy, ex, ey);

            let round_cap = make_ns_string("round");
            let clear = make_color_cg(0.0, 0.0, 0.0, 0.0);

            // 1. Soft dotted under-glow along the curve.
            let glow_layer = new_shape_layer(local_frame);
            if !glow_layer.is_null() {
                let glow_col = make_color_cg(pr, pg, pb, 0.24);
                let dash = make_dash_array(1.0, 9.5);
                let _: () = msg_send![glow_layer, setPath: quad];
                let _: () = msg_send![glow_layer, setFillColor: clear];
                let _: () = msg_send![glow_layer, setStrokeColor: glow_col];
                let _: () = msg_send![glow_layer, setLineWidth: 6.5f64];
                if !round_cap.is_null() {
                    let _: () = msg_send![glow_layer, setLineCap: round_cap];
                }
                if !dash.is_null() {
                    let _: () = msg_send![glow_layer, setLineDashPattern: dash];
                }
                let _: () = msg_send![glow_layer, setStrokeEnd: 0.0f64];
                apply_delayed_anim(
                    glow_layer,
                    "strokeEnd",
                    0.0,
                    1.0,
                    now,
                    dur,
                    ease_out,
                    "glowEnd",
                );
                apply_delayed_anim(
                    glow_layer,
                    "strokeStart",
                    0.0,
                    1.0,
                    now + dur * 0.42,
                    dur * 0.85,
                    ease_out,
                    "glowStart",
                );
                let _: () = msg_send![root_layer, addSublayer: glow_layer];
            }

            // 2. Crisp dotted Bezier arc trail.
            let trail_layer = new_shape_layer(local_frame);
            if !trail_layer.is_null() {
                let dot_col = make_color_cg(pr, pg, pb, 0.92);
                let dash = make_dash_array(1.2, 9.3);
                let _: () = msg_send![trail_layer, setPath: quad];
                let _: () = msg_send![trail_layer, setFillColor: clear];
                let _: () = msg_send![trail_layer, setStrokeColor: dot_col];
                let _: () = msg_send![trail_layer, setLineWidth: 2.3f64];
                if !round_cap.is_null() {
                    let _: () = msg_send![trail_layer, setLineCap: round_cap];
                }
                if !dash.is_null() {
                    let _: () = msg_send![trail_layer, setLineDashPattern: dash];
                }
                let _: () = msg_send![trail_layer, setShadowColor: dot_col];
                let _: () = msg_send![trail_layer, setShadowOpacity: 0.45f32];
                let _: () = msg_send![trail_layer, setShadowRadius: 4.0f64];
                let _: () = msg_send![trail_layer, setShadowOffset: CGSize::new(0.0, 0.0)];
                let _: () = msg_send![trail_layer, setStrokeEnd: 0.0f64];
                apply_delayed_anim(
                    trail_layer,
                    "strokeEnd",
                    0.0,
                    1.0,
                    now,
                    dur,
                    ease_out,
                    "trailEnd",
                );
                apply_delayed_anim(
                    trail_layer,
                    "strokeStart",
                    0.0,
                    1.0,
                    now + dur * 0.42,
                    dur * 0.85,
                    ease_out,
                    "trailStart",
                );
                let _: () = msg_send![root_layer, addSublayer: trail_layer];
            }

            // 3. Target landing ring + center dot.
            let ring_d = 34.0;
            let ring_frame = CGRect::new(
                CGPoint::new(ex - ring_d * 0.5, ey - ring_d * 0.5),
                CGSize::new(ring_d, ring_d),
            );
            let ring_layer = new_shape_layer(ring_frame);
            if !ring_layer.is_null() {
                let rp = CGPathCreateMutable();
                if !rp.is_null() {
                    CGPathAddEllipseInRect(
                        rp,
                        std::ptr::null(),
                        CGRect::new(
                            CGPoint::new(1.5, 1.5),
                            CGSize::new(ring_d - 3.0, ring_d - 3.0),
                        ),
                    );
                    let _: () = msg_send![ring_layer, setPath: rp];
                    CGPathRelease(rp);
                }
                let stroke_c = make_color_cg(pr, pg, pb, 0.85);
                let fill_c = make_color_cg(pr, pg, pb, 0.09);
                let _: () = msg_send![ring_layer, setStrokeColor: stroke_c];
                let _: () = msg_send![ring_layer, setFillColor: fill_c];
                let _: () = msg_send![ring_layer, setLineWidth: 1.6f64];
                let _: () = msg_send![ring_layer, setOpacity: 0.0f32];
                apply_delayed_anim(
                    ring_layer, "opacity", 0.0, 1.0, now, 0.10, ease_out, "ringIn",
                );
                apply_delayed_anim(
                    ring_layer,
                    "transform.scale",
                    0.82,
                    1.0,
                    now,
                    0.16,
                    ease_out,
                    "ringPop",
                );
                let _: () = msg_send![root_layer, addSublayer: ring_layer];
            }

            let dot_d = 6.0;
            let dot_frame = CGRect::new(
                CGPoint::new(ex - dot_d * 0.5, ey - dot_d * 0.5),
                CGSize::new(dot_d, dot_d),
            );
            let dot_layer = new_shape_layer(dot_frame);
            if !dot_layer.is_null() {
                let dp = CGPathCreateMutable();
                if !dp.is_null() {
                    CGPathAddEllipseInRect(
                        dp,
                        std::ptr::null(),
                        CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(dot_d, dot_d)),
                    );
                    let _: () = msg_send![dot_layer, setPath: dp];
                    CGPathRelease(dp);
                }
                let fill_c = make_color_cg(pr, pg, pb, 0.96);
                let _: () = msg_send![dot_layer, setFillColor: fill_c];
                apply_delayed_anim(dot_layer, "opacity", 0.0, 1.0, now, 0.10, ease_out, "dotIn");
                let _: () = msg_send![root_layer, addSublayer: dot_layer];
            }

            // 4. Arrival ripple expanding on touchdown.
            let ripple_layer = new_shape_layer(ring_frame);
            if !ripple_layer.is_null() {
                let rp = CGPathCreateMutable();
                if !rp.is_null() {
                    CGPathAddEllipseInRect(
                        rp,
                        std::ptr::null(),
                        CGRect::new(
                            CGPoint::new(1.5, 1.5),
                            CGSize::new(ring_d - 3.0, ring_d - 3.0),
                        ),
                    );
                    let _: () = msg_send![ripple_layer, setPath: rp];
                    CGPathRelease(rp);
                }
                let stroke_c = make_color_cg(pr, pg, pb, 0.72);
                let _: () = msg_send![ripple_layer, setStrokeColor: stroke_c];
                let _: () = msg_send![ripple_layer, setFillColor: clear];
                let _: () = msg_send![ripple_layer, setLineWidth: 2.0f64];
                let _: () = msg_send![ripple_layer, setOpacity: 0.0f32];
                let hit = now + dur * 0.88;
                apply_delayed_anim(
                    ripple_layer,
                    "transform.scale",
                    0.88,
                    1.85,
                    hit,
                    0.30,
                    ease_out,
                    "ripScale",
                );
                apply_delayed_anim(
                    ripple_layer,
                    "opacity",
                    0.72,
                    0.0,
                    hit,
                    0.30,
                    ease_out,
                    "ripFade",
                );
                let _: () = msg_send![root_layer, addSublayer: ripple_layer];
            }

            // 5. Rotating teardrop flying along the exact Bézier curve.
            let drop_sz = 32.0;
            let drop_bounds = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(drop_sz, drop_sz));
            let drop_layer = new_shape_layer(drop_bounds);
            if !drop_layer.is_null() {
                let tp = teardrop_flight_path(drop_sz);
                if !tp.is_null() {
                    let _: () = msg_send![drop_layer, setPath: tp];
                    CGPathRelease(tp);
                }
                let fill_c = make_color_cg(pr, pg, pb, 1.0);
                let border_c = make_color_cg(1.0, 1.0, 1.0, 0.94);
                let glow_c = make_color_cg(pr, pg, pb, 0.65);
                let _: () = msg_send![drop_layer, setFillColor: fill_c];
                let _: () = msg_send![drop_layer, setStrokeColor: border_c];
                let _: () = msg_send![drop_layer, setLineWidth: 2.2f64];
                let _: () = msg_send![drop_layer, setShadowColor: glow_c];
                let _: () = msg_send![drop_layer, setShadowOpacity: 0.60f32];
                let _: () = msg_send![drop_layer, setShadowRadius: 11.0f64];
                let _: () = msg_send![drop_layer, setShadowOffset: CGSize::new(0.0, 0.0)];
                let _: () = msg_send![drop_layer, setPosition: CGPoint::new(ex, ey)];

                if let Some(kf_cls) = AnyClass::get(c"CAKeyframeAnimation") {
                    let kp = make_ns_string("position");
                    let ak = make_ns_string("dropFlight");
                    let rot = make_ns_string("rotateAuto");
                    let calc = make_ns_string("paced");
                    let fill = make_ns_string("forwards");
                    if !kp.is_null() && !ak.is_null() {
                        let kf: *mut AnyObject = msg_send![kf_cls, animationWithKeyPath: kp];
                        if !kf.is_null() {
                            let _: () = msg_send![kf, setPath: quad];
                            let _: () = msg_send![kf, setDuration: dur];
                            let _: () = msg_send![kf, setBeginTime: now];
                            if !rot.is_null() {
                                let _: () = msg_send![kf, setRotationMode: rot];
                            }
                            if !calc.is_null() {
                                let _: () = msg_send![kf, setCalculationMode: calc];
                            }
                            if !fill.is_null() {
                                let _: () = msg_send![kf, setFillMode: fill];
                            }
                            let _: () = msg_send![kf, setRemovedOnCompletion: false];
                            if !ease_out.is_null() {
                                let _: () = msg_send![kf, setTimingFunction: ease_out];
                            }
                            let _: () = msg_send![drop_layer, addAnimation: kf, forKey: ak];
                        }
                    }
                }
                apply_delayed_anim(
                    drop_layer,
                    "opacity",
                    1.0,
                    0.0,
                    now + dur + 0.04,
                    0.16,
                    ease_out,
                    "dropFade",
                );
                let _: () = msg_send![root_layer, addSublayer: drop_layer];
            }

            // Fade the entire trail canvas smoothly after touchdown.
            apply_delayed_anim(
                root_layer,
                "opacity",
                1.0,
                0.0,
                now + dur + 0.18,
                0.26,
                ease_out,
                "canvasFade",
            );
            CGPathRelease(quad);
        }

        win.setContentView(Some(&root));
        let frame = CGRect::new(CGPoint::new(min_x, min_y), CGSize::new(box_w, box_h));
        win.setFrame_display(frame, true);
        win.orderFrontRegardless();

        let hide_delay = dur + 0.52;
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs_f64(hide_delay));
            if TRAIL_GEN.load(Ordering::SeqCst) != gen {
                return;
            }
            unsafe {
                dispatch_async_f(
                    &_dispatch_main_q as *const _ as *mut c_void,
                    gen as usize as *mut c_void,
                    hide_trail_on_main,
                );
            }
        });
    }

    extern "C" fn hide_trail_on_main(ctx: *mut c_void) {
        let gen = ctx as usize as u64;
        if gen != 0 && TRAIL_GEN.load(Ordering::SeqCst) != gen {
            return;
        }
        let ptr = TRAIL_PANEL_PTR.load(Ordering::SeqCst);
        if ptr != 0 {
            let win: &NSWindow = unsafe { &*(ptr as *const NSWindow) };
            win.orderOut(None);
        }
        restore_companion_after_flight();
    }

    fn restore_companion_after_flight() {
        if !super::companion_overlay_on() || !super::ARMED_KEEP_ALIVE.load(Ordering::SeqCst) {
            return;
        }
        if PANEL_VISIBLE.load(Ordering::Relaxed) {
            return;
        }
        let landing = LAST_DROP_POS
            .lock()
            .ok()
            .and_then(|slot| *slot)
            .map(|(x, y, _)| (x, y))
            .or_else(current_cursor_pos);
        let Some((x, y)) = landing else {
            return;
        };
        let hint = super::IDLE_HINT
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default();
        show(OverlayState::Working, x, y, &hint);
    }

    extern "C" fn hide_on_main(_ctx: *mut c_void) {
        PANEL_VISIBLE.store(false, Ordering::SeqCst);
        TRAIL_GEN.fetch_add(1, Ordering::SeqCst);
        let trail_ptr = TRAIL_PANEL_PTR.load(Ordering::SeqCst);
        if trail_ptr != 0 {
            let trail_win: &NSWindow = unsafe { &*(trail_ptr as *const NSWindow) };
            trail_win.orderOut(None);
        }
        let border_ptr = BORDER_PANEL_PTR.load(Ordering::SeqCst);
        if border_ptr != 0 {
            let border_win: &NSWindow = unsafe { &*(border_ptr as *const NSWindow) };
            border_win.orderOut(None);
        }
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

#[cfg(windows)]
mod win {
    use std::cell::RefCell;
    use std::sync::mpsc::{self, Sender};
    use std::sync::{Mutex, OnceLock};
    use std::thread;

    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{
        COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
    };
    use windows::Win32::Graphics::Gdi::{
        BeginPaint, CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, Ellipse,
        EndPaint, FillRect, InvalidateRect, RoundRect, SelectObject, SetBkMode, SetTextColor,
        CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DT_LEFT,
        DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, FF_SWISS, FW_SEMIBOLD, HGDIOBJ, NULL_BRUSH,
        OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID, TRANSPARENT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetCursorPos, GetMessageW,
        GetSystemMetrics, PostMessageW, RegisterClassExW, SetLayeredWindowAttributes,
        SetWindowDisplayAffinity, SetWindowPos, ShowWindow, TranslateMessage, HWND_TOPMOST,
        LWA_ALPHA, LWA_COLORKEY, MSG, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE,
        WDA_EXCLUDEFROMCAPTURE, WM_APP, WM_DESTROY, WM_PAINT, WNDCLASSEXW, WS_EX_LAYERED,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
    };

    use super::{clean_hint, estimate_pill_width, OverlayState, Rgba};

    const WM_SYNC: u32 = WM_APP + 1;
    // Magenta chroma key (BGR: 0x00FF00FF) for transparent layered background.
    const KEY_COLOR: COLORREF = COLORREF(0x00FF_00FF);
    const PAD: i32 = 10;
    const DOT_SIZE: i32 = 22;
    const RING_DIAM: i32 = 44;
    const PILL_H: i32 = 28;
    const GAP: i32 = 8;
    const OFFSET_X: i32 = 12;
    const OFFSET_Y: i32 = 12;

    #[derive(Clone)]
    struct View {
        visible: bool,
        state: OverlayState,
        x: i32,
        y: i32,
        hint: String,
    }

    impl Default for View {
        fn default() -> Self {
            Self {
                visible: false,
                state: OverlayState::Idle,
                x: 0,
                y: 0,
                hint: String::new(),
            }
        }
    }

    enum Cmd {
        Show(OverlayState, f64, f64, String),
        Move(f64, f64),
        Hide,
    }

    struct Handle {
        tx: Sender<Cmd>,
        hwnd: isize,
    }

    static HANDLE: OnceLock<Option<Mutex<Handle>>> = OnceLock::new();
    static LAST_DROP_POS: Mutex<Option<(f64, f64)>> = Mutex::new(None);

    thread_local! {
        static VIEW: RefCell<View> = RefCell::new(View::default());
        static RX: RefCell<Option<mpsc::Receiver<Cmd>>> = const { RefCell::new(None) };
    }

    fn remember_drop(state: OverlayState, x: f64, y: f64) {
        if matches!(
            state,
            OverlayState::Point
                | OverlayState::Working
                | OverlayState::Done
                | OverlayState::Thinking
        ) {
            if let Ok(mut slot) = LAST_DROP_POS.lock() {
                *slot = Some((x, y));
            }
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn rgb(c: Rgba) -> COLORREF {
        let r = (c.0.clamp(0.0, 1.0) * 255.0).round() as u32;
        let g = (c.1.clamp(0.0, 1.0) * 255.0).round() as u32;
        let b = (c.2.clamp(0.0, 1.0) * 255.0).round() as u32;
        COLORREF(r | (g << 8) | (b << 16))
    }

    fn layout_for(view: &View) -> (i32, i32, i32, i32, bool) {
        let pill_w = if view.hint.is_empty() {
            0
        } else {
            estimate_pill_width(&view.hint, 20.0).round() as i32
        };
        let (w, h) = if view.state == OverlayState::Point {
            if pill_w > 0 {
                (
                    pill_w.max(RING_DIAM) + PAD * 2,
                    RING_DIAM + GAP + PILL_H + PAD * 2,
                )
            } else {
                (RING_DIAM + PAD * 2, RING_DIAM + PAD * 2)
            }
        } else if pill_w > 0 {
            (
                DOT_SIZE + GAP + pill_w + PAD * 2,
                DOT_SIZE.max(PILL_H) + PAD * 2,
            )
        } else {
            (DOT_SIZE + PAD * 2, DOT_SIZE + PAD * 2)
        };

        let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
        let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
        let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) }.max(1);
        let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) }.max(1);

        let mut pill_left = false;
        let (mut wx, mut wy) = if view.state == OverlayState::Point {
            (view.x - w / 2, view.y - PAD - RING_DIAM / 2)
        } else {
            let right_x = view.x + OFFSET_X;
            if pill_w > 0 && right_x + w > vx + vw {
                pill_left = true;
                (view.x - OFFSET_X - w, view.y + OFFSET_Y)
            } else {
                (right_x, view.y + OFFSET_Y)
            }
        };
        wx = wx.clamp(vx, (vx + vw - w).max(vx));
        wy = wy.clamp(vy, (vy + vh - h).max(vy));
        (wx, wy, w, h, pill_left)
    }

    thread_local! {
        static BORDER_HWND: RefCell<isize> = const { RefCell::new(0) };
        static BORDER_COLOR: RefCell<Option<COLORREF>> = const { RefCell::new(None) };
    }

    fn border_color_for(state: OverlayState) -> Option<COLORREF> {
        match state {
            // Win32 COLORREF is 0x00BBGGRR:
            // Blue (#2563EB) -> 0x00EB6325
            OverlayState::Working | OverlayState::Thinking | OverlayState::Listening => {
                Some(COLORREF(0x00EB_6325))
            }
            // Amber (#F59E0B) -> 0x000B9EF5
            OverlayState::Paused => Some(COLORREF(0x000B_9EF5)),
            // Soft Red (#EF4444) -> 0x004444EF
            OverlayState::Error => Some(COLORREF(0x0044_44EF)),
            OverlayState::Idle | OverlayState::Done | OverlayState::Point => None,
        }
    }

    unsafe extern "system" fn border_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_PAINT {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            if !hdc.is_invalid() {
                let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
                let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
                let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1);
                let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1);
                let _ = (vx, vy);
                let key_brush = CreateSolidBrush(KEY_COLOR);
                let full = RECT {
                    left: 0,
                    top: 0,
                    right: vw,
                    bottom: vh,
                };
                let _ = FillRect(hdc, &full, key_brush);
                let _ = DeleteObject(HGDIOBJ::from(key_brush));
                if let Some(color) = BORDER_COLOR.with(|c| *c.borrow()) {
                    let pen = CreatePen(PS_SOLID, 6, color);
                    let old_pen = SelectObject(hdc, HGDIOBJ::from(pen));
                    let null_brush = windows::Win32::Graphics::Gdi::GetStockObject(NULL_BRUSH);
                    let old_brush = SelectObject(hdc, null_brush);
                    let _ = RoundRect(hdc, 2, 2, vw - 2, vh - 2, 12, 12);
                    let _ = SelectObject(hdc, old_brush);
                    let _ = SelectObject(hdc, old_pen);
                    let _ = DeleteObject(HGDIOBJ::from(pen));
                }
                let _ = EndPaint(hwnd, &ps);
            }
            return LRESULT(0);
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }

    fn update_border_view(visible: bool, state: OverlayState) {
        let raw = BORDER_HWND.with(|h| *h.borrow());
        if raw == 0 {
            return;
        }
        let bhwnd = HWND(raw as *mut std::ffi::c_void);
        unsafe {
            let color = if visible {
                border_color_for(state)
            } else {
                None
            };
            BORDER_COLOR.with(|c| *c.borrow_mut() = color);
            if color.is_none() {
                let _ = ShowWindow(bhwnd, SW_HIDE);
                return;
            }
            let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
            let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
            let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1);
            let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1);
            let _ = SetWindowPos(
                bhwnd,
                HWND_TOPMOST,
                vx,
                vy,
                vw,
                vh,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            let _ = InvalidateRect(bhwnd, None, true);
        }
    }

    fn apply_view(hwnd: HWND, view: &View, repaint: bool) {
        update_border_view(view.visible, view.state);
        unsafe {
            if !view.visible {
                let _ = ShowWindow(hwnd, SW_HIDE);
                return;
            }
            let (wx, wy, w, h, _) = layout_for(view);
            let flags = if repaint {
                SWP_NOACTIVATE | SWP_SHOWWINDOW
            } else {
                SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW
            };
            let _ = SetWindowPos(hwnd, HWND_TOPMOST, wx, wy, w, h, flags);
            if repaint {
                let _ = InvalidateRect(hwnd, None, true);
            }
        }
    }

    fn paint(hwnd: HWND) {
        let view = VIEW.with(|v| v.borrow().clone());
        unsafe {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            if hdc.is_invalid() {
                return;
            }
            let (_, _, w, h, pill_left) = layout_for(&view);
            let bg_brush = CreateSolidBrush(KEY_COLOR);
            let full = RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            };
            let _ = FillRect(hdc, &full, bg_brush);
            let _ = DeleteObject(bg_brush);

            let (primary, _, _) = view.state.palette();
            let accent = rgb(primary);
            let pill_w = if view.hint.is_empty() {
                0
            } else {
                estimate_pill_width(&view.hint, 20.0).round() as i32
            };

            let mut pill_rect: Option<RECT> = None;
            if view.state == OverlayState::Point {
                let rx = (w - RING_DIAM) / 2;
                let ry = PAD;
                let ring_pen = CreatePen(PS_SOLID, 3, accent);
                let old_pen = SelectObject(hdc, ring_pen);
                let old_brush = SelectObject(
                    hdc,
                    HGDIOBJ(windows::Win32::Graphics::Gdi::GetStockObject(NULL_BRUSH).0),
                );
                let _ = Ellipse(hdc, rx, ry, rx + RING_DIAM, ry + RING_DIAM);
                let _ = SelectObject(hdc, old_pen);
                let _ = SelectObject(hdc, old_brush);
                let _ = DeleteObject(ring_pen);

                let dot_brush = CreateSolidBrush(accent);
                let white_pen = CreatePen(PS_SOLID, 2, COLORREF(0x00FF_FFFF));
                let op = SelectObject(hdc, white_pen);
                let ob = SelectObject(hdc, dot_brush);
                let cx = rx + RING_DIAM - 6;
                let cy = ry + RING_DIAM - 6;
                let _ = Ellipse(hdc, cx - 7, cy - 7, cx + 7, cy + 7);
                let _ = SelectObject(hdc, op);
                let _ = SelectObject(hdc, ob);
                let _ = DeleteObject(dot_brush);
                let _ = DeleteObject(white_pen);

                if pill_w > 0 {
                    let px = (w - pill_w) / 2;
                    let py = ry + RING_DIAM + GAP;
                    pill_rect = Some(RECT {
                        left: px,
                        top: py,
                        right: px + pill_w,
                        bottom: py + PILL_H,
                    });
                }
            } else {
                let dy = (h - DOT_SIZE) / 2;
                let dx = if pill_left && pill_w > 0 {
                    PAD + pill_w + GAP
                } else {
                    PAD
                };
                let dot_brush = CreateSolidBrush(accent);
                let white_pen = CreatePen(PS_SOLID, 2, COLORREF(0x00FF_FFFF));
                let op = SelectObject(hdc, white_pen);
                let ob = SelectObject(hdc, dot_brush);
                let _ = Ellipse(hdc, dx, dy, dx + DOT_SIZE, dy + DOT_SIZE);
                let _ = SelectObject(hdc, op);
                let _ = SelectObject(hdc, ob);
                let _ = DeleteObject(dot_brush);
                let _ = DeleteObject(white_pen);

                if pill_w > 0 {
                    let px = if pill_left { PAD } else { PAD + DOT_SIZE + GAP };
                    let py = (h - PILL_H) / 2;
                    pill_rect = Some(RECT {
                        left: px,
                        top: py,
                        right: px + pill_w,
                        bottom: py + PILL_H,
                    });
                }
            }

            if let Some(mut pr) = pill_rect {
                let pill_brush = CreateSolidBrush(COLORREF(0x00F9_FAFB));
                let border_pen = CreatePen(PS_SOLID, 1, accent);
                let op = SelectObject(hdc, border_pen);
                let ob = SelectObject(hdc, pill_brush);
                let _ = RoundRect(hdc, pr.left, pr.top, pr.right, pr.bottom, 16, 16);
                let _ = SelectObject(hdc, op);
                let _ = SelectObject(hdc, ob);
                let _ = DeleteObject(pill_brush);
                let _ = DeleteObject(border_pen);

                let face = wide("Segoe UI");
                let font = CreateFontW(
                    -13,
                    0,
                    0,
                    0,
                    FW_SEMIBOLD.0 as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET.0 as u32,
                    OUT_DEFAULT_PRECIS.0 as u32,
                    CLIP_DEFAULT_PRECIS.0 as u32,
                    CLEARTYPE_QUALITY.0 as u32,
                    (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
                    PCWSTR(face.as_ptr()),
                );
                let of = SelectObject(hdc, font);
                SetBkMode(hdc, TRANSPARENT);
                SetTextColor(hdc, COLORREF(0x0018_181B));
                pr.left += 10;
                pr.right -= 10;
                let mut text: Vec<u16> = view.hint.encode_utf16().collect();
                let _ = DrawTextW(
                    hdc,
                    &mut text,
                    &mut pr,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
                let _ = SelectObject(hdc, of);
                let _ = DeleteObject(font);
            }

            let _ = EndPaint(hwnd, &ps);
        }
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_SYNC => {
                let mut repaint = false;
                let mut changed = false;
                RX.with(|slot| {
                    if let Some(rx) = slot.borrow().as_ref() {
                        VIEW.with(|v| {
                            let mut view = v.borrow_mut();
                            while let Ok(cmd) = rx.try_recv() {
                                changed = true;
                                match cmd {
                                    Cmd::Show(state, x, y, hint) => {
                                        view.visible = true;
                                        view.state = state;
                                        view.x = x.round() as i32;
                                        view.y = y.round() as i32;
                                        view.hint = hint;
                                        repaint = true;
                                    }
                                    Cmd::Move(x, y) => {
                                        if view.visible && view.state != OverlayState::Point {
                                            let nx = x.round() as i32;
                                            let ny = y.round() as i32;
                                            if (nx - view.x).abs() >= 1 || (ny - view.y).abs() >= 1
                                            {
                                                let old_left = layout_for(&view).4;
                                                view.x = nx;
                                                view.y = ny;
                                                let new_left = layout_for(&view).4;
                                                if old_left != new_left {
                                                    repaint = true;
                                                }
                                            }
                                        }
                                    }
                                    Cmd::Hide => {
                                        view.visible = false;
                                        repaint = false;
                                    }
                                }
                            }
                        });
                    }
                });
                if changed {
                    let view = VIEW.with(|v| v.borrow().clone());
                    apply_view(hwnd, &view, repaint);
                }
                LRESULT(0)
            }
            WM_PAINT => {
                paint(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => LRESULT(0),
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    fn ensure_handle() -> Option<&'static Mutex<Handle>> {
        HANDLE
            .get_or_init(|| {
                let (cmd_tx, cmd_rx) = mpsc::channel::<Cmd>();
                let (ready_tx, ready_rx) = mpsc::channel::<Option<isize>>();
                let _ = thread::Builder::new()
                    .name("drop-overlay-win".into())
                    .spawn(move || unsafe {
                        let class_name = wide("AgentDoctorDropOverlay");
                        let hinst = HINSTANCE::default();
                        let wc = WNDCLASSEXW {
                            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                            lpfnWndProc: Some(wnd_proc),
                            hInstance: hinst,
                            lpszClassName: PCWSTR(class_name.as_ptr()),
                            ..Default::default()
                        };
                        let _ = RegisterClassExW(&wc);
                        let ex = WS_EX_LAYERED
                            | WS_EX_TRANSPARENT
                            | WS_EX_TOPMOST
                            | WS_EX_TOOLWINDOW
                            | WS_EX_NOACTIVATE;
                        let Ok(hwnd) = CreateWindowExW(
                            ex,
                            PCWSTR(class_name.as_ptr()),
                            PCWSTR::null(),
                            WS_POPUP,
                            0,
                            0,
                            1,
                            1,
                            HWND::default(),
                            None,
                            hinst,
                            None,
                        ) else {
                            let _ = ready_tx.send(None);
                            return;
                        };
                        let _ = SetLayeredWindowAttributes(
                            hwnd,
                            KEY_COLOR,
                            240,
                            LWA_COLORKEY | LWA_ALPHA,
                        );
                        let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
                        let border_class = wide("AgentDoctorEdgeBorder");
                        let bwc = WNDCLASSEXW {
                            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                            lpfnWndProc: Some(border_wnd_proc),
                            hInstance: hinst,
                            lpszClassName: PCWSTR(border_class.as_ptr()),
                            ..Default::default()
                        };
                        let _ = RegisterClassExW(&bwc);
                        if let Ok(bhwnd) = CreateWindowExW(
                            ex,
                            PCWSTR(border_class.as_ptr()),
                            PCWSTR::null(),
                            WS_POPUP,
                            0,
                            0,
                            1,
                            1,
                            HWND::default(),
                            None,
                            hinst,
                            None,
                        ) {
                            let _ = SetLayeredWindowAttributes(
                                bhwnd,
                                KEY_COLOR,
                                200,
                                LWA_COLORKEY | LWA_ALPHA,
                            );
                            let _ = SetWindowDisplayAffinity(bhwnd, WDA_EXCLUDEFROMCAPTURE);
                            BORDER_HWND.with(|slot| *slot.borrow_mut() = bhwnd.0 as isize);
                        }
                        RX.with(|slot| *slot.borrow_mut() = Some(cmd_rx));
                        let _ = ready_tx.send(Some(hwnd.0 as isize));

                        let mut msg = MSG::default();
                        while GetMessageW(&mut msg, HWND::default(), 0, 0).0 > 0 {
                            let _ = TranslateMessage(&msg);
                            DispatchMessageW(&msg);
                        }
                    });
                let hwnd = ready_rx.recv().ok().flatten()?;
                Some(Mutex::new(Handle { tx: cmd_tx, hwnd }))
            })
            .as_ref()
    }

    fn send(cmd: Cmd) {
        let Some(lock) = ensure_handle() else {
            return;
        };
        if let Ok(guard) = lock.lock() {
            if guard.tx.send(cmd).is_ok() {
                unsafe {
                    let _ = PostMessageW(
                        HWND(guard.hwnd as *mut core::ffi::c_void),
                        WM_SYNC,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        }
    }

    pub fn show(state: OverlayState, global_x: f64, global_y: f64, hint: &str) {
        remember_drop(state, global_x, global_y);
        send(Cmd::Show(state, global_x, global_y, clean_hint(hint)));
    }

    pub fn move_to(global_x: f64, global_y: f64) {
        send(Cmd::Move(global_x, global_y));
    }

    pub fn hide() {
        if let Ok(mut slot) = LAST_DROP_POS.lock() {
            *slot = None;
        }
        send(Cmd::Hide);
    }

    pub fn last_drop_pos() -> Option<(f64, f64)> {
        LAST_DROP_POS.lock().ok().and_then(|slot| *slot)
    }

    /// Land the drop on the target. Later flights start from this landing,
    /// not from the person's real pointer.
    pub fn show_flight(state: OverlayState, from_x: f64, from_y: f64, to_x: f64, to_y: f64) {
        let start =
            super::flight_start_point(from_x, from_y, last_drop_pos(), current_cursor_pos());
        if start.is_none() {
            return;
        }
        show(state, to_x, to_y, "");
    }

    pub fn current_cursor_pos() -> Option<(f64, f64)> {
        let mut pt = POINT::default();
        unsafe { GetCursorPos(&mut pt) }.ok()?;
        Some((f64::from(pt.x), f64::from(pt.y)))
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
    fn later_flights_start_from_the_last_landing() {
        assert_eq!(
            flight_start_point(f64::NAN, f64::NAN, Some((120.0, 80.0)), Some((10.0, 10.0))),
            Some((120.0, 80.0))
        );
        assert_eq!(
            flight_start_point(f64::NAN, f64::NAN, None, Some((10.0, 10.0))),
            Some((10.0, 10.0))
        );
        assert_eq!(
            idle_drop_point(false, Some((120.0, 80.0)), Some((10.0, 10.0)), (0.0, 0.0)),
            (120.0, 80.0)
        );
        assert_eq!(
            idle_drop_point(true, Some((120.0, 80.0)), Some((10.0, 10.0)), (0.0, 0.0)),
            (10.0, 10.0)
        );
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
    fn working_ring_centers_on_real_cursor_hotspot() {
        let gx = 400.0;
        let gy = 300.0;
        let screen_h = 900.0;
        let appkit_y = screen_h - gy;
        for hint in ["", "正在点击"] {
            let layout =
                compute_overlay_layout(OverlayState::Working, gx, gy, 1440.0, screen_h, hint);
            let ring = layout.ring.expect("working ring");
            let center_x = layout.panel.x + ring.x + ring.w / 2.0;
            let center_y = layout.panel.y + ring.y + ring.h / 2.0;
            assert!(
                (center_x - gx).abs() < 0.01,
                "ring x {center_x} should match hotspot {gx} (hint={hint:?})"
            );
            assert!(
                (center_y - appkit_y).abs() < 0.01,
                "ring y {center_y} should match hotspot {appkit_y} (hint={hint:?})"
            );
            // Teardrop tip stays CURSOR_NUDGE down-right of the hotspot.
            let tip_x = layout.panel.x + layout.anchor_x;
            let tip_y = layout.panel.y + layout.anchor_y;
            assert!((tip_x - (gx + CURSOR_NUDGE)).abs() < 0.01);
            assert!((tip_y - (appkit_y - CURSOR_NUDGE)).abs() < 0.01);
        }
    }

    #[test]
    fn widest_halo_is_never_cut_by_the_panel() {
        for gx in [400.0, 1400.0] {
            for hint in ["", "后台操作 · 连按两次 Esc 停下"] {
                let layout =
                    compute_overlay_layout(OverlayState::Listening, gx, 300.0, 1440.0, 900.0, hint);
                let ring = layout.ring.expect("halo ring");
                let reach = ring.w / 2.0 * HALO_MAX_SCALE;
                let (cx, cy) = (ring.x + ring.w / 2.0, ring.y + ring.h / 2.0);
                assert!(
                    cx - reach >= 0.0 && cx + reach <= layout.panel.w,
                    "{hint:?}"
                );
                assert!(
                    cy - reach >= 0.0 && cy + reach <= layout.panel.h,
                    "{hint:?}"
                );
            }
        }
    }

    #[test]
    fn drop_tip_matches_rotated_teardrop_path() {
        let (x, y) = drop_tip_in_local(DROP_SIZE);
        assert!((x / DROP_SIZE - 0.191_461_947_350_461_2).abs() < 1e-9);
        assert!((y / DROP_SIZE - 0.867_701_332_697_109_5).abs() < 1e-9);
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
