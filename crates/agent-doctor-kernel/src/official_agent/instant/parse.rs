use std::time::Instant;

use super::super::safety_gate::assess_terminal_text;
use super::keys::{parse_exact_shortcut, parse_explicit_press};
use super::scroll::{parse_repeat_scroll, parse_scroll};
use super::{
    InstantAction, LastScroll, EN_TASKY_WORDS, FILE_EXTENSIONS, MAX_INPUT_CHARS, REPEAT_WINDOW,
    ZH_TASKY_TOKENS,
};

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

pub(super) fn strip_any_prefix<'a>(text: &'a str, prefixes: &[&str]) -> Option<&'a str> {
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
