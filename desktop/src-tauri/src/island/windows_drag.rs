//! Drag the Windows chip by following the cursor natively.
//!
//! WebView2 stops delivering pointer events when a fast drag outruns the
//! moving window, even with pointer capture. Reading the cursor here keeps
//! the chip under the pointer until the button comes up.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetSystemMetrics, GetWindowRect, SM_SWAPBUTTON,
};

use super::*;

const SLOP: f64 = 5.0;
const STEP: Duration = Duration::from_millis(10);
const LIMIT: Duration = Duration::from_secs(120);

static DRAGGING: AtomicBool = AtomicBool::new(false);

fn cursor() -> Option<POINT> {
    let mut point = POINT::default();
    unsafe { GetCursorPos(&mut point) }.ok().map(|_| point)
}

fn held() -> bool {
    unsafe {
        let key = if GetSystemMetrics(SM_SWAPBUTTON) != 0 {
            VK_RBUTTON
        } else {
            VK_LBUTTON
        };
        (GetAsyncKeyState(key.0 as i32) as u16 & 0x8000) != 0
    }
}

fn place(app: &AppHandle, label: &str, x: f64, y: f64, commit: bool) {
    let post = app
        .state::<IslandHost>()
        .lock()
        .queue_place(label.to_string(), x, y, commit);
    if post {
        hop(app, flush_ui);
    }
}

/// Blocks until the button is released. True when the chip was dragged.
pub(super) fn follow_drag(app: &AppHandle, label: &str) -> bool {
    // A press while another drag is tracked must not count as a click.
    if !is_island_label(label) || DRAGGING.swap(true, Ordering::SeqCst) {
        return true;
    }
    let moved = follow(app, label).unwrap_or(false);
    DRAGGING.store(false, Ordering::SeqCst);
    moved
}

fn follow(app: &AppHandle, label: &str) -> Option<bool> {
    let window = app.get_webview_window(label)?;
    let raw = HWND(window.hwnd().ok()?.0);
    let scale = window.scale_factor().ok().filter(|s| *s > 0.0)?;
    let mut rect = RECT::default();
    unsafe { GetWindowRect(raw, &mut rect) }.ok()?;
    let start = cursor()?;
    let began = Instant::now();
    let mut moved = false;
    let mut last = start;
    let spot = |p: POINT| {
        (
            (rect.left + p.x - start.x) as f64 / scale,
            (rect.top + p.y - start.y) as f64 / scale,
        )
    };
    loop {
        let down = held() && began.elapsed() < LIMIT;
        let now = cursor().unwrap_or(last);
        if !moved {
            let (dx, dy) = ((now.x - start.x) as f64, (now.y - start.y) as f64);
            moved = dx.hypot(dy) / scale >= SLOP;
        }
        if moved && (now != last || !down) {
            let (x, y) = spot(now);
            place(app, label, x, y, !down);
            last = now;
        }
        if !down {
            return Some(moved);
        }
        std::thread::sleep(STEP);
    }
}
