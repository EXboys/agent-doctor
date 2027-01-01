use anyhow::Result;

use super::{PromptSessionCancel, PromptSessionControl, PromptSessionOptions, PromptSessionReport};

/// Ask-session backend for a single runtime (Claude Code, Codex, …).
///
/// Distinct from Doctor's [`agent_doctor_core::adapter::RuntimeAdapter`] (discover/config).
pub trait AskBackend {
    fn run(
        &self,
        options: &PromptSessionOptions,
        cancel: PromptSessionCancel,
        control: Option<PromptSessionControl>,
        on_event: &mut dyn FnMut(super::PromptSessionEvent),
    ) -> Result<PromptSessionReport>;

    /// Start this chat's process while the person is still typing.
    /// The first send attaches to it. Runtimes that are not kept ignore this.
    fn prewarm(&self, _options: &super::PromptSessionOptions) -> Result<()> {
        Ok(())
    }

    /// Whether this runtime supports steering an in-flight turn without stopping it.
    fn steer_capability(&self) -> super::SteerCapability {
        super::SteerCapability::Unsupported
    }
}
