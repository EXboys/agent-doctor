//! OS-specific frontmost external window capture for Dock "Ask with current window".

#[cfg(target_os = "macos")]
use super::{
    dock_screenshot_output_path, is_ignored_system_owner, sanitize_selected_text,
    MAX_SELECTED_TEXT_CHARS,
};
use super::{is_self_app, FrontmostWindowContext};

#[cfg(target_os = "macos")]
pub(super) fn capture_frontmost_window_context() -> FrontmostWindowContext {
    macos::capture()
}

#[cfg(windows)]
pub(super) fn capture_frontmost_window_context() -> FrontmostWindowContext {
    win::capture()
}

#[cfg(not(any(target_os = "macos", windows)))]
pub(super) fn capture_frontmost_window_context() -> FrontmostWindowContext {
    FrontmostWindowContext::default()
}

fn capture_bounds_fallback(x: f64, y: f64, w: f64, h: f64) -> (Option<String>, Option<String>) {
    if w <= 1.0 || h <= 1.0 {
        return (None, None);
    }
    let displays = agent_doctor_computer::capture_screen_displays();
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    let Some(display) = displays
        .iter()
        .find(|d| {
            cx >= d.origin_x
                && cx <= d.origin_x + d.width
                && cy >= d.origin_y
                && cy <= d.origin_y + d.height
        })
        .or_else(|| displays.first())
        .cloned()
    else {
        return (None, Some("capture_failed".to_string()));
    };
    let rx = (x - display.origin_x).max(0.0);
    let ry = (y - display.origin_y).max(0.0);
    let rw = w.min((display.width - rx).max(1.0));
    let rh = h.min((display.height - ry).max(1.0));
    match agent_doctor_computer::capture_screen_region(display, rx, ry, rw, rh) {
        Ok(path) => (Some(path), None),
        Err(_) => (None, Some("capture_failed".to_string())),
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;
    use std::ffi::{c_char, c_void, CStr, CString};
    use std::path::Path;

    type CFTypeRef = *const c_void;
    type CFArrayRef = *const c_void;
    type CFDictionaryRef = *const c_void;
    type CFStringRef = *const c_void;
    type AXUIElementRef = *const c_void;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct CGPoint {
        x: f64,
        y: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct CGSize {
        width: f64,
        height: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct CGRect {
        origin: CGPoint,
        size: CGSize,
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFRelease(cf: CFTypeRef);
        fn CFArrayGetCount(the_array: CFArrayRef) -> isize;
        fn CFArrayGetValueAtIndex(the_array: CFArrayRef, idx: isize) -> *const c_void;
        fn CFDictionaryGetValue(the_dict: CFDictionaryRef, key: *const c_void) -> *const c_void;
        fn CFStringCreateWithCString(
            alloc: *const c_void,
            c_str: *const c_char,
            encoding: u32,
        ) -> CFStringRef;
        fn CFStringGetCString(
            the_string: CFStringRef,
            buffer: *mut c_char,
            buffer_size: isize,
            encoding: u32,
        ) -> u8;
        fn CFStringGetLength(the_string: CFStringRef) -> isize;
        fn CFStringGetTypeID() -> usize;
        fn CFGetTypeID(cf: CFTypeRef) -> usize;
        fn CFNumberGetValue(number: CFTypeRef, the_type: isize, value_ptr: *mut c_void) -> bool;
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGWindowListCopyWindowInfo(option: u32, relative_to_window: u32) -> CFArrayRef;
        fn CGRectMakeWithDictionaryRepresentation(dict: CFDictionaryRef, rect: *mut CGRect)
            -> bool;
        fn CGPreflightScreenCaptureAccess() -> bool;
    }

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXIsProcessTrusted() -> u8;
        fn AXUIElementCreateApplication(pid: i32) -> AXUIElementRef;
        fn AXUIElementCopyAttributeValue(
            element: AXUIElementRef,
            attribute: CFStringRef,
            value: *mut CFTypeRef,
        ) -> i32;
    }

    const UTF8: u32 = 0x0800_0100;
    const CF_NUMBER_SINT64: isize = 4;

    struct CfOwned(CFTypeRef);
    impl Drop for CfOwned {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CFRelease(self.0) };
            }
        }
    }

    fn cf_string(s: &str) -> Option<CfOwned> {
        let c = CString::new(s).ok()?;
        let ptr = unsafe { CFStringCreateWithCString(std::ptr::null(), c.as_ptr(), UTF8) };
        (!ptr.is_null()).then_some(CfOwned(ptr))
    }

    unsafe fn cf_string_to_rust(ptr: CFTypeRef) -> Option<String> {
        if ptr.is_null() || CFGetTypeID(ptr) != CFStringGetTypeID() {
            return None;
        }
        let len = CFStringGetLength(ptr);
        if len <= 0 {
            return Some(String::new());
        }
        let cap = (len as usize).saturating_mul(4).saturating_add(16);
        let mut buf = vec![0u8; cap];
        if CFStringGetCString(ptr, buf.as_mut_ptr() as *mut c_char, cap as isize, UTF8) == 0 {
            return None;
        }
        Some(
            CStr::from_ptr(buf.as_ptr() as *const c_char)
                .to_string_lossy()
                .into_owned(),
        )
    }

    unsafe fn dict_i64(dict: CFDictionaryRef, key: CFStringRef) -> Option<i64> {
        let val = CFDictionaryGetValue(dict, key);
        if val.is_null() {
            return None;
        }
        let mut out: i64 = 0;
        CFNumberGetValue(val, CF_NUMBER_SINT64, &mut out as *mut i64 as *mut c_void).then_some(out)
    }

    unsafe fn ax_attr(el: AXUIElementRef, name: &str) -> Option<CfOwned> {
        let key = cf_string(name)?;
        let mut val: CFTypeRef = std::ptr::null();
        if AXUIElementCopyAttributeValue(el, key.0, &mut val) != 0 || val.is_null() {
            return None;
        }
        Some(CfOwned(val))
    }

    struct FrontWindow {
        app_name: String,
        window_title: Option<String>,
        owner_pid: u32,
        window_id: u32,
        bounds: CGRect,
    }

    fn find_frontmost_external_window() -> Option<FrontWindow> {
        const OPTIONS: u32 = 1 | 16; // OnScreenOnly | ExcludeDesktopElements
        let self_pid = std::process::id();
        unsafe {
            let list_ptr = CGWindowListCopyWindowInfo(OPTIONS, 0);
            if list_ptr.is_null() {
                return None;
            }
            let _list = CfOwned(list_ptr);
            let owner_key = cf_string("kCGWindowOwnerName")?;
            let name_key = cf_string("kCGWindowName")?;
            let pid_key = cf_string("kCGWindowOwnerPID")?;
            let layer_key = cf_string("kCGWindowLayer")?;
            let id_key = cf_string("kCGWindowNumber")?;
            let bounds_key = cf_string("kCGWindowBounds")?;

            let count = CFArrayGetCount(list_ptr);
            for i in 0..count {
                let dict = CFArrayGetValueAtIndex(list_ptr, i);
                if dict.is_null() || dict_i64(dict, layer_key.0).unwrap_or(0) != 0 {
                    continue;
                }
                let Some(owner) = cf_string_to_rust(CFDictionaryGetValue(dict, owner_key.0)) else {
                    continue;
                };
                let pid = dict_i64(dict, pid_key.0)
                    .filter(|&v| v > 0)
                    .map(|v| v as u32);
                if is_self_app(&owner, pid, self_pid) || is_ignored_system_owner(&owner) {
                    continue;
                }
                let Some(win_id) = dict_i64(dict, id_key.0).filter(|&v| v > 0) else {
                    continue;
                };
                let bounds_val = CFDictionaryGetValue(dict, bounds_key.0);
                let mut rect = CGRect::default();
                if bounds_val.is_null()
                    || !CGRectMakeWithDictionaryRepresentation(bounds_val, &mut rect)
                    || rect.size.width <= 1.0
                    || rect.size.height <= 1.0
                {
                    continue;
                }
                let title = cf_string_to_rust(CFDictionaryGetValue(dict, name_key.0))
                    .map(|t| t.trim().to_string())
                    .filter(|t| !t.is_empty());
                return Some(FrontWindow {
                    app_name: owner.trim().to_string(),
                    window_title: title,
                    owner_pid: pid.unwrap_or(0),
                    window_id: win_id as u32,
                    bounds: rect,
                });
            }
            None
        }
    }

    fn read_ax_context(pid: u32) -> (Option<String>, Option<String>) {
        if pid == 0 || unsafe { AXIsProcessTrusted() == 0 } {
            return (None, None);
        }
        unsafe {
            let app_ptr = AXUIElementCreateApplication(pid as i32);
            if app_ptr.is_null() {
                return (None, None);
            }
            let _app = CfOwned(app_ptr);
            let selected = ax_attr(app_ptr, "AXFocusedUIElement")
                .and_then(|el| ax_attr(el.0, "AXSelectedText"))
                .and_then(|val| cf_string_to_rust(val.0))
                .and_then(|raw| sanitize_selected_text(&raw, MAX_SELECTED_TEXT_CHARS));
            let title = ax_attr(app_ptr, "AXFocusedWindow")
                .and_then(|win| ax_attr(win.0, "AXTitle"))
                .and_then(|val| cf_string_to_rust(val.0))
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty());
            (selected, title)
        }
    }

    fn capture_window_screenshot(win: &FrontWindow) -> (Option<String>, Option<String>) {
        if unsafe { !CGPreflightScreenCaptureAccess() } {
            return (
                None,
                Some("missing_screen_recording_permission".to_string()),
            );
        }
        let out_path = dock_screenshot_output_path();
        let out_str = out_path.to_string_lossy().into_owned();
        let ok = agent_doctor_core::exec::command_for_path(Path::new("/usr/sbin/screencapture"))
            .args(["-x", "-o", "-l", &win.window_id.to_string(), &out_str])
            .status()
            .is_ok_and(|s| s.success())
            && std::fs::metadata(&out_path).is_ok_and(|m| m.len() > 0);
        if ok {
            return (Some(out_str), None);
        }
        let _ = std::fs::remove_file(&out_path);
        capture_bounds_fallback(
            win.bounds.origin.x,
            win.bounds.origin.y,
            win.bounds.size.width,
            win.bounds.size.height,
        )
    }

    pub(super) fn capture() -> FrontmostWindowContext {
        let Some(win) = find_frontmost_external_window() else {
            return FrontmostWindowContext::default();
        };
        let (selected_text, ax_title) = read_ax_context(win.owner_pid);
        let (screenshot_path, screenshot_hint) = capture_window_screenshot(&win);
        FrontmostWindowContext {
            app_name: Some(win.app_name),
            window_title: win.window_title.or(ax_title),
            selected_text,
            screenshot_path,
            screenshot_hint,
        }
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::path::Path;
    use windows::core::PWSTR;
    use windows::Win32::Foundation::{CloseHandle, HWND, RECT};
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindow, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
        GetWindowThreadProcessId, IsWindowVisible, GW_HWNDNEXT,
    };

    fn process_app_name(pid: u32) -> Option<String> {
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buf = vec![0u16; 1024];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_FORMAT(0),
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
            .is_ok();
            let _ = CloseHandle(handle);
            if !ok || len == 0 {
                return None;
            }
            let full = String::from_utf16_lossy(&buf[..len as usize]);
            Path::new(&full)
                .file_stem()
                .and_then(|s| s.to_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        }
    }

    fn window_title(hwnd: HWND) -> Option<String> {
        unsafe {
            let len = GetWindowTextLengthW(hwnd);
            if len <= 0 {
                return None;
            }
            let mut buf = vec![0u16; (len as usize) + 2];
            let copied = GetWindowTextW(hwnd, &mut buf);
            if copied <= 0 {
                return None;
            }
            let text = String::from_utf16_lossy(&buf[..copied as usize]);
            let trimmed = text.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
    }

    pub(super) fn capture() -> FrontmostWindowContext {
        let self_pid = std::process::id();
        let mut cur = unsafe { GetForegroundWindow() };
        for _ in 0..64 {
            if cur.0.is_null() {
                break;
            }
            let visible = unsafe { IsWindowVisible(cur).as_bool() };
            let mut pid: u32 = 0;
            unsafe { GetWindowThreadProcessId(cur, Some(&mut pid)) };
            if visible && pid != 0 && pid != self_pid {
                let app_name = process_app_name(pid);
                let title = window_title(cur);
                let skip = app_name
                    .as_deref()
                    .is_some_and(|n| is_self_app(n, Some(pid), self_pid));
                if !skip && (app_name.is_some() || title.is_some()) {
                    let mut rect = RECT::default();
                    let (screenshot_path, screenshot_hint) =
                        if unsafe { GetWindowRect(cur, &mut rect).is_ok() } {
                            capture_bounds_fallback(
                                rect.left as f64,
                                rect.top as f64,
                                (rect.right - rect.left) as f64,
                                (rect.bottom - rect.top) as f64,
                            )
                        } else {
                            (None, Some("capture_failed".to_string()))
                        };
                    return FrontmostWindowContext {
                        app_name,
                        window_title: title,
                        selected_text: None,
                        screenshot_path,
                        screenshot_hint,
                    };
                }
            }
            cur = unsafe { GetWindow(cur, GW_HWNDNEXT).unwrap_or(HWND(std::ptr::null_mut())) };
        }
        FrontmostWindowContext::default()
    }
}
