//! Emergency stop & move-to-take-over for desktop computer-use runs:
//! - Press Esc twice within 1 second to stop in any mode.
//! - Move the mouse or press a key/mouse button while the agent is acting in
//!   Drive mode to pause and hand control back to the user (suppressed
//!   while the agent itself is executing an input tool plus a brief grace period,
//!   and disabled in Guide / Background / Dry-run, or when the takeover switch is off).
//!
//! Only armed after a live prompt run actually calls a `screen_*` tool through
//! `agent-doctor-computer`, and disarmed as soon as that run finishes. Normal
//! chat and coding turns are never interrupted.

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{bail, Result};
use serde::Serialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use agent_doctor_core::computer_prefs::{
    companion_overlay_enabled, effective_computer_mode, mouse_takeover_enabled, ComputerMode,
};

use crate::prompt_log;
use crate::state::PromptSessionState;

/// Two physical Esc presses within this window stop active computer-use runs.
pub const DOUBLE_ESC_WINDOW: Duration = Duration::from_millis(1000);

/// Minimum cursor travel (logical points/pixels) counted as intentional user movement.
pub const MOUSE_MOVE_THRESHOLD: f64 = 24.0;

/// Polling interval while a computer-use run is active.
const POLL_INTERVAL: Duration = Duration::from_millis(20);

/// Ignore Esc state briefly after the agent itself sends an Esc keystroke.
const SYNTHETIC_ESC_SUPPRESS: Duration = Duration::from_millis(250);

/// Ignore takeover briefly right after arming (user releasing Enter / Allow click).
const ARM_TAKEOVER_GRACE: Duration = Duration::from_millis(800);

/// Ignore takeover briefly after the agent finishes an input tool so synthetic
/// cursor motion and keystrokes do not trip the detector.
const POST_INPUT_TAKEOVER_SUPPRESS: Duration = Duration::from_millis(450);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum StopReason {
    DoubleEsc = 1,
    UserTakeover = 2,
}

impl StopReason {
    fn as_str(self) -> &'static str {
        match self {
            Self::DoubleEsc => "esc",
            Self::UserTakeover => "takeover",
        }
    }

    fn from_u8(v: u8) -> Option<Self> {
        match v {
            1 => Some(Self::DoubleEsc),
            2 => Some(Self::UserTakeover),
            _ => None,
        }
    }
}

/// Pure rising-edge detector for pressing Esc twice within [`DOUBLE_ESC_WINDOW`].
#[derive(Debug, Default)]
pub struct DoubleEscDetector {
    prev_pressed: bool,
    first_press_at: Option<Instant>,
    suppress_until: Option<Instant>,
}

impl DoubleEscDetector {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.prev_pressed = false;
        self.first_press_at = None;
        self.suppress_until = None;
    }

    pub fn suppress_until(&mut self, until: Instant) {
        self.suppress_until = Some(match self.suppress_until {
            Some(existing) if existing > until => existing,
            _ => until,
        });
    }

    /// Observe whether Esc is currently physically pressed at `now`.
    /// Returns `true` on the second rising edge within [`DOUBLE_ESC_WINDOW`].
    pub fn observe(&mut self, pressed: bool, now: Instant) -> bool {
        if let Some(until) = self.suppress_until {
            if now < until {
                self.prev_pressed = pressed;
                return false;
            }
            self.suppress_until = None;
        }
        let rising = pressed && !self.prev_pressed;
        self.prev_pressed = pressed;
        if !rising {
            return false;
        }
        if let Some(first) = self.first_press_at {
            if now.saturating_duration_since(first) <= DOUBLE_ESC_WINDOW {
                self.first_press_at = None;
                return true;
            }
        }
        self.first_press_at = Some(now);
        false
    }
}

/// Pure detector for intentional user mouse movement or key/button activity.
#[derive(Debug, Default)]
pub struct UserTakeoverDetector {
    anchor_pos: Option<(f64, f64)>,
    last_counter: Option<u64>,
    suppress_until: Option<Instant>,
}

impl UserTakeoverDetector {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self, pos: Option<(f64, f64)>, counter: Option<u64>, grace_until: Instant) {
        self.anchor_pos = pos;
        self.last_counter = counter;
        self.suppress_until = Some(grace_until);
    }

    pub fn suppress_until(&mut self, until: Instant) {
        self.suppress_until = Some(match self.suppress_until {
            Some(existing) if existing > until => existing,
            _ => until,
        });
    }

    /// Observe cursor position and input counter at `now`.
    /// While `suppressed` is true (or `now < suppress_until`), baselines are
    /// kept fresh without firing so agent-injected events are ignored.
    pub fn observe(
        &mut self,
        pos: Option<(f64, f64)>,
        counter: Option<u64>,
        esc_down: bool,
        agent_busy: bool,
        now: Instant,
    ) -> bool {
        let in_window = self.suppress_until.is_some_and(|until| now < until);
        if agent_busy || in_window {
            if pos.is_some() {
                self.anchor_pos = pos;
            }
            if counter.is_some() {
                self.last_counter = counter;
            }
            if !in_window {
                self.suppress_until = None;
            }
            return false;
        }
        self.suppress_until = None;

        let mut moved = false;
        if let Some((x, y)) = pos {
            match self.anchor_pos {
                Some((ax, ay)) => {
                    let dx = x - ax;
                    let dy = y - ay;
                    if dx * dx + dy * dy >= MOUSE_MOVE_THRESHOLD * MOUSE_MOVE_THRESHOLD {
                        moved = true;
                        self.anchor_pos = Some((x, y));
                    }
                }
                None => {
                    self.anchor_pos = Some((x, y));
                }
            }
        }

        let mut input_fired = false;
        if let Some(c) = counter {
            if let Some(prev) = self.last_counter {
                // Ignore a bare Esc keystroke so double-Esc still reports `DoubleEsc`.
                if c != prev && !esc_down {
                    input_fired = true;
                }
            }
            self.last_counter = Some(c);
        }

        moved || input_fired
    }
}

struct WatcherControl {
    armed: Mutex<bool>,
    wake: Condvar,
    esc_suppress_until: Mutex<Option<Instant>>,
    takeover_suppress_until: Mutex<Option<Instant>>,
}

impl WatcherControl {
    fn new() -> Self {
        Self {
            armed: Mutex::new(false),
            wake: Condvar::new(),
            esc_suppress_until: Mutex::new(None),
            takeover_suppress_until: Mutex::new(None),
        }
    }

    fn set_armed(&self, armed: bool) {
        let changed = if let Ok(mut guard) = self.armed.lock() {
            if *guard != armed {
                *guard = armed;
                if armed {
                    self.wake.notify_all();
                }
                true
            } else {
                false
            }
        } else {
            false
        };
        if changed {
            let mode = effective_computer_mode();
            if let Some(app) = APP_HANDLE.get() {
                let zh = is_zh_app(app);
                if armed {
                    let started_at_ms = now_epoch_ms();
                    if let Ok(mut live) = live_state().lock() {
                        live.armed = true;
                        live.mode = mode.as_str().to_string();
                        live.phase = "thinking".to_string();
                        live.reason = None;
                        live.started_at_ms = Some(started_at_ms);
                        live.active_step_id = None;
                        live.steps.clear();
                    }
                    let _ = app.emit(
                        "computer-control-armed",
                        json!({
                            "armed": true,
                            "mode": mode.as_str(),
                            "phase": "thinking",
                            "reason": Value::Null,
                            "startedAtMs": started_at_ms,
                        }),
                    );
                    let hint = armed_idle_hint(mode, zh);
                    if companion_overlay_enabled() {
                        crate::computer_point_overlay::set_armed_keep_alive(true, hint);
                        if let Some((x, y)) = overlay_anchor() {
                            crate::computer_point_overlay::show_persistent("thinking", x, y, hint);
                        }
                        crate::island::set_computer_hud(app, true);
                    } else {
                        crate::computer_point_overlay::set_armed_keep_alive(false, "");
                        crate::computer_point_overlay::dismiss();
                    }
                } else {
                    crate::island::set_computer_hud(app, false);
                    crate::computer_point_overlay::set_armed_keep_alive(false, "");
                    clear_screen_indicator(app);
                    let reason = StopReason::from_u8(STOP_REASON.load(Ordering::SeqCst));
                    let phase = match reason {
                        Some(StopReason::UserTakeover) => "paused",
                        Some(StopReason::DoubleEsc) => "idle",
                        None => "done",
                    };
                    let started_at_ms = if let Ok(mut live) = live_state().lock() {
                        live.armed = false;
                        live.mode = mode.as_str().to_string();
                        live.phase = phase.to_string();
                        live.reason = reason.map(|r| r.as_str().to_string());
                        if let Some(active_id) = live.active_step_id.take() {
                            if let Some(step) = live.steps.iter_mut().find(|s| s.id == active_id) {
                                if step.status == "doing" {
                                    step.status =
                                        if reason.is_some() { "error" } else { "done" }.to_string();
                                }
                            }
                        }
                        live.started_at_ms
                    } else {
                        None
                    };
                    let _ = app.emit(
                        "computer-control-armed",
                        json!({
                            "armed": false,
                            "mode": mode.as_str(),
                            "phase": phase,
                            "reason": reason.map(|r| r.as_str()),
                            "startedAtMs": started_at_ms,
                        }),
                    );
                    match reason {
                        Some(StopReason::UserTakeover) => {
                            // Preserve the amber paused badge emitted by `trigger_stop`.
                        }
                        Some(StopReason::DoubleEsc) => {
                            crate::computer_point_overlay::dismiss();
                        }
                        None => {
                            if let Some((x, y)) = overlay_anchor() {
                                let label = if zh { "已完成" } else { "Done" };
                                crate::computer_point_overlay::show_status(
                                    "done", x, y, label, 1.0,
                                );
                            } else {
                                crate::computer_point_overlay::dismiss();
                            }
                        }
                    }
                }
            }
        }
    }

    fn is_armed(&self) -> bool {
        self.armed.lock().map(|g| *g).unwrap_or(false)
    }

    fn wait_until_armed(&self) {
        let Ok(mut guard) = self.armed.lock() else {
            return;
        };
        while !*guard {
            guard = match self.wake.wait(guard) {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
        }
    }

    fn suppress_esc_briefly(&self) {
        let until = Instant::now() + SYNTHETIC_ESC_SUPPRESS;
        if let Ok(mut guard) = self.esc_suppress_until.lock() {
            *guard = Some(match *guard {
                Some(existing) if existing > until => existing,
                _ => until,
            });
        }
    }

    fn suppress_takeover(&self, duration: Duration) {
        let until = Instant::now() + duration;
        if let Ok(mut guard) = self.takeover_suppress_until.lock() {
            *guard = Some(match *guard {
                Some(existing) if existing > until => existing,
                _ => until,
            });
        }
    }

    fn take_esc_suppress_until(&self) -> Option<Instant> {
        self.esc_suppress_until
            .lock()
            .ok()
            .and_then(|mut g| g.take())
    }

    fn take_takeover_suppress_until(&self) -> Option<Instant> {
        self.takeover_suppress_until
            .lock()
            .ok()
            .and_then(|mut g| g.take())
    }
}

const MAX_LIVE_STEPS: usize = 12;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ComputerStep {
    id: u64,
    tool: String,
    label: String,
    status: String,
    phase: String,
    at_ms: u64,
}

#[derive(Debug, Default)]
struct LiveState {
    armed: bool,
    mode: String,
    phase: String,
    reason: Option<String>,
    started_at_ms: Option<u64>,
    next_step_id: u64,
    active_step_id: Option<u64>,
    steps: Vec<ComputerStep>,
}

static LIVE_STATE: OnceLock<Mutex<LiveState>> = OnceLock::new();
static APP_HANDLE: OnceLock<AppHandle> = OnceLock::new();
static CONTROL: OnceLock<WatcherControl> = OnceLock::new();
static STOPPED: AtomicBool = AtomicBool::new(false);
static STOP_REASON: AtomicU8 = AtomicU8::new(0);
static IN_FLIGHT_INPUT: AtomicUsize = AtomicUsize::new(0);
static SCREEN_CAPTURE_DEPTH: AtomicUsize = AtomicUsize::new(0);

fn live_state() -> &'static Mutex<LiveState> {
    LIVE_STATE.get_or_init(|| {
        Mutex::new(LiveState {
            mode: effective_computer_mode().as_str().to_string(),
            phase: "idle".to_string(),
            ..LiveState::default()
        })
    })
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn is_zh_app(app: &AppHandle) -> bool {
    crate::commands::app_locale(app).is_zh()
}

fn armed_idle_hint(mode: ComputerMode, zh: bool) -> &'static str {
    let takeover = mouse_takeover_enabled() && !mode_skips_takeover(mode);
    if zh {
        match mode {
            ComputerMode::Drive if takeover => "思考中 · 动鼠标可接管",
            ComputerMode::Drive => "思考中 · 连按两次 Esc 停下",
            ComputerMode::DryRun => "试运行 · 只画圈不点击",
            ComputerMode::Guide => "只指不点 · 只画圈提示",
            ComputerMode::Background => "后台操作 · 连按两次 Esc 停下",
        }
    } else {
        match mode {
            ComputerMode::Drive if takeover => "Thinking · move mouse to take over",
            ComputerMode::Drive => "Thinking · press Esc twice to stop",
            ComputerMode::DryRun => "Preview · circles only, no clicks",
            ComputerMode::Guide => "Point only · circles targets",
            ComputerMode::Background => "Background · press Esc twice to stop",
        }
    }
}

/// Snapshot of live computer-control state so the island can hydrate mid-run.
pub fn current_live_state() -> Value {
    let mode = effective_computer_mode().as_str().to_string();
    let Ok(live) = live_state().lock() else {
        return json!({
            "armed": control().is_armed(),
            "mode": mode,
            "phase": "idle",
            "reason": Value::Null,
            "startedAtMs": Value::Null,
            "steps": [],
            "companionEnabled": companion_overlay_enabled(),
            "mouseTakeover": mouse_takeover_enabled(),
        });
    };
    json!({
        "armed": live.armed,
        "mode": mode,
        "phase": if live.phase.is_empty() { "idle" } else { live.phase.as_str() },
        "reason": live.reason,
        "startedAtMs": live.started_at_ms,
        "steps": live.steps,
        "companionEnabled": companion_overlay_enabled(),
        "mouseTakeover": mouse_takeover_enabled(),
    })
}

fn apply_companion_overlay() {
    if !control().is_armed() {
        return;
    }
    let Some(app) = APP_HANDLE.get() else {
        return;
    };
    if companion_overlay_enabled() {
        let mode = effective_computer_mode();
        let hint = armed_idle_hint(mode, is_zh_app(app));
        crate::computer_point_overlay::set_armed_keep_alive(true, hint);
        if let Some((x, y)) = overlay_anchor() {
            crate::computer_point_overlay::show_persistent("thinking", x, y, hint);
        }
        crate::island::set_computer_hud(app, true);
    } else {
        crate::computer_point_overlay::set_armed_keep_alive(false, "");
        crate::computer_point_overlay::dismiss();
        crate::island::set_computer_hud(app, false);
    }
}

/// Refresh cached mode and on-screen companion hint when the user switches mode.
pub fn refresh_mode_overlay() {
    let mode = effective_computer_mode();
    if let Ok(mut live) = live_state().lock() {
        live.mode = mode.as_str().to_string();
    }
    apply_companion_overlay();
}

/// Apply the companion / takeover switches while a computer-use run is armed.
pub fn refresh_companion_overlay() {
    apply_companion_overlay();
}

fn looks_like_secret_label(label: &str) -> bool {
    let lower = label.to_ascii_lowercase();
    [
        "password",
        "passcode",
        "passwd",
        "secret",
        "token",
        "api key",
        "apikey",
        "pin",
        "cvv",
        "otp",
        "密码",
        "口令",
        "验证码",
        "密钥",
        "令牌",
    ]
    .iter()
    .any(|needle| lower.contains(needle) || label.contains(needle))
}

fn trim_snippet(raw: &str, max_chars: usize) -> String {
    let compact: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = compact.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

pub fn pretty_key_spec(spec: &str) -> String {
    let parts: Vec<String> = spec
        .split('+')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|token| match token.to_ascii_lowercase().as_str() {
            "command" | "cmd" | "meta" | "super" => "⌘".to_string(),
            "control" | "ctrl" => "⌃".to_string(),
            "option" | "alt" => "⌥".to_string(),
            "shift" => "⇧".to_string(),
            "return" | "enter" => "Return".to_string(),
            "escape" | "esc" => "Esc".to_string(),
            "tab" => "Tab".to_string(),
            "space" => "Space".to_string(),
            "backspace" | "delete" => "⌫".to_string(),
            "up" | "arrowup" => "↑".to_string(),
            "down" | "arrowdown" => "↓".to_string(),
            "left" | "arrowleft" => "←".to_string(),
            "right" | "arrowright" => "→".to_string(),
            other if other.chars().count() == 1 => other.to_ascii_uppercase(),
            other => {
                let mut chars = other.chars();
                match chars.next() {
                    Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                    None => String::new(),
                }
            }
        })
        .collect();
    if parts.is_empty() {
        spec.trim().to_string()
    } else if parts
        .iter()
        .take(parts.len().saturating_sub(1))
        .all(|p| matches!(p.as_str(), "⌘" | "⌃" | "⌥" | "⇧"))
    {
        parts.join("")
    } else {
        parts.join(" + ")
    }
}

/// Convert a raw `screen_*` tool call into a plain-language, privacy-safe label,
/// island status phase, and overlay visual state.
pub fn describe_tool_action(
    tool: &str,
    args: &Value,
    zh: bool,
) -> (String, &'static str, &'static str) {
    let str_arg = |key: &str| {
        args.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    };
    match tool {
        "screen_look" | "screen_zoom" | "screen_snapshot" => {
            let label = match str_arg("app") {
                Some(app) if zh => format!("看一眼 {}", trim_snippet(app, 18)),
                Some(app) => format!("Checking {}", trim_snippet(app, 18)),
                None if zh => "看一眼当前画面".to_string(),
                None => "Checking screen".to_string(),
            };
            (label, "looking", "thinking")
        }
        "screen_state" => {
            let label = match str_arg("app") {
                Some(app) if zh => format!("读取 {} 界面", trim_snippet(app, 18)),
                Some(app) => format!("Reading {} window", trim_snippet(app, 18)),
                None if zh => "读取当前窗口里的按钮".to_string(),
                None => "Reading window controls".to_string(),
            };
            (label, "looking", "thinking")
        }
        "screen_click" => {
            let at_cursor = args.get("at_cursor").and_then(Value::as_bool) == Some(true);
            let label = match (at_cursor, zh) {
                (true, true) => "在当前位置点按".to_string(),
                (true, false) => "Clicking at pointer".to_string(),
                (false, true) => "正在点击屏幕位置".to_string(),
                (false, false) => "Clicking on screen".to_string(),
            };
            (label, "working", "working")
        }
        "screen_click_label" => {
            let label = match str_arg("label") {
                Some(t) if zh => format!("点击「{}」", trim_snippet(t, 18)),
                Some(t) => format!("Click \"{}\"", trim_snippet(t, 18)),
                None if zh => "点击按钮".to_string(),
                None => "Clicking button".to_string(),
            };
            (label, "working", "working")
        }
        "screen_set" => {
            let field = str_arg("label").unwrap_or("");
            let text = str_arg("text").unwrap_or("");
            let label = if looks_like_secret_label(field) {
                if zh {
                    "在私密输入框里填写".to_string()
                } else {
                    "Filling protected field".to_string()
                }
            } else if !field.is_empty() && !text.is_empty() {
                if zh {
                    format!(
                        "在「{}」里输入「{}」",
                        trim_snippet(field, 10),
                        trim_snippet(text, 12)
                    )
                } else {
                    format!(
                        "Type \"{}\" in {}",
                        trim_snippet(text, 12),
                        trim_snippet(field, 12)
                    )
                }
            } else if !field.is_empty() {
                if zh {
                    format!("填写「{}」", trim_snippet(field, 18))
                } else {
                    format!("Fill \"{}\"", trim_snippet(field, 18))
                }
            } else if zh {
                "填写输入框".to_string()
            } else {
                "Filling input".to_string()
            };
            (label, "working", "working")
        }
        "screen_type" => {
            let text = str_arg("text").unwrap_or("");
            let label = if text.is_empty() {
                if zh {
                    "正在输入文字".to_string()
                } else {
                    "Typing text".to_string()
                }
            } else if zh {
                format!("输入「{}」", trim_snippet(text, 18))
            } else {
                format!("Type \"{}\"", trim_snippet(text, 18))
            };
            (label, "working", "working")
        }
        "screen_press" => {
            let key = pretty_key_spec(str_arg("key").unwrap_or(""));
            let label = if key.is_empty() {
                if zh {
                    "按下按键".to_string()
                } else {
                    "Pressing key".to_string()
                }
            } else if zh {
                format!("按下 {key}")
            } else {
                format!("Press {key}")
            };
            (label, "working", "working")
        }
        "screen_drag" => {
            let label = if zh {
                "正在拖拽".to_string()
            } else {
                "Dragging".to_string()
            };
            (label, "working", "working")
        }
        "screen_scroll" => {
            let dir = str_arg("direction").unwrap_or("").to_ascii_lowercase();
            let dy = args.get("dy").and_then(Value::as_f64).unwrap_or(0.0);
            let label = match (dir.as_str(), zh) {
                ("up", true) => "向上滚动",
                ("up", false) => "Scrolling up",
                ("down", true) => "向下滚动",
                ("down", false) => "Scrolling down",
                ("left", true) => "向左滚动",
                ("left", false) => "Scrolling left",
                ("right", true) => "向右滚动",
                ("right", false) => "Scrolling right",
                _ if dy > 0.0 => {
                    if zh {
                        "向上滚动"
                    } else {
                        "Scrolling up"
                    }
                }
                _ if dy < 0.0 => {
                    if zh {
                        "向下滚动"
                    } else {
                        "Scrolling down"
                    }
                }
                _ => {
                    if zh {
                        "滚动页面"
                    } else {
                        "Scrolling"
                    }
                }
            };
            (label.to_string(), "working", "working")
        }
        "screen_open" => {
            let label = match str_arg("app") {
                Some(app) if zh => format!("打开 {}", trim_snippet(app, 20)),
                Some(app) => format!("Open {}", trim_snippet(app, 20)),
                None if zh => "打开软件".to_string(),
                None => "Opening app".to_string(),
            };
            (label, "working", "working")
        }
        "screen_menu" => {
            let path = args
                .get("path")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join(" › ")
                })
                .unwrap_or_default();
            let label = if path.is_empty() {
                if zh {
                    "点击菜单栏".to_string()
                } else {
                    "Opening menu".to_string()
                }
            } else if zh {
                format!("点菜单「{}」", trim_snippet(&path, 18))
            } else {
                format!("Menu \"{}\"", trim_snippet(&path, 18))
            };
            (label, "working", "working")
        }
        "screen_apps" => (
            if zh {
                "查看打开的软件".to_string()
            } else {
                "Checking open apps".to_string()
            },
            "looking",
            "thinking",
        ),
        "screen_windows" => (
            if zh {
                "查看窗口列表".to_string()
            } else {
                "Checking windows".to_string()
            },
            "looking",
            "thinking",
        ),
        "screen_menus" => (
            if zh {
                "查看菜单选项".to_string()
            } else {
                "Checking menus".to_string()
            },
            "looking",
            "thinking",
        ),
        _ => (
            if zh {
                "正在处理下一步".to_string()
            } else {
                "Working on next step".to_string()
            },
            "working",
            "working",
        ),
    }
}

fn is_screen_capture_tool(tool: &str) -> bool {
    matches!(
        tool,
        "screen_look" | "screen_zoom" | "screen_state" | "screen_snapshot"
    )
}

fn clear_screen_indicator(app: &AppHandle) {
    if SCREEN_CAPTURE_DEPTH.swap(0, Ordering::SeqCst) > 0 {
        crate::tray::set_screen_indicator(app, false);
    }
}

fn control() -> &'static WatcherControl {
    CONTROL.get_or_init(WatcherControl::new)
}

/// Start the background watcher thread once during app setup.
pub fn spawn(app: AppHandle) {
    let _ = APP_HANDLE.set(app);
    let _ = control();
    thread::Builder::new()
        .name("computer-esc-stop".into())
        .spawn(watch_loop)
        .ok();
}

/// Whether a computer-use run is currently armed for Esc/takeover & HUD.
pub fn is_armed() -> bool {
    control().is_armed()
}

/// Whether the user just triggered double-Esc stop or move-to-take-over.
pub fn is_stopped() -> bool {
    STOPPED.load(Ordering::SeqCst)
}

/// Clear the stop latch when a new computer-use prompt run begins.
pub fn on_run_started(computer_use: bool) {
    if computer_use {
        STOPPED.store(false, Ordering::SeqCst);
        STOP_REASON.store(0, Ordering::SeqCst);
    }
}

/// Disarm the watcher once no computer-active runs remain.
pub fn on_run_finished(has_remaining_computer_active: bool) {
    if !has_remaining_computer_active {
        control().set_armed(false);
        STOPPED.store(false, Ordering::SeqCst);
        STOP_REASON.store(0, Ordering::SeqCst);
        IN_FLIGHT_INPUT.store(0, Ordering::SeqCst);
        if let Some(app) = APP_HANDLE.get() {
            clear_screen_indicator(app);
        }
    }
}

/// Overlay park point. Background keeps the last landing; Drive follows the mouse.
fn overlay_anchor() -> Option<(f64, f64)> {
    crate::computer_point_overlay::companion_anchor().or_else(current_cursor_pos)
}

fn mode_skips_takeover(mode: ComputerMode) -> bool {
    matches!(
        mode,
        ComputerMode::Guide | ComputerMode::Background | ComputerMode::DryRun
    )
}

fn is_input_tool(tool: &str) -> bool {
    matches!(
        tool,
        "screen_click"
            | "screen_click_label"
            | "screen_press"
            | "screen_scroll"
            | "screen_drag"
            | "screen_type"
            | "screen_set"
            | "screen_menu"
            | "screen_open"
    )
}

/// Called by `agent-doctor-computer` before executing any `screen_*` tool.
pub fn note_computer_tool(tool: &str, args: &Value) -> Result<()> {
    if tool == "screen_point" {
        return Ok(());
    }
    if is_stopped() {
        let msg = match StopReason::from_u8(STOP_REASON.load(Ordering::SeqCst)) {
            Some(StopReason::UserTakeover) => "你接管了鼠标或键盘，已暂停自动操作。",
            _ => "已连按两次 Esc 停下，不再操作电脑。",
        };
        bail!("{msg}");
    }
    if tool == "screen_press" {
        if let Some(key) = args.get("key").and_then(Value::as_str) {
            if is_esc_key_spec(key) {
                control().suppress_esc_briefly();
            }
        }
    }
    if is_input_tool(tool) {
        IN_FLIGHT_INPUT.fetch_add(1, Ordering::SeqCst);
    }
    if let Some(app) = APP_HANDLE.get() {
        if is_screen_capture_tool(tool) && SCREEN_CAPTURE_DEPTH.fetch_add(1, Ordering::SeqCst) == 0
        {
            crate::tray::set_screen_indicator(app, true);
        }
        if let Some(sessions) = app.try_state::<PromptSessionState>() {
            if sessions.mark_computer_active() {
                control().set_armed(true);
            }
        }
        let zh = is_zh_app(app);
        let (label, phase, drop_state) = describe_tool_action(tool, args, zh);
        let emitted = if let Ok(mut live) = live_state().lock() {
            live.next_step_id = live.next_step_id.wrapping_add(1).max(1);
            let id = live.next_step_id;
            live.phase = phase.to_string();
            live.active_step_id = Some(id);
            let step = ComputerStep {
                id,
                tool: tool.to_string(),
                label: label.clone(),
                status: "doing".to_string(),
                phase: phase.to_string(),
                at_ms: now_epoch_ms(),
            };
            live.steps.push(step.clone());
            if live.steps.len() > MAX_LIVE_STEPS {
                let drop_n = live.steps.len() - MAX_LIVE_STEPS;
                live.steps.drain(0..drop_n);
            }
            Some(step)
        } else {
            None
        };
        if let Some(step) = emitted {
            let _ = app.emit("computer-step", &step);
        }
        let click_has_coords = tool == "screen_click"
            && args.get("at_cursor").and_then(Value::as_bool) != Some(true)
            && args.get("x").is_some()
            && args.get("y").is_some();
        if !click_has_coords {
            if let Some((x, y)) = overlay_anchor() {
                if control().is_armed() {
                    crate::computer_point_overlay::show_persistent(drop_state, x, y, &label);
                } else {
                    // No run in this app will end and clear the drop, so it
                    // must go away by itself.
                    let hold = if tool == "screen_click" { 3.0 } else { 15.0 };
                    crate::computer_point_overlay::show_status(drop_state, x, y, &label, hold);
                }
            }
        }
    }
    Ok(())
}

/// Called by `agent-doctor-computer` right after a `screen_*` tool completes.
pub fn after_computer_tool(tool: &str, ok: bool) {
    if is_screen_capture_tool(tool) {
        let prev = SCREEN_CAPTURE_DEPTH.load(Ordering::SeqCst);
        if prev > 0 {
            let next = SCREEN_CAPTURE_DEPTH
                .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |v| {
                    Some(v.saturating_sub(1))
                })
                .unwrap_or(prev)
                .saturating_sub(1);
            if next == 0 {
                if let Some(app) = APP_HANDLE.get() {
                    crate::tray::set_screen_indicator(app, false);
                }
            }
        }
    }
    if is_input_tool(tool) {
        let prev = IN_FLIGHT_INPUT.load(Ordering::SeqCst);
        if prev > 0 {
            let _ = IN_FLIGHT_INPUT.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |v| {
                Some(v.saturating_sub(1))
            });
        }
        control().suppress_takeover(POST_INPUT_TAKEOVER_SUPPRESS);
    }
    if tool == "screen_point" {
        return;
    }
    if let Some(app) = APP_HANDLE.get() {
        let still_armed = control().is_armed();
        let next_phase = if !ok {
            "error"
        } else if still_armed {
            "thinking"
        } else {
            "done"
        };
        let updated = if let Ok(mut live) = live_state().lock() {
            live.phase = next_phase.to_string();
            let mut found = None;
            if let Some(active_id) = live.active_step_id.take() {
                if let Some(step) = live.steps.iter_mut().find(|s| s.id == active_id) {
                    step.status = if ok { "done" } else { "error" }.to_string();
                    step.phase = next_phase.to_string();
                    found = Some(step.clone());
                }
            }
            found
        } else {
            None
        };
        if let Some(step) = updated {
            let _ = app.emit("computer-step", &step);
        }
        let zh = is_zh_app(app);
        match drop_after_tool(still_armed, is_stopped(), tool, ok) {
            DropAfter::Keep => {}
            DropAfter::Hide => crate::computer_point_overlay::dismiss(),
            DropAfter::Failed => {
                if let Some((x, y)) = overlay_anchor() {
                    let msg = if zh {
                        "这一步没成功"
                    } else {
                        "Step didn't succeed"
                    };
                    crate::computer_point_overlay::show_status("error", x, y, msg, 1.5);
                }
            }
            DropAfter::Done => {
                if let Some((x, y)) = overlay_anchor() {
                    let msg = if zh { "好了" } else { "Done" };
                    crate::computer_point_overlay::show_status("done", x, y, msg, 0.7);
                }
            }
        }
    }
}

/// What the companion drop does once a tool has finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DropAfter {
    Keep,
    Hide,
    Failed,
    Done,
}

/// `screen_click` draws its own timed badge. A look has nothing to report: during
/// a run the drop stays, and without a run it goes away.
fn drop_after_tool(armed: bool, stopped: bool, tool: &str, ok: bool) -> DropAfter {
    if tool == "screen_click" || (stopped && !armed) {
        DropAfter::Keep
    } else if !ok {
        DropAfter::Failed
    } else if is_input_tool(tool) {
        DropAfter::Done
    } else if armed {
        DropAfter::Keep
    } else {
        DropAfter::Hide
    }
}

/// Detect whether a `screen_press` key spec sends Escape.
pub fn is_esc_key_spec(spec: &str) -> bool {
    spec.split('+').any(|part| {
        let token = part.trim();
        token.eq_ignore_ascii_case("esc") || token.eq_ignore_ascii_case("escape")
    })
}

fn takeover_disabled_by_env() -> bool {
    std::env::var("AGENT_DOCTOR_DISABLE_TAKEOVER")
        .ok()
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

fn takeover_watch_disabled() -> bool {
    takeover_disabled_by_env() || !mouse_takeover_enabled()
}

fn watch_loop() {
    let ctrl = control();
    let mut esc_detector = DoubleEscDetector::new();
    let mut takeover_detector = UserTakeoverDetector::new();
    loop {
        ctrl.wait_until_armed();
        let now = Instant::now();
        esc_detector.reset();
        let _ = esc_detector.observe(escape_key_down(), now);
        takeover_detector.reset(
            current_cursor_pos(),
            hid_input_counter(),
            now + ARM_TAKEOVER_GRACE,
        );
        let mut skip_takeover =
            mode_skips_takeover(effective_computer_mode()) || takeover_watch_disabled();
        let mut poll_count: u32 = 0;
        let mut last_followed: Option<(f64, f64)> = None;

        while ctrl.is_armed() {
            let now = Instant::now();
            if let Some(until) = ctrl.take_esc_suppress_until() {
                esc_detector.suppress_until(until);
            }
            if let Some(until) = ctrl.take_takeover_suppress_until() {
                takeover_detector.suppress_until(until);
            }
            let esc_down = escape_key_down();
            if !crate::voice_ptt::is_active() && esc_detector.observe(esc_down, now) {
                trigger_stop(StopReason::DoubleEsc);
                ctrl.set_armed(false);
                break;
            }
            let cursor_pos = current_cursor_pos();
            // Refresh mode roughly every 250ms rather than reading disk every 20ms.
            poll_count = poll_count.wrapping_add(1);
            #[allow(clippy::manual_is_multiple_of)]
            if poll_count % 12 == 0 {
                let next_skip =
                    mode_skips_takeover(effective_computer_mode()) || takeover_watch_disabled();
                if skip_takeover && !next_skip {
                    takeover_detector.reset(
                        cursor_pos,
                        hid_input_counter(),
                        now + POST_INPUT_TAKEOVER_SUPPRESS,
                    );
                }
                skip_takeover = next_skip;
            }
            if !skip_takeover && !takeover_watch_disabled() {
                let busy = IN_FLIGHT_INPUT.load(Ordering::SeqCst) > 0;
                if takeover_detector.observe(cursor_pos, hid_input_counter(), esc_down, busy, now) {
                    trigger_stop(StopReason::UserTakeover);
                    ctrl.set_armed(false);
                    break;
                }
            }
            // Drive mode keeps the drop beside the real pointer. Background
            // leaves it on the last landing, so the next flight starts there.
            if companion_overlay_enabled() && !mode_skips_takeover(effective_computer_mode()) {
                if let Some((cx, cy)) = cursor_pos {
                    let moved = match last_followed {
                        Some((lx, ly)) => (cx - lx).hypot(cy - ly) >= 2.0,
                        None => true,
                    };
                    if moved {
                        last_followed = Some((cx, cy));
                        crate::computer_point_overlay::move_to(cx, cy);
                    }
                }
            }
            thread::sleep(POLL_INTERVAL);
        }
    }
}

/// Cancel all currently active computer-use runs from an explicit UI button
/// (e.g. the island Stop button).
pub fn stop_computer_runs() -> usize {
    let count = APP_HANDLE
        .get()
        .and_then(|app| app.try_state::<PromptSessionState>())
        .map(|sessions| sessions.has_computer_active())
        .unwrap_or(false);
    trigger_stop(StopReason::DoubleEsc);
    control().set_armed(false);
    usize::from(count)
}

fn trigger_stop(reason: StopReason) {
    // Advance the shared cancellation generation first so any queued computer
    // actions waiting on HAND_LOCK are refused immediately.
    agent_doctor_computer::bump_action_generation();
    STOP_REASON.store(reason as u8, Ordering::SeqCst);
    STOPPED.store(true, Ordering::SeqCst);
    if reason == StopReason::UserTakeover {
        if let Some((x, y)) = current_cursor_pos() {
            let zh = APP_HANDLE.get().map(is_zh_app).unwrap_or(true);
            let msg = if zh {
                "你接管了操作，已暂停"
            } else {
                "Paused · you're in charge"
            };
            crate::computer_point_overlay::show_status("paused", x, y, msg, 2.2);
        } else {
            crate::computer_point_overlay::dismiss();
        }
    } else {
        crate::computer_point_overlay::dismiss();
    }
    let Some(app) = APP_HANDLE.get() else {
        return;
    };
    let Some(sessions) = app.try_state::<PromptSessionState>() else {
        return;
    };
    let stopped = sessions.cancel_computer_runs();
    for (owner, client_run_id) in stopped {
        prompt_log::event(
            "computer_esc_stop",
            &[
                ("run", client_run_id.as_str()),
                ("owner", owner.as_str()),
                ("reason", reason.as_str()),
            ],
        );
        let _ = app.emit_to(
            owner.as_str(),
            "computer-esc-stopped",
            json!({
                "client_run_id": client_run_id,
                "reason": reason.as_str(),
            }),
        );
    }
}

#[cfg(target_os = "macos")]
fn escape_key_down() -> bool {
    // kCGEventSourceStateHIDSystemState = 1, kVK_Escape = 53.
    const HID_SYSTEM_STATE: i32 = 1;
    const VK_ESCAPE: u16 = 53;
    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn CGEventSourceKeyState(state_id: i32, key: u16) -> bool;
    }
    unsafe { CGEventSourceKeyState(HID_SYSTEM_STATE, VK_ESCAPE) }
}

#[cfg(target_os = "macos")]
pub(crate) fn current_cursor_pos() -> Option<(f64, f64)> {
    #[repr(C)]
    struct CGPoint {
        x: f64,
        y: f64,
    }
    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGEventCreate(source: *const std::ffi::c_void) -> *const std::ffi::c_void;
        fn CGEventGetLocation(event: *const std::ffi::c_void) -> CGPoint;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFRelease(value: *const std::ffi::c_void);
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

#[cfg(target_os = "macos")]
fn hid_input_counter() -> Option<u64> {
    // kCGEventSourceStateHIDSystemState = 1
    // kCGEventLeftMouseDown = 1, kCGEventRightMouseDown = 3, kCGEventKeyDown = 10
    const HID: i32 = 1;
    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGEventSourceCounterForEventType(state_id: i32, event_type: u32) -> u32;
    }
    unsafe {
        let left = u64::from(CGEventSourceCounterForEventType(HID, 1));
        let right = u64::from(CGEventSourceCounterForEventType(HID, 3));
        let key = u64::from(CGEventSourceCounterForEventType(HID, 10));
        Some(left.wrapping_add(right).wrapping_add(key))
    }
}

#[cfg(windows)]
fn escape_key_down() -> bool {
    const VK_ESCAPE: i32 = 0x1B;
    #[link(name = "user32")]
    extern "C" {
        fn GetAsyncKeyState(v_key: i32) -> i16;
    }
    unsafe { (GetAsyncKeyState(VK_ESCAPE) as u16 & 0x8000) != 0 }
}

#[cfg(windows)]
pub(crate) fn current_cursor_pos() -> Option<(f64, f64)> {
    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }
    #[link(name = "user32")]
    extern "C" {
        fn GetCursorPos(lp_point: *mut Point) -> i32;
    }
    let mut pt = Point { x: 0, y: 0 };
    if unsafe { GetCursorPos(&mut pt) } != 0 {
        Some((f64::from(pt.x), f64::from(pt.y)))
    } else {
        None
    }
}

#[cfg(windows)]
fn hid_input_counter() -> Option<u64> {
    #[repr(C)]
    struct LastInputInfo {
        cb_size: u32,
        dw_time: u32,
    }
    #[link(name = "user32")]
    extern "C" {
        fn GetLastInputInfo(plii: *mut LastInputInfo) -> i32;
    }
    let mut info = LastInputInfo {
        cb_size: std::mem::size_of::<LastInputInfo>() as u32,
        dw_time: 0,
    };
    if unsafe { GetLastInputInfo(&mut info) } != 0 {
        Some(u64::from(info.dw_time))
    } else {
        None
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
fn escape_key_down() -> bool {
    false
}

#[cfg(not(any(target_os = "macos", windows)))]
pub(crate) fn current_cursor_pos() -> Option<(f64, f64)> {
    None
}

#[cfg(not(any(target_os = "macos", windows)))]
fn hid_input_counter() -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drop_goes_away_after_a_look_without_a_run() {
        let after = drop_after_tool;
        assert_eq!(after(false, false, "screen_look", true), DropAfter::Hide);
        assert_eq!(after(true, false, "screen_look", true), DropAfter::Keep);
        assert_eq!(after(false, false, "screen_open", true), DropAfter::Done);
        assert_eq!(after(false, false, "screen_look", false), DropAfter::Failed);
        assert_eq!(after(true, false, "screen_click", true), DropAfter::Keep);
        // After Esc or a takeover, its own badge stays as it is.
        assert_eq!(after(false, true, "screen_open", true), DropAfter::Keep);
    }

    #[test]
    fn single_press_and_hold_do_not_trigger() {
        let mut det = DoubleEscDetector::new();
        let t0 = Instant::now();
        assert!(!det.observe(false, t0));
        assert!(!det.observe(true, t0 + Duration::from_millis(20)));
        for step in 2..20 {
            assert!(!det.observe(true, t0 + Duration::from_millis(step * 20)));
        }
        assert!(!det.observe(false, t0 + Duration::from_millis(500)));
    }

    #[test]
    fn two_presses_within_window_trigger_and_reset() {
        let mut det = DoubleEscDetector::new();
        let t0 = Instant::now();
        assert!(!det.observe(true, t0));
        assert!(!det.observe(false, t0 + Duration::from_millis(60)));
        assert!(det.observe(true, t0 + Duration::from_millis(350)));
        assert!(!det.observe(false, t0 + Duration::from_millis(400)));
        assert!(!det.observe(true, t0 + Duration::from_millis(500)));
    }

    #[test]
    fn presses_beyond_window_do_not_trigger_until_next_pair() {
        let mut det = DoubleEscDetector::new();
        let t0 = Instant::now();
        assert!(!det.observe(true, t0));
        assert!(!det.observe(false, t0 + Duration::from_millis(50)));
        assert!(!det.observe(true, t0 + Duration::from_millis(1200)));
        assert!(!det.observe(false, t0 + Duration::from_millis(1250)));
        assert!(det.observe(true, t0 + Duration::from_millis(1600)));
    }

    #[test]
    fn synthetic_suppression_ignores_agent_esc() {
        let mut det = DoubleEscDetector::new();
        let t0 = Instant::now();
        det.suppress_until(t0 + Duration::from_millis(250));
        assert!(!det.observe(true, t0 + Duration::from_millis(20)));
        assert!(!det.observe(false, t0 + Duration::from_millis(80)));
        assert!(!det.observe(true, t0 + Duration::from_millis(120)));
        assert!(!det.observe(false, t0 + Duration::from_millis(260)));
        assert!(!det.observe(true, t0 + Duration::from_millis(300)));
        assert!(!det.observe(false, t0 + Duration::from_millis(350)));
        assert!(det.observe(true, t0 + Duration::from_millis(600)));
    }

    #[test]
    fn takeover_ignores_grace_and_agent_busy_then_fires_on_move_or_key() {
        let mut det = UserTakeoverDetector::new();
        let t0 = Instant::now();
        det.reset(
            Some((100.0, 100.0)),
            Some(10),
            t0 + Duration::from_millis(500),
        );
        // Movement inside grace window is ignored and refreshes baseline.
        assert!(!det.observe(
            Some((300.0, 300.0)),
            Some(11),
            false,
            false,
            t0 + Duration::from_millis(100)
        ));
        // After grace, small jitter does not fire.
        assert!(!det.observe(
            Some((305.0, 305.0)),
            Some(11),
            false,
            false,
            t0 + Duration::from_millis(600)
        ));
        // Large jump while agent is busy refreshes baseline without firing.
        assert!(!det.observe(
            Some((600.0, 600.0)),
            Some(12),
            false,
            true,
            t0 + Duration::from_millis(620)
        ));
        // Next poll after agent finishes is steady at (600, 600).
        assert!(!det.observe(
            Some((600.0, 600.0)),
            Some(12),
            false,
            false,
            t0 + Duration::from_millis(640)
        ));
        // Real user movement beyond threshold fires.
        assert!(det.observe(
            Some((630.0, 600.0)),
            Some(12),
            false,
            false,
            t0 + Duration::from_millis(660)
        ));
        // Bare Esc counter bump does not fire takeover (reserved for double-Esc).
        assert!(!det.observe(
            Some((630.0, 600.0)),
            Some(13),
            true,
            false,
            t0 + Duration::from_millis(680)
        ));
        // Non-Esc key/click counter bump fires takeover.
        assert!(det.observe(
            Some((630.0, 600.0)),
            Some(14),
            false,
            false,
            t0 + Duration::from_millis(700)
        ));
    }

    #[test]
    fn takeover_fires_on_slow_cumulative_drag_but_ignores_jitter() {
        let mut det = UserTakeoverDetector::new();
        let t0 = Instant::now();
        det.reset(Some((100.0, 100.0)), Some(0), t0);

        // Jitter back and forth inside the threshold around the anchor never fires.
        for (i, pos) in [(110.0, 100.0), (92.0, 105.0), (105.0, 95.0)]
            .into_iter()
            .enumerate()
        {
            assert!(!det.observe(
                Some(pos),
                Some(0),
                false,
                false,
                t0 + Duration::from_millis(20 * (i as u64 + 1)),
            ));
        }

        // Slow 6pt steps per 20ms tick (~300 pt/s) accumulate from the anchor and fire at 124.0.
        for step in 1..=3 {
            assert!(!det.observe(
                Some((100.0 + (step * 6) as f64, 100.0)),
                Some(0),
                false,
                false,
                t0 + Duration::from_millis(100 + 20 * step),
            ));
        }
        assert!(det.observe(
            Some((124.0, 100.0)),
            Some(0),
            false,
            false,
            t0 + Duration::from_millis(180),
        ));
    }

    #[test]
    fn mode_skips_takeover_for_non_drive_modes() {
        assert!(!mode_skips_takeover(ComputerMode::Drive));
        assert!(mode_skips_takeover(ComputerMode::Background));
        assert!(mode_skips_takeover(ComputerMode::Guide));
        assert!(mode_skips_takeover(ComputerMode::DryRun));
    }

    #[test]
    fn esc_key_spec_detection() {
        assert!(is_esc_key_spec("escape"));
        assert!(is_esc_key_spec("Esc"));
        assert!(is_esc_key_spec("command+escape"));
        assert!(!is_esc_key_spec("enter"));
        assert!(!is_esc_key_spec("command+c"));
    }

    #[test]
    fn pretty_key_spec_formats_modifiers_and_named_keys() {
        assert_eq!(pretty_key_spec("command+c"), "⌘C");
        assert_eq!(pretty_key_spec("cmd+shift+p"), "⌘⇧P");
        assert_eq!(pretty_key_spec("return"), "Return");
        assert_eq!(pretty_key_spec("escape"), "Esc");
        assert_eq!(pretty_key_spec("ctrl+space"), "⌃Space");
    }

    #[test]
    fn describe_tool_action_masks_secret_fields() {
        let (label_zh, phase, state) = describe_tool_action(
            "screen_set",
            &json!({ "label": "登录密码", "text": "hunter2" }),
            true,
        );
        assert_eq!(label_zh, "在私密输入框里填写");
        assert!(!label_zh.contains("hunter2"));
        assert_eq!(phase, "working");
        assert_eq!(state, "working");

        let (label_en, _, _) = describe_tool_action(
            "screen_set",
            &json!({ "label": "API Key", "text": "sk-secret" }),
            false,
        );
        assert_eq!(label_en, "Filling protected field");
        assert!(!label_en.contains("sk-secret"));

        let (look, look_phase, look_state) =
            describe_tool_action("screen_look", &json!({ "app": "Safari" }), true);
        assert_eq!(look, "看一眼 Safari");
        assert_eq!(look_phase, "looking");
        assert_eq!(look_state, "thinking");
    }
}
