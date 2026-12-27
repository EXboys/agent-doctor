//! Global push-to-talk (`⌃Space` / `Ctrl+Space`) and click-to-talk controller
//! built directly on top of the existing `crate::speech` module (system local
//! dictation or signed-in cloud voice).
//!
//! Design:
//! - Single Rust-owned session so multiple windows (main, ask, multi-monitor
//!   islands) never race into `SpeechErrorCode::Busy`.
//! - Hold `⌃Space` (>= 300ms) and release to send, OR quick-tap `⌃Space`
//!   (or click the island mic button) to start listening and tap again / pause
//!   to send. Press `Esc` once at any time to cancel cleanly.
//! - Live `SpeechEvent::Partial` updates drive the cyan dual-ring Drop overlay
//!   near the cursor and the island voice strip simultaneously.
//! - While a computer-use run is armed, speaking a short stop phrase (e.g.
//!   "停下" / "stop") immediately calls `computer_esc_stop::stop_computer_runs()`.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use agent_doctor_voice::{SpeechErrorCode, SpeechEvent};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Listener};

const POLL_INTERVAL: Duration = Duration::from_millis(25);
const HOLD_THRESHOLD: Duration = Duration::from_millis(300);
const COMMIT_FLUSH_GRACE: Duration = Duration::from_millis(260);
const OVERLAY_TEXT_MAX_CHARS: usize = 26;

const COMMIT_NONE: u8 = 0;
const COMMIT_SEND: u8 = 1;
const COMMIT_ABORT: u8 = 2;

#[derive(Debug, Clone, Default)]
struct PttSnapshot {
    phase: String,
    text: String,
    error: String,
}

static APP_HANDLE: OnceLock<AppHandle> = OnceLock::new();
static ACTIVE: AtomicBool = AtomicBool::new(false);
static COMMIT_MODE: AtomicU8 = AtomicU8::new(COMMIT_NONE);
static SESSION_GEN: AtomicU64 = AtomicU64::new(0);
static LAST_PARTIAL: Mutex<String> = Mutex::new(String::new());
static ROUTE: OnceLock<Mutex<String>> = OnceLock::new();
static SNAPSHOT: OnceLock<Mutex<PttSnapshot>> = OnceLock::new();

fn route_lock() -> &'static Mutex<String> {
    ROUTE.get_or_init(|| Mutex::new("local".to_string()))
}

fn snapshot_lock() -> &'static Mutex<PttSnapshot> {
    SNAPSHOT.get_or_init(|| {
        Mutex::new(PttSnapshot {
            phase: "idle".to_string(),
            text: String::new(),
            error: String::new(),
        })
    })
}

fn is_zh(app: &AppHandle) -> bool {
    crate::commands::app_locale(app).is_zh()
}

fn trim_overlay_text(raw: &str) -> String {
    let compact: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = compact.chars().collect();
    if chars.len() <= OVERLAY_TEXT_MAX_CHARS {
        compact
    } else {
        // Keep the trailing spoken words so the user always sees what they just said.
        let tail: String = chars[chars.len() - (OVERLAY_TEXT_MAX_CHARS - 1)..]
            .iter()
            .collect();
        format!("…{tail}")
    }
}

pub fn clean_transcript(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Detect explicit short stop commands spoken while computer control is armed.
pub fn is_voice_stop_phrase(raw: &str) -> bool {
    let mut cleaned = raw
        .trim()
        .trim_end_matches(['。', '！', '？', '!', '?', '.', '，', ',', '…', ' '])
        .trim();
    for prefix in ["请", "快点", "赶紧", "快", "先"] {
        if let Some(rest) = cleaned.strip_prefix(prefix) {
            cleaned = rest.trim();
        }
    }
    let lower = cleaned.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "停" | "停下"
            | "停止"
            | "停下来"
            | "停一下"
            | "别动"
            | "别动了"
            | "不要动"
            | "暂停"
            | "算了"
            | "取消"
            | "别点了"
            | "停手"
            | "stop"
            | "pause"
            | "halt"
            | "cancel"
            | "stop it"
            | "stop please"
    )
}

pub fn error_message(code: &str, zh: bool) -> &'static str {
    match code {
        "permission_denied" if zh => "请先允许使用麦克风和语音识别。",
        "permission_denied" => "Allow microphone and speech recognition first.",
        "no_speech" if zh => "没听清，再说一次试试。",
        "no_speech" => "Didn't catch that. Try again.",
        "busy" if zh => "正在使用麦克风，请稍等。",
        "busy" => "Microphone is busy. Try again shortly.",
        "unavailable" if zh => "这台电脑暂不支持语音输入。",
        "unavailable" => "Voice input is unavailable on this computer.",
        "ask_closed" if zh => "请先打开对话窗口再发送语音。",
        "ask_closed" => "Open the chat window first to send voice commands.",
        _ if zh => "这次没能识别成功，请再试一次。",
        _ => "Couldn't transcribe that. Please try again.",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PttAction {
    Start,
    Commit,
    Cancel,
}

/// Edge detector supporting both hold-to-talk (`>= 300ms` → release sends)
/// and tap-to-toggle (`< 300ms` → release keeps listening, second tap sends).
#[derive(Debug, Default)]
pub struct PttKeyDetector {
    prev_combo: bool,
    prev_esc: bool,
    pressed_at: Option<Instant>,
    latched: bool,
}

impl PttKeyDetector {
    pub fn observe(
        &mut self,
        combo_down: bool,
        esc_down: bool,
        active: bool,
        now: Instant,
    ) -> Option<PttAction> {
        let esc_rising = esc_down && !self.prev_esc;
        self.prev_esc = esc_down;

        if esc_rising && active {
            self.pressed_at = None;
            self.latched = false;
            self.prev_combo = combo_down;
            return Some(PttAction::Cancel);
        }

        let combo_rising = combo_down && !self.prev_combo;
        let combo_falling = !combo_down && self.prev_combo;
        self.prev_combo = combo_down;

        if !active {
            self.latched = false;
            if combo_rising {
                self.pressed_at = Some(now);
                return Some(PttAction::Start);
            }
            if combo_falling {
                self.pressed_at = None;
            }
            return None;
        }

        // Currently active:
        if combo_rising {
            // Second press while latched (or started via mic click) commits.
            self.pressed_at = None;
            self.latched = false;
            return Some(PttAction::Commit);
        }
        if combo_falling {
            if let Some(started) = self.pressed_at.take() {
                if now.saturating_duration_since(started) >= HOLD_THRESHOLD {
                    return Some(PttAction::Commit);
                }
                // Quick tap → keep listening until natural pause or second tap.
                self.latched = true;
            }
        }
        None
    }
}

pub fn is_active() -> bool {
    ACTIVE.load(Ordering::SeqCst)
}

pub fn set_route(route: &str) {
    let normalized = if route.trim() == "cloud" {
        "cloud"
    } else {
        "local"
    };
    if let Ok(mut guard) = route_lock().lock() {
        guard.clear();
        guard.push_str(normalized);
    }
}

fn current_route() -> String {
    route_lock()
        .lock()
        .map(|g| g.clone())
        .unwrap_or_else(|_| "local".to_string())
}

pub fn current_state() -> Value {
    let Ok(snap) = snapshot_lock().lock() else {
        return json!({ "phase": "idle", "text": "", "error": "" });
    };
    json!({
        "phase": snap.phase,
        "text": snap.text,
        "error": snap.error,
    })
}

fn publish_state(app: &AppHandle, phase: &str, text: &str, error: &str) {
    if let Ok(mut snap) = snapshot_lock().lock() {
        snap.phase = phase.to_string();
        snap.text = text.to_string();
        snap.error = error.to_string();
    }
    crate::island::set_voice_peek(app, phase != "idle");
    let _ = app.emit(
        "voice-ptt-state",
        json!({
            "phase": phase,
            "text": text,
            "error": error,
        }),
    );
}

fn restore_overlay_after_voice(app: &AppHandle) {
    if crate::computer_esc_stop::is_armed() {
        let mode = agent_doctor_core::computer_prefs::effective_computer_mode();
        let zh = is_zh(app);
        let takeover = agent_doctor_core::computer_prefs::mouse_takeover_enabled()
            && mode == agent_doctor_core::computer_prefs::ComputerMode::Drive;
        let hint = if zh {
            match mode {
                agent_doctor_core::computer_prefs::ComputerMode::Drive if takeover => {
                    "思考中 · 动鼠标可接管"
                }
                agent_doctor_core::computer_prefs::ComputerMode::Drive => {
                    "思考中 · 连按两次 Esc 停下"
                }
                agent_doctor_core::computer_prefs::ComputerMode::DryRun => "试运行 · 只画圈不点击",
                agent_doctor_core::computer_prefs::ComputerMode::Guide => "只指不点 · 只画圈提示",
                agent_doctor_core::computer_prefs::ComputerMode::Background => {
                    "后台操作 · 连按两次 Esc 停下"
                }
            }
        } else {
            "Thinking…"
        };
        if let Some((x, y)) = crate::computer_esc_stop::current_cursor_pos() {
            crate::computer_point_overlay::show_persistent("thinking", x, y, hint);
        }
    } else {
        crate::computer_point_overlay::dismiss();
    }
}

fn schedule_idle_reset(app: AppHandle, gen: u64, delay: Duration) {
    thread::spawn(move || {
        thread::sleep(delay);
        if SESSION_GEN.load(Ordering::SeqCst) == gen && !ACTIVE.load(Ordering::SeqCst) {
            publish_state(&app, "idle", "", "");
        }
    });
}

/// Start listening if idle; commit and send if currently listening.
pub fn toggle() {
    if is_active() {
        commit();
    } else {
        start();
    }
}

/// Start a new global dictation session.
pub fn start() {
    let Some(app) = APP_HANDLE.get().cloned() else {
        return;
    };
    if ACTIVE
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }
    let gen = SESSION_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    COMMIT_MODE.store(COMMIT_NONE, Ordering::SeqCst);
    if let Ok(mut guard) = LAST_PARTIAL.lock() {
        guard.clear();
    }

    let zh = is_zh(&app);
    let lang = if zh { "zh-CN" } else { "en-US" }.to_string();
    let route = current_route();
    crate::speech::cancel_speak();
    play_cue(SoundCue::Begin);
    publish_state(&app, "listening", "", "");

    if let Some((x, y)) = crate::computer_esc_stop::current_cursor_pos() {
        let prompt = if zh {
            "正在听… 松开发送"
        } else {
            "Listening… release to send"
        };
        crate::computer_point_overlay::show_persistent("listening", x, y, prompt);
    }

    thread::Builder::new()
        .name("voice-ptt-dictate".into())
        .spawn(move || {
            let result = crate::speech::dictate(app.clone(), Some(lang), Some(route));
            let mode = COMMIT_MODE.load(Ordering::SeqCst);
            let partial = LAST_PARTIAL
                .lock()
                .map(|g| clean_transcript(&g))
                .unwrap_or_default();
            ACTIVE.store(false, Ordering::SeqCst);

            if mode == COMMIT_ABORT {
                play_cue(SoundCue::Cancel);
                publish_state(&app, "cancelled", "", "");
                restore_overlay_after_voice(&app);
                schedule_idle_reset(app, gen, Duration::from_millis(1200));
                return;
            }

            let zh = is_zh(&app);
            let final_text = match result {
                Ok(ok) => {
                    let t = clean_transcript(&ok.text);
                    if t.is_empty() {
                        partial
                    } else {
                        t
                    }
                }
                Err(err) if err.code == SpeechErrorCode::Cancelled => {
                    if mode == COMMIT_SEND {
                        partial
                    } else {
                        play_cue(SoundCue::Cancel);
                        publish_state(&app, "cancelled", "", "");
                        restore_overlay_after_voice(&app);
                        schedule_idle_reset(app, gen, Duration::from_millis(1600));
                        return;
                    }
                }
                Err(err) => {
                    let msg = if err.detail.contains("本机语音") || err.detail.contains("127.0.0.1")
                    {
                        err.detail.as_str()
                    } else {
                        error_message(err.code.as_str(), zh)
                    };
                    play_cue(SoundCue::Cancel);
                    publish_state(&app, "error", "", msg);
                    if let Some((x, y)) = crate::computer_esc_stop::current_cursor_pos() {
                        crate::computer_point_overlay::show_status("error", x, y, msg, 1.6);
                    }
                    schedule_idle_reset(app, gen, Duration::from_millis(2600));
                    return;
                }
            };

            if final_text.is_empty() {
                let msg = error_message("no_speech", zh);
                play_cue(SoundCue::Cancel);
                publish_state(&app, "error", "", msg);
                if let Some((x, y)) = crate::computer_esc_stop::current_cursor_pos() {
                    crate::computer_point_overlay::show_status("error", x, y, msg, 1.4);
                }
                schedule_idle_reset(app, gen, Duration::from_millis(2200));
                return;
            }

            // Short stop phrase while computer control is armed stops immediately.
            if crate::computer_esc_stop::is_armed() && is_voice_stop_phrase(&final_text) {
                let _ = crate::computer_esc_stop::stop_computer_runs();
                play_cue(SoundCue::Cancel);
                publish_state(&app, "stopped", &final_text, "");
                if let Some((x, y)) = crate::computer_esc_stop::current_cursor_pos() {
                    let msg = if zh {
                        "已按语音停下"
                    } else {
                        "Stopped by voice"
                    };
                    crate::computer_point_overlay::show_status("paused", x, y, msg, 1.5);
                }
                schedule_idle_reset(app, gen, Duration::from_millis(2400));
                return;
            }

            // Deliver straight to the active chat session via the existing island channel.
            match crate::island::island_send_text_with_source(
                app.clone(),
                String::new(),
                final_text.clone(),
                None,
                true,
            ) {
                Ok(()) => {
                    play_cue(SoundCue::Confirm);
                    publish_state(&app, "sent", &final_text, "");
                    if let Some((x, y)) = crate::computer_esc_stop::current_cursor_pos() {
                        let msg = if zh {
                            format!("收到「{}」", trim_overlay_text(&final_text))
                        } else {
                            format!("Sent \"{}\"", trim_overlay_text(&final_text))
                        };
                        crate::computer_point_overlay::show_status("done", x, y, &msg, 1.1);
                    }
                    schedule_idle_reset(app, gen, Duration::from_millis(2600));
                }
                Err(_) => {
                    let msg = error_message("ask_closed", zh);
                    play_cue(SoundCue::Cancel);
                    publish_state(&app, "error", &final_text, msg);
                    if let Some((x, y)) = crate::computer_esc_stop::current_cursor_pos() {
                        crate::computer_point_overlay::show_status("error", x, y, msg, 1.8);
                    }
                    schedule_idle_reset(app, gen, Duration::from_millis(2800));
                }
            }
        })
        .ok();
}

/// Finish the current dictation after a brief flush window and send the transcript.
pub fn commit() {
    if !is_active() {
        return;
    }
    if COMMIT_MODE
        .compare_exchange(COMMIT_NONE, COMMIT_SEND, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }
    let gen = SESSION_GEN.load(Ordering::SeqCst);
    thread::spawn(move || {
        thread::sleep(COMMIT_FLUSH_GRACE);
        if SESSION_GEN.load(Ordering::SeqCst) == gen && ACTIVE.load(Ordering::SeqCst) {
            crate::speech::cancel_dictation();
        }
    });
}

/// Abort the current dictation immediately without sending anything.
pub fn cancel() {
    if !is_active() {
        return;
    }
    COMMIT_MODE.store(COMMIT_ABORT, Ordering::SeqCst);
    crate::speech::abort_dictation();
}

/// Spawn the global `⌃Space` watcher and bridge `speech-event` partials into
/// the Drop overlay and island voice bar.
pub fn spawn(app: AppHandle) {
    if APP_HANDLE.set(app.clone()).is_err() {
        return;
    }
    let listener_app = app.clone();
    app.listen("speech-event", move |event| {
        if !ACTIVE.load(Ordering::Relaxed) {
            return;
        }
        let Ok(parsed) = serde_json::from_str::<Value>(event.payload()) else {
            return;
        };
        if parsed.get("type").and_then(Value::as_str) != Some("partial") {
            return;
        }
        let text = parsed
            .get("text")
            .and_then(Value::as_str)
            .map(clean_transcript)
            .unwrap_or_default();
        if text.is_empty() {
            return;
        }
        let changed = LAST_PARTIAL
            .lock()
            .map(|mut g| {
                if *g == text {
                    false
                } else {
                    *g = text.clone();
                    true
                }
            })
            .unwrap_or(false);
        if !changed {
            return;
        }
        publish_state(&listener_app, "listening", &text, "");
        if let Some((x, y)) = crate::computer_esc_stop::current_cursor_pos() {
            let shown = trim_overlay_text(&text);
            crate::computer_point_overlay::show_persistent("listening", x, y, &shown);
        }
    });

    thread::Builder::new()
        .name("voice-ptt-watcher".into())
        .spawn(watch_loop)
        .ok();
}

// Keep `SpeechEvent` referenced cleanly only for documentation/consistency.
const _: Option<SpeechEvent> = None;

fn watch_loop() {
    let mut detector = PttKeyDetector::default();
    let mut last_cursor: Option<(f64, f64)> = None;
    loop {
        let now = Instant::now();
        let active = is_active();
        let combo = ptt_combo_down();
        let esc = active && escape_key_down();
        match detector.observe(combo, esc, active, now) {
            Some(PttAction::Start) => start(),
            Some(PttAction::Commit) => commit(),
            Some(PttAction::Cancel) => cancel(),
            None => {}
        }
        if active && !crate::computer_esc_stop::is_armed() {
            if let Some((cx, cy)) = crate::computer_esc_stop::current_cursor_pos() {
                let moved = match last_cursor {
                    Some((lx, ly)) => (cx - lx).hypot(cy - ly) >= 2.0,
                    None => true,
                };
                if moved {
                    last_cursor = Some((cx, cy));
                    crate::computer_point_overlay::move_to(cx, cy);
                }
            }
        } else {
            last_cursor = None;
        }
        thread::sleep(POLL_INTERVAL);
    }
}

#[derive(Clone, Copy)]
enum SoundCue {
    Begin,
    Confirm,
    Cancel,
}

#[cfg(target_os = "macos")]
fn play_cue(cue: SoundCue) {
    #[link(name = "AudioToolbox", kind = "framework")]
    extern "C" {
        fn AudioServicesPlaySystemSound(sound_id: u32);
    }
    let id = match cue {
        SoundCue::Begin => 1113,
        SoundCue::Confirm => 1114,
        SoundCue::Cancel => 1115,
    };
    unsafe { AudioServicesPlaySystemSound(id) };
}

#[cfg(not(target_os = "macos"))]
fn play_cue(_cue: SoundCue) {}

#[cfg(target_os = "macos")]
fn ptt_combo_down() -> bool {
    const HID: i32 = 1;
    const VK_SPACE: u16 = 49;
    const VK_CTRL_L: u16 = 59;
    const VK_CTRL_R: u16 = 62;
    const VK_CMD_L: u16 = 55;
    const VK_CMD_R: u16 = 54;
    const VK_OPT_L: u16 = 58;
    const VK_OPT_R: u16 = 61;
    const VK_SHIFT_L: u16 = 56;
    const VK_SHIFT_R: u16 = 60;
    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn CGEventSourceKeyState(state_id: i32, key: u16) -> bool;
    }
    unsafe {
        let space = CGEventSourceKeyState(HID, VK_SPACE);
        if !space {
            return false;
        }
        let ctrl = CGEventSourceKeyState(HID, VK_CTRL_L) || CGEventSourceKeyState(HID, VK_CTRL_R);
        if !ctrl {
            return false;
        }
        let other = CGEventSourceKeyState(HID, VK_CMD_L)
            || CGEventSourceKeyState(HID, VK_CMD_R)
            || CGEventSourceKeyState(HID, VK_OPT_L)
            || CGEventSourceKeyState(HID, VK_OPT_R)
            || CGEventSourceKeyState(HID, VK_SHIFT_L)
            || CGEventSourceKeyState(HID, VK_SHIFT_R);
        !other
    }
}

#[cfg(target_os = "macos")]
fn escape_key_down() -> bool {
    const HID: i32 = 1;
    const VK_ESCAPE: u16 = 53;
    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn CGEventSourceKeyState(state_id: i32, key: u16) -> bool;
    }
    unsafe { CGEventSourceKeyState(HID, VK_ESCAPE) }
}

#[cfg(windows)]
fn ptt_combo_down() -> bool {
    const VK_SPACE: i32 = 0x20;
    const VK_CONTROL: i32 = 0x11;
    const VK_SHIFT: i32 = 0x10;
    const VK_MENU: i32 = 0x12; // Alt
    const VK_LWIN: i32 = 0x5B;
    const VK_RWIN: i32 = 0x5C;
    #[link(name = "user32")]
    extern "C" {
        fn GetAsyncKeyState(v_key: i32) -> i16;
    }
    let down = |k: i32| unsafe { (GetAsyncKeyState(k) as u16 & 0x8000) != 0 };
    down(VK_SPACE)
        && down(VK_CONTROL)
        && !down(VK_SHIFT)
        && !down(VK_MENU)
        && !down(VK_LWIN)
        && !down(VK_RWIN)
}

#[cfg(windows)]
fn escape_key_down() -> bool {
    #[link(name = "user32")]
    extern "C" {
        fn GetAsyncKeyState(v_key: i32) -> i16;
    }
    unsafe { (GetAsyncKeyState(0x1B) as u16 & 0x8000) != 0 }
}

#[cfg(not(any(target_os = "macos", windows)))]
fn ptt_combo_down() -> bool {
    false
}

#[cfg(not(any(target_os = "macos", windows)))]
fn escape_key_down() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_stop_phrase_matches_zh_and_en_variants() {
        for phrase in [
            "停",
            "停下。",
            "请停止！",
            "别动了",
            "暂停",
            "stop",
            "Stop!",
            "cancel",
        ] {
            assert!(is_voice_stop_phrase(phrase), "expected stop: {phrase}");
        }
        for phrase in ["帮我打开设置", "暂停视频", "stop by the store", "继续"] {
            assert!(
                !is_voice_stop_phrase(phrase),
                "should not be stop: {phrase}"
            );
        }
    }

    #[test]
    fn hold_and_release_starts_then_commits() {
        let mut det = PttKeyDetector::default();
        let t0 = Instant::now();
        assert_eq!(det.observe(true, false, false, t0), Some(PttAction::Start));
        assert_eq!(
            det.observe(true, false, true, t0 + Duration::from_millis(200)),
            None
        );
        assert_eq!(
            det.observe(false, false, true, t0 + Duration::from_millis(450)),
            Some(PttAction::Commit)
        );
    }

    #[test]
    fn quick_tap_latches_and_second_tap_commits() {
        let mut det = PttKeyDetector::default();
        let t0 = Instant::now();
        assert_eq!(det.observe(true, false, false, t0), Some(PttAction::Start));
        // Released quickly (< 300ms): stays listening.
        assert_eq!(
            det.observe(false, false, true, t0 + Duration::from_millis(120)),
            None
        );
        // Second press commits.
        assert_eq!(
            det.observe(true, false, true, t0 + Duration::from_millis(1500)),
            Some(PttAction::Commit)
        );
    }

    #[test]
    fn esc_cancels_active_session() {
        let mut det = PttKeyDetector::default();
        let t0 = Instant::now();
        assert_eq!(det.observe(true, false, false, t0), Some(PttAction::Start));
        assert_eq!(
            det.observe(false, true, true, t0 + Duration::from_millis(180)),
            Some(PttAction::Cancel)
        );
    }

    #[test]
    fn trim_overlay_keeps_trailing_words() {
        let short = "打开 Safari";
        assert_eq!(trim_overlay_text(short), "打开 Safari");
        let long = "这是一段非常非常长而且一直在继续往后面说话的实时语音转写内容测试";
        let trimmed = trim_overlay_text(long);
        assert!(trimmed.starts_with('…'));
        assert!(trimmed.ends_with("内容测试"));
        assert_eq!(trimmed.chars().count(), OVERLAY_TEXT_MAX_CHARS);
    }
}
