//! Fold backend events into a [`PromptSessionReport`] and forward the stream.

use anyhow::Result;

use agent_doctor_core::usage::TokenUsage;

use super::usage_events;
use super::{
    PromptSessionCancel, PromptSessionControl, PromptSessionEvent, PromptSessionOptions,
    PromptSessionReport,
};

type AskSession = &'static (dyn super::AskBackend + Sync);

pub(crate) struct DrivenPrompt {
    pub report: PromptSessionReport,
    pub saw_work: bool,
    pub notes: String,
    pub used_model: Option<String>,
    /// Errors from a turn that has not answered yet. Dropped when this turn
    /// switches provider, so the raw failure is not the thing left on screen.
    pub held: Vec<PromptSessionEvent>,
    pub completed: Option<PromptSessionEvent>,
}

pub(crate) fn drive_prompt<F>(
    backend: AskSession,
    options: &PromptSessionOptions,
    cancel: PromptSessionCancel,
    control: Option<PromptSessionControl>,
    mut pending_switch: Option<&agent_doctor_core::setup::FailoverSwitch>,
    on_event: &mut F,
) -> Result<DrivenPrompt>
where
    F: FnMut(PromptSessionEvent),
{
    let mut used = TokenUsage::default();
    let mut used_model = None;
    let mut usage_context_events = 0u32;
    let mut saw_work = false;
    let mut notes = String::new();
    let mut held = Vec::new();
    let mut completed = None;
    let mut report = backend.run(options, cancel, control, &mut |event| {
        if let PromptSessionEvent::Started { session_id, .. } = &event {
            let sid = session_id.clone();
            on_event(event);
            if let Some(choice) = pending_switch.take() {
                on_event(PromptSessionEvent::ProviderSwitched {
                    session_id: sid,
                    provider_id: choice.id.clone(),
                    model: choice.model.clone(),
                    notice: choice.notice.clone(),
                });
            }
            return;
        }
        if let PromptSessionEvent::Usage {
            usage,
            model,
            scope,
            ..
        } = &event
        {
            usage_events::fold_prompt_usage(&mut used, &mut usage_context_events, usage, *scope);
            if model.is_some() {
                used_model = model.clone();
            }
        }
        if super::event_is_work(&event) {
            saw_work = true;
            for pending in held.drain(..) {
                on_event(pending);
            }
        }
        if let Some(line) = super::event_failure_line(&event) {
            super::push_failure_note(&mut notes, line);
            if !saw_work {
                held.push(event);
                return;
            }
        }
        if matches!(event, PromptSessionEvent::Completed { .. }) {
            completed = Some(event);
        } else {
            on_event(event);
        }
    })?;
    if !used.is_empty() {
        report.usage = Some(used);
    }
    Ok(DrivenPrompt {
        report,
        saw_work,
        notes,
        used_model,
        held,
        completed,
    })
}
