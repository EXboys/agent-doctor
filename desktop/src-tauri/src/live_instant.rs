//! Zero-model fast path for jobs handed over by voice.
//!
//! The live assistant asks here before it starts any agent runtime. The fast
//! path is the kernel's own `instant/` matcher and executor, so the same
//! safety gates apply as inside the built-in doctor turn. Anything it does not
//! handle is reported as "not handled" and the chat dispatches as before.

use std::sync::atomic::AtomicBool;

use agent_doctor_kernel::official_agent::{
    try_run_instant_command, OfficialAgentEvent, OfficialAgentOptions,
};
use serde::Serialize;

/// Longest utterance worth offering to the instant matcher. The matcher has
/// its own, tighter limits; this only skips obviously long instructions.
const MAX_LIVE_INSTANT_CHARS: usize = 160;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct InstantLiveTaskResult {
    /// True only when the kernel matched the utterance and the local action ran.
    pub handled: bool,
    /// Short sentence to say back, in the language of the request.
    pub answer: String,
}

impl InstantLiveTaskResult {
    fn missed() -> Self {
        Self {
            handled: false,
            answer: String::new(),
        }
    }
}

fn looks_english(text: &str) -> bool {
    !text
        .chars()
        .any(|ch| ('\u{4e00}'..='\u{9fff}').contains(&ch))
        && text.chars().any(|ch| ch.is_ascii_alphabetic())
}

/// Runs one short, unambiguous local computer action without any model.
///
/// Returns `handled: false` when computer use is off, the utterance is not an
/// unambiguous instant action, the safety gate wants a confirmation, or the
/// local action itself failed. The caller then dispatches normally.
pub fn try_instant_live_task(text: &str, computer_use_enabled: bool) -> InstantLiveTaskResult {
    let trimmed = text.trim();
    if trimmed.is_empty()
        || !computer_use_enabled
        || trimmed.chars().count() > MAX_LIVE_INSTANT_CHARS
    {
        return InstantLiveTaskResult::missed();
    }
    let locale = looks_english(trimmed).then(|| "en".to_string());
    let mut options = OfficialAgentOptions::for_chat(trimmed.to_string(), locale, None);
    options.computer_tools = true;
    let cancel = AtomicBool::new(false);
    let mut succeeded = false;
    let outcome = try_run_instant_command(trimmed, &options, &cancel, |event| {
        if let OfficialAgentEvent::ToolResult { success, .. } = event {
            succeeded = success;
        }
    });
    match outcome {
        Some(Ok(report)) if succeeded && !report.answer.trim().is_empty() => {
            InstantLiveTaskResult {
                handled: true,
                answer: report.answer.trim().to_string(),
            }
        }
        _ => InstantLiveTaskResult::missed(),
    }
}

/// Try the local zero-model fast path for a voice job.
#[tauri::command]
pub async fn try_instant_live_task_command(
    text: String,
    computer_use_enabled: Option<bool>,
) -> InstantLiveTaskResult {
    tauri::async_runtime::spawn_blocking(move || {
        try_instant_live_task(&text, computer_use_enabled == Some(true))
    })
    .await
    .unwrap_or_else(|_| InstantLiveTaskResult::missed())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instant_live_task_skips_when_computer_use_is_off_or_text_is_empty() {
        assert_eq!(
            try_instant_live_task("打开计算器", false),
            InstantLiveTaskResult::missed()
        );
        assert_eq!(
            try_instant_live_task("   ", true),
            InstantLiveTaskResult::missed()
        );
    }

    #[test]
    fn instant_live_task_leaves_complex_or_long_requests_to_the_runtime() {
        for text in [
            "帮我看看这个项目有没有问题",
            "打开计算器算 1+1",
            "重构一下登录模块的代码然后跑测试",
            "打开 README.md",
        ] {
            assert_eq!(
                try_instant_live_task(text, true),
                InstantLiveTaskResult::missed(),
                "{text}"
            );
        }
        let long = "打开".to_string() + &"很长的说明".repeat(40);
        assert_eq!(
            try_instant_live_task(&long, true),
            InstantLiveTaskResult::missed()
        );
    }

    #[test]
    fn english_requests_are_answered_in_english() {
        assert!(looks_english("open Calculator"));
        assert!(!looks_english("打开计算器"));
        assert!(!looks_english("123"));
    }

    #[test]
    fn instant_result_serializes_with_camel_case_keys() {
        let value = serde_json::to_value(InstantLiveTaskResult::missed()).unwrap();
        assert_eq!(value, serde_json::json!({ "handled": false, "answer": "" }));
    }
}
