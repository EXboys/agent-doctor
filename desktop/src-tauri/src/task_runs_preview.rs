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
