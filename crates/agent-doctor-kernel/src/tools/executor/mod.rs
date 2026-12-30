use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::tools::policy::allowed_paths_for_runtime;
use agent_doctor_core::mask::SecretVault;
use agent_doctor_core::repair_types::{RepairToolKind, RepairToolResult};
use agent_doctor_mcp::SharedBrowser;

mod browser;
mod computer;
mod files;
mod parse;
mod shell;

#[cfg(test)]
mod tests;

pub use parse::parse_tool_call;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BrowserToolArgs {
    pub url: Option<String>,
    pub text: Option<String>,
    /// Snapshot ref (`@eN`) or CSS selector: click/fill target, snapshot scope.
    pub target: Option<String>,
    pub strategy: Option<String>,
    pub query: Option<String>,
    pub action: Option<String>,
    /// Screenshot output path; empty lets the browser pick a temp PNG.
    pub path: Option<String>,
    pub inline: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepairToolCall {
    pub kind: RepairToolKind,
    pub path: Option<String>,
    pub content: Option<String>,
    pub old_string: Option<String>,
    pub new_string: Option<String>,
    pub key_path: Option<String>,
    pub value: Option<String>,
    pub pattern: Option<String>,
    pub command: Option<String>,
    #[serde(default)]
    pub browser: Option<BrowserToolArgs>,
    /// One `screen_*` computer-use call: the tool name plus its raw JSON
    /// arguments, passed through to the computer server untouched.
    #[serde(default)]
    pub computer: Option<ComputerToolArgs>,
}

/// The exact `screen_*` tool invoked this turn and its arguments.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComputerToolArgs {
    pub tool: String,
    pub arguments: Value,
}

pub struct RepairToolExecutor {
    runtime_id: String,
    allowed_paths: Vec<PathBuf>,
    vault: SecretVault,
    apply_writes: bool,
    /// Browser session for the chat's browser tools. The chat shares one
    /// process-wide session (`Arc`), so Chrome outlives single turns. `None`
    /// keeps those calls failing cleanly (repair planner, deep diagnose).
    browser: Option<Arc<SharedBrowser>>,
    /// Computer-use tools need no session (every call reaches the desktop
    /// app over its socket), but they stay off unless the chat turn enabled
    /// them, so the repair planner can never click the real screen.
    screen_enabled: bool,
}

impl RepairToolExecutor {
    pub fn new(runtime_id: &str, vault: SecretVault, apply_writes: bool) -> Self {
        Self {
            runtime_id: runtime_id.to_string(),
            allowed_paths: allowed_paths_for_runtime(runtime_id),
            vault,
            apply_writes,
            browser: None,
            screen_enabled: false,
        }
    }

    pub fn with_allowed_paths(
        runtime_id: &str,
        vault: SecretVault,
        apply_writes: bool,
        allowed_paths: Vec<PathBuf>,
    ) -> Self {
        Self {
            runtime_id: runtime_id.to_string(),
            allowed_paths,
            vault,
            apply_writes,
            browser: None,
            screen_enabled: false,
        }
    }

    /// Attach the shared browser session (chat turns with browser tools on).
    pub fn set_browser(&mut self, browser: Arc<SharedBrowser>) {
        self.browser = Some(browser);
    }

    /// Allow `screen_*` computer-use calls on this executor (chat turns with
    /// the computer-use switch on).
    pub fn set_screen_enabled(&mut self, enabled: bool) {
        self.screen_enabled = enabled;
    }

    pub fn vault(&self) -> &SecretVault {
        &self.vault
    }

    pub fn vault_mut(&mut self) -> &mut SecretVault {
        &mut self.vault
    }

    pub fn into_vault(self) -> SecretVault {
        self.vault
    }

    pub fn execute(&mut self, call: &RepairToolCall) -> Result<RepairToolResult> {
        match call.kind {
            RepairToolKind::Read => self.read_file(call.path.as_deref()),
            RepairToolKind::ListDir => self.list_dir(call.path.as_deref()),
            RepairToolKind::GrepFiles => {
                self.grep_files(call.path.as_deref(), call.pattern.as_deref())
            }
            RepairToolKind::WriteFile => {
                self.write_file(call.path.as_deref(), call.content.as_deref())
            }
            RepairToolKind::SearchReplace => self.search_replace(
                call.path.as_deref(),
                call.old_string.as_deref(),
                call.new_string.as_deref(),
            ),
            RepairToolKind::PatchConfig => self.patch_config(
                call.path.as_deref(),
                call.key_path.as_deref(),
                call.value.as_deref(),
            ),
            RepairToolKind::Bash => self.run_bash(call.command.as_deref()),
            RepairToolKind::BrowserNavigate
            | RepairToolKind::BrowserSnapshot
            | RepairToolKind::BrowserClick
            | RepairToolKind::BrowserFill
            | RepairToolKind::BrowserFind
            | RepairToolKind::BrowserScreenshot
            | RepairToolKind::BrowserGetText => self.run_browser(call.kind, call),
            RepairToolKind::Screen => self.run_computer(call),
        }
    }
}

fn ok(
    kind: RepairToolKind,
    applied: bool,
    preview_diff: Option<String>,
    masked_output: String,
) -> RepairToolResult {
    RepairToolResult {
        kind,
        success: true,
        masked_output,
        applied,
        preview_diff,
        error: None,
    }
}

fn failed(kind: RepairToolKind, applied: bool, error: String) -> RepairToolResult {
    RepairToolResult {
        kind,
        success: false,
        masked_output: String::new(),
        applied,
        preview_diff: None,
        error: Some(error),
    }
}
