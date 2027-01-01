//! macOS native read-only desktop context capture.
//!
//! Included as a submodule of `crates/agent-doctor-computer/src/macos.rs` via
//! `#[path = "desktop_context/macos.rs"]` so it reuses existing private AX,
//! CoreGraphics, and process-identity helpers with zero new dependencies.

use std::ffi::c_void;
use std::fs;
use std::time::{Duration, Instant};

use anyhow::{bail, Result};

use super::{
    attr_box, attr_string, box_outside_window, copy_attr, extract_plist_bundle_id, first_ax_window,
    front_app_element, proc_pidpath, AXIsProcessTrusted, AXUIElementCreateApplication,
    AXUIElementSetMessagingTimeout, CFArrayGetCount, CFArrayGetValueAtIndex, CFDictionaryGetValue,
    CFNumberGetValue, CFRelease, CFStringCreateWithCString, CGPoint,
    CGPreflightScreenCaptureAccess, CGRect, CGSize, CGWindowListCopyWindowInfo,
    CGWindowListCreateImage, GetFrontProcess, GetProcessPID, ProcessSerialNumber,
};
use crate::desktop_context::image_util::{
    encode_jpeg_under_budget, mask_secure_rects, resize_long_edge, MAX_IMAGE_LONG_EDGE,
    MAX_JPEG_BYTES,
};
use crate::desktop_context::{AxTextRead, ForegroundWindow};

const MAX_NODES: usize = 600;
const MAX_DEPTH: u8 = 20;
const BG_BUDGET: Duration = Duration::from_millis(400);

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGImageGetWidth(image: *const c_void) -> usize;
    fn CGImageGetHeight(image: *const c_void) -> usize;
    fn CGImageGetBytesPerRow(image: *const c_void) -> usize;
    fn CGImageGetBitsPerPixel(image: *const c_void) -> usize;
    fn CGImageGetDataProvider(image: *const c_void) -> *const c_void;
    fn CGDataProviderCopyData(provider: *const c_void) -> *const c_void;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFDataGetBytePtr(data: *const c_void) -> *const u8;
    fn CFDataGetLength(data: *const c_void) -> isize;
}

pub(crate) fn is_accessibility_trusted() -> bool {
    unsafe { AXIsProcessTrusted() != 0 }
}

pub(crate) fn is_screen_capture_trusted() -> bool {
    unsafe { CGPreflightScreenCaptureAccess() }
}

pub(crate) fn read_foreground_meta() -> Option<ForegroundWindow> {
    if !is_accessibility_trusted() {
        return None;
    }
    unsafe {
        let mut psn = ProcessSerialNumber { high: 0, low: 0 };
        if GetFrontProcess(&mut psn) != 0 {
            return None;
        }
        let mut pid: i32 = 0;
        if GetProcessPID(&psn, &mut pid) != 0 || pid <= 0 {
            return None;
        }
        read_window_meta_for_pid(pid)
    }
}

pub(crate) fn read_window_meta_for_pid(pid: i32) -> Option<ForegroundWindow> {
    if !is_accessibility_trusted() || pid <= 0 {
        return None;
    }
    unsafe {
        let app = AXUIElementCreateApplication(pid);
        if app.is_null() {
            return None;
        }
        AXUIElementSetMessagingTimeout(app, 0.2);
        let (bundle_id, stem) = pid_bundle_and_stem(pid);
        let ax_title = attr_string(app, "AXTitle").unwrap_or_default();
        let app_name = if !ax_title.trim().is_empty() {
            ax_title.trim().to_string()
        } else {
            stem.clone()
        };
        let app_id = if !bundle_id.is_empty() {
            bundle_id
        } else {
            app_name.clone()
        };
        let (title, frame, chrome_markers) = if let Some(win) = first_ax_window(app) {
            let t = attr_string(win, "AXTitle").unwrap_or_default();
            let f = attr_box(win);
            let markers = collect_browser_chrome_markers(win);
            CFRelease(win);
            (t, f, markers)
        } else {
            (String::new(), None, Vec::new())
        };
        CFRelease(app);
        let window_id = front_window_id_for_pid(pid);
        let window_key = make_window_key(&app_id, window_id, &title);
        Some(ForegroundWindow {
            pid,
            window_id,
            app_id,
            app_name,
            title,
            window_key,
            frame,
            chrome_markers,
        })
    }
}

pub(crate) fn read_window_text(target_pid: Option<i32>, max_bytes: usize) -> Result<AxTextRead> {
    if !is_accessibility_trusted() {
        bail!("permission_denied");
    }
    unsafe {
        let app = match target_pid {
            Some(pid) if pid > 0 => {
                let el = AXUIElementCreateApplication(pid);
                if el.is_null() {
                    bail!("unavailable");
                }
                AXUIElementSetMessagingTimeout(el, 0.2);
                el
            }
            _ => match front_app_element() {
                Some(el) => el,
                None => bail!("unavailable"),
            },
        };
        let Some(window) = first_ax_window(app) else {
            CFRelease(app);
            bail!("unavailable");
        };
        let frame = attr_box(window);
        let mut state = WalkState {
            started: Instant::now(),
            nodes: 0,
            lines: Vec::new(),
            url: String::new(),
            truncated: false,
            secure_rects: Vec::new(),
            has_unlocated_secure_field: false,
        };
        walk_ax_text(window, frame, 0, &mut state);
        CFRelease(window);
        CFRelease(app);

        let (text, cut) =
            crate::desktop_context::text::clean_and_budget_text(&state.lines, max_bytes);
        let url = crate::desktop_context::text::sanitize_context_url(&state.url);
        Ok(AxTextRead {
            text,
            url,
            truncated: state.truncated || cut,
            frame,
            secure_rects: state.secure_rects,
            has_unlocated_secure_field: state.has_unlocated_secure_field,
        })
    }
}

/// Capture a single window into an in-memory JPEG (long edge <= 1280px, <= 512 KiB).
/// Masks any secure/password field rects; cancels if a secure field could not be located.
pub(crate) fn capture_single_window_jpeg(
    window_id: u32,
    window_frame: Option<(f64, f64, f64, f64)>,
    secure_rects: &[(f64, f64, f64, f64)],
    has_unlocated_secure_field: bool,
) -> Result<Vec<u8>> {
    if !is_screen_capture_trusted() {
        bail!("permission_denied");
    }
    if has_unlocated_secure_field {
        bail!("excluded");
    }
    let mut rgba = capture_window_rgba(window_id)?;
    mask_secure_rects(&mut rgba, window_frame, secure_rects);
    let resized = resize_long_edge(rgba, MAX_IMAGE_LONG_EDGE);
    encode_jpeg_under_budget(&resized, MAX_JPEG_BYTES)
}

/// Capture a single window (masked), run on-device OCR, and return raw recognized text.
/// Temporary PNG file is deleted immediately after OCR; never written to SQLite.
pub(crate) fn ocr_single_window(
    window_id: u32,
    window_frame: Option<(f64, f64, f64, f64)>,
    secure_rects: &[(f64, f64, f64, f64)],
    has_unlocated_secure_field: bool,
) -> Result<String> {
    if !is_screen_capture_trusted() {
        bail!("permission_denied");
    }
    if has_unlocated_secure_field {
        bail!("excluded");
    }
    let mut rgba = capture_window_rgba(window_id)?;
    mask_secure_rects(&mut rgba, window_frame, secure_rects);
    let tmp_path = std::env::temp_dir().join(format!(
        "ad-ctx-ocr-{}-{}.png",
        std::process::id(),
        agent_doctor_core::store::desktop_context::now_unix_ms()
    ));
    let save_res = image::DynamicImage::ImageRgba8(rgba).save(&tmp_path);
    if let Err(e) = save_res {
        let _ = fs::remove_file(&tmp_path);
        bail!("ocr temp save failed: {e}");
    }
    let boxes = agent_doctor_ocr::recognize_boxes(&tmp_path);
    let _ = fs::remove_file(&tmp_path);
    let lines: Vec<String> = boxes.into_iter().map(|b| b.text).collect();
    Ok(lines.join("\n"))
}

struct WalkState {
    started: Instant,
    nodes: usize,
    lines: Vec<String>,
    url: String,
    truncated: bool,
    secure_rects: Vec<(f64, f64, f64, f64)>,
    has_unlocated_secure_field: bool,
}

unsafe fn walk_ax_text(
    el: *const c_void,
    window_frame: Option<(f64, f64, f64, f64)>,
    depth: u8,
    state: &mut WalkState,
) {
    if depth > MAX_DEPTH || state.nodes >= MAX_NODES || state.started.elapsed() >= BG_BUDGET {
        state.truncated = true;
        return;
    }
    state.nodes += 1;

    let role = attr_string(el, "AXRole").unwrap_or_default();
    if role == "AXMenu" || role == "AXMenuBar" || role == "AXScrollBar" {
        return;
    }
    let is_secure = role == "AXSecureTextField"
        || attr_string(el, "AXSubrole").as_deref() == Some("AXSecureTextField");
    if is_secure {
        if let Some(rect) = attr_box(el) {
            state.secure_rects.push(rect);
        } else {
            state.has_unlocated_secure_field = true;
        }
        return;
    }

    if let Some(el_box) = attr_box(el) {
        if el_box.2 <= 1.0 || el_box.3 <= 1.0 || box_outside_window(el_box, window_frame) {
            return;
        }
    }

    if role == "AXWebArea" && state.url.is_empty() {
        if let Some(u) = attr_string(el, "AXURL").or_else(|| attr_string(el, "AXDocument")) {
            state.url = u;
        }
    }

    match role.as_str() {
        // Single-line text fields: only record label/placeholder, never typed value (OTP safety).
        "AXTextField" | "AXSearchField" | "AXComboBox" => {
            if let Some(label) = attr_string(el, "AXTitle")
                .or_else(|| attr_string(el, "AXDescription"))
                .or_else(|| attr_string(el, "AXPlaceholderValue"))
            {
                if !label.trim().is_empty() {
                    state.lines.push(label);
                }
            }
            return;
        }
        "AXStaticText" | "AXTextArea" | "AXHeading" | "AXLink" | "AXCell" => {
            if let Some(val) = attr_string(el, "AXValue")
                .or_else(|| attr_string(el, "AXTitle"))
                .or_else(|| attr_string(el, "AXDescription"))
            {
                if !val.trim().is_empty() {
                    state.lines.push(val);
                }
            }
        }
        "AXButton" | "AXTab" | "AXTabButton" => {
            if let Some(t) = attr_string(el, "AXTitle").or_else(|| attr_string(el, "AXDescription"))
            {
                if !t.trim().is_empty() {
                    state.lines.push(t);
                }
            }
        }
        _ => {}
    }

    let Some(children) = copy_attr(el, "AXChildren") else {
        return;
    };
    let count = CFArrayGetCount(children);
    for i in 0..count {
        if state.nodes >= MAX_NODES || state.started.elapsed() >= BG_BUDGET {
            state.truncated = true;
            break;
        }
        let child = CFArrayGetValueAtIndex(children, i);
        if !child.is_null() {
            walk_ax_text(child, window_frame, depth + 1, state);
        }
    }
    CFRelease(children);
}

unsafe fn collect_browser_chrome_markers(window: *const c_void) -> Vec<String> {
    let mut markers = Vec::new();
    if let Some(subrole) = attr_string(window, "AXSubrole") {
        markers.push(subrole);
    }
    if let Some(desc) = attr_string(window, "AXDescription") {
        markers.push(desc);
    }
    if let Some(children) = copy_attr(window, "AXChildren") {
        let count = CFArrayGetCount(children).min(12);
        for i in 0..count {
            let child = CFArrayGetValueAtIndex(children, i);
            if child.is_null() {
                continue;
            }
            let role = attr_string(child, "AXRole").unwrap_or_default();
            if role == "AXToolbar" || role == "AXGroup" {
                if let Some(t) = attr_string(child, "AXTitle") {
                    markers.push(t);
                }
                if let Some(d) = attr_string(child, "AXDescription") {
                    markers.push(d);
                }
            }
        }
        CFRelease(children);
    }
    markers
}

fn pid_bundle_and_stem(pid: i32) -> (String, String) {
    let mut buf = vec![0u8; 4096];
    let n = unsafe { proc_pidpath(pid, buf.as_mut_ptr() as *mut c_void, buf.len() as u32) };
    if n <= 0 {
        return (String::new(), String::new());
    }
    let path = unsafe {
        std::ffi::CStr::from_ptr(buf.as_ptr() as *const std::ffi::c_char).to_string_lossy()
    };
    if let Some(bundle) = path.split(".app/").next() {
        let stem = bundle.rsplit('/').next().unwrap_or("").to_string();
        let plist = format!("{bundle}.app/Contents/Info.plist");
        let bid = fs::read_to_string(&plist)
            .ok()
            .and_then(|raw| extract_plist_bundle_id(&raw))
            .unwrap_or_default();
        return (bid, stem);
    }
    let stem = path.rsplit('/').next().unwrap_or("").to_string();
    (String::new(), stem)
}

unsafe fn front_window_id_for_pid(target_pid: i32) -> Option<u32> {
    const ON_SCREEN_ONLY: u32 = 1;
    const EXCLUDE_DESKTOP: u32 = 16;
    let list = CGWindowListCopyWindowInfo(ON_SCREEN_ONLY | EXCLUDE_DESKTOP, 0);
    if list.is_null() {
        return None;
    }
    let key_pid = cf_str("kCGWindowOwnerPID");
    let key_num = cf_str("kCGWindowNumber");
    let key_layer = cf_str("kCGWindowLayer");
    let mut found = None;
    let count = CFArrayGetCount(list);
    for i in 0..count {
        let dict = CFArrayGetValueAtIndex(list, i);
        if dict.is_null() {
            continue;
        }
        let pid_val = dict_i32(dict, key_pid);
        let layer_val = dict_i32(dict, key_layer).unwrap_or(0);
        if pid_val == Some(target_pid) && layer_val == 0 {
            if let Some(wid) = dict_i32(dict, key_num).filter(|&w| w > 0) {
                found = Some(wid as u32);
                break;
            }
        }
    }
    CFRelease(key_pid);
    CFRelease(key_num);
    CFRelease(key_layer);
    CFRelease(list);
    found
}

unsafe fn cf_str(s: &str) -> *const c_void {
    let c = std::ffi::CString::new(s).unwrap();
    CFStringCreateWithCString(std::ptr::null(), c.as_ptr(), 0x0800_0100)
}

unsafe fn dict_i32(dict: *const c_void, key: *const c_void) -> Option<i32> {
    let val = CFDictionaryGetValue(dict, key);
    if val.is_null() {
        return None;
    }
    let mut out: i32 = 0;
    if CFNumberGetValue(val, 3, &mut out as *mut i32 as *mut c_void) {
        Some(out)
    } else {
        None
    }
}

fn make_window_key(app_id: &str, window_id: Option<u32>, title: &str) -> String {
    let raw = match window_id {
        Some(wid) => format!("{app_id}#win:{wid}"),
        None => format!("{app_id}#title:{title}"),
    };
    let hash = agent_doctor_core::store::desktop_context::compute_content_hash(&raw, "", "");
    format!("w_{}", &hash[..12])
}

fn capture_window_rgba(window_id: u32) -> Result<image::RgbaImage> {
    unsafe {
        let cg = CGWindowListCreateImage(
            CGRect {
                origin: CGPoint {
                    x: f64::INFINITY,
                    y: f64::INFINITY,
                },
                size: CGSize {
                    width: 0.0,
                    height: 0.0,
                },
            },
            8,
            window_id,
            1 | 16,
        );
        if cg.is_null() {
            bail!("unavailable");
        }
        let w = CGImageGetWidth(cg);
        let h = CGImageGetHeight(cg);
        let bpr = CGImageGetBytesPerRow(cg);
        let bpp = CGImageGetBitsPerPixel(cg);
        let provider = CGImageGetDataProvider(cg);
        if w == 0 || h == 0 || bpp != 32 || provider.is_null() {
            CFRelease(cg);
            bail!("unavailable");
        }
        let data = CGDataProviderCopyData(provider);
        if data.is_null() {
            CFRelease(cg);
            bail!("unavailable");
        }
        let ptr = CFDataGetBytePtr(data);
        let len = CFDataGetLength(data).max(0) as usize;
        let slice = std::slice::from_raw_parts(ptr, len);
        let mut buf = vec![0u8; w * h * 4];
        for y in 0..h {
            let src_row = y * bpr;
            let dst_row = y * w * 4;
            if src_row + w * 4 > slice.len() {
                break;
            }
            for x in 0..w {
                let s = src_row + x * 4;
                let d = dst_row + x * 4;
                // CGImage on macOS is typically BGRA premultiplied.
                buf[d] = slice[s + 2];
                buf[d + 1] = slice[s + 1];
                buf[d + 2] = slice[s];
                buf[d + 3] = 255;
            }
        }
        CFRelease(data);
        CFRelease(cg);
        image::RgbaImage::from_raw(w as u32, h as u32, buf)
            .ok_or_else(|| anyhow::anyhow!("unavailable"))
    }
}
