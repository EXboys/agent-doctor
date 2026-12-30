//! Clicks, typing, and screenshots on Windows.
//!
//! Tool names, argument checks and reply shapes live in
//! [`crate::common`]; this file is the Windows way of doing them.
//!
//! The desktop app listens on [`agent_doctor_core::COMPUTER_HAND_PIPE`]. The computer
//! tool sends one JSON line and reads one JSON line back. The reply stays in the
//! pipe until that tool closes it. Disconnecting sooner throws the reply away, and
//! the tool hears "管道的另一端上无任何进程". An app opened as administrator sits
//! above this process, so clicks to it are refused.

use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

use crate::common as proto;
use windows::core::{IUnknown, BSTR, HSTRING, PWSTR};
use windows::Win32::Foundation::{CloseHandle, BOOL, HANDLE, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject,
    EnumDisplayMonitors, GetDC, GetDIBits, GetMonitorInfoW, GetWindowDC, MonitorFromPoint,
    MonitorFromWindow, ReleaseDC, ScreenToClient, SelectObject, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    MONITOR_DEFAULTTOPRIMARY, SRCCOPY,
};
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::Storage::FileSystem::{
    ReadFile, WriteFile, FILE_FLAGS_AND_ATTRIBUTES, PIPE_ACCESS_DUPLEX,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PeekNamedPipe, PIPE_TYPE_BYTE,
    PIPE_UNLIMITED_INSTANCES,
};
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentProcess, GetCurrentThreadId, OpenProcess, OpenProcessToken,
    QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationInvokePattern,
    IUIAutomationSelectionItemPattern, IUIAutomationTreeWalker, IUIAutomationValuePattern,
    UIA_ButtonControlTypeId, UIA_CheckBoxControlTypeId, UIA_ComboBoxControlTypeId,
    UIA_DataItemControlTypeId, UIA_DocumentControlTypeId, UIA_EditControlTypeId,
    UIA_HyperlinkControlTypeId, UIA_InvokePatternId, UIA_ListItemControlTypeId,
    UIA_MenuBarControlTypeId, UIA_MenuControlTypeId, UIA_MenuItemControlTypeId,
    UIA_RadioButtonControlTypeId, UIA_SelectionItemPatternId, UIA_TabItemControlTypeId,
    UIA_TextControlTypeId, UIA_TreeItemControlTypeId, UIA_ValuePatternId,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
    KEYBD_EVENT_FLAGS, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC,
    MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE,
    MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEINPUT, MOUSE_EVENT_FLAGS, VIRTUAL_KEY,
    VK_CONTROL, VK_LWIN, VK_MENU, VK_SHIFT,
};
use windows::Win32::UI::Shell::{
    ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetForegroundWindow, GetSystemMetrics, GetWindowRect, GetWindowThreadProcessId,
    IsIconic, IsWindowVisible, PostMessageW, RealChildWindowFromPoint, SendMessageTimeoutW,
    SetForegroundWindow, ShowWindow, WindowFromPoint, SEND_MESSAGE_TIMEOUT_FLAGS, SMTO_ABORTIFHUNG,
    SMTO_ERRORONEXIT, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
    SW_RESTORE, SW_SHOWNOACTIVATE, SW_SHOWNORMAL, WM_GETTEXT, WM_LBUTTONDOWN, WM_LBUTTONUP,
};

use crate::geom::{
    absolute_axis, control_line, crop_pixels, parse_key, pixel_of, point_inside, point_of,
    scale_of, window_has_control, window_has_field, KeyPress,
};

const ADMIN_BLOCK: &str = "这个软件是用管理员打开的，点不了。用普通方式打开它再试。";
const CONTROLS_MISSING: &str = "控件名单没有读到。按图上的位置点。\n";
const PW_RENDERFULLCONTENT: u32 = 2;

#[link(name = "user32")]
extern "system" {
    fn PrintWindow(hwnd: HWND, hdc_blt: HDC, n_flags: u32) -> BOOL;
}

static LAST_SCREEN: Mutex<Option<Desktop>> = Mutex::new(None);

pub fn spawn() {
    crate::watch::register_capture(capture_watch_frame);
    proto::spawn(serve);
}

fn serve() -> Result<()> {
    let name = HSTRING::from(agent_doctor_core::COMPUTER_HAND_PIPE);
    loop {
        let pipe = unsafe {
            CreateNamedPipeW(
                &name,
                FILE_FLAGS_AND_ATTRIBUTES(PIPE_ACCESS_DUPLEX.0),
                // Do not set PIPE_REJECT_REMOTE_CLIENTS. On some Windows PCs the
                // tool is treated as a remote client, and then the pipe is hidden:
                // the tool hears "系统找不到指定的文件".
                PIPE_TYPE_BYTE,
                PIPE_UNLIMITED_INSTANCES,
                64 * 1024,
                64 * 1024,
                0,
                None,
            )
        };
        if pipe.is_invalid() {
            thread::sleep(Duration::from_secs(1));
            continue;
        }
        let connected = unsafe { ConnectNamedPipe(pipe, None) };
        if let Err(err) = connected {
            if (err.code().0 as u32 & 0xFFFF) != 535 {
                unsafe {
                    let _ = CloseHandle(pipe);
                }
                thread::sleep(Duration::from_millis(200));
                continue;
            }
        }
        // Answer on another thread. A slow open must not stop the next listen,
        // or the following screenshot reports that the computer is not connected.
        let raw = pipe.0 as usize;
        let started = thread::Builder::new()
            .name("computer-hand-job".into())
            .spawn(move || answer_pipe(HANDLE(raw as *mut core::ffi::c_void)));
        if started.is_err() {
            unsafe {
                let _ = DisconnectNamedPipe(pipe);
                let _ = CloseHandle(pipe);
            }
        }
    }
}

fn answer_pipe(pipe: HANDLE) {
    let _com = ComInit::new();
    let reply =
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match read_line(pipe) {
            Ok(line) => proto::envelope(proto::handle_line(&WinHand, &line)),
            Err(err) => proto::envelope(Err(err)),
        })) {
            Ok(reply) => reply,
            Err(_) => json!({ "ok": false, "error": "看屏幕这一步中断了。请再试一次。" }),
        };
    let body = format!("{reply}\n");
    // DisconnectNamedPipe discards bytes still sitting in the pipe. Wait
    // until the tool has closed its end. It does that only after reading.
    if let Err(err) = write_pipe(pipe, body.as_bytes()) {
        eprintln!("computer hand reply was not written: {err:#}");
    } else if let Err(err) = wait_until_tool_closes(pipe) {
        eprintln!("computer hand reply was not read: {err:#}");
    }
    unsafe {
        let _ = DisconnectNamedPipe(pipe);
        let _ = CloseHandle(pipe);
    }
}

fn write_pipe(pipe: HANDLE, bytes: &[u8]) -> Result<()> {
    let mut offset = 0;
    while offset < bytes.len() {
        let mut written = 0u32;
        unsafe { WriteFile(pipe, Some(&bytes[offset..]), Some(&mut written), None) }
            .context("could not answer the computer tool")?;
        if written == 0 {
            bail!("could not answer the computer tool");
        }
        offset += written as usize;
    }
    Ok(())
}

fn wait_until_tool_closes(pipe: HANDLE) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut buf = [0u8; 32];
    loop {
        let mut available = 0u32;
        match unsafe { PeekNamedPipe(pipe, None, 0, None, Some(&mut available), None) } {
            Ok(()) => {
                if available > 0 {
                    let mut read = 0u32;
                    unsafe { ReadFile(pipe, Some(&mut buf), Some(&mut read), None) }
                        .context("could not finish the computer reply")?;
                    return Ok(());
                }
                if Instant::now() >= deadline {
                    bail!("computer tool left the reply unread");
                }
                thread::sleep(Duration::from_millis(15));
            }
            Err(err) => {
                // The tool closed this end. 109 broken pipe, 232 no data,
                // 233 not connected — the same 0x800700E9 the tool used to see
                // when we disconnected first.
                let code = err.code().0 as u32 & 0xFFFF;
                if matches!(code, 109 | 232 | 233) {
                    return Ok(());
                }
                return Err(err).context("could not finish the computer reply");
            }
        }
    }
}

struct ComInit {
    uninit: bool,
}

impl ComInit {
    fn new() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        Self { uninit: hr.0 == 0 }
    }
}

impl Drop for ComInit {
    fn drop(&mut self) {
        if self.uninit {
            unsafe { CoUninitialize() };
        }
    }
}

fn read_line(pipe: HANDLE) -> Result<String> {
    let mut line = Vec::new();
    let mut buf = [0u8; 4096];
    while !line.contains(&b'\n') && line.len() < 256 * 1024 {
        let mut read = 0u32;
        unsafe { ReadFile(pipe, Some(&mut buf), Some(&mut read), None) }
            .context("could not read the computer request")?;
        if read == 0 {
            break;
        }
        line.extend_from_slice(&buf[..read as usize]);
    }
    let text = String::from_utf8_lossy(&line);
    let text = text.trim();
    if text.is_empty() {
        bail!("empty computer request");
    }
    Ok(text.to_string())
}

struct WinHand;

impl proto::Hand for WinHand {
    fn cua_open(&self, args: &Value) -> Option<Value> {
        let name = args.get("app").and_then(Value::as_str).unwrap_or("").trim();
        if name.is_empty()
            || agent_doctor_core::computer_prefs::effective_computer_mode()
                == agent_doctor_core::computer_prefs::ComputerMode::Background
            || !crate::contrl::cua::launch(None, name)
        {
            return None;
        }
        Some(json!({ "opened": name }))
    }

    fn click_at(&self, x: f64, y: f64) -> Result<bool> {
        click_at(x, y)
    }

    fn click_cursor(&self) -> Result<()> {
        send_input(0, 0, 0, MOUSEEVENTF_LEFTDOWN)?;
        std::thread::sleep(std::time::Duration::from_millis(50));
        send_input(0, 0, 0, MOUSEEVENTF_LEFTUP)?;
        Ok(())
    }

    fn press_key(&self, key: &str) -> Result<()> {
        press_key(key)
    }

    fn scroll_view(&self, args: &Value) -> Result<Value> {
        scroll_view(args)
    }

    fn drag_view(&self, args: &Value) -> Result<Value> {
        drag_view(args)
    }

    fn type_text(&self, text: &str) -> Result<()> {
        type_text(text)
    }

    fn menu_text(&self) -> Result<String> {
        menu_text()
    }

    fn app_names(&self) -> Result<Vec<String>> {
        app_names()
    }

    fn open_named(&self, app: &str) -> Result<Value> {
        open_named(app)
    }

    fn list_windows(&self, app: &str) -> Result<Value> {
        list_named_windows(app)
    }

    fn window_state(&self, app: &str) -> Result<Value> {
        window_controls(app)
    }

    fn click_label(&self, app: &str, label: &str) -> Result<Value> {
        click_label(app, label)
    }

    fn set_label(&self, app: &str, label: &str, text: &str) -> Result<Value> {
        set_labeled(app, label, text)
    }

    fn click_menu(&self, app: &str, names: Vec<String>) -> Result<Value> {
        click_menu(app, names)
    }

    fn look(&self, app: &str) -> Result<Value> {
        look_with_options(app, false, 0)
    }

    fn look_with_options(
        &self,
        app: &str,
        after_action: bool,
        wait_change_ms: u64,
    ) -> Result<Value> {
        look_with_options(app, after_action, wait_change_ms)
    }

    fn zoom(&self, args: &Value) -> Result<Value> {
        screen_zoom(args)
    }

    fn picture_origin(&self) -> (f64, f64) {
        picture_origin()
    }

    fn ui_snapshot(&self) -> proto::UiSnapshot {
        front_ui_snapshot()
    }
}

fn front_ui_snapshot() -> proto::UiSnapshot {
    let mut snap = proto::UiSnapshot {
        clipboard_change_count: unsafe {
            windows::Win32::System::DataExchange::GetClipboardSequenceNumber() as i64
        },
        ..Default::default()
    };
    let Some(hwnd) = window_for("") else {
        return snap;
    };
    let privacy = agent_doctor_core::computer_prefs::load_computer_privacy();
    let app_name = process_name(hwnd).unwrap_or_default();
    if !app_name.is_empty() && privacy.is_app_excluded(&app_name) {
        return proto::UiSnapshot::default();
    }
    snap.front_app = app_name.chars().take(60).collect();
    snap.window_title = window_title(hwnd).chars().take(80).collect();
    if let Ok(ui) = automation() {
        if let Ok(focused) = unsafe { ui.GetFocusedElement() } {
            if is_password_element(&focused) {
                snap.focused_role = "password_field".to_string();
            } else {
                let kind = control_type(&focused);
                if let Some(role) = control_role(kind) {
                    snap.focused_role = role.to_string();
                }
                if let Some(label) = element_name(&focused) {
                    snap.focused_label = label
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                        .chars()
                        .take(60)
                        .collect();
                }
            }
        }
    }
    snap
}

#[derive(Clone)]
struct Desktop {
    origin_x: i32,
    origin_y: i32,
    width: i32,
    height: i32,
    scale: f64,
}

/// Every monitor for the chat screenshot picker, one overlay window each.
pub fn capture_screen_displays() -> Vec<proto::DisplayBox> {
    let mut desks: Vec<Desktop> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            HDC::default(),
            None,
            Some(collect_desks),
            LPARAM(&mut desks as *mut Vec<Desktop> as isize),
        );
    }
    desks
        .into_iter()
        .map(|desk| {
            let scale = if desk.scale > 0.0 { desk.scale } else { 1.0 };
            proto::DisplayBox {
                id: 0,
                origin_x: desk.origin_x as f64,
                origin_y: desk.origin_y as f64,
                width: desk.width as f64,
                height: desk.height as f64,
                place_x: desk.origin_x as f64 / scale,
                place_y: desk.origin_y as f64 / scale,
                scale,
            }
        })
        .collect()
}

/// Grab one region off the live monitor for the chat screenshot picker. The
/// rect arrives in logical points from the picker and is scaled to the
/// monitor's virtual-screen pixels.
pub fn capture_screen_region(
    display: proto::DisplayBox,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> Result<String, String> {
    let scale = if display.scale > 0.0 {
        display.scale
    } else {
        1.0
    };
    let desk = Desktop {
        origin_x: (display.origin_x + x * scale).round() as i32,
        origin_y: (display.origin_y + y * scale).round() as i32,
        width: (width * scale).round().max(1.0) as i32,
        height: (height * scale).round().max(1.0) as i32,
        scale,
    };
    let shot = capture_png_with_scale(&desk, false).map_err(|err| err.to_string())?;
    Ok(shot.path)
}

unsafe extern "system" fn collect_desks(
    monitor: windows::Win32::Graphics::Gdi::HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    if let Some(desk) = monitor_desk(monitor) {
        let desks = lparam.0 as *mut Vec<Desktop>;
        if !desks.is_null() {
            (*desks).push(desk);
        }
    }
    BOOL(1)
}

fn capture_watch_frame(app: &str) -> Option<crate::watch::RawWatchCapture> {
    let privacy = agent_doctor_core::computer_prefs::load_computer_privacy();
    let want = app.trim();
    if !want.is_empty() && privacy.is_app_excluded(want) {
        return None;
    }
    let hwnd = if !want.is_empty() {
        window_for(want)
    } else {
        window_for("")
    };
    if let Some(h) = hwnd {
        if let Some(name) = process_name(h) {
            if privacy.is_app_excluded(&name) {
                return None;
            }
        }
    }
    let desk = hwnd.and_then(window_desk).unwrap_or_else(fallback_desktop);
    let shot = hwnd
        .and_then(capture_app_window)
        .or_else(|| capture_png(&desk).ok())?;
    let fingerprint = proto::shot_fingerprint(&shot.path)?;
    Some(crate::watch::RawWatchCapture {
        placed: proto::PlacedShot {
            shot,
            origin: (desk.origin_x as f64, desk.origin_y as f64),
            size: (desk.width as f64, desk.height as f64),
        },
        fingerprint,
    })
}

fn merge_win_ocr_controls(body: &str, shot: &proto::Shot) -> String {
    let mut ax_count = 0usize;
    let mut existing = Vec::new();
    for line in body.lines() {
        let mut parts = line.split('\t');
        let role = parts.next().unwrap_or("").trim();
        if !matches!(role, "button" | "text field" | "text" | "row" | "ocr") {
            continue;
        }
        ax_count += 1;
        let label = parts.next().unwrap_or("").trim().to_ascii_lowercase();
        let x: f64 = parts
            .next()
            .unwrap_or("")
            .trim()
            .parse()
            .unwrap_or(f64::NAN);
        let y: f64 = parts
            .next()
            .unwrap_or("")
            .trim()
            .parse()
            .unwrap_or(f64::NAN);
        if !label.is_empty() && x.is_finite() && y.is_finite() {
            existing.push((label, x, y));
        }
    }
    if ax_count >= 30 {
        return body.to_string();
    }
    let boxes = agent_doctor_ocr::recognize_boxes(std::path::Path::new(&shot.path));
    if boxes.is_empty() {
        return body.to_string();
    }
    let w = shot.points.0.max(1) as f64;
    let h = shot.points.1.max(1) as f64;
    let mut merged = body.to_string();
    if !merged.is_empty() && !merged.ends_with('\n') {
        merged.push('\n');
    }
    let mut added = 0usize;
    for item in boxes {
        if added >= 80 || item.confidence < 0.30 {
            continue;
        }
        let label = item.text.split_whitespace().collect::<Vec<_>>().join(" ");
        if label.is_empty() {
            continue;
        }
        let cx = (item.x + item.width * 0.5) * w;
        let cy = (item.y + item.height * 0.5) * h;
        let norm = label.to_ascii_lowercase();
        let dup = existing.iter().any(|(ex_l, ex_x, ex_y)| {
            let d = ((cx - ex_x).powi(2) + (cy - ex_y).powi(2)).sqrt();
            d <= 18.0 || (d <= 48.0 && *ex_l == norm)
        });
        if dup {
            continue;
        }
        merged.push_str(&format!(
            "ocr\t{label}\t{}\t{}\n",
            cx.round() as i64,
            cy.round() as i64
        ));
        added += 1;
    }
    merged
}

fn look_with_options(app: &str, after_action: bool, wait_change_ms: u64) -> Result<Value> {
    let want = app.trim();
    crate::watch::touch(want);
    proto::maybe_cleanup_stale_shots();
    let handed = if wait_change_ms > 0 {
        let since = crate::watch::current_seq();
        crate::watch::wait_for_change_meta(
            want,
            since,
            std::time::Duration::from_millis(wait_change_ms.min(8_000)),
        )
    } else if after_action {
        let since =
            crate::watch::take_action_since_seq(want).unwrap_or_else(crate::watch::current_seq);
        crate::watch::wait_for_change_meta(want, since, std::time::Duration::from_millis(450))
            .or_else(|| crate::watch::fresh_frame_meta(want, std::time::Duration::from_millis(450)))
    } else {
        crate::watch::fresh_frame_meta(want, std::time::Duration::from_millis(450))
    };
    let watch_meta = handed.as_ref().map(|frame| {
        (
            frame.seq,
            frame
                .captured_at
                .elapsed()
                .as_millis()
                .min(u64::MAX as u128) as u64,
        )
    });
    let (mut value, diff) = screen_look(want, handed, after_action)?;
    if let Some((seq, age_ms)) = watch_meta {
        if let Some(obj) = value.as_object_mut() {
            obj.insert("from_watcher".into(), json!(true));
            obj.insert("frame_seq".into(), json!(seq));
            obj.insert("captured_ms_ago".into(), json!(age_ms));
        }
    }
    if let Some(diff) = diff {
        if diff.is_unchanged() && after_action {
            if let Some(obj) = value.as_object_mut() {
                obj.remove("image");
                obj.insert("unchanged".into(), json!(true));
                if let Some(text) = obj.get("text").and_then(Value::as_str) {
                    obj.insert(
                        "text".into(),
                        json!(format!(
                            "{text}\nScreen diff: unchanged since last snapshot."
                        )),
                    );
                }
            }
        }
    }
    Ok(value)
}

/// A `screen_look` reply and how its picture differs from the previous look.
type LookResult = (Value, Option<crate::watch::DiffSummary>);

fn screen_look(
    app: &str,
    handed: Option<crate::watch::HandedFrame>,
    after_action: bool,
) -> Result<LookResult> {
    let privacy = agent_doctor_core::computer_prefs::load_computer_privacy();
    let want = app.trim();
    if !want.is_empty() && privacy.is_app_excluded(want) {
        bail!("「{want}」在隐私保护名单里，不会读取或截图。");
    }
    let hwnd = window_for(app);
    if !want.is_empty() && privacy.strict_single_app && hwnd.is_none() {
        bail!("找不到「{want}」的窗口，隐私单应用模式下不会截取整个屏幕。");
    }
    if let Some(h) = hwnd {
        if let Some(proc_name) = process_name(h) {
            if privacy.is_app_excluded(&proc_name) {
                bail!("「{proc_name}」在隐私保护名单里，不会读取或截图。");
            }
        }
    }
    if background_mode() {
        return look_app_window(want, hwnd);
    }
    let mut desk = hwnd.map(monitor_of).unwrap_or_else(primary_monitor);
    let (mut shot, precomputed_fp) = match handed {
        Some(frame) if !privacy.has_any_exclusion() => (frame.placed.shot, Some(frame.fingerprint)),
        _ => (capture_png(&desk)?, None),
    };
    if privacy.has_any_exclusion() {
        mask_excluded_windows(&shot, &desk, &privacy)?;
    }
    let mut body = String::new();
    let mut cropped = false;
    if let Some(hwnd) = hwnd {
        if confirmed_elevated(hwnd) {
            body.push_str(ADMIN_BLOCK);
            body.push('\n');
        } else if let Some(controls) = read_controls(hwnd, &desk) {
            body = controls;
        } else {
            body = CONTROLS_MISSING.to_string();
        }
        if !window_has_control(&body) {
            if let Some(frame) = window_frame(hwnd) {
                if let Some((next_desk, next_shot)) = crop_to_window(&shot, &desk, frame) {
                    desk = next_desk;
                    shot = next_shot;
                    cropped = true;
                }
            }
        }
    } else {
        body = CONTROLS_MISSING.to_string();
    }
    proto::remember_field(window_has_field(&body));
    let fp = if cropped {
        proto::shot_fingerprint(&shot.path)
    } else {
        precomputed_fp.or_else(|| proto::shot_fingerprint(&shot.path))
    };
    let diff = fp.and_then(proto::record_look_print);
    let skip_ocr = after_action && diff.as_ref().is_some_and(|d| d.is_unchanged());
    *LAST_SCREEN.lock().unwrap_or_else(|err| err.into_inner()) = Some(desk);
    let mut body = format!("{}{}", window_header(hwnd), body);
    if !skip_ocr {
        body = merge_win_ocr_controls(&body, &shot);
        body = crate::grounder::merge_grounded_icons(
            &body,
            std::path::Path::new(&shot.path),
            shot.points,
        );
    }
    let hint_app = if !want.is_empty() {
        want.to_string()
    } else {
        hwnd.and_then(process_name).unwrap_or_default()
    };
    if let Some(hint) = crate::app_hints::format_prompt_hint(&hint_app) {
        if !body.is_empty() && !body.ends_with('\n') {
            body.push('\n');
        }
        body.push_str(&hint);
    }
    let text = proto::look_text(&shot, cropped, &body);
    Ok((proto::look_value(text, &shot), diff))
}

/// Background look stays on that app's own window, even when another window covers it.
fn look_app_window(want: &str, hwnd: Option<HWND>) -> Result<LookResult> {
    let hwnd = match hwnd {
        Some(hwnd) => hwnd,
        None if !want.is_empty() => bail!("没有看到「{want}」的窗口。"),
        None => bail!("没有看到窗口。"),
    };
    reveal_window_in_background(hwnd);
    let desk = window_desk(hwnd).context("没有看到窗口。")?;
    let shot = capture_app_window(hwnd).context("没有看到窗口。")?;
    let mut body = String::new();
    if confirmed_elevated(hwnd) {
        body.push_str(ADMIN_BLOCK);
        body.push('\n');
    } else if let Some(controls) = read_controls(hwnd, &desk) {
        body = controls;
    } else {
        body = CONTROLS_MISSING.to_string();
    }
    proto::remember_field(window_has_field(&body));
    let diff = proto::shot_fingerprint(&shot.path).and_then(proto::record_look_print);
    *LAST_SCREEN.lock().unwrap_or_else(|err| err.into_inner()) = Some(desk);
    let mut body = format!("{}{}", window_header(Some(hwnd)), body);
    let hint_app = if !want.is_empty() {
        want.to_string()
    } else {
        process_name(hwnd).unwrap_or_default()
    };
    if let Some(hint) = crate::app_hints::format_prompt_hint(&hint_app) {
        if !body.is_empty() && !body.ends_with('\n') {
            body.push('\n');
        }
        body.push_str(&hint);
    }
    let text = proto::look_text(&shot, true, &body);
    Ok((proto::look_value(text, &shot), diff))
}

fn screen_zoom(args: &Value) -> Result<Value> {
    let privacy = agent_doctor_core::computer_prefs::load_computer_privacy();
    if let Some(hwnd) = window_for("") {
        if let Some(proc_name) = process_name(hwnd) {
            if privacy.is_app_excluded(&proc_name) {
                bail!("当前前台是「{proc_name}」（隐私保护名单内），不会读取或截图。");
            }
        }
    }
    let x = args
        .get("x")
        .and_then(Value::as_f64)
        .ok_or_else(|| anyhow::anyhow!("请提供放大中心的 x 坐标。"))?;
    let y = args
        .get("y")
        .and_then(Value::as_f64)
        .ok_or_else(|| anyhow::anyhow!("请提供放大中心的 y 坐标。"))?;
    let crop_w = args
        .get("width")
        .and_then(Value::as_f64)
        .unwrap_or(360.0)
        .clamp(120.0, 900.0);
    let crop_h = args
        .get("height")
        .and_then(Value::as_f64)
        .unwrap_or(240.0)
        .clamp(90.0, 700.0);

    let base = saved_screen()?;
    let scale = if base.scale > 0.0 { base.scale } else { 1.0 };
    let base_pt_w = (base.width as f64 / scale).max(1.0);
    let base_pt_h = (base.height as f64 / scale).max(1.0);
    let w = crop_w.min(base_pt_w);
    let h = crop_h.min(base_pt_h);
    let offset_x = (x - w * 0.5).clamp(0.0, (base_pt_w - w).max(0.0));
    let offset_y = (y - h * 0.5).clamp(0.0, (base_pt_h - h).max(0.0));
    let zoom_desk = Desktop {
        origin_x: base.origin_x + (offset_x * scale).round() as i32,
        origin_y: base.origin_y + (offset_y * scale).round() as i32,
        width: (w * scale).round().max(1.0) as i32,
        height: (h * scale).round().max(1.0) as i32,
        scale,
    };
    let zoom_shot = capture_png_with_scale(&zoom_desk, false)?;
    if privacy.has_any_exclusion() {
        mask_excluded_windows(&zoom_shot, &zoom_desk, &privacy)?;
    }
    let boxes = agent_doctor_ocr::recognize_boxes(std::path::Path::new(&zoom_shot.path));
    let mut body = format!(
        "Zoomed crop around ({}, {}) offset=({}, {}) size {}x{} pt. Coordinates below are in the original snapshot space so you can click their @eN directly.\n",
        x.round() as i64,
        y.round() as i64,
        offset_x.round() as i64,
        offset_y.round() as i64,
        zoom_shot.points.0,
        zoom_shot.points.1
    );
    let zw = zoom_shot.points.0.max(1) as f64;
    let zh = zoom_shot.points.1.max(1) as f64;
    let mut added = 0usize;
    for item in boxes {
        if added >= 80 || item.confidence < 0.30 {
            continue;
        }
        let label = item.text.split_whitespace().collect::<Vec<_>>().join(" ");
        if label.is_empty() {
            continue;
        }
        let cx = offset_x + (item.x + item.width * 0.5) * zw;
        let cy = offset_y + (item.y + item.height * 0.5) * zh;
        body.push_str(&format!(
            "ocr\t{label}\t{}\t{}\n",
            cx.round() as i64,
            cy.round() as i64
        ));
        added += 1;
    }
    let offset = (offset_x, offset_y);
    let text = proto::look_text_with_offset(&zoom_shot, true, Some(offset), &body);
    Ok(proto::look_value_with_offset(
        text,
        &zoom_shot,
        Some(offset),
    ))
}

fn capture_png(desk: &Desktop) -> Result<proto::Shot> {
    capture_png_with_scale(desk, true)
}

fn capture_png_with_scale(desk: &Desktop, nominal_1x: bool) -> Result<proto::Shot> {
    let hdc = unsafe { GetDC(HWND::default()) };
    if hdc.is_invalid() {
        bail!("could not capture the screen");
    }
    let shot = (|| {
        if desk.width <= 0 || desk.height <= 0 {
            bail!("could not capture the screen");
        }
        let mem = unsafe { CreateCompatibleDC(hdc) };
        if mem.is_invalid() {
            bail!("could not capture the screen");
        }
        let bitmap = unsafe { CreateCompatibleBitmap(hdc, desk.width, desk.height) };
        if bitmap.is_invalid() {
            unsafe {
                let _ = DeleteDC(mem);
            }
            bail!("could not capture the screen");
        }
        let previous = unsafe { SelectObject(mem, HGDIOBJ::from(bitmap)) };
        let copied = unsafe {
            BitBlt(
                mem,
                0,
                0,
                desk.width,
                desk.height,
                hdc,
                desk.origin_x,
                desk.origin_y,
                SRCCOPY,
            )
        };
        if !previous.is_invalid() {
            unsafe { SelectObject(mem, previous) };
        }
        let pixels = if copied.is_ok() {
            read_bgra(hdc, bitmap, desk.width, desk.height)
        } else {
            None
        };
        unsafe {
            let _ = DeleteObject(HGDIOBJ::from(bitmap));
            let _ = DeleteDC(mem);
        }
        let Some(bgra) = pixels else {
            bail!("could not capture the screen");
        };
        shot_from_bgra(desk, bgra, nominal_1x)
    })();
    unsafe {
        ReleaseDC(HWND::default(), hdc);
    }
    shot
}

fn shot_from_bgra(desk: &Desktop, mut bgra: Vec<u8>, nominal_1x: bool) -> Result<proto::Shot> {
    for px in bgra.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    let path = std::path::PathBuf::from(proto::shot_file_path("screen"));
    let point_w = point_of(desk.origin_x + desk.width, desk.origin_x, desk.scale).max(1);
    let point_h = point_of(desk.origin_y + desk.height, desk.origin_y, desk.scale).max(1);

    // Match macOS `kCGWindowImageNominalResolution`: for Agent snapshots on
    // high-DPI Windows displays (150%/200%), downscale to 1x logical points
    // before PNG encoding (4x smaller & faster) while keeping manual region
    // captures at native DPI.
    if nominal_1x && desk.scale > 1.05 {
        if let Some(rgba) =
            image::RgbaImage::from_raw(desk.width as u32, desk.height as u32, bgra.clone())
        {
            let resized = image::imageops::resize(
                &rgba,
                point_w as u32,
                point_h as u32,
                image::imageops::FilterType::Triangle,
            );
            resized
                .save(&path)
                .context("could not capture the screen")?;
            return Ok(proto::Shot {
                path: path.display().to_string(),
                pixels: (point_w, point_h),
                points: (point_w, point_h),
                scale: 1.0,
            });
        }
    }

    image::save_buffer(
        &path,
        &bgra,
        desk.width as u32,
        desk.height as u32,
        image::ColorType::Rgba8,
    )
    .context("could not capture the screen")?;
    Ok(proto::Shot {
        path: path.display().to_string(),
        pixels: (desk.width as i64, desk.height as i64),
        points: (point_w, point_h),
        scale: desk.scale,
    })
}

fn window_desk(hwnd: HWND) -> Option<Desktop> {
    let (x, y, width, height) = window_frame(hwnd)?;
    let monitor = monitor_of(hwnd);
    Some(Desktop {
        origin_x: x,
        origin_y: y,
        width,
        height,
        scale: monitor.scale,
    })
}

fn capture_app_window(hwnd: HWND) -> Option<proto::Shot> {
    reveal_window_in_background(hwnd);
    let desk = window_desk(hwnd)?;
    let hdc = unsafe { GetDC(HWND::default()) };
    if hdc.is_invalid() {
        return None;
    }
    let shot = (|| {
        let mem = unsafe { CreateCompatibleDC(hdc) };
        if mem.is_invalid() {
            return None;
        }
        let bitmap = unsafe { CreateCompatibleBitmap(hdc, desk.width, desk.height) };
        if bitmap.is_invalid() {
            unsafe {
                let _ = DeleteDC(mem);
            }
            return None;
        }
        let previous = unsafe { SelectObject(mem, HGDIOBJ::from(bitmap)) };
        let printed = unsafe { PrintWindow(hwnd, mem, PW_RENDERFULLCONTENT) }.as_bool()
            || unsafe { PrintWindow(hwnd, mem, 0) }.as_bool();
        let copied = if printed {
            true
        } else {
            let window_dc = unsafe { GetWindowDC(hwnd) };
            let ok = if window_dc.is_invalid() {
                false
            } else {
                unsafe { BitBlt(mem, 0, 0, desk.width, desk.height, window_dc, 0, 0, SRCCOPY) }
                    .is_ok()
            };
            if !window_dc.is_invalid() {
                unsafe {
                    ReleaseDC(hwnd, window_dc);
                }
            }
            ok
        };
        if !previous.is_invalid() {
            unsafe { SelectObject(mem, previous) };
        }
        let pixels = if copied {
            read_bgra(hdc, bitmap, desk.width, desk.height)
        } else {
            None
        };
        unsafe {
            let _ = DeleteObject(HGDIOBJ::from(bitmap));
            let _ = DeleteDC(mem);
        }
        pixels.and_then(|bgra| shot_from_bgra(&desk, bgra, true).ok())
    })();
    unsafe {
        ReleaseDC(HWND::default(), hdc);
    }
    shot
}

fn reveal_window_in_background(hwnd: HWND) {
    unsafe {
        if IsIconic(hwnd).as_bool() || !IsWindowVisible(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
    }
}

fn picture_origin() -> (f64, f64) {
    let Ok(desk) = saved_screen() else {
        return (0.0, 0.0);
    };
    let monitor = monitor_desk_at(desk.origin_x, desk.origin_y).unwrap_or_else(primary_monitor);
    (
        point_of(desk.origin_x, monitor.origin_x, desk.scale) as f64,
        point_of(desk.origin_y, monitor.origin_y, desk.scale) as f64,
    )
}

fn monitor_desk_at(x: i32, y: i32) -> Option<Desktop> {
    let monitor = unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) };
    monitor_desk(monitor)
}

fn window_print(app: &str) -> String {
    let Some(hwnd) = window_for(app) else {
        return String::new();
    };
    let desk = monitor_of(hwnd);
    let mut out = window_title(hwnd);
    if let Some(body) = read_controls(hwnd, &desk) {
        for line in body.lines() {
            let mut parts = line.split('\t');
            let role = parts.next().unwrap_or("").trim();
            if !matches!(role, "button" | "text field" | "text" | "row") {
                continue;
            }
            let label = parts.next().unwrap_or("").trim();
            if label.is_empty() {
                continue;
            }
            out.push('|');
            out.push_str(label);
        }
    }
    out
}

fn confirm_click_for(app: &str, ax_before: &str) -> Result<bool> {
    if background_mode() {
        let named = app.trim();
        let target = if !named.is_empty() {
            named.to_string()
        } else {
            proto::last_app()
        };
        if !target.is_empty() {
            return proto::confirm_app_click(
                || {
                    let hwnd = window_for(&target)
                        .ok_or_else(|| anyhow::anyhow!("没有看到「{target}」的窗口。"))?;
                    capture_app_window(hwnd)
                        .ok_or_else(|| anyhow::anyhow!("没有看到「{target}」的窗口。"))
                },
                ax_before,
                || window_print(&target),
            );
        }
    }
    let desk = saved_screen()?;
    proto::confirm_picture(|| capture_png(&desk))
}

fn read_bgra(hdc: HDC, bitmap: HBITMAP, width: i32, height: i32) -> Option<Vec<u8>> {
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut pixels = vec![0u8; (width as usize) * (height as usize) * 4];
    let rows = unsafe {
        GetDIBits(
            hdc,
            bitmap,
            0,
            height as u32,
            Some(pixels.as_mut_ptr() as *mut _),
            &mut info,
            DIB_RGB_COLORS,
        )
    };
    if rows <= 0 {
        None
    } else {
        Some(pixels)
    }
}

fn window_header(hwnd: Option<HWND>) -> String {
    let Some(hwnd) = hwnd else {
        return String::new();
    };
    let mut out = String::new();
    if let Some(name) = process_name(hwnd) {
        out.push_str(&format!("front app: {name}\n"));
    }
    let title = window_title(hwnd);
    if !title.is_empty() {
        out.push_str(&format!("window: {title}\n"));
    }
    out
}

fn read_controls(hwnd: HWND, desk: &Desktop) -> Option<String> {
    let auto = automation().ok()?;
    let element = unsafe { auto.ElementFromHandle(hwnd) }.ok()?;
    let walker = unsafe { auto.ControlViewWalker() }.ok()?;
    let mut out = String::new();
    let deadline = Instant::now() + Duration::from_millis(1200);
    let mut seen = 0;
    append_controls(&walker, &element, desk, 0, &mut seen, deadline, &mut out);
    if let Ok(menus) = menu_from(&walker, &element, desk, deadline) {
        if !menus.is_empty() {
            out.push_str(&menus);
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

fn menu_text() -> Result<String> {
    let hwnd = window_for("").context("could not see the front app")?;
    if confirmed_elevated(hwnd) {
        return Ok(ADMIN_BLOCK.to_string());
    }
    let desk = monitor_of(hwnd);
    read_controls(hwnd, &desk).context(CONTROLS_MISSING.trim())
}

fn monitor_of(hwnd: HWND) -> Desktop {
    unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        monitor_desk(monitor).unwrap_or_else(primary_monitor)
    }
}

fn primary_monitor() -> Desktop {
    unsafe {
        let monitor = MonitorFromWindow(HWND::default(), MONITOR_DEFAULTTOPRIMARY);
        monitor_desk(monitor).unwrap_or_else(fallback_desktop)
    }
}

fn monitor_desk(monitor: windows::Win32::Graphics::Gdi::HMONITOR) -> Option<Desktop> {
    if monitor.is_invalid() {
        return None;
    }
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(monitor, &mut info) }.0 == 0 {
        return None;
    }
    let origin_x = info.rcMonitor.left;
    let origin_y = info.rcMonitor.top;
    let width = info.rcMonitor.right.saturating_sub(origin_x).max(1);
    let height = info.rcMonitor.bottom.saturating_sub(origin_y).max(1);
    let mut dpi_x = 96u32;
    let mut dpi_y = 96u32;
    let _ = unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) };
    Some(Desktop {
        origin_x,
        origin_y,
        width,
        height,
        scale: scale_of(dpi_x as i32),
    })
}

fn fallback_desktop() -> Desktop {
    let (origin_x, origin_y, width, height) = virtual_screen();
    Desktop {
        origin_x,
        origin_y,
        width,
        height,
        scale: 1.0,
    }
}

fn virtual_screen() -> (i32, i32, i32, i32) {
    let origin_x = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let origin_y = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
    let width = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) }.max(1);
    let height = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) }.max(1);
    (origin_x, origin_y, width, height)
}

fn automation() -> Result<IUIAutomation> {
    unsafe { CoCreateInstance(&CUIAutomation, None::<&IUnknown>, CLSCTX_INPROC_SERVER) }
        .context("could not see the front app")
}

fn append_controls(
    walker: &IUIAutomationTreeWalker,
    element: &IUIAutomationElement,
    desk: &Desktop,
    depth: u8,
    seen: &mut i32,
    deadline: Instant,
    out: &mut String,
) {
    if depth > 10 || *seen >= 150 || Instant::now() >= deadline {
        return;
    }
    let Ok(mut child) = (unsafe { walker.GetFirstChildElement(element) }) else {
        return;
    };
    loop {
        if *seen >= 150 || Instant::now() >= deadline {
            return;
        }
        let kind = control_type(&child);
        if let Some(role) = control_role(kind) {
            if let Some(label) = element_name(&child) {
                if let Some((x, y)) = element_center(&child, desk) {
                    *seen += 1;
                    out.push_str(&control_line(role, &label, x, y));
                }
            }
        }
        if kind != UIA_MenuBarControlTypeId.0 && kind != UIA_MenuControlTypeId.0 {
            append_controls(walker, &child, desk, depth + 1, seen, deadline, out);
        }
        match unsafe { walker.GetNextSiblingElement(&child) } {
            Ok(next) => child = next,
            Err(_) => return,
        }
    }
}

fn menu_from(
    walker: &IUIAutomationTreeWalker,
    root: &IUIAutomationElement,
    desk: &Desktop,
    deadline: Instant,
) -> Result<String> {
    let mut out = String::new();
    let mut seen = 0;
    walk_menus(walker, root, desk, 0, &mut seen, deadline, &mut out);
    Ok(out)
}

fn walk_menus(
    walker: &IUIAutomationTreeWalker,
    element: &IUIAutomationElement,
    desk: &Desktop,
    depth: u8,
    seen: &mut i32,
    deadline: Instant,
    out: &mut String,
) {
    if depth > 3 || *seen >= 20 || Instant::now() >= deadline {
        return;
    }
    let Ok(mut child) = (unsafe { walker.GetFirstChildElement(element) }) else {
        return;
    };
    loop {
        if *seen >= 20 || Instant::now() >= deadline {
            return;
        }
        let kind = control_type(&child);
        if kind == UIA_MenuItemControlTypeId.0 {
            if let Some(label) = element_name(&child) {
                if let Some((x, y)) = element_center(&child, desk) {
                    *seen += 1;
                    out.push_str(&control_line("button", &label, x, y));
                }
            }
        }
        if kind == UIA_MenuBarControlTypeId.0 || kind == UIA_MenuControlTypeId.0 || depth == 0 {
            walk_menus(walker, &child, desk, depth + 1, seen, deadline, out);
        }
        match unsafe { walker.GetNextSiblingElement(&child) } {
            Ok(next) => child = next,
            Err(_) => return,
        }
    }
}

fn control_type(element: &IUIAutomationElement) -> i32 {
    unsafe { element.CurrentControlType() }
        .map(|id| id.0)
        .unwrap_or(0)
}

fn control_role(kind: i32) -> Option<&'static str> {
    if kind == UIA_ButtonControlTypeId.0
        || kind == UIA_CheckBoxControlTypeId.0
        || kind == UIA_RadioButtonControlTypeId.0
        || kind == UIA_TabItemControlTypeId.0
        || kind == UIA_HyperlinkControlTypeId.0
        || kind == UIA_MenuItemControlTypeId.0
    {
        Some("button")
    } else if kind == UIA_EditControlTypeId.0
        || kind == UIA_DocumentControlTypeId.0
        || kind == UIA_ComboBoxControlTypeId.0
    {
        Some("text field")
    } else if kind == UIA_ListItemControlTypeId.0
        || kind == UIA_DataItemControlTypeId.0
        || kind == UIA_TreeItemControlTypeId.0
    {
        Some("row")
    } else if kind == UIA_TextControlTypeId.0 {
        Some("text")
    } else {
        None
    }
}

fn is_password_element(element: &IUIAutomationElement) -> bool {
    unsafe { element.CurrentIsPassword() }
        .map(|flag| flag.as_bool())
        .unwrap_or(false)
}

fn element_name(element: &IUIAutomationElement) -> Option<String> {
    if is_password_element(element) {
        return None;
    }
    let name: BSTR = unsafe { element.CurrentName() }.ok()?;
    let text = name.to_string();
    let text = text.trim();
    if text.is_empty() {
        None
    } else {
        Some(text.to_string())
    }
}

fn element_center(element: &IUIAutomationElement, desk: &Desktop) -> Option<(i64, i64)> {
    let rect: RECT = unsafe { element.CurrentBoundingRectangle() }.ok()?;
    let width = rect.right.saturating_sub(rect.left);
    let height = rect.bottom.saturating_sub(rect.top);
    if width <= 0 || height <= 0 {
        return None;
    }
    let x = rect.left.saturating_add(width / 2);
    let y = rect.top.saturating_add(height / 2);
    Some((
        point_of(x, desk.origin_x, desk.scale),
        point_of(y, desk.origin_y, desk.scale),
    ))
}

fn window_for(app: &str) -> Option<HWND> {
    if app.trim().is_empty() {
        let hwnd = unsafe { GetForegroundWindow() };
        return (!hwnd.is_invalid()).then_some(hwnd);
    }
    let hwnds = top_windows();
    let want = app.trim();
    let mut title_hit = None;
    for hwnd in hwnds {
        if process_name(hwnd).is_some_and(|name| name.eq_ignore_ascii_case(want)) {
            return Some(hwnd);
        }
        if title_hit.is_none()
            && window_title(hwnd)
                .to_ascii_lowercase()
                .contains(&want.to_ascii_lowercase())
        {
            title_hit = Some(hwnd);
        }
    }
    title_hit
}

fn app_names() -> Result<Vec<String>> {
    let mut names = Vec::new();
    for hwnd in top_windows() {
        if names.len() >= 40 {
            break;
        }
        let Some(name) = process_name(hwnd) else {
            continue;
        };
        if names
            .iter()
            .any(|have: &String| have.eq_ignore_ascii_case(&name))
        {
            continue;
        }
        names.push(name);
    }
    if names.is_empty() {
        bail!("could not see the open apps");
    }
    Ok(names)
}

fn top_windows() -> Vec<HWND> {
    let mut hwnds = Vec::new();
    unsafe {
        let _ = EnumWindows(
            Some(push_hwnd),
            LPARAM(&mut hwnds as *mut Vec<HWND> as isize),
        );
    }
    hwnds
        .into_iter()
        .filter(|hwnd| unsafe { IsWindowVisible(*hwnd) }.0 != 0)
        .filter(|hwnd| !window_title(*hwnd).is_empty())
        .collect()
}

unsafe extern "system" fn push_hwnd(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if lparam.0 != 0 {
        let list = &mut *(lparam.0 as *mut Vec<HWND>);
        list.push(hwnd);
    }
    BOOL(1)
}

fn window_title(hwnd: HWND) -> String {
    // GetWindowText waits on the other app's thread. One stuck window used to
    // freeze this hand for the whole timeout, and then nothing could connect.
    let mut buf = [0u16; 512];
    let mut copied = 0usize;
    let answered = unsafe {
        SendMessageTimeoutW(
            hwnd,
            WM_GETTEXT,
            WPARAM(buf.len()),
            LPARAM(buf.as_mut_ptr() as isize),
            SEND_MESSAGE_TIMEOUT_FLAGS(SMTO_ABORTIFHUNG.0 | SMTO_ERRORONEXIT.0),
            80,
            Some(&mut copied),
        )
    };
    if answered.0 == 0 || copied == 0 {
        return String::new();
    }
    let n = copied.min(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

fn process_name(hwnd: HWND) -> Option<String> {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid == 0 {
        return None;
    }
    process_stem(pid)
}

fn process_stem(pid: u32) -> Option<String> {
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, BOOL(0), pid) }.ok()?;
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
    };
    unsafe {
        let _ = CloseHandle(process);
    }
    ok.ok()?;
    let n = (len as usize).min(buf.len());
    let path = String::from_utf16_lossy(&buf[..n]);
    let file = path.rsplit(['\\', '/']).next().unwrap_or(&path);
    let stem = if file.len() >= 4 && file[file.len() - 4..].eq_ignore_ascii_case(".exe") {
        &file[..file.len() - 4]
    } else {
        file
    };
    if stem.is_empty() {
        None
    } else {
        Some(stem.to_string())
    }
}

fn confirmed_elevated(hwnd: HWND) -> bool {
    if self_elevated() {
        return false;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid != 0 && process_elevated(pid) == Some(true)
}

fn refuse_if_higher(hwnd: HWND) -> Result<()> {
    if confirmed_elevated(hwnd) {
        bail!(ADMIN_BLOCK);
    }
    Ok(())
}

fn self_elevated() -> bool {
    let process = unsafe { GetCurrentProcess() };
    token_elevated(process).unwrap_or(false)
}

fn process_elevated(pid: u32) -> Option<bool> {
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, BOOL(0), pid) }.ok()?;
    let elevated = token_elevated(process);
    unsafe {
        let _ = CloseHandle(process);
    }
    elevated
}

fn token_elevated(process: HANDLE) -> Option<bool> {
    let mut token = HANDLE::default();
    unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) }.ok()?;
    let mut elevation = TOKEN_ELEVATION::default();
    let mut returned = 0u32;
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elevation as *mut TOKEN_ELEVATION as *mut _),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        )
    };
    unsafe {
        let _ = CloseHandle(token);
    }
    ok.ok()?;
    Some(elevation.TokenIsElevated != 0)
}

fn click_at(x: f64, y: f64) -> Result<bool> {
    let desk = saved_screen()?;
    let (point_w, point_h) = point_size(&desk);
    if !point_inside(x, y, point_w, point_h) {
        bail!("这个位置不在刚才的画面里。先看一眼屏幕，再用画面里的点。");
    }
    click_desk(&desk, x, y)?;
    proto::confirm_picture(|| capture_png(&desk))
}

fn click_desk(desk: &Desktop, x: f64, y: f64) -> Result<()> {
    let (virt_x, virt_y, virt_w, virt_h) = virtual_screen();
    let px = pixel_of(x, desk.origin_x, desk.scale);
    let py = pixel_of(y, desk.origin_y, desk.scale);
    let ax = absolute_axis(px, virt_x, virt_w);
    let ay = absolute_axis(py, virt_y, virt_h);
    let hwnd = unsafe { WindowFromPoint(POINT { x: px, y: py }) };
    if !hwnd.is_invalid() {
        refuse_if_higher(hwnd)?;
    }
    let flags = MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
    send_mouse(ax, ay, MOUSEEVENTF_MOVE | flags)?;
    thread::sleep(Duration::from_millis(20));
    send_mouse(ax, ay, MOUSEEVENTF_LEFTDOWN | flags)?;
    thread::sleep(Duration::from_millis(80));
    send_mouse(ax, ay, MOUSEEVENTF_LEFTUP | flags)?;
    Ok(())
}

fn saved_screen() -> Result<Desktop> {
    LAST_SCREEN
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .clone()
        .context("先看一下屏幕，再说要点哪里。")
}

fn point_size(desk: &Desktop) -> (f64, f64) {
    (
        point_of(desk.origin_x + desk.width, desk.origin_x, desk.scale).max(1) as f64,
        point_of(desk.origin_y + desk.height, desk.origin_y, desk.scale).max(1) as f64,
    )
}

fn window_frame(hwnd: HWND) -> Option<(i32, i32, i32, i32)> {
    let mut rect = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut rect) }.ok()?;
    let width = rect.right.saturating_sub(rect.left);
    let height = rect.bottom.saturating_sub(rect.top);
    if width < 40 || height < 40 {
        return None;
    }
    Some((rect.left, rect.top, width, height))
}

struct ExcludedWindowScan<'a> {
    privacy: &'a agent_doctor_core::computer_prefs::ComputerPrivacy,
    rects: Vec<(i32, i32, i32, i32)>,
}

unsafe extern "system" fn collect_excluded_windows(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let scan = lparam.0 as *mut ExcludedWindowScan<'_>;
    if scan.is_null() {
        return BOOL(0);
    }
    if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
        return BOOL(1);
    }
    let Some(proc_name) = process_name(hwnd) else {
        return BOOL(1);
    };
    if !(*scan).privacy.is_app_excluded(&proc_name) {
        return BOOL(1);
    }
    let mut rect = RECT::default();
    if GetWindowRect(hwnd, &mut rect).is_ok() {
        let width = rect.right.saturating_sub(rect.left);
        let height = rect.bottom.saturating_sub(rect.top);
        if width > 1 && height > 1 {
            (*scan).rects.push((rect.left, rect.top, width, height));
        }
    }
    BOOL(1)
}

fn excluded_window_rects(
    privacy: &agent_doctor_core::computer_prefs::ComputerPrivacy,
) -> Vec<(i32, i32, i32, i32)> {
    let mut scan = ExcludedWindowScan {
        privacy,
        rects: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(
            Some(collect_excluded_windows),
            LPARAM(&mut scan as *mut ExcludedWindowScan<'_> as isize),
        );
    }
    scan.rects
}

fn mask_excluded_windows(
    shot: &proto::Shot,
    desk: &Desktop,
    privacy: &agent_doctor_core::computer_prefs::ComputerPrivacy,
) -> Result<()> {
    let rects = excluded_window_rects(privacy);
    if rects.is_empty() {
        return Ok(());
    }
    let Ok(img) = image::open(&shot.path) else {
        let _ = std::fs::remove_file(&shot.path);
        bail!("屏幕里有隐私保护名单中的应用，遮挡失败，已取消发送截图。");
    };
    let mut rgba = img.to_rgba8();
    let pic = crate::geom::Picture {
        origin_x: desk.origin_x as f64,
        origin_y: desk.origin_y as f64,
        scale: 1.0,
        pixel_w: shot.pixels.0,
        pixel_h: shot.pixels.1,
    };
    let mut painted = false;
    for (x, y, w, h) in rects {
        if let Some((px, py, pw, ph)) = crop_pixels(pic, x as f64, y as f64, w as f64, h as f64) {
            let max_x = (px + pw).min(rgba.width());
            let max_y = (py + ph).min(rgba.height());
            for row in py..max_y {
                for col in px..max_x {
                    rgba.put_pixel(col, row, image::Rgba([0, 0, 0, 255]));
                }
            }
            painted = true;
        }
    }
    if painted && rgba.save(&shot.path).is_err() {
        let _ = std::fs::remove_file(&shot.path);
        bail!("屏幕里有隐私保护名单中的应用，遮挡保存失败，已取消发送截图。");
    }
    Ok(())
}

fn crop_to_window(
    shot: &proto::Shot,
    desk: &Desktop,
    frame: (i32, i32, i32, i32),
) -> Option<(Desktop, proto::Shot)> {
    let (x, y, width, height) = crop_pixels(
        crate::geom::Picture {
            origin_x: desk.origin_x as f64,
            origin_y: desk.origin_y as f64,
            scale: 1.0,
            pixel_w: shot.pixels.0,
            pixel_h: shot.pixels.1,
        },
        frame.0 as f64,
        frame.1 as f64,
        frame.2 as f64,
        frame.3 as f64,
    )?;
    let image = image::open(&shot.path).ok()?;
    let cropped = image.crop_imm(x, y, width, height);
    cropped.save(&shot.path).ok()?;
    let desk = Desktop {
        origin_x: desk.origin_x.saturating_add(x as i32),
        origin_y: desk.origin_y.saturating_add(y as i32),
        width: width as i32,
        height: height as i32,
        scale: desk.scale,
    };
    let (point_w, point_h) = point_size(&desk);
    Some((
        desk,
        proto::Shot {
            path: shot.path.clone(),
            pixels: (i64::from(width), i64::from(height)),
            points: (point_w.round() as i64, point_h.round() as i64),
            scale: shot.scale,
        },
    ))
}

fn background_mode() -> bool {
    agent_doctor_core::computer_prefs::effective_computer_mode()
        == agent_doctor_core::computer_prefs::ComputerMode::Background
}

fn open_named(app: &str) -> Result<Value> {
    let app = app.trim();
    if app.is_empty() {
        bail!("说一下要打开的应用名字。");
    }
    let background = background_mode();
    if let Some(hwnd) = window_for(app) {
        if background {
            reveal_window_in_background(hwnd);
        } else {
            bring_forward(hwnd)?;
        }
        return Ok(json!({ "opened": app }));
    }
    let (file, params) = launch_target(app);
    shell_open(&file, &params, background)?;
    if background {
        let started = std::time::Instant::now();
        while started.elapsed() < std::time::Duration::from_secs(4) {
            if window_for(app).is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(150));
        }
        let Some(hwnd) = window_for(app) else {
            bail!("打开了「{app}」，但还没有看到窗口。");
        };
        reveal_window_in_background(hwnd);
    }
    Ok(json!({ "opened": app }))
}

/// 5-minute in-memory Start Menu shortcut index so `screen_open("微信")` or
/// `screen_open("飞书")` resolves installed Windows apps without repeated scans.
type WinAppCache = Mutex<(std::time::Instant, Vec<(String, String)>)>;
static WIN_APP_CACHE: std::sync::OnceLock<WinAppCache> = std::sync::OnceLock::new();

fn lookup_start_menu_shortcut(query: &str) -> Option<String> {
    let want = query.trim().to_lowercase();
    if want.is_empty() {
        return None;
    }
    let cache = WIN_APP_CACHE.get_or_init(|| {
        Mutex::new((
            std::time::Instant::now() - std::time::Duration::from_secs(600),
            Vec::new(),
        ))
    });
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    if guard.0.elapsed() > std::time::Duration::from_secs(300) {
        let mut entries = Vec::new();
        for env_key in ["ProgramData", "APPDATA"] {
            if let Ok(base) = std::env::var(env_key) {
                let root = std::path::PathBuf::from(base)
                    .join("Microsoft")
                    .join("Windows")
                    .join("Start Menu")
                    .join("Programs");
                collect_lnk_shortcuts(&root, 0, &mut entries);
            }
        }
        guard.0 = std::time::Instant::now();
        guard.1 = entries;
    }
    guard
        .1
        .iter()
        .find(|(name, _)| name == &want)
        .or_else(|| guard.1.iter().find(|(name, _)| name.contains(&want)))
        .map(|(_, path)| path.clone())
}

fn collect_lnk_shortcuts(dir: &std::path::Path, depth: u8, out: &mut Vec<(String, String)>) {
    if depth > 4 || out.len() >= 512 {
        return;
    }
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in read.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_lnk_shortcuts(&path, depth + 1, out);
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("lnk"))
            .unwrap_or(false)
        {
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                out.push((stem.trim().to_lowercase(), path.display().to_string()));
            }
        }
    }
}

fn launch_target(app: &str) -> (String, String) {
    let trimmed = app.trim();
    match trimmed.to_lowercase().as_str() {
        "计算器" | "calculator" | "calc" | "calc.exe" => ("calc.exe".into(), String::new()),
        "计算机" | "此电脑" | "我的电脑" | "this pc" | "my computer" => {
            ("explorer.exe".into(), "shell:MyComputerFolder".into())
        }
        "记事本" | "notepad" | "notepad.exe" => ("notepad.exe".into(), String::new()),
        "画图" | "paint" | "mspaint" | "mspaint.exe" => ("mspaint.exe".into(), String::new()),
        "文件资源管理器" | "资源管理器" | "explorer" | "explorer.exe" => {
            ("explorer.exe".into(), String::new())
        }
        "设置" | "settings" => ("ms-settings:".into(), String::new()),
        "谷歌浏览器" | "chrome" | "google chrome" => ("chrome.exe".into(), String::new()),
        "edge" | "microsoft edge" => ("msedge.exe".into(), String::new()),
        "vscode" | "visual studio code" | "code" => ("code".into(), String::new()),
        other => {
            if let Some(shortcut) = lookup_start_menu_shortcut(other) {
                (shortcut, String::new())
            } else {
                (trimmed.to_string(), String::new())
            }
        }
    }
}

fn shell_open(file: &str, params: &str, background: bool) -> Result<()> {
    let file = HSTRING::from(file);
    let params = HSTRING::from(params);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        // NO_UI: a missing name must not pop a dialog that blocks this hand.
        // NOASYNC: return when the launch has started, not when the app exits.
        fMask: SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
        lpFile: windows::core::PCWSTR(file.as_ptr()),
        lpParameters: if params.is_empty() {
            windows::core::PCWSTR::null()
        } else {
            windows::core::PCWSTR(params.as_ptr())
        },
        nShow: if background {
            SW_SHOWNOACTIVATE.0
        } else {
            SW_SHOWNORMAL.0
        },
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut info) }.context("没有找到这个应用。看一下它的名字再试。")
}

fn bring_forward(hwnd: HWND) -> Result<()> {
    refuse_if_higher(hwnd)?;
    unsafe {
        let _ = ShowWindow(hwnd, SW_RESTORE);
        let foreground = GetForegroundWindow();
        let foreground_thread = GetWindowThreadProcessId(foreground, None);
        let target_thread = GetWindowThreadProcessId(hwnd, None);
        let current = GetCurrentThreadId();
        let _ = AttachThreadInput(current, foreground_thread, true);
        let _ = AttachThreadInput(current, target_thread, true);
        let _ = SetForegroundWindow(hwnd);
        let _ = AttachThreadInput(current, target_thread, false);
        let _ = AttachThreadInput(current, foreground_thread, false);
    }
    Ok(())
}

fn list_named_windows(app: &str) -> Result<Value> {
    let want = app.trim();
    let mut windows = Vec::new();
    for hwnd in top_windows() {
        if !want.is_empty() {
            match process_name(hwnd) {
                Some(name) if name.eq_ignore_ascii_case(want) => {}
                _ => continue,
            }
        }
        let title = window_title(hwnd);
        if title.is_empty() {
            continue;
        }
        windows.push(json!({
            "app": process_name(hwnd).unwrap_or_default(),
            "title": title,
        }));
    }
    Ok(json!({ "windows": windows }))
}

fn window_controls(app: &str) -> Result<Value> {
    let hwnd = window_for(app).context("没有看到窗口。")?;
    let desk = monitor_of(hwnd);
    let body = read_controls(hwnd, &desk).unwrap_or_default();
    proto::remember_field(window_has_field(&body));
    let mut controls = Vec::new();
    for line in body.lines() {
        let mut parts = line.split('\t');
        let role = parts.next().unwrap_or("").trim();
        if !matches!(role, "button" | "text field" | "text" | "row") {
            continue;
        }
        let label = parts.next().unwrap_or("").trim();
        let x: f64 = parts
            .next()
            .unwrap_or("")
            .trim()
            .parse()
            .unwrap_or(f64::NAN);
        let y: f64 = parts
            .next()
            .unwrap_or("")
            .trim()
            .parse()
            .unwrap_or(f64::NAN);
        if label.is_empty() || !x.is_finite() || !y.is_finite() {
            continue;
        }
        controls.push(json!({ "role": role, "label": label, "x": x, "y": y }));
    }
    Ok(json!({
        "app": process_name(hwnd).unwrap_or_default(),
        "window": window_title(hwnd),
        "controls": controls,
    }))
}

fn click_label(app: &str, label: &str) -> Result<Value> {
    let label = label.trim();
    if label.is_empty() {
        bail!("说一下要点的名字。");
    }
    let hwnd = window_for(app).context("没有看到窗口。")?;
    refuse_if_higher(hwnd)?;
    if background_mode() {
        reveal_window_in_background(hwnd);
        let Some(element) = named_element(hwnd, label, false) else {
            bail!("没有找到「{label}」。");
        };
        let target = if !app.trim().is_empty() {
            app.trim().to_string()
        } else {
            proto::last_app()
        };
        let ax_before = if !target.is_empty() {
            window_print(&target)
        } else {
            String::new()
        };
        if !invoke_named(&element) && !click_element_in_background(hwnd, &element) {
            bail!("后台点不到「{label}」。可以到设置里改成正常，再用鼠标点。");
        }
        let changed = confirm_click_for(app, &ax_before)?;
        return if changed {
            Ok(json!({ "clicked": label }))
        } else {
            Ok(json!({
                "clicked": label,
                "visual_changed": false,
                "note": "点击已发出，但画面暂未见明显变化（例如点中了输入框聚焦或当前已选中的项）。请结合最新截图判断，不要盲目重复点击。"
            }))
        };
    }
    let desk = saved_screen()?;
    let (x, y) =
        named_center(hwnd, &desk, label).ok_or_else(|| anyhow::anyhow!("没有找到「{label}」。"))?;
    let changed = click_at(x, y)?;
    if changed {
        Ok(json!({ "clicked": label }))
    } else {
        Ok(json!({
            "clicked": label,
            "visual_changed": false,
            "note": "点击已发出，但画面暂未见明显变化（例如点中了输入框聚焦或当前已选中的项）。请结合最新截图判断，不要盲目重复点击。"
        }))
    }
}

/// Click inside that window. The person's pointer stays where they left it.
fn click_element_in_background(hwnd: HWND, element: &IUIAutomationElement) -> bool {
    let Ok(rect) = (unsafe { element.CurrentBoundingRectangle() }) else {
        return false;
    };
    let x = rect
        .left
        .saturating_add(rect.right.saturating_sub(rect.left) / 2);
    let y = rect
        .top
        .saturating_add(rect.bottom.saturating_sub(rect.top) / 2);
    let mut client = POINT { x, y };
    if !unsafe { ScreenToClient(hwnd, &mut client) }.as_bool() {
        return false;
    }
    let child = unsafe { RealChildWindowFromPoint(hwnd, client) };
    let target = if child.is_invalid() { hwnd } else { child };
    let mut target_pt = POINT { x, y };
    if !unsafe { ScreenToClient(target, &mut target_pt) }.as_bool() {
        return false;
    }
    let lp = LPARAM(((target_pt.y as u32) << 16 | (target_pt.x as u32 & 0xffff)) as isize);
    unsafe {
        let _ = PostMessageW(target, WM_LBUTTONDOWN, WPARAM(1), lp);
    }
    thread::sleep(Duration::from_millis(40));
    unsafe { PostMessageW(target, WM_LBUTTONUP, WPARAM(0), lp).is_ok() }
}

fn invoke_named(element: &IUIAutomationElement) -> bool {
    if let Ok(pattern) =
        unsafe { element.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) }
    {
        if unsafe { pattern.Invoke() }.is_ok() {
            return true;
        }
    }
    if let Ok(pattern) = unsafe {
        element.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)
    } {
        if unsafe { pattern.Select() }.is_ok() {
            return true;
        }
    }
    false
}

fn value_reflects_write(observed: &str, written: &str) -> bool {
    if written.is_empty() {
        return true;
    }
    if observed == written || observed.ends_with(written) || observed.contains(written) {
        return true;
    }
    let norm_obs: String = observed.split_whitespace().collect::<Vec<_>>().join(" ");
    let norm_w: String = written.split_whitespace().collect::<Vec<_>>().join(" ");
    !norm_w.is_empty() && norm_obs.contains(&norm_w)
}

fn read_value_pattern(element: &IUIAutomationElement) -> Option<String> {
    let pattern =
        unsafe { element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) }
            .ok()?;
    let raw = unsafe { pattern.CurrentValue() }.ok()?;
    Some(raw.to_string())
}

fn set_labeled(app: &str, label: &str, text: &str) -> Result<Value> {
    let label = label.trim();
    if label.is_empty() {
        bail!("说一下要填的名字。");
    }
    let hwnd = window_for(app).context("没有看到窗口。")?;
    refuse_if_higher(hwnd)?;
    let Some(element) = named_element(hwnd, label, true) else {
        bail!("没有这个输入框。先点一下要填的地方，再用打字。");
    };
    let pattern =
        unsafe { element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) }
            .map_err(|_| anyhow::anyhow!("没有这个输入框。先点一下要填的地方，再用打字。"))?;
    unsafe { pattern.SetValue(&BSTR::from(text)) }
        .map_err(|_| anyhow::anyhow!("没有填进「{label}」。"))?;
    thread::sleep(Duration::from_millis(35));
    if let Ok(readback) = unsafe { pattern.CurrentValue() } {
        let observed = readback.to_string();
        if !value_reflects_write(&observed, text) {
            bail!("已尝试写入「{label}」，但输入框内容未变化。请先点击该输入框再重试。");
        }
    }
    Ok(json!({ "set": label }))
}

fn click_menu(app: &str, names: Vec<String>) -> Result<Value> {
    if names.is_empty() {
        bail!("说一下菜单的名字。");
    }
    let hwnd = window_for(app).context("没有看到窗口。")?;
    refuse_if_higher(hwnd)?;
    let target = if !app.trim().is_empty() {
        app.trim().to_string()
    } else {
        proto::last_app()
    };
    let ax_before = if !target.is_empty() {
        window_print(&target)
    } else {
        String::new()
    };
    if background_mode() {
        for name in &names {
            let Some(element) = named_element(hwnd, name, false) else {
                bail!("没有找到菜单「{name}」。");
            };
            if !invoke_named(&element) && !click_element_in_background(hwnd, &element) {
                bail!("后台点不到菜单「{name}」。可以到设置里改成正常，再用鼠标点。");
            }
            thread::sleep(Duration::from_millis(220));
        }
        let changed = confirm_click_for(app, &ax_before)?;
        return if changed {
            Ok(json!({ "menu": names }))
        } else {
            Ok(json!({
                "menu": names,
                "visual_changed": false,
                "note": "菜单操作已发出，但窗口状态暂未见明显变化。请核对目标状态后再继续。"
            }))
        };
    }
    bring_forward(hwnd)?;
    for name in &names {
        let desk = saved_screen().unwrap_or_else(|_| monitor_of(hwnd));
        let Some((x, y)) = named_center(hwnd, &desk, name) else {
            bail!("没有找到菜单「{name}」。");
        };
        click_desk(&desk, x, y)?;
        thread::sleep(Duration::from_millis(220));
    }
    let changed = confirm_click_for(app, &ax_before)?;
    if changed {
        Ok(json!({ "menu": names }))
    } else {
        Ok(json!({
            "menu": names,
            "visual_changed": false,
            "note": "菜单操作已发出，但窗口状态暂未见明显变化。请核对目标状态后再继续。"
        }))
    }
}

fn drag_view(args: &Value) -> Result<Value> {
    let from_x = args
        .get("from_x")
        .and_then(Value::as_f64)
        .context("请提供拖拽起点 from_x。")?;
    let from_y = args
        .get("from_y")
        .and_then(Value::as_f64)
        .context("请提供拖拽起点 from_y。")?;
    let to_x = args
        .get("to_x")
        .and_then(Value::as_f64)
        .context("请提供拖拽终点 to_x。")?;
    let to_y = args
        .get("to_y")
        .and_then(Value::as_f64)
        .context("请提供拖拽终点 to_y。")?;
    let duration_ms = args
        .get("duration_ms")
        .and_then(Value::as_u64)
        .unwrap_or(320)
        .clamp(120, 2000);
    let desk = saved_screen()?;
    let (point_w, point_h) = point_size(&desk);
    if !point_inside(from_x, from_y, point_w, point_h)
        || !point_inside(to_x, to_y, point_w, point_h)
    {
        bail!("拖拽位置不在刚才的画面里。先看一眼屏幕，再用画面里的点。");
    }
    let app = args.get("app").and_then(Value::as_str).unwrap_or("");
    let target = if !app.trim().is_empty() {
        app.trim().to_string()
    } else {
        proto::last_app()
    };
    let ax_before = if !target.is_empty() {
        window_print(&target)
    } else {
        String::new()
    };

    let (virt_x, virt_y, virt_w, virt_h) = virtual_screen();
    let to_abs = |x: f64, y: f64| -> (i32, i32) {
        let px = pixel_of(x, desk.origin_x, desk.scale);
        let py = pixel_of(y, desk.origin_y, desk.scale);
        (
            absolute_axis(px, virt_x, virt_w),
            absolute_axis(py, virt_y, virt_h),
        )
    };
    let move_flags = MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK | MOUSEEVENTF_MOVE;
    let (sx, sy) = to_abs(from_x, from_y);
    let (ex, ey) = to_abs(to_x, to_y);
    send_mouse(sx, sy, move_flags)?;
    thread::sleep(Duration::from_millis(40));
    send_mouse(sx, sy, move_flags | MOUSEEVENTF_LEFTDOWN)?;
    thread::sleep(Duration::from_millis(45));

    let duration = Duration::from_millis(duration_ms);
    let steps = ((duration_ms as f64 / 16.0).round() as usize).clamp(10, 48);
    let started = Instant::now();
    let mut last_abs = (sx, sy);
    let mut aborted = false;
    for i in 1..=steps {
        if proto::is_stopped() {
            aborted = true;
            break;
        }
        let frac = i as f64 / steps as f64;
        let eased = crate::geom::BezierArc::ease_out_cubic(frac);
        let cx = from_x + (to_x - from_x) * eased;
        let cy = from_y + (to_y - from_y) * eased;
        last_abs = to_abs(cx, cy);
        send_mouse(last_abs.0, last_abs.1, move_flags)?;
        let due = started + duration.mul_f64(frac);
        if let Some(rem) = due.checked_duration_since(Instant::now()) {
            thread::sleep(rem);
        }
    }
    thread::sleep(Duration::from_millis(45));
    let (ux, uy) = if aborted { last_abs } else { (ex, ey) };
    send_mouse(ux, uy, move_flags | MOUSEEVENTF_LEFTUP)?;
    if aborted {
        bail!("已暂停操作，拖拽已提前松开。");
    }
    let changed = confirm_click_for(app, &ax_before)?;
    if changed {
        Ok(json!({
            "dragged": true,
            "from": [from_x, from_y],
            "to": [to_x, to_y],
            "visual_changed": true
        }))
    } else {
        Ok(json!({
            "dragged": true,
            "from": [from_x, from_y],
            "to": [to_x, to_y],
            "visual_changed": false,
            "note": "拖拽已发出，但画面暂未见明显变化。请结合最新截图判断目标是否移动。"
        }))
    }
}

fn scroll_view(args: &Value) -> Result<Value> {
    let direction = args
        .get("direction")
        .and_then(Value::as_str)
        .unwrap_or("down");
    let amount = args
        .get("amount")
        .and_then(Value::as_i64)
        .unwrap_or(4)
        .clamp(1, 12);
    let delta = if direction.eq_ignore_ascii_case("up") {
        amount * 120
    } else {
        -amount * 120
    };
    let at_cursor = args
        .get("at_cursor")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let has_xy = args.get("x").and_then(Value::as_f64).is_some()
        && args.get("y").and_then(Value::as_f64).is_some();
    if at_cursor || (!has_xy && saved_screen().is_err()) {
        send_input(0, 0, delta as i32, MOUSEEVENTF_WHEEL)?;
        return Ok(json!({ "scrolled": direction, "at_cursor": true, "amount": amount }));
    }
    let desk = saved_screen()?;
    let (point_w, point_h) = point_size(&desk);
    let (x, y) = match (
        args.get("x").and_then(Value::as_f64),
        args.get("y").and_then(Value::as_f64),
    ) {
        (Some(x), Some(y)) => (x, y),
        _ => (point_w / 2.0, point_h / 2.0),
    };
    if !point_inside(x, y, point_w, point_h) {
        bail!("这个位置不在刚才的画面里。先看一眼屏幕，再用画面里的点。");
    }
    let (virt_x, virt_y, virt_w, virt_h) = virtual_screen();
    let px = pixel_of(x, desk.origin_x, desk.scale);
    let py = pixel_of(y, desk.origin_y, desk.scale);
    let ax = absolute_axis(px, virt_x, virt_w);
    let ay = absolute_axis(py, virt_y, virt_h);
    let move_flags = MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK | MOUSEEVENTF_MOVE;
    send_mouse(ax, ay, move_flags)?;
    send_wheel(ax, ay, delta as i32)?;
    Ok(json!({ "scrolled": direction, "x": x, "y": y, "amount": amount }))
}

fn named_center(hwnd: HWND, desk: &Desktop, label: &str) -> Option<(f64, f64)> {
    let element = named_element(hwnd, label, false)?;
    let (x, y) = element_center(&element, desk)?;
    Some((x as f64, y as f64))
}

fn named_element(hwnd: HWND, label: &str, field_only: bool) -> Option<IUIAutomationElement> {
    let auto = automation().ok()?;
    let root = unsafe { auto.ElementFromHandle(hwnd) }.ok()?;
    let walker = unsafe { auto.ControlViewWalker() }.ok()?;
    let deadline = Instant::now() + Duration::from_millis(1200);
    find_named(&walker, &root, label, field_only, 0, deadline)
}

fn find_named(
    walker: &IUIAutomationTreeWalker,
    element: &IUIAutomationElement,
    label: &str,
    field_only: bool,
    depth: u8,
    deadline: Instant,
) -> Option<IUIAutomationElement> {
    if depth > 10 || Instant::now() >= deadline {
        return None;
    }
    let mut child = unsafe { walker.GetFirstChildElement(element) }.ok()?;
    loop {
        if Instant::now() >= deadline {
            return None;
        }
        let kind = control_type(&child);
        let role_ok = !field_only || control_role(kind) == Some("text field");
        if role_ok {
            if let Some(name) = element_name(&child) {
                if same_label(&name, label) {
                    return Some(child);
                }
            }
        }
        if let Some(found) = find_named(walker, &child, label, field_only, depth + 1, deadline) {
            return Some(found);
        }
        match unsafe { walker.GetNextSiblingElement(&child) } {
            Ok(next) => child = next,
            Err(_) => return None,
        }
    }
}

fn same_label(have: &str, want: &str) -> bool {
    let want = want.trim();
    if want.is_empty() {
        return false;
    }
    have.eq_ignore_ascii_case(want)
        || have
            .lines()
            .next()
            .unwrap_or("")
            .trim()
            .eq_ignore_ascii_case(want)
}

fn send_mouse(dx: i32, dy: i32, flags: MOUSE_EVENT_FLAGS) -> Result<()> {
    send_input(dx, dy, 0, flags)
}

fn send_wheel(dx: i32, dy: i32, delta: i32) -> Result<()> {
    let flags = MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK | MOUSEEVENTF_WHEEL;
    send_input(dx, dy, delta, flags)
}

fn send_input(dx: i32, dy: i32, data: i32, flags: MOUSE_EVENT_FLAGS) -> Result<()> {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data as u32,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let sent = unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) };
    if sent != 1 {
        bail!("the click did not go through");
    }
    Ok(())
}

fn ensure_safe_input_focus() -> Result<()> {
    let privacy = agent_doctor_core::computer_prefs::load_computer_privacy();
    if let Some(hwnd) = window_for("") {
        if let Some(proc_name) = process_name(hwnd) {
            if privacy.is_app_excluded(&proc_name) {
                bail!("当前前台是「{proc_name}」（隐私保护名单内），不会向它输入内容。");
            }
        }
    }
    if let Ok(ui) = automation() {
        if let Ok(focused) = unsafe { ui.GetFocusedElement() } {
            if unsafe { focused.CurrentIsPassword() }.is_ok_and(|b| b.as_bool()) {
                bail!("当前焦点在密码输入框里，为保护隐私不会自动输入。");
            }
        }
    }
    Ok(())
}

fn press_key(key: &str) -> Result<()> {
    if !key.trim().eq_ignore_ascii_case("escape") && !key.trim().eq_ignore_ascii_case("esc") {
        ensure_safe_input_focus()?;
    }
    let press = parse_key(key).map_err(anyhow::Error::msg)?;
    send_key(&press)
}

fn send_key(press: &KeyPress) -> Result<()> {
    let mut mods = Vec::new();
    if press.control {
        mods.push(VK_CONTROL);
    }
    if press.shift {
        mods.push(VK_SHIFT);
    }
    if press.alt {
        mods.push(VK_MENU);
    }
    if press.win {
        mods.push(VK_LWIN);
    }
    let mut down = Vec::with_capacity(mods.len() + 1);
    for vk in &mods {
        down.push(key_input(*vk, false, false));
    }
    down.push(key_input(VIRTUAL_KEY(press.vk), false, press.extended));
    send_keys(&down)?;
    thread::sleep(Duration::from_millis(20));
    let mut up = Vec::with_capacity(mods.len() + 1);
    up.push(key_input(VIRTUAL_KEY(press.vk), true, press.extended));
    for vk in mods.iter().rev() {
        up.push(key_input(*vk, true, false));
    }
    send_keys(&up)
}

fn key_input(vk: VIRTUAL_KEY, up: bool, extended: bool) -> INPUT {
    let scan = unsafe { MapVirtualKeyW(u32::from(vk.0), MAPVK_VK_TO_VSC) } as u16;
    let mut flags = if up {
        KEYEVENTF_KEYUP
    } else {
        KEYBD_EVENT_FLAGS(0)
    };
    if extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn send_keys(inputs: &[INPUT]) -> Result<()> {
    if inputs.is_empty() {
        return Ok(());
    }
    let sent = unsafe { SendInput(inputs, std::mem::size_of::<INPUT>() as i32) };
    if sent != inputs.len() as u32 {
        bail!("keys did not go through");
    }
    Ok(())
}

fn try_uia_write_focused(text: &str) -> Result<bool> {
    if text.contains('\u{8}')
        || text.contains('\u{7f}')
        || text.contains('\n')
        || text.contains('\r')
    {
        return Ok(false);
    }
    let Ok(ui) = automation() else {
        return Ok(false);
    };
    let Ok(focused) = (unsafe { ui.GetFocusedElement() }) else {
        return Ok(false);
    };
    if is_password_element(&focused) {
        bail!("当前焦点在密码输入框里，为保护隐私不会自动输入。");
    }
    if control_role(control_type(&focused)) != Some("text field") {
        return Ok(false);
    }
    let Ok(pattern) =
        (unsafe { focused.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) })
    else {
        return Ok(false);
    };
    if unsafe { pattern.CurrentIsReadOnly() }.is_ok_and(|ro| ro.as_bool()) {
        return Ok(false);
    }
    let before = unsafe { pattern.CurrentValue() }
        .ok()
        .map(|s| s.to_string())
        .unwrap_or_default();
    let combined = if before.is_empty() {
        text.to_string()
    } else {
        format!("{before}{text}")
    };
    if unsafe { pattern.SetValue(&BSTR::from(combined.as_str())) }.is_err() {
        return Ok(false);
    }
    thread::sleep(Duration::from_millis(35));
    if let Ok(after) = unsafe { pattern.CurrentValue() } {
        if value_reflects_write(&after.to_string(), text) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn type_text(text: &str) -> Result<()> {
    ensure_safe_input_focus()?;
    if try_uia_write_focused(text)? {
        return Ok(());
    }
    let before_val = automation()
        .ok()
        .and_then(|ui| unsafe { ui.GetFocusedElement() }.ok())
        .filter(|el| control_role(control_type(el)) == Some("text field"))
        .and_then(|el| read_value_pattern(&el));

    for ch in text.chars() {
        if proto::is_stopped() {
            bail!("已暂停输入，停止继续打字。");
        }
        match ch {
            // A Unicode packet for these two is ignored by a text field.
            '\u{8}' => send_key(&parse_key("backspace").map_err(anyhow::Error::msg)?)?,
            '\u{7f}' => send_key(&parse_key("delete").map_err(anyhow::Error::msg)?)?,
            other => {
                let mut units = [0u16; 2];
                let n = other.encode_utf16(&mut units).len();
                for &unit in &units[..n] {
                    send_unicode(unit, false)?;
                    send_unicode(unit, true)?;
                }
            }
        }
        thread::sleep(Duration::from_millis(8));
    }

    if let Some(before) = before_val {
        if !text.contains('\u{8}') && !text.contains('\u{7f}') {
            thread::sleep(Duration::from_millis(45));
            let after = automation()
                .ok()
                .and_then(|ui| unsafe { ui.GetFocusedElement() }.ok())
                .and_then(|el| read_value_pattern(&el));
            if let Some(after) = after {
                if after == before && !value_reflects_write(&after, text) {
                    bail!("按键已发送，但当前输入框内容未变化。请先点击目标输入框再重试。");
                }
            }
        }
    }
    Ok(())
}

fn send_unicode(unit: u16, up: bool) -> Result<()> {
    let mut flags = KEYEVENTF_UNICODE;
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(0),
                wScan: unit,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let sent = unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) };
    if sent != 1 {
        bail!("typing did not go through");
    }
    Ok(())
}
