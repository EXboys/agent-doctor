//! Mid-turn steer validation and detached execution for [`PromptSessionState`].

use agent_doctor_prompt::{
    ask_steer_capability, PromptSessionControl, SteerCapability, SteerReceipt,
};

use crate::state::ActivePromptRun;

/// Detached handle for executing a steer request without holding the runs mutex.
pub struct SteerTarget {
    control: PromptSessionControl,
    active_turn_id: Option<String>,
    runtime: Option<String>,
    client_run_id: String,
    via_exec_host: bool,
}

impl SteerTarget {
    pub fn execute(self, text: &str) -> SteerReceipt {
        if self.via_exec_host {
            return crate::exec_host::steer_on_host(
                &self.client_run_id,
                self.active_turn_id.as_deref(),
                text,
            )
            .unwrap_or_else(|err| SteerReceipt::unsupported(self.active_turn_id.clone(), err));
        }
        if let Some(runtime) = self.runtime.as_deref() {
            if ask_steer_capability(runtime) == SteerCapability::Unsupported {
                return SteerReceipt::unsupported(self.active_turn_id, "runtime_unsupported");
            }
        }
        self.control
            .steer_turn(text)
            .with_turn_id(self.active_turn_id)
    }
}

/// Validate owner, non-empty text, and optional `expected_turn_id` against an active run.
pub fn prepare_run_steer(
    run: Option<&ActivePromptRun>,
    owner: &str,
    client_run_id: &str,
    expected_turn_id: Option<&str>,
    text: &str,
) -> Result<SteerTarget, SteerReceipt> {
    if text.trim().is_empty() {
        return Err(SteerReceipt::unsupported(None, "empty_text"));
    }
    let Some(run) = run else {
        return Err(SteerReceipt::unsupported(None, "no_active_run"));
    };
    if run.owner != owner {
        return Err(SteerReceipt::unsupported(
            run.turn_id.clone(),
            "owner_mismatch",
        ));
    }
    if let Some(expected) = expected_turn_id.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(active) = run.turn_id.as_deref() {
            if expected != active {
                return Err(SteerReceipt::unsupported(
                    Some(active.to_string()),
                    "turn_id_mismatch",
                ));
            }
        }
    }
    Ok(SteerTarget {
        control: run.control.clone(),
        active_turn_id: run.turn_id.clone(),
        runtime: run.runtime.clone(),
        client_run_id: client_run_id.to_string(),
        via_exec_host: run.via_exec_host,
    })
}

#[cfg(test)]
mod tests {
    use agent_doctor_prompt::{PromptSessionCancel, PromptSessionControl, SteerStatus};

    use crate::state::{ActivePromptRun, PromptSessionState};

    #[test]
    fn steer_rejects_turn_id_mismatch_and_unsupported_runtime() {
        let state = PromptSessionState::default();
        state
            .try_insert(
                "chat-codex".into(),
                ActivePromptRun::new(
                    PromptSessionCancel::new(),
                    PromptSessionControl::new(),
                    "ask".into(),
                )
                .with_turn_id("turn-active")
                .with_runtime("codex"),
            )
            .unwrap();

        let mismatch = state.steer("ask", "chat-codex", Some("turn-stale"), "redirect");
        assert_eq!(mismatch.status, SteerStatus::Unsupported);
        assert_eq!(mismatch.reason.as_deref(), Some("turn_id_mismatch"));
        assert_eq!(mismatch.turn_id.as_deref(), Some("turn-active"));

        let wrong_owner = state.steer("other", "chat-codex", Some("turn-active"), "redirect");
        assert_eq!(wrong_owner.status, SteerStatus::Unsupported);
        assert_eq!(wrong_owner.reason.as_deref(), Some("owner_mismatch"));

        state
            .try_insert(
                "chat-claude".into(),
                ActivePromptRun::new(
                    PromptSessionCancel::new(),
                    PromptSessionControl::new(),
                    "ask".into(),
                )
                .with_turn_id("turn-c1")
                .with_runtime("claude-code"),
            )
            .unwrap();
        let unsupported = state.steer("ask", "chat-claude", Some("turn-c1"), "redirect");
        assert_eq!(unsupported.status, SteerStatus::Unsupported);
        assert_eq!(unsupported.reason.as_deref(), Some("runtime_unsupported"));
        assert_eq!(unsupported.turn_id.as_deref(), Some("turn-c1"));

        let missing = state.steer("ask", "chat-missing", None, "redirect");
        assert_eq!(missing.status, SteerStatus::Unsupported);
        assert_eq!(missing.reason.as_deref(), Some("no_active_run"));
    }
}
