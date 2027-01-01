use serde_json::{json, Value};

use agent_doctor_core::send_image::{
    click_scale_for_send, encode_image, encode_screen_image, EncodedImage,
};

use super::safety_gate::{assess_screen_action, RiskFinding};

/// One computer task. `allowed` starts as the person's sentence. Approved
/// app names and typed text are added so the same step is not asked twice.
pub(super) struct ScreenTask {
    pub(super) open: bool,
    pub(super) allowed: String,
}

/// Longer names that contain a shorter app name. 企业微信 is not 微信.
const LONGER_APP_NAMES: &[&str] = &["微信开发者工具", "企业微信"];

/// Common Chinese/English names for the same desktop app so saying "打开微信"
/// and calling `screen_open(app: "WeChat")` do not trigger a second card.
const APP_ALIASES: &[&[&str]] = &[
    &["微信", "wechat"],
    &["企业微信", "wecom", "wxwork"],
    &["钉钉", "dingtalk"],
    &["飞书", "feishu", "lark"],
    &["千牛", "qianniu", "aliworkbench"],
    &["备忘录", "notes"],
    &["访达", "finder"],
    &["短信", "信息", "messages"],
    &["邮件", "mail"],
    &["日历", "calendar"],
    &["计算器", "calculator"],
];

fn app_alias_names(app: &str) -> Vec<&str> {
    let lower = app.to_lowercase();
    for group in APP_ALIASES {
        if group.iter().any(|name| name.eq_ignore_ascii_case(&lower)) {
            return group.to_vec();
        }
    }
    vec![app]
}

fn single_app_in_text(allowed: &str, candidate: &str) -> bool {
    let mut haystack = allowed.to_lowercase();
    let needle = candidate.to_lowercase();
    for name in LONGER_APP_NAMES {
        let name = name.to_lowercase();
        if name != needle && name.contains(&needle) {
            haystack = haystack.replace(&name, " ");
        }
    }
    haystack.contains(&needle)
}

/// The app name (or its known bilingual alias) has to appear on its own.
/// A longer name that merely contains those characters does not count.
fn app_is_allowed(allowed: &str, app: &str) -> bool {
    let app = app.trim();
    if app.is_empty() {
        return true;
    }
    app_alias_names(app)
        .into_iter()
        .any(|candidate| single_app_in_text(allowed, candidate))
}

/// Strip punctuation and spaces so a trailing `？` or `。` does not force a
/// second confirmation card when the words themselves are the same.
fn normalize_words(text: &str) -> String {
    text.chars()
        .filter(|ch| {
            !ch.is_whitespace()
                && !matches!(
                    ch,
                    '。' | '，'
                        | '！'
                        | '？'
                        | '：'
                        | '；'
                        | '、'
                        | '“'
                        | '”'
                        | '‘'
                        | '’'
                        | '（'
                        | '）'
                        | '「'
                        | '」'
                        | '.'
                        | ','
                        | '!'
                        | '?'
                        | ':'
                        | ';'
                        | '"'
                        | '\''
                        | '('
                        | ')'
                )
        })
        .flat_map(char::to_lowercase)
        .collect()
}

fn text_is_allowed(allowed: &str, text: &str) -> bool {
    let needle = normalize_words(text);
    if needle.is_empty() {
        return true;
    }
    normalize_words(allowed).contains(&needle)
}

/// Only the last screen step in one reply needs to bring the window back.
pub(super) fn window_is_seen_later(later: &[String]) -> bool {
    later
        .iter()
        .any(|name| name == "screen_snapshot" || agent_doctor_mcp::is_computer_action(name))
}

fn assess_single_screen_risk(tool: &str, arguments: &Value) -> Option<RiskFinding> {
    let mut base = arguments.clone();
    let missing_app = base
        .get("app")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .is_empty();
    if missing_app {
        if let Some(last_app) = agent_doctor_mcp::last_computer_app() {
            if let Some(obj) = base.as_object_mut() {
                obj.insert("app".to_string(), Value::String(last_app));
            }
        }
    }
    // Always resolve `@eN` refs even when a benign `label` was also
    // supplied, so a decoy label cannot mask a high-risk target.
    if let Some(refer) = base.get("ref").and_then(Value::as_str) {
        if let Some(resolved) = agent_doctor_mcp::lookup_computer_target_label(refer) {
            let mut by_ref = base.clone();
            if let Some(obj) = by_ref.as_object_mut() {
                obj.insert("label".to_string(), Value::String(resolved));
            }
            if let Some(risk) = assess_screen_action(tool, &by_ref) {
                return Some(risk);
            }
        }
    }
    assess_screen_action(tool, &base)
}

pub(super) fn assess_computer_risk_with_context(
    tool: &str,
    arguments: &Value,
) -> Option<(RiskFinding, Value)> {
    if tool == "screen_batch" {
        let top_app = arguments
            .get("app")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let steps = arguments.get("steps").and_then(Value::as_array)?;
        for step in steps {
            let action = step
                .get("action")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            let mapped_tool = match action {
                "click" => "screen_click",
                "type" => "screen_type",
                "press" => "screen_press",
                "set" => "screen_set",
                _ => continue,
            };
            let mut step_args = step.clone();
            if !top_app.is_empty()
                && step_args
                    .get("app")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("")
                    .is_empty()
            {
                if let Some(obj) = step_args.as_object_mut() {
                    obj.insert("app".to_string(), Value::String(top_app.to_string()));
                }
            }
            if let Some(risk) = assess_single_screen_risk(mapped_tool, &step_args) {
                return Some((risk, step_args));
            }
        }
        return None;
    }
    assess_single_screen_risk(tool, arguments).map(|risk| (risk, arguments.clone()))
}

/// A later click asks again when it opens an app, or types words, that the
/// person has not already allowed.
pub(super) fn screen_action_outside(allowed: &str, arguments: &serde_json::Value) -> bool {
    for key in ["app", "text"] {
        let Some(value) = arguments.get(key).and_then(serde_json::Value::as_str) else {
            continue;
        };
        let value = value.trim();
        if value.is_empty() || value.starts_with("@e") {
            continue;
        }
        let named = if key == "app" {
            app_is_allowed(allowed, value)
        } else {
            text_is_allowed(allowed, value)
        };
        if !named {
            return true;
        }
    }
    if let Some(steps) = arguments.get("steps").and_then(serde_json::Value::as_array) {
        if steps
            .iter()
            .any(|step| screen_action_outside(allowed, step))
        {
            return true;
        }
    }
    false
}

pub(super) fn remember_screen_args(allowed: &mut String, arguments: &serde_json::Value) {
    for key in ["app", "text"] {
        let Some(value) = arguments.get(key).and_then(serde_json::Value::as_str) else {
            continue;
        };
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        allowed.push(' ');
        allowed.push_str(value);
    }
    if let Some(steps) = arguments.get("steps").and_then(serde_json::Value::as_array) {
        for step in steps {
            remember_screen_args(allowed, step);
        }
    }
}

/// The first card shows the person's sentence. A changed app or message
/// shows only the new part.
pub(super) fn screen_confirm_detail(
    prompt: &str,
    allowed: &str,
    arguments: &serde_json::Value,
    first: bool,
    outside: bool,
    zh: bool,
) -> String {
    if first || !outside {
        let text = prompt.trim();
        let cut: String = text.chars().take(200).collect();
        return if cut.chars().count() < text.chars().count() {
            format!("{cut}…")
        } else {
            cut
        };
    }
    let mut parts = Vec::new();
    if let Some(app) = arguments
        .get("app")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty() && !app_is_allowed(allowed, value))
    {
        parts.push(if zh {
            format!("打开{app}")
        } else {
            format!("Open {app}")
        });
    }
    if let Some(text) = arguments
        .get("text")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty() && !text_is_allowed(allowed, value))
    {
        parts.push(if zh {
            format!("输入「{text}」")
        } else {
            format!("Type \"{text}\"")
        });
    }
    if parts.is_empty() {
        return prompt.trim().to_string();
    }
    parts.join(if zh { "，" } else { ", " })
}

pub(super) struct PendingScreenImage {
    pub(super) path: String,
    pub(super) point_width: Option<f64>,
    pub(super) point_height: Option<f64>,
    pub(super) crop_offset: Option<(f64, f64)>,
    /// Already shrunk for send; reused when attaching so scale text and bytes match.
    pub(super) encoded: Option<EncodedImage>,
}

fn json_number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_i64().map(|n| n as f64))
        .or_else(|| value.as_u64().map(|n| n as f64))
        .filter(|n| *n > 0.0)
}

fn json_coord(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_i64().map(|n| n as f64))
        .or_else(|| value.as_u64().map(|n| n as f64))
        .filter(|n| n.is_finite())
}

pub(super) fn prepare_screen_image(tool_output: &str) -> Option<PendingScreenImage> {
    let parsed: Value = serde_json::from_str(tool_output).ok()?;
    let path = parsed.get("image").and_then(Value::as_str)?.trim();
    if path.is_empty() {
        return None;
    }
    let path = path.to_string();
    let encoded = encode_screen_image(std::path::Path::new(&path));
    let crop_offset = match (
        parsed.get("crop_offset_x").and_then(json_coord),
        parsed.get("crop_offset_y").and_then(json_coord),
    ) {
        (Some(ox), Some(oy)) => Some((ox, oy)),
        _ => None,
    };
    Some(PendingScreenImage {
        path,
        point_width: parsed.get("point_width").and_then(json_number),
        point_height: parsed.get("point_height").and_then(json_number),
        crop_offset,
        encoded,
    })
}

fn is_screen_image_message(message: &Value) -> bool {
    message.get("role").and_then(Value::as_str) == Some("user")
        && message
            .get("content")
            .and_then(Value::as_array)
            .is_some_and(|parts| {
                parts
                    .iter()
                    .any(|p| p.get("type").and_then(Value::as_str) == Some("image_url"))
            })
}

fn is_crop_image_message(message: &Value) -> bool {
    if !is_screen_image_message(message) {
        return false;
    }
    message
        .get("content")
        .and_then(Value::as_array)
        .is_some_and(|parts| {
            parts.iter().any(|p| {
                p.get("type").and_then(Value::as_str) == Some("text")
                    && p.get("text").and_then(Value::as_str).is_some_and(|t| {
                        t.contains("局部截图") || t.contains("Local crop screenshot")
                    })
            })
        })
}

pub(super) fn has_screen_image(messages: &[Value]) -> bool {
    messages.iter().any(is_screen_image_message)
}

pub(super) fn strip_screen_images(messages: &mut Vec<Value>) {
    messages.retain(|msg| !is_screen_image_message(msg));
}

pub(super) fn strip_crop_images(messages: &mut Vec<Value>) {
    messages.retain(|msg| !is_crop_image_message(msg));
}

pub(super) fn screen_image_caption(
    shot: &PendingScreenImage,
    encoded_w: u32,
    encoded_h: u32,
    zh: bool,
) -> String {
    let scale = shot
        .point_width
        .and_then(|pw| click_scale_for_send(encoded_w, pw))
        .map(|s| (s * 1000.0).round() / 1000.0);
    if let Some((ox, oy)) = shot.crop_offset {
        let ox = ox.round() as i64;
        let oy = oy.round() as i64;
        return match (zh, scale, encoded_w > 0 && encoded_h > 0) {
            (true, Some(scale), true) => {
                let point_w = shot.point_width.unwrap_or(0.0).round() as i64;
                let point_h = shot
                    .point_height
                    .or(shot.point_width)
                    .unwrap_or(0.0)
                    .round() as i64;
                format!(
                    "这是刚才放大或变化区域的局部截图（发给你的图是 {encoded_w}×{encoded_h} 像素，scale={scale}，起点偏移=({ox}, {oy}) pt，区域大小约 {point_w}×{point_h} pt）。如果要从这张小图估坐标，点击点 = ({ox}, {oy}) + 像素 ÷ scale；清单里的 @eN 已经是完整窗口坐标，直接用，不要再换算。"
                )
            }
            (false, Some(scale), true) => {
                let point_w = shot.point_width.unwrap_or(0.0).round() as i64;
                let point_h = shot
                    .point_height
                    .or(shot.point_width)
                    .unwrap_or(0.0)
                    .round() as i64;
                format!(
                    "Local crop screenshot ({encoded_w}×{encoded_h} px as sent, scale={scale}, snapshot offset=({ox}, {oy}) pt, crop size about {point_w}×{point_h} pt). Click points = ({ox}, {oy}) + image pixels ÷ scale. @eN rows are already full-window click points — use them as-is."
                )
            }
            (true, _, _) => format!(
                "这是局部截图（起点偏移=({ox}, {oy}) pt）。优先直接用清单里的 @eN；如按图估坐标，需加上起点偏移 ({ox}, {oy})。"
            ),
            (false, _, _) => format!(
                "Local crop screenshot (snapshot offset=({ox}, {oy}) pt). Prefer @eN; add offset ({ox}, {oy}) if estimating coordinates from pixels."
            ),
        };
    }
    match (zh, scale, encoded_w > 0 && encoded_h > 0) {
        (true, Some(scale), true) => {
            let point_w = shot.point_width.unwrap_or(0.0).round() as i64;
            let point_h = shot
                .point_height
                .or(shot.point_width)
                .unwrap_or(0.0)
                .round() as i64;
            format!(
                "这是刚才看屏幕得到的当前窗口截图（发给你的图是 {encoded_w}×{encoded_h} 像素，scale={scale}）。从图上量到的像素 ÷ scale 就是点击用的点（点的范围约 {point_w}×{point_h}）。清单里的 @eN 已经是点击点，直接用，不要再换算。"
            )
        }
        (false, Some(scale), true) => {
            let point_w = shot.point_width.unwrap_or(0.0).round() as i64;
            let point_h = shot
                .point_height
                .or(shot.point_width)
                .unwrap_or(0.0)
                .round() as i64;
            format!(
                "Current window screenshot ({encoded_w}×{encoded_h} px as sent, scale={scale}). Click points = image pixels ÷ scale (point size about {point_w}×{point_h}). @eN rows are already click points — use them as-is."
            )
        }
        (true, _, _) => {
            "这是刚才看屏幕得到的当前窗口截图，请结合上面的控件编号和画面判断下一步。优先用 @eN；只有清单没有的控件才按图估坐标。".into()
        }
        (false, _, _) => {
            "Current window screenshot from screen_snapshot. Prefer @eN; estimate x,y from the image only when a control is not listed.".into()
        }
    }
}

pub(super) fn attach_screen_image(messages: &mut Vec<Value>, shot: &PendingScreenImage, zh: bool) {
    let encoded = match shot.encoded.as_ref() {
        Some(encoded) => encoded.clone(),
        None => match encode_image(std::path::Path::new(&shot.path)) {
            Some(encoded) => encoded,
            None => return,
        },
    };
    // For a local crop (ROI or `screen_zoom`), keep the latest full-window
    // screenshot intact and only replace any prior crop so the model never
    // loses global layout context.
    if shot.crop_offset.is_some() {
        strip_crop_images(messages);
    } else {
        strip_screen_images(messages);
    }
    let caption = screen_image_caption(shot, encoded.width, encoded.height, zh);
    messages.push(json!({
        "role": "user",
        "content": [
            {
                "type": "text",
                "text": caption
            },
            {
                "type": "image_url",
                "image_url": {
                    "url": format!("data:{};base64,{}", encoded.media_type, encoded.base64)
                }
            }
        ]
    }));
}

pub(super) fn is_image_rejected_error(message: &str) -> bool {
    let lower = message.to_lowercase();
    [
        "image_url",
        "vision",
        "multimodal",
        "image input",
        "image is not supported",
        "images are not supported",
        "does not support image",
        "does not support images",
        "unsupported image",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}
/// Read-only screen looks skip approval; clicks, typing, and moves ask first.
pub(super) fn screen_tool_needs_approval(tool: &str) -> bool {
    !matches!(
        tool,
        "screen_snapshot"
            | "screen_current"
            | "screen_history_search"
            | "screen_zoom"
            | "screen_apps"
            | "screen_windows"
            | "screen_state"
            | "screen_point"
    )
}
