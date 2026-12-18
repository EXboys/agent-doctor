use super::*;

/// Windows has no menu bar to clear. A small gap keeps the chip off the edge.
#[cfg_attr(not(windows), allow(dead_code))]
pub(super) const STATUS_TOP_GAP: f64 = 8.0;

#[cfg(not(windows))]
pub(super) struct TopAnchor {
    pub(super) notch_x: f64,
    pub(super) notch_w: f64,
    pub(super) menu_h: f64,
    pub(super) has_notch: bool,
}

/// Width, height, x, y, and the top inset that keeps words out of the menu bar.
#[cfg(not(windows))]
pub(super) fn island_frame(
    chrome: Chrome,
    screen_x: f64,
    screen_y: f64,
    screen_w: f64,
    peek_height: f64,
    anchor: Option<&TopAnchor>,
) -> (f64, f64, f64, f64, f64) {
    let menu_h = anchor
        .map(|item| item.menu_h)
        .filter(|height| (20.0..80.0).contains(height))
        .unwrap_or(MENU_BAR_FALLBACK);
    let notch = anchor.filter(|item| item.has_notch);
    if chrome == Chrome::Pill {
        if let Some(anchor) = notch {
            (
                anchor.notch_w,
                menu_h - 8.0 + CHIP_HEIGHT,
                screen_x + anchor.notch_x,
                screen_y,
                0.0,
            )
        } else {
            (
                CHIP_WIDTH,
                menu_h - 8.0 + CHIP_HEIGHT,
                screen_x + (screen_w - CHIP_WIDTH) / 2.0,
                screen_y,
                0.0,
            )
        }
    } else {
        let width = PEEK_WIDTH.min((screen_w - 32.0).max(320.0));
        let x = screen_x + (screen_w - width) / 2.0;
        // The card starts at the top of the screen. The inset keeps the words
        // under the menu bar, and the black fills what used to be a wallpaper gap.
        (width, peek_height + menu_h, x, screen_y, menu_h)
    }
}

#[cfg(not(windows))]
pub(super) fn top_anchor(monitor: &tauri::Monitor) -> Option<TopAnchor> {
    #[cfg(target_os = "macos")]
    {
        menu_anchor(monitor)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = monitor;
        None
    }
}

#[cfg(target_os = "macos")]
pub(super) fn menu_anchor(monitor: &tauri::Monitor) -> Option<TopAnchor> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSScreen;

    let mtm = MainThreadMarker::new()?;
    let scale = monitor.scale_factor();
    if scale <= 0.0 {
        return None;
    }
    let want_w = monitor.size().width as f64 / scale;
    let want_h = monitor.size().height as f64 / scale;
    let screens = NSScreen::screens(mtm);
    for screen in screens.iter() {
        let frame = screen.frame();
        if (frame.size.width - want_w).abs() > 2.0 || (frame.size.height - want_h).abs() > 2.0 {
            continue;
        }
        let visible = screen.visibleFrame();
        let menu_h =
            (frame.origin.y + frame.size.height) - (visible.origin.y + visible.size.height);
        let left_area = screen.auxiliaryTopLeftArea();
        let right_area = screen.auxiliaryTopRightArea();
        let left = left_area.size.width;
        let right = right_area.size.width;
        let notch = frame.size.width - left - right;
        let has_notch = left >= 1.0
            && right >= 1.0
            && (80.0..400.0).contains(&notch)
            && (20.0..80.0).contains(&menu_h);
        let menu_h = if (20.0..80.0).contains(&menu_h) {
            menu_h
        } else {
            MENU_BAR_FALLBACK
        };
        return Some(TopAnchor {
            notch_x: left,
            notch_w: notch,
            menu_h,
            has_notch,
        });
    }
    None
}

/// Width, height, x, y, and a zero inset. The chip is a rounded bar, not a notch.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn windows_status_frame(
    chrome: Chrome,
    work_x: f64,
    work_y: f64,
    work_w: f64,
    peek_height: f64,
) -> (f64, f64, f64, f64, f64) {
    let y = work_y + STATUS_TOP_GAP;
    if chrome == Chrome::Pill {
        (
            CHIP_WIDTH,
            CHIP_HEIGHT,
            work_x + (work_w - CHIP_WIDTH) / 2.0,
            y,
            0.0,
        )
    } else {
        let width = PEEK_WIDTH.min((work_w - 32.0).max(320.0));
        (width, peek_height, work_x + (work_w - width) / 2.0, y, 0.0)
    }
}

/// One monitor's work area in logical pixels, the same space as the chip.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct WorkRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Slide the chip back so the whole bar stays inside the work area.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn clamp_chip_to_work(
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    work: WorkRect,
) -> (f64, f64) {
    let max_x = work.x + (work.w - width).max(0.0);
    let max_y = work.y + (work.h - height).max(0.0);
    (x.clamp(work.x, max_x), y.clamp(work.y, max_y))
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(super) fn chip_fits_work(x: f64, y: f64, width: f64, height: f64, work: WorkRect) -> bool {
    let (clamped_x, clamped_y) = clamp_chip_to_work(x, y, width, height, work);
    (clamped_x - x).abs() < 0.5 && (clamped_y - y).abs() < 0.5
}

/// Where the chip should sit. A drag wins. A saved spot is used only while it
/// still fits; otherwise the caller drops it and the chip returns to the top.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn windows_chip_origin(
    drag: Option<(f64, f64)>,
    saved: Option<(f64, f64)>,
    default_x: f64,
    default_y: f64,
    width: f64,
    height: f64,
    work: WorkRect,
) -> (f64, f64, bool) {
    if let Some((x, y)) = drag {
        let (x, y) = clamp_chip_to_work(x, y, width, height, work);
        return (x, y, false);
    }
    if let Some((x, y)) = saved {
        if chip_fits_work(x, y, width, height, work) {
            return (x, y, false);
        }
        return (default_x, default_y, true);
    }
    (default_x, default_y, false)
}

pub(super) fn parse_chip_place(raw: &str) -> HashMap<(i32, i32), (f64, f64)> {
    let mut map = HashMap::new();
    for line in raw.lines() {
        let mut parts = line.split_whitespace();
        let Some(origin_x) = parts.next().and_then(|part| part.parse::<i32>().ok()) else {
            continue;
        };
        let Some(origin_y) = parts.next().and_then(|part| part.parse::<i32>().ok()) else {
            continue;
        };
        let Some(x) = parts.next().and_then(|part| part.parse::<f64>().ok()) else {
            continue;
        };
        let Some(y) = parts.next().and_then(|part| part.parse::<f64>().ok()) else {
            continue;
        };
        if x.is_finite() && y.is_finite() {
            map.insert((origin_x, origin_y), (x, y));
        }
    }
    map
}

pub(super) fn format_chip_place(map: &HashMap<(i32, i32), (f64, f64)>) -> String {
    let mut lines: Vec<String> = map
        .iter()
        .map(|((origin_x, origin_y), (x, y))| format!("{origin_x} {origin_y} {x} {y}"))
        .collect();
    lines.sort();
    lines.join("\n")
}

pub(super) fn status_frame(
    chrome: Chrome,
    screen_x: f64,
    screen_y: f64,
    screen_w: f64,
    peek_height: f64,
    monitor: &tauri::Monitor,
) -> (f64, f64, f64, f64, f64) {
    #[cfg(windows)]
    {
        let _ = monitor;
        windows_status_frame(chrome, screen_x, screen_y, screen_w, peek_height)
    }
    #[cfg(not(windows))]
    {
        let anchor = top_anchor(monitor);
        island_frame(
            chrome,
            screen_x,
            screen_y,
            screen_w,
            peek_height,
            anchor.as_ref(),
        )
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(super) fn logical_work(monitor: &tauri::Monitor) -> Option<WorkRect> {
    let scale = monitor.scale_factor();
    if scale <= 0.0 {
        return None;
    }
    let work = monitor.work_area();
    Some(WorkRect {
        x: work.position.x as f64 / scale,
        y: work.position.y as f64 / scale,
        w: work.size.width as f64 / scale,
        h: work.size.height as f64 / scale,
    })
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(super) fn work_key(monitor: &tauri::Monitor) -> (i32, i32) {
    let work = monitor.work_area();
    (work.position.x, work.position.y)
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(super) fn island_index(label: &str) -> Option<usize> {
    if label == ISLAND_LABEL {
        Some(0)
    } else {
        label
            .strip_prefix(&format!("{ISLAND_LABEL}-"))
            .and_then(|rest| rest.parse().ok())
    }
}

pub(super) fn chip_position_on_monitor(
    app: &AppHandle,
    monitor: &tauri::Monitor,
    label: &str,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> (f64, f64) {
    #[cfg(not(windows))]
    {
        let _ = (app, monitor, label, width, height);
        (x, y)
    }
    #[cfg(windows)]
    {
        let Some(work) = logical_work(monitor) else {
            return (x, y);
        };
        let key = work_key(monitor);
        let (drag, saved) = {
            let host = app.state::<IslandHost>();
            let guard = host.lock();
            (
                guard.chip_drag.get(label).copied(),
                guard.chip_place.get(&key).copied(),
            )
        };
        let (next_x, next_y, drop_saved) =
            windows_chip_origin(drag, saved, x, y, width, height, work);
        if drop_saved {
            let map = {
                let host = app.state::<IslandHost>();
                let mut guard = host.lock();
                guard.chip_place.remove(&key);
                guard.chip_place.clone()
            };
            write_chip_place(app, &map);
        }
        (next_x, next_y)
    }
}

/// Move the Windows chip or expanded card. A commit remembers the spot; a drag
/// only follows the pointer. Size follows the current chrome so a Peek drag
/// does not clamp as if it were still the short bar.
#[cfg(windows)]
pub(super) fn place_status_chip(app: &AppHandle, label: &str, x: f64, y: f64, commit: bool) {
    if !is_island_label(label) || !x.is_finite() || !y.is_finite() {
        return;
    }
    let Some(index) = island_index(label) else {
        return;
    };
    let monitors = monitors_for_island(app);
    let Some(monitor) = monitors.get(index) else {
        return;
    };
    let Some(work) = logical_work(monitor) else {
        return;
    };
    let Some(window) = app.get_webview_window(label) else {
        return;
    };
    let (width, height) = status_chip_drag_size(app, &window, work.w);
    let (x, y) = clamp_chip_to_work(x, y, width, height, work);
    let key = work_key(monitor);
    let persist = {
        let host = app.state::<IslandHost>();
        let mut guard = host.lock();
        if commit {
            guard.chip_drag.remove(label);
            guard.chip_place.insert(key, (x, y));
        } else {
            guard.chip_drag.insert(label.to_string(), (x, y));
        }
        guard.placed.insert(
            label.to_string(),
            (
                x.round() as i32,
                y.round() as i32,
                width.round() as i32,
                height.round() as i32,
            ),
        );
        commit.then(|| guard.chip_place.clone())
    };
    let _ = window.set_position(LogicalPosition::new(x, y));
    if let Some(map) = persist {
        write_chip_place(app, &map);
    }
}

/// Logical size used while dragging. Prefer the live window; fall back to the
/// chip or Peek frame so the first move after expand still clamps correctly.
#[cfg(windows)]
pub(super) fn status_chip_drag_size(
    app: &AppHandle,
    window: &tauri::WebviewWindow,
    work_w: f64,
) -> (f64, f64) {
    if let (Ok(size), Ok(scale)) = (window.outer_size(), window.scale_factor()) {
        if scale > 0.0 {
            let width = size.width as f64 / scale;
            let height = size.height as f64 / scale;
            if width >= CHIP_WIDTH - 1.0 && height >= CHIP_HEIGHT - 1.0 {
                return (width, height);
            }
        }
    }
    let host = app.state::<IslandHost>();
    let guard = host.lock();
    if guard.last_view.expanded {
        let width = PEEK_WIDTH.min((work_w - 32.0).max(320.0));
        let height = if guard.content_height > 0.0 {
            guard.content_height.clamp(120.0, PEEK_HEIGHT)
        } else {
            PEEK_HEIGHT
        };
        (width, height)
    } else {
        (CHIP_WIDTH, CHIP_HEIGHT)
    }
}

pub(super) fn status_origin(monitor: &tauri::Monitor) -> Option<(f64, f64, f64)> {
    let scale = monitor.scale_factor();
    if scale <= 0.0 {
        return None;
    }
    #[cfg(windows)]
    {
        let work = monitor.work_area();
        Some((
            work.position.x as f64 / scale,
            work.position.y as f64 / scale,
            work.size.width as f64 / scale,
        ))
    }
    #[cfg(not(windows))]
    screen_top(monitor)
}

#[cfg(not(windows))]
pub(super) fn screen_top(monitor: &tauri::Monitor) -> Option<(f64, f64, f64)> {
    let scale = monitor.scale_factor();
    if scale <= 0.0 {
        return None;
    }
    let pos = monitor.position();
    let size = monitor.size();
    Some((
        pos.x as f64 / scale,
        pos.y as f64 / scale,
        size.width as f64 / scale,
    ))
}

#[cfg(not(windows))]
pub(super) fn screen_signature(app: &AppHandle) -> Vec<(i32, i32)> {
    monitors_for_island(app)
        .iter()
        .map(|monitor| {
            let work = monitor.work_area();
            (work.position.x, work.position.y)
        })
        .collect()
}

pub(super) fn ensure_screen_follow(app: &AppHandle) {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::Relaxed) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(SCREEN_FOLLOW);
        let app = app.clone();
        let _ = app
            .clone()
            .run_on_main_thread(move || refresh_screens(&app));
    });
}

pub(super) fn refresh_screens(app: &AppHandle) {
    #[cfg(windows)]
    {
        // `apply` sizes the chip through WebView2 `SetBounds`, and `SetBounds`
        // pumps the queue. Queue both the frame check and the topmost refresh
        // into `flush_ui` so `guard.applying` covers every `SetWindowPos` call.
        {
            let host = app.state::<IslandHost>();
            let mut guard = host.lock();
            guard.dirty = true;
            guard.deferred_ui.push_back(Box::new(|app| {
                if app.state::<IslandHost>().lock().last_view.shown {
                    for window in island_windows(app) {
                        present_island(&window);
                    }
                }
            }));
        }
        flush_ui(app);
    }
    #[cfg(not(windows))]
    refresh_notch_screens(app);
}

#[cfg(not(windows))]
pub(super) fn refresh_notch_screens(app: &AppHandle) {
    let sig = screen_signature(app);
    let (changed, applying) = {
        let host = app.state::<IslandHost>();
        let mut guard = host.lock();
        let changed = guard.screen_sig != sig;
        if changed {
            guard.screen_sig = sig;
            guard.placed.clear();
        }
        (changed, guard.applying)
    };
    if changed {
        if applying {
            let host = app.state::<IslandHost>();
            let mut guard = host.lock();
            guard.dirty = true;
        } else {
            apply(app);
        }
        return;
    }
    // Another app's fullscreen space can order the notch out. Raise it again.
    let shown = {
        let host = app.state::<IslandHost>();
        let guard = host.lock();
        guard.last_view.shown
    };
    if !shown {
        return;
    }
    for window in island_windows(app) {
        present_island(&window);
    }
}
