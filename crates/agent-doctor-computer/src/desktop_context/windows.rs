//! Windows native read-only desktop context capture.
//!
//! Included as a submodule of `crates/agent-doctor-computer/src/windows.rs` via
//! `#[path = "desktop_context/windows.rs"]` so it reuses existing Win32 / UIA
//! helpers with zero new dependencies.

use anyhow::{bail, Result};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

use super::{capture_app_window, monitor_of, process_name, read_controls, window_title};
use crate::desktop_context::image_util::{
    encode_jpeg_under_budget, mask_secure_rects, resize_long_edge, MAX_IMAGE_LONG_EDGE,
    MAX_JPEG_BYTES,
};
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
    window_frame: Option<(f64, f64, f64, f64)>,
    secure_rects: &[(f64, f64, f64, f64)],
    has_unlocated_secure_field: bool,
) -> Result<Vec<u8>> {
    let rgba = capture_masked_window(
        window_id,
        window_frame,
        secure_rects,
        has_unlocated_secure_field,
    )?;
    let resized = resize_long_edge(rgba, MAX_IMAGE_LONG_EDGE);
    encode_jpeg_under_budget(&resized, MAX_JPEG_BYTES)
}

pub(crate) fn ocr_single_window(
    window_id: u32,
    window_frame: Option<(f64, f64, f64, f64)>,
    secure_rects: &[(f64, f64, f64, f64)],
    has_unlocated_secure_field: bool,
) -> Result<String> {
    let rgba = capture_masked_window(
        window_id,
        window_frame,
        secure_rects,
        has_unlocated_secure_field,
    )?;
    let tmp_path = std::env::temp_dir().join(format!(
        "ad-ctx-ocr-{}-{}.png",
        std::process::id(),
        agent_doctor_core::store::desktop_context::now_unix_ms()
    ));
    let save_res = image::DynamicImage::ImageRgba8(rgba).save(&tmp_path);
    if let Err(e) = save_res {
        let _ = std::fs::remove_file(&tmp_path);
        bail!("ocr temp save failed: {e}");
    }
    let boxes = agent_doctor_ocr::recognize_boxes(&tmp_path);
    let _ = std::fs::remove_file(&tmp_path);
    let lines: Vec<String> = boxes.into_iter().map(|b| b.text).collect();
    Ok(lines.join("\n"))
}

fn capture_masked_window(
    window_id: u32,
    window_frame: Option<(f64, f64, f64, f64)>,
    secure_rects: &[(f64, f64, f64, f64)],
    has_unlocated_secure_field: bool,
) -> Result<image::RgbaImage> {
    if has_unlocated_secure_field {
        bail!("excluded");
    }
    let hwnd = HWND(window_id as usize as *mut core::ffi::c_void);
    let Some(shot) = capture_app_window(hwnd) else {
        bail!("unavailable");
    };
    let img = image::open(&shot.path);
    let _ = std::fs::remove_file(&shot.path);
    let mut rgba = img?.to_rgba8();
    mask_secure_rects(&mut rgba, window_frame, secure_rects);
    Ok(rgba)
}
