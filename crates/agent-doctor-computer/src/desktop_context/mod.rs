//! Lightweight rolling desktop context memory collector and IPC handler.
//!
//! Runs inside the signed desktop app process, reuses native macOS/Windows AX
//! and window capture code, enforces pre-capture privacy filters, and serves
//! `screen_current` / `screen_history_search` over the existing `computer.sock`
//! (or Windows named pipe) IPC channel.

pub mod image_util;
pub(crate) mod ipc;
pub mod privacy;
pub mod text;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Result;
use serde::Serialize;

use agent_doctor_core::computer_prefs::load_computer_privacy;
use agent_doctor_core::store::desktop_context::{
    compute_content_hash, load_desktop_context_prefs, now_unix_ms, save_desktop_context_prefs,
    DesktopContextPrefs, DesktopContextStore, NewSnapshot, MAX_TEXT_BYTES,
};

use privacy::{check_window_privacy, PrivacyDecision};

pub(crate) use ipc::try_handle_ipc;

const POLL_INTERVAL: Duration = Duration::from_secs(2);
const DEBOUNCE_DELAY: Duration = Duration::from_millis(800);
const MIN_CAPTURE_GAP: Duration = Duration::from_secs(3);
const SAME_WINDOW_REFRESH: Duration = Duration::from_secs(15);
const PRUNE_INTERVAL: Duration = Duration::from_secs(60);
const MAX_WINDOW_REFS: usize = 32;

#[derive(Debug, Clone)]
pub(crate) struct ForegroundWindow {
    pub pid: i32,
    pub window_id: Option<u32>,
    pub app_id: String,
    pub app_name: String,
    pub title: String,
    pub window_key: String,
    pub frame: Option<(f64, f64, f64, f64)>,
    pub chrome_markers: Vec<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct AxTextRead {
    pub text: String,
    pub url: String,
    pub truncated: bool,
    pub frame: Option<(f64, f64, f64, f64)>,
    pub secure_rects: Vec<(f64, f64, f64, f64)>,
    pub has_unlocated_secure_field: bool,
}

#[derive(Debug, Clone)]
pub(crate) enum LastExternal {
    None,
    Allowed(ForegroundWindow),
    Excluded,
}

pub(crate) struct RuntimeState {
    pub last_external: LastExternal,
    pub refs: HashMap<String, ForegroundWindow>,
}

impl Default for RuntimeState {
    fn default() -> Self {
        Self {
            last_external: LastExternal::None,
            refs: HashMap::new(),
        }
    }
}

static STATE: OnceLock<Mutex<RuntimeState>> = OnceLock::new();
static COLLECTOR_RUNNING: AtomicBool = AtomicBool::new(false);

pub(crate) fn state() -> &'static Mutex<RuntimeState> {
    STATE.get_or_init(|| Mutex::new(RuntimeState::default()))
}

#[derive(Debug, Clone, Serialize)]
pub struct DesktopContextStatus {
    pub prefs: DesktopContextPrefs,
    pub supported: bool,
    pub accessibility_trusted: bool,
    pub screen_capture_trusted: bool,
    pub collector_running: bool,
    pub snapshot_count: usize,
}

pub fn get_status() -> DesktopContextStatus {
    let prefs = load_desktop_context_prefs();
    let count = DesktopContextStore::open_default()
        .and_then(|s| {
            let _ = s.prune_expired(now_unix_ms(), prefs.normalized_retention_minutes());
            s.count()
        })
        .unwrap_or(0);
    DesktopContextStatus {
        prefs,
        supported: platform_supported(),
        accessibility_trusted: platform_accessibility_trusted(),
        screen_capture_trusted: platform_screen_capture_trusted(),
        collector_running: COLLECTOR_RUNNING.load(Ordering::SeqCst),
        snapshot_count: count,
    }
}

pub fn sync_collector_state() {
    let prefs = load_desktop_context_prefs();
    if !prefs.enabled || !platform_supported() {
        return;
    }
    if COLLECTOR_RUNNING
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }
    let _ = thread::Builder::new()
        .name("ad-desktop-context".into())
        .spawn(collector_loop);
}

pub fn set_enabled(enabled: bool) -> Result<DesktopContextStatus> {
    let mut prefs = load_desktop_context_prefs();
    prefs.enabled = enabled;
    prefs.generation = prefs.generation.saturating_add(1);
    if !enabled {
        prefs.paused = false;
    }
    save_desktop_context_prefs(&prefs)?;
    if !enabled {
        reset_runtime_state();
        if let Ok(store) = DesktopContextStore::open_default() {
            let _ = store.clear_all();
        }
    } else {
        sync_collector_state();
    }
    Ok(get_status())
}

pub fn set_paused(paused: bool) -> Result<DesktopContextStatus> {
    let mut prefs = load_desktop_context_prefs();
    prefs.paused = paused;
    prefs.generation = prefs.generation.saturating_add(1);
    save_desktop_context_prefs(&prefs)?;
    if !paused && prefs.enabled {
        sync_collector_state();
    }
    Ok(get_status())
}

pub fn set_retention_minutes(minutes: u32) -> Result<DesktopContextStatus> {
    let mut prefs = load_desktop_context_prefs();
    prefs.retention_minutes =
        agent_doctor_core::store::desktop_context::normalize_retention_minutes(minutes);
    save_desktop_context_prefs(&prefs)?;
    if let Ok(store) = DesktopContextStore::open_default() {
        let _ = store.prune_expired(now_unix_ms(), prefs.retention_minutes);
        store.reclaim_disk();
    }
    Ok(get_status())
}

pub fn set_allow_visual(allow_visual: bool) -> Result<DesktopContextStatus> {
    let mut prefs = load_desktop_context_prefs();
    prefs.allow_visual = allow_visual;
    save_desktop_context_prefs(&prefs)?;
    Ok(get_status())
}

pub fn set_exclude_apps(apps: Vec<String>) -> Result<DesktopContextStatus> {
    let mut prefs = load_desktop_context_prefs();
    prefs.exclude_apps = apps;
    prefs.generation = prefs.generation.saturating_add(1);
    save_desktop_context_prefs(&prefs)?;
    if let Ok(store) = DesktopContextStore::open_default() {
        for app in &prefs.exclude_apps {
            let _ = store.delete_by_app(app);
        }
    }
    Ok(get_status())
}

pub fn clear_history() -> Result<DesktopContextStatus> {
    let mut prefs = load_desktop_context_prefs();
    prefs.generation = prefs.generation.saturating_add(1);
    save_desktop_context_prefs(&prefs)?;
    reset_runtime_state();
    if let Ok(store) = DesktopContextStore::open_default() {
        let _ = store.clear_all();
    }
    Ok(get_status())
}

fn reset_runtime_state() {
    if let Ok(mut guard) = state().lock() {
        guard.last_external = LastExternal::None;
        guard.refs.clear();
    }
}

pub(crate) fn remember_external_window(meta: ForegroundWindow) {
    if let Ok(mut guard) = state().lock() {
        if guard.refs.len() >= MAX_WINDOW_REFS {
            guard.refs.clear();
        }
        guard.refs.insert(meta.window_key.clone(), meta.clone());
        guard.last_external = LastExternal::Allowed(meta);
    }
}

fn collector_loop() {
    let mut last_seen_key = String::new();
    let mut last_seen_title = String::new();
    let mut pending_since: Option<Instant> = None;
    let mut last_capture_at: Option<Instant> = None;
    let mut last_prune_at = Instant::now();

    loop {
        let prefs = load_desktop_context_prefs();
        if !prefs.enabled {
            COLLECTOR_RUNNING.store(false, Ordering::SeqCst);
            return;
        }
        if last_prune_at.elapsed() >= PRUNE_INTERVAL {
            if let Ok(store) = DesktopContextStore::open_default() {
                let _ = store.prune_expired(now_unix_ms(), prefs.normalized_retention_minutes());
            }
            last_prune_at = Instant::now();
        }
        if prefs.paused || !platform_accessibility_trusted() {
            pending_since = None;
            thread::sleep(POLL_INTERVAL);
            continue;
        }
        if let Some(meta) = platform_read_foreground_meta() {
            let comp = load_computer_privacy();
            match check_window_privacy(
                &prefs,
                &comp,
                &meta.app_id,
                &meta.app_name,
                &meta.title,
                &meta.chrome_markers,
            ) {
                PrivacyDecision::OwnApp => {}
                PrivacyDecision::ExcludedApp | PrivacyDecision::PrivateBrowserWindow => {
                    if let Ok(mut guard) = state().lock() {
                        guard.last_external = LastExternal::Excluded;
                    }
                    pending_since = None;
                }
                PrivacyDecision::Allowed => {
                    remember_external_window(meta.clone());
                    if meta.window_key != last_seen_key || meta.title != last_seen_title {
                        last_seen_key = meta.window_key.clone();
                        last_seen_title = meta.title.clone();
                        pending_since = Some(Instant::now());
                    }
                    let due_debounce = pending_since.is_some_and(|t| t.elapsed() >= DEBOUNCE_DELAY);
                    let due_refresh =
                        last_capture_at.map_or(true, |t| t.elapsed() >= SAME_WINDOW_REFRESH);
                    let gap_ok = last_capture_at.map_or(true, |t| t.elapsed() >= MIN_CAPTURE_GAP);
                    if gap_ok && (due_debounce || due_refresh) {
                        let _ = capture_and_store(
                            &meta,
                            prefs.generation,
                            prefs.normalized_retention_minutes(),
                        );
                        last_capture_at = Some(Instant::now());
                        pending_since = None;
                    }
                }
                _ => {}
            }
        }
        thread::sleep(POLL_INTERVAL);
    }
}

fn capture_and_store(
    meta: &ForegroundWindow,
    gen_before: u64,
    retention_minutes: u32,
) -> Result<Option<i64>> {
    let read = platform_read_window_text(Some(meta.pid), MAX_TEXT_BYTES)?;
    if read.text.trim().is_empty() {
        return Ok(None);
    }
    let prefs_after = load_desktop_context_prefs();
    let comp_after = load_computer_privacy();
    if prefs_after.generation != gen_before || !prefs_after.is_capturing_active() {
        return Ok(None);
    }
    if check_window_privacy(
        &prefs_after,
        &comp_after,
        &meta.app_id,
        &meta.app_name,
        &meta.title,
        &meta.chrome_markers,
    ) != PrivacyDecision::Allowed
    {
        return Ok(None);
    }
    let store = DesktopContextStore::open_default()?;
    let snap = NewSnapshot {
        captured_at: now_unix_ms(),
        app_id: meta.app_id.clone(),
        app_name: meta.app_name.clone(),
        title: meta.title.clone(),
        url: read.url.clone(),
        window_key: meta.window_key.clone(),
        content_hash: compute_content_hash(&meta.title, &read.url, &read.text),
        text: read.text,
        truncated: read.truncated,
    };
    store.insert_or_dedup(&snap, retention_minutes)
}

pub(crate) fn platform_supported() -> bool {
    cfg!(any(target_os = "macos", windows))
}

pub fn accessibility_trusted() -> bool {
    platform_accessibility_trusted()
}

pub(crate) fn platform_accessibility_trusted() -> bool {
    #[cfg(target_os = "macos")]
    {
        crate::hand::desktop_context_platform::is_accessibility_trusted()
    }
    #[cfg(windows)]
    {
        crate::hand::desktop_context_platform::is_accessibility_trusted()
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        false
    }
}

pub(crate) fn platform_screen_capture_trusted() -> bool {
    #[cfg(target_os = "macos")]
    {
        crate::hand::desktop_context_platform::is_screen_capture_trusted()
    }
    #[cfg(windows)]
    {
        crate::hand::desktop_context_platform::is_screen_capture_trusted()
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        false
    }
}

pub(crate) fn platform_read_foreground_meta() -> Option<ForegroundWindow> {
    #[cfg(target_os = "macos")]
    {
        crate::hand::desktop_context_platform::read_foreground_meta()
    }
    #[cfg(windows)]
    {
        crate::hand::desktop_context_platform::read_foreground_meta()
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        None
    }
}

pub(crate) fn platform_read_window_meta_for_pid(pid: i32) -> Option<ForegroundWindow> {
    #[cfg(target_os = "macos")]
    {
        crate::hand::desktop_context_platform::read_window_meta_for_pid(pid)
    }
    #[cfg(windows)]
    {
        crate::hand::desktop_context_platform::read_window_meta_for_pid(pid)
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = pid;
        None
    }
}

pub(crate) fn platform_read_window_text(
    target_pid: Option<i32>,
    max_bytes: usize,
) -> Result<AxTextRead> {
    #[cfg(target_os = "macos")]
    {
        crate::hand::desktop_context_platform::read_window_text(target_pid, max_bytes)
    }
    #[cfg(windows)]
    {
        crate::hand::desktop_context_platform::read_window_text(target_pid, max_bytes)
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = (target_pid, max_bytes);
        anyhow::bail!("unsupported")
    }
}

pub(crate) fn platform_capture_single_window_jpeg(
    window_id: u32,
    frame: Option<(f64, f64, f64, f64)>,
    secure_rects: &[(f64, f64, f64, f64)],
    has_unlocated_secure: bool,
) -> Result<Vec<u8>> {
    #[cfg(target_os = "macos")]
    {
        crate::hand::desktop_context_platform::capture_single_window_jpeg(
            window_id,
            frame,
            secure_rects,
            has_unlocated_secure,
        )
    }
    #[cfg(windows)]
    {
        crate::hand::desktop_context_platform::capture_single_window_jpeg(
            window_id,
            frame,
            secure_rects,
            has_unlocated_secure,
        )
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = (window_id, frame, secure_rects, has_unlocated_secure);
        anyhow::bail!("unsupported")
    }
}

pub(crate) fn platform_ocr_single_window(
    window_id: u32,
    frame: Option<(f64, f64, f64, f64)>,
    secure_rects: &[(f64, f64, f64, f64)],
    has_unlocated_secure: bool,
) -> Result<String> {
    #[cfg(target_os = "macos")]
    {
        crate::hand::desktop_context_platform::ocr_single_window(
            window_id,
            frame,
            secure_rects,
            has_unlocated_secure,
        )
    }
    #[cfg(windows)]
    {
        crate::hand::desktop_context_platform::ocr_single_window(
            window_id,
            frame,
            secure_rects,
            has_unlocated_secure,
        )
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = (window_id, frame, secure_rects, has_unlocated_secure);
        anyhow::bail!("unsupported")
    }
}

#[cfg(test)]
mod tests;
