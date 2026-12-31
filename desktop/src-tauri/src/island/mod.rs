//! Top bar: a small window at the top of every screen.
//! On macOS, screens with a camera housing fill that housing. Others hang the
//! same bar just under the menu bar. While a browser tool runs, the normal
//! windows hide so the page can use the screen. The notch stays up.
//!
//! On Windows there is no housing. A rounded chip sits just under the top of
//! the work area while a turn needs to be seen. A click grows it into the same
//! card used on macOS (feed, questions, a short reply, screenshot-ask). It does
//! not hide the other windows. A screenshot started on the card stays on the
//! card. The person can drag the chip anywhere on its screen; the spot is
//! remembered until it no longer fits.

use std::collections::{HashMap, VecDeque};
#[cfg(target_os = "macos")]
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, WebviewUrl, WebviewWindowBuilder,
};

const ISLAND_LABEL: &str = "island";
const SCREEN_FOLLOW: Duration = Duration::from_millis(700);
const CHIP_WIDTH: f64 = 156.0;
const CHIP_HEIGHT: f64 = 28.0;
const PEEK_WIDTH: f64 = 640.0;
const HUD_WIDTH: f64 = 440.0;
const PEEK_HEIGHT: f64 = 460.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Chrome {
    Hidden,
    Pill,
    Peek,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IslandPending {
    pub kind: String,
    pub request_id: String,
    pub session_id: String,
    pub title: String,
    pub detail: String,
    /// Structured question payload. Empty for a plain reply.
    #[serde(default)]
    pub input_json: String,
    #[serde(default)]
    pub tool: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IslandSnapshotInput {
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub browser: bool,
    #[serde(default)]
    pub composing: bool,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default = "one_row")]
    pub rows: u32,
    #[serde(default)]
    pub pending: Option<IslandPending>,
    #[serde(default = "default_true")]
    pub hide_when_idle: bool,
    #[serde(default)]
    pub lingering: bool,
    #[serde(default)]
    pub tone: String,
    #[serde(default)]
    pub active_session_id: Option<String>,
    #[serde(default)]
    pub proactive_plan: Option<IslandProactivePlan>,
    #[serde(default)]
    pub proactive_title: String,
}

fn default_true() -> bool {
    true
}
fn one_row() -> u32 {
    1
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IslandView {
    pub(super) shown: bool,
    pub(super) expanded: bool,
    pub(super) title: String,
    pub(super) detail: String,
    #[serde(default)]
    pub(super) rows: Vec<IslandRowView>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) proactive_plan: Option<IslandProactivePlan>,
    pub(super) attention: bool,
    pub(super) pending: Option<IslandPending>,
    #[serde(default)]
    pub(super) tone: String,
    #[serde(default)]
    pub(super) computer_hud: bool,
}

#[derive(Debug, Clone)]
pub(super) struct Snapshot {
    active: bool,
    /// The page still reports a browser tool. Windows are not hidden for it.
    #[allow(dead_code)]
    browser: bool,
    /// macOS peeks the bar unless the person is typing. Windows keeps a chip.
    #[cfg_attr(windows, allow(dead_code))]
    composing: bool,
    title: String,
    detail: String,
    rows: u32,
    pending: Option<IslandPending>,
    hide_when_idle: bool,
    lingering: bool,
    tone: String,
    active_session_id: Option<String>,
    proactive_plan: Option<IslandProactivePlan>,
    proactive_title: String,
    rows_view: Vec<IslandRowView>,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            active: false,
            browser: false,
            composing: false,
            title: String::new(),
            detail: String::new(),
            rows: 1,
            pending: None,
            hide_when_idle: false,
            lingering: false,
            tone: String::new(),
            active_session_id: None,
            proactive_plan: None,
            proactive_title: String::new(),
            rows_view: Vec::new(),
        }
    }
}

impl From<IslandSnapshotInput> for Snapshot {
    fn from(input: IslandSnapshotInput) -> Self {
        Self {
            active: input.active,
            browser: input.browser,
            composing: input.composing,
            title: input.title,
            detail: input.detail,
            rows: input.rows.max(1),
            pending: input.pending,
            hide_when_idle: input.hide_when_idle,
            lingering: input.lingering,
            tone: input.tone,
            active_session_id: input.active_session_id.filter(|s| !s.trim().is_empty()),
            proactive_plan: input.proactive_plan,
            proactive_title: input.proactive_title,
            rows_view: Vec::new(),
        }
    }
}

type UiJob = Box<dyn FnOnce(&AppHandle) + Send + 'static>;

struct Inner {
    snapshot: Snapshot,
    hovering: bool,
    /// The person clicked outside, so a question stays a pill until they come back.
    folded: bool,
    /// They clicked the bar, so the card stays open until the next outside click.
    opened: bool,
    /// One conversation is open inside the card, so it takes the full fixed height.
    reading: bool,
    /// Height the card's rows need, measured by the page. Zero until it reports.
    content_height: f64,
    /// User asked to see the full conversation during this browser turn.
    hold_open: bool,
    /// User asked to keep the conversation window open until the turn ends.
    pinned: bool,
    /// Ask was hidden by an older browser turn. The next update shows it again.
    parked_ask: bool,
    /// Main window was hidden for the same reason.
    parked_main: bool,
    applying: bool,
    dirty: bool,
    /// One `flush_ui` message is already in flight to the UI thread.
    ui_scheduled: bool,
    /// Pending chip drag/commit waiting for the UI thread, keyed by window label.
    #[cfg_attr(not(windows), allow(dead_code))]
    pending_place: HashMap<String, (f64, f64, bool)>,
    /// Pending conversation restore: `Some((pin, Some(session_id)))` also switches chat.
    pending_restore: Option<(bool, Option<String>)>,
    /// Pending Windows foreground focus claim, drained after any resize finishes.
    #[cfg_attr(not(windows), allow(dead_code))]
    pending_focus: bool,
    /// One-shot UI actions (`emit`, `release_island_keyboard`) drained in FIFO order.
    deferred_ui: VecDeque<UiJob>,
    /// Whether the saved idle-hide choice has been read.
    pref_loaded: bool,
    /// The person can turn the top bar off in settings. On until they say otherwise.
    enabled: bool,
    /// Last placed size and screen origin, so status text can update without resizing.
    placed: HashMap<String, (i32, i32, i32, i32)>,
    /// Last `--island-notch` pixel value applied to each window, so streaming updates
    /// do not invoke `WebView::eval` (`ExecuteScript`) 25 times per second.
    notch_px: HashMap<String, i32>,
    /// Whether the saved chip spots have been read.
    chip_place_loaded: bool,
    /// Logical top-left of a chip, keyed by the physical origin of its work area.
    chip_place: HashMap<(i32, i32), (f64, f64)>,
    /// Logical top-left while a drag is in progress, keyed by window label.
    #[cfg_attr(not(windows), allow(dead_code))]
    chip_drag: HashMap<String, (f64, f64)>,
    /// Monitor work-area origins, so a new screen gets its own notch.
    #[cfg_attr(windows, allow(dead_code))]
    screen_sig: Vec<(i32, i32)>,
    last_view: IslandView,
    /// Screenshots waiting on the top bar. Empty once they are sent or dismissed.
    shot_paths: Vec<String>,
    /// Last seen Ask-in-front bit. Collapse the card only on the rising edge,
    /// so a click that opens it is not cleared on the next refresh.
    ask_was_in_front: bool,
    /// Active while a computer-use run is armed: expands into a translucent,
    /// click-through dashboard displaying only the computer-control module.
    computer_hud: bool,
    /// Temporarily expands the island while global push-to-talk voice input is
    /// active (and briefly during its status feedback), keeping it clickable.
    voice_peek: bool,
}

impl Default for Inner {
    fn default() -> Self {
        Self {
            snapshot: Snapshot::default(),
            hovering: false,
            folded: false,
            opened: false,
            reading: false,
            content_height: 0.0,
            hold_open: false,
            pinned: false,
            parked_ask: false,
            parked_main: false,
            applying: false,
            dirty: false,
            ui_scheduled: false,
            pending_place: HashMap::new(),
            pending_restore: None,
            pending_focus: false,
            deferred_ui: VecDeque::new(),
            pref_loaded: false,
            enabled: true,
            placed: HashMap::new(),
            notch_px: HashMap::new(),
            chip_place_loaded: false,
            chip_place: HashMap::new(),
            chip_drag: HashMap::new(),
            screen_sig: Vec::new(),
            last_view: IslandView {
                shown: false,
                expanded: false,
                title: String::new(),
                detail: String::new(),
                rows: Vec::new(),
                proactive_plan: None,
                attention: false,
                pending: None,
                tone: String::new(),
                computer_hud: false,
            },
            shot_paths: Vec::new(),
            ask_was_in_front: false,
            computer_hud: false,
            voice_peek: false,
        }
    }
}

impl Inner {
    /// Return whether the caller must post `flush_ui` to the UI thread.
    /// While `applying` or already scheduled, the running/queued pass drains
    /// every pending field on its own.
    fn schedule_ui(&mut self) -> bool {
        if self.applying || self.ui_scheduled {
            false
        } else {
            self.ui_scheduled = true;
            true
        }
    }

    fn request_apply(&mut self) -> bool {
        self.dirty = true;
        self.schedule_ui()
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    fn queue_place(&mut self, label: String, x: f64, y: f64, commit: bool) -> bool {
        let prev_commit = self
            .pending_place
            .get(&label)
            .is_some_and(|(_, _, prev)| *prev);
        self.pending_place
            .insert(label, (x, y, commit || prev_commit));
        self.schedule_ui()
    }

    fn queue_restore(&mut self, pin: bool, session_id: Option<String>) -> bool {
        match &mut self.pending_restore {
            Some((prev_pin, prev_session)) => {
                *prev_pin |= pin;
                if session_id.is_some() {
                    *prev_session = session_id;
                }
            }
            slot => *slot = Some((pin, session_id)),
        }
        self.dirty = true;
        self.schedule_ui()
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    fn request_focus(&mut self) -> bool {
        self.pending_focus = true;
        self.schedule_ui()
    }

    fn defer_ui(&mut self, job: UiJob) -> bool {
        self.deferred_ui.push_back(job);
        self.schedule_ui()
    }

    fn has_pending_ui(&self) -> bool {
        self.dirty
            || self.pending_restore.is_some()
            || !self.pending_place.is_empty()
            || self.pending_focus
            || !self.deferred_ui.is_empty()
    }
}

pub struct IslandHost {
    inner: Mutex<Inner>,
}

impl Default for IslandHost {
    fn default() -> Self {
        Self {
            inner: Mutex::new(Inner::default()),
        }
    }
}

impl IslandHost {
    /// A panic on another thread poisons this lock. Keep the window open and
    /// use the state that was left behind.
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|err| err.into_inner())
    }
}

/// A tool asking for Allow should stay on the chip. The conversation window
/// already has the buttons; opening the card only covers them.
fn pending_opens_card(pending: Option<&IslandPending>) -> bool {
    pending.is_some_and(|item| item.kind != "choice")
}

/// On macOS the bar can stay up, or hide until a turn is running.
/// Hover peeks. A click on the bar keeps it open.
/// A question opens it unless the person is typing or they just clicked somewhere else.
#[cfg(not(windows))]
pub(crate) fn island_chrome(
    hovering: bool,
    attention: bool,
    composing: bool,
    folded: bool,
    opened: bool,
    hide_when_idle: bool,
    awake: bool,
) -> Chrome {
    if hide_when_idle && !awake && !hovering && !opened {
        return Chrome::Hidden;
    }
    if hovering || opened || (attention && !composing && !folded) {
        Chrome::Peek
    } else {
        Chrome::Pill
    }
}

/// A short chip. It stays while nothing is running unless hide-when-idle is
/// on, and a click grows it into the card either way. While a turn is running
/// and the conversation window is already in front, the chip stays short until
/// that click. A question opens the card on its own, except Allow/Deny, whose
/// buttons already live in the conversation window.
#[cfg_attr(not(windows), allow(dead_code))]
#[allow(clippy::too_many_arguments)]
pub(crate) fn windows_status_chrome(
    ask_in_front: bool,
    hovering: bool,
    attention: bool,
    composing: bool,
    folded: bool,
    opened: bool,
    hide_when_idle: bool,
    awake: bool,
) -> Chrome {
    if hide_when_idle && !awake && !hovering && !opened {
        return Chrome::Hidden;
    }
    // Coming back to the conversation clears hover/opened in `apply_once`.
    // While Ask is already in front, keep a short chip unless the person
    // explicitly opened the card again.
    if ask_in_front && !hovering && !opened {
        return Chrome::Pill;
    }
    if hovering || opened || (attention && !composing && !folded) {
        Chrome::Peek
    } else {
        Chrome::Pill
    }
}

/// The conversation window is visible and focused, so the person can already
/// read what the turn is doing.
fn windows_ask_in_front(app: &AppHandle) -> bool {
    #[cfg(windows)]
    {
        let Some(window) = app.get_webview_window("ask") else {
            return false;
        };
        if window.is_minimized().unwrap_or(false) || !window.is_visible().unwrap_or(false) {
            return false;
        }
        window.is_focused().unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        false
    }
}

/// Ask gained or lost focus. The chip follows on the next UI message.
/// Resizing from inside the focus callback calls WebView2 `SetBounds` while
/// that callback is still on the stack, and the window then stops closing.
pub(crate) fn on_ask_focus_changed(app: &AppHandle) {
    #[cfg(windows)]
    schedule_apply(app);
    #[cfg(not(windows))]
    let _ = app;
}

/// Build the hidden chip at startup. Creating a WebView2 window on the first
/// focus change can stall the click that needed the status.
#[cfg(windows)]
pub(crate) fn prepare_status_chip(app: &AppHandle) {
    if ensure_island_window(app, ISLAND_LABEL).is_some() {
        ensure_screen_follow(app);
    }
}

mod commands;
mod layout;
mod lifecycle;
mod macos_panel;
mod prefs;
mod projection;
#[cfg(test)]
mod tests;
mod window;

pub use self::commands::*;
use self::layout::*;
use self::lifecycle::*;
use self::macos_panel::*;
use self::prefs::*;
pub use self::projection::*;
use self::window::*;

pub(crate) use self::lifecycle::{
    bring_ask_forward, island_bar_enabled, on_capture_state_changed, on_task_runs_changed,
    present_island_shot, present_island_shot_failure, set_computer_hud, set_voice_peek,
};
pub(crate) use self::window::on_ask_closed;
