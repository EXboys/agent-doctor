//! macOS Accessibility and event posting for this folder.
//!
//! Reference: trycua/cua `platform-macos` (MIT). Menu actions use the control,
//! not a guessed point.

use std::cell::Cell;
use std::ffi::{c_char, c_void, CStr, CString};
use std::time::{Duration, Instant};

use super::windows::{Control, Window, WindowState};

const UTF8: u32 = 0x0800_0100;
const TIMEOUT: f32 = 0.2;

thread_local! {
    static BUDGET: Cell<Option<Instant>> = const { Cell::new(None) };
}

struct El(*const c_void);

impl El {
    unsafe fn own(ptr: *const c_void) -> Option<Self> {
        if ptr.is_null() {
            None
        } else {
            Some(Self(ptr))
        }
    }

    unsafe fn retain(ptr: *const c_void) -> Option<Self> {
        if ptr.is_null() {
            None
        } else {
            CFRetain(ptr);
            Some(Self(ptr))
        }
    }

    fn ptr(&self) -> *const c_void {
        self.0
    }

    unsafe fn copy(&self, name: &str) -> Option<El> {
        if spent() {
            return None;
        }
        AXUIElementSetMessagingTimeout(self.0 as *mut c_void, TIMEOUT);
        let attr = cf_string(name)?;
        let mut value: *const c_void = std::ptr::null();
        let err = AXUIElementCopyAttributeValue(self.0 as *mut c_void, attr.ptr(), &mut value);
        if err != 0 || value.is_null() {
            if !value.is_null() {
                CFRelease(value);
            }
            return None;
        }
        El::own(value)
    }

    unsafe fn string(&self, name: &str) -> Option<String> {
        let value = self.copy(name)?;
        if CFGetTypeID(value.ptr()) != CFStringGetTypeID() {
            return None;
        }
        cf_string_value(value.ptr())
    }

    unsafe fn press(&self) -> bool {
        self.perform("AXPress")
    }

    unsafe fn perform(&self, name: &str) -> bool {
        let Some(action) = cf_string(name) else {
            return false;
        };
        AXUIElementPerformAction(self.0 as *mut c_void, action.ptr()) == 0
    }

    unsafe fn action_names(&self) -> Vec<String> {
        let mut names = Vec::new();
        let mut value: *const c_void = std::ptr::null();
        if AXUIElementCopyActionNames(self.0 as *mut c_void, &mut value) != 0 || value.is_null() {
            return names;
        }
        let count = CFArrayGetCount(value);
        for i in 0..count {
            let item = CFArrayGetValueAtIndex(value, i);
            if item.is_null() || CFGetTypeID(item) != CFStringGetTypeID() {
                continue;
            }
            if let Some(name) = cf_string_value(item) {
                names.push(name);
            }
        }
        CFRelease(value);
        names
    }

    unsafe fn pid(&self) -> Option<i32> {
        let mut pid = 0i32;
        if AXUIElementGetPid(self.0 as *mut c_void, &mut pid) == 0 && pid > 0 {
            Some(pid)
        } else {
            None
        }
    }

    unsafe fn set_string(&self, name: &str, text: &str) -> bool {
        let Some(attr) = cf_string(name) else {
            return false;
        };
        let Some(value) = cf_string(text) else {
            return false;
        };
        AXUIElementSetAttributeValue(self.0 as *mut c_void, attr.ptr(), value.ptr()) == 0
    }

    unsafe fn flag(&self, name: &str) -> bool {
        let Some(value) = self.copy(name) else {
            return false;
        };
        CFGetTypeID(value.ptr()) == CFBooleanGetTypeID() && CFBooleanGetValue(value.ptr()) != 0
    }

    unsafe fn set_flag(&self, name: &str, yes: bool) -> bool {
        let Some(attr) = cf_string(name) else {
            return false;
        };
        let value = if yes { kCFBooleanTrue } else { kCFBooleanFalse };
        AXUIElementSetAttributeValue(self.0 as *mut c_void, attr.ptr(), value) == 0
    }
}

impl Drop for El {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) }
        }
    }
}

fn spent() -> bool {
    BUDGET.with(|cell| {
        cell.get()
            .is_some_and(|deadline| Instant::now() >= deadline)
    })
}

fn with_budget<T>(read: impl FnOnce() -> T) -> T {
    with_budget_ms(1200, read)
}

fn with_budget_ms<T>(ms: u64, read: impl FnOnce() -> T) -> T {
    BUDGET.with(|cell| cell.set(Some(Instant::now() + Duration::from_millis(ms))));
    let value = read();
    BUDGET.with(|cell| cell.set(None));
    value
}

pub fn list_apps() -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    let mut pids = vec![0i32; 1024];
    let bytes = unsafe {
        proc_listpids(
            1,
            0,
            pids.as_mut_ptr() as *mut c_void,
            (pids.len() * 4) as i32,
        )
    };
    let count = if bytes > 0 {
        (bytes as usize / 4).min(pids.len())
    } else {
        0
    };
    for pid in pids.into_iter().take(count) {
        // Real macOS sessions commonly exceed 40 unique `.app` bundles (menu-bar
        // helpers, CoreServices, XPC-hosting apps). Since `proc_listpids` lists
        // newer PIDs first, a tight cap truncates early-boot apps like Finder.
        if pid <= 0 || names.len() >= 256 {
            continue;
        }
        let Some(name) = app_stem(pid) else {
            continue;
        };
        if names.iter().any(|have| have == &name) {
            continue;
        }
        names.push(name);
    }
    if names.is_empty() {
        return Err("could not see the open apps".into());
    }
    Ok(names)
}

pub fn list_windows(app: &str) -> Result<Vec<Window>, String> {
    with_budget(|| unsafe { list_windows_inner(app) })
}

pub fn window_state_in(app: &str, window_id: Option<u32>) -> Result<WindowState, String> {
    with_budget(|| unsafe { window_state_inner(app, window_id) })
}

/// Labels currently showing in that app's window. Empty when no window is readable.
pub fn window_print(app: &str) -> String {
    with_budget(|| unsafe { Ok::<String, String>(window_fingerprint(app, None)) })
        .unwrap_or_default()
}

/// Capture a lightweight local UI snapshot (front app, window title, focused
/// role/label, modal presence) for zero-latency semantic diffing. Never leaks
/// titles of privacy-excluded apps or labels of password fields.
pub fn front_ui_snapshot() -> crate::common::UiSnapshot {
    with_budget(|| unsafe { Ok::<crate::common::UiSnapshot, String>(front_ui_snapshot_inner()) })
        .unwrap_or_default()
}

unsafe fn front_ui_snapshot_inner() -> crate::common::UiSnapshot {
    let mut snap = crate::common::UiSnapshot {
        clipboard_change_count: clipboard_change_count(),
        ..Default::default()
    };
    let Some(app) = front_app() else {
        return snap;
    };
    let privacy = agent_doctor_core::computer_prefs::load_computer_privacy();
    let app_name = app.string("AXTitle").unwrap_or_default();
    if !app_name.is_empty() && privacy.is_app_excluded(&app_name) {
        return crate::common::UiSnapshot::default();
    }
    snap.front_app = app_name.chars().take(60).collect();

    if let Some(win) = app.copy("AXFocusedWindow") {
        let title = win.string("AXTitle").unwrap_or_default();
        snap.window_title = title.chars().take(80).collect();
        let role = win.string("AXRole").unwrap_or_default();
        let subrole = win.string("AXSubrole").unwrap_or_default();
        if role == "AXSheet"
            || matches!(subrole.as_str(), "AXDialog" | "AXSystemDialog" | "AXSheet")
        {
            snap.has_modal = true;
            snap.modal_title = snap.window_title.clone();
        } else if let Some(sheets) = win.copy("AXSheets") {
            let count = CFArrayGetCount(sheets.ptr());
            if count > 0 {
                snap.has_modal = true;
                if let Some(first) = array_at(&sheets, 0) {
                    snap.modal_title = first
                        .string("AXTitle")
                        .unwrap_or_default()
                        .chars()
                        .take(80)
                        .collect();
                }
            }
        }
        if let Some(doc) = win.string("AXDocument") {
            let clean_url = crate::common::sanitize_url_for_state(&doc);
            if !clean_url.is_empty() {
                snap.browser_url = clean_url;
            } else if snap.has_modal && doc.starts_with("file://") {
                snap.dialog_path = doc
                    .trim_start_matches("file://")
                    .chars()
                    .take(120)
                    .collect();
            }
        }
    }

    if let Some(focused) = app.copy("AXFocusedUIElement") {
        let role = focused.string("AXRole").unwrap_or_default();
        if is_secure_field(&focused, &role) {
            snap.focused_role = "password_field".to_string();
        } else {
            snap.focused_role = role.chars().take(40).collect();
            if let Some(label) = label_of(&focused) {
                snap.focused_label = label
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .chars()
                    .take(60)
                    .collect();
            }
            if snap.browser_url.is_empty() {
                if let Some(val) = focused.string("AXValue") {
                    let clean_url = crate::common::sanitize_url_for_state(&val);
                    if !clean_url.is_empty() {
                        snap.browser_url = clean_url;
                    }
                }
            }
            if let Some(sel) = focused.string("AXSelectedText") {
                let compact = sel.split_whitespace().collect::<Vec<_>>().join(" ");
                if !compact.is_empty() {
                    snap.selected_text = compact.chars().take(120).collect();
                }
            }
        }
    }
    snap
}

/// Read `NSPasteboard.generalPasteboard.changeCount` without touching clipboard
/// plaintext. Returns `0` if unavailable.
unsafe fn clipboard_change_count() -> i64 {
    #[link(name = "objc")]
    extern "C" {
        fn objc_getClass(name: *const std::os::raw::c_char) -> *mut c_void;
        fn sel_registerName(name: *const std::os::raw::c_char) -> *mut c_void;
        fn objc_msgSend();
    }
    let cls = objc_getClass(c"NSPasteboard".as_ptr());
    if cls.is_null() {
        return 0;
    }
    let sel_general = sel_registerName(c"generalPasteboard".as_ptr());
    let sel_count = sel_registerName(c"changeCount".as_ptr());
    let get_pb: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
        std::mem::transmute(objc_msgSend as *const ());
    let pb = get_pb(cls, sel_general);
    if pb.is_null() {
        return 0;
    }
    let get_count: unsafe extern "C" fn(*mut c_void, *mut c_void) -> isize =
        std::mem::transmute(objc_msgSend as *const ());
    get_count(pb, sel_count) as i64
}

/// Unhide and unminimize that app's windows. Does not raise them or steal focus.
pub fn reveal_windows_in_background(app: &str) -> Result<(), String> {
    with_budget(|| unsafe { reveal_windows_inner(app) })
}

pub fn scroll_point(x: f64, y: f64, lines: i32) -> Result<(), String> {
    unsafe {
        let source = CGEventSourceCreate(1);
        if !source.is_null() {
            CGEventSourceSetLocalEventsSuppressionInterval(source, 0.0);
        }
        let point = CGPoint { x, y };
        post_mouse(5, point, source);
        let event = CGEventCreateScrollWheelEvent(source, 1, 1, lines);
        if !event.is_null() {
            CGEventSetLocation(event, point);
            CGEventPost(0, event);
            CFRelease(event as *const c_void);
        }
        if !source.is_null() {
            CFRelease(source as *const c_void);
        }
    }
    Ok(())
}

/// Scroll at the current mouse pointer without moving the cursor.
pub fn scroll_cursor(lines: i32) -> Result<(), String> {
    unsafe {
        let source = CGEventSourceCreate(1);
        if !source.is_null() {
            CGEventSourceSetLocalEventsSuppressionInterval(source, 0.0);
        }
        let event = CGEventCreateScrollWheelEvent(source, 1, 1, lines);
        if !event.is_null() {
            CGEventPost(0, event);
            CFRelease(event as *const c_void);
        }
        if !source.is_null() {
            CFRelease(source as *const c_void);
        }
    }
    Ok(())
}

/// Lightweight zero-dependency PRNG for natural human input jitter.
fn next_rand_u64() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEED: AtomicU64 = AtomicU64::new(0);
    let mut s = SEED.load(Ordering::Relaxed);
    if s == 0 {
        s = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9E37_79B9_7F4A_7C15)
            | 1;
    }
    s ^= s << 13;
    s ^= s >> 7;
    s ^= s << 17;
    SEED.store(s, Ordering::Relaxed);
    s
}

fn jitter_ms(min_ms: u64, max_ms: u64) -> Duration {
    if max_ms <= min_ms {
        return Duration::from_millis(min_ms);
    }
    let span = max_ms - min_ms + 1;
    Duration::from_millis(min_ms + (next_rand_u64() % span))
}

fn jitter_offset(max_abs: f64) -> f64 {
    // Map uniform u64 to [-1.0, 1.0], then average two samples for a bell-shaped center bias.
    let a = ((next_rand_u64() & 0xFFFF) as f64 / 32767.5) - 1.0;
    let b = ((next_rand_u64() & 0xFFFF) as f64 / 32767.5) - 1.0;
    ((a + b) * 0.5) * max_abs
}

pub fn click_point(x: f64, y: f64) -> Result<(), String> {
    let gentle = crate::app_hints::is_human_pace(&crate::common::last_app());
    // Subtle ±2.5pt bell-curved landing offset so clicks never hit the exact
    // same mathematical pixel center repeatedly.
    let lx = x + jitter_offset(2.5);
    let ly = y + jitter_offset(2.5);
    unsafe {
        let source = CGEventSourceCreate(1);
        if !source.is_null() {
            CGEventSourceSetLocalEventsSuppressionInterval(source, 0.0);
        }
        let target = CGPoint { x: lx, y: ly };
        let start = {
            let probe = CGEventCreate(std::ptr::null());
            if probe.is_null() {
                None
            } else {
                let pt = CGEventGetLocation(probe);
                CFRelease(probe as *const c_void);
                Some((pt.x, pt.y))
            }
        };
        let mut glided = false;
        if let Some(from) = start {
            #[repr(C)]
            struct RawSize {
                width: f64,
                height: f64,
            }
            #[repr(C)]
            struct RawRect {
                origin: CGPoint,
                size: RawSize,
            }
            #[link(name = "ApplicationServices", kind = "framework")]
            extern "C" {
                fn CGMainDisplayID() -> u32;
                fn CGDisplayBounds(display: u32) -> RawRect;
            }
            let b = CGDisplayBounds(CGMainDisplayID());
            let bounds = if b.size.width > 0.0 && b.size.height > 0.0 {
                (b.origin.x, b.origin.y, b.size.width, b.size.height)
            } else {
                (0.0, 0.0, 1440.0, 900.0)
            };
            let arc = crate::geom::BezierArc::compute(from, (x, y), bounds);
            let dur = crate::geom::BezierArc::flight_duration_sec(arc.distance, true);
            if dur > 0.0 {
                crate::common::show_flight("working", from.0, from.1, x, y, dur);
                let steps = ((dur * 120.0).round() as usize).clamp(12, 40);
                let started = Instant::now();
                let total = Duration::from_secs_f64(dur);
                for i in 1..=steps {
                    let frac = i as f64 / steps as f64;
                    let eased = crate::geom::BezierArc::ease_out_cubic(frac);
                    let (px, py) = arc.eval(eased);
                    post_mouse(5, CGPoint { x: px, y: py }, source);
                    let due = started + total.mul_f64(frac);
                    if let Some(rem) = due.checked_duration_since(Instant::now()) {
                        std::thread::sleep(rem);
                    }
                }
                glided = true;
            }
        }
        if !glided {
            crate::common::show_status("working", lx, ly, "正在点击", 0.9);
            post_mouse(5, target, source);
        }
        let hover = if gentle {
            jitter_ms(35, 85)
        } else {
            jitter_ms(18, 45)
        };
        let hold = if gentle {
            jitter_ms(55, 115)
        } else {
            jitter_ms(38, 88)
        };
        std::thread::sleep(hover);
        post_mouse(1, target, source);
        std::thread::sleep(hold);
        post_mouse(2, target, source);
        if !source.is_null() {
            CFRelease(source as *const c_void);
        }
    }
    Ok(())
}

/// Drag with the primary mouse button held from `(from_x, from_y)` to `(to_x, to_y)`.
/// Uses `kCGEventLeftMouseDragged` (type 6) along a smooth eased trajectory and
/// always releases the mouse button if emergency stop triggers mid-drag.
pub fn drag_points(
    from_x: f64,
    from_y: f64,
    to_x: f64,
    to_y: f64,
    duration_ms: u64,
) -> Result<(), String> {
    let duration = Duration::from_millis(duration_ms.clamp(120, 2000));
    let steps = ((duration.as_millis() as f64 / 16.0).round() as usize).clamp(10, 48);
    let start = CGPoint {
        x: from_x,
        y: from_y,
    };
    let end = CGPoint { x: to_x, y: to_y };
    unsafe {
        let source = CGEventSourceCreate(1);
        if !source.is_null() {
            CGEventSourceSetLocalEventsSuppressionInterval(source, 0.0);
        }
        crate::common::show_flight(
            "working",
            from_x,
            from_y,
            to_x,
            to_y,
            duration.as_secs_f64(),
        );
        post_mouse(5, start, source);
        std::thread::sleep(Duration::from_millis(40));
        post_mouse(1, start, source);
        std::thread::sleep(Duration::from_millis(45));

        let started = Instant::now();
        let mut last_pt = start;
        let mut aborted = false;
        for i in 1..=steps {
            if crate::common::is_stopped() {
                aborted = true;
                break;
            }
            let frac = i as f64 / steps as f64;
            let eased = crate::geom::BezierArc::ease_out_cubic(frac);
            let px = from_x + (to_x - from_x) * eased;
            let py = from_y + (to_y - from_y) * eased;
            last_pt = CGPoint { x: px, y: py };
            // 6 = kCGEventLeftMouseDragged
            post_mouse(6, last_pt, source);
            let due = started + duration.mul_f64(frac);
            if let Some(rem) = due.checked_duration_since(Instant::now()) {
                std::thread::sleep(rem);
            }
        }

        std::thread::sleep(Duration::from_millis(45));
        post_mouse(2, if aborted { last_pt } else { end }, source);
        if !source.is_null() {
            CFRelease(source as *const c_void);
        }
        if aborted {
            return Err("已暂停操作，拖拽已提前松开。".into());
        }
    }
    Ok(())
}

/// Click at the current pointer location without moving the mouse.
pub fn click_cursor() -> Result<(), String> {
    let gentle = crate::app_hints::is_human_pace(&crate::common::last_app());
    unsafe {
        let probe = CGEventCreate(std::ptr::null());
        if probe.is_null() {
            return Err("无法读取当前鼠标位置。".into());
        }
        let point = CGEventGetLocation(probe);
        CFRelease(probe as *const c_void);
        let source = CGEventSourceCreate(1);
        if !source.is_null() {
            CGEventSourceSetLocalEventsSuppressionInterval(source, 0.0);
        }
        post_mouse(1, point, source);
        let hold = if gentle {
            jitter_ms(55, 110)
        } else {
            jitter_ms(40, 85)
        };
        std::thread::sleep(hold);
        post_mouse(2, point, source);
        if !source.is_null() {
            CFRelease(source as *const c_void);
        }
    }
    Ok(())
}

pub fn click_control_in(app: &str, window_id: Option<u32>, label: &str) -> Result<(), String> {
    click_control_with(app, window_id, label, false)
}

/// Press the named control. The real pointer stays where the person left it.
pub fn click_control_ax_in(app: &str, window_id: Option<u32>, label: &str) -> Result<(), String> {
    click_control_with(app, window_id, label, true)
}

fn click_control_with(
    app: &str,
    window_id: Option<u32>,
    label: &str,
    ax_only: bool,
) -> Result<(), String> {
    let label = label.trim();
    if label.is_empty() {
        return Err("说一下要点的名字。".into());
    }
    with_budget_ms(2500, || unsafe {
        click_control_inner(app, window_id, label, ax_only)
    })
}

/// Verify the currently focused app/control is safe for synthesized keyboard
/// input: never type into privacy-excluded apps or OS password fields.
pub fn ensure_safe_input_focus() -> Result<(), String> {
    let privacy = agent_doctor_core::computer_prefs::load_computer_privacy();
    unsafe {
        if let Some(app) = front_app() {
            if let Some(title) = app.string("AXTitle").filter(|s| !s.is_empty()) {
                if privacy.is_app_excluded(&title) {
                    return Err(format!(
                        "当前前台是「{title}」（隐私保护名单内），不会向它输入内容。"
                    ));
                }
            }
        }
        if let Some(system) = El::own(AXUIElementCreateSystemWide() as *const c_void) {
            if let Some(focused) = system.copy("AXFocusedUIElement") {
                let role = focused.string("AXRole").unwrap_or_default();
                if is_secure_field(&focused, &role) {
                    return Err("当前焦点在密码输入框里，为保护隐私不会自动输入。".into());
                }
            }
        }
    }
    Ok(())
}

pub fn type_text(text: &str) -> Result<(), String> {
    ensure_safe_input_focus()?;
    let focused = unsafe { focused_editable_element() };
    let before = focused
        .as_ref()
        .and_then(|el| unsafe { el.string("AXValue") });
    let selected = focused
        .as_ref()
        .and_then(|el| unsafe { el.string("AXSelectedText") });

    // Prefer Accessibility writing for native editable controls (AXTextField /
    // AXTextArea / AXSearchField / AXComboBox). It does not depend on IME state
    // or CGEvent focus routing, and verifies the written value right away.
    if let Some(el) = focused.as_ref() {
        if unsafe { try_ax_write_focused(el, before.as_deref(), selected.as_deref(), text) } {
            return Ok(());
        }
    }

    let gentle = crate::app_hints::is_human_pace(&crate::common::last_app());
    let char_count = text.chars().count();
    // Keep total typing duration comfortably within channel timeouts even for
    // long paragraphs, while aborting immediately on double-Esc or takeover.
    let (min_ms, max_ms, pause_punct) = if char_count > 80 {
        (4, 10, false)
    } else if gentle {
        (18, 36, true)
    } else {
        (10, 22, false)
    };
    let source = unsafe {
        let src = CGEventSourceCreate(1);
        if !src.is_null() {
            CGEventSourceSetLocalEventsSuppressionInterval(src, 0.0);
        }
        src
    };
    let mut stopped = false;
    for ch in text.chars() {
        if crate::common::is_stopped() {
            stopped = true;
            break;
        }
        let mut buf = [0u16; 2];
        for unit in ch.encode_utf16(&mut buf) {
            unsafe { post_unicode(source, *unit) };
        }
        std::thread::sleep(jitter_ms(min_ms, max_ms));
        if pause_punct
            && matches!(
                ch,
                ' ' | '\n'
                    | ','
                    | '.'
                    | '!'
                    | '?'
                    | ';'
                    | ':'
                    | '，'
                    | '。'
                    | '！'
                    | '？'
                    | '；'
                    | '：'
            )
        {
            if crate::common::is_stopped() {
                stopped = true;
                break;
            }
            std::thread::sleep(jitter_ms(12, 28));
        }
    }
    if !source.is_null() {
        unsafe { CFRelease(source as *const c_void) };
    }
    if stopped {
        return Err("已暂停输入，停止继续打字。".into());
    }

    // Read-after-write verification: when the focused control exposes AXValue,
    // never report success if the text did not actually land.
    if let (Some(el), Some(prev)) = (focused.as_ref(), before.as_deref()) {
        std::thread::sleep(Duration::from_millis(60));
        let after = unsafe { el.string("AXValue") };
        if !value_reflects_write(Some(prev), after.as_deref(), selected.as_deref(), text) {
            if can_replace_full_value(Some(prev), selected.as_deref())
                && unsafe { el.set_string("AXValue", text) }
            {
                std::thread::sleep(Duration::from_millis(25));
                let retried = unsafe { el.string("AXValue") };
                if value_reflects_write(Some(prev), retried.as_deref(), selected.as_deref(), text) {
                    return Ok(());
                }
            }
            return Err("已发送输入，但输入框内容没有变化。请确认焦点在目标输入框内。".into());
        }
    }
    Ok(())
}

unsafe fn focused_editable_element() -> Option<El> {
    let focused = El::own(AXUIElementCreateSystemWide() as *const c_void)
        .and_then(|system| system.copy("AXFocusedUIElement"))
        .or_else(|| front_app().and_then(|app| app.copy("AXFocusedUIElement")))?;
    let role = focused.string("AXRole").unwrap_or_default();
    if is_secure_field(&focused, &role) {
        return None;
    }
    if matches!(
        role.as_str(),
        "AXTextField" | "AXTextArea" | "AXSearchField" | "AXComboBox"
    ) {
        Some(focused)
    } else {
        None
    }
}

unsafe fn try_ax_write_focused(
    focused: &El,
    before: Option<&str>,
    selected: Option<&str>,
    text: &str,
) -> bool {
    if focused.set_string("AXSelectedText", text) {
        std::thread::sleep(Duration::from_millis(20));
        let after = focused.string("AXValue");
        if value_reflects_write(before, after.as_deref(), selected, text) {
            return true;
        }
    }
    if can_replace_full_value(before, selected) && focused.set_string("AXValue", text) {
        std::thread::sleep(Duration::from_millis(20));
        let after = focused.string("AXValue");
        if value_reflects_write(before, after.as_deref(), selected, text) {
            return true;
        }
    }
    false
}

fn can_replace_full_value(before: Option<&str>, selected: Option<&str>) -> bool {
    match before {
        Some("") => true,
        Some(prev) => selected == Some(prev),
        None => false,
    }
}

fn value_reflects_write(
    before: Option<&str>,
    after: Option<&str>,
    selected: Option<&str>,
    text: &str,
) -> bool {
    let Some(after) = after else {
        return false;
    };
    let norm_after = after.replace("\r\n", "\n");
    let norm_text = text.replace("\r\n", "\n");
    if !norm_after.contains(&norm_text) {
        return false;
    }
    match before {
        Some(prev) if prev.replace("\r\n", "\n") == norm_after => {
            selected.map(|s| s.replace("\r\n", "\n")).as_deref() == Some(norm_text.as_str())
        }
        _ => true,
    }
}

pub fn set_value_in(
    app: &str,
    window_id: Option<u32>,
    label: &str,
    text: &str,
) -> Result<(), String> {
    let label = label.trim();
    if label.is_empty() {
        return Err("说一下要填的名字。".into());
    }
    with_budget(|| unsafe { set_value_inner(app, window_id, label, text) })
}

pub fn post_key(code: u16, flags: u64) -> Result<(), String> {
    // Allow Escape (53) even if a secure dialog has focus; block all other keys.
    if code != 53 {
        ensure_safe_input_focus()?;
    }
    unsafe {
        let down = CGEventCreateKeyboardEvent(std::ptr::null_mut(), code, true);
        let up = CGEventCreateKeyboardEvent(std::ptr::null_mut(), code, false);
        if !down.is_null() {
            CGEventSetFlags(down, flags);
            CGEventPost(0, down);
            CFRelease(down as *const c_void);
        }
        std::thread::sleep(Duration::from_millis(20));
        if !up.is_null() {
            CGEventSetFlags(up, flags);
            CGEventPost(0, up);
            CFRelease(up as *const c_void);
        }
    }
    Ok(())
}

pub fn invoke_menu(app: &str, names: &[String]) -> Result<(), String> {
    if names.is_empty() || names.iter().all(|name| name.trim().is_empty()) {
        return Err("说一下菜单的名字。".into());
    }
    with_budget(|| unsafe { invoke_menu_inner(app, names) })
}

fn ax_get_window_fn() -> Option<unsafe extern "C" fn(*const c_void, *mut u32) -> i32> {
    static GET_WIN: std::sync::OnceLock<
        Option<unsafe extern "C" fn(*const c_void, *mut u32) -> i32>,
    > = std::sync::OnceLock::new();
    *GET_WIN.get_or_init(|| unsafe {
        let path =
            b"/System/Library/Frameworks/ApplicationServices.framework/ApplicationServices\0";
        let handle = dlopen(path.as_ptr() as *const c_char, 2);
        let symbol = if handle.is_null() {
            std::ptr::null_mut()
        } else {
            dlsym(handle, b"_AXUIElementGetWindow\0".as_ptr() as *const c_char)
        };
        if symbol.is_null() {
            None
        } else {
            Some(std::mem::transmute::<
                *mut c_void,
                unsafe extern "C" fn(*const c_void, *mut u32) -> i32,
            >(symbol))
        }
    })
}

unsafe fn ax_window_id(window: &El) -> Option<u32> {
    let get_win = ax_get_window_fn()?;
    let mut id: u32 = 0;
    if get_win(window.ptr(), &mut id) == 0 && id > 0 {
        Some(id)
    } else {
        None
    }
}

unsafe fn select_target_window(app: &El, window_id: Option<u32>) -> Result<El, String> {
    let windows = ax_windows_of(app);
    if let Some(want_id) = window_id {
        windows
            .into_iter()
            .find(|w| ax_window_id(w) == Some(want_id))
            .ok_or_else(|| {
                format!(
                    "目标窗口已关闭或不存在（window_id={want_id}），已停止操作以防误改其他窗口。"
                )
            })
    } else {
        windows
            .into_iter()
            .next()
            .ok_or_else(|| "没有看到窗口。".into())
    }
}

unsafe fn list_windows_inner(app: &str) -> Result<Vec<Window>, String> {
    let element = app_element(app)?;
    let app_name = element
        .string("AXTitle")
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| app.to_string());
    let mut out = Vec::new();
    for window in ax_windows_of(&element).into_iter().take(16) {
        let id = ax_window_id(&window);
        let title = window
            .string("AXTitle")
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| app_name.clone());
        out.push(Window {
            id,
            title,
            app: app_name.clone(),
        });
    }
    Ok(out)
}

unsafe fn window_state_inner(app: &str, window_id: Option<u32>) -> Result<WindowState, String> {
    let element = app_element(app)?;
    let app_name = element
        .string("AXTitle")
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| app.to_string());
    let window = select_target_window(&element, window_id)?;
    let resolved_id = ax_window_id(&window).or(window_id);
    let title = window.string("AXTitle").unwrap_or_default();
    let mut controls = Vec::new();
    collect_controls(&window, 0, &mut controls);
    Ok(WindowState {
        window_id: resolved_id,
        app: app_name,
        title,
        controls,
    })
}

/// `AXWindows` hides windows on another Space. The main and focused windows
/// still come back, and children can still list a covered or off-Space window.
unsafe fn ax_windows_of(app: &El) -> Vec<El> {
    let mut out = Vec::new();
    if let Some(windows) = app.copy("AXWindows") {
        let count = CFArrayGetCount(windows.ptr()).min(8);
        for i in 0..count {
            if let Some(window) = array_at(&windows, i) {
                push_ax_window(&mut out, window);
            }
        }
    }
    for name in ["AXFocusedWindow", "AXMainWindow"] {
        if let Some(window) = app.copy(name) {
            push_ax_window(&mut out, window);
        }
    }
    if let Some(children) = app.copy("AXChildren") {
        let count = CFArrayGetCount(children.ptr()).min(16);
        for i in 0..count {
            if let Some(child) = array_at(&children, i) {
                let role = child.string("AXRole").unwrap_or_default();
                if role == "AXWindow" || role == "AXSheet" || role == "AXDialog" {
                    push_ax_window(&mut out, child);
                }
            }
        }
    }
    out
}

unsafe fn reveal_windows_inner(app: &str) -> Result<(), String> {
    let element = app_element(app)?;
    let _ = element.set_flag("AXHidden", false);
    for window in ax_windows_of(&element) {
        if window.flag("AXMinimized") {
            let _ = window.set_flag("AXMinimized", false);
        }
    }
    Ok(())
}

unsafe fn push_ax_window(out: &mut Vec<El>, window: El) {
    if out
        .iter()
        .any(|have| unsafe { CFEqual(have.ptr(), window.ptr()) != 0 })
    {
        return;
    }
    out.push(window);
}

/// Clicking may land on a caption when nothing else has that name.
/// Filling only accepts a text field, so a same-named label beside the box
/// is not written to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LabelWant {
    Click,
    Fill,
}

fn fillable_role(role: &str) -> bool {
    matches!(
        role,
        "AXTextField" | "AXTextArea" | "AXSearchField" | "AXComboBox"
    )
}

fn caption_role(role: &str) -> bool {
    role == "AXStaticText"
}

unsafe fn find_labeled_in_app(app: &El, want: &str, mode: LabelWant) -> Option<El> {
    let mut caption = None;
    if let Some(found) = find_labeled(app, want, 0, mode) {
        if mode == LabelWant::Fill || !caption_role(&found.string("AXRole").unwrap_or_default()) {
            return Some(found);
        }
        caption = Some(found);
    }
    for window in ax_windows_of(app) {
        if let Some(found) = find_labeled(&window, want, 0, mode) {
            if mode == LabelWant::Fill || !caption_role(&found.string("AXRole").unwrap_or_default())
            {
                return Some(found);
            }
            if caption.is_none() {
                caption = Some(found);
            }
        }
    }
    caption
}

unsafe fn value_settable(el: &El) -> bool {
    let Some(attr) = cf_string("AXValue") else {
        return false;
    };
    let mut settable = 0u8;
    AXUIElementIsAttributeSettable(el.ptr() as *mut c_void, attr.ptr(), &mut settable) == 0
        && settable != 0
}

unsafe fn window_fingerprint(app: &str, window_id: Option<u32>) -> String {
    match window_state_inner(app, window_id) {
        Ok(state) => {
            let mut out = state.title;
            for control in state.controls {
                out.push('|');
                out.push_str(&control.label);
            }
            out
        }
        Err(_) => String::new(),
    }
}

unsafe fn click_control_inner(
    app: &str,
    window_id: Option<u32>,
    label: &str,
    ax_only: bool,
) -> Result<(), String> {
    let element = app_element(app)?;
    let control = if let Some(wid) = window_id {
        let window = select_target_window(&element, Some(wid))?;
        find_labeled(&window, label, 0, LabelWant::Click)
            .ok_or_else(|| format!("在目标窗口（window_id={wid}）里没有找到「{label}」。"))?
    } else {
        find_labeled_in_app(&element, label, LabelWant::Click)
            .ok_or_else(|| format!("没有找到「{label}」。"))?
    };
    if ax_only {
        if press_control(&control) {
            return Ok(());
        }
        let before = window_fingerprint(app, window_id);
        if let (Some((x, y)), Some(pid)) = (center(&control), control.pid()) {
            click_pid(pid, x, y);
            std::thread::sleep(Duration::from_millis(280));
            if window_fingerprint(app, window_id) != before {
                return Ok(());
            }
        }
        return Err(format!(
            "后台点不到「{label}」。可以到设置里改成正常，再用鼠标点。"
        ));
    }
    if let Some((x, y)) = center(&control) {
        return click_point(x, y);
    }
    if press_control(&control) {
        return Ok(());
    }
    Err(format!("没有点到「{label}」。"))
}

unsafe fn press_control(control: &El) -> bool {
    if control.press() {
        return true;
    }
    for name in control.action_names() {
        if matches!(
            name.as_str(),
            "AXPress" | "AXShowMenu" | "AXCancel" | "AXRaise" | "AXOpen"
        ) {
            continue;
        }
        if control.perform(&name) {
            return true;
        }
    }
    false
}

/// Click inside one app. The person's pointer stays where they left it.
unsafe fn click_pid(pid: i32, x: f64, y: f64) {
    let source = CGEventSourceCreate(1);
    if !source.is_null() {
        CGEventSourceSetLocalEventsSuppressionInterval(source, 0.0);
    }
    let point = CGPoint { x, y };
    post_mouse_to_pid(pid, 5, point, source);
    std::thread::sleep(Duration::from_millis(18));
    post_mouse_to_pid(pid, 1, point, source);
    std::thread::sleep(Duration::from_millis(40));
    post_mouse_to_pid(pid, 2, point, source);
    if !source.is_null() {
        CFRelease(source as *const c_void);
    }
}

unsafe fn post_mouse_to_pid(pid: i32, kind: u32, point: CGPoint, source: *mut c_void) {
    let event = CGEventCreateMouseEvent(source, kind, point, 0);
    if event.is_null() {
        return;
    }
    if kind == 1 || kind == 2 {
        CGEventSetIntegerValueField(event, 1, 1);
    }
    post_event_to_pid(pid, event);
    CFRelease(event as *const c_void);
}

unsafe fn post_event_to_pid(pid: i32, event: *mut c_void) {
    if let Some(post) = sl_event_post_to_pid() {
        post(pid, event);
    } else {
        CGEventPostToPid(pid, event);
    }
}

fn sl_event_post_to_pid() -> Option<unsafe extern "C" fn(i32, *mut c_void)> {
    static POST: std::sync::OnceLock<Option<unsafe extern "C" fn(i32, *mut c_void)>> =
        std::sync::OnceLock::new();
    *POST.get_or_init(|| unsafe {
        let path = b"/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight\0";
        let handle = dlopen(path.as_ptr() as *const c_char, 2);
        let symbol = if handle.is_null() {
            std::ptr::null_mut()
        } else {
            dlsym(handle, b"SLEventPostToPid\0".as_ptr() as *const c_char)
        };
        if symbol.is_null() {
            None
        } else {
            Some(std::mem::transmute::<
                *mut c_void,
                unsafe extern "C" fn(i32, *mut c_void),
            >(symbol))
        }
    })
}

unsafe fn set_value_inner(
    app: &str,
    window_id: Option<u32>,
    label: &str,
    text: &str,
) -> Result<(), String> {
    let element = app_element(app)?;
    let control = if let Some(wid) = window_id {
        let window = select_target_window(&element, Some(wid))?;
        find_labeled(&window, label, 0, LabelWant::Fill)
            .ok_or_else(|| format!("在目标窗口（window_id={wid}）里没有找到要填的「{label}」。"))?
    } else {
        find_labeled_in_app(&element, label, LabelWant::Fill)
            .ok_or_else(|| format!("没有找到要填的「{label}」。"))?
    };
    if !control.set_string("AXValue", text) {
        return Err(format!("没有填进「{label}」。"));
    }
    if !text.is_empty() {
        std::thread::sleep(Duration::from_millis(25));
        if let Some(after) = control.string("AXValue") {
            let norm_after = after.replace("\r\n", "\n");
            let norm_text = text.replace("\r\n", "\n");
            if !norm_after.contains(&norm_text) {
                return Err(format!("已尝试填入「{label}」，但输入框内容没有变化。"));
            }
        }
    }
    Ok(())
}

unsafe fn invoke_menu_inner(app: &str, names: &[String]) -> Result<(), String> {
    let element = app_element(app)?;
    let Some(bar) = element.copy("AXMenuBar") else {
        return Err("没有看到菜单。".into());
    };
    let mut parent = bar;
    for (index, name) in names.iter().enumerate() {
        let name = name.trim();
        let Some(item) = find_menu_item(&parent, name, index == 0) else {
            return Err(format!("没有找到菜单「{name}」。"));
        };
        if !item.press() {
            return Err(format!("没有点到菜单「{name}」。"));
        }
        if index + 1 != names.len() {
            std::thread::sleep(Duration::from_millis(180));
            parent = item;
        }
    }
    Ok(())
}

unsafe fn app_element(name: &str) -> Result<El, String> {
    if let Some(app) = find_named_app(name) {
        return Ok(app);
    }
    if let Some(app) = front_app() {
        let title = app.string("AXTitle").unwrap_or_default();
        if name.trim().is_empty() || same_name(&title, name) {
            return Ok(app);
        }
    }
    Err(if name.trim().is_empty() {
        "没有看到前面的应用。".into()
    } else {
        format!("没有找到叫「{name}」的应用。")
    })
}

/// Pid of the real app, not a helper that only shares the bundle name.
pub fn named_app_pid(name: &str) -> Option<i32> {
    unsafe { named_app_pid_inner(name) }
}

unsafe fn find_named_app(name: &str) -> Option<El> {
    let pid = named_app_pid_inner(name)?;
    app_from_pid(pid)
}

unsafe fn named_app_pid_inner(name: &str) -> Option<i32> {
    let want = name.trim();
    if want.is_empty() {
        return None;
    }
    let mut named = Vec::new();
    let mut titled = Vec::new();
    for pid in listed_pids() {
        let path = pid_path(pid).unwrap_or_default();
        if nested_helper(&path) {
            continue;
        }
        let stem = stem_from_path(&path).unwrap_or_default();
        let proc = proc_name_of(pid).unwrap_or_default();
        if app_name_matches(&stem, want) || app_name_matches(&proc, want) {
            named.push((pid, path, proc, false));
            continue;
        }
        if !main_app_binary(&path) {
            continue;
        }
        let title = app_from_pid(pid)
            .and_then(|app| app.string("AXTitle"))
            .unwrap_or_default();
        if app_name_matches(&title, want) {
            titled.push((pid, path, proc, true));
        }
    }
    let pool = if named.is_empty() { titled } else { named };
    let mut best: Option<(u8, bool, i32)> = None;
    for (pid, path, proc, is_titled) in pool {
        let rank = app_match_rank(&path, &proc, want, is_titled);
        let windows = app_from_pid(pid).is_some_and(|app| app_has_window(&app));
        let better = match best {
            None => true,
            Some((best_rank, best_windows, _)) => {
                rank > best_rank || (rank == best_rank && windows && !best_windows)
            }
        };
        if better {
            best = Some((rank, windows, pid));
        }
    }
    best.map(|(_, _, pid)| pid)
}

fn listed_pids() -> Vec<i32> {
    let mut pids = vec![0i32; 1024];
    let bytes = unsafe {
        proc_listpids(
            1,
            0,
            pids.as_mut_ptr() as *mut c_void,
            (pids.len() * 4) as i32,
        )
    };
    if bytes <= 0 {
        return Vec::new();
    }
    let count = (bytes as usize / 4).min(pids.len());
    pids.into_iter()
        .take(count)
        .filter(|pid| *pid > 0)
        .collect()
}

unsafe fn app_from_pid(pid: i32) -> Option<El> {
    let created = AXUIElementCreateApplication(pid);
    let app = El::own(created as *const c_void)?;
    AXUIElementSetMessagingTimeout(app.ptr() as *mut c_void, TIMEOUT);
    Some(app)
}

unsafe fn app_has_window(app: &El) -> bool {
    !ax_windows_of(app).is_empty()
}

fn nested_helper(path: &str) -> bool {
    path.contains(".xpc/")
        || path.contains("/XPCServices/")
        || path.contains(".appex/")
        || path.contains("/Helpers/")
}

fn main_app_binary(path: &str) -> bool {
    path.contains(".app/Contents/MacOS/") && !nested_helper(path)
}

fn app_match_rank(path: &str, proc: &str, want: &str, titled: bool) -> u8 {
    let main = main_app_binary(path);
    let exact_proc = app_name_matches(proc, want);
    match (main, exact_proc, titled) {
        (true, true, _) => 4,
        (true, false, false) => 3,
        (true, false, true) => 3,
        (false, true, _) => 2,
        _ => 1,
    }
}

fn app_name_matches(have: &str, want: &str) -> bool {
    if same_name(have, want) {
        return true;
    }
    const PAIRS: &[(&str, &str)] = &[
        ("Safari", "Safari浏览器"),
        ("微信", "WeChat"),
        ("企业微信", "WeCom"),
        ("备忘录", "Notes"),
        ("访达", "Finder"),
        ("邮件", "Mail"),
        ("日历", "Calendar"),
        ("短信", "Messages"),
        ("计算器", "Calculator"),
    ];
    PAIRS.iter().any(|(left, right)| {
        (same_name(have, left) && same_name(want, right))
            || (same_name(have, right) && same_name(want, left))
    })
}

fn pid_path(pid: i32) -> Option<String> {
    let mut buf = vec![0u8; 4096];
    let n = unsafe { proc_pidpath(pid, buf.as_mut_ptr() as *mut c_void, buf.len() as u32) };
    if n <= 0 {
        return None;
    }
    let path = unsafe { CStr::from_ptr(buf.as_ptr() as *const c_char).to_string_lossy() };
    if path.is_empty() {
        None
    } else {
        Some(path.into_owned())
    }
}

fn stem_from_path(path: &str) -> Option<String> {
    let bundle = path.split(".app/").next()?;
    let name = bundle.rsplit('/').next()?.trim_end_matches(".app");
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

unsafe fn front_app() -> Option<El> {
    let mut psn = ProcessSerialNumber { high: 0, low: 0 };
    if GetFrontProcess(&mut psn) == 0 {
        let mut pid = 0i32;
        if GetProcessPID(&psn, &mut pid) == 0 && pid > 0 {
            let created = AXUIElementCreateApplication(pid);
            if let Some(app) = El::own(created as *const c_void) {
                AXUIElementSetMessagingTimeout(app.ptr() as *mut c_void, TIMEOUT);
                return Some(app);
            }
        }
    }
    let system = El::own(AXUIElementCreateSystemWide() as *const c_void)?;
    system.copy("AXFocusedApplication")
}

const MAX_CONTROL_DEPTH: u8 = 14;
const MAX_CONTROL_COUNT: usize = 180;

unsafe fn collect_controls(el: &El, depth: u8, out: &mut Vec<Control>) {
    if depth > MAX_CONTROL_DEPTH || out.len() >= MAX_CONTROL_COUNT || spent() {
        return;
    }
    let Some(children) = el.copy("AXChildren") else {
        return;
    };
    let count = CFArrayGetCount(children.ptr());
    for i in 0..count {
        if out.len() >= MAX_CONTROL_COUNT || spent() {
            break;
        }
        let Some(child) = array_at(&children, i) else {
            continue;
        };
        let role = child.string("AXRole").unwrap_or_default();
        if role == "AXMenu" || role == "AXMenuBar" || is_secure_field(&child, &role) {
            continue;
        }
        if let Some(kind) = control_kind(&role) {
            if let Some(label) = label_of(&child) {
                if let Some((x, y)) = center(&child) {
                    let joined = label.split_whitespace().collect::<Vec<_>>().join(" ");
                    let label: String = joined.chars().take(120).collect();
                    out.push(Control {
                        role: kind,
                        label,
                        x,
                        y,
                    });
                }
            }
        }
        collect_controls(&child, depth + 1, out);
    }
}

unsafe fn find_labeled(el: &El, want: &str, depth: u8, mode: LabelWant) -> Option<El> {
    if depth > MAX_CONTROL_DEPTH || spent() {
        return None;
    }
    let children = el.copy("AXChildren")?;
    let count = CFArrayGetCount(children.ptr());
    let mut caption = None;
    for i in 0..count {
        let Some(child) = array_at(&children, i) else {
            continue;
        };
        let role = child.string("AXRole").unwrap_or_default();
        if role == "AXMenu" || role == "AXMenuBar" || is_secure_field(&child, &role) {
            continue;
        }
        let matched = control_kind(&role).is_some()
            && label_of(&child).is_some_and(|label| same_name(&label, want));
        if matched {
            match mode {
                LabelWant::Fill if fillable_role(&role) && value_settable(&child) => {
                    return Some(child);
                }
                LabelWant::Fill => {}
                LabelWant::Click if !caption_role(&role) => return Some(child),
                LabelWant::Click if caption.is_none() => {
                    caption = El::retain(child.ptr());
                }
                LabelWant::Click => {}
            }
        }
        // A matched button or field is the answer, so its children are not searched.
        // A caption is only a fallback: keep looking for a real control with the same name.
        if matched && !(mode == LabelWant::Click && caption_role(&role)) {
            continue;
        }
        if let Some(found) = find_labeled(&child, want, depth + 1, mode) {
            let found_role = found.string("AXRole").unwrap_or_default();
            if mode == LabelWant::Click && caption_role(&found_role) {
                if caption.is_none() {
                    caption = Some(found);
                }
            } else {
                return Some(found);
            }
        }
    }
    caption
}

unsafe fn find_menu_item(parent: &El, want: &str, top: bool) -> Option<El> {
    let children = parent.copy("AXChildren")?;
    let count = CFArrayGetCount(children.ptr());
    for i in 0..count {
        let Some(child) = array_at(&children, i) else {
            continue;
        };
        let role = child.string("AXRole").unwrap_or_default();
        if top {
            if same_name(&child.string("AXTitle").unwrap_or_default(), want) {
                return Some(child);
            }
            continue;
        }
        if role == "AXMenu" {
            if let Some(found) = find_menu_item(&child, want, true) {
                return Some(found);
            }
        }
        if role == "AXMenuItem" && same_name(&child.string("AXTitle").unwrap_or_default(), want) {
            return Some(child);
        }
    }
    None
}

unsafe fn is_secure_field(el: &El, role: &str) -> bool {
    role == "AXSecureTextField" || el.string("AXSubrole").as_deref() == Some("AXSecureTextField")
}

unsafe fn label_of(el: &El) -> Option<String> {
    let role = el.string("AXRole").unwrap_or_default();
    if is_secure_field(el, &role) {
        return None;
    }
    el.string("AXTitle")
        .filter(|label| !label.is_empty())
        .or_else(|| el.string("AXDescription"))
        .filter(|label| !label.is_empty())
        .or_else(|| el.string("AXValue"))
        .filter(|label| !label.is_empty())
        .or_else(|| el.string("AXPlaceholderValue"))
        .filter(|label| !label.is_empty())
}

fn control_kind(role: &str) -> Option<String> {
    Some(
        match role {
            "AXButton" | "AXCheckBox" | "AXRadioButton" | "AXPopUpButton" | "AXMenuButton"
            | "AXTab" | "AXTabButton" | "AXLink" | "AXMenuItem" => "button",
            "AXTextField" | "AXTextArea" | "AXSearchField" | "AXComboBox" => "text field",
            "AXRow" | "AXCell" => "row",
            "AXStaticText" => "text",
            _ => return None,
        }
        .into(),
    )
}

unsafe fn center(el: &El) -> Option<(f64, f64)> {
    let pos = el.copy("AXPosition")?;
    let size = el.copy("AXSize")?;
    let mut point = CGPoint { x: 0.0, y: 0.0 };
    let mut cg_size = CGSize {
        width: 0.0,
        height: 0.0,
    };
    let ok_pos = AXValueGetValue(pos.ptr(), 1, &mut point as *mut CGPoint as *mut c_void);
    let ok_size = AXValueGetValue(size.ptr(), 2, &mut cg_size as *mut CGSize as *mut c_void);
    if ok_pos == 0 || ok_size == 0 || cg_size.width <= 1.0 || cg_size.height <= 1.0 {
        return None;
    }
    Some((
        point.x + cg_size.width / 2.0,
        point.y + cg_size.height / 2.0,
    ))
}

unsafe fn array_at(array: &El, index: isize) -> Option<El> {
    El::retain(CFArrayGetValueAtIndex(array.ptr(), index))
}

fn same_name(have: &str, want: &str) -> bool {
    let want = want.trim();
    if want.is_empty() {
        return false;
    }
    let have = have.trim();
    have.eq_ignore_ascii_case(want)
        || have
            .lines()
            .next()
            .unwrap_or("")
            .trim()
            .eq_ignore_ascii_case(want)
}

fn app_stem(pid: i32) -> Option<String> {
    stem_from_path(&pid_path(pid)?)
}

fn proc_name_of(pid: i32) -> Option<String> {
    let mut buf = [0u8; 256];
    let n = unsafe { proc_name(pid, buf.as_mut_ptr() as *mut c_void, buf.len() as u32) };
    if n <= 0 {
        return None;
    }
    let name = unsafe { CStr::from_ptr(buf.as_ptr() as *const c_char).to_string_lossy() };
    if name.is_empty() {
        None
    } else {
        Some(name.into_owned())
    }
}

unsafe fn cf_string(text: &str) -> Option<El> {
    let c = CString::new(text).ok()?;
    El::own(CFStringCreateWithCString(
        std::ptr::null(),
        c.as_ptr(),
        UTF8,
    ))
}

unsafe fn cf_string_value(value: *const c_void) -> Option<String> {
    let len = CFStringGetLength(value) as usize;
    let mut buf = vec![0u8; len * 4 + 1];
    let ok = CFStringGetCString(
        value,
        buf.as_mut_ptr() as *mut c_char,
        buf.len() as isize,
        UTF8,
    );
    if ok == 0 {
        return None;
    }
    Some(
        CStr::from_ptr(buf.as_ptr() as *const c_char)
            .to_string_lossy()
            .into_owned(),
    )
}

unsafe fn post_mouse(kind: u32, point: CGPoint, source: *mut c_void) {
    let event = CGEventCreateMouseEvent(source, kind, point, 0);
    if !event.is_null() {
        if kind == 1 || kind == 2 {
            CGEventSetIntegerValueField(event, 1, 1);
        }
        CGEventPost(0, event);
        CFRelease(event as *const c_void);
    }
}

unsafe fn post_unicode(source: *mut c_void, ch: u16) {
    let down = CGEventCreateKeyboardEvent(source, 0, true);
    let up = CGEventCreateKeyboardEvent(source, 0, false);
    if !down.is_null() {
        CGEventKeyboardSetUnicodeString(down, 1, &ch);
        CGEventPost(0, down);
        CFRelease(down as *const c_void);
    }
    if !up.is_null() {
        CGEventKeyboardSetUnicodeString(up, 1, &ch);
        CGEventPost(0, up);
        CFRelease(up as *const c_void);
    }
}

#[repr(C)]
struct ProcessSerialNumber {
    high: u32,
    low: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CGPoint {
    x: f64,
    y: f64,
}

#[repr(C)]
struct CGSize {
    width: f64,
    height: f64,
}

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXUIElementCreateSystemWide() -> *mut c_void;
    fn AXUIElementCreateApplication(pid: i32) -> *mut c_void;
    fn AXUIElementSetMessagingTimeout(element: *mut c_void, timeout: f32) -> i32;
    fn AXUIElementCopyAttributeValue(
        element: *mut c_void,
        attribute: *const c_void,
        value: *mut *const c_void,
    ) -> i32;
    fn AXUIElementPerformAction(element: *mut c_void, action: *const c_void) -> i32;
    fn AXUIElementCopyActionNames(element: *mut c_void, names: *mut *const c_void) -> i32;
    fn AXUIElementGetPid(element: *mut c_void, pid: *mut i32) -> i32;
    fn AXUIElementSetAttributeValue(
        element: *mut c_void,
        attribute: *const c_void,
        value: *const c_void,
    ) -> i32;
    fn AXUIElementIsAttributeSettable(
        element: *mut c_void,
        attribute: *const c_void,
        settable: *mut u8,
    ) -> i32;
    fn AXValueGetValue(value: *const c_void, value_type: i32, dest: *mut c_void) -> u8;
    fn GetFrontProcess(psn: *mut ProcessSerialNumber) -> i32;
    fn GetProcessPID(psn: *const ProcessSerialNumber, pid: *mut i32) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRelease(value: *const c_void);
    fn CFRetain(value: *const c_void) -> *const c_void;
    fn CFEqual(left: *const c_void, right: *const c_void) -> u8;
    fn CFStringCreateWithCString(
        alloc: *const c_void,
        cstr: *const c_char,
        encoding: u32,
    ) -> *const c_void;
    fn CFStringGetLength(value: *const c_void) -> isize;
    fn CFStringGetCString(
        value: *const c_void,
        buffer: *mut c_char,
        size: isize,
        encoding: u32,
    ) -> u8;
    fn CFStringGetTypeID() -> usize;
    fn CFArrayGetCount(array: *const c_void) -> isize;
    fn CFArrayGetValueAtIndex(array: *const c_void, index: isize) -> *const c_void;
    fn CFGetTypeID(value: *const c_void) -> usize;
    fn CFBooleanGetTypeID() -> usize;
    fn CFBooleanGetValue(value: *const c_void) -> u8;
    static kCFBooleanTrue: *const c_void;
    static kCFBooleanFalse: *const c_void;
}

#[link(name = "System")]
extern "C" {
    fn dlopen(path: *const c_char, mode: i32) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGEventCreate(source: *const c_void) -> *mut c_void;
    fn CGEventGetLocation(event: *const c_void) -> CGPoint;
    fn CGEventSourceCreate(state_id: u32) -> *mut c_void;
    fn CGEventSourceSetLocalEventsSuppressionInterval(source: *mut c_void, seconds: f64);
    fn CGEventSetIntegerValueField(event: *mut c_void, field: u32, value: i64);
    fn CGEventCreateMouseEvent(
        source: *mut c_void,
        mouse_type: u32,
        position: CGPoint,
        button: u32,
    ) -> *mut c_void;
    fn CGEventCreateKeyboardEvent(source: *mut c_void, key: u16, down: bool) -> *mut c_void;
    fn CGEventKeyboardSetUnicodeString(event: *mut c_void, length: usize, chars: *const u16);
    fn CGEventSetFlags(event: *mut c_void, flags: u64);
    fn CGEventPost(tap: u32, event: *mut c_void);
    fn CGEventPostToPid(pid: i32, event: *mut c_void);
    fn CGEventSetLocation(event: *mut c_void, point: CGPoint);
    fn CGEventCreateScrollWheelEvent(
        source: *mut c_void,
        units: u32,
        wheel_count: u32,
        wheel1: i32,
    ) -> *mut c_void;
}

#[link(name = "proc")]
extern "C" {
    fn proc_listpids(kind: u32, typeinfo: u32, buffer: *mut c_void, buffersize: i32) -> i32;
    fn proc_name(pid: i32, buffer: *mut c_void, buffersize: u32) -> i32;
    fn proc_pidpath(pid: i32, buffer: *mut c_void, buffersize: u32) -> i32;
}

#[cfg(test)]
mod tests {
    use super::{
        app_match_rank, app_name_matches, can_replace_full_value, caption_role, fillable_role,
        nested_helper, value_reflects_write,
    };

    #[test]
    fn fill_targets_the_field_beside_a_same_named_caption() {
        assert!(fillable_role("AXTextField"));
        assert!(fillable_role("AXTextArea"));
        assert!(!fillable_role("AXStaticText"));
        assert!(!fillable_role("AXButton"));
        assert!(caption_role("AXStaticText"));
        assert!(!caption_role("AXTextField"));
    }

    #[test]
    fn write_verification_catches_silent_drops() {
        // Empty field -> written token passes
        assert!(value_reflects_write(Some(""), Some("tok-1"), None, "tok-1"));
        // Empty field -> still empty fails (silent drop / false done)
        assert!(!value_reflects_write(Some(""), Some(""), None, "tok-1"));
        // Appending duplicate text must actually change value
        assert!(value_reflects_write(Some("7"), Some("77"), None, "7"));
        assert!(!value_reflects_write(Some("7"), Some("7"), None, "7"));
        // Replacing selected identical text is allowed
        assert!(value_reflects_write(
            Some("abc"),
            Some("abc"),
            Some("abc"),
            "abc"
        ));
        // Replacing selected old text with new text
        assert!(value_reflects_write(
            Some("old"),
            Some("new"),
            Some("old"),
            "new"
        ));
        assert!(!value_reflects_write(
            Some("old"),
            Some("old"),
            Some("old"),
            "new"
        ));
        // Full-value fallback only allowed when empty or all-selected
        assert!(can_replace_full_value(Some(""), None));
        assert!(can_replace_full_value(Some("old"), Some("old")));
        assert!(!can_replace_full_value(Some("keep"), None));
        assert!(!can_replace_full_value(Some("keep"), Some("ke")));
    }

    #[test]
    fn safari_helpers_are_not_the_app() {
        assert!(nested_helper(
            "/Applications/Safari.app/Contents/XPCServices/com.apple.Safari.SandboxBroker.xpc/Contents/MacOS/com.apple.Safari.SandboxBroker"
        ));
        assert!(!nested_helper(
            "/Applications/Safari.app/Contents/MacOS/Safari"
        ));
        assert!(app_name_matches("Safari", "Safari浏览器"));
        assert!(
            app_match_rank(
                "/Applications/Safari.app/Contents/MacOS/Safari",
                "Safari",
                "Safari",
                false
            ) > app_match_rank(
                "/Applications/Safari.app/Contents/MacOS/SafariForWebKitDevelopment",
                "SafariForWebKitDevelopment",
                "Safari",
                false
            )
        );
    }
}
