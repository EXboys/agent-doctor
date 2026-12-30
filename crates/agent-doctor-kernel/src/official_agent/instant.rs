//! Instant local computer-use commands (zero LLM round-trip).
//!
//! Short, unambiguous navigation utterances such as scrolling, switching tabs,
//! zooming, opening a named app, pressing a safe shortcut, or repeating the
//! previous scroll ("再多滚一点") execute straight against `call_computer_tool`
//! without waiting on a model or consuming tokens.
//!
//! Anything ambiguous, multi-step, file/URL-like, or destructive returns `None`
//! so the normal built-in agent loop (and its confirmation gate) handles it.
//!
//! Idea reference: `walidboulanouar/freefall` (`src/freefall/instant.py`, MIT).

use std::sync::atomic::AtomicBool;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::Result;
use serde_json::json;

use agent_doctor_core::computer_clock::{record_clock, ClockRecord};
use agent_doctor_core::computer_prefs::{effective_computer_mode, ComputerMode};
use agent_doctor_core::usage::TokenUsage;
use agent_doctor_mcp::call_computer_tool;

use super::safety_gate::{assess_screen_action, assess_terminal_text};
use super::{ensure_not_cancelled, OfficialAgentEvent, OfficialAgentOptions, OfficialAgentReport};

/// How long "再来" / "再多滚一点" / "a bit more" remembers the last scroll.
const REPEAT_WINDOW: Duration = Duration::from_secs(15);

/// Maximum character length considered for an instant command.
const MAX_INPUT_CHARS: usize = 48;

/// Default and preset scroll steps (clamped to `1..=12` to match the hand).
const SCROLL_LITTLE: i64 = 2;
const SCROLL_DEFAULT: i64 = 4;
const SCROLL_HALF_PAGE: i64 = 5;
const SCROLL_MORE: i64 = 8;
const SCROLL_PAGE: i64 = 10;

const FILE_EXTENSIONS: &[&str] = &[
    ".md", ".txt", ".rs", ".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".json", ".toml", ".yaml",
    ".yml", ".py", ".go", ".java", ".kt", ".swift", ".c", ".cc", ".cpp", ".h", ".hpp", ".html",
    ".htm", ".css", ".scss", ".less", ".xml", ".svg", ".pdf", ".doc", ".docx", ".xls", ".xlsx",
    ".ppt", ".pptx", ".csv", ".png", ".jpg", ".jpeg", ".gif", ".webp", ".bmp", ".ico", ".mp3",
    ".wav", ".m4a", ".mp4", ".mov", ".mkv", ".zip", ".tar", ".gz", ".tgz", ".7z", ".rar", ".dmg",
    ".pkg", ".iso", ".log", ".env", ".sh", ".zsh", ".bash", ".sql", ".db", ".sqlite", ".lock",
    ".ini", ".cfg", ".conf",
];

const ZH_TASKY_TOKENS: &[&str] = &[
    "文件夹",
    "文件",
    "目录",
    "项目",
    "工程",
    "代码",
    "网页",
    "网址",
    "链接",
    "页面",
    "标签页",
    "标签",
    "窗口",
    "控制台",
    "这个",
    "那个",
    "刚才",
    "上面",
    "下面",
    "然后",
    "并且",
    "以及",
    "顺便",
    "里的",
    "中的",
    "里面",
    "它",
    "并",
    "再",
    "把",
    "给",
    "去",
    "看",
    "查",
    "找",
    "搜",
    "发",
    "写",
    "改",
    "删",
    "关",
    "帮",
    "里",
    "的",
];

const EN_TASKY_WORDS: &[&str] = &[
    "file",
    "folder",
    "directory",
    "dir",
    "project",
    "repo",
    "page",
    "webpage",
    "website",
    "site",
    "url",
    "link",
    "tab",
    "window",
    "it",
    "this",
    "that",
    "them",
    "and",
    "then",
    "in",
    "into",
    "on",
    "to",
    "with",
    "for",
    "from",
    "of",
    "the",
    "my",
    "a",
    "an",
    "new",
    "all",
    "up",
    "down",
    "back",
    "here",
    "there",
    "search",
    "find",
    "check",
    "read",
    "edit",
    "send",
    "write",
    "delete",
    "close",
    "settings",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollDirection {
    Up,
    Down,
}

impl ScrollDirection {
    fn as_str(self) -> &'static str {
        match self {
            Self::Up => "up",
            Self::Down => "down",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LastScroll {
    pub direction: ScrollDirection,
    pub amount: i64,
    pub at: Instant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstantAction {
    Scroll {
        direction: ScrollDirection,
        amount: i64,
    },
    Press {
        key: String,
        zh_done: String,
        en_done: String,
    },
    Open {
        app: String,
    },
    ClickCursor,
    Type {
        text: String,
    },
}

static LAST_SCROLL: Mutex<Option<LastScroll>> = Mutex::new(None);

fn load_last_scroll() -> Option<LastScroll> {
    LAST_SCROLL.lock().ok().and_then(|guard| *guard)
}

fn store_last_scroll(direction: ScrollDirection, amount: i64) {
    if let Ok(mut guard) = LAST_SCROLL.lock() {
        *guard = Some(LastScroll {
            direction,
            amount,
            at: Instant::now(),
        });
    }
}

fn instant_tool_spec(action: &InstantAction) -> (&'static str, serde_json::Value, String) {
    match action {
        InstantAction::Scroll { direction, amount } => (
            "screen_scroll",
            json!({
                "direction": direction.as_str(),
                "amount": amount,
                "at_cursor": true,
            }),
            direction.as_str().to_string(),
        ),
        InstantAction::Press { key, .. } => ("screen_press", json!({ "key": key }), key.clone()),
        InstantAction::Open { app } => ("screen_open", json!({ "app": app }), app.clone()),
        InstantAction::ClickCursor => (
            "screen_click",
            json!({ "at_cursor": true }),
            "cursor".to_string(),
        ),
        InstantAction::Type { text } => (
            "screen_type",
            json!({ "text": text }),
            format!("{} chars", text.chars().count()),
        ),
    }
}

fn instant_hits_safety_gate(action: &InstantAction, active_app: Option<&str>) -> bool {
    let (tool, mut args, _) = instant_tool_spec(action);
    if let Some(app) = active_app.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(obj) = args.as_object_mut() {
            obj.entry("app").or_insert_with(|| json!(app));
        }
    }
    assess_screen_action(tool, &args).is_some()
}

/// Try to match and execute a single short local computer-use command.
///
/// Returns `None` when computer use is off, the utterance does not match an
/// unambiguous instant action, or the action is potentially destructive.
pub fn try_run_instant_command<F>(
    raw_text: &str,
    options: &OfficialAgentOptions,
    cancel: &AtomicBool,
    mut on_event: F,
) -> Option<Result<OfficialAgentReport>>
where
    F: FnMut(OfficialAgentEvent),
{
    if options.read_only
        || !options.computer_tools
        || !crate::browser_tools_gate::browser_tools_allowed()
    {
        return None;
    }
    let mode = effective_computer_mode();
    if matches!(mode, ComputerMode::Guide | ComputerMode::Background) {
        return None;
    }

    let action = parse_instant(raw_text, load_last_scroll(), Instant::now())?;
    let active_app = agent_doctor_mcp::last_computer_app();
    if instant_hits_safety_gate(&action, active_app.as_deref()) {
        return None;
    }
    let is_en = options
        .locale
        .as_deref()
        .is_some_and(|loc| loc.eq_ignore_ascii_case("en"));

    Some(execute_instant(
        raw_text.trim(),
        action,
        options,
        cancel,
        is_en,
        &mut on_event,
    ))
}

fn execute_instant<F>(
    user_text: &str,
    action: InstantAction,
    options: &OfficialAgentOptions,
    cancel: &AtomicBool,
    is_en: bool,
    on_event: &mut F,
) -> Result<OfficialAgentReport>
where
    F: FnMut(OfficialAgentEvent),
{
    ensure_not_cancelled(cancel)?;

    let (tool, args, target) = instant_tool_spec(&action);

    let call_id = "instant-1".to_string();
    on_event(OfficialAgentEvent::Tool {
        id: call_id.clone(),
        tool: tool.to_string(),
        target: Some(target),
    });

    let started = Instant::now();
    let call_result = call_computer_tool(tool, &args);
    let elapsed_ms = started.elapsed().as_millis() as u64;
    let success = call_result.is_ok();
    record_clock(&ClockRecord {
        ts_ms: ClockRecord::now_ms(),
        source: "instant".to_string(),
        tool: tool.to_string(),
        mode: effective_computer_mode().as_str().to_string(),
        ok: success,
        dispatch_ms: Some(elapsed_ms),
        total_ms: elapsed_ms,
        ..Default::default()
    });
    on_event(OfficialAgentEvent::ToolResult {
        id: call_id,
        tool: tool.to_string(),
        success,
    });

    let answer = match call_result {
        Ok(value) => {
            let dry_run = value
                .get("dry_run")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let unverified = value.get("verified").and_then(|v| v.as_bool()) == Some(false);
            if !dry_run {
                if let InstantAction::Scroll { direction, amount } = &action {
                    store_last_scroll(*direction, *amount);
                }
                if unverified {
                    if is_en {
                        "Action sent, but the screen and focus did not change. Please check the target before trying again.".to_string()
                    } else {
                        "操作已发出，但画面与焦点未见明显变化，请核对目标状态后再试。".to_string()
                    }
                } else {
                    format_done(&action, is_en)
                }
            } else if is_en {
                format!(
                    "Dry-run preview (not executed): {}",
                    format_done(&action, true)
                )
            } else {
                format!("试运行预览（未实际执行）：{}", format_done(&action, false))
            }
        }
        Err(err) => {
            let detail = err.to_string();
            format_failure(&detail, is_en)
        }
    };

    // Preserve the existing parked transcript when continuing an active turn.
    // If there is no prelude (e.g. first turn after restart where the desktop
    // sends the full history string), return an empty transcript so the next
    // model turn still receives the full history cleanly.
    let transcript = if options.prelude_messages.is_empty() {
        Vec::new()
    } else {
        let mut messages = options.prelude_messages.clone();
        messages.push(json!({ "role": "user", "content": user_text }));
        messages.push(json!({ "role": "assistant", "content": answer }));
        messages
    };

    Ok(OfficialAgentReport {
        answer,
        reasoning: None,
        streamed: false,
        model: "instant-local".to_string(),
        tool_calls: 1,
        rounds: 0,
        usage: TokenUsage::default(),
        transcript,
    })
}

fn format_done(action: &InstantAction, is_en: bool) -> String {
    match action {
        InstantAction::Scroll { direction, .. } => match (direction, is_en) {
            (ScrollDirection::Down, false) => "已向下滚动。".to_string(),
            (ScrollDirection::Up, false) => "已向上滚动。".to_string(),
            (ScrollDirection::Down, true) => "Scrolled down.".to_string(),
            (ScrollDirection::Up, true) => "Scrolled up.".to_string(),
        },
        InstantAction::Press {
            zh_done, en_done, ..
        } => {
            if is_en {
                en_done.clone()
            } else {
                zh_done.clone()
            }
        }
        InstantAction::Open { app } => {
            if is_en {
                format!("Opened {app}.")
            } else {
                format!("已打开 {app}。")
            }
        }
        InstantAction::ClickCursor => {
            if is_en {
                "Clicked.".to_string()
            } else {
                "已点击。".to_string()
            }
        }
        InstantAction::Type { .. } => {
            if is_en {
                "Typed the text.".to_string()
            } else {
                "已输入文字。".to_string()
            }
        }
    }
}

fn format_failure(detail: &str, is_en: bool) -> String {
    let trimmed = detail.trim();
    if trimmed.is_empty() {
        if is_en {
            "Could not run that action right now.".to_string()
        } else {
            "刚才没能执行这个操作。".to_string()
        }
    } else if is_en {
        format!("Could not finish that action: {trimmed}")
    } else if trimmed
        .chars()
        .any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
    {
        trimmed.to_string()
    } else {
        format!("刚才没能执行这个操作：{trimmed}")
    }
}

/// Pure matcher exposed for unit testing.
pub fn parse_instant(
    raw: &str,
    last_scroll: Option<LastScroll>,
    now: Instant,
) -> Option<InstantAction> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\n') || trimmed.contains('\r') {
        return None;
    }
    // Check explicit `type <text>` / `输入 <text>` before punctuation stripping
    // so users can dictate short phrases that contain commas or slashes.
    if let Some(action) = parse_instant_type(trimmed) {
        return Some(action);
    }
    if trimmed.chars().count() > MAX_INPUT_CHARS {
        return None;
    }

    if trimmed
        .chars()
        .any(|c| matches!(c, '?' | '？' | ',' | '，' | ';' | '；' | '、' | '/' | '\\'))
    {
        return None;
    }

    let cleaned = clean_utterance(trimmed);
    if cleaned.is_empty() {
        return None;
    }
    let lower = cleaned.to_lowercase();

    let recent = last_scroll.filter(|ls| now.saturating_duration_since(ls.at) <= REPEAT_WINDOW);

    if let Some(action) = parse_exact_shortcut(&lower) {
        return Some(action);
    }
    if matches!(
        lower.as_str(),
        "点" | "点一下" | "点击" | "左键" | "点这里" | "click" | "click here"
    ) {
        return Some(InstantAction::ClickCursor);
    }
    if let Some(action) = parse_repeat_scroll(&lower, recent) {
        return Some(action);
    }
    if let Some(action) = parse_scroll(&lower) {
        return Some(action);
    }
    if let Some(action) = parse_explicit_press(&lower) {
        return Some(action);
    }
    if let Some(action) = parse_open(&cleaned, &lower) {
        return Some(action);
    }

    None
}

/// Parse `输入 <text>` / `打字 <text>` / `type <text>` with safety guards.
/// Strips polite prefixes (`请`, `帮我`, `please`) and surrounding quotes.
fn parse_instant_type(trimmed: &str) -> Option<InstantAction> {
    let mut s = trimmed;
    for prefix in ["请帮我", "请你", "请", "帮我", "please ", "Please "] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.trim_start();
        }
    }
    let lower = s.to_lowercase();
    let offset = [
        "输入：",
        "输入:",
        "输入",
        "打字：",
        "打字:",
        "打字",
        "type ",
    ]
    .iter()
    .find(|p| lower.starts_with(**p))
    .map(|p| p.len())?;
    let mut text = s[offset..].trim();
    // Unwrap matching quotes if the user quoted the literal string.
    if text.len() >= 2
        && ((text.starts_with('"') && text.ends_with('"'))
            || (text.starts_with('\'') && text.ends_with('\''))
            || (text.starts_with('“') && text.ends_with('”'))
            || (text.starts_with('「') && text.ends_with('」')))
    {
        let first_len = text.chars().next()?.len_utf8();
        let last_len = text.chars().next_back()?.len_utf8();
        text = &text[first_len..text.len() - last_len];
    }
    if text.is_empty() || text.chars().count() > 120 {
        return None;
    }
    if matches!(
        text.to_ascii_lowercase().as_str(),
        "password" | "passcode" | "otp" | "code"
    ) || matches!(text, "密码" | "口令" | "验证码" | "账号" | "用户名")
    {
        return None;
    }
    // Reject obvious multi-step instructions or dangerous shell commands.
    if text.contains("然后") || text.contains("并按") || text.contains(" and press ") {
        return None;
    }
    if assess_terminal_text(text).is_some() {
        return None;
    }
    Some(InstantAction::Type {
        text: text.to_string(),
    })
}

fn clean_utterance(input: &str) -> String {
    // Collapse whitespace including full-width spaces.
    let mut s = input
        .split(|c: char| c.is_whitespace() || c == '\u{3000}')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");

    // Strip polite prefixes (loop once or twice for e.g. "请 帮我").
    let prefixes = [
        "请你",
        "请",
        "帮我",
        "麻烦你",
        "麻烦",
        "能不能帮我",
        "能不能",
        "能帮我",
        "可以帮我",
        "please ",
        "could you ",
        "can you ",
        "would you ",
    ];
    loop {
        let before = s.len();
        let lower = s.to_lowercase();
        for prefix in prefixes {
            if lower.starts_with(prefix) {
                s = s[prefix.len()..].trim_start().to_string();
                break;
            }
        }
        if s.len() == before {
            break;
        }
    }

    // Strip trailing punctuation and soft particles.
    loop {
        let before = s.len();
        s = s
            .trim_end_matches(|c: char| {
                c.is_whitespace() || matches!(c, '。' | '！' | '.' | '!' | '~' | '～')
            })
            .to_string();
        for suffix in ["一下", "吧", "呀", "啊", "呢"] {
            if s.ends_with(suffix) && s.len() > suffix.len() {
                s.truncate(s.len() - suffix.len());
                s = s.trim_end().to_string();
            }
        }
        if s.len() == before {
            break;
        }
    }

    s
}

fn press(key: &str, zh_done: &str, en_done: &str) -> InstantAction {
    InstantAction::Press {
        key: key.to_string(),
        zh_done: zh_done.to_string(),
        en_done: en_done.to_string(),
    }
}

fn parse_exact_shortcut(lower: &str) -> Option<InstantAction> {
    let action = match lower {
        // Switch tab (control+tab works on both macOS and Windows).
        "下一个标签页"
        | "下一个标签"
        | "下个标签页"
        | "下个标签"
        | "切到下一个标签页"
        | "切到下一个标签"
        | "切到下个标签页"
        | "切到下个标签"
        | "切换标签页"
        | "切换标签"
        | "切标签页"
        | "切标签"
        | "换个标签页"
        | "换个标签"
        | "next tab"
        | "switch tab"
        | "switch to next tab" => press(
            "control+tab",
            "已切换到下一个标签页。",
            "Switched to the next tab.",
        ),
        "上一个标签页"
        | "上一个标签"
        | "上个标签页"
        | "上个标签"
        | "切到上一个标签页"
        | "切到上一个标签"
        | "切到上个标签页"
        | "切到上个标签"
        | "previous tab"
        | "prev tab"
        | "switch to previous tab"
        | "switch to prev tab" => press(
            "control+shift+tab",
            "已切换到上一个标签页。",
            "Switched to the previous tab.",
        ),

        // Zoom (`command` maps to Ctrl on Windows in agent-doctor-computer).
        "放大" | "放大一点" | "放大点" | "页面放大" | "放大页面" | "网页放大" | "放大网页"
        | "放大视图" | "zoom in" | "zoom in a bit" | "zoom in a little" => {
            press("command+=", "已放大。", "Zoomed in.")
        }
        "缩小" | "缩小一点" | "缩小点" | "页面缩小" | "缩小页面" | "网页缩小" | "缩小网页"
        | "缩小视图" | "zoom out" | "zoom out a bit" | "zoom out a little" => {
            press("command+-", "已缩小。", "Zoomed out.")
        }
        "重置缩放" | "恢复缩放" | "恢复默认大小" | "恢复默认缩放" | "恢复原大小" | "reset zoom"
        | "actual size" | "zoom reset" => press("command+0", "已恢复默认大小。", "Reset zoom."),

        // Common safe shortcuts.
        "新建标签页" | "新建标签" | "新标签页" | "打开新标签页" | "打开新标签" | "开个新标签页"
        | "开个新标签" | "new tab" | "open new tab" | "open a new tab" => {
            press("command+t", "已新建标签页。", "Opened a new tab.")
        }
        "撤销" | "撤回" | "undo" => press("command+z", "已撤销。", "Undone."),
        "重做" | "取消撤销" | "redo" => press("command+shift+z", "已重做。", "Redone."),
        "复制" | "copy" => press("command+c", "已复制。", "Copied."),
        "全选" | "select all" => press("command+a", "已全选。", "Selected all."),
        "页内查找" | "页面查找" | "查找" | "find on page" => {
            press("command+f", "已打开查找。", "Opened find.")
        }
        "刷新页面" | "刷新网页" | "刷新" | "reload page" | "refresh page" | "reload"
        | "refresh" => press("command+r", "已刷新页面。", "Reloaded the page."),
        "返回上一页" | "后退" | "go back" | "back" => {
            press("command+[", "已返回上一页。", "Went back.")
        }
        "前进" | "go forward" | "forward" => press("command+]", "已前进。", "Went forward."),

        _ => return None,
    };
    Some(action)
}

fn parse_repeat_scroll(lower: &str, recent: Option<LastScroll>) -> Option<InstantAction> {
    // Explicit "another page" works with recent direction or defaults to down.
    if matches!(
        lower,
        "再翻一页" | "再来一页" | "another page" | "one more page"
    ) {
        let direction = recent.map_or(ScrollDirection::Down, |ls| ls.direction);
        return Some(InstantAction::Scroll {
            direction,
            amount: SCROLL_PAGE,
        });
    }

    // Half-step repeat: requires a recent scroll within the 15s window.
    if matches!(
        lower,
        "再多滚一点"
            | "再多滚点"
            | "再多滑一点"
            | "再多滑点"
            | "再多一点"
            | "再多点"
            | "再滚一点"
            | "再滚点"
            | "再滑一点"
            | "再滑点"
            | "再一点"
            | "再稍微滚一点"
            | "再稍微滑一点"
            | "a little more"
            | "a bit more"
            | "scroll a little more"
            | "scroll a bit more"
    ) {
        let last = recent?;
        return Some(InstantAction::Scroll {
            direction: last.direction,
            amount: (last.amount / 2).max(1),
        });
    }

    // Same-step repeat: requires a recent scroll within the 15s window.
    if matches!(
        lower,
        "继续滚"
            | "继续滑"
            | "再滚"
            | "再滑"
            | "再来"
            | "再来一次"
            | "再滚一次"
            | "再滑一次"
            | "again"
            | "once more"
            | "one more time"
            | "keep scrolling"
            | "keep going"
            | "scroll more"
            | "more"
    ) {
        let last = recent?;
        return Some(InstantAction::Scroll {
            direction: last.direction,
            amount: last.amount,
        });
    }

    None
}

fn parse_scroll(lower: &str) -> Option<InstantAction> {
    // Strip optional leading "再" / "稍微" modifier for explicit-direction scroll.
    let (body, default_override) = if let Some(rest) = lower.strip_prefix("稍微") {
        (rest.trim_start(), Some(SCROLL_LITTLE))
    } else if let Some(rest) = lower.strip_prefix("再稍微") {
        (rest.trim_start(), Some(SCROLL_LITTLE))
    } else if let Some(rest) = lower.strip_prefix('再') {
        (rest.trim_start(), None)
    } else {
        (lower, None)
    };

    // Exact page shorthands.
    match body {
        "下一页" | "下翻一页" | "往下翻一页" | "向下翻一页" | "翻下一页" | "下翻" | "page down"
        | "pagedown" => {
            return Some(InstantAction::Scroll {
                direction: ScrollDirection::Down,
                amount: SCROLL_PAGE,
            });
        }
        "上一页" | "上翻一页" | "往上翻一页" | "向上翻一页" | "翻上一页" | "上翻" | "page up"
        | "pageup" => {
            return Some(InstantAction::Scroll {
                direction: ScrollDirection::Up,
                amount: SCROLL_PAGE,
            });
        }
        _ => {}
    }

    let down_prefixes = [
        "往下滚动",
        "向下滚动",
        "往下滑动",
        "向下滑动",
        "往下滚",
        "向下滚",
        "往下滑",
        "向下滑",
        "往下翻",
        "向下翻",
        "滚下去",
        "滑下去",
        "下滚",
        "下滑",
        "scroll down",
    ];
    let up_prefixes = [
        "往上滚动",
        "向上滚动",
        "往上滑动",
        "向上滑动",
        "往上滚",
        "向上滚",
        "往上滑",
        "向上滑",
        "往上翻",
        "向上翻",
        "滚上去",
        "滑上去",
        "上滚",
        "上滑",
        "scroll up",
    ];

    let (direction, rest) = if let Some(rest) = strip_any_prefix(body, &down_prefixes) {
        (ScrollDirection::Down, rest)
    } else {
        let rest = strip_any_prefix(body, &up_prefixes)?;
        (ScrollDirection::Up, rest)
    };

    let rest = rest.trim();
    let amount = if rest.is_empty() {
        default_override.unwrap_or(SCROLL_DEFAULT)
    } else {
        parse_scroll_amount(rest)?
    };

    Some(InstantAction::Scroll { direction, amount })
}

fn strip_any_prefix<'a>(text: &'a str, prefixes: &[&str]) -> Option<&'a str> {
    for prefix in prefixes {
        if let Some(rest) = text.strip_prefix(prefix) {
            // For ASCII prefixes like "scroll down", require end or whitespace.
            if prefix.is_ascii() && !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
                continue;
            }
            return Some(rest);
        }
    }
    None
}

fn parse_scroll_amount(rest: &str) -> Option<i64> {
    match rest {
        "一点" | "一点点" | "一点儿" | "点" | "少一点" | "a little" | "a bit" | "slightly" => {
            Some(SCROLL_LITTLE)
        }
        "半页" | "half page" | "half a page" => Some(SCROLL_HALF_PAGE),
        "多一点" | "多点" | "多一些" | "大幅" | "很多" | "一些" | "a lot" | "more" | "far" => {
            Some(SCROLL_MORE)
        }
        "一页" | "一整页" | "1页" | "a page" | "one page" | "page" => Some(SCROLL_PAGE),
        other => {
            let trimmed = other
                .trim_start_matches("by ")
                .trim_end_matches(" lines")
                .trim_end_matches(" line")
                .trim_end_matches(" ticks")
                .trim_end_matches(" tick")
                .trim_end_matches(" clicks")
                .trim_end_matches(" click")
                .trim_end_matches('行')
                .trim_end_matches('格')
                .trim_end_matches('下')
                .trim_end_matches('次')
                .trim();
            if let Ok(n) = trimmed.parse::<i64>() {
                if n > 0 {
                    return Some(n.clamp(1, 12));
                }
            }
            let zh_n = match trimmed {
                "一" => Some(1),
                "二" | "两" => Some(2),
                "三" => Some(3),
                "四" => Some(4),
                "五" => Some(5),
                "六" => Some(6),
                "七" => Some(7),
                "八" => Some(8),
                "九" => Some(9),
                "十" => Some(10),
                _ => None,
            }?;
            Some(zh_n)
        }
    }
}

fn parse_explicit_press(lower: &str) -> Option<InstantAction> {
    let prefixes = ["按一下", "按下", "按", "press "];
    let rest = strip_any_prefix(lower, &prefixes)?.trim();
    if rest.is_empty() {
        return None;
    }

    // Handle trailing `+` in e.g. `command++` or `ctrl++`.
    let normalized_spec = if rest == "+" {
        "=".to_string()
    } else if let Some(prefix) = rest.strip_suffix("++") {
        format!("{prefix}+=")
    } else {
        rest.to_string()
    };

    let raw_parts: Vec<&str> = if normalized_spec.contains('+') {
        normalized_spec
            .split('+')
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .collect()
    } else {
        normalized_spec.split_whitespace().collect()
    };

    if raw_parts.is_empty() || raw_parts.len() > 4 {
        return None;
    }

    let mut has_cmd = false;
    let mut has_ctrl = false;
    let mut has_opt = false;
    let mut has_shift = false;
    let mut main_key: Option<String> = None;

    for part in raw_parts {
        match part {
            "command" | "cmd" | "meta" | "⌘" => has_cmd = true,
            "control" | "ctrl" | "⌃" => has_ctrl = true,
            "option" | "opt" | "alt" | "⌥" => has_opt = true,
            "shift" | "⇧" => has_shift = true,
            other => {
                if main_key.is_some() {
                    return None;
                }
                let mapped = normalize_key_token(other)?;
                main_key = Some(mapped);
            }
        }
    }

    let key = main_key?;

    // Reject destructive or send-confirming chords so the LLM + confirmation gate handles them.
    if is_destructive_chord(&key, has_cmd, has_ctrl, has_opt) {
        return None;
    }

    let mut chord_parts = Vec::with_capacity(5);
    if has_cmd {
        chord_parts.push("command");
    }
    if has_ctrl {
        chord_parts.push("control");
    }
    if has_opt {
        chord_parts.push("option");
    }
    if has_shift {
        chord_parts.push("shift");
    }
    chord_parts.push(&key);
    let chord = chord_parts.join("+");

    Some(press(
        &chord,
        &format!("已按下 {chord}。"),
        &format!("Pressed {chord}."),
    ))
}

fn normalize_key_token(token: &str) -> Option<String> {
    let mapped = match token {
        "enter" | "return" | "回车" | "回车键" | "换行" => "enter",
        "escape" | "esc" | "退出键" => "escape",
        "tab" | "tab键" | "制表符" => "tab",
        "space" | "spacebar" | "空格" | "空格键" => "space",
        "backspace" | "bksp" | "bs" | "退格" | "退格键" => "backspace",
        "delete" | "del" | "删除" | "删除键" => "delete",
        "home" => "home",
        "end" => "end",
        "pageup" | "page_up" | "pgup" => "pageup",
        "pagedown" | "page_down" | "pgdn" => "pagedown",
        "up" | "上" | "上键" | "上箭头" | "向上键" => "up",
        "down" | "下" | "下键" | "下箭头" | "向下键" => "down",
        "left" | "左" | "左键" | "左箭头" | "向左键" => "left",
        "right" | "右" | "右键" | "右箭头" | "向右键" => "right",
        "=" | "equal" | "equals" | "plus" | "加号" | "等号" => "=",
        "-" | "minus" | "dash" | "减号" => "-",
        "[" | "lbracket" | "leftbracket" => "[",
        "]" | "rbracket" | "rightbracket" => "]",
        other
            if other.len() == 1
                && (other.as_bytes()[0].is_ascii_lowercase()
                    || other.as_bytes()[0].is_ascii_digit()) =>
        {
            other
        }
        _ => return None,
    };
    Some(mapped.to_string())
}

fn is_destructive_chord(key: &str, has_cmd: bool, has_ctrl: bool, has_opt: bool) -> bool {
    let cmd_or_ctrl = has_cmd || has_ctrl;
    if cmd_or_ctrl && matches!(key, "q" | "w" | "enter") {
        return true;
    }
    if (cmd_or_ctrl || has_opt) && matches!(key, "backspace" | "delete") {
        return true;
    }
    false
}

fn parse_open(cleaned: &str, lower: &str) -> Option<InstantAction> {
    let prefixes = ["切换到", "切到", "打开", "启动", "open ", "launch "];
    let offset = prefixes
        .iter()
        .find(|prefix| lower.starts_with(**prefix))
        .map(|prefix| prefix.len())?;
    let mut app = cleaned[offset..].trim().to_string();

    // Strip optional trailing "应用" / "软件" / "app" / "application".
    for suffix in [" application", " app", "应用", "软件", "程序"] {
        let app_lower = app.to_lowercase();
        if app_lower.ends_with(suffix) && app.len() > suffix.len() {
            app.truncate(app.len() - suffix.len());
            app = app.trim_end().to_string();
        }
    }

    if app.is_empty() || app.chars().count() > 40 || app.split_whitespace().count() > 4 {
        return None;
    }

    let app_lower = app.to_lowercase();
    if app_lower.starts_with("http://")
        || app_lower.starts_with("https://")
        || app_lower.starts_with("www.")
        || app_lower.starts_with('~')
        || app_lower.starts_with('.')
    {
        return None;
    }

    if app.chars().any(|c| {
        matches!(
            c,
            '/' | '\\'
                | ':'
                | '@'
                | '#'
                | '?'
                | '='
                | '&'
                | ','
                | '，'
                | ';'
                | '；'
                | '"'
                | '\''
                | '“'
                | '”'
                | '‘'
                | '’'
                | '('
                | ')'
                | '（'
                | '）'
        )
    }) {
        return None;
    }

    if FILE_EXTENSIONS.iter().any(|ext| app_lower.ends_with(ext)) {
        return None;
    }

    if ZH_TASKY_TOKENS.iter().any(|tok| app.contains(tok)) {
        return None;
    }

    for word in app_lower.split_whitespace() {
        if EN_TASKY_WORDS.contains(&word) {
            return None;
        }
    }

    Some(InstantAction::Open { app })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> Instant {
        Instant::now()
    }

    #[test]
    fn matches_scroll_variants_cn_and_en() {
        let t = now();
        assert_eq!(
            parse_instant("往下滚", None, t),
            Some(InstantAction::Scroll {
                direction: ScrollDirection::Down,
                amount: SCROLL_DEFAULT,
            })
        );
        assert_eq!(
            parse_instant("请帮我向下滑一点。", None, t),
            Some(InstantAction::Scroll {
                direction: ScrollDirection::Down,
                amount: SCROLL_LITTLE,
            })
        );
        assert_eq!(
            parse_instant("往上滚半页", None, t),
            Some(InstantAction::Scroll {
                direction: ScrollDirection::Up,
                amount: SCROLL_HALF_PAGE,
            })
        );
        assert_eq!(
            parse_instant("下一页", None, t),
            Some(InstantAction::Scroll {
                direction: ScrollDirection::Down,
                amount: SCROLL_PAGE,
            })
        );
        assert_eq!(
            parse_instant("scroll up 6 lines", None, t),
            Some(InstantAction::Scroll {
                direction: ScrollDirection::Up,
                amount: 6,
            })
        );
        assert_eq!(
            parse_instant("scroll down 99", None, t),
            Some(InstantAction::Scroll {
                direction: ScrollDirection::Down,
                amount: 12,
            })
        );
        assert_eq!(
            parse_instant("稍微往上滚一下", None, t),
            Some(InstantAction::Scroll {
                direction: ScrollDirection::Up,
                amount: SCROLL_LITTLE,
            })
        );
    }

    #[test]
    fn repeat_scroll_respects_window_and_half_step() {
        let t = now();
        let recent = Some(LastScroll {
            direction: ScrollDirection::Down,
            amount: 8,
            at: t - Duration::from_secs(3),
        });
        assert_eq!(
            parse_instant("再多滚一点", recent, t),
            Some(InstantAction::Scroll {
                direction: ScrollDirection::Down,
                amount: 4,
            })
        );
        assert_eq!(
            parse_instant("继续滚", recent, t),
            Some(InstantAction::Scroll {
                direction: ScrollDirection::Down,
                amount: 8,
            })
        );
        assert_eq!(
            parse_instant("a bit more", recent, t),
            Some(InstantAction::Scroll {
                direction: ScrollDirection::Down,
                amount: 4,
            })
        );

        let expired = Some(LastScroll {
            direction: ScrollDirection::Down,
            amount: 8,
            at: t - Duration::from_secs(20),
        });
        assert_eq!(parse_instant("再多滚一点", expired, t), None);
        assert_eq!(parse_instant("again", None, t), None);
        assert_eq!(
            parse_instant("再翻一页", None, t),
            Some(InstantAction::Scroll {
                direction: ScrollDirection::Down,
                amount: SCROLL_PAGE,
            })
        );
    }

    #[test]
    fn matches_tabs_zoom_and_shortcuts() {
        let t = now();
        assert!(matches!(
            parse_instant("下一个标签页", None, t),
            Some(InstantAction::Press { ref key, .. }) if key == "control+tab"
        ));
        assert!(matches!(
            parse_instant("prev tab", None, t),
            Some(InstantAction::Press { ref key, .. }) if key == "control+shift+tab"
        ));
        assert!(matches!(
            parse_instant("放大一点", None, t),
            Some(InstantAction::Press { ref key, .. }) if key == "command+="
        ));
        assert!(matches!(
            parse_instant("zoom out", None, t),
            Some(InstantAction::Press { ref key, .. }) if key == "command+-"
        ));
        assert!(matches!(
            parse_instant("重置缩放", None, t),
            Some(InstantAction::Press { ref key, .. }) if key == "command+0"
        ));
        assert!(matches!(
            parse_instant("撤销", None, t),
            Some(InstantAction::Press { ref key, .. }) if key == "command+z"
        ));
        assert!(matches!(
            parse_instant("按 cmd+f", None, t),
            Some(InstantAction::Press { ref key, .. }) if key == "command+f"
        ));
        assert!(matches!(
            parse_instant("按回车", None, t),
            Some(InstantAction::Press { ref key, .. }) if key == "enter"
        ));
        assert!(matches!(
            parse_instant("打开新标签页", None, t),
            Some(InstantAction::Press { ref key, .. }) if key == "command+t"
        ));
    }

    #[test]
    fn matches_open_app_and_rejects_files_or_tasks() {
        let t = now();
        assert_eq!(
            parse_instant("打开微信", None, t),
            Some(InstantAction::Open {
                app: "微信".to_string()
            })
        );
        assert_eq!(
            parse_instant("请帮我切到 VS Code", None, t),
            Some(InstantAction::Open {
                app: "VS Code".to_string()
            })
        );
        assert_eq!(
            parse_instant("open Google Chrome", None, t),
            Some(InstantAction::Open {
                app: "Google Chrome".to_string()
            })
        );
        assert_eq!(
            parse_instant("打开飞书软件", None, t),
            Some(InstantAction::Open {
                app: "飞书".to_string()
            })
        );

        for rejected in [
            "打开 README.md",
            "打开 Cargo.toml",
            "打开这个文件",
            "打开文件夹",
            "打开设置里的网络",
            "打开微信发个消息",
            "打开微信并找张三",
            "打开 https://example.com",
            "open Chrome and search cats",
            "open ~/Documents",
            "打开微信，然后点设置",
            "怎么放大页面？",
            "往下滚\n然后点确认",
        ] {
            assert_eq!(
                parse_instant(rejected, None, t),
                None,
                "should fall through to LLM: {rejected}"
            );
        }
    }

    #[test]
    fn matches_click_cursor_and_type_with_guards() {
        let t = now();
        assert_eq!(
            parse_instant("点一下", None, t),
            Some(InstantAction::ClickCursor)
        );
        assert_eq!(
            parse_instant("click", None, t),
            Some(InstantAction::ClickCursor)
        );
        assert_eq!(
            parse_instant("输入 你好世界", None, t),
            Some(InstantAction::Type {
                text: "你好世界".into()
            })
        );
        assert_eq!(
            parse_instant("type \"hello, world\"", None, t),
            Some(InstantAction::Type {
                text: "hello, world".into()
            })
        );
        assert_eq!(parse_instant("输入密码", None, t), None);
        assert_eq!(parse_instant("输入 rm -rf /tmp/x", None, t), None);
        assert_eq!(parse_instant("输入 hi 然后按回车", None, t), None);
    }

    #[test]
    fn blocks_destructive_chords() {
        let t = now();
        for dangerous in [
            "按 cmd+q",
            "press command+q",
            "按 cmd+w",
            "press ctrl+w",
            "按 cmd+backspace",
            "press command+delete",
            "按 command+enter",
            "press ctrl+enter",
        ] {
            assert_eq!(
                parse_instant(dangerous, None, t),
                None,
                "should block destructive chord: {dangerous}"
            );
        }
    }

    #[test]
    fn instant_safety_gate_defers_risky_context_to_confirmation() {
        let enter = InstantAction::Press {
            key: "return".into(),
            zh_done: "已按回车。".into(),
            en_done: "Pressed Return.".into(),
        };
        assert!(instant_hits_safety_gate(&enter, Some("微信")));
        assert!(!instant_hits_safety_gate(&enter, Some("Notes")));

        let scroll = InstantAction::Scroll {
            direction: ScrollDirection::Down,
            amount: 4,
        };
        assert!(!instant_hits_safety_gate(&scroll, Some("微信")));
    }
}
