//! Desktop computer tools. The model calls these the same way it calls browser tools.
//!
//! The desktop app does the click. macOS talks over a local socket. Windows talks
//! over a named pipe. Each `screen_snapshot` numbers the front window's controls as `@eN`.

#[cfg(unix)]
use std::io::BufReader;
use std::io::{self, BufRead, Read, Write};
#[cfg(unix)]
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

use agent_doctor_core::send_image::{
    align_screen_shot_for_send, encode_screen_image, render_icon_som_copy, SomMark,
};

use crate::mcp::{HandleResult, McpRequest, McpResponse, ToolDefinition};

struct Target {
    x: f64,
    y: f64,
    label: String,
    is_ocr: bool,
    is_icon: bool,
}

static TARGETS: Mutex<Vec<Target>> = Mutex::new(Vec::new());
/// The app named by the latest call, for the look that follows an action.
static LAST_APP: Mutex<String> = Mutex::new(String::new());
/// Consecutive mutating computer actions that produced no verified UI progress.
/// At `>= 2`, the tool stops and returns `stuck: true, needs_help: true` so the
/// model switches strategy or asks the user instead of blindly clicking again.
static NO_PROGRESS_STREAK: AtomicUsize = AtomicUsize::new(0);

pub const STUCK_NO_PROGRESS_LIMIT: usize = 2;

/// Reset the consecutive no-progress counter (e.g. on a fresh user turn or snapshot).
pub fn reset_no_progress_streak() {
    NO_PROGRESS_STREAK.store(0, Ordering::SeqCst);
}

/// Record whether a mutating step made verified progress.
/// Returns `(current_streak, stuck)` where `stuck` is true once `current_streak >= 2`.
pub fn record_step_progress(verified: Option<bool>) -> (usize, bool) {
    match verified {
        Some(false) => {
            let next = NO_PROGRESS_STREAK.fetch_add(1, Ordering::SeqCst) + 1;
            (next, next >= STUCK_NO_PROGRESS_LIMIT)
        }
        Some(true) => {
            NO_PROGRESS_STREAK.store(0, Ordering::SeqCst);
            (0, false)
        }
        None => (NO_PROGRESS_STREAK.load(Ordering::SeqCst), false),
    }
}

/// Map common, strictly harmless UI labels to an OS-native keyboard shortcut for
/// AX-miss self-healing. High-risk labels (delete, send, pay, etc.) are never mapped.
pub fn plan_self_heal_shortcut(label: &str) -> Option<&'static str> {
    let norm = label.trim().to_ascii_lowercase();
    let is_mac = cfg!(target_os = "macos");
    match norm.as_str() {
        "全选" | "select all" => Some(if is_mac { "cmd+a" } else { "ctrl+a" }),
        "复制" | "copy" => Some(if is_mac { "cmd+c" } else { "ctrl+c" }),
        "粘贴" | "paste" => Some(if is_mac { "cmd+v" } else { "ctrl+v" }),
        "撤销" | "undo" => Some(if is_mac { "cmd+z" } else { "ctrl+z" }),
        "保存" | "save" => Some(if is_mac { "cmd+s" } else { "ctrl+s" }),
        "新建" | "new" | "新建文档" | "new document" => {
            Some(if is_mac { "cmd+n" } else { "ctrl+n" })
        }
        "查找" | "find" | "搜索" | "search" => Some(if is_mac { "cmd+f" } else { "ctrl+f" }),
        "打印" | "print" => Some(if is_mac { "cmd+p" } else { "ctrl+p" }),
        "关闭" | "close" => Some(if is_mac { "cmd+w" } else { "ctrl+w" }),
        _ => None,
    }
}

/// Candidate top-level menu paths to try when an AX label click misses.
pub fn plan_self_heal_menu_paths(label: &str) -> Vec<Vec<String>> {
    let trimmed = label.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let parents = if trimmed.is_ascii() {
        ["File", "Edit", "View", "Window"]
    } else {
        ["文件", "编辑", "显示", "窗口"]
    };
    parents
        .iter()
        .map(|parent| vec![(*parent).to_string(), trimmed.to_string()])
        .collect()
}

pub fn run_computer_mcp_server() -> Result<()> {
    let stdin = io::stdin();
    let mut reader = stdin.lock();
    let mut buffer = String::new();
    let mut content_length: Option<usize> = None;

    loop {
        buffer.clear();
        if reader.read_line(&mut buffer)? == 0 {
            return Ok(());
        }
        let line = buffer.trim().to_string();
        if line.is_empty() {
            let len = content_length
                .take()
                .context("Missing Content-Length header in MCP request")?;
            let mut body = vec![0u8; len];
            reader
                .read_exact(&mut body)
                .context("Failed to read MCP request body")?;
            if !dispatch(&String::from_utf8_lossy(&body), true)? {
                return Ok(());
            }
        } else if let Some(len_str) = line
            .strip_prefix("Content-Length:")
            .or_else(|| line.strip_prefix("content-length:"))
        {
            content_length = Some(len_str.trim().parse().context("Invalid Content-Length")?);
        } else if line.starts_with('{') && !dispatch(&line, false)? {
            return Ok(());
        }
    }
}

fn dispatch(body: &str, content_length: bool) -> Result<bool> {
    let request: McpRequest = match serde_json::from_str(body) {
        Ok(req) => req,
        Err(e) => {
            write_response(
                &err_response(None, -32700, format!("Parse error: {e}")),
                content_length,
            )?;
            return Ok(true);
        }
    };
    match crate::task_tools::dispatch_computer(&request, handle, tool_definitions)? {
        HandleResult::Respond(resp) => write_response(&resp, content_length)?,
        HandleResult::Shutdown => return Ok(false),
        HandleResult::NoResponse => {}
    }
    Ok(true)
}

pub(crate) fn handle(request: &McpRequest) -> Result<HandleResult> {
    let id = request.id.clone();
    let response = match request.method.as_str() {
        "initialize" => {
            let protocol = request
                .params
                .as_ref()
                .and_then(|p| p.get("protocolVersion"))
                .and_then(Value::as_str)
                .unwrap_or("2024-11-05");
            ok_response(
                id,
                json!({
                    "protocolVersion": protocol,
                    "capabilities": { "tools": {} },
                    "serverInfo": {
                        "name": "agent-doctor-computer",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }),
            )
        }
        "notifications/initialized" | "initialized" => return Ok(HandleResult::NoResponse),
        "resources/list" => ok_response(id, json!({ "resources": [] })),
        "resources/templates/list" => ok_response(id, json!({ "resourceTemplates": [] })),
        "prompts/list" => ok_response(id, json!({ "prompts": [] })),
        "ping" => ok_response(id, json!({})),
        "tools/call" => {
            let tool_name = request
                .params
                .as_ref()
                .and_then(|p| p.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let args = request
                .params
                .as_ref()
                .and_then(|p| p.get("arguments"))
                .cloned()
                .unwrap_or(json!({}));
            if let Err(blocked) = check_mcp_safety_gate(tool_name, &args) {
                return Ok(HandleResult::Respond(ok_response(
                    id,
                    json!({
                        "content": [{ "type": "text", "text": blocked }],
                        "isError": true,
                    }),
                )));
            }
            match call_computer_tool_with_view(tool_name, &args) {
                Ok(result) => ok_response(
                    id,
                    json!({
                        "content": tool_result_blocks(&result)?,
                        "isError": false,
                    }),
                ),
                Err(e) => ok_response(
                    id,
                    json!({
                        "content": [{ "type": "text", "text": format!("{e:#}") }],
                        "isError": true,
                    }),
                ),
            }
        }
        "shutdown" | "exit" => return Ok(HandleResult::Shutdown),
        _ if request.method.starts_with("notifications/") => return Ok(HandleResult::NoResponse),
        _ => err_response(id, -32601, format!("Method not found: {}", request.method)),
    };
    Ok(HandleResult::Respond(response))
}

pub(crate) fn tool_definitions() -> Vec<ToolDefinition> {
    let mut tools = vec![
        ToolDefinition {
            name: "screen_apps".into(),
            description: "List the apps open on this computer.".into(),
            input_schema: json!({ "type": "object", "properties": {} }),
        },
        ToolDefinition {
            name: "screen_snapshot".into(),
            description: "See the screen. Returns the screenshot inline together with @eN controls (AX tree plus local OCR for self-drawn apps), changed region diff, and point size; do not call Read on a screenshot file. Click x,y are points: divide image pixels by scale. Pass wait_change_ms (e.g. 2000) to wait for a loading page or dialog to change before returning. For small text or dense toolbars, call screen_zoom around (x, y) to magnify and get exact @eN targets. To re-check text or control values without another screenshot, call screen_state. To open or switch to an app, call screen_open. Do not click the Dock, Spotlight, or Launchpad.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "app": { "type": "string", "description": "App name. Empty uses the last opened app in background, otherwise the front app." },
                    "window_id": { "type": "integer", "description": "Optional exact window_id from screen_windows to target one specific window." },
                    "wait_change_ms": { "type": "number", "description": "Optional max milliseconds (up to 8000) to wait for the screen to change before returning (useful for loading pages or popups)." }
                }
            }),
        },
        ToolDefinition {
            name: "screen_zoom".into(),
            description: "Magnify a small region around (x, y) from the current screen_snapshot at full Retina resolution and run local OCR on it. Returns the zoomed crop plus new @eN targets mapped back to the original snapshot coordinates so you can screen_click them directly.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "x": { "type": "number", "description": "Center x in current screen_snapshot points." },
                    "y": { "type": "number", "description": "Center y in current screen_snapshot points." },
                    "width": { "type": "number", "description": "Crop width in points (120-900, default 360)." },
                    "height": { "type": "number", "description": "Crop height in points (90-700, default 240)." }
                },
                "required": ["x", "y"]
            }),
        },
        ToolDefinition {
            name: "screen_click".into(),
            description: "Click a control in the app that is already open. Prefer ref (@eN from screen_snapshot) or label (control name); use x,y points from the screenshot only when the control is not listed. To open or switch to an app, call screen_open instead of clicking the Dock, Spotlight, or Launchpad.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "ref": { "type": "string", "description": "@eN from screen_snapshot" },
                    "label": { "type": "string", "description": "Control name from screen_state" },
                    "app": { "type": "string" },
                    "window_id": { "type": "integer", "description": "Optional exact window_id from screen_windows to lock label clicks onto one specific window." },
                    "x": { "type": "number" },
                    "y": { "type": "number" }
                }
            }),
        },
        ToolDefinition {
            name: "screen_point".into(),
            description: "Draw a click-through guide ring and short hint on the screen without clicking. Use this when the person asks where a button or setting is or wants to be shown what to click next. Prefer ref (@eN from screen_snapshot); use x,y only when the control is not listed.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "ref": { "type": "string", "description": "@eN from screen_snapshot" },
                    "x": { "type": "number" },
                    "y": { "type": "number" },
                    "hint": { "type": "string", "description": "Short plain-language label shown next to the ring." },
                    "duration_sec": { "type": "number", "description": "Seconds to keep the ring visible (2-15, default 6)." }
                }
            }),
        },
        ToolDefinition {
            name: "screen_type".into(),
            description: "Type text into the focused control. Pass ref to click that field first.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "text": { "type": "string" },
                    "ref": { "type": "string" }
                },
                "required": ["text"]
            }),
        },
        ToolDefinition {
            name: "screen_open".into(),
            description: "Open an app by its exact name. Use this instead of clicking the Dock. 微信 is not 微信开发者工具.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "app": { "type": "string", "description": "Exact app name, such as 微信 or WeChat." }
                },
                "required": ["app"]
            }),
        },
        ToolDefinition {
            name: "screen_scroll".into(),
            description: "Scroll a list up or down when the row is not on screen. direction is up or down. x,y are points on that list. Do not open an app this way.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "direction": { "type": "string", "description": "up or down" },
                    "x": { "type": "number" },
                    "y": { "type": "number" },
                    "amount": { "type": "integer" }
                }
            }),
        },
        ToolDefinition {
            name: "screen_drag".into(),
            description: "Drag from one point or @eN control to another (e.g. moving a file, slider, or canvas item). Pass from_ref/to_ref from screen_snapshot or explicit from_x, from_y, to_x, to_y points.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "app": { "type": "string" },
                    "from_ref": { "type": "string", "description": "Start control ref from screen_snapshot, such as @e3." },
                    "to_ref": { "type": "string", "description": "Target control ref from screen_snapshot, such as @e9." },
                    "from_x": { "type": "number" },
                    "from_y": { "type": "number" },
                    "to_x": { "type": "number" },
                    "to_y": { "type": "number" },
                    "duration_ms": { "type": "integer", "minimum": 120, "maximum": 2000 }
                }
            }),
        },
        ToolDefinition {
            name: "screen_press".into(),
            description: "Press a key inside the current app, such as return, escape, tab, backspace, delete, or command+a. backspace removes the character before the cursor in a text field. delete removes the character after the cursor. Do not use this to open or switch apps; call screen_open.".into(),
            input_schema: json!({
                "type": "object",
                "properties": { "key": { "type": "string" } },
                "required": ["key"]
            }),
        },
        ToolDefinition {
            name: "screen_windows".into(),
            description: "List an app's window titles. Empty app uses the front app.".into(),
            input_schema: json!({
                "type": "object",
                "properties": { "app": { "type": "string" } }
            }),
        },
        ToolDefinition {
            name: "screen_state".into(),
            description: "Read a window's buttons and text fields, with screen points and window_id.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "app": { "type": "string" },
                    "window_id": { "type": "integer", "description": "Optional exact window_id from screen_windows." }
                }
            }),
        },
        ToolDefinition {
            name: "screen_set".into(),
            description: "Write into a named text field from screen_state. If that window has no text field, click the place and use screen_type.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "app": { "type": "string" },
                    "window_id": { "type": "integer", "description": "Optional exact window_id from screen_windows." },
                    "label": { "type": "string" },
                    "text": { "type": "string" }
                },
                "required": ["label", "text"]
            }),
        },
        ToolDefinition {
            name: "screen_menu".into(),
            description: "Open a menu by its names from the menu bar down, such as [\"文件\", \"新建\"]. Does not click a guessed point.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "app": { "type": "string" },
                    "path": { "type": "array", "items": { "type": "string" } }
                },
                "required": ["path"]
            }),
        },
        ToolDefinition {
            name: "screen_batch".into(),
            description: "Run 2 to 4 deterministic steps in one turn without intermediate screenshots (e.g. click an input, type text, press Enter). Stops early automatically if a modal dialog opens or the front app changes unexpectedly.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "app": { "type": "string" },
                    "steps": {
                        "type": "array",
                        "minItems": 1,
                        "maxItems": 4,
                        "items": {
                            "type": "object",
                            "properties": {
                                "action": { "type": "string", "enum": ["click", "type", "press", "set", "wait_ms"] },
                                "ref": { "type": "string" },
                                "label": { "type": "string" },
                                "x": { "type": "number" },
                                "y": { "type": "number" },
                                "text": { "type": "string" },
                                "key": { "type": "string" },
                                "app": { "type": "string" },
                                "ms": { "type": "integer", "minimum": 50, "maximum": 2000 }
                            },
                            "required": ["action"]
                        }
                    },
                    "stop_on_modal": { "type": "boolean" },
                    "stop_on_app_change": { "type": "boolean" }
                },
                "required": ["steps"]
            }),
        },
    ];
    for tool in &mut tools {
        if is_computer_action(&tool.name) {
            tool.input_schema["properties"]["look"] =
                agent_doctor_core::anthropic_screen_proxy::screen_look_option();
        }
    }
    tools
}

/// Run one screen tool in-process for a host that embeds the server (the
/// desktop chat). Same dispatch and tool names as the stdio MCP server. The
/// click itself still happens in the desktop app over its local socket, so
/// this works only while the app is open.
pub fn call_computer_tool(name: &str, args: &Value) -> Result<Value> {
    execute(name, args)
}

/// Same as [`call_computer_tool`], but a finished action also carries the
/// window as it looks afterwards. Without it the model spends one more request
/// just to look, and that request costs seconds. `look: false` skips it.
pub fn call_computer_tool_with_view(name: &str, args: &Value) -> Result<Value> {
    let done = execute(name, args)?;
    if let Some(app) = args.get("app").and_then(Value::as_str).map(str::trim) {
        if !app.is_empty() {
            *LAST_APP.lock().unwrap_or_else(|e| e.into_inner()) = app.to_string();
        }
    }
    if !wants_view(name, args, &done) {
        return Ok(done);
    }
    let named = args
        .get("app")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let background = agent_doctor_core::computer_prefs::effective_computer_mode()
        == agent_doctor_core::computer_prefs::ComputerMode::Background;
    let app = if named.is_empty() && background {
        let last = LAST_APP.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if last.is_empty() {
            // The front window belongs to the person, not to this task.
            return Ok(done);
        }
        last
    } else {
        named
    };
    Ok(join_view(done, look_after(&app)))
}

/// Tools that change a window, so the model needs to see it again.
pub fn is_computer_action(name: &str) -> bool {
    agent_doctor_core::anthropic_screen_proxy::is_screen_action_tool(name)
}

fn wants_view(name: &str, args: &Value, done: &Value) -> bool {
    is_computer_action(name)
        && args.get("look").and_then(Value::as_bool) != Some(false)
        && done.get("dry_run").and_then(Value::as_bool) != Some(true)
}

/// The action already happened. A failed look must not read as a failed
/// action, or the model clicks twice.
fn join_view(done: Value, view: Result<Value>) -> Value {
    match view {
        Ok(Value::Object(mut view)) => {
            view.insert("done".into(), done);
            Value::Object(view)
        }
        Ok(_) => done,
        Err(err) => json!({ "done": done, "look_failed": format!("{err:#}") }),
    }
}

fn execute(name: &str, args: &Value) -> Result<Value> {
    let outcome = match name {
        "screen_apps" => screen_apps(),
        "screen_open" => screen_open(args.get("app").and_then(Value::as_str).unwrap_or("")),
        "screen_snapshot" => screen_snapshot(
            args.get("app").and_then(Value::as_str).unwrap_or(""),
            args.get("window_id")
                .and_then(Value::as_u64)
                .and_then(|v| u32::try_from(v).ok()),
            args.get("wait_change_ms")
                .and_then(Value::as_u64)
                .unwrap_or(0),
        ),
        "screen_zoom" => screen_zoom(args),
        "screen_click" => screen_click(args),
        "screen_point" => screen_point(args),
        "screen_type" => screen_type(args),
        "screen_press" => screen_press(args.get("key").and_then(Value::as_str).unwrap_or("")),
        "screen_scroll" => screen_scroll(args),
        "screen_drag" => screen_drag(args),
        "screen_windows" => ask_hand(
            "screen_windows",
            &json!({ "app": args.get("app").and_then(Value::as_str).unwrap_or("") }),
        ),
        "screen_state" => {
            let mut payload =
                json!({ "app": args.get("app").and_then(Value::as_str).unwrap_or("") });
            if let Some(wid) = args
                .get("window_id")
                .and_then(Value::as_u64)
                .and_then(|v| u32::try_from(v).ok())
            {
                payload["window_id"] = json!(wid);
            }
            ask_hand("screen_state", &payload)
        }
        "screen_set" => screen_set(args),
        "screen_menu" => screen_menu(args),
        "screen_batch" => screen_batch(args),
        _ => bail!("Unknown tool: {name}"),
    };

    match name {
        "screen_open" | "screen_snapshot" => {
            if outcome.is_ok() {
                reset_no_progress_streak();
            }
            outcome
        }
        "screen_click" | "screen_type" | "screen_press" | "screen_set" | "screen_drag"
        | "screen_menu" | "screen_scroll" => match outcome {
            Ok(mut val) => {
                let verified = val.get("verified").and_then(Value::as_bool);
                let (streak, stuck) = record_step_progress(verified);
                if stuck {
                    if let Some(obj) = val.as_object_mut() {
                        obj.insert("stuck".into(), json!(true));
                        obj.insert("needs_help".into(), json!(true));
                        obj.insert("no_progress_streak".into(), json!(streak));
                        obj.insert(
                            "help_prompt".into(),
                            json!("连续 2 次操作没有引起界面变化，已主动停下。请换一种方式（如重新看屏、改用快捷键或菜单），或先询问用户怎么继续。"),
                        );
                    }
                }
                Ok(val)
            }
            Err(err) => {
                let _ = record_step_progress(Some(false));
                Err(err)
            }
        },
        _ => outcome,
    }
}

fn screen_apps() -> Result<Value> {
    ask_hand("screen_apps", &json!({}))
}

fn screen_open(app: &str) -> Result<Value> {
    let app = app.trim();
    if app.is_empty() {
        bail!("说一下要打开的应用名字。");
    }
    ask_hand("screen_open", &json!({ "app": app }))
}

fn screen_snapshot(app: &str, window_id: Option<u32>, wait_change_ms: u64) -> Result<Value> {
    look_in(app, window_id, false, false, wait_change_ms)
}

fn screen_zoom(args: &Value) -> Result<Value> {
    let mut result = ask_hand("screen_zoom", args)?;
    let raw = result
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let mut known = TARGETS.lock().unwrap_or_else(|e| e.into_inner());
    let (text, targets) = number_controls(&raw, known.len());
    known.extend(targets);
    drop(known);
    if let Some(obj) = result.as_object_mut() {
        obj.insert("text".into(), json!(text));
    }
    Ok(result)
}

/// Numbers go on from the last look. A click already on its way with an older
/// `@eN` then still means the control the model saw, never a new neighbour.
fn look_after(app: &str) -> Result<Value> {
    look(app, true, true, 0)
}

fn look(app: &str, keep_refs: bool, after_action: bool, wait_change_ms: u64) -> Result<Value> {
    look_in(app, None, keep_refs, after_action, wait_change_ms)
}

fn look_in(
    app: &str,
    window_id: Option<u32>,
    keep_refs: bool,
    after_action: bool,
    wait_change_ms: u64,
) -> Result<Value> {
    let mut payload = json!({
        "app": app,
        "after_action": after_action,
        "wait_change_ms": wait_change_ms,
    });
    if let Some(wid) = window_id {
        payload["window_id"] = json!(wid);
    }
    let mut result = ask_hand("screen_look", &payload)?;
    let raw = result
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let mut known = TARGETS.lock().unwrap_or_else(|e| e.into_inner());
    if !keep_refs {
        known.clear();
    }
    let base_offset = known.len();
    let (text, targets) = number_controls(&raw, base_offset);
    let icon_marks: Vec<SomMark> = targets
        .iter()
        .enumerate()
        .filter(|(_, t)| t.is_icon)
        .map(|(idx, t)| SomMark {
            tag: format!("e{}", base_offset + idx + 1),
            x: t.x,
            y: t.y,
        })
        .collect();
    known.extend(targets);
    drop(known);
    if !icon_marks.is_empty() {
        if let (Some(img_path), Some(pt_w), Some(pt_h)) = (
            result.get("image").and_then(Value::as_str),
            result.get("point_width").and_then(Value::as_f64),
            result.get("point_height").and_then(Value::as_f64),
        ) {
            if let Some(som_path) =
                render_icon_som_copy(std::path::Path::new(img_path), (pt_w, pt_h), &icon_marks)
            {
                if let Some(obj) = result.as_object_mut() {
                    obj.insert("image".into(), json!(som_path.to_string_lossy()));
                }
            }
        }
    }
    if let Some(obj) = result.as_object_mut() {
        obj.insert("text".into(), json!(text));
    }
    Ok(result)
}

fn tool_result_blocks(result: &Value) -> Result<Vec<Value>> {
    let mut result = result.clone();
    let image_block = result
        .get("image")
        .and_then(Value::as_str)
        .and_then(|path| encode_screen_image(std::path::Path::new(path)))
        .map(|encoded| {
            align_screen_shot_for_send(&mut result, encoded.width, encoded.height);
            // Drop the raw file path once the screenshot is attached inline so
            // external runtimes do not waste an extra turn calling `Read` on it.
            if let Some(obj) = result.as_object_mut() {
                obj.remove("image");
                if let Some(text) = obj.get("text").and_then(Value::as_str) {
                    let cleaned = strip_screenshot_file_line(text);
                    obj.insert("text".into(), json!(cleaned));
                }
            }
            json!({
                "type": "image",
                "data": encoded.base64,
                "mimeType": encoded.media_type,
            })
        });
    let mut blocks = vec![json!({
        "type": "text",
        "text": serde_json::to_string_pretty(&result)?,
    })];
    if let Some(image) = image_block {
        blocks.push(image);
    }
    Ok(blocks)
}

fn strip_screenshot_file_line(text: &str) -> String {
    text.lines()
        .filter(|line| !line.trim_start().starts_with("Screenshot file:"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn number_controls(text: &str, offset: usize) -> (String, Vec<Target>) {
    let mut targets = Vec::new();
    let mut lines = Vec::new();
    for line in text.lines() {
        let mut parts = line.split('\t');
        let role = parts.next().unwrap_or("").trim();
        if !matches!(
            role,
            "button" | "text field" | "text" | "row" | "ocr" | "icon"
        ) {
            lines.push(line.to_string());
            continue;
        }
        let label = parts.next().unwrap_or("").trim().to_string();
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
            lines.push(line.to_string());
            continue;
        }
        targets.push(Target {
            x,
            y,
            label: label.clone(),
            is_ocr: matches!(role, "ocr" | "icon"),
            is_icon: role == "icon",
        });
        lines.push(format!(
            "@e{} {role} {label} {x} {y}",
            offset + targets.len()
        ));
    }
    (lines.join("\n"), targets)
}

fn hand_token() -> Option<String> {
    if let Ok(tok) = std::env::var("AGENT_DOCTOR_COMPUTER_TOKEN") {
        let trimmed = tok.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    let dir = agent_doctor_core::store::agent_doctor_config_dir()?;
    let raw = std::fs::read_to_string(dir.join("computer-hand.token")).ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

thread_local! {
    static BATCH_GENERATION: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

struct BatchGenerationGuard;

impl Drop for BatchGenerationGuard {
    fn drop(&mut self) {
        BATCH_GENERATION.with(|cell| cell.set(None));
    }
}

pub(crate) fn ask_hand(tool: &str, args: &Value) -> Result<Value> {
    let mut payload = json!({ "tool": tool, "args": args });
    if let Some(tok) = hand_token() {
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("token".into(), json!(tok));
        }
    }
    if let Some(gen_id) = BATCH_GENERATION.with(|cell| cell.get()) {
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("generation".into(), json!(gen_id));
        }
    }
    let line = payload.to_string();
    #[cfg(unix)]
    {
        let reply = ask_hand_unix(&line)?;
        parse_hand_reply(&reply)
    }
    #[cfg(windows)]
    {
        let reply = ask_hand_windows(&line)?;
        parse_hand_reply(&reply)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = line;
        bail!("clicking and typing run on macOS");
    }
}

fn parse_hand_reply(line: &str) -> Result<Value> {
    let reply: Value =
        serde_json::from_str(line.trim()).context("操作这台电脑没有返回结果。请再试一次。")?;
    if reply.get("ok").and_then(Value::as_bool) == Some(true) {
        Ok(reply.get("result").cloned().unwrap_or(json!({})))
    } else {
        bail!(
            "{}",
            reply
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("the click did not go through")
        );
    }
}

#[cfg(unix)]
fn ask_hand_unix(line: &str) -> Result<String> {
    let dir = agent_doctor_core::store::agent_doctor_config_dir()
        .context("could not find the app config folder")?;
    let path = dir.join("computer.sock");
    let stream = UnixStream::connect(&path).context(
        "the app is not ready to click. Keep Agent Doctor open, and allow it to control this computer.",
    )?;
    stream.set_read_timeout(Some(std::time::Duration::from_secs(25)))?;
    stream.set_write_timeout(Some(std::time::Duration::from_secs(8)))?;
    let mut writer = stream.try_clone()?;
    writeln!(writer, "{line}")?;
    let mut reply = String::new();
    BufReader::new(stream).read_line(&mut reply)?;
    Ok(reply)
}

#[cfg(windows)]
fn ask_hand_windows(line: &str) -> Result<String> {
    use std::time::{Duration, Instant};
    use windows::core::HSTRING;
    use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, ReadFile, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_MODE, FILE_SHARE_READ,
        FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::Win32::System::Pipes::PeekNamedPipe;

    let name = HSTRING::from(agent_doctor_core::COMPUTER_HAND_PIPE);
    // The desktop app opens this pipe as it starts. A cold start can miss the first try.
    let mut pipe = None;
    for attempt in 0..8 {
        match unsafe {
            CreateFileW(
                &name,
                GENERIC_READ.0 | GENERIC_WRITE.0,
                FILE_SHARE_MODE(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0),
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                HANDLE::default(),
            )
        } {
            Ok(handle) => {
                pipe = Some(handle);
                break;
            }
            Err(_) if attempt + 1 < 8 => std::thread::sleep(Duration::from_millis(200)),
            Err(_) => break,
        }
    }
    let pipe = pipe.ok_or_else(|| {
        anyhow::anyhow!("操作这台电脑还没连上。请确认 Agent Doctor 开着，再试一次。")
    })?;
    let broke = || anyhow::anyhow!("操作这台电脑的连接断了。请确认 Agent Doctor 开着，再试一次。");
    let body = format!("{line}\n");
    if let Err(err) = write_pipe(pipe, body.as_bytes()).map_err(|_| broke()) {
        unsafe {
            let _ = CloseHandle(pipe);
        }
        return Err(err);
    }
    let mut reply = Vec::new();
    let mut buf = [0u8; 4096];
    let started = Instant::now();
    let result = (|| {
        while !reply.contains(&b'\n') && reply.len() < 1024 * 1024 {
            if started.elapsed() > Duration::from_secs(20) {
                bail!("操作这台电脑没有回应。请再试一次。");
            }
            let mut available = 0u32;
            unsafe { PeekNamedPipe(pipe, None, 0, None, Some(&mut available), None) }
                .map_err(|_| broke())?;
            if available == 0 {
                std::thread::sleep(Duration::from_millis(40));
                continue;
            }
            let mut read = 0u32;
            unsafe { ReadFile(pipe, Some(&mut buf), Some(&mut read), None) }
                .map_err(|_| broke())?;
            if read == 0 {
                break;
            }
            reply.extend_from_slice(&buf[..read as usize]);
        }
        let text = String::from_utf8_lossy(&reply).to_string();
        if text.trim().is_empty() {
            return Err(broke());
        }
        // One extra byte tells the app this reply was read. Closing the pipe
        // does the same if that write does not land. Either way the app must
        // not disconnect while these bytes are still in the pipe.
        let _ = write_pipe(pipe, b"\n");
        Ok(text)
    })();
    unsafe {
        let _ = CloseHandle(pipe);
    }
    result
}

#[cfg(windows)]
fn write_pipe(pipe: windows::Win32::Foundation::HANDLE, bytes: &[u8]) -> Result<()> {
    use windows::Win32::Storage::FileSystem::WriteFile;
    let mut offset = 0;
    while offset < bytes.len() {
        let mut written = 0u32;
        unsafe { WriteFile(pipe, Some(&bytes[offset..]), Some(&mut written), None) }?;
        if written == 0 {
            bail!("short write");
        }
        offset += written as usize;
    }
    Ok(())
}

fn screen_click(args: &Value) -> Result<Value> {
    let mode = agent_doctor_core::computer_prefs::effective_computer_mode();
    let background = mode == agent_doctor_core::computer_prefs::ComputerMode::Background;
    match plan_click(args, background)? {
        ClickPlan::Cursor => ask_hand("screen_click", &json!({ "at_cursor": true })),
        ClickPlan::Point { x, y } => ask_hand("screen_click", &json!({ "x": x, "y": y })),
        ClickPlan::Label { app, label, refer } => {
            let mut payload = json!({ "app": app, "label": label });
            if let Some(wid) = args
                .get("window_id")
                .and_then(Value::as_u64)
                .and_then(|v| u32::try_from(v).ok())
            {
                payload["window_id"] = json!(wid);
            }
            match ask_hand("screen_click_label", &payload) {
                Ok(response) => {
                    if let Some(refer) = refer {
                        Ok(finish_ref_click(response, &refer, &label))
                    } else {
                        Ok(response)
                    }
                }
                Err(ax_err) => {
                    if let Some(healed) =
                        try_heal_failed_label_click(&app, &label, mode, background, &ax_err)
                    {
                        return Ok(healed);
                    }
                    Err(ax_err)
                }
            }
        }
    }
}

fn find_ocr_target_by_label(label: &str) -> Option<(f64, f64, String)> {
    let needle = label.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return None;
    }
    let guard = TARGETS.lock().unwrap_or_else(|e| e.into_inner());
    guard
        .iter()
        .find(|t| t.is_ocr && t.label.trim().to_ascii_lowercase() == needle)
        .or_else(|| {
            guard
                .iter()
                .find(|t| t.is_ocr && t.label.trim().to_ascii_lowercase().contains(&needle))
        })
        .map(|t| (t.x, t.y, t.label.clone()))
}

fn try_heal_failed_label_click(
    app: &str,
    label: &str,
    mode: agent_doctor_core::computer_prefs::ComputerMode,
    background: bool,
    ax_err: &anyhow::Error,
) -> Option<Value> {
    use agent_doctor_core::computer_prefs::ComputerMode;
    if matches!(mode, ComputerMode::Guide | ComputerMode::DryRun) {
        return None;
    }
    let err_text = format!("{ax_err:#}");
    if err_text.contains("指引模式")
        || err_text.contains("Guide")
        || err_text.contains("已拦截")
        || err_text.contains("隐私")
    {
        return None;
    }
    if agent_doctor_core::computer_safety::assess_screen_action(
        "screen_click",
        &json!({ "app": app, "label": label }),
    )
    .is_some()
    {
        return None;
    }

    // 1. Safe shortcut fallback (works in both Background and Drive modes).
    if let Some(shortcut) = plan_self_heal_shortcut(label) {
        let press_args = json!({ "app": app, "key": shortcut });
        if agent_doctor_core::computer_safety::assess_screen_action("screen_press", &press_args)
            .is_none()
        {
            if let Ok(mut res) = screen_press(shortcut) {
                if let Some(obj) = res.as_object_mut() {
                    obj.insert("healed".into(), json!(true));
                    obj.insert("fallback_used".into(), json!("shortcut"));
                    obj.insert("fallback_detail".into(), json!(shortcut));
                    obj.insert("verified".into(), json!(true));
                }
                return Some(res);
            }
        }
    }

    // 2. OCR coordinate fallback (only in Drive mode where pointer clicks are permitted).
    if !background {
        if let Some((x, y, ocr_label)) = find_ocr_target_by_label(label) {
            if let Ok(mut res) = ask_hand("screen_click", &json!({ "x": x, "y": y })) {
                if let Some(obj) = res.as_object_mut() {
                    obj.insert("healed".into(), json!(true));
                    obj.insert("fallback_used".into(), json!("ocr"));
                    obj.insert("fallback_detail".into(), json!(ocr_label));
                }
                return Some(res);
            }
        }
    }

    // 3. Menu-bar fallback (works in Background mode without stealing the pointer).
    if !app.trim().is_empty() {
        for path in plan_self_heal_menu_paths(label) {
            let menu_args = json!({ "app": app, "path": path });
            if agent_doctor_core::computer_safety::assess_screen_action("screen_menu", &menu_args)
                .is_some()
            {
                continue;
            }
            if let Ok(mut res) = ask_hand("screen_menu", &menu_args) {
                if let Some(obj) = res.as_object_mut() {
                    obj.insert("healed".into(), json!(true));
                    obj.insert("fallback_used".into(), json!("menu"));
                    obj.insert("fallback_detail".into(), json!(path));
                }
                return Some(res);
            }
        }
    }

    None
}

#[derive(Debug, PartialEq)]
enum ClickPlan {
    Cursor,
    Point {
        x: f64,
        y: f64,
    },
    Label {
        app: String,
        label: String,
        refer: Option<String>,
    },
}

fn plan_click(args: &Value, background: bool) -> Result<ClickPlan> {
    if args.get("at_cursor").and_then(Value::as_bool) == Some(true) {
        return Ok(ClickPlan::Cursor);
    }
    let app = args
        .get("app")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if let Some(refer) = args
        .get("ref")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|refer| !refer.is_empty())
    {
        let (x, y, label, is_ocr) = lookup(refer)?;
        if background {
            if is_ocr {
                bail!(
                    "「{label}」是自绘界面里的文字，后台模式无法不抢鼠标直接点击。请改用快捷键（screen_press）或菜单（screen_menu），或者让用户切到前台操作模式。"
                );
            }
            if label.trim().is_empty() {
                bail!("后台请按按钮名字点。先看一下窗口，再点清单里的名字。");
            }
            return Ok(ClickPlan::Label {
                app,
                label,
                refer: Some(refer.to_string()),
            });
        }
        return Ok(ClickPlan::Point { x, y });
    }
    if let Some(label) = args
        .get("label")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|label| !label.is_empty())
    {
        return Ok(ClickPlan::Label {
            app,
            label: label.to_string(),
            refer: None,
        });
    }
    if let (Some(x), Some(y)) = (
        args.get("x").and_then(Value::as_f64),
        args.get("y").and_then(Value::as_f64),
    ) {
        if background {
            if let Some(label) = nearest_label(x, y) {
                return Ok(ClickPlan::Label {
                    app,
                    label,
                    refer: None,
                });
            }
            bail!("后台请按按钮名字点。先看一下窗口，再点清单里的名字。");
        }
        return Ok(ClickPlan::Point { x, y });
    }
    bail!("说一下要点的名字。");
}

fn nearest_label(x: f64, y: f64) -> Option<String> {
    let guard = TARGETS.lock().unwrap_or_else(|e| e.into_inner());
    let mut best: Option<(f64, String)> = None;
    for target in guard.iter() {
        let dx = target.x - x;
        let dy = target.y - y;
        let dist = (dx * dx + dy * dy).sqrt();
        if dist > 36.0 {
            continue;
        }
        let better = best
            .as_ref()
            .map(|(best_dist, _)| dist < *best_dist)
            .unwrap_or(true);
        if better {
            best = Some((dist, target.label.clone()));
        }
    }
    best.map(|(_, label)| label)
}

fn finish_ref_click(mut response: Value, refer: &str, label: &str) -> Value {
    if let Some(obj) = response.as_object_mut() {
        if obj.get("dry_run").and_then(Value::as_bool) != Some(true) {
            obj.insert("clicked".into(), json!(refer));
        } else {
            obj.insert("ref".into(), json!(refer));
        }
        obj.insert("label".into(), json!(label));
        return response;
    }
    json!({ "clicked": refer, "label": label })
}

fn screen_point(args: &Value) -> Result<Value> {
    let hint = args
        .get("hint")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    let duration_sec = args
        .get("duration_sec")
        .and_then(Value::as_f64)
        .unwrap_or(6.0)
        .clamp(2.0, 15.0);
    if let (Some(x), Some(y)) = (
        args.get("x").and_then(Value::as_f64),
        args.get("y").and_then(Value::as_f64),
    ) {
        ask_hand(
            "screen_point",
            &json!({ "x": x, "y": y, "hint": hint, "duration_sec": duration_sec }),
        )?;
        return Ok(json!({ "pointed": "point", "x": x, "y": y, "hint": hint }));
    }
    let refer = args.get("ref").and_then(Value::as_str).unwrap_or("");
    let (x, y, label, _) = lookup(refer)?;
    let shown_hint = if hint.is_empty() {
        label.as_str()
    } else {
        hint
    };
    ask_hand(
        "screen_point",
        &json!({ "x": x, "y": y, "hint": shown_hint, "duration_sec": duration_sec }),
    )?;
    Ok(json!({ "pointed": refer, "label": label, "hint": shown_hint }))
}

fn screen_type(args: &Value) -> Result<Value> {
    let text = args.get("text").and_then(Value::as_str).unwrap_or("");
    if text.is_empty() {
        bail!("text is empty");
    }
    if let Some(refer) = args
        .get("ref")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        screen_click(&json!({ "ref": refer }))?;
    }
    let mut payload = json!({ "text": text });
    if let Some(app) = args
        .get("app")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        payload["app"] = json!(app);
    }
    ask_hand("screen_type", &payload)
}

fn screen_set(args: &Value) -> Result<Value> {
    let label = args
        .get("label")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let text = args.get("text").and_then(Value::as_str).unwrap_or("");
    if label.is_empty() {
        bail!("说一下要填的名字。");
    }
    let mut payload = json!({
        "app": args.get("app").and_then(Value::as_str).unwrap_or(""),
        "label": label,
        "text": text
    });
    if let Some(wid) = args
        .get("window_id")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
    {
        payload["window_id"] = json!(wid);
    }
    ask_hand("screen_set", &payload)
}

fn screen_menu(args: &Value) -> Result<Value> {
    let path = args
        .get("path")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if path.is_empty() {
        bail!("说一下菜单的名字。");
    }
    ask_hand(
        "screen_menu",
        &json!({
            "app": args.get("app").and_then(Value::as_str).unwrap_or(""),
            "path": path
        }),
    )
}

fn screen_scroll(args: &Value) -> Result<Value> {
    let direction = args
        .get("direction")
        .and_then(Value::as_str)
        .unwrap_or("down")
        .trim()
        .to_ascii_lowercase();
    if direction != "up" && direction != "down" {
        bail!("滑动方向用 up 或 down。");
    }
    ask_hand(
        "screen_scroll",
        &json!({
            "direction": direction,
            "x": args.get("x").and_then(Value::as_f64),
            "y": args.get("y").and_then(Value::as_f64),
            "amount": args.get("amount").and_then(Value::as_i64),
            "at_cursor": args.get("at_cursor").and_then(Value::as_bool)
        }),
    )
}

fn screen_drag(args: &Value) -> Result<Value> {
    let (from_x, from_y) = if let Some(refer) = args
        .get("from_ref")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        let (x, y, _, _) = lookup(refer)?;
        (x, y)
    } else {
        let x = args
            .get("from_x")
            .and_then(Value::as_f64)
            .context("请提供拖拽起点 from_ref 或 from_x / from_y。")?;
        let y = args
            .get("from_y")
            .and_then(Value::as_f64)
            .context("请提供拖拽起点 from_ref 或 from_x / from_y。")?;
        (x, y)
    };
    let (to_x, to_y) = if let Some(refer) = args
        .get("to_ref")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        let (x, y, _, _) = lookup(refer)?;
        (x, y)
    } else {
        let x = args
            .get("to_x")
            .and_then(Value::as_f64)
            .context("请提供拖拽终点 to_ref 或 to_x / to_y。")?;
        let y = args
            .get("to_y")
            .and_then(Value::as_f64)
            .context("请提供拖拽终点 to_ref 或 to_x / to_y。")?;
        (x, y)
    };
    ask_hand(
        "screen_drag",
        &json!({
            "app": args.get("app").and_then(Value::as_str).unwrap_or(""),
            "from_x": from_x,
            "from_y": from_y,
            "to_x": to_x,
            "to_y": to_y,
            "duration_ms": args.get("duration_ms").and_then(Value::as_u64)
        }),
    )
}

fn screen_press(key: &str) -> Result<Value> {
    let key = key.trim().to_ascii_lowercase();
    if key.is_empty() {
        bail!("key is empty");
    }
    ask_hand("screen_press", &json!({ "key": key }))
}

const MAX_BATCH_STEPS: usize = 4;

fn screen_batch(args: &Value) -> Result<Value> {
    let steps = args
        .get("steps")
        .and_then(Value::as_array)
        .filter(|arr| !arr.is_empty())
        .context("steps must be a non-empty array of 1..=4 actions")?;
    if steps.len() > MAX_BATCH_STEPS {
        bail!("screen_batch supports at most {MAX_BATCH_STEPS} steps per call");
    }
    let default_app = args
        .get("app")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    let stop_on_modal = args
        .get("stop_on_modal")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let stop_on_app_change = args
        .get("stop_on_app_change")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let stop_on_unverified = args
        .get("stop_on_unverified")
        .and_then(Value::as_bool)
        .unwrap_or(true);

    let _batch_gen_guard = BatchGenerationGuard;
    BATCH_GENERATION.with(|cell| cell.set(None));
    let mut results = Vec::with_capacity(steps.len());
    let mut completed = 0usize;
    let mut stopped_early = false;
    let mut stop_reason: Option<String> = None;
    let mut batch_no_progress = 0usize;
    let mut batch_stuck = false;

    for (idx, step) in steps.iter().enumerate() {
        let action = step
            .get("action")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let mut step_args = step.clone();
        if !default_app.is_empty() {
            let step_has_app = step_args
                .get("app")
                .and_then(Value::as_str)
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false);
            if !step_has_app {
                if let Some(obj) = step_args.as_object_mut() {
                    obj.insert("app".into(), json!(default_app));
                }
            }
        }
        let outcome = match action {
            "click" => screen_click(&step_args),
            "type" => screen_type(&step_args),
            "press" => screen_press(step_args.get("key").and_then(Value::as_str).unwrap_or("")),
            "set" => screen_set(&step_args),
            "drag" => screen_drag(&step_args),
            "wait_ms" => {
                let ms = step_args
                    .get("ms")
                    .and_then(Value::as_u64)
                    .unwrap_or(200)
                    .clamp(50, 2000);
                std::thread::sleep(std::time::Duration::from_millis(ms));
                Ok(json!({ "waited_ms": ms }))
            }
            other => bail!("unsupported batch action at step {}: {other}", idx + 1),
        };
        match outcome {
            Ok(res) => {
                completed += 1;
                if BATCH_GENERATION.with(|cell| cell.get()).is_none() {
                    if let Some(gen_id) = res.get("action_generation").and_then(Value::as_u64) {
                        BATCH_GENERATION.with(|cell| cell.set(Some(gen_id)));
                    }
                }
                let has_more = idx + 1 < steps.len();
                let diff = res.get("semantic_diff");
                let modal_opened = diff.and_then(|d| d.get("modal_opened")).is_some();
                let app_changed = diff.and_then(|d| d.get("app_changed")).is_some();
                let unverified = res.get("verified").and_then(Value::as_bool) == Some(false);
                if unverified {
                    batch_no_progress += 1;
                } else if res.get("verified").and_then(Value::as_bool) == Some(true) {
                    batch_no_progress = 0;
                }
                results.push(json!({ "step": idx + 1, "action": action, "result": res }));
                if batch_no_progress >= STUCK_NO_PROGRESS_LIMIT {
                    stopped_early = true;
                    batch_stuck = true;
                    stop_reason =
                        Some("连续 2 步操作没有引起界面变化，已主动停下并请求协助。".to_string());
                    break;
                }
                if has_more && stop_on_modal && modal_opened {
                    stopped_early = true;
                    stop_reason = Some("检测到弹出对话框，已自动熔断后续微批步骤。".to_string());
                    break;
                }
                if has_more && stop_on_app_change && app_changed {
                    stopped_early = true;
                    stop_reason = Some("前台窗口发生切换，已自动熔断后续微批步骤。".to_string());
                    break;
                }
                if has_more && stop_on_unverified && unverified && action == "click" {
                    stopped_early = true;
                    stop_reason =
                        Some("点击未引起画面或焦点变化，已自动熔断后续微批步骤。".to_string());
                    break;
                }
            }
            Err(err) => {
                stopped_early = true;
                stop_reason = Some(format!("第 {} 步（{action}）失败：{err:#}", idx + 1));
                break;
            }
        }
    }

    let mut reply = json!({
        "batch": true,
        "completed": completed,
        "total": steps.len(),
        "stopped_early": stopped_early,
        "results": results,
    });
    if batch_stuck {
        if let Some(obj) = reply.as_object_mut() {
            obj.insert("stuck".into(), json!(true));
            obj.insert("needs_help".into(), json!(true));
            obj.insert("no_progress_streak".into(), json!(batch_no_progress));
        }
    }
    if let Some(reason) = stop_reason {
        if let Some(obj) = reply.as_object_mut() {
            obj.insert("stop_reason".into(), json!(reason));
        }
    }
    Ok(reply)
}

/// Best-effort visual preview on the desktop overlay while a confirmation card
/// is waiting for the user's decision, highlighting the exact control or point
/// about to be clicked/filled. Never fails or blocks confirmation.
pub fn preview_computer_confirm_target(tool: &str, args: &Value, hint: &str) {
    let target = if tool == "screen_batch" {
        args.get("steps")
            .and_then(Value::as_array)
            .and_then(|steps| {
                steps.iter().find(|step| {
                    step.get("ref").and_then(Value::as_str).is_some()
                        || (step.get("x").and_then(Value::as_f64).is_some()
                            && step.get("y").and_then(Value::as_f64).is_some())
                        || step.get("label").and_then(Value::as_str).is_some()
                })
            })
            .unwrap_or(args)
    } else {
        args
    };

    if let Some(refer) = target
        .get("ref")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Ok((x, y, label, _)) = lookup(refer) {
            let shown = if hint.trim().is_empty() {
                if label.is_empty() {
                    "待你确认".to_string()
                } else {
                    format!("待你确认：{label}")
                }
            } else {
                hint.to_string()
            };
            let _ = ask_hand(
                "screen_preview_confirm",
                &json!({ "x": x, "y": y, "hint": shown, "duration_sec": 15.0 }),
            );
            return;
        }
    }
    if let (Some(x), Some(y)) = (
        target.get("x").and_then(Value::as_f64),
        target.get("y").and_then(Value::as_f64),
    ) {
        let _ = ask_hand(
            "screen_preview_confirm",
            &json!({ "x": x, "y": y, "hint": hint, "duration_sec": 15.0 }),
        );
        return;
    }
    if let Some(label) = target
        .get("label")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let app = target
            .get("app")
            .and_then(Value::as_str)
            .or_else(|| args.get("app").and_then(Value::as_str))
            .unwrap_or("");
        let shown = if hint.trim().is_empty() {
            format!("待你确认：{label}")
        } else {
            hint.to_string()
        };
        let _ = ask_hand(
            "screen_preview_confirm",
            &json!({ "app": app, "label": label, "hint": shown, "duration_sec": 15.0 }),
        );
    }
}

/// Return the last target app name seen by computer tools, for pre-execution
/// risk checks when a subsequent `screen_type` / `screen_press` omits `app`.
pub fn last_computer_app() -> Option<String> {
    let app = LAST_APP.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if app.trim().is_empty() {
        None
    } else {
        Some(app)
    }
}

/// Resolve a cached snapshot target ref (e.g. `@e5`) to its human-readable label
/// for pre-execution safety checks without triggering any OS call.
pub fn lookup_computer_target_label(refer: &str) -> Option<String> {
    lookup(refer)
        .ok()
        .map(|(_, _, label, _)| label)
        .filter(|label| !label.trim().is_empty())
}

fn enrich_for_safety_gate(args: &Value) -> Value {
    let mut out = args.clone();
    let last_app = LAST_APP.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if let Some(obj) = out.as_object_mut() {
        let missing_app = obj
            .get("app")
            .and_then(Value::as_str)
            .map(|s| s.trim().is_empty())
            .unwrap_or(true);
        if missing_app && !last_app.is_empty() {
            obj.insert("app".into(), json!(last_app));
        }
        let missing_label = obj
            .get("label")
            .and_then(Value::as_str)
            .map(|s| s.trim().is_empty())
            .unwrap_or(true);
        if missing_label {
            if let Some(refer) = obj
                .get("ref")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                if let Ok((_, _, label, _)) = lookup(refer) {
                    if !label.is_empty() {
                        obj.insert("label".into(), json!(label));
                    }
                }
            }
        }
        for (ref_key, label_key) in [("from_ref", "from_label"), ("to_ref", "to_label")] {
            let missing = obj
                .get(label_key)
                .and_then(Value::as_str)
                .map(|s| s.trim().is_empty())
                .unwrap_or(true);
            if missing {
                if let Some(refer) = obj
                    .get(ref_key)
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                {
                    if let Ok((_, _, label, _)) = lookup(refer) {
                        if !label.is_empty() {
                            obj.insert(label_key.into(), json!(label));
                        }
                    }
                }
            }
        }
        if let Some(steps) = obj.get_mut("steps").and_then(Value::as_array_mut) {
            for step in steps.iter_mut() {
                *step = enrich_for_safety_gate(step);
            }
        }
    }
    out
}

/// Shared safety gate for external MCP callers (`agent-doctor mcp computer`).
/// Blocks payment, delete, external send, credential entry, and dangerous
/// terminal commands unless the caller explicitly passes `confirm_risk: true`.
fn check_mcp_safety_gate(tool_name: &str, args: &Value) -> Result<(), String> {
    if args.get("confirm_risk").and_then(Value::as_bool) == Some(true) {
        return Ok(());
    }
    let enriched = enrich_for_safety_gate(args);
    if let Some(finding) =
        agent_doctor_core::computer_safety::assess_screen_action(tool_name, &enriched)
    {
        return Err(format!(
            "已拦截高风险操作（{}）：{}。请先征得用户明确同意，再传 confirm_risk: true 执行。",
            finding.reason_zh, tool_name
        ));
    }
    Ok(())
}

fn lookup(refer: &str) -> Result<(f64, f64, String, bool)> {
    let n: usize = refer
        .trim()
        .trim_start_matches('@')
        .trim_start_matches('e')
        .trim_start_matches('E')
        .parse()
        .context("ref must look like @e1 from screen_snapshot")?;
    let guard = TARGETS.lock().unwrap_or_else(|e| e.into_inner());
    let target = guard
        .get(n.checked_sub(1).unwrap_or(usize::MAX))
        .context("that ref is stale. Call screen_snapshot again.")?;
    Ok((target.x, target.y, target.label.clone(), target.is_ocr))
}

fn ok_response(id: Option<Value>, result: Value) -> McpResponse {
    McpResponse {
        jsonrpc: "2.0",
        id,
        result: Some(result),
        error: None,
    }
}

fn err_response(id: Option<Value>, code: i64, message: String) -> McpResponse {
    use crate::mcp::McpError;
    McpResponse {
        jsonrpc: "2.0",
        id,
        result: None,
        error: Some(McpError {
            code,
            message,
            data: None,
        }),
    }
}

fn write_response(response: &McpResponse, content_length: bool) -> Result<()> {
    let body = serde_json::to_string(response)?;
    let stdout = io::stdout();
    let mut out = stdout.lock();
    if content_length {
        write!(out, "Content-Length: {}\r\n\r\n{}", body.len(), body)?;
    } else {
        writeln!(out, "{body}")?;
    }
    out.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        finish_ref_click, join_view, number_controls, parse_hand_reply, plan_click,
        tool_definitions, tool_result_blocks, wants_view, ClickPlan, Target, TARGETS,
    };
    use serde_json::json;

    #[test]
    fn reply_line_parses_with_newline() {
        let value = parse_hand_reply("{\"ok\":true,\"result\":{\"clicked\":\"point\"}}\n").unwrap();
        assert_eq!(value["clicked"], "point");
    }

    #[test]
    fn number_controls_includes_rows_and_fields() {
        let raw = "row\t张三\t120\t240\ntext field\t搜索\t80\t60\nbutton\t发送\t500\t400\n";
        let (numbered, targets) = number_controls(raw, 0);
        assert_eq!(targets.len(), 3);
        assert!(numbered.contains("@e1 row 张三 120 240"));
        assert!(numbered.contains("@e2 text field 搜索 80 60"));
        assert!(numbered.contains("@e3 button 发送 500 400"));
    }

    #[test]
    fn numbers_after_an_action_do_not_reuse_old_refs() {
        let (numbered, _) = number_controls("button\t删除\t10\t20\n", 6);
        assert!(numbered.contains("@e7 button 删除 10 20"));
    }

    #[test]
    fn only_finished_actions_bring_a_view() {
        let done = json!({ "clicked": "@e1" });
        assert!(wants_view("screen_click", &json!({}), &done));
        assert!(wants_view("screen_open", &json!({ "look": true }), &done));
        assert!(!wants_view(
            "screen_click",
            &json!({ "look": false }),
            &done
        ));
        assert!(!wants_view(
            "screen_click",
            &json!({}),
            &json!({ "dry_run": true })
        ));
        assert!(!wants_view("screen_state", &json!({}), &done));
        assert!(!wants_view("screen_point", &json!({}), &done));
    }

    #[test]
    fn a_failed_look_keeps_the_action_result() {
        let done = json!({ "clicked": "@e1" });
        let joined = join_view(done.clone(), Err(anyhow::anyhow!("no window")));
        assert_eq!(joined["done"], done);
        assert_eq!(joined["look_failed"], "no window");
        let joined = join_view(
            done.clone(),
            Ok(json!({ "text": "rows", "image": "a.png" })),
        );
        assert_eq!(joined["done"], done);
        assert_eq!(joined["image"], "a.png");
    }

    #[test]
    fn every_action_tool_offers_the_look_switch() {
        for tool in tool_definitions() {
            assert_eq!(
                tool.input_schema["properties"].get("look").is_some(),
                super::is_computer_action(&tool.name),
                "{}",
                tool.name
            );
        }
    }

    #[test]
    fn tool_result_blocks_attaches_inline_png_image() {
        let dir = tempfile::tempdir().unwrap();
        let img = dir.path().join("snap.png");
        std::fs::write(&img, [0x89u8, b'P', b'N', b'G']).unwrap();
        let blocks = tool_result_blocks(&json!({
            "text": "ok",
            "image": img.to_string_lossy(),
        }))
        .unwrap();
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0]["type"], "text");
        assert_eq!(blocks[1]["type"], "image");
        assert_eq!(blocks[1]["mimeType"], "image/png");
        assert_eq!(blocks[1]["data"], "iVBORw==");
    }

    #[test]
    fn tool_result_blocks_rewrites_scale_to_match_sent_pixels() {
        let dir = tempfile::tempdir().unwrap();
        let img = dir.path().join("big.png");
        let mut pixels = image::RgbImage::new(1800, 1200);
        for (i, pixel) in pixels.pixels_mut().enumerate() {
            let n = (i % 251) as u8;
            *pixel = image::Rgb([n, n.wrapping_mul(3), 180]);
        }
        pixels.save(&img).unwrap();
        let blocks = tool_result_blocks(&json!({
            "text": "rows\n\nScreenshot file: x\nImage pixels: 1800x1200. Scale: 2.\nClick x,y are points (900x600), not image pixels. Divide a pixel position by the scale.",
            "image": img.to_string_lossy(),
            "pixel_width": 1800,
            "pixel_height": 1200,
            "scale": 2.0,
            "point_width": 900,
            "point_height": 600,
        }))
        .unwrap();
        assert_eq!(blocks[1]["mimeType"], "image/jpeg");
        let text = blocks[0]["text"].as_str().unwrap();
        let parsed: serde_json::Value = serde_json::from_str(text).unwrap();
        let send_w = parsed["pixel_width"].as_u64().unwrap();
        let scale = parsed["scale"].as_f64().unwrap();
        assert_eq!(parsed["point_width"], 900);
        assert!(send_w <= 1280);
        assert!((send_w as f64 / scale - 900.0).abs() < 0.5);
        assert!(parsed.get("image").is_none());
        let body = parsed["text"].as_str().unwrap();
        assert!(!body.contains("Screenshot file:"));
        assert!(body.contains(&format!("Image pixels: {send_w}x")));
    }

    #[test]
    fn finish_ref_click_preserves_dry_run_payload() {
        let dry = finish_ref_click(
            json!({ "dry_run": true, "would": "click", "x": 10.0, "y": 20.0 }),
            "@e5",
            "删除",
        );
        assert_eq!(dry["dry_run"], json!(true));
        assert_eq!(dry["would"], json!("click"));
        assert_eq!(dry["ref"], json!("@e5"));
        assert_eq!(dry["label"], json!("删除"));
        assert!(dry.get("clicked").is_none());

        let normal = finish_ref_click(json!({ "clicked": "point" }), "@e5", "删除");
        assert_eq!(normal, json!({ "clicked": "@e5", "label": "删除" }));
    }

    #[test]
    fn background_ref_click_uses_the_control_name() {
        *TARGETS.lock().unwrap_or_else(|e| e.into_inner()) = vec![Target {
            x: 746.0,
            y: 70.0,
            label: "智能搜索栏".into(),
            is_ocr: false,
            is_icon: false,
        }];
        let plan = plan_click(
            &json!({ "ref": "@e1", "app": "Safari", "x": 746.0, "y": 70.0 }),
            true,
        )
        .unwrap();
        assert_eq!(
            plan,
            ClickPlan::Label {
                app: "Safari".into(),
                label: "智能搜索栏".into(),
                refer: Some("@e1".into()),
            }
        );
        let nearby = plan_click(&json!({ "x": 750.0, "y": 72.0, "app": "Safari" }), true).unwrap();
        assert_eq!(
            nearby,
            ClickPlan::Label {
                app: "Safari".into(),
                label: "智能搜索栏".into(),
                refer: None,
            }
        );
        let drive = plan_click(&json!({ "ref": "@e1" }), false).unwrap();
        assert_eq!(drive, ClickPlan::Point { x: 746.0, y: 70.0 });
    }

    #[test]
    fn number_controls_numbers_ocr_targets_alongside_ax_rows() {
        let raw = "button\t返回\t40\t30\nocr\t文件传输助手\t180\t220\n";
        let (numbered, targets) = number_controls(raw, 2);
        assert!(numbered.contains("@e3 button 返回 40 30"));
        assert!(numbered.contains("@e4 ocr 文件传输助手 180 220"));
        assert_eq!(targets.len(), 2);
        assert_eq!(targets[1].label, "文件传输助手");
        assert_eq!((targets[1].x, targets[1].y), (180.0, 220.0));
        assert!(targets[1].is_ocr);

        *TARGETS.lock().unwrap_or_else(|e| e.into_inner()) = targets;
        // Foreground clicks OCR ref directly by coordinates.
        assert_eq!(
            plan_click(&json!({ "ref": "@e2" }), false).unwrap(),
            ClickPlan::Point { x: 180.0, y: 220.0 }
        );
        // Background rejects OCR ref with a clear plain-language hint instead of AX retries.
        let err = plan_click(&json!({ "ref": "@e2", "app": "WeChat" }), true)
            .unwrap_err()
            .to_string();
        assert!(err.contains("自绘界面"));
    }

    #[test]
    fn mcp_safety_gate_blocks_high_risk_calls_and_refs() {
        use super::check_mcp_safety_gate;

        assert!(check_mcp_safety_gate("screen_click", &json!({ "label": "立即支付" })).is_err());
        assert!(
            check_mcp_safety_gate("screen_click", &json!({ "label": "Delete forever" })).is_err()
        );
        assert!(
            check_mcp_safety_gate("screen_menu", &json!({ "path": ["文件", "移到废纸篓"] }))
                .is_err()
        );
        assert!(check_mcp_safety_gate(
            "screen_type",
            &json!({ "app": "Terminal", "text": "rm -rf /tmp/x" })
        )
        .is_err());
        assert!(check_mcp_safety_gate(
            "screen_batch",
            &json!({
                "app": "微信",
                "steps": [
                    { "action": "type", "text": "你好" },
                    { "action": "press", "key": "return" }
                ]
            })
        )
        .is_err());

        // Clicking an @eN ref whose target label is high-risk is also blocked.
        {
            let mut guard = TARGETS.lock().unwrap_or_else(|e| e.into_inner());
            *guard = vec![Target {
                x: 100.0,
                y: 200.0,
                label: "确认删除".into(),
                is_ocr: false,
                is_icon: false,
            }];
        }
        assert!(check_mcp_safety_gate("screen_click", &json!({ "ref": "@e1" })).is_err());

        // Benign clicks and explicit confirm_risk: true pass.
        assert!(check_mcp_safety_gate("screen_click", &json!({ "label": "搜索" })).is_ok());
        assert!(check_mcp_safety_gate("screen_click", &json!({ "label": "Payload" })).is_ok());
        assert!(check_mcp_safety_gate(
            "screen_click",
            &json!({ "label": "立即支付", "confirm_risk": true })
        )
        .is_ok());
    }

    #[test]
    fn self_heal_shortcut_maps_harmless_and_refuses_risky_labels() {
        assert!(super::plan_self_heal_shortcut("全选").is_some());
        assert!(super::plan_self_heal_shortcut("Copy").is_some());
        assert!(super::plan_self_heal_shortcut("粘贴").is_some());
        assert!(super::plan_self_heal_shortcut("撤销").is_some());
        // High-risk labels must never be mapped to shortcuts.
        assert!(super::plan_self_heal_shortcut("删除").is_none());
        assert!(super::plan_self_heal_shortcut("确认删除").is_none());
        assert!(super::plan_self_heal_shortcut("发送").is_none());
        assert!(super::plan_self_heal_shortcut("立即支付").is_none());

        let zh_paths = super::plan_self_heal_menu_paths("全选");
        assert!(zh_paths
            .iter()
            .any(|p| p == &vec!["编辑".to_string(), "全选".to_string()]));
        let en_paths = super::plan_self_heal_menu_paths("Select All");
        assert!(en_paths
            .iter()
            .any(|p| p == &vec!["Edit".to_string(), "Select All".to_string()]));
    }

    #[test]
    fn no_progress_circuit_breaker_trips_at_two_and_resets_on_verified() {
        super::reset_no_progress_streak();
        assert_eq!(super::record_step_progress(Some(false)), (1, false));
        assert_eq!(super::record_step_progress(Some(false)), (2, true));
        assert_eq!(super::record_step_progress(Some(true)), (0, false));
        assert_eq!(super::record_step_progress(Some(false)), (1, false));
        super::reset_no_progress_streak();
    }
}
