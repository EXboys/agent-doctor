use super::*;

pub(super) fn island_awake(snapshot: &Snapshot) -> bool {
    snapshot.active || snapshot.pending.is_some() || snapshot.lingering
}

/// Tall enough for the conversations on screen, and no taller.
pub(crate) fn peek_height(rows: u32, pending: bool) -> f64 {
    let count = rows.clamp(1, 6) as f64;
    // Room for the reply field or allow / deny under the row that is waiting.
    let actions = if pending { 72.0 } else { 0.0 };
    (28.0 + count * 104.0 + actions + 12.0).clamp(120.0, PEEK_HEIGHT)
}

pub(super) fn chrome_size(chrome: Chrome, rows: u32, pending: bool) -> (f64, f64) {
    match chrome {
        Chrome::Hidden | Chrome::Pill => (CHIP_WIDTH, CHIP_HEIGHT),
        Chrome::Peek => (PEEK_WIDTH, peek_height(rows, pending)),
    }
}

pub(super) fn view_for(chrome: Chrome, snapshot: &Snapshot, computer_hud: bool) -> IslandView {
    let shown = chrome != Chrome::Hidden;
    IslandView {
        shown,
        expanded: chrome == Chrome::Peek,
        title: snapshot.title.clone(),
        detail: snapshot.detail.clone(),
        attention: snapshot.pending.is_some(),
        pending: if shown {
            snapshot.pending.clone()
        } else {
            None
        },
        tone: snapshot.tone.clone(),
        computer_hud: shown && computer_hud,
    }
}

pub(crate) fn on_ask_closed(app: &AppHandle) {
    {
        let host = app.state::<IslandHost>();
        let mut guard = host.lock();
        let hide_when_idle = guard.snapshot.hide_when_idle;
        guard.snapshot = Snapshot::default();
        guard.snapshot.hide_when_idle = hide_when_idle;
        guard.pinned = false;
        guard.hold_open = false;
        guard.hovering = false;
        guard.parked_ask = false;
    }
    schedule_apply(app);
}

pub(super) fn schedule_apply(app: &AppHandle) {
    if !cfg!(any(target_os = "macos", windows)) {
        return;
    }
    if app.state::<IslandHost>().lock().request_apply() {
        hop(app, flush_ui);
    }
}

pub(super) fn defer_ui(app: &AppHandle, job: impl FnOnce(&AppHandle) + Send + 'static) {
    if !cfg!(any(target_os = "macos", windows)) {
        return;
    }
    if app.state::<IslandHost>().lock().defer_ui(Box::new(job)) {
        hop(app, flush_ui);
    }
}

// Windows 分支的屏幕跟随走 `flush_ui`（0.1.100-beta.21 起），唯一的剩余调用在
// not(windows) 的 `refresh_notch_screens` 和 macOS 的 `fold_if_click_is_outside`。
#[cfg(not(windows))]
pub(super) fn apply(app: &AppHandle) {
    if !cfg!(any(target_os = "macos", windows)) {
        return;
    }
    app.state::<IslandHost>().lock().dirty = true;
    flush_ui(app);
}

pub(super) fn flush_ui(app: &AppHandle) {
    if !cfg!(any(target_os = "macos", windows)) {
        return;
    }
    {
        let host = app.state::<IslandHost>();
        let mut guard = host.lock();
        guard.ui_scheduled = false;
        if guard.applying {
            return;
        }
        if !guard.has_pending_ui() {
            return;
        }
        guard.applying = true;
    }
    loop {
        drain_pending_restore(app);
        let run_apply = {
            let host = app.state::<IslandHost>();
            let mut guard = host.lock();
            std::mem::take(&mut guard.dirty)
        };
        if run_apply {
            apply_once(app);
        }
        drain_pending_places(app);
        drain_pending_focus(app);
        drain_deferred_ui(app);
        let host = app.state::<IslandHost>();
        let mut guard = host.lock();
        if !guard.has_pending_ui() {
            guard.applying = false;
            break;
        }
    }
}

pub(super) fn apply_once(app: &AppHandle) {
    ensure_hide_pref_loaded(app);
    ensure_chip_place_loaded(app);
    let ask_in_front = windows_ask_in_front(app);
    let (chrome, hud_active, snapshot, parked_ask, parked_main) = {
        let host = app.state::<IslandHost>();
        let mut guard = host.lock();
        // Coming back to the conversation closes the card once. Keep doing it
        // every refresh while Ask stays focused would fight a click that
        // opens the Windows chip again.
        if ask_in_front && !guard.ask_was_in_front {
            guard.hovering = false;
            guard.opened = false;
            guard.reading = false;
            guard.folded = false;
        }
        guard.ask_was_in_front = ask_in_front;
        let awake = island_awake(&guard.snapshot);
        let enabled = guard.enabled;
        let attention = pending_opens_card(guard.snapshot.pending.as_ref());
        let capturing = crate::commands::is_region_capture_open();
        let hud_active = enabled
            && !capturing
            && guard.computer_hud
            && !attention
            && guard.shot_paths.is_empty();
        #[cfg(windows)]
        let base_chrome = chrome_if_enabled(
            enabled,
            windows_status_chrome(
                ask_in_front,
                guard.hovering,
                attention,
                guard.snapshot.composing,
                guard.folded,
                guard.opened,
                guard.snapshot.hide_when_idle,
                awake,
            ),
        );
        #[cfg(not(windows))]
        let base_chrome = chrome_if_enabled(
            enabled,
            island_chrome(
                guard.hovering,
                attention,
                guard.snapshot.composing,
                guard.folded,
                guard.opened,
                guard.snapshot.hide_when_idle,
                awake,
            ),
        );
        let voice_active = enabled && !capturing && guard.voice_peek;
        let chrome = if capturing {
            Chrome::Hidden
        } else if hud_active || voice_active {
            Chrome::Peek
        } else {
            base_chrome
        };
        (
            chrome,
            hud_active,
            guard.snapshot.clone(),
            guard.parked_ask,
            guard.parked_main,
        )
    };

    if chrome == Chrome::Hidden {
        hide_island(app);
    } else {
        show_island(app, chrome, hud_active);
    }
    // A browser tool used to hide the ask and main windows. Bring back any
    // window that was hidden that way, and do not hide them again.
    if parked_ask || parked_main {
        reveal_parked(app, false);
    }

    let view = view_for(chrome, &snapshot, hud_active);
    let changed = {
        let host = app.state::<IslandHost>();
        let mut guard = host.lock();
        if guard.last_view == view {
            false
        } else {
            guard.last_view = view.clone();
            true
        }
    };
    if changed {
        for window in island_windows(app) {
            let _ = window.emit("island-view", &view);
        }
    }
}

pub(super) fn reveal_parked(app: &AppHandle, focus_ask: bool) {
    let (parked_ask, parked_main) = {
        let host = app.state::<IslandHost>();
        let guard = host.lock();
        (guard.parked_ask, guard.parked_main)
    };
    if parked_main {
        reveal_window(app, "main", false);
    }
    if parked_ask {
        reveal_window(app, "ask", focus_ask);
    }
    let host = app.state::<IslandHost>();
    let mut guard = host.lock();
    guard.parked_ask = false;
    guard.parked_main = false;
}

pub(super) fn reveal_window(app: &AppHandle, label: &str, focus: bool) {
    let Some(window) = app.get_webview_window(label) else {
        return;
    };
    let _ = window.unminimize();
    let _ = window.set_skip_taskbar(false);
    let _ = window.show();
    if focus {
        let _ = window.set_focus();
    }
}

fn set_island_click_through(window: &tauri::WebviewWindow, click_through: bool) {
    #[cfg(target_os = "macos")]
    set_overlay_click_through(window, click_through);
    #[cfg(not(target_os = "macos"))]
    let _ = window.set_ignore_cursor_events(click_through);
}

pub(super) fn hide_island(app: &AppHandle) {
    for window in island_windows(app) {
        set_island_click_through(&window, false);
        #[cfg(target_os = "macos")]
        order_out_overlay(&window);
        if window.is_visible().unwrap_or(false) {
            let _ = window.hide();
        }
    }
    let host = app.state::<IslandHost>();
    let mut guard = host.lock();
    guard.placed.clear();
}

pub(super) fn show_island(app: &AppHandle, chrome: Chrome, hud_active: bool) {
    #[cfg(target_os = "macos")]
    watch_outside_clicks(app);
    let monitors = monitors_for_island(app);
    if monitors.is_empty() {
        return;
    }
    let (rows, pending, reading, measured) = {
        let host = app.state::<IslandHost>();
        let guard = host.lock();
        (
            guard.snapshot.rows,
            pending_opens_card(guard.snapshot.pending.as_ref()),
            guard.reading,
            guard.content_height,
        )
    };
    let (_, mut peek_height) = chrome_size(chrome, rows, pending);
    // The page measures the card from its current rows. Collapsing a row
    // sends a shorter height, and the window follows.
    if measured > 0.0 {
        peek_height = measured.clamp(120.0, PEEK_HEIGHT);
    } else if hud_active {
        peek_height = 240.0;
    } else if reading || pending {
        peek_height = PEEK_HEIGHT;
    }
    let mut keep = Vec::new();
    for (index, monitor) in monitors.iter().enumerate() {
        let label = island_label(index);
        let Some(window) = ensure_island_window(app, &label) else {
            continue;
        };
        keep.push(label.clone());
        let Some((screen_x, screen_y, screen_w)) = status_origin(monitor) else {
            continue;
        };
        let (mut width, height, mut default_x, default_y, notch_inset) =
            status_frame(chrome, screen_x, screen_y, screen_w, peek_height, monitor);
        if hud_active && chrome == Chrome::Peek {
            let hud_w = HUD_WIDTH.min((screen_w - 32.0).max(320.0));
            width = width.min(hud_w);
            default_x = screen_x + (screen_w - width) / 2.0;
        }
        let (x, y) =
            chip_position_on_monitor(app, monitor, &label, default_x, default_y, width, height);
        let place_key = (
            x.round() as i32,
            y.round() as i32,
            width.round() as i32,
            height.round() as i32,
        );
        let needs_place = {
            let host = app.state::<IslandHost>();
            let guard = host.lock();
            guard.placed.get(&label) != Some(&place_key)
        };
        let was_visible = window.is_visible().unwrap_or(false);
        if needs_place || !was_visible {
            present_island(&window);
        }
        set_island_click_through(&window, hud_active);
        if needs_place {
            place_island_frame(&window, x, y, width, height);
            let host = app.state::<IslandHost>();
            let mut guard = host.lock();
            guard.placed.insert(label.clone(), place_key);
        }
        let px = notch_inset.round().max(0.0) as i32;
        let notch_changed = {
            let host = app.state::<IslandHost>();
            let mut guard = host.lock();
            if guard.notch_px.get(&label) == Some(&px) {
                false
            } else {
                guard.notch_px.insert(label, px);
                true
            }
        };
        if notch_changed {
            set_notch_inset(&window, px);
        }
    }
    for window in island_windows(app) {
        if !keep.iter().any(|label| label == window.label()) {
            set_island_click_through(&window, false);
            #[cfg(target_os = "macos")]
            order_out_overlay(&window);
            let _ = window.hide();
        }
    }
    ensure_screen_follow(app);
}

pub(super) fn island_label(index: usize) -> String {
    if index == 0 {
        ISLAND_LABEL.to_string()
    } else {
        format!("{ISLAND_LABEL}-{index}")
    }
}

pub(super) fn is_island_label(label: &str) -> bool {
    label == ISLAND_LABEL || label.starts_with(&format!("{ISLAND_LABEL}-"))
}

pub(super) fn island_windows(app: &AppHandle) -> Vec<tauri::WebviewWindow> {
    app.webview_windows()
        .into_iter()
        .filter(|(label, _)| is_island_label(label))
        .map(|(_, window)| window)
        .collect()
}

pub(super) fn monitors_for_island(app: &AppHandle) -> Vec<tauri::Monitor> {
    if let Ok(list) = app.available_monitors() {
        if !list.is_empty() {
            return list;
        }
    }
    let anchor = app
        .get_webview_window("ask")
        .or_else(|| app.get_webview_window("main"));
    let Some(window) = anchor else {
        return Vec::new();
    };
    window
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| window.primary_monitor().ok().flatten())
        .into_iter()
        .collect()
}

#[cfg(not(windows))]
pub(super) const MENU_BAR_FALLBACK: f64 = 24.0;

pub(super) fn ensure_island_window(app: &AppHandle, label: &str) -> Option<tauri::WebviewWindow> {
    if let Some(existing) = app.get_webview_window(label) {
        return Some(existing);
    }
    let window = WebviewWindowBuilder::new(app, label, WebviewUrl::App("island.html".into()))
        .title("Agent Doctor")
        .inner_size(CHIP_WIDTH, CHIP_HEIGHT)
        .resizable(false)
        .closable(false)
        .minimizable(false)
        .maximizable(false)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .skip_taskbar(true)
        .visible(false)
        .focused(false)
        .visible_on_all_workspaces(true)
        .accept_first_mouse(true)
        .background_color(tauri::webview::Color(0, 0, 0, 0))
        .build()
        .map_err(|err| {
            eprintln!("failed to open island window: {err}");
            err
        })
        .ok()?;
    Some(window)
}

pub(super) fn set_notch_inset(window: &tauri::WebviewWindow, px: i32) {
    let _ = window.eval(format!(
        "document.documentElement.style.setProperty('--island-notch','{px}px')"
    ));
}

pub(super) fn place_island_frame(
    window: &tauri::WebviewWindow,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) {
    let _ = window.set_size(LogicalSize::new(width, height));
    let _ = window.set_position(LogicalPosition::new(x, y));
    #[cfg(target_os = "macos")]
    pin_frame_to_screen_top(window, x, y, width, height);
}

#[cfg(target_os = "macos")]
pub(super) fn pin_frame_to_screen_top(
    window: &tauri::WebviewWindow,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSScreen;
    use objc2_foundation::{NSPoint, NSRect, NSSize};

    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let Ok(ptr) = window.ns_window() else {
        return;
    };
    if ptr.is_null() {
        return;
    }
    let screens = NSScreen::screens(mtm);
    let mut cocoa_top = 0.0f64;
    for screen in screens.iter() {
        let frame = screen.frame();
        cocoa_top = cocoa_top.max(frame.origin.y + frame.size.height);
    }
    unsafe {
        use objc2_app_kit::NSWindow;
        let host: &NSWindow = &*ptr.cast();
        let ns = overlay_target(host);
        ns.setFrame_display(
            NSRect {
                origin: NSPoint {
                    x,
                    y: cocoa_top - y - height,
                },
                size: NSSize { width, height },
            },
            false,
        );
    }
}

pub(super) fn present_island(window: &tauri::WebviewWindow) {
    #[cfg(target_os = "macos")]
    if order_front_without_activating(window) {
        return;
    }
    #[cfg(windows)]
    if present_status_chip(window) {
        return;
    }
    let _ = window.set_always_on_top(true);
    let _ = window.set_visible_on_all_workspaces(true);
    let _ = window.show();
}

/// Show the chip above other windows without taking the keyboard away from
/// the page the person is looking at. A later click on the chip still focuses it.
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
    }

    const GWL_EXSTYLE: i32 = -20;
    const WS_EX_TOOLWINDOW: isize = 0x80;
    const HWND_TOPMOST: isize = -1;
    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOMOVE: u32 = 0x0002;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const SWP_SHOWWINDOW: u32 = 0x0040;
    const SW_SHOWNOACTIVATE: i32 = 4;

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
        SetWindowPos(raw, HWND_TOPMOST as *mut c_void, 0, 0, 0, 0, flags) != 0
    }
}
