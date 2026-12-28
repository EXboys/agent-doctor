//! Clicks and keystrokes run in this app. macOS blocks `osascript` from sending
//! them, even when this app is allowed to control the computer.
//!
//! Tool names, argument checks and reply shapes live in
//! [`crate::common`]; this file is the macOS way of doing them.

#[cfg(target_os = "macos")]
use std::cell::Cell;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::thread;
#[cfg(target_os = "macos")]
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

use crate::common as proto;
#[cfg(target_os = "macos")]
use crate::geom::{crop_pixels, window_has_control};
use crate::geom::{point_inside, window_has_field};

pub fn spawn() {
    proto::spawn(serve);
}

fn socket_path() -> Result<PathBuf> {
    let dir = agent_doctor_core::store::agent_doctor_config_dir()
        .context("could not find the app config folder")?;
    Ok(dir.join("computer.sock"))
}

fn serve() -> Result<()> {
    let path = socket_path()?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let _ = fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    }
    for conn in listener.incoming() {
        let stream = match conn {
            Ok(stream) => stream,
            Err(_) => continue,
        };
        let mut write_half = match stream.try_clone() {
            Ok(half) => half,
            Err(_) => continue,
        };
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            continue;
        }
        thread::spawn(move || {
            let reply = proto::envelope(proto::handle_line(&MacHand, &line));
            let _ = writeln!(write_half, "{reply}");
        });
    }
    Ok(())
}

struct MacHand;

impl proto::Hand for MacHand {
    fn cua_open(&self, args: &Value) -> Option<Value> {
        try_cua_open(args)
    }

    fn ensure_trusted(&self) -> Result<()> {
        ensure_trusted()
    }

    fn click_at(&self, x: f64, y: f64) -> Result<()> {
        click_at(x, y)
    }

    fn click_cursor(&self) -> Result<()> {
        #[cfg(target_os = "macos")]
        {
            crate::contrl::click_cursor().map_err(anyhow::Error::msg)
        }
        #[cfg(not(target_os = "macos"))]
        {
            bail!("目前只在 Mac 上。")
        }
    }

    fn point_at(&self, x: f64, y: f64, hint: &str, duration_sec: f64) -> Result<()> {
        point_at(x, y, hint, duration_sec)
    }

    fn show_status_at(&self, state: &str, x: f64, y: f64, hint: &str, duration_sec: f64) {
        let (origin_x, origin_y) = last_origin();
        proto::show_status(state, x + origin_x, y + origin_y, hint, duration_sec);
    }

    fn press_key(&self, key: &str) -> Result<()> {
        press_key(key)
    }

    fn scroll_view(&self, args: &Value) -> Result<Value> {
        let direction = args
            .get("direction")
            .and_then(Value::as_str)
            .unwrap_or("down");
        let amount = args
            .get("amount")
            .and_then(Value::as_i64)
            .unwrap_or(4)
            .clamp(1, 12) as i32;
        let lines = if direction.eq_ignore_ascii_case("up") {
            amount
        } else {
            -amount
        };
        let at_cursor = args
            .get("at_cursor")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let has_xy = args.get("x").and_then(Value::as_f64).is_some()
            && args.get("y").and_then(Value::as_f64).is_some();
        if at_cursor || (!has_xy && last_size().0 <= 0.0) {
            scroll_at_cursor(lines)?;
            return Ok(json!({ "scrolled": direction, "at_cursor": true, "amount": amount }));
        }
        let (x, y) = scroll_point(args)?;
        require_point(x, y)?;
        scroll_at(x, y, lines)?;
        Ok(json!({ "scrolled": direction, "x": x, "y": y, "amount": amount }))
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
        open_named_app(app)
    }

    fn list_windows(&self, app: &str) -> Result<Value> {
        let windows = crate::contrl::list_windows(app).map_err(anyhow::Error::msg)?;
        Ok(json!({
            "windows": windows
                .into_iter()
                .map(|window| json!({ "app": window.app, "title": window.title }))
                .collect::<Vec<_>>()
        }))
    }

    fn window_state(&self, app: &str) -> Result<Value> {
        let state = crate::contrl::window_state(app).map_err(anyhow::Error::msg)?;
        let privacy = agent_doctor_core::computer_prefs::load_computer_privacy();
        if privacy.is_app_excluded(&state.app) {
            bail!("「{}」在隐私保护名单里，不会读取它的内容。", state.app);
        }
        proto::remember_field(
            state
                .controls
                .iter()
                .any(|control| control.role == "text field"),
        );
        Ok(json!({
            "app": state.app,
            "window": state.title,
            "controls": state
                .controls
                .into_iter()
                .map(|control| json!({
                    "role": control.role,
                    "label": control.label,
                    "x": control.x,
                    "y": control.y
                }))
                .collect::<Vec<_>>()
        }))
    }

    fn click_label(&self, app: &str, label: &str) -> Result<Value> {
        crate::contrl::click_control(app, label).map_err(anyhow::Error::msg)?;
        confirm_click_for(app)?;
        Ok(json!({ "clicked": label }))
    }

    fn set_label(&self, app: &str, label: &str, text: &str) -> Result<Value> {
        crate::contrl::set_value(app, label, text).map_err(|err| {
            if err.contains("没有找到") {
                anyhow::anyhow!("没有这个输入框。先点一下要填的地方，再用打字。")
            } else {
                anyhow::anyhow!(err)
            }
        })?;
        Ok(json!({ "set": label }))
    }

    fn click_menu(&self, app: &str, names: Vec<String>) -> Result<Value> {
        crate::contrl::invoke_menu(app, &names).map_err(anyhow::Error::msg)?;
        Ok(json!({ "menu": names }))
    }

    fn look(&self, app: &str) -> Result<Value> {
        screen_look(app)
    }

    fn picture_origin(&self) -> (f64, f64) {
        last_origin()
    }
}

static ASKED_SYSTEM: AtomicBool = AtomicBool::new(false);

fn ensure_trusted() -> Result<()> {
    if trusted() {
        return Ok(());
    }
    let first = ASKED_SYSTEM
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_ok();
    if first {
        // The system dialog only appears when this check runs on the main thread.
        prompt_trust_on_main();
    }
    if trusted() {
        return Ok(());
    }
    if first {
        #[cfg(target_os = "macos")]
        proto::reveal_accessibility_settings();
        bail!("系统设置已经打开。把这个应用的开关打开，然后回到这里再说一次。这一步不要重复点击。");
    }
    bail!("还没有允许。开关打开之前不要再点。");
}

fn prompt_trust_on_main() {
    #[cfg(target_os = "macos")]
    {
        let (tx, rx) = std::sync::mpsc::channel::<bool>();
        let tx = Box::new(tx);
        unsafe {
            dispatch_async_f(
                &raw const _dispatch_main_q as *mut std::ffi::c_void,
                Box::into_raw(tx) as *mut std::ffi::c_void,
                prompt_on_main,
            );
        }
        let _ = rx.recv_timeout(Duration::from_secs(3));
    }
}

#[cfg(target_os = "macos")]
extern "C" fn prompt_on_main(context: *mut std::ffi::c_void) {
    let trusted = proto::prompt_accessibility();
    let tx = unsafe { Box::from_raw(context as *mut std::sync::mpsc::Sender<bool>) };
    let _ = tx.send(trusted);
}

#[cfg(target_os = "macos")]
extern "C" {
    static _dispatch_main_q: std::ffi::c_void;
    fn dispatch_async_f(
        queue: *mut std::ffi::c_void,
        context: *mut std::ffi::c_void,
        work: extern "C" fn(*mut std::ffi::c_void),
    );
}

fn one_line(label: &str) -> String {
    let joined = label.split_whitespace().collect::<Vec<_>>().join(" ");
    let cut: String = joined.chars().take(120).collect();
    if cut.chars().count() < joined.chars().count() {
        format!("{cut}…")
    } else {
        cut
    }
}

struct Look {
    text: String,
    frame: Option<(f64, f64, f64, f64)>,
}

fn screen_look(app: &str) -> Result<Value> {
    let privacy = agent_doctor_core::computer_prefs::load_computer_privacy();
    let want = app.trim();
    if !want.is_empty() && privacy.is_app_excluded(want) {
        bail!("「{want}」在隐私保护名单里，不会读取或截图。");
    }
    #[cfg(target_os = "macos")]
    {
        if !want.is_empty() && privacy.strict_single_app {
            let found = unsafe { app_element_named(want) };
            match found {
                Some(el) => unsafe { CFRelease(el) },
                None => {
                    bail!("找不到「{want}」的窗口，隐私单应用模式下不会截取整个屏幕。");
                }
            }
        }
        if let Some(front_name) = front_app_title() {
            if want.is_empty() && privacy.is_app_excluded(&front_name) {
                bail!("当前前台是「{front_name}」（隐私保护名单内），不会读取或截图。");
            }
        }
    }
    // A missing picture must fail the tool. Returning the menu names alone
    // makes the assistant click without seeing the screen.
    let shot = capture_png(app)?;
    #[cfg(target_os = "macos")]
    if privacy.has_any_exclusion() {
        mask_excluded_windows(&shot, &privacy);
    }
    let look = look_text(app)?;
    proto::remember_field(window_has_field(&look.text));
    let (shot, cropped) = fit_window(shot, &look);
    if let Some(print) = proto::shot_fingerprint(&shot.path) {
        proto::remember_print(print);
    }
    let text = proto::look_text(&shot, cropped, &look.text);
    Ok(proto::look_value(text, &shot))
}

fn look_text(app: &str) -> Result<Look> {
    #[cfg(target_os = "macos")]
    {
        // The other app's main thread owns an open menu and stops answering.
        // Stop asking after a short budget so this read cannot hold the channel.
        with_look_deadline(|| unsafe { ax_look(app) })
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
        bail!("the screen is read on macOS");
    }
}

#[cfg(target_os = "macos")]
unsafe fn ax_look(want: &str) -> Result<Look> {
    let privacy = agent_doctor_core::computer_prefs::load_computer_privacy();
    let app = if want.is_empty() {
        front_app_element()
    } else if privacy.strict_single_app {
        app_element_named(want)
    } else {
        app_element_named(want).or_else(|| front_app_element())
    };
    let Some(app) = app else {
        bail!("could not see the front app");
    };
    let mut out = String::new();
    let mut frame = None;
    if let Some(name) = attr_string(app, "AXTitle").filter(|name| !name.is_empty()) {
        if privacy.is_app_excluded(&name) {
            CFRelease(app);
            bail!("「{name}」在隐私保护名单里，不会读取它的内容。");
        }
        out.push_str(&format!("front app: {name}\n"));
    }
    if let Some(window) = first_ax_window(app) {
        let title = attr_string(window, "AXTitle").unwrap_or_default();
        out.push_str(&format!("window: {title}\n"));
        frame = attr_box(window);
        let mut seen = 0;
        append_controls(&mut out, window, frame, 0, &mut seen);
        CFRelease(window);
    }
    CFRelease(app);
    if let Ok(menus) = ax_menu_text() {
        if !menus.is_empty() {
            out.push_str(&menus);
        }
    }
    Ok(Look { text: out, frame })
}

#[cfg(target_os = "macos")]
const MAX_CONTROL_DEPTH: u8 = 14;
#[cfg(target_os = "macos")]
const MAX_CONTROL_COUNT: i32 = 180;

#[cfg(target_os = "macos")]
fn ax_control_kind(role: &str) -> Option<&'static str> {
    match role {
        "AXButton" | "AXCheckBox" | "AXRadioButton" | "AXPopUpButton" | "AXMenuButton"
        | "AXTab" | "AXTabButton" | "AXLink" | "AXMenuItem" => Some("button"),
        "AXTextField" | "AXTextArea" | "AXSearchField" | "AXComboBox" => Some("text field"),
        "AXRow" | "AXCell" => Some("row"),
        "AXStaticText" => Some("text"),
        _ => None,
    }
}

#[cfg(target_os = "macos")]
fn box_outside_window(
    el_box: (f64, f64, f64, f64),
    window_frame: Option<(f64, f64, f64, f64)>,
) -> bool {
    let Some((wx, wy, ww, wh)) = window_frame else {
        return false;
    };
    if ww <= 1.0 || wh <= 1.0 {
        return false;
    }
    let (x, y, w, h) = el_box;
    x + w < wx - 2.0 || x > wx + ww + 2.0 || y + h < wy - 2.0 || y > wy + wh + 2.0
}

#[cfg(target_os = "macos")]
unsafe fn append_controls(
    out: &mut String,
    el: *const std::ffi::c_void,
    window_frame: Option<(f64, f64, f64, f64)>,
    depth: u8,
    seen: &mut i32,
) {
    if depth > MAX_CONTROL_DEPTH || *seen >= MAX_CONTROL_COUNT || look_budget_spent() {
        return;
    }
    let Some(children) = copy_attr(el, "AXChildren") else {
        return;
    };
    let count = CFArrayGetCount(children);
    for i in 0..count {
        if *seen >= MAX_CONTROL_COUNT || look_budget_spent() {
            break;
        }
        let child = CFArrayGetValueAtIndex(children, i);
        if child.is_null() {
            continue;
        }
        let role = attr_string(child, "AXRole").unwrap_or_default();
        if role == "AXMenu" || role == "AXMenuBar" {
            continue;
        }
        // Never read values or descend into password fields.
        let is_secure = role == "AXSecureTextField"
            || attr_string(child, "AXSubrole").as_deref() == Some("AXSecureTextField");
        if is_secure {
            if let Some((left, top, width, height)) = attr_box(child) {
                if width > 1.0
                    && height > 1.0
                    && !box_outside_window((left, top, width, height), window_frame)
                {
                    *seen += 1;
                    let (x, y) = shot_point(left + width / 2.0, top + height / 2.0);
                    out.push_str(&format!("password field\t[密码已隐藏]\t{x}\t{y}\n"));
                }
            }
            continue;
        }
        // Skip scrolled-out rows/cells completely so long chat lists do not
        // exhaust the control budget before visible rows and inputs are seen.
        let child_box = if matches!(role.as_str(), "AXRow" | "AXCell") {
            let b = attr_box(child);
            if let Some(b) = b {
                if b.2 <= 1.0 || b.3 <= 1.0 || box_outside_window(b, window_frame) {
                    continue;
                }
            }
            b
        } else {
            None
        };
        if let Some(kind) = ax_control_kind(&role) {
            let label = attr_string(child, "AXTitle")
                .filter(|label| !label.is_empty())
                .or_else(|| attr_string(child, "AXDescription"))
                .filter(|label| !label.is_empty())
                .or_else(|| attr_string(child, "AXValue"))
                .filter(|label| !label.is_empty())
                .or_else(|| attr_string(child, "AXPlaceholderValue"))
                .unwrap_or_default();
            if !label.is_empty() {
                let bounds = child_box.or_else(|| attr_box(child));
                if let Some((left, top, width, height)) = bounds {
                    if width > 1.0
                        && height > 1.0
                        && !box_outside_window((left, top, width, height), window_frame)
                    {
                        let label = one_line(&label);
                        *seen += 1;
                        let (x, y) = shot_point(left + width / 2.0, top + height / 2.0);
                        out.push_str(&format!("{kind}\t{label}\t{x}\t{y}\n"));
                    }
                }
            }
        }
        append_controls(out, child, window_frame, depth + 1, seen);
    }
    CFRelease(children);
}

#[cfg(target_os = "macos")]
unsafe fn app_element_named(name: &str) -> Option<*const std::ffi::c_void> {
    let pid = crate::contrl::named_app_pid(name)?;
    limit_element(AXUIElementCreateApplication(pid))
}

#[cfg(target_os = "macos")]
fn named_window_ready(name: &str) -> bool {
    crate::contrl::window_state(name).is_ok() || window_id_for_app(name).is_some()
}

fn wait_for_named_window(name: &str) -> bool {
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(4) {
        if named_window_ready(name) {
            return true;
        }
        thread::sleep(Duration::from_millis(150));
    }
    named_window_ready(name)
}

fn try_cua_open(args: &Value) -> Option<Value> {
    let name = args.get("app").and_then(Value::as_str).unwrap_or("").trim();
    if name.is_empty() || name.contains(['"', '\n', '\r']) {
        return None;
    }
    #[cfg(target_os = "macos")]
    {
        let apps = installed_apps(name);
        let app = pick_named_app(name, &apps)?;
        if agent_doctor_core::computer_prefs::effective_computer_mode()
            == agent_doctor_core::computer_prefs::ComputerMode::Background
        {
            return None;
        }
        if !crate::contrl::cua::launch(app.bundle_id.as_deref(), name) {
            return None;
        }
        Some(json!({ "opened": name, "path": app.path, "bundleId": app.bundle_id }))
    }
    #[cfg(not(target_os = "macos"))]
    {
        if !crate::contrl::cua::launch(None, name) {
            return None;
        }
        Some(json!({ "opened": name }))
    }
}

fn app_names() -> Result<Vec<String>> {
    #[cfg(target_os = "macos")]
    {
        crate::contrl::list_apps().map_err(anyhow::Error::msg)
    }
    #[cfg(not(target_os = "macos"))]
    {
        bail!("apps are listed on macOS");
    }
}

struct NamedApp {
    names: Vec<String>,
    path: String,
    bundle_id: Option<String>,
}

/// Exact name only. 微信 must not open 微信开发者工具.
fn pick_named_app<'a>(query: &str, apps: &'a [NamedApp]) -> Option<&'a NamedApp> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return None;
    }
    let mut matches: Vec<&NamedApp> = apps
        .iter()
        .filter(|app| {
            app.names
                .iter()
                .any(|name| name.trim().to_lowercase() == query)
        })
        .collect();
    matches.sort_by_key(|app| {
        let in_applications = if app.path.starts_with("/Applications/") {
            0
        } else {
            1
        };
        (in_applications, app.path.len())
    });
    matches.into_iter().next()
}

fn open_named_app(name: &str) -> Result<Value> {
    #[cfg(target_os = "macos")]
    {
        let name = name.trim();
        if name.is_empty() {
            bail!("说一下要打开的应用名字。");
        }
        if name.contains(['"', '\n', '\r']) {
            bail!("应用名字里不要带引号。");
        }
        let apps = installed_apps(name);
        let Some(app) = pick_named_app(name, &apps) else {
            bail!("没有找到叫「{name}」的应用。");
        };
        let background = agent_doctor_core::computer_prefs::effective_computer_mode()
            == agent_doctor_core::computer_prefs::ComputerMode::Background;
        let status = if background {
            crate::contrl::apps_open_background(app.bundle_id.as_deref(), &app.path)
        } else {
            crate::contrl::bring_to_front(app.bundle_id.as_deref(), &app.path)
        }
        .context("打不开这个应用")?;
        if !status.success() {
            bail!("没有打开「{name}」。");
        }
        if background {
            if !wait_for_named_window(name) {
                let _ = crate::contrl::reveal_windows_in_background(name);
                let _ = crate::contrl::apps_open_background(app.bundle_id.as_deref(), &app.path);
                if !wait_for_named_window(name) {
                    bail!("打开了「{name}」，但还没有看到窗口。");
                }
            }
        }
        Ok(json!({ "opened": name, "path": app.path, "bundleId": app.bundle_id }))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = name;
        bail!("按名字打开应用目前只在 Mac 上。");
    }
}

#[cfg(target_os = "macos")]
fn installed_apps(query: &str) -> Vec<NamedApp> {
    let mut apps = Vec::new();
    let mut push_path = |path: String| {
        let path = path.trim().trim_end_matches('/').to_string();
        if !path.ends_with(".app") || apps.iter().any(|app: &NamedApp| app.path == path) {
            return;
        }
        let stem = path
            .rsplit('/')
            .next()
            .unwrap_or("")
            .trim_end_matches(".app")
            .to_string();
        let mut names = vec![stem];
        if let Some(display) = spotlight_value(&path, "kMDItemDisplayName") {
            if !names.iter().any(|name| name == &display) {
                names.push(display);
            }
        }
        let bundle_id = spotlight_value(&path, "kMDItemCFBundleIdentifier");
        apps.push(NamedApp {
            names,
            path,
            bundle_id,
        });
    };
    for path in spotlight_apps(query) {
        push_path(path);
    }
    for path in running_app_paths() {
        push_path(path);
    }
    apps
}

#[cfg(target_os = "macos")]
fn spotlight_apps(query: &str) -> Vec<String> {
    let mut found = Vec::new();
    let queries = [
        format!(
            "kMDItemContentTypeTree == 'com.apple.application-bundle' && kMDItemDisplayName == '{query}'cd"
        ),
        format!(
            "kMDItemContentTypeTree == 'com.apple.application-bundle' && kMDItemFSName == '{query}.app'cd"
        ),
    ];
    for query in queries {
        // raw-spawn-ok: macOS Spotlight probe, output captured
        let output = std::process::Command::new("/usr/bin/mdfind")
            .arg(&query)
            .output();
        let Ok(output) = output else {
            continue;
        };
        if !output.status.success() {
            continue;
        }
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            let line = line.trim();
            if line.ends_with(".app") {
                found.push(line.to_string());
            }
        }
    }
    found
}

#[cfg(target_os = "macos")]
fn spotlight_value(path: &str, field: &str) -> Option<String> {
    // raw-spawn-ok: macOS Spotlight metadata probe, output captured
    let output = std::process::Command::new("/usr/bin/mdls")
        .args(["-name", field, "-raw", path])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if text.is_empty() || text == "(null)" {
        None
    } else {
        Some(text)
    }
}

#[cfg(target_os = "macos")]
fn running_app_paths() -> Vec<String> {
    let mut paths = Vec::new();
    let mut pids = vec![0i32; 1024];
    let bytes = unsafe {
        proc_listpids(
            1,
            0,
            pids.as_mut_ptr() as *mut std::ffi::c_void,
            (pids.len() * 4) as i32,
        )
    };
    if bytes <= 0 {
        return paths;
    }
    let count = (bytes as usize / 4).min(pids.len());
    for pid in pids.into_iter().take(count) {
        if pid <= 0 || paths.len() >= 80 {
            continue;
        }
        let mut buf = vec![0u8; 4096];
        let n = unsafe {
            proc_pidpath(
                pid,
                buf.as_mut_ptr() as *mut std::ffi::c_void,
                buf.len() as u32,
            )
        };
        if n <= 0 {
            continue;
        }
        let path = unsafe {
            std::ffi::CStr::from_ptr(buf.as_ptr() as *const std::ffi::c_char).to_string_lossy()
        };
        let Some(bundle) = path.split(".app/").next() else {
            continue;
        };
        let app = format!("{bundle}.app");
        if !paths.iter().any(|have| have == &app) {
            paths.push(app);
        }
    }
    paths
}

fn capture_png(app: &str) -> Result<proto::Shot> {
    #[cfg(target_os = "macos")]
    {
        if !unsafe { CGPreflightScreenCaptureAccess() } {
            static ASKED_SCREEN: AtomicBool = AtomicBool::new(false);
            if ASKED_SCREEN
                .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
            {
                unsafe { CGRequestScreenCaptureAccess() };
            }
            bail!(
                "还没有允许录制屏幕。打开系统设置里的「录屏与系统录音」，打开这个应用的开关，然后完全退出再打开。开关打开之前不要再点屏幕。"
            );
        }
        let background = agent_doctor_core::computer_prefs::effective_computer_mode()
            == agent_doctor_core::computer_prefs::ComputerMode::Background;
        if background && !app.trim().is_empty() {
            if let Some(shot) = capture_app_window(app) {
                return Ok(shot);
            }
            bail!("没有看到「{}」的窗口。", app.trim());
        }
        let display = display_for_app(app);
        let shot = capture_rect(
            display.origin_x,
            display.origin_y,
            display.width,
            display.height,
            Some(display.id),
        )?;
        remember_origin(display.origin_x, display.origin_y);
        remember_size(display.width, display.height);
        Ok(shot)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
        bail!("the screen is captured on macOS");
    }
}

/// Every display for the chat screenshot picker, one overlay window each.
/// Capture keeps CG coordinates, but the picker is placed in the space tauri
/// positions windows in: x matches CG, y is measured from the top of the
/// global desktop box, so a screen parked above the main one shifts every y
/// down by its height. Without that shift the picker for such a screen is
/// placed past the top of the desktop and never seen.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn capture_screen_displays() -> Vec<proto::DisplayBox> {
    #[cfg(target_os = "macos")]
    {
        let displays = active_displays();
        let top_shift = displays
            .iter()
            .map(|display| display.origin_y)
            .fold(f64::MAX, f64::min)
            .min(0.0);
        displays
            .iter()
            .map(|display| proto::DisplayBox {
                id: display.id,
                origin_x: display.origin_x,
                origin_y: display.origin_y,
                width: display.width,
                height: display.height,
                place_x: display.origin_x,
                place_y: display.origin_y - top_shift,
                scale: display_scale(display.id),
            })
            .collect()
    }
    #[cfg(not(target_os = "macos"))]
    {
        Vec::new()
    }
}

/// Grab one region off the live screen for the chat screenshot picker. The
/// picker floats over every space, so whatever the person landed on — another
/// desktop, a full-screen app — is what gets captured. `display` and the rect
/// are in CG global points.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn capture_screen_region(
    display: proto::DisplayBox,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> Result<String, String> {
    #[cfg(target_os = "macos")]
    {
        if !unsafe { CGPreflightScreenCaptureAccess() } {
            static ASKED_SCREEN: AtomicBool = AtomicBool::new(false);
            if ASKED_SCREEN
                .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
            {
                unsafe { CGRequestScreenCaptureAccess() };
            }
            return Err(
                "还没有允许录制屏幕。打开系统设置里的「录屏与系统录音」，打开这个应用的开关，然后完全退出再打开。开关打开之前不要再点屏幕。"
                    .to_string(),
            );
        }
        let shot = capture_rect(
            display.origin_x + x,
            display.origin_y + y,
            width,
            height,
            Some(display.id),
        )
        .map_err(|err| err.to_string())?;
        Ok(shot.path)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (display, x, y, width, height);
        Err("the screen is captured on macOS".to_string())
    }
}

#[cfg(target_os = "macos")]
fn owner_matches(owner: &str, want: &str) -> bool {
    let owner = owner.trim();
    let want = want.trim();
    if owner.eq_ignore_ascii_case(want) || owner == want {
        return true;
    }
    const PAIRS: &[(&str, &str)] = &[
        ("微信", "WeChat"),
        ("企业微信", "WeCom"),
        ("备忘录", "Notes"),
        ("访达", "Finder"),
        ("邮件", "Mail"),
        ("日历", "Calendar"),
        ("短信", "Messages"),
        ("计算器", "Calculator"),
        ("Safari浏览器", "Safari"),
    ];
    PAIRS.iter().any(|(zh, en)| {
        (owner == *zh || owner.eq_ignore_ascii_case(en))
            && (want == *zh || want.eq_ignore_ascii_case(en))
    })
}

/// Capture one app window without bringing it forward. Covered windows still
/// have their own picture, so the person's current window stays in front.
#[cfg(target_os = "macos")]
fn capture_app_window(app: &str) -> Option<proto::Shot> {
    let (window_id, x, y, width, height) = window_id_for_app(app)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let path = format!("/tmp/agent-doctor-screen-{stamp}.png");
    if !screencapture_window(window_id, &path) && !capture_window_image(window_id, &path) {
        let _ = fs::remove_file(&path);
        return None;
    }
    let (px_w, px_h) = png_size(&path)?;
    let pt_w = width.round().max(1.0);
    let pt_h = height.round().max(1.0);
    let scale = if px_w > 0 && pt_w > 0.0 {
        px_w as f64 / pt_w
    } else {
        1.0
    };
    remember_origin(x, y);
    remember_size(width, height);
    Some(proto::Shot {
        path,
        pixels: (px_w, px_h),
        points: (pt_w as i64, pt_h as i64),
        scale,
    })
}

#[cfg(target_os = "macos")]
fn screencapture_window(window_id: u32, path: &str) -> bool {
    let mut child = match std::process::Command::new("/usr/sbin/screencapture")
        .args(["-x", "-l", &window_id.to_string(), path])
        .spawn()
    {
        Ok(child) => child,
        Err(_) => return false,
    };
    let started = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success() && png_size(path).is_some(),
            Ok(None) => {}
            Err(_) => return false,
        }
        if started.elapsed() > Duration::from_secs(3) {
            let _ = child.kill();
            let _ = child.wait();
            return false;
        }
        thread::sleep(Duration::from_millis(40));
    }
}

/// Covered and off-Space windows still have their own pixels.
#[cfg(target_os = "macos")]
fn capture_window_image(window_id: u32, path: &str) -> bool {
    unsafe {
        let image = CGWindowListCreateImage(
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
            1,
        );
        if image.is_null() {
            return false;
        }
        let wrote = write_cgimage_png(image, path);
        CFRelease(image);
        wrote
    }
}

#[cfg(target_os = "macos")]
unsafe fn write_cgimage_png(image: *const std::ffi::c_void, path: &str) -> bool {
    let bytes = path.as_bytes();
    let url = CFURLCreateFromFileSystemRepresentation(
        std::ptr::null(),
        bytes.as_ptr(),
        bytes.len() as isize,
        false,
    );
    if url.is_null() {
        return false;
    }
    let Some(kind) = cf_string("public.png") else {
        CFRelease(url);
        return false;
    };
    let dest = CGImageDestinationCreateWithURL(url, kind, 1, std::ptr::null());
    CFRelease(kind);
    CFRelease(url);
    if dest.is_null() {
        return false;
    }
    CGImageDestinationAddImage(dest, image, std::ptr::null());
    let ok = CGImageDestinationFinalize(dest) != 0;
    CFRelease(dest);
    ok && png_size(path).is_some()
}

#[cfg(target_os = "macos")]
fn window_id_for_app(app: &str) -> Option<(u32, f64, f64, f64, f64)> {
    // All windows except desktop chrome, including covered and other Spaces.
    const OPTIONS: u32 = 16;
    unsafe {
        let list = CGWindowListCopyWindowInfo(OPTIONS, 0);
        if list.is_null() {
            return None;
        }
        let owner_key = cf_string("kCGWindowOwnerName")?;
        let bounds_key = cf_string("kCGWindowBounds")?;
        let layer_key = cf_string("kCGWindowLayer")?;
        let id_key = cf_string("kCGWindowNumber")?;
        let mut best: Option<(u32, f64, f64, f64, f64, f64)> = None;
        let count = CFArrayGetCount(list);
        for i in 0..count {
            let dict = CFArrayGetValueAtIndex(list, i);
            if dict.is_null() {
                continue;
            }
            let layer_val = CFDictionaryGetValue(dict, layer_key);
            if !layer_val.is_null() {
                let mut layer: i64 = 0;
                if CFNumberGetValue(
                    layer_val,
                    4,
                    &mut layer as *mut i64 as *mut std::ffi::c_void,
                ) && layer != 0
                {
                    continue;
                }
            }
            let owner_val = CFDictionaryGetValue(dict, owner_key);
            if owner_val.is_null() {
                continue;
            }
            let Some(owner) = cf_string_value(owner_val) else {
                continue;
            };
            if !owner_matches(&owner, app) {
                continue;
            }
            let id_val = CFDictionaryGetValue(dict, id_key);
            let bounds_val = CFDictionaryGetValue(dict, bounds_key);
            if id_val.is_null() || bounds_val.is_null() {
                continue;
            }
            let mut window_id: i64 = 0;
            if !CFNumberGetValue(
                id_val,
                4,
                &mut window_id as *mut i64 as *mut std::ffi::c_void,
            ) || window_id <= 0
            {
                continue;
            }
            let mut rect = CGRect {
                origin: CGPoint { x: 0.0, y: 0.0 },
                size: CGSize {
                    width: 0.0,
                    height: 0.0,
                },
            };
            if !CGRectMakeWithDictionaryRepresentation(bounds_val, &mut rect)
                || rect.size.width <= 1.0
                || rect.size.height <= 1.0
            {
                continue;
            }
            let area = rect.size.width * rect.size.height;
            let better = best
                .as_ref()
                .map(|(_, _, _, _, _, best_area)| area > *best_area)
                .unwrap_or(true);
            if better {
                best = Some((
                    window_id as u32,
                    rect.origin.x,
                    rect.origin.y,
                    rect.size.width,
                    rect.size.height,
                    area,
                ));
            }
        }
        CFRelease(owner_key);
        CFRelease(bounds_key);
        CFRelease(layer_key);
        CFRelease(id_key);
        CFRelease(list);
        best.map(|(id, x, y, w, h, _)| (id, x, y, w, h))
    }
}

#[cfg(target_os = "macos")]
fn capture_rect(
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    display_id: Option<u32>,
) -> Result<proto::Shot> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let path = format!("/tmp/agent-doctor-screen-{stamp}.png");
    let pt_w = width.round().max(1.0);
    let pt_h = height.round().max(1.0);
    let rect = format!(
        "{},{},{},{}",
        x.round() as i64,
        y.round() as i64,
        pt_w as i64,
        pt_h as i64
    );
    // raw-spawn-ok: macOS silent screenshot (-x), file output
    let mut child = std::process::Command::new("/usr/sbin/screencapture")
        .args(["-x", "-R", &rect, &path])
        .spawn()
        .context("could not capture the screen")?;
    let started = std::time::Instant::now();
    loop {
        if let Some(status) = child.try_wait().context("could not capture the screen")? {
            if !status.success() {
                bail!("could not capture the screen");
            }
            break;
        }
        if started.elapsed() > Duration::from_secs(3) {
            let _ = child.kill();
            let _ = child.wait();
            bail!("screenshot took too long");
        }
        thread::sleep(Duration::from_millis(40));
    }
    let (px_w, px_h) = png_size(&path).unwrap_or((0, 0));
    let display_scale = display_id.map(display_scale).unwrap_or(1.0);
    let scale = if px_w > 0 && pt_w > 0.0 {
        px_w as f64 / pt_w
    } else {
        display_scale
    };
    Ok(proto::Shot {
        path,
        pixels: (px_w, px_h),
        points: (pt_w as i64, pt_h as i64),
        scale,
    })
}

fn fit_window(shot: proto::Shot, look: &Look) -> (proto::Shot, bool) {
    #[cfg(target_os = "macos")]
    {
        if window_has_control(&look.text) {
            return (shot, false);
        }
        let Some(frame) = look.frame else {
            return (shot, false);
        };
        crop_shot_to_window(shot, frame)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = look;
        (shot, false)
    }
}

#[cfg(target_os = "macos")]
fn front_app_title() -> Option<String> {
    unsafe {
        let app = front_app_element()?;
        let name = attr_string(app, "AXTitle").filter(|s| !s.is_empty());
        CFRelease(app);
        name
    }
}

#[cfg(target_os = "macos")]
fn mask_excluded_windows(
    shot: &proto::Shot,
    privacy: &agent_doctor_core::computer_prefs::ComputerPrivacy,
) {
    let rects = excluded_window_rects(privacy);
    if rects.is_empty() {
        return;
    }
    let Ok(img) = image::open(&shot.path) else {
        return;
    };
    let mut rgba = img.to_rgba8();
    let (origin_x, origin_y) = last_origin();
    let pic = crate::geom::Picture {
        origin_x,
        origin_y,
        scale: shot.scale,
        pixel_w: shot.pixels.0,
        pixel_h: shot.pixels.1,
    };
    let mut painted = false;
    for (x, y, w, h) in rects {
        if let Some((px, py, pw, ph)) = crop_pixels(pic, x, y, w, h) {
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
    if painted {
        let _ = rgba.save(&shot.path);
    }
}

#[cfg(target_os = "macos")]
fn excluded_window_rects(
    privacy: &agent_doctor_core::computer_prefs::ComputerPrivacy,
) -> Vec<(f64, f64, f64, f64)> {
    // kCGWindowListOptionOnScreenOnly (1) | kCGWindowListExcludeDesktopElements (16)
    const OPTIONS: u32 = 1 | 16;
    let mut rects = Vec::new();
    unsafe {
        let list = CGWindowListCopyWindowInfo(OPTIONS, 0);
        if list.is_null() {
            return rects;
        }
        let owner_key = cf_string("kCGWindowOwnerName");
        let bounds_key = cf_string("kCGWindowBounds");
        let layer_key = cf_string("kCGWindowLayer");
        if let (Some(ok), Some(bk), Some(lk)) = (owner_key, bounds_key, layer_key) {
            let count = CFArrayGetCount(list);
            for i in 0..count {
                let dict = CFArrayGetValueAtIndex(list, i);
                if dict.is_null() {
                    continue;
                }
                let layer_val = CFDictionaryGetValue(dict, lk);
                if !layer_val.is_null() {
                    let mut layer: i64 = 0;
                    if CFNumberGetValue(
                        layer_val,
                        4,
                        &mut layer as *mut i64 as *mut std::ffi::c_void,
                    ) && layer != 0
                    {
                        continue;
                    }
                }
                let owner_val = CFDictionaryGetValue(dict, ok);
                if owner_val.is_null() {
                    continue;
                }
                let Some(owner) = cf_string_value(owner_val) else {
                    continue;
                };
                if !privacy.is_app_excluded(&owner) {
                    continue;
                }
                let bounds_val = CFDictionaryGetValue(dict, bk);
                if bounds_val.is_null() {
                    continue;
                }
                let mut rect = CGRect {
                    origin: CGPoint { x: 0.0, y: 0.0 },
                    size: CGSize {
                        width: 0.0,
                        height: 0.0,
                    },
                };
                if CGRectMakeWithDictionaryRepresentation(bounds_val, &mut rect)
                    && rect.size.width > 1.0
                    && rect.size.height > 1.0
                {
                    rects.push((
                        rect.origin.x,
                        rect.origin.y,
                        rect.size.width,
                        rect.size.height,
                    ));
                }
            }
            CFRelease(ok);
            CFRelease(bk);
            CFRelease(lk);
        }
        CFRelease(list);
    }
    rects
}

#[cfg(target_os = "macos")]
fn crop_shot_to_window(shot: proto::Shot, frame: (f64, f64, f64, f64)) -> (proto::Shot, bool) {
    let (origin_x, origin_y) = last_origin();
    let Some((x, y, width, height)) = crop_pixels(
        crate::geom::Picture {
            origin_x,
            origin_y,
            scale: shot.scale,
            pixel_w: shot.pixels.0,
            pixel_h: shot.pixels.1,
        },
        frame.0,
        frame.1,
        frame.2,
        frame.3,
    ) else {
        return (shot, false);
    };
    let Ok(image) = image::open(&shot.path) else {
        return (shot, false);
    };
    let cropped = image.crop_imm(x, y, width, height);
    if cropped.save(&shot.path).is_err() {
        return (shot, false);
    }
    let scale = if shot.scale > 0.0 { shot.scale } else { 1.0 };
    let vis_x = origin_x + f64::from(x) / scale;
    let vis_y = origin_y + f64::from(y) / scale;
    let vis_w = (f64::from(width) / scale).round().max(1.0);
    let vis_h = (f64::from(height) / scale).round().max(1.0);
    remember_origin(vis_x, vis_y);
    remember_size(vis_w, vis_h);
    let pixels = png_size(&shot.path).unwrap_or((i64::from(width), i64::from(height)));
    (
        proto::Shot {
            path: shot.path,
            pixels,
            points: (vis_w as i64, vis_h as i64),
            scale,
        },
        true,
    )
}

#[cfg(target_os = "macos")]
fn png_size(path: &str) -> Option<(i64, i64)> {
    let bytes = fs::read(path).ok()?;
    if bytes.len() < 24 || &bytes[0..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let width = i64::from(u32::from_be_bytes(bytes[16..20].try_into().ok()?));
    let height = i64::from(u32::from_be_bytes(bytes[20..24].try_into().ok()?));
    Some((width, height))
}

#[cfg(target_os = "macos")]
fn display_scale(id: u32) -> f64 {
    unsafe {
        let bounds = CGDisplayBounds(id);
        let pixels = CGDisplayPixelsWide(id) as f64;
        let width = bounds.size.width;
        if width > 0.0 {
            pixels / width
        } else {
            1.0
        }
    }
}

#[cfg(target_os = "macos")]
struct MacDisplay {
    id: u32,
    origin_x: f64,
    origin_y: f64,
    width: f64,
    height: f64,
}

#[cfg(target_os = "macos")]
fn display_for_app(app: &str) -> MacDisplay {
    let anchor = unsafe { window_anchor(app) };
    let displays = active_displays();
    if let Some((x, y)) = anchor {
        if let Some(display) = displays.iter().find(|display| display.contains(x, y)) {
            return display.clone();
        }
    }
    displays
        .into_iter()
        .find(|display| display.id == unsafe { CGMainDisplayID() })
        .unwrap_or_else(main_display)
}

#[cfg(target_os = "macos")]
fn active_displays() -> Vec<MacDisplay> {
    let mut ids = [0u32; 16];
    let mut count = 0u32;
    let err = unsafe { CGGetActiveDisplayList(16, ids.as_mut_ptr(), &mut count) };
    if err != 0 || count == 0 {
        return vec![main_display()];
    }
    ids.iter()
        .take(count as usize)
        .map(|id| display_from(*id))
        .collect()
}

#[cfg(target_os = "macos")]
fn main_display() -> MacDisplay {
    display_from(unsafe { CGMainDisplayID() })
}

#[cfg(target_os = "macos")]
fn display_from(id: u32) -> MacDisplay {
    let bounds = unsafe { CGDisplayBounds(id) };
    MacDisplay {
        id,
        origin_x: bounds.origin.x,
        origin_y: bounds.origin.y,
        width: bounds.size.width,
        height: bounds.size.height,
    }
}

#[cfg(target_os = "macos")]
impl MacDisplay {
    fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.origin_x
            && y >= self.origin_y
            && x < self.origin_x + self.width
            && y < self.origin_y + self.height
    }
}

#[cfg(target_os = "macos")]
impl Clone for MacDisplay {
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            origin_x: self.origin_x,
            origin_y: self.origin_y,
            width: self.width,
            height: self.height,
        }
    }
}

/// Top-left of the display captured by the latest screenshot. Clicks from the
/// model are points inside that picture, so they are shifted back to the desktop.
#[cfg(target_os = "macos")]
static LAST_ORIGIN: Mutex<(f64, f64)> = Mutex::new((0.0, 0.0));
static LAST_SIZE: Mutex<(f64, f64)> = Mutex::new((0.0, 0.0));

#[cfg(target_os = "macos")]
fn remember_origin(x: f64, y: f64) {
    *LAST_ORIGIN.lock().unwrap_or_else(|err| err.into_inner()) = (x, y);
}

#[cfg(target_os = "macos")]
fn last_origin() -> (f64, f64) {
    *LAST_ORIGIN.lock().unwrap_or_else(|err| err.into_inner())
}

#[cfg(not(target_os = "macos"))]
fn last_origin() -> (f64, f64) {
    (0.0, 0.0)
}

fn remember_size(width: f64, height: f64) {
    *LAST_SIZE.lock().unwrap_or_else(|err| err.into_inner()) = (width, height);
}

fn require_point(x: f64, y: f64) -> Result<()> {
    let (width, height) = last_size();
    if width <= 0.0 || height <= 0.0 {
        bail!("先看一下屏幕，再说要点哪里。");
    }
    if !point_inside(x, y, width, height) {
        bail!("这个位置不在刚才的画面里。先看一眼屏幕，再用画面里的点。");
    }
    Ok(())
}

fn last_size() -> (f64, f64) {
    *LAST_SIZE.lock().unwrap_or_else(|err| err.into_inner())
}

/// The verification shot after a click: whatever the last picture showed.
fn confirm_click() -> Result<()> {
    confirm_click_for("")
}

fn confirm_click_for(app: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        let background = agent_doctor_core::computer_prefs::effective_computer_mode()
            == agent_doctor_core::computer_prefs::ComputerMode::Background;
        let named = app.trim();
        let target = if !named.is_empty() {
            named.to_string()
        } else {
            proto::last_app()
        };
        if background && !target.is_empty() {
            let before = crate::contrl::window_print(&target);
            return proto::confirm_app_click(
                || {
                    capture_app_window(&target)
                        .ok_or_else(|| anyhow::anyhow!("没有看到「{target}」的窗口。"))
                },
                &before,
                || crate::contrl::window_print(&target),
            );
        }
        proto::confirm_picture(|| {
            let (origin_x, origin_y) = last_origin();
            let (width, height) = last_size();
            capture_rect(origin_x, origin_y, width, height, None)
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
        Ok(())
    }
}

#[cfg(target_os = "macos")]
fn shot_point(x: f64, y: f64) -> (i64, i64) {
    let (origin_x, origin_y) = last_origin();
    ((x - origin_x).round() as i64, (y - origin_y).round() as i64)
}

#[cfg(target_os = "macos")]
unsafe fn window_anchor(want: &str) -> Option<(f64, f64)> {
    let app = if want.is_empty() {
        front_app_element()
    } else {
        app_element_named(want).or_else(|| front_app_element())
    }?;
    let center = first_ax_window(app).and_then(|window| {
        let center = attr_center(window);
        CFRelease(window);
        center
    });
    CFRelease(app);
    center
}

#[cfg(target_os = "macos")]
unsafe fn first_ax_window(app: *const std::ffi::c_void) -> Option<*const std::ffi::c_void> {
    if let Some(windows) = copy_attr(app, "AXWindows") {
        let window = if CFArrayGetCount(windows) > 0 {
            let window = CFArrayGetValueAtIndex(windows, 0);
            if window.is_null() {
                None
            } else {
                CFRetain(window);
                Some(window)
            }
        } else {
            None
        };
        CFRelease(windows);
        if window.is_some() {
            return window;
        }
    }
    if let Some(window) =
        copy_attr(app, "AXFocusedWindow").or_else(|| copy_attr(app, "AXMainWindow"))
    {
        return Some(window);
    }
    let children = copy_attr(app, "AXChildren")?;
    let count = CFArrayGetCount(children).min(16);
    let mut found = None;
    for i in 0..count {
        let child = CFArrayGetValueAtIndex(children, i);
        if child.is_null() {
            continue;
        }
        let role = attr_string(child, "AXRole").unwrap_or_default();
        if role == "AXWindow" || role == "AXSheet" || role == "AXDialog" {
            CFRetain(child);
            found = Some(child);
            break;
        }
    }
    CFRelease(children);
    found
}

fn menu_text() -> Result<String> {
    #[cfg(target_os = "macos")]
    {
        with_look_deadline(|| unsafe { ax_menu_text() })
    }
    #[cfg(not(target_os = "macos"))]
    {
        bail!("menus are read on macOS");
    }
}

#[cfg(target_os = "macos")]
unsafe fn ax_menu_text() -> Result<String> {
    let app = front_app_element();
    let Some(app) = app else {
        bail!("could not see the front app");
    };
    let bar = copy_attr(app, "AXMenuBar");
    CFRelease(app);
    let Some(bar) = bar else {
        bail!("could not see the menu bar");
    };
    let mut out = String::new();
    if let Some(items) = copy_attr(bar, "AXChildren") {
        let count = CFArrayGetCount(items);
        for i in 0..count {
            let item = CFArrayGetValueAtIndex(items, i);
            if item.is_null() {
                continue;
            }
            let Some(name) = attr_string(item, "AXTitle") else {
                continue;
            };
            if name.is_empty() {
                continue;
            }
            let Some((x, y)) = attr_center(item) else {
                continue;
            };
            let (x, y) = shot_point(x, y);
            out.push_str(&format!("menubar\t{name}\t{x}\t{y}\n"));
            if attr_bool(item, "AXSelected") {
                append_open_menu(&mut out, item, &name);
            }
        }
        CFRelease(items);
    }
    CFRelease(bar);
    Ok(out)
}

#[cfg(target_os = "macos")]
unsafe fn front_app_element() -> Option<*const std::ffi::c_void> {
    let mut psn = ProcessSerialNumber { high: 0, low: 0 };
    if GetFrontProcess(&mut psn) == 0 {
        let mut pid = 0i32;
        if GetProcessPID(&psn, &mut pid) == 0 && pid > 0 {
            let app = AXUIElementCreateApplication(pid);
            if let Some(app) = limit_element(app) {
                return Some(app);
            }
        }
    }
    let system = AXUIElementCreateSystemWide();
    if system.is_null() {
        return None;
    }
    let app = copy_attr(system, "AXFocusedApplication");
    CFRelease(system);
    app
}

#[cfg(target_os = "macos")]
#[repr(C)]
struct ProcessSerialNumber {
    high: u32,
    low: u32,
}

#[cfg(target_os = "macos")]
unsafe fn append_open_menu(out: &mut String, item: *const std::ffi::c_void, bar_name: &str) {
    let Some(children) = copy_attr(item, "AXChildren") else {
        return;
    };
    let count = CFArrayGetCount(children);
    for i in 0..count {
        let child = CFArrayGetValueAtIndex(children, i);
        if attr_string(child, "AXRole").as_deref() != Some("AXMenu") {
            continue;
        }
        let Some(entries) = copy_attr(child, "AXChildren") else {
            continue;
        };
        let n = CFArrayGetCount(entries);
        let mut rows = Vec::new();
        for j in 0..n {
            let entry = CFArrayGetValueAtIndex(entries, j);
            if attr_string(entry, "AXRole").as_deref() != Some("AXMenuItem") {
                continue;
            }
            let Some(label) = attr_string(entry, "AXTitle") else {
                continue;
            };
            let Some((left, top, width, height)) = attr_box(entry) else {
                continue;
            };
            rows.push(MenuRow {
                label,
                left,
                top,
                width,
                height,
            });
        }
        for (label, x, y) in place_menu_rows(&rows) {
            let (x, y) = shot_point(x as f64, y as f64);
            out.push_str(&format!("menu\t{bar_name}\t{label}\t{x}\t{y}\n"));
        }
        CFRelease(entries);
    }
    CFRelease(children);
}

struct MenuRow {
    label: String,
    left: f64,
    top: f64,
    width: f64,
    height: f64,
}

/// macOS reports every open menu item at the first item's position. Keep a
/// position that already moved down, and stack the copies under the previous row.
fn place_menu_rows(rows: &[MenuRow]) -> Vec<(String, i64, i64)> {
    let mut out = Vec::new();
    let mut prev: Option<(f64, f64)> = None;
    for row in rows {
        let height = if (10.0..40.0).contains(&row.height) {
            row.height
        } else {
            22.0
        };
        let mut top = row.top;
        if let Some((prev_top, prev_height)) = prev {
            if (top - prev_top).abs() < 4.0 {
                top = prev_top + prev_height;
            }
        }
        if row.label.is_empty() {
            prev = Some((top, height));
            continue;
        }
        prev = Some((top, height));
        let x = (row.left + row.width / 2.0).round() as i64;
        let y = (top + height / 2.0).round() as i64;
        out.push((row.label.clone(), x, y));
    }
    out
}

#[cfg(target_os = "macos")]
unsafe fn attr_box(el: *const std::ffi::c_void) -> Option<(f64, f64, f64, f64)> {
    let pos = copy_attr(el, "AXPosition")?;
    let size = copy_attr(el, "AXSize")?;
    let mut point = CGPoint { x: 0.0, y: 0.0 };
    let mut cg_size = CGSize {
        width: 0.0,
        height: 0.0,
    };
    let ok_pos = AXValueGetValue(pos, 1, &mut point as *mut CGPoint as *mut std::ffi::c_void);
    let ok_size = AXValueGetValue(
        size,
        2,
        &mut cg_size as *mut CGSize as *mut std::ffi::c_void,
    );
    CFRelease(pos);
    CFRelease(size);
    if ok_pos == 0 || ok_size == 0 {
        return None;
    }
    Some((point.x, point.y, cg_size.width, cg_size.height))
}

#[cfg(target_os = "macos")]
unsafe fn attr_center(el: *const std::ffi::c_void) -> Option<(f64, f64)> {
    let (left, top, width, height) = attr_box(el)?;
    Some((left + width / 2.0, top + height / 2.0))
}

#[cfg(target_os = "macos")]
unsafe fn attr_string(el: *const std::ffi::c_void, name: &str) -> Option<String> {
    let value = copy_attr(el, name)?;
    let text = cf_string_value(value);
    CFRelease(value);
    text
}

#[cfg(target_os = "macos")]
unsafe fn attr_bool(el: *const std::ffi::c_void, name: &str) -> bool {
    let Some(value) = copy_attr(el, name) else {
        return false;
    };
    let yes = CFGetTypeID(value) == CFBooleanGetTypeID() && CFBooleanGetValue(value) != 0;
    CFRelease(value);
    yes
}

#[cfg(target_os = "macos")]
thread_local! {
    static LOOK_DEADLINE: Cell<Option<Instant>> = const { Cell::new(None) };
}

#[cfg(target_os = "macos")]
fn with_look_deadline<T>(read: impl FnOnce() -> T) -> T {
    LOOK_DEADLINE.with(|cell| cell.set(Some(Instant::now() + Duration::from_millis(1200))));
    let value = read();
    LOOK_DEADLINE.with(|cell| cell.set(None));
    value
}

#[cfg(target_os = "macos")]
fn look_budget_spent() -> bool {
    LOOK_DEADLINE.with(|cell| {
        cell.get()
            .is_some_and(|deadline| Instant::now() >= deadline)
    })
}

#[cfg(target_os = "macos")]
const AX_MESSAGE_TIMEOUT: f32 = 0.2;

#[cfg(target_os = "macos")]
unsafe fn limit_element(el: *mut std::ffi::c_void) -> Option<*const std::ffi::c_void> {
    if el.is_null() {
        return None;
    }
    AXUIElementSetMessagingTimeout(el, AX_MESSAGE_TIMEOUT);
    Some(el)
}

#[cfg(target_os = "macos")]
unsafe fn copy_attr(el: *const std::ffi::c_void, name: &str) -> Option<*const std::ffi::c_void> {
    if look_budget_spent() {
        return None;
    }
    if !el.is_null() {
        AXUIElementSetMessagingTimeout(el as *mut std::ffi::c_void, AX_MESSAGE_TIMEOUT);
    }
    let attr = cf_string(name)?;
    let mut value: *const std::ffi::c_void = std::ptr::null();
    let err = AXUIElementCopyAttributeValue(el as *mut std::ffi::c_void, attr, &mut value);
    CFRelease(attr);
    if err != 0 || value.is_null() {
        None
    } else {
        Some(value)
    }
}

#[cfg(target_os = "macos")]
unsafe fn cf_string(text: &str) -> Option<*const std::ffi::c_void> {
    let c = std::ffi::CString::new(text).ok()?;
    let s = CFStringCreateWithCString(std::ptr::null(), c.as_ptr(), 0x0800_0100);
    if s.is_null() {
        None
    } else {
        Some(s)
    }
}

#[cfg(target_os = "macos")]
unsafe fn cf_string_value(value: *const std::ffi::c_void) -> Option<String> {
    if CFGetTypeID(value) != CFStringGetTypeID() {
        return None;
    }
    let len = CFStringGetLength(value) as usize;
    let mut buf = vec![0u8; len * 4 + 1];
    let ok = CFStringGetCString(
        value,
        buf.as_mut_ptr() as *mut std::ffi::c_char,
        buf.len() as isize,
        0x0800_0100,
    );
    if ok == 0 {
        return None;
    }
    Some(
        std::ffi::CStr::from_ptr(buf.as_ptr() as *const std::ffi::c_char)
            .to_string_lossy()
            .into_owned(),
    )
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "macos")]
    use super::owner_matches;
    use super::{pick_named_app, place_menu_rows, MenuRow, NamedApp};

    #[test]
    fn an_exact_name_does_not_open_a_longer_one() {
        let apps = vec![
            NamedApp {
                names: vec!["微信开发者工具".into(), "wechatwebdevtools".into()],
                path: "/Applications/wechatwebdevtools.app".into(),
                bundle_id: Some("com.tencent.wechatwebdevtools".into()),
            },
            NamedApp {
                names: vec!["WeChat".into(), "微信".into()],
                path: "/Applications/WeChat.app".into(),
                bundle_id: Some("com.tencent.xinWeChat".into()),
            },
            NamedApp {
                names: vec!["微信".into()],
                path: "/Users/airlu/Applications/微信.app".into(),
                bundle_id: Some("com.tencent.xinWeChat".into()),
            },
        ];
        let picked = pick_named_app("微信", &apps).unwrap();
        assert_eq!(picked.path, "/Applications/WeChat.app");
        assert!(pick_named_app("微信开发者工具", &apps)
            .unwrap()
            .path
            .contains("wechatwebdevtools"));
        assert!(pick_named_app("扫描全能王", &apps).is_none());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn safari_window_owner_matches_the_chinese_name() {
        assert!(owner_matches("Safari浏览器", "Safari"));
        assert!(owner_matches("Safari", "Safari浏览器"));
    }

    #[test]
    fn stacked_menu_items_do_not_share_a_row() {
        let rows = vec![
            MenuRow {
                label: "Close Window".into(),
                left: 180.0,
                top: 43.0,
                width: 152.0,
                height: 22.0,
            },
            MenuRow {
                label: "Close All".into(),
                left: 180.0,
                top: 43.0,
                width: 152.0,
                height: 22.0,
            },
        ];
        let placed = place_menu_rows(&rows);
        assert_eq!(placed[0].2, 54);
        assert_eq!(placed[1].2, 76);
        assert!(placed[1].2 > placed[0].2);
    }
}

fn trusted() -> bool {
    #[cfg(target_os = "macos")]
    {
        unsafe { AXIsProcessTrusted() != 0 }
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

fn scroll_point(args: &Value) -> Result<(f64, f64)> {
    if let (Some(x), Some(y)) = (
        args.get("x").and_then(Value::as_f64),
        args.get("y").and_then(Value::as_f64),
    ) {
        return Ok((x, y));
    }
    let (width, height) = last_size();
    if width <= 0.0 || height <= 0.0 {
        bail!("先看一下屏幕，再说在哪里滑动。");
    }
    Ok((width / 2.0, height / 2.0))
}

fn scroll_at(x: f64, y: f64, lines: i32) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        let (origin_x, origin_y) = last_origin();
        crate::contrl::scroll_point(x + origin_x, y + origin_y, lines).map_err(anyhow::Error::msg)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (x, y, lines);
        bail!("目前只在 Mac 上。");
    }
}

fn scroll_at_cursor(lines: i32) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        crate::contrl::scroll_cursor(lines).map_err(anyhow::Error::msg)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = lines;
        bail!("目前只在 Mac 上。");
    }
}

fn click_at(x: f64, y: f64) -> Result<()> {
    require_point(x, y)?;
    #[cfg(target_os = "macos")]
    {
        let (origin_x, origin_y) = last_origin();
        crate::contrl::click_point(x + origin_x, y + origin_y).map_err(anyhow::Error::msg)?;
        confirm_click()
    }
    #[cfg(not(target_os = "macos"))]
    {
        bail!("clicking runs on macOS");
    }
}

fn point_at(x: f64, y: f64, hint: &str, duration_sec: f64) -> Result<()> {
    require_point(x, y)?;
    let (origin_x, origin_y) = last_origin();
    proto::show_point(x + origin_x, y + origin_y, hint, duration_sec)
}

fn press_key(key: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        let key = key.trim();
        if key.contains('+') {
            crate::contrl::hotkey(key).map_err(anyhow::Error::msg)
        } else {
            crate::contrl::press(key).map_err(anyhow::Error::msg)
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = key;
        bail!("keys run on macOS");
    }
}

fn type_text(text: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        crate::contrl::type_text(text).map_err(anyhow::Error::msg)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = text;
        bail!("typing runs on macOS");
    }
}

#[cfg(target_os = "macos")]
#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXIsProcessTrusted() -> u8;
    fn AXUIElementCreateSystemWide() -> *mut std::ffi::c_void;
    fn AXUIElementCreateApplication(pid: i32) -> *mut std::ffi::c_void;
    fn AXUIElementSetMessagingTimeout(element: *mut std::ffi::c_void, timeout: f32) -> i32;
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
    fn CGMainDisplayID() -> u32;
    fn CGGetActiveDisplayList(max_displays: u32, displays: *mut u32, count: *mut u32) -> i32;
    fn CGDisplayBounds(display: u32) -> CGRect;
    fn CGDisplayPixelsWide(display: u32) -> usize;
    fn GetFrontProcess(psn: *mut ProcessSerialNumber) -> i32;
    fn GetProcessPID(psn: *const ProcessSerialNumber, pid: *mut i32) -> i32;
    fn AXUIElementCopyAttributeValue(
        element: *mut std::ffi::c_void,
        attribute: *const std::ffi::c_void,
        value: *mut *const std::ffi::c_void,
    ) -> i32;
    fn AXValueGetValue(
        value: *const std::ffi::c_void,
        value_type: i32,
        dest: *mut std::ffi::c_void,
    ) -> u8;
}

#[cfg(target_os = "macos")]
#[repr(C)]
#[derive(Clone, Copy)]
struct CGPoint {
    x: f64,
    y: f64,
}

#[cfg(target_os = "macos")]
#[repr(C)]
#[derive(Clone, Copy)]
struct CGSize {
    width: f64,
    height: f64,
}

#[cfg(target_os = "macos")]
#[repr(C)]
#[derive(Clone, Copy)]
struct CGRect {
    origin: CGPoint,
    size: CGSize,
}

#[cfg(target_os = "macos")]
#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRelease(value: *const std::ffi::c_void);
    fn CFRetain(value: *const std::ffi::c_void) -> *const std::ffi::c_void;
    fn CFURLCreateFromFileSystemRepresentation(
        allocator: *const std::ffi::c_void,
        buffer: *const u8,
        buf_len: isize,
        is_directory: bool,
    ) -> *const std::ffi::c_void;
    fn CFStringCreateWithCString(
        alloc: *const std::ffi::c_void,
        cstr: *const std::ffi::c_char,
        encoding: u32,
    ) -> *const std::ffi::c_void;
    fn CFStringGetLength(value: *const std::ffi::c_void) -> isize;
    fn CFStringGetCString(
        value: *const std::ffi::c_void,
        buffer: *mut std::ffi::c_char,
        size: isize,
        encoding: u32,
    ) -> u8;
    fn CFStringGetTypeID() -> usize;
    fn CFArrayGetCount(array: *const std::ffi::c_void) -> isize;
    fn CFArrayGetValueAtIndex(
        array: *const std::ffi::c_void,
        index: isize,
    ) -> *const std::ffi::c_void;
    fn CFGetTypeID(value: *const std::ffi::c_void) -> usize;
    fn CFBooleanGetTypeID() -> usize;
    fn CFBooleanGetValue(value: *const std::ffi::c_void) -> u8;
    fn CFDictionaryGetValue(
        dict: *const std::ffi::c_void,
        key: *const std::ffi::c_void,
    ) -> *const std::ffi::c_void;
    fn CFNumberGetValue(
        number: *const std::ffi::c_void,
        the_type: isize,
        value_ptr: *mut std::ffi::c_void,
    ) -> bool;
}

#[cfg(target_os = "macos")]
#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGWindowListCopyWindowInfo(option: u32, relative_to: u32) -> *const std::ffi::c_void;
    fn CGWindowListCreateImage(
        screen_bounds: CGRect,
        list_option: u32,
        window_id: u32,
        image_option: u32,
    ) -> *const std::ffi::c_void;
    fn CGRectMakeWithDictionaryRepresentation(
        dict: *const std::ffi::c_void,
        rect: *mut CGRect,
    ) -> bool;
}

#[cfg(target_os = "macos")]
#[link(name = "ImageIO", kind = "framework")]
extern "C" {
    fn CGImageDestinationCreateWithURL(
        url: *const std::ffi::c_void,
        type_id: *const std::ffi::c_void,
        count: usize,
        options: *const std::ffi::c_void,
    ) -> *mut std::ffi::c_void;
    fn CGImageDestinationAddImage(
        dest: *mut std::ffi::c_void,
        image: *const std::ffi::c_void,
        properties: *const std::ffi::c_void,
    );
    fn CGImageDestinationFinalize(dest: *mut std::ffi::c_void) -> u8;
}

#[cfg(target_os = "macos")]
#[link(name = "proc")]
extern "C" {
    fn proc_listpids(
        kind: u32,
        typeinfo: u32,
        buffer: *mut std::ffi::c_void,
        buffersize: i32,
    ) -> i32;
    fn proc_pidpath(pid: i32, buffer: *mut std::ffi::c_void, buffersize: u32) -> i32;
}
