//! Windows native read-only desktop context capture.
//!
//! Included as a submodule of `crates/agent-doctor-computer/src/windows.rs` via
//! `#[path = "desktop_context/windows.rs"]` so it reuses existing Win32 / UIA
//! helpers with zero new dependencies.

use anyhow::{bail, Result};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

use super::{capture_app_window, monitor_of, process_name, read_controls, window_title};
use crate::desktop_context::{AxTextRead, ForegroundWindow};

pub(crate) fn is_accessibility_trusted() -> bool {
    true
}

pub(crate) fn is_screen_capture_trusted() -> bool {
    true
}

pub(crate) fn read_foreground_meta() -> Option<ForegroundWindow> {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        return None;
    }
    let mut pid: u32 = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid == 0 {
        return None;
    }
    let app_name = process_name(hwnd).unwrap_or_default();
    let title = window_title(hwnd);
    let wid = hwnd.0 as usize as u32;
    let hash = agent_doctor_core::store::desktop_context::compute_content_hash(
        &format!("{app_name}#hwnd:{wid}"),
        "",
        "",
    );
    Some(ForegroundWindow {
        pid: pid as i32,
        window_id: Some(wid),
        app_id: app_name.clone(),
        app_name,
        title,
        window_key: format!("w_{}", &hash[..12]),
        frame: None,
        chrome_markers: Vec::new(),
    })
}

pub(crate) fn read_window_meta_for_pid(_pid: i32) -> Option<ForegroundWindow> {
    read_foreground_meta()
}

pub(crate) fn read_window_text(_target_pid: Option<i32>, max_bytes: usize) -> Result<AxTextRead> {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        bail!("unavailable");
    }
    let desk = monitor_of(hwnd);
    let raw = read_controls(hwnd, &desk).unwrap_or_default();
    let (text, truncated) = crate::desktop_context::text::redact_and_budget_text(&raw, max_bytes);
    Ok(AxTextRead {
        text,
        url: String::new(),
        truncated,
        frame: None,
        secure_rects: Vec::new(),
        has_unlocated_secure_field: false,
    })
}

pub(crate) fn capture_single_window_jpeg(
    window_id: u32,
    _window_frame: Option<(f64, f64, f64, f64)>,
    _secure_rects: &[(f64, f64, f64, f64)],
    has_unlocated_secure_field: bool,
) -> Result<Vec<u8>> {
    if has_unlocated_secure_field {
        bail!("excluded");
    }
    let hwnd = HWND(window_id as usize as *mut core::ffi::c_void);
    let Some(shot) = capture_app_window(hwnd) else {
        bail!("unavailable");
    };
    let img = image::open(&shot.path)?;
    let _ = std::fs::remove_file(&shot.path);
    let resized = if img.width() > 1280 || img.height() > 1280 {
        img.resize(1280, 1280, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    let rgb = resized.to_rgb8();
    let mut out = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 75);
    enc.encode_image(&rgb)?;
    Ok(out)
}

pub(crate) fn ocr_single_window(
    window_id: u32,
    _window_frame: Option<(f64, f64, f64, f64)>,
    _secure_rects: &[(f64, f64, f64, f64)],
    has_unlocated_secure_field: bool,
) -> Result<String> {
    if has_unlocated_secure_field {
        bail!("excluded");
    }
    let hwnd = HWND(window_id as usize as *mut core::ffi::c_void);
    let Some(shot) = capture_app_window(hwnd) else {
        bail!("unavailable");
    };
    let boxes = agent_doctor_ocr::recognize_boxes(std::path::Path::new(&shot.path));
    let _ = std::fs::remove_file(&shot.path);
    let lines: Vec<String> = boxes.into_iter().map(|b| b.text).collect();
    Ok(lines.join("\n"))
}
