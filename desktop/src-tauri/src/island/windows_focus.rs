//! Outside clicks and keyboard hand-back for the Windows status chip.
//!
//! A question opens the card without taking the keyboard, so the page never
//! sees a blur or a key press. One watcher thread covers that case.

use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::{mpsc, OnceLock};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, EnumChildWindows, GetAncestor, GetClassNameW, GetForegroundWindow, GetMessageW,
    GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible,
    PostThreadMessageW, SetForegroundWindow, SetTimer, SetWindowsHookExW, UnhookWindowsHookEx,
    WindowFromPoint, GA_ROOT, GA_ROOTOWNER, HHOOK, MSG, MSLLHOOKSTRUCT, WH_MOUSE_LL, WM_APP,
    WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_RBUTTONDOWN, WM_TIMER,
};

use super::*;

const TICK_MS: u32 = 30;
/// Give the clicked window time to take the keyboard before handing it back.
const OUTSIDE_SETTLE: Duration = Duration::from_millis(200);

static CARDS: Mutex<Vec<isize>> = Mutex::new(Vec::new());
static PICKERS: Mutex<Vec<isize>> = Mutex::new(Vec::new());
static SETTLING: AtomicBool = AtomicBool::new(false);
/// The window that had the keyboard before the card took it.
static PREVIOUS: AtomicIsize = AtomicIsize::new(0);
static OPEN: AtomicBool = AtomicBool::new(false);
static HAD_FOCUS: AtomicBool = AtomicBool::new(false);
static HOOK_THREAD: AtomicU32 = AtomicU32::new(0);
/// A click position, or `None` when the keyboard left or Esc was pressed.
static CLICKS: OnceLock<mpsc::Sender<Option<(i32, i32)>>> = OnceLock::new();

fn hwnd(raw: isize) -> HWND {
    HWND(raw as *mut std::ffi::c_void)
}

fn cards() -> Vec<isize> {
    CARDS.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn foreground() -> isize {
    unsafe { GetForegroundWindow().0 as isize }
}

fn pid_of(raw: isize) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd(raw), Some(&mut pid)) };
    pid
}

fn class_of(raw: isize) -> String {
    let mut buf = [0u16; 96];
    let len = unsafe { GetClassNameW(hwnd(raw), &mut buf) }.max(0) as usize;
    String::from_utf16_lossy(&buf[..len])
}

fn usable(raw: isize) -> bool {
    raw != 0
        && unsafe {
            IsWindow(hwnd(raw)).as_bool()
                && IsWindowVisible(hwnd(raw)).as_bool()
                && !IsIconic(hwnd(raw)).as_bool()
        }
}

/// Remember where the keyboard was. The screenshot picker only passes through.
fn note_foreground(cards: &[isize]) -> isize {
    let now = foreground();
    if now != 0 && !cards.contains(&now) && !crate::commands::is_region_capture_open() {
        let pickers = PICKERS.lock().unwrap_or_else(|e| e.into_inner());
        if !pickers.contains(&now) {
            PREVIOUS.store(now, Ordering::SeqCst);
        }
    }
    now
}

fn give_back() {
    let now = foreground();
    if !cards().contains(&now) {
        return;
    }
    let previous = PREVIOUS.load(Ordering::SeqCst);
    if usable(previous) {
        unsafe {
            let _ = SetForegroundWindow(hwnd(previous));
        }
    }
}

/// The conversation is about to take the keyboard itself.
pub(super) fn forget_previous_focus() {
    PREVIOUS.store(0, Ordering::SeqCst);
}

pub(super) fn remember_focus() {
    note_foreground(&cards());
}

/// Called before the window changes, so hiding it cannot lose the hand-back.
pub(super) fn before_chip_change(app: &AppHandle, chrome: Chrome, hud_active: bool) {
    let (mut list, mut pickers) = (Vec::new(), Vec::new());
    for (label, window) in app.webview_windows() {
        let Ok(handle) = window.hwnd() else { continue };
        if is_island_label(&label) {
            list.push(handle.0 as isize);
        } else if label.starts_with("screenshot-") {
            pickers.push(handle.0 as isize);
        }
    }
    *CARDS.lock().unwrap_or_else(|e| e.into_inner()) = list.clone();
    if !pickers.is_empty() {
        *PICKERS.lock().unwrap_or_else(|e| e.into_inner()) = pickers;
    }
    let open = chrome == Chrome::Peek && !hud_active;
    let was_open = OPEN.swap(open, Ordering::SeqCst);
    if was_open != open {
        HAD_FOCUS.store(false, Ordering::SeqCst);
        let thread = HOOK_THREAD.load(Ordering::SeqCst);
        if thread != 0 {
            unsafe {
                let _ = PostThreadMessageW(thread, WM_APP, WPARAM(0), LPARAM(0));
            }
        }
    }
    if !open && !SETTLING.load(Ordering::SeqCst) && !crate::commands::is_region_capture_open() {
        give_back();
    }
    note_foreground(&list);
    watch(app);
}

fn inside(raw: isize, x: i32, y: i32) -> bool {
    let mut rect = RECT::default();
    unsafe {
        IsWindowVisible(hwnd(raw)).as_bool()
            && GetWindowRect(hwnd(raw), &mut rect).is_ok()
            && x >= rect.left
            && x < rect.right
            && y >= rect.top
            && y < rect.bottom
    }
}

unsafe extern "system" fn collect_pid(
    child: HWND,
    out: LPARAM,
) -> windows::Win32::Foundation::BOOL {
    let pids = &mut *(out.0 as *mut Vec<u32>);
    let pid = pid_of(child.0 as isize);
    if pid != std::process::id() && !pids.contains(&pid) {
        pids.push(pid);
    }
    true.into()
}

/// Menus and input-method candidate lists hang outside the card but belong to it.
fn is_card_popup(cards: &[isize], x: i32, y: i32) -> bool {
    let hit = unsafe { GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT).0 as isize };
    if hit == 0 {
        return false;
    }
    let owner = unsafe { GetAncestor(hwnd(hit), GA_ROOTOWNER).0 as isize };
    if cards.contains(&owner) {
        return true;
    }
    if !cards.contains(&foreground()) {
        return false;
    }
    if matches!(
        class_of(hit).as_str(),
        "#32768" | "IME" | "MSCTFIME UI" | "Windows.UI.Core.CoreWindow"
    ) {
        return true;
    }
    let mut pids: Vec<u32> = Vec::new();
    for card in cards {
        unsafe {
            let _ = EnumChildWindows(
                hwnd(*card),
                Some(collect_pid),
                LPARAM(&mut pids as *mut Vec<u32> as isize),
            );
        }
    }
    pids.contains(&pid_of(hit))
}

fn fold_from_outside(app: &AppHandle) {
    if !OPEN.load(Ordering::SeqCst) {
        return;
    }
    let host = app.state::<IslandHost>();
    let mut guard = host.lock();
    if !guard.last_view.expanded || guard.last_view.computer_hud || guard.voice_peek {
        return;
    }
    fold_card(&mut guard);
    drop(guard);
    SETTLING.store(true, Ordering::SeqCst);
    schedule_apply(app);
    std::thread::sleep(OUTSIDE_SETTLE);
    SETTLING.store(false, Ordering::SeqCst);
    schedule_apply(app);
}

fn post(event: Option<(i32, i32)>) {
    if let Some(tx) = CLICKS.get() {
        let _ = tx.send(event);
    }
}

unsafe extern "system" fn on_mouse(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let message = wparam.0 as u32;
    if code >= 0 && matches!(message, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN) {
        let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
        post(Some((info.pt.x, info.pt.y)));
    }
    CallNextHookEx(None, code, wparam, lparam)
}

/// The hook lives on its own thread and only while a card is open, so it
/// never slows the pointer the rest of the time.
fn run_hook() {
    let mut hook: Option<HHOOK> = None;
    let mut esc_was_down = true;
    let mut msg = MSG::default();
    unsafe {
        HOOK_THREAD.store(GetCurrentThreadId(), Ordering::SeqCst);
        SetTimer(None, 0, TICK_MS, None);
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if msg.message != WM_TIMER && msg.message != WM_APP {
                continue;
            }
            let open = OPEN.load(Ordering::SeqCst);
            match (open, hook) {
                (true, None) => {
                    hook = SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), None, 0).ok();
                    esc_was_down = true;
                }
                (false, Some(old)) => {
                    let _ = UnhookWindowsHookEx(old);
                    hook = None;
                }
                _ => {}
            }
            let list = cards();
            let now = note_foreground(&list);
            if !open {
                continue;
            }
            let esc_state = GetAsyncKeyState(VK_ESCAPE.0 as i32) as u16;
            let esc_down = esc_state & 0x8000 != 0;
            let esc = !esc_was_down && esc_state & 0x8001 != 0;
            esc_was_down = esc_down;
            if list.contains(&now) {
                // The page handles Esc itself while it has the keyboard.
                HAD_FOCUS.store(true, Ordering::SeqCst);
            } else if (now != 0 && HAD_FOCUS.swap(false, Ordering::SeqCst)) || esc {
                post(None);
            }
        }
    }
}

fn watch(app: &AppHandle) {
    let (tx, rx) = mpsc::channel();
    if CLICKS.set(tx).is_err() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("island-hook".into())
        .spawn(run_hook);
    let app = app.clone();
    let _ = std::thread::Builder::new()
        .name("island-clicks".into())
        .spawn(move || {
            for event in rx {
                if !OPEN.load(Ordering::SeqCst) {
                    continue;
                }
                if let Some((x, y)) = event {
                    let list = cards();
                    if list.iter().any(|card| inside(*card, x, y)) || is_card_popup(&list, x, y) {
                        continue;
                    }
                }
                fold_from_outside(&app);
            }
        });
}
