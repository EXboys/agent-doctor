use anyhow::{Context, Result};

use crate::tools::policy::bash_command_allowed;
use agent_doctor_core::mask::SecretVault;
use agent_doctor_core::repair_types::{RepairToolKind, RepairToolResult};

use super::{failed, ok, RepairToolExecutor};

impl RepairToolExecutor {
    pub(super) fn run_bash(&mut self, command: Option<&str>) -> Result<RepairToolResult> {
        let Some(command) = command else {
            return Ok(failed(
                RepairToolKind::Bash,
                false,
                "bash requires command".to_string(),
            ));
        };

        // The allowlist runs against the restored command — that is what
        // would actually execute — but previews echo the proposal as the
        // model wrote it, so vault tokens never surface real secrets.
        let restored = self.vault.restore_tokens_in_text(command);
        if !bash_command_allowed(&self.runtime_id, &restored) {
            return Ok(failed(
                RepairToolKind::Bash,
                false,
                "command not on repair allowlist".to_string(),
            ));
        }

        if !self.apply_writes {
            return Ok(ok(
                RepairToolKind::Bash,
                false,
                None,
                format!("preview: would run `{command}`"),
            ));
        }

        let output = run_shell(&restored)?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        if !output.status.success() {
            let detail = if stderr.trim().is_empty() {
                stdout.trim().to_string()
            } else {
                stderr.trim().to_string()
            };
            let mut snippet_vault = SecretVault::default();
            let masked = snippet_vault.mask_text(&detail);
            self.vault.absorb(snippet_vault);
            return Ok(failed(
                RepairToolKind::Bash,
                true,
                if masked.trim().is_empty() {
                    format!("command failed: {:?}", output.status.code())
                } else {
                    masked
                },
            ));
        }

        let combined = if stderr.trim().is_empty() {
            stdout.trim().to_string()
        } else {
            format!("{}\n{}", stdout.trim(), stderr.trim())
        };
        let mut snippet_vault = SecretVault::default();
        let masked = snippet_vault.mask_text(&combined);
        self.vault.absorb(snippet_vault);

        Ok(ok(RepairToolKind::Bash, true, None, masked))
    }
}

fn run_shell(command_line: &str) -> Result<std::process::Output> {
    use std::time::Duration;
    let timeout = Duration::from_secs(120);
    #[cfg(unix)]
    let output = agent_doctor_core::exec::run_output("bash", &["-c", command_line], timeout)
        .map_err(|err| anyhow::anyhow!("{err}"))
        .context("failed to start bash")?;

    #[cfg(windows)]
    let output = agent_doctor_core::exec::run_output("cmd", &["/D", "/C", command_line], timeout)
        .map_err(|err| anyhow::anyhow!("{err}"))
        .context("failed to start cmd")?;

    Ok(output)
}
