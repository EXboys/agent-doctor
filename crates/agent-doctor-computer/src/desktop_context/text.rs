//! Text denoising, secret redaction, URL sanitization, and UTF-8 byte budget
//! for lightweight desktop context snapshots.

use agent_doctor_core::store::desktop_context::{
    redact_desktop_context_text, strip_url_credentials, truncate_utf8_bytes,
};

/// Collapse whitespace, drop empty noise lines, and remove adjacent duplicate
/// lines from raw accessibility / OCR text lines.
pub fn denoise_lines(lines: &[String]) -> String {
    let mut out: Vec<String> = Vec::new();
    for raw in lines {
        for part in raw.lines() {
            let collapsed = collapse_whitespace(part);
            if collapsed.is_empty() {
                continue;
            }
            if out.last().is_some_and(|prev| prev == &collapsed) {
                continue;
            }
            out.push(collapsed);
        }
    }
    out.join("\n")
}

fn collapse_whitespace(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut prev_space = true;
    for ch in line.chars() {
        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else if !ch.is_control() {
            out.push(ch);
            prev_space = false;
        }
    }
    while out.ends_with(' ') {
        out.pop();
    }
    out
}

/// Denoise, redact secrets, and enforce UTF-8 byte budget.
pub fn clean_and_budget_text(lines: &[String], max_bytes: usize) -> (String, bool) {
    let denoised = denoise_lines(lines);
    let redacted = redact_desktop_context_text(&denoised);
    truncate_utf8_bytes(&redacted, max_bytes)
}

/// Redact secrets in raw text and enforce UTF-8 byte budget.
pub fn redact_and_budget_text(raw: &str, max_bytes: usize) -> (String, bool) {
    let lines: Vec<String> = raw.lines().map(ToString::to_string).collect();
    clean_and_budget_text(&lines, max_bytes)
}

/// Sanitize a captured URL: strip embedded credentials and reuse existing
/// state URL sanitizer.
pub fn sanitize_context_url(raw: &str) -> String {
    let stripped = strip_url_credentials(raw);
    if stripped.is_empty() {
        return String::new();
    }
    crate::common::sanitize_url_for_state(&stripped)
}
