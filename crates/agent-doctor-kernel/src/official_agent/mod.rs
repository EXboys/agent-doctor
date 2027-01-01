//! The official built-in agent loop ("Agent Doctor").
//!
//! Generic multi-surface execution loop shared by chat, read-only diagnostic
//! Q&A, and future autonomous workflows. Callers supply domain policy (write
//! scope roots/messages, read-only denial wording, system prompt overrides,
//! and permission gates) through [`OfficialAgentOptions`] and [`PermissionGate`].
//!
//! Safety invariants: secrets stay masked in the vault, bash stays on the
//! allowlist, and file writes are restricted to the caller's [`WriteScopePolicy`].

mod instant;
mod loop_support;
mod plan;
mod prompt;
mod receipt;
mod recover;
mod safety_gate;
mod scope;
mod screen;
mod text;
mod turn;
mod working_memory;

pub use instant::{
    parse_instant, try_run_instant_command, InstantAction, LastScroll, ScrollDirection,
};
pub use plan::{
    parse_plan_steps, planning_control_for, update_plan_tool_definition, PlanState, PlanStep,
    PlanningControl,
};
pub use recover::{is_recoverable_write_tool, recover_truncated_arguments};
pub use safety_gate::{assess_screen_action, RiskCategory, RiskFinding};
pub use scope::{check_write_scope, WriteScopePolicy};
pub use text::{head_tail, process_tool_result, READ_FILE_RESULT_MAX_CHARS, TOOL_RESULT_MAX_CHARS};
pub use turn::{run_official_agent_turn, run_sandboxed_agent_turn, TurnSandbox};
pub use working_memory::TaskWorkingMemory;

pub(crate) use turn::ensure_not_cancelled;

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use agent_doctor_core::mask::SecretVault;
use agent_doctor_core::usage::TokenUsage;

use crate::llm::max_agent_turns;

/// Tool rounds per turn (same bound as the repair planner).
pub const OFFICIAL_AGENT_MAX_ROUNDS: usize = max_agent_turns();

#[derive(Debug, Clone)]
pub struct OfficialAgentOptions {
    /// Full user turn (chat passes the transcript-prefixed prompt).
    pub prompt: String,
    /// `en` for English replies; anything else answers in Simplified Chinese.
    pub locale: Option<String>,
    /// Project folder for this session; the only place this agent writes files.
    pub workspace: Option<PathBuf>,
    /// Read-only profile (e.g. diagnostic Q&A): no write tools, no bash, no plan tool.
    pub read_only: bool,
    /// Optional caller-supplied error returned when a non-read tool is called in read-only mode.
    pub read_only_denial_message: Option<String>,
    /// Apply approved writes; `false` keeps every write as a preview.
    pub apply_writes: bool,
    pub max_rounds: usize,
    /// Replace the default chat system prompt (callers can inject a domain prompt).
    pub system_override: Option<String>,
    /// Extra system-prompt block appended after the base prompt.
    pub system_extra: Option<String>,
    /// Narrow the tool path scope (e.g. a single runtime's config roots).
    /// `None` uses the official-agent union of all runtime roots + workspace.
    pub allowed_paths_override: Option<Vec<PathBuf>>,
    /// Session vault to keep unmasking across tool calls.
    pub vault: SecretVault,
    /// Messages inserted between the system prompt and the user turn
    /// (e.g. masked diagnostic context + trimmed history).
    pub prelude_messages: Vec<Value>,
    /// Offer the browser tools (Settings → 对话「操作网页」). Deep diagnose
    /// ignores this via `read_only`.
    pub browser_tools: bool,
    /// Offer the `screen_*` computer-use tools (Settings → 对话「操作电脑」).
    /// Off by default: these drive the person's real screen.
    pub computer_tools: bool,
    /// Policy governing allowed write roots and out-of-scope refusal wording.
    pub write_scope: WriteScopePolicy,
}

impl OfficialAgentOptions {
    /// Chat profile of the built-in agent. Browser follows the switch default
    /// (on unless held off); computer use must be explicitly enabled.
    pub fn for_chat(prompt: String, locale: Option<String>, workspace: Option<PathBuf>) -> Self {
        Self {
            prompt,
            locale,
            workspace,
            read_only: false,
            read_only_denial_message: None,
            apply_writes: true,
            max_rounds: OFFICIAL_AGENT_MAX_ROUNDS,
            system_override: None,
            system_extra: None,
            allowed_paths_override: None,
            vault: SecretVault::default(),
            prelude_messages: Vec::new(),
            browser_tools: true,
            computer_tools: false,
            write_scope: WriteScopePolicy::workspace_only(),
        }
    }

    /// Read-only profile: disables write tools, bash, plan, browser, and computer tools.
    pub fn for_read_only(
        prompt: String,
        locale: Option<String>,
        allowed_paths: Vec<PathBuf>,
    ) -> Self {
        Self {
            prompt,
            locale,
            workspace: None,
            read_only: true,
            read_only_denial_message: None,
            apply_writes: false,
            max_rounds: OFFICIAL_AGENT_MAX_ROUNDS,
            system_override: None,
            system_extra: None,
            allowed_paths_override: Some(allowed_paths),
            vault: SecretVault::default(),
            prelude_messages: Vec::new(),
            browser_tools: false,
            computer_tools: false,
            write_scope: WriteScopePolicy::workspace_only(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[rustfmt::skip]
pub enum OfficialAgentEvent {
    /// Waiting on the model.
    Thinking { round: u32 },
    /// The agent is reading, searching, editing, or running a command.
    Tool {
        id: String,
        tool: String,
        target: Option<String>,
    },
    /// The same call finished; hosts pair the two by `id` into one step card.
    ToolResult {
        id: String,
        tool: String,
        success: bool,
    },
    /// Reasoning text that a model inlined as `<think>…</think>`.
    Reasoning { text: String },
    /// Incremental reply text while the model writes it.
    Delta { text: String },
    /// Plan steps for the chat plan UI.
    Plan { steps: Vec<PlanStep> },
    /// A write or allowlisted command needs the user's approval.
    Confirmation {
        request_id: String,
        tool: String,
        detail: String,
    },
    /// That question no longer needs an answer: the person said something else.
    ConfirmationDropped { request_id: String },
    WorkingMemory { memory: TaskWorkingMemory },
    /// One model inference in this turn (context meter only).
    CallUsage {
        usage: TokenUsage,
        model: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OfficialAgentReport {
    pub answer: String,
    /// Reasoning models sometimes inline `<think>…</think>` in the content;
    /// the loop strips it out of the answer and hands it back separately so
    /// hosts can show it as a thinking step.
    pub reasoning: Option<String>,
    /// The reply already streamed as `Delta` events; hosts must not paint the
    /// full answer again.
    pub streamed: bool,
    pub model: String,
    pub tool_calls: usize,
    pub rounds: usize,
    /// Every model call in the turn added up, so the chat can bill the turn.
    #[serde(default)]
    pub usage: TokenUsage,
    /// Messages after the system prompt. The desktop chat parks this so the
    /// next sentence continues the tool transcript instead of pasting it again.
    #[serde(default)]
    pub transcript: Vec<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working_memory: Option<TaskWorkingMemory>,
}

/// Split inline `<think>…</think>` blocks out of model content. Handles
/// several blocks and an unclosed block that runs to the end of the reply.
pub fn strip_think_blocks(content: &str) -> (String, Option<String>) {
    let mut reasoning_parts: Vec<String> = Vec::new();
    let mut clean = String::with_capacity(content.len());
    let mut rest = content;
    while let Some(start) = rest.find("<think>") {
        clean.push_str(&rest[..start]);
        let after = &rest[start + "<think>".len()..];
        match after.find("</think>") {
            Some(end) => {
                reasoning_parts.push(after[..end].trim().to_string());
                rest = &after[end + "</think>".len()..];
            }
            None => {
                reasoning_parts.push(after.trim().to_string());
                rest = "";
            }
        }
    }
    clean.push_str(rest);
    let clean = clean.trim().to_string();
    let reasoning = if reasoning_parts.is_empty() {
        None
    } else {
        Some(reasoning_parts.join("\n\n").trim().to_string())
    };
    (clean, reasoning)
}

/// Approval hook for writes and allowlisted bash. Blocks until the user
/// answers; returning `false` skips the call without counting as a failure.
pub trait PermissionGate {
    fn confirm(&mut self, request_id: &str, tool: &str, detail: &str) -> bool;

    /// The person said something more since the last [`Self::take_notes`].
    /// `confirm` must stop waiting when this turns true.
    fn has_notes(&self) -> bool {
        false
    }

    /// What the person added while this turn was running, oldest first.
    fn take_notes(&mut self) -> Vec<String> {
        Vec::new()
    }

    /// Like [`Self::take_notes`]. When nothing is waiting, later words are
    /// refused, so a sentence cannot land in a turn that is already over.
    fn take_notes_or_close(&mut self) -> Vec<String> {
        Vec::new()
    }
}

/// Gate for callers that pre-approved everything (repair planner, tests).
pub struct AutoApproveGate;

impl PermissionGate for AutoApproveGate {
    fn confirm(&mut self, _request_id: &str, _tool: &str, _detail: &str) -> bool {
        true
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
#[cfg(test)]
#[path = "tests_more.rs"]
mod tests_more;
