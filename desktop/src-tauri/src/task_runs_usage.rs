//! Usage event application for [`super::TaskRun`] billing vs context meter.

use agent_doctor_prompt::prompt_session::{TokenUsage, UsageScope};

use super::{preview::context_limit_for_model, TaskRun, TaskRunUsage};

pub(crate) fn apply_usage_to_run(
    run: &mut TaskRun,
    usage: &TokenUsage,
    model: &Option<String>,
    scope: &UsageScope,
    context_window: &Option<u64>,
) {
    if usage.is_empty() {
        return;
    }
    let current = run.usage.get_or_insert_with(TaskRunUsage::default);
    let add = |target: &mut TaskRunUsage| {
        target.input_tokens = target.input_tokens.saturating_add(usage.input);
        target.output_tokens = target.output_tokens.saturating_add(usage.output);
        target.cache_read_tokens = target.cache_read_tokens.saturating_add(usage.cache_read);
        target.cache_write_tokens = target.cache_write_tokens.saturating_add(usage.cache_write);
    };
    let set = |target: &mut TaskRunUsage| {
        target.input_tokens = usage.input;
        target.output_tokens = usage.output;
        target.cache_read_tokens = usage.cache_read;
        target.cache_write_tokens = usage.cache_write;
    };
    match scope {
        UsageScope::TurnTotal => {
            if run.usage_context_events > 0 {
                set(current);
            } else {
                add(current);
            }
        }
        UsageScope::Context => {
            run.usage_context_events = run.usage_context_events.saturating_add(1);
            add(current);
            let context = usage
                .input
                .saturating_add(usage.cache_read)
                .saturating_add(usage.cache_write);
            if context > 0 {
                current.context_used = Some(context);
                let limit =
                    context_window.or_else(|| model.as_deref().and_then(context_limit_for_model));
                if let Some(limit) = limit {
                    current.context_limit = Some(limit);
                }
            }
        }
    }
}
