//! Shared contract for the thread id a chat may resume on the next turn.
//!
//! `PromptSessionReport.runtime_thread_id` means: the runtime accepted this
//! thread in the turn just finished. A rejected resume id must never be
//! echoed back — that pins the chat in a retry loop (Claude: "No conversation
//! found with session ID"). Same-turn recovery (drop resume, start fresh)
//! uses [`resume_thread_rejected`]; the report still goes through
//! [`resolve_runtime_thread_id`].

use super::{PromptSessionEvent, PromptSessionStatus};

/// Phase the window treats as "save this thread now", not as a status line.
pub(crate) const RUNTIME_THREAD_PHASE: &str = "runtime_thread";

/// Put the capped recent transcript in front of the turn prompt.
/// Used only after resume has failed, so a live thread does not see it twice.
pub(crate) fn prompt_with_resume_fallback(prompt: &str, fallback: &str) -> String {
    let fallback = fallback.trim();
    if fallback.is_empty() || prompt.contains(fallback) {
        return prompt.to_string();
    }
    format!("{fallback}\n\n{prompt}")
}

/// First time this process prints a Claude session id, tell the window to save it.
/// A later line with the same id is ignored. A new id (resume dropped) is announced again.
pub(crate) fn note_runtime_thread(
    prompt_session_id: &str,
    value: &serde_json::Value,
    seen: &mut Option<String>,
) -> Option<PromptSessionEvent> {
    let sid = value
        .get("session_id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    if seen.as_deref() == Some(sid) {
        return None;
    }
    *seen = Some(sid.to_string());
    Some(PromptSessionEvent::Status {
        session_id: prompt_session_id.to_string(),
        phase: RUNTIME_THREAD_PHASE.into(),
        message: sid.to_string(),
    })
}

/// Pull the Claude session id out of stream-json stdout.
pub(crate) fn extract_claude_session_id(stdout: &str) -> Option<String> {
    for line in stdout.lines() {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if let Some(sid) = value
            .get("session_id")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(sid.to_string());
        }
    }
    None
}

/// Decide which thread id the next turn may resume.
///
/// | This turn | Return value |
/// | --- | --- |
/// | Succeeded, resume kept | `extracted`, else the resume id we used |
/// | Succeeded after drop | only `extracted` (fresh thread) |
/// | Failed / Cancelled / TimedOut | only `extracted` — never the input resume |
pub(crate) fn resolve_runtime_thread_id(
    status: &PromptSessionStatus,
    extracted: Option<String>,
    resume: Option<&str>,
    dropped_resume: bool,
) -> Option<String> {
    if let Some(id) = extracted.filter(|id| !id.trim().is_empty()) {
        return Some(id);
    }
    match status {
        PromptSessionStatus::Succeeded if !dropped_resume => resume
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string),
        _ => None,
    }
}

/// True when the runtime refused to open the saved thread. Used only to decide
/// whether this turn should drop resume and start fresh once.
pub(crate) fn resume_thread_rejected(output: &str) -> bool {
    let lower = output.to_ascii_lowercase();
    lower.contains("error resuming session")
        || lower.contains("invalid session identifier")
        || lower.contains("no conversation found")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn succeeded_keeps_resume_when_nothing_was_extracted() {
        assert_eq!(
            resolve_runtime_thread_id(
                &PromptSessionStatus::Succeeded,
                None,
                Some("sid-keep"),
                false
            )
            .as_deref(),
            Some("sid-keep")
        );
    }

    #[test]
    fn succeeded_after_drop_does_not_keep_the_rejected_resume() {
        assert_eq!(
            resolve_runtime_thread_id(
                &PromptSessionStatus::Succeeded,
                None,
                Some("sid-dead"),
                true
            ),
            None
        );
    }

    #[test]
    fn succeeded_prefers_extracted_over_resume() {
        assert_eq!(
            resolve_runtime_thread_id(
                &PromptSessionStatus::Succeeded,
                Some("sid-new".into()),
                Some("sid-old"),
                true
            )
            .as_deref(),
            Some("sid-new")
        );
    }

    #[test]
    fn failed_never_echoes_the_input_resume() {
        for status in [
            PromptSessionStatus::Failed,
            PromptSessionStatus::Cancelled,
            PromptSessionStatus::TimedOut,
        ] {
            assert_eq!(
                resolve_runtime_thread_id(&status, None, Some("sid-dead"), false),
                None,
                "{status:?}"
            );
            assert_eq!(
                resolve_runtime_thread_id(&status, Some("sid-new".into()), Some("sid-dead"), false)
                    .as_deref(),
                Some("sid-new"),
                "{status:?}"
            );
        }
    }

    #[test]
    fn resume_fallback_is_prefixed_only_when_present() {
        assert_eq!(
            prompt_with_resume_fallback("这一句", "Conversation so far:\n\nUser: 上一句"),
            "Conversation so far:\n\nUser: 上一句\n\n这一句"
        );
        assert_eq!(prompt_with_resume_fallback("这一句", "  "), "这一句");
    }

    #[test]
    fn runtime_thread_is_announced_once_per_id() {
        let mut seen = None;
        let first = serde_json::json!({"session_id": "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee"});
        let event = note_runtime_thread("ps-1", &first, &mut seen).expect("first id");
        assert!(matches!(
            event,
            PromptSessionEvent::Status { phase, message, .. }
                if phase == RUNTIME_THREAD_PHASE && message == "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee"
        ));
        assert!(note_runtime_thread("ps-1", &first, &mut seen).is_none());
        let next = serde_json::json!({"session_id": "bbbbbbbb-cccc-dddd-eeee-ffffffffffff"});
        assert!(note_runtime_thread("ps-1", &next, &mut seen).is_some());
    }

    #[test]
    fn resume_rejection_matches_known_runtime_wording() {
        assert!(resume_thread_rejected(
            "No conversation found with session ID: d9b64b8e-822f-4eb1-bd52-ab3ea9dea83e"
        ));
        assert!(resume_thread_rejected(
            "Error resuming session: Invalid session identifier \"00000000-0000-0000-0000-000000000000\"."
        ));
        assert!(!resume_thread_rejected("rate limit exceeded"));
    }
}
