//! Claude Code token usage: per-call context vs whole-turn totals.

use super::usage_events;
use super::{PromptSessionEvent, UsageScope};

/// `result` carries the whole turn's tokens for billing; not context occupancy.
pub fn claude_turn_total_usage(
    session_id: &str,
    value: &serde_json::Value,
) -> Option<PromptSessionEvent> {
    if value.get("type").and_then(|v| v.as_str()) != Some("result") {
        return None;
    }
    let usage = agent_doctor_core::usage::usage_from_value(value.get("usage")?)?;
    let model = value
        .get("modelUsage")
        .and_then(|v| v.as_object())
        .and_then(|models| {
            models
                .iter()
                .max_by_key(|(_, used)| {
                    agent_doctor_core::usage::usage_from_value(used).map_or(0, |u| u.total())
                })
                .map(|(name, _)| name.clone())
        });
    Some(usage_events::turn_total_usage(
        session_id,
        usage,
        model,
    ))
}

/// Per-assistant-message `message.usage` is one model call's context window.
pub fn claude_assistant_context_usage(
    session_id: &str,
    value: &serde_json::Value,
) -> Option<PromptSessionEvent> {
    if value.get("type").and_then(|v| v.as_str()) != Some("assistant") {
        return None;
    }
    let usage =
        agent_doctor_core::usage::usage_from_value(value.pointer("/message/usage")?)?;
    if usage.is_empty() {
        return None;
    }
    let model = value
        .pointer("/message/model")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    Some(usage_events::context_usage(
        session_id,
        usage,
        model,
        None,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn result_is_turn_total() {
        let result = serde_json::json!({
            "type": "result",
            "usage": {"input_tokens": 10, "output_tokens": 20},
        });
        let event = claude_turn_total_usage("s", &result).unwrap();
        assert!(matches!(
            event,
            PromptSessionEvent::Usage {
                scope: UsageScope::TurnTotal,
                ..
            }
        ));
    }

    #[test]
    fn assistant_message_usage_is_context() {
        let line = serde_json::json!({
            "type": "assistant",
            "message": {"usage": {"input_tokens": 8, "output_tokens": 2}}
        });
        let event = claude_assistant_context_usage("s", &line).unwrap();
        match event {
            PromptSessionEvent::Usage { usage, scope, .. } => {
                assert_eq!(scope, UsageScope::Context);
                assert_eq!(usage.input, 8);
                assert_eq!(usage.output, 2);
            }
            _ => panic!("expected usage"),
        }
    }
}