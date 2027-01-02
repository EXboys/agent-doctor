//! Native show, hide, and click-through for the Windows status chip.
//!
//! The chip window is built with `.visible(false)` and shown with a raw
//! `ShowWindow`, so tao keeps believing the window is hidden. Through tao,
//! `hide()` then does nothing, and any style change such as
//! `set_ignore_cursor_events` rewrites the styles without `WS_VISIBLE`.
//! Every visibility and style change for the chip therefore lives here.

use std::ffi::c_void;

use super::*;

type Hwnd = *mut c_void;

#[link(name = "user32")]
extern "system" {
    fn GetWindowLongPtrW(hwnd: Hwnd, index: i32) -> isize;
    fn IsWindowVisible(hwnd: Hwnd) -> i32;
    fn SetWindowLongPtrW(hwnd: Hwnd, index: i32, new_long: isize) -> isize;
    fn SetWindowPos(
        hwnd: Hwnd,
        insert_after: Hwnd,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        flags: u32,
    ) -> i32;
    fn ShowWindow(hwnd: Hwnd, cmd: i32) -> i32;
    fn RedrawWindow(hwnd: Hwnd, rect: *const c_void, region: *mut c_void, flags: u32) -> i32;
}

const GWL_EXSTYLE: i32 = -20;
const WS_EX_TRANSPARENT: isize = 0x20;
const WS_EX_TOOLWINDOW: isize = 0x80;
const WS_EX_LAYERED: isize = 0x0008_0000;
const CLICK_THROUGH: isize = WS_EX_TRANSPARENT | WS_EX_LAYERED;
const HWND_TOPMOST: isize = -1;
const SWP_NOSIZE: u32 = 0x0001;
const SWP_NOMOVE: u32 = 0x0002;
const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_SHOWWINDOW: u32 = 0x0040;
const SW_HIDE: i32 = 0;
const SW_SHOWNOACTIVATE: i32 = 4;
const RDW_PAINT: u32 = 0x0001 | 0x0080 | 0x0100;

fn raw(window: &tauri::WebviewWindow) -> Option<Hwnd> {
    window.hwnd().ok().map(|hwnd| hwnd.0)
}

fn present_raw(hwnd: Hwnd) -> bool {
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        if style & WS_EX_TOOLWINDOW == 0 {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | WS_EX_TOOLWINDOW);
        }
        let visible = IsWindowVisible(hwnd) != 0;
        let mut flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        if !visible {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            flags |= SWP_SHOWWINDOW;
        }
        let shown = SetWindowPos(hwnd, HWND_TOPMOST as Hwnd, 0, 0, 0, 0, flags) != 0;
        let _ = RedrawWindow(hwnd, std::ptr::null(), std::ptr::null_mut(), RDW_PAINT);
        shown
    }
}

fn hide_raw(hwnd: Hwnd) {
    unsafe {
        if IsWindowVisible(hwnd) != 0 {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
}

fn chip_ex_style(style: isize, click_through: bool) -> isize {
    let style = style | WS_EX_TOOLWINDOW;
    if click_through {
        style | CLICK_THROUGH
    } else {
        style & !CLICK_THROUGH
    }
}

fn set_click_through_raw(hwnd: Hwnd, click_through: bool) {
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let next = chip_ex_style(style, click_through);
        if next != style {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
        }
    }
}

/// Show the chip above other windows without taking the keyboard away from
/// the page the person is looking at. A later click on the chip still focuses it.
/// The redraw is there because WebView2 can leave a transparent chip black
/// until the next pointer move.
pub(super) fn present_status_chip(window: &tauri::WebviewWindow) -> bool {
    raw(window).is_some_and(present_raw)
}

/// Take the chip off screen. Without this, an opened card that closes while
/// idle (hide-when-idle is the default) stays on screen at full card size.
pub(super) fn hide_status_chip(window: &tauri::WebviewWindow) {
    if !window.is_visible().unwrap_or(true) {
        return;
    }
    if let Some(hwnd) = raw(window) {
        hide_raw(hwnd);
    }
    // Only matters when `present_island` fell back to tao's `show()`.
    let _ = window.hide();
    // Shrink while off screen. Opening the card again then always resizes the
    // page, and that resize makes the page read the current view.
    let _ = window.set_size(LogicalSize::new(CHIP_WIDTH, CHIP_HEIGHT));
}

pub(super) fn set_status_chip_click_through(window: &tauri::WebviewWindow, click_through: bool) {
    if let Some(hwnd) = raw(window) {
        set_click_through_raw(hwnd, click_through);
    }
}

/// Keep the chips `show_island` placed on top. A chip left over from a
/// removed screen has no placement and stays hidden.
pub(super) fn raise_status_chips(app: &AppHandle) {
    for window in island_windows(app) {
        let placed = app
            .state::<IslandHost>()
            .lock()
            .placed
            .contains_key(window.label());
        if placed {
            present_island(&window);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[link(name = "user32")]
    extern "system" {
        fn CreateWindowExW(
            ex_style: u32,
            class: *const u16,
            name: *const u16,
            style: u32,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            parent: Hwnd,
            menu: Hwnd,
            instance: Hwnd,
            param: *mut c_void,
        ) -> Hwnd;
        fn DestroyWindow(hwnd: Hwnd) -> i32;
    }

    #[test]
    fn a_natively_shown_chip_really_hides() {
        const WS_POPUP: u32 = 0x8000_0000;
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let null = std::ptr::null_mut();
        unsafe {
            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                0,
                0,
                156,
                28,
                null,
                null,
                null,
                null,
            );
            assert!(!hwnd.is_null());
            assert!(present_raw(hwnd));
            assert_ne!(IsWindowVisible(hwnd), 0);

            set_click_through_raw(hwnd, true);
            assert_eq!(
                GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & CLICK_THROUGH,
                CLICK_THROUGH
            );
            assert_ne!(IsWindowVisible(hwnd), 0, "click-through keeps it shown");
            set_click_through_raw(hwnd, false);
            assert_eq!(GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & CLICK_THROUGH, 0);
            assert_ne!(IsWindowVisible(hwnd), 0);

            hide_raw(hwnd);
            assert_eq!(IsWindowVisible(hwnd), 0);
            assert!(present_raw(hwnd));
            assert_ne!(IsWindowVisible(hwnd), 0);
            DestroyWindow(hwnd);
        }
    }
}
