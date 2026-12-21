//! Shared contract for the thread id a chat may resume on the next turn.
//!
//! `PromptSessionReport.runtime_thread_id` means: the runtime accepted this
//! thread in the turn just finished. A rejected resume id must never be
//! echoed back — that pins the chat in a retry loop (Claude: "No conversation
//! found with session ID"). Same-turn recovery (drop resume, start fresh)
//! uses [`resume_thread_rejected`]; the report still goes through
//! [`resolve_runtime_thread_id`].

use super::PromptSessionStatus;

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
