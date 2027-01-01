use super::*;

pub(super) fn hop(app: &AppHandle, f: impl FnOnce(&AppHandle) + Send + 'static) {
    let app = app.clone();
    #[cfg(windows)]
    {
        // `tauri-runtime-wry` runs `run_on_main_thread` inline when the caller
        // is already the UI thread. Sync commands run inside WebView2's
        // `WebMessageReceived` on that thread, so an inline call re-enters
        // `SetBounds` and stops the window from closing. Posting from one
        // dedicated worker thread forces `EventLoopProxy::send_event`
        // (`PostMessageW`) in strict FIFO order without spawning Tokio tasks.
        type PostJob = Box<dyn FnOnce() + Send + 'static>;
        static POSTER: std::sync::OnceLock<std::sync::mpsc::Sender<PostJob>> =
            std::sync::OnceLock::new();
        let tx = POSTER.get_or_init(|| {
            let (tx, rx) = std::sync::mpsc::channel::<PostJob>();
            std::thread::spawn(move || {
                while let Ok(job) = rx.recv() {
                    job();
                }
            });
            tx
        });
        let _ = tx.send(Box::new(move || {
            let again = app.clone();
            let _ = app.run_on_main_thread(move || f(&again));
        }));
    }
    #[cfg(not(windows))]
    {
        let _ = app.clone().run_on_main_thread(move || f(&app));
    }
}

pub(super) fn store_snapshot(app: &AppHandle, input: IslandSnapshotInput) {
    let host = app.state::<IslandHost>();
    let mut guard = host.lock();
    let mut next = Snapshot::from(input);
    next.hide_when_idle = guard.snapshot.hide_when_idle;
    if !next.active {
        guard.pinned = false;
        guard.hold_open = false;
    }
    let prev_request = guard
        .snapshot
        .pending
        .as_ref()
        .map(|item| item.request_id.clone());
    let next_request = next.pending.as_ref().map(|item| item.request_id.clone());
    if prev_request != next_request && pending_opens_card(next.pending.as_ref()) {
        guard.folded = false;
    }
    guard.snapshot = next;
}

pub(crate) fn on_task_runs_changed(app: &AppHandle) {
    let next_pending = app
        .try_state::<crate::task_runs::TaskRunRegistry>()
        .and_then(|reg| {
            reg.snapshot()
                .runs
                .into_iter()
                .find(|r| {
                    r.status == crate::task_runs::TaskStatus::WaitingApproval
                        && !r.pending.is_empty()
                })
                .and_then(|r| r.pending.first().map(project_pending))
        });
    {
        let host = app.state::<IslandHost>();
        let mut guard = host.lock();
        let prev_req = guard
            .last_view
            .pending
            .as_ref()
            .map(|p| p.request_id.as_str());
        let next_req = next_pending.as_ref().map(|p| p.request_id.as_str());
        if prev_req != next_req && pending_opens_card(next_pending.as_ref()) {
            guard.folded = false;
        }
    }
    schedule_apply(app);
}

pub(super) fn schedule_restore(app: &AppHandle, pin: bool, session_id: Option<String>) {
    if !cfg!(any(target_os = "macos", windows)) {
        return;
    }
    if app
        .state::<IslandHost>()
        .lock()
        .queue_restore(pin, session_id)
    {
        hop(app, flush_ui);
    }
}

pub(super) fn drain_pending_restore(app: &AppHandle) {
    let pending = app.state::<IslandHost>().lock().pending_restore.take();
    let Some((pin, session_id)) = pending else {
        return;
    };
    bring_conversation_to_front(app, pin);
    if let Some(session_id) = session_id {
        if let Some(window) = app.get_webview_window("ask") {
            let _ = window.emit("island-open-session", session_id);
        }
    }
}

pub(super) fn bring_conversation_to_front(app: &AppHandle, pin: bool) {
    release_island_keyboard(app);
    {
        let host = app.state::<IslandHost>();
        let mut guard = host.lock();
        if pin {
            guard.pinned = true;
        } else {
            guard.hold_open = true;
        }
        guard.hovering = false;
        guard.opened = false;
        guard.reading = false;
        guard.folded = true;
        guard.parked_ask = false;
        guard.parked_main = false;
    }
    // Remember this before activation. Bringing the app forward can unhide or
    // unminimize the home window; the island only asked for the conversation.
    let main_rest = crate::windows::main_window_rest(app);
    let bring = || {
        activate_app();
        crate::windows::present_ask_window(app);
        crate::windows::settle_main_window(app, main_rest);
    };
    // The click that asked for the conversation is still on the top bar.
    // Without this, that click would be treated as "stay on this desktop".
    #[cfg(target_os = "macos")]
    crate::macos_activation::allow(bring);
    #[cfg(not(target_os = "macos"))]
    bring();
}

pub(super) fn drain_pending_places(app: &AppHandle) {
    #[cfg(windows)]
    {
        loop {
            let batch: Vec<(String, (f64, f64, bool))> = {
                let host = app.state::<IslandHost>();
                let mut guard = host.lock();
                if guard.pending_place.is_empty() {
                    return;
                }
                guard.pending_place.drain().collect()
            };
            for (label, (x, y, commit)) in batch {
                place_status_chip(app, &label, x, y, commit);
            }
        }
    }
    #[cfg(not(windows))]
    let _ = app;
}

pub(super) fn drain_pending_focus(app: &AppHandle) {
    #[cfg(windows)]
    {
        let wanted = {
            let host = app.state::<IslandHost>();
            let mut guard = host.lock();
            std::mem::take(&mut guard.pending_focus)
        };
        if wanted {
            claim_island_keyboard(app);
        }
    }
    #[cfg(not(windows))]
    let _ = app;
}

pub(super) fn drain_deferred_ui(app: &AppHandle) {
    loop {
        let next = app.state::<IslandHost>().lock().deferred_ui.pop_front();
        let Some(job) = next else {
            return;
        };
        job(app);
    }
}

/// Toggle the translucent, click-through computer-control dashboard mode.
/// While active (and no user-facing question or screenshot needs clicks),
/// the island stays expanded and passes all pointer events straight through.
pub(crate) fn set_computer_hud(app: &AppHandle, active: bool) {
    let changed = {
        let host = app.state::<IslandHost>();
        let mut guard = host.lock();
        if guard.computer_hud == active {
            false
        } else {
            guard.computer_hud = active;
            guard.folded = false;
            guard.content_height = 0.0;
            if active {
                guard.hovering = false;
                guard.opened = false;
                guard.reading = false;
            }
            true
        }
    };
    if changed {
        if active {
            defer_ui(app, release_island_keyboard);
        }
        schedule_apply(app);
    }
}

/// Temporarily expand the island while global push-to-talk voice is active so
/// the live transcript and cancel button are visible without forcing the user
/// to hover first. Restores normal chrome automatically once cleared.
pub(crate) fn set_voice_peek(app: &AppHandle, active: bool) {
    let changed = {
        let host = app.state::<IslandHost>();
        let mut guard = host.lock();
        if guard.voice_peek == active {
            false
        } else {
            guard.voice_peek = active;
            if active {
                guard.folded = false;
            }
            guard.content_height = 0.0;
            true
        }
    };
    if changed {
        schedule_apply(app);
    }
}

/// Hide the top bar while a screen-region picker is open, and bring it back after.
pub(crate) fn on_capture_state_changed(app: &AppHandle) {
    let capturing = crate::commands::is_region_capture_open();
    {
        let host = app.state::<IslandHost>();
        let mut guard = host.lock();
        if capturing {
            guard.hovering = false;
            guard.opened = false;
            guard.reading = false;
        } else if !guard.shot_paths.is_empty() {
            // Esc on a later shot should bring the pictures already taken back.
            guard.hovering = true;
            guard.opened = true;
            guard.folded = false;
        }
    }
    if capturing {
        defer_ui(app, release_island_keyboard);
    }
    schedule_apply(app);
}

/// Bring the Ask conversation forward after capturing a region on another Space,
/// without unhiding or unminimizing the home window.
pub(crate) fn bring_ask_forward(app: &AppHandle) {
    schedule_restore(app, false, None);
}

pub(super) fn mark_island_card_open(app: &AppHandle) {
    let host = app.state::<IslandHost>();
    let mut guard = host.lock();
    guard.hovering = true;
    guard.opened = true;
    guard.folded = false;
}

/// The shot stays on the current desktop. The conversation window is created
/// in the background when it is missing, and it is not shown or focused.
pub(crate) fn island_bar_enabled(app: &AppHandle) -> bool {
    ensure_hide_pref_loaded(app);
    app.state::<IslandHost>().lock().enabled
}

pub(crate) fn present_island_shot(app: &AppHandle, path: String) {
    let path = std::fs::canonicalize(&path)
        .map(|full| full.to_string_lossy().into_owned())
        .unwrap_or(path);
    let missing_ask_runtime = app
        .get_webview_window("ask")
        .is_none()
        .then(crate::windows::default_ask_runtime);
    {
        let host = app.state::<IslandHost>();
        let mut guard = host.lock();
        let known = guard.shot_paths.iter().any(|item| item == &path);
        if !known && guard.shot_paths.len() < ISLAND_SHOT_CAP {
            guard.shot_paths.push(path.clone());
        }
    }
    mark_island_card_open(app);
    schedule_apply(app);
    defer_ui(app, move |app| {
        if let Some(runtime) = missing_ask_runtime.as_deref() {
            let _ = crate::windows::ensure_ask_window(app, runtime);
        }
        let payload = serde_json::json!({ "path": path });
        for window in island_windows(app) {
            let _ = window.emit("island-shot", &payload);
        }
    });
}

pub(crate) fn present_island_shot_failure(app: &AppHandle, message: String) {
    mark_island_card_open(app);
    schedule_apply(app);
    defer_ui(app, move |app| {
        for window in island_windows(app) {
            let _ = window.emit("island-shot-failed", &message);
        }
    });
}

pub(super) fn activate_app() {
    #[cfg(target_os = "macos")]
    {
        use objc2::msg_send;
        use objc2::runtime::{AnyClass, AnyObject};

        let Some(cls) = AnyClass::get(c"NSApplication") else {
            return;
        };
        unsafe {
            let app: *mut AnyObject = msg_send![cls, sharedApplication];
            if !app.is_null() {
                let _: () = msg_send![app, activateIgnoringOtherApps: true];
            }
        }
    }
}

/// Show the chip above other windows without taking the keyboard away from
/// the page the person is looking at. A later click on the chip still focuses it.
/// The redraw is there because WebView2 can leave a transparent chip black
/// until the next pointer move.
#[cfg(windows)]
pub(super) fn present_status_chip(window: &tauri::WebviewWindow) -> bool {
    use std::ffi::c_void;

    #[link(name = "user32")]
    extern "system" {
        fn GetWindowLongPtrW(hwnd: *mut c_void, index: i32) -> isize;
        fn IsWindowVisible(hwnd: *mut c_void) -> i32;
        fn SetWindowLongPtrW(hwnd: *mut c_void, index: i32, new_long: isize) -> isize;
        fn SetWindowPos(
            hwnd: *mut c_void,
            insert_after: *mut c_void,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> i32;
        fn ShowWindow(hwnd: *mut c_void, cmd: i32) -> i32;
        fn RedrawWindow(
            hwnd: *mut c_void,
            rect: *const c_void,
            region: *mut c_void,
            flags: u32,
        ) -> i32;
    }

    const GWL_EXSTYLE: i32 = -20;
    const WS_EX_TOOLWINDOW: isize = 0x80;
    const HWND_TOPMOST: isize = -1;
    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOMOVE: u32 = 0x0002;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const SWP_SHOWWINDOW: u32 = 0x0040;
    const SW_SHOWNOACTIVATE: i32 = 4;
    const RDW_PAINT: u32 = 0x0001 | 0x0080 | 0x0100;

    let Ok(hwnd) = window.hwnd() else {
        return false;
    };
    let raw = hwnd.0;
    unsafe {
        let style = GetWindowLongPtrW(raw, GWL_EXSTYLE);
        if style & WS_EX_TOOLWINDOW == 0 {
            SetWindowLongPtrW(raw, GWL_EXSTYLE, style | WS_EX_TOOLWINDOW);
        }
        let visible = IsWindowVisible(raw) != 0;
        let mut flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        if !visible {
            let _ = ShowWindow(raw, SW_SHOWNOACTIVATE);
            flags |= SWP_SHOWWINDOW;
        }
        let shown = SetWindowPos(raw, HWND_TOPMOST as *mut c_void, 0, 0, 0, 0, flags) != 0;
        let _ = RedrawWindow(raw, std::ptr::null(), std::ptr::null_mut(), RDW_PAINT);
        shown
    }
}
