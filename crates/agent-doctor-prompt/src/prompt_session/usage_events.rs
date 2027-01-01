//! [`UsageScope`] and small helpers for [`super::PromptSessionEvent::Usage`].

use agent_doctor_core::usage::TokenUsage;
use serde::{Deserialize, Serialize};

use super::PromptSessionEvent;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum UsageScope {
    /// Single model call context window occupancy.
    Context,
    /// Cumulative turn/thread tokens for billing/stats only.
    #[default]
    TurnTotal,
}

pub(crate) fn turn_total_usage(
    session_id: impl Into<String>,
    usage: TokenUsage,
    model: Option<String>,
) -> PromptSessionEvent {
    PromptSessionEvent::Usage {
        session_id: session_id.into(),
        usage,
        model,
        scope: UsageScope::TurnTotal,
        context_window: None,
    }
}

pub(crate) fn context_usage(
    session_id: impl Into<String>,
    usage: TokenUsage,
    model: Option<String>,
    context_window: Option<u64>,
) -> PromptSessionEvent {
    PromptSessionEvent::Usage {
        session_id: session_id.into(),
        usage,
        model,
        scope: UsageScope::Context,
        context_window,
    }
}

pub(crate) fn fold_prompt_usage(
    used: &mut TokenUsage,
    usage_context_events: &mut u32,
    usage: &TokenUsage,
    scope: UsageScope,
) {
    match scope {
        UsageScope::TurnTotal => {
            if *usage_context_events > 0 {
                *used = *usage;
            } else {
                used.add(usage);
            }
        }
        UsageScope::Context => {
            *usage_context_events = usage_context_events.saturating_add(1);
            used.add(usage);
        }
    }
}
