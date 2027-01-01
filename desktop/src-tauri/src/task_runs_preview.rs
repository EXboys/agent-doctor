//! Prompt preview helpers for task runs.

/// Characters of the original prompt kept in `prompt_preview`.
pub const PROMPT_PREVIEW_CHARS: usize = 240;

/// Collapse whitespace and cut a prompt to at most `PROMPT_PREVIEW_CHARS` characters.
pub fn prompt_preview(prompt: &str) -> Option<String> {
    let normalized = prompt.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.is_empty() {
        return None;
    }
    Some(normalized.chars().take(PROMPT_PREVIEW_CHARS).collect())
}

/// Prefer the user's original text over the assembled prompt sent to the model.
pub fn select_prompt_preview(original: Option<String>, prompt: &str) -> String {
    original
        .filter(|text| !text.trim().is_empty())
        .unwrap_or_else(|| prompt.to_string())
}

pub fn context_limit_for_model(model: &str) -> Option<u64> {
    if model.trim().is_empty() {
        return None;
    }
    let m = model.to_lowercase();
    let has = |names: &[&str]| names.iter().any(|name| m.contains(name));
    if has(&["gemini", "[1m]", "-1m", "gpt-4.1"]) {
        Some(1_000_000)
    } else if has(&[
        "haiku", "sonnet", "opus", "claude", "glm-5", "glm-4.5", "glm-4.6", "glm-4.7", "gpt-5",
        "o3", "o4-mini",
    ]) {
        Some(200_000)
    } else {
        Some(128_000)
    }
}
