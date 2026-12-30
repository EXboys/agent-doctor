//! The official built-in agent loop ("Agent Doctor").
//!
//! One engine for two entry points: the desktop chat (runtime id `doctor`,
//! tools with permission gating) and deep diagnose (read-only profile). This
//! is Agent Doctor's own agent. SkillLite in this repo is the team sandbox
//! only; this loop is not SkillLite's agent.
//!
//! Safety model unchanged: secrets stay masked in the vault, bash stays on the
//! allowlist, runtime config files are only ever written by the repair flow
//! (backup → typed actions → re-probe → audit).

mod instant;
mod plan;
mod recover;
mod safety_gate;
mod text;

pub use instant::{
    parse_instant, try_run_instant_command, InstantAction, LastScroll, ScrollDirection,
};
pub use plan::{
    parse_plan_steps, planning_control_for, update_plan_tool_definition, PlanState, PlanStep,
    PlanningControl,
};
pub use recover::{is_recoverable_write_tool, recover_truncated_arguments};
pub use safety_gate::{assess_screen_action, RiskCategory, RiskFinding};
pub use text::{head_tail, process_tool_result, READ_FILE_RESULT_MAX_CHARS, TOOL_RESULT_MAX_CHARS};

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use agent_doctor_core::mask::SecretVault;
use agent_doctor_core::repair_types::{LlmConfig, RepairToolKind, RepairToolResult};
use agent_doctor_core::send_image::{
    align_screen_shot_for_send, click_scale_for_send, encode_image, encode_screen_image,
    EncodedImage,
};
use agent_doctor_core::usage::TokenUsage;
use agent_doctor_mcp::{LazyBrowser, SharedBrowser, DEFAULT_BROWSER_MCP_PORT};

use super::llm::stream::{chat_with_tool_set_stream, LlmStreamDelta};
use super::llm::{
    browser_tool_definitions, computer_tool_definitions, max_agent_turns,
    read_only_tool_definitions, repair_tool_definitions,
};
use super::tools::{
    allowed_paths_for_official_agent, parse_tool_call, path_is_allowed, RepairToolCall,
    RepairToolExecutor, OFFICIAL_AGENT_RUNTIME_ID,
};

/// One browser session for the whole app process. Chrome starts on the first
/// browser tool call and stays open across turns — the page the person asked
/// for must not close when the turn ends — and concurrent chat sessions share
/// one managed instance instead of killing each other's browser. The
/// `LazyBrowser` inside never drops, so Chrome outlives the app; the next
/// app run reuses it over the same CDP port.
fn chat_browser_session() -> &'static Arc<SharedBrowser> {
    static SESSION: OnceLock<Arc<SharedBrowser>> = OnceLock::new();
    SESSION.get_or_init(|| {
        Arc::new(SharedBrowser::new(LazyBrowser::new(
            DEFAULT_BROWSER_MCP_PORT,
            false,
        )))
    })
}

/// Tool rounds per turn (same bound as the repair planner).
pub const OFFICIAL_AGENT_MAX_ROUNDS: usize = max_agent_turns();
/// Consecutive failed tool calls before the loop stops and answers anyway.
const MAX_CONSECUTIVE_FAILURES: usize = 5;
/// Repeat signature threshold that appends the loop-detected warning.
const REPEATED_FAILURE_THRESHOLD: usize = 2;
/// Context-overflow recovery: at most this many shrink-and-retry attempts.
const MAX_OVERFLOW_RETRIES: usize = 3;
/// Tool-message char budget the overflow recovery truncates down to.
const OVERFLOW_RECOVERY_BUDGET: usize = 3_000;
/// Browser flows need more rounds than file repairs (navigate → snapshot →
/// click → snapshot …), so chat turns with browser tools get this floor.
const BROWSER_AGENT_MIN_ROUNDS: usize = 16;

#[derive(Debug, Clone)]
pub struct OfficialAgentOptions {
    /// Full user turn (chat passes the transcript-prefixed prompt).
    pub prompt: String,
    /// `en` for English replies; anything else answers in Simplified Chinese.
    pub locale: Option<String>,
    /// Project folder for this session; the only place this agent writes files.
    pub workspace: Option<PathBuf>,
    /// Read-only profile (deep diagnose): no write tools, no bash, no plan tool.
    pub read_only: bool,
    /// Apply approved writes; `false` keeps every write as a preview.
    pub apply_writes: bool,
    pub max_rounds: usize,
    /// Replace the default chat system prompt (deep diagnose keeps its own).
    pub system_override: Option<String>,
    /// Extra system-prompt block appended after the base prompt.
    pub system_extra: Option<String>,
    /// Narrow the tool path scope (deep diagnose: one runtime's config roots).
    /// `None` uses the official-agent union of all runtime roots + workspace.
    pub allowed_paths_override: Option<Vec<PathBuf>>,
    /// Session vault to keep unmasking across tool calls.
    pub vault: SecretVault,
    /// Messages inserted between the system prompt and the user turn
    /// (deep diagnose: masked rule-check context + trimmed history).
    pub prelude_messages: Vec<Value>,
    /// Offer the browser tools (Settings → 对话「操作网页」). Deep diagnose
    /// ignores this via `read_only`.
    pub browser_tools: bool,
    /// Offer the `screen_*` computer-use tools (Settings → 对话「操作电脑」).
    /// Off by default: these drive the person's real screen.
    pub computer_tools: bool,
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
            apply_writes: true,
            max_rounds: OFFICIAL_AGENT_MAX_ROUNDS,
            system_override: None,
            system_extra: None,
            allowed_paths_override: None,
            vault: SecretVault::default(),
            prelude_messages: Vec::new(),
            browser_tools: true,
            computer_tools: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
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

/// Hand the person's added words to the model. They also count as words the
/// person said when a screen step is checked for approval.
fn append_notes(messages: &mut Vec<Value>, allowed: &mut String, notes: &[String], zh: bool) {
    if notes.is_empty() {
        return;
    }
    let words = notes.join("\n");
    allowed.push('\n');
    allowed.push_str(&words);
    messages.push(json!({
        "role": "user",
        "content": if zh {
            format!("（我在你做的过程中又说了一句。和前面不一样的地方以这句为准，已经做好的不用重来，接着做完。）\n{words}")
        } else {
            format!("(I added this while you were working. Where it differs from before, follow this. Keep what is already done and carry on to the end.)\n{words}")
        }
    }));
}

const SKIPPED_FOR_NOTE: &str = "The person just said something more, so this step was not run. Read their new message first, then decide.";

/// Gate for callers that pre-approved everything (repair planner, tests).
pub struct AutoApproveGate;

impl PermissionGate for AutoApproveGate {
    fn confirm(&mut self, _request_id: &str, _tool: &str, _detail: &str) -> bool {
        true
    }
}

/// Failure bookkeeping: repeated
/// same-failure signatures surface a loop warning, consecutive failures stop
/// the loop.
#[derive(Default)]
struct LoopState {
    tool_calls: usize,
    consecutive_failures: usize,
    repeated_sig: Option<(String, String)>,
    repeated_count: usize,
}

impl LoopState {
    fn signature(tool: &str, content: &str) -> (String, String) {
        let head: String = content.chars().take(80).collect();
        (tool.to_string(), head)
    }

    fn record_success(&mut self) {
        self.consecutive_failures = 0;
        self.repeated_sig = None;
        self.repeated_count = 0;
    }

    /// Returns the loop-detected warning to append when this failure keeps
    /// repeating.
    fn record_failure(&mut self, tool: &str, content: &str) -> Option<&'static str> {
        self.consecutive_failures += 1;
        let sig = Self::signature(tool, content);
        if self.repeated_sig.as_ref() == Some(&sig) {
            self.repeated_count += 1;
        } else {
            self.repeated_sig = Some(sig);
            self.repeated_count = 1;
        }
        (self.repeated_count >= REPEATED_FAILURE_THRESHOLD)
            .then_some("⚠️ loop detected: this tool call keeps failing the same way; change approach or answer without it.")
    }
}

fn is_context_overflow_error(message: &str) -> bool {
    let lowered = message.to_lowercase();
    [
        "context_length_exceeded",
        "maximum context length",
        "token limit",
        "too many tokens",
        "context window",
    ]
    .iter()
    .any(|needle| lowered.contains(needle))
}

/// Shrink every tool result in the transcript to `max_chars` (head+tail).
fn truncate_tool_messages(messages: &mut [Value], max_chars: usize) {
    for message in messages.iter_mut() {
        if message.get("role").and_then(Value::as_str) == Some("tool") {
            if let Some(content) = message.get("content").and_then(Value::as_str) {
                let truncated = head_tail(content, max_chars);
                message["content"] = json!(truncated);
            }
        }
    }
}

pub fn run_official_agent_turn(
    options: &OfficialAgentOptions,
    config: &LlmConfig,
    cancel: &AtomicBool,
    mut on_event: impl FnMut(OfficialAgentEvent),
    gate: &mut dyn PermissionGate,
) -> Result<OfficialAgentReport> {
    let prompt = options.prompt.trim();
    if prompt.is_empty() {
        bail!("prompt must not be empty");
    }
    ensure_not_cancelled(cancel)?;

    let zh = options.locale.as_deref() != Some("en");
    // Hands tools ride only on full chat turns: deep diagnose stays
    // file-read-only, the thread-local gate can still hold them off for a
    // turn, and computer use additionally needs its explicit switch.
    let browser_enabled =
        !options.read_only && options.browser_tools && crate::repair::browser_tools_allowed();
    let computer_enabled =
        !options.read_only && options.computer_tools && crate::repair::browser_tools_allowed();
    let hands_enabled = browser_enabled || computer_enabled;
    let tools = if options.read_only {
        read_only_tool_definitions()
    } else {
        let mut all = repair_tool_definitions();
        if let Value::Array(items) = &mut all {
            items.push(update_plan_tool_definition());
            if browser_enabled {
                if let Value::Array(browser_items) = browser_tool_definitions() {
                    items.extend(browser_items);
                }
            }
            if computer_enabled {
                if let Value::Array(screen_items) = computer_tool_definitions() {
                    items.extend(screen_items);
                }
            }
        }
        all
    };

    let mut messages = vec![json!({
        "role": "system",
        "content": options
            .system_override
            .clone()
            .unwrap_or_else(|| system_prompt(options, zh, browser_enabled, computer_enabled)),
    })];
    messages.extend(options.prelude_messages.iter().cloned());
    messages.push(json!({ "role": "user", "content": prompt }));

    let allowed_paths = options
        .allowed_paths_override
        .clone()
        .unwrap_or_else(|| allowed_paths_for_official_agent(options.workspace.as_deref()));
    let mut executor = RepairToolExecutor::with_allowed_paths(
        OFFICIAL_AGENT_RUNTIME_ID,
        options.vault.clone(),
        options.apply_writes,
        allowed_paths,
    );
    if browser_enabled {
        executor.set_browser(chat_browser_session().clone());
    }
    executor.set_screen_enabled(computer_enabled);
    let mut plan_state = PlanState::default();
    let mut loop_state = LoopState::default();
    let mut overflow_retries = 0usize;
    let mut confirmation_seq = 0usize;
    let mut screen_task = ScreenTask {
        open: false,
        allowed: prompt.to_string(),
    };
    let mut vision_supported = true;
    let mut rounds_used = 0usize;
    let mut streamed_any = false;
    // Every model call in this turn, added up for the usage ledger.
    let mut used = TokenUsage::default();
    let max_rounds = if hands_enabled {
        options.max_rounds.max(BROWSER_AGENT_MIN_ROUNDS)
    } else {
        options.max_rounds
    };

    for round in 1..=max_rounds {
        ensure_not_cancelled(cancel)?;
        let notes = gate.take_notes();
        append_notes(&mut messages, &mut screen_task.allowed, &notes, zh);
        on_event(OfficialAgentEvent::Thinking {
            round: round as u32,
        });

        let turn = {
            let mut saw_text = false;
            let infer_started = std::time::Instant::now();
            let call_result = {
                let gate = &*gate;
                let mut on_delta = |delta: LlmStreamDelta| {
                    // This reply answers the old wording. The next round
                    // answers the new one, below the person's added sentence.
                    if gate.has_notes() {
                        return;
                    }
                    match delta {
                        LlmStreamDelta::Text(text) => {
                            saw_text = true;
                            on_event(OfficialAgentEvent::Delta { text });
                        }
                        LlmStreamDelta::Reasoning(text) => {
                            on_event(OfficialAgentEvent::Reasoning { text });
                        }
                    }
                };
                chat_with_tool_set_stream(config, &messages, Some(&tools), &mut on_delta)
            };
            if computer_enabled {
                let infer_ms = infer_started.elapsed().as_millis() as u64;
                agent_doctor_core::computer_clock::record_clock(
                    &agent_doctor_core::computer_clock::ClockRecord {
                        ts_ms: agent_doctor_core::computer_clock::ClockRecord::now_ms(),
                        source: "infer".to_string(),
                        tool: format!("llm:{}", config.model),
                        mode: agent_doctor_core::computer_prefs::effective_computer_mode()
                            .as_str()
                            .to_string(),
                        ok: call_result.is_ok(),
                        infer_ms: Some(infer_ms),
                        total_ms: infer_ms,
                        ..Default::default()
                    },
                );
            }
            streamed_any = streamed_any || saw_text;
            match call_result {
                Ok(turn) => turn,
                Err(error) => {
                    let message = format!("{error:#}");
                    if vision_supported
                        && has_screen_image(&messages)
                        && is_image_rejected_error(&message)
                    {
                        vision_supported = false;
                        strip_screen_images(&mut messages);
                        continue;
                    }
                    if is_context_overflow_error(&message)
                        && overflow_retries < MAX_OVERFLOW_RETRIES
                    {
                        overflow_retries += 1;
                        strip_screen_images(&mut messages);
                        let budget = OVERFLOW_RECOVERY_BUDGET / (1 << (overflow_retries - 1));
                        truncate_tool_messages(&mut messages, budget);
                        continue;
                    }
                    return Err(error);
                }
            }
        };
        rounds_used = round;
        used.add(&turn.usage);

        if turn.tool_calls.is_empty() {
            let (answer, reasoning) = strip_think_blocks(turn.content.as_deref().unwrap_or(""));
            let notes = gate.take_notes_or_close();
            if !notes.is_empty() {
                if !answer.is_empty() {
                    messages.push(json!({ "role": "assistant", "content": answer }));
                }
                append_notes(&mut messages, &mut screen_task.allowed, &notes, zh);
                continue;
            }
            let transcript = parked_transcript(&mut messages, &answer);
            return Ok(OfficialAgentReport {
                answer,
                reasoning,
                streamed: streamed_any,
                model: config.model.clone(),
                tool_calls: loop_state.tool_calls,
                rounds: rounds_used,
                usage: used,
                transcript,
            });
        }

        let (clean_content, inline_reasoning) =
            strip_think_blocks(turn.content.as_deref().unwrap_or(""));
        if let Some(reasoning) = inline_reasoning {
            on_event(OfficialAgentEvent::Reasoning { text: reasoning });
        }
        messages.push(json!({
            "role": "assistant",
            "content": clean_content,
            "tool_calls": turn.tool_calls.iter().map(|call| json!({
                "id": call.id,
                "type": "function",
                "function": { "name": call.name, "arguments": call.arguments }
            })).collect::<Vec<_>>()
        }));

        let mut stopped_for_failures = false;
        let mut latest_screen_image: Option<PendingScreenImage> = None;
        let names: Vec<String> = turn.tool_calls.iter().map(|c| c.name.clone()).collect();
        // Later steps in one reply were planned on earlier ones working.
        let mut screen_step_failed = false;
        for (index, call) in turn.tool_calls.into_iter().enumerate() {
            ensure_not_cancelled(cancel)?;
            if gate.has_notes() {
                // Every call still needs an answer, or the next request is refused.
                messages.push(json!({
                    "role": "tool",
                    "tool_call_id": call.id,
                    "content": json!({ "skipped": SKIPPED_FOR_NOTE }).to_string()
                }));
                continue;
            }
            loop_state.tool_calls += 1;

            // Typed planning control first: the loop never dispatches these
            // through the executor.
            if let Some(PlanningControl::UpdatePlan) = planning_control_for(&call.name) {
                let content = match parse_plan_steps(&call.arguments) {
                    Ok(steps) => {
                        // Merge first, emit the merged snapshot: the desktop
                        // paints exactly what it receives, and emitting the
                        // pre-update state left it one update behind — the
                        // final "all done" call still showed every step open.
                        let ack = plan_state.apply_update(steps);
                        on_event(OfficialAgentEvent::Plan {
                            steps: plan_state.steps.clone(),
                        });
                        ack
                    }
                    Err(error) => json!({ "error": error }).to_string(),
                };
                messages.push(json!({
                    "role": "tool",
                    "tool_call_id": call.id,
                    "content": content
                }));
                continue;
            }

            let mut recovered_note: Option<String> = None;
            let mut parsed = match parse_tool_call(&call.name, &call.arguments) {
                Ok(parsed) => parsed,
                // Model output budget may cut write-tool arguments mid-string;
                // salvage what we can rather than losing the call.
                Err(error) if is_recoverable_write_tool(&call.name) => {
                    match recover_truncated_arguments(&call.name, &call.arguments) {
                        Some(recovered) => {
                            let arguments = recovered.to_string();
                            match parse_tool_call(&call.name, &arguments) {
                                Ok(parsed) => {
                                    recovered_note = Some(
                                        "Recovered from a truncated JSON call: the written content may be incomplete. Keep future files smaller or split them.".to_string(),
                                    );
                                    parsed
                                }
                                Err(retry_error) => {
                                    messages.push(json!({
                                        "role": "tool",
                                        "tool_call_id": call.id,
                                        "content": json!({ "error": retry_error.to_string() }).to_string()
                                    }));
                                    continue;
                                }
                            }
                        }
                        None => {
                            messages.push(json!({
                                "role": "tool",
                                "tool_call_id": call.id,
                                "content": json!({ "error": error.to_string() }).to_string()
                            }));
                            continue;
                        }
                    }
                }
                Err(error) => {
                    screen_step_failed |= agent_doctor_mcp::is_computer_action(&call.name);
                    messages.push(json!({
                        "role": "tool",
                        "tool_call_id": call.id,
                        "content": json!({ "error": error.to_string() }).to_string()
                    }));
                    continue;
                }
            };

            if options.read_only && !is_read_only(parsed.kind) {
                messages.push(json!({
                    "role": "tool",
                    "tool_call_id": call.id,
                    "content": json!({ "error": "deep diagnose can only read files" }).to_string()
                }));
                continue;
            }

            if agent_doctor_mcp::is_computer_action(&call.name) {
                if screen_step_failed {
                    messages.push(json!({
                        "role": "tool",
                        "tool_call_id": call.id,
                        "content": json!({ "skipped": "An earlier step in this reply did not go through, so this one was not run. Look at the window, then decide." }).to_string()
                    }));
                    continue;
                }
                if window_is_seen_later(&names[index + 1..]) {
                    if let Some(args) = parsed
                        .computer
                        .as_mut()
                        .and_then(|computer| computer.arguments.as_object_mut())
                    {
                        args.entry("look").or_insert(Value::Bool(false));
                    }
                }
            }

            // Models often pass relative paths; resolve them against the
            // workspace so the executor's absolute-path validation accepts them.
            if let Some(path) = parsed.path.as_deref() {
                if !path.trim().is_empty() && !Path::new(path).is_absolute() {
                    if let Some(workspace) = options.workspace.as_deref() {
                        parsed.path = Some(workspace.join(path).to_string_lossy().into_owned());
                    }
                }
            }

            let tool_target_label = parsed
                .path
                .clone()
                .or_else(|| parsed.pattern.clone())
                .or_else(|| {
                    parsed.browser.as_ref().and_then(|browser| {
                        browser
                            .url
                            .clone()
                            .or_else(|| browser.target.clone())
                            .or_else(|| browser.query.clone())
                    })
                })
                .or_else(|| {
                    parsed.computer.as_ref().and_then(|computer| {
                        ["app", "label", "text", "ref"].iter().find_map(|key| {
                            computer
                                .arguments
                                .get(*key)
                                .and_then(Value::as_str)
                                .filter(|t| !t.trim().is_empty())
                                .map(str::to_string)
                        })
                    })
                });
            let call_id = format!("call-{}", loop_state.tool_calls);
            on_event(OfficialAgentEvent::Tool {
                id: call_id.clone(),
                tool: call.name.clone(),
                target: tool_target_label,
            });

            // Permission gate for writes, allowlisted bash, and screen actions.
            // Runtime config files are refused outright: repairs only happen in
            // the repair flow where every write is backed up first. Screen
            // read-only looks (snapshot/apps/windows/state) skip the card.
            // One computer task asks once. A later step asks again only when
            // it opens another app or types words the person did not say.
            let screen_action = parsed.kind == RepairToolKind::Screen
                && parsed
                    .computer
                    .as_ref()
                    .map_or(true, |computer| screen_tool_needs_approval(&computer.tool));
            let screen_outside = parsed.computer.as_ref().is_some_and(|computer| {
                screen_action_outside(&screen_task.allowed, &computer.arguments)
            });
            let screen_risk_hit = parsed.computer.as_ref().and_then(|computer| {
                assess_computer_risk_with_context(&computer.tool, &computer.arguments)
            });
            let screen_risk = screen_risk_hit.as_ref().map(|(risk, _)| risk);
            let mode = agent_doctor_core::computer_prefs::effective_computer_mode();
            let mode_executes = matches!(
                mode,
                agent_doctor_core::computer_prefs::ComputerMode::Drive
                    | agent_doctor_core::computer_prefs::ComputerMode::Background
            );
            let requires_approval = if parsed.kind == RepairToolKind::Screen {
                mode_executes
                    && ((screen_action && (!screen_task.open || screen_outside))
                        || screen_risk.is_some())
            } else {
                needs_permission(parsed.kind)
            };
            if requires_approval && !options.read_only {
                if let Err(refuse) = check_write_scope(
                    parsed.kind,
                    parsed.path.as_deref(),
                    options.workspace.as_deref(),
                    zh,
                ) {
                    messages.push(json!({
                        "role": "tool",
                        "tool_call_id": call.id,
                        "content": json!({ "error": refuse }).to_string()
                    }));
                    continue;
                }
                confirmation_seq += 1;
                let request_id = format!("oc-{confirmation_seq}");
                let detail = match parsed.computer.as_ref() {
                    Some(computer) => {
                        let base = screen_confirm_detail(
                            prompt,
                            &screen_task.allowed,
                            &computer.arguments,
                            !screen_task.open,
                            screen_outside,
                            zh,
                        );
                        if let Some(risk) = screen_risk {
                            if zh {
                                format!("注意：这一步{}，需要你再次确认。\n{base}", risk.reason_zh)
                            } else {
                                format!(
                                    "Heads up: this step {}, please confirm again.\n{base}",
                                    risk.reason_en
                                )
                            }
                        } else {
                            base
                        }
                    }
                    None => permission_detail(
                        parsed.kind,
                        parsed.path.as_deref(),
                        parsed.command.as_deref(),
                    ),
                };
                if let Some(computer) = parsed.computer.as_ref() {
                    let preview_hint = if let Some(risk) = screen_risk {
                        if zh {
                            format!("待确认：{}", risk.reason_zh)
                        } else {
                            format!("Confirm: {}", risk.reason_en)
                        }
                    } else if zh {
                        "待你确认".to_string()
                    } else {
                        "Awaiting your confirmation".to_string()
                    };
                    if let Some((_, risk_args)) = screen_risk_hit.as_ref() {
                        agent_doctor_mcp::preview_computer_confirm_target(
                            &computer.tool,
                            risk_args,
                            &preview_hint,
                        );
                    } else {
                        agent_doctor_mcp::preview_computer_confirm_target(
                            &computer.tool,
                            &computer.arguments,
                            &preview_hint,
                        );
                    }
                }
                on_event(OfficialAgentEvent::Confirmation {
                    request_id: request_id.clone(),
                    tool: call.name.clone(),
                    detail: detail.clone(),
                });
                if !gate.confirm(&request_id, &call.name, &detail) {
                    screen_step_failed |= screen_action;
                    let content = if gate.has_notes() {
                        on_event(OfficialAgentEvent::ConfirmationDropped { request_id });
                        json!({ "skipped": SKIPPED_FOR_NOTE })
                    } else {
                        json!({ "declined": true, "message": "User declined this action." })
                    };
                    messages.push(json!({
                        "role": "tool",
                        "tool_call_id": call.id,
                        "content": content.to_string()
                    }));
                    continue;
                }
                if screen_action {
                    screen_task.open = true;
                    if let Some(computer) = parsed.computer.as_ref() {
                        remember_screen_args(&mut screen_task.allowed, &computer.arguments);
                    }
                }
            }

            let mut result = executor.execute(&parsed)?;
            on_event(OfficialAgentEvent::ToolResult {
                id: call_id,
                tool: call.name.clone(),
                success: result.success,
            });
            // Shrink the screen shot once, then rewrite pixel/scale in the tool
            // text so they match the picture we attach next — otherwise the
            // model sees the original retina scale next to a smaller image.
            if result.success && parsed.kind == RepairToolKind::Screen {
                if let Some(shot) = prepare_screen_image(&result.masked_output) {
                    if let Some(encoded) = shot.encoded.as_ref() {
                        if let Ok(mut look) = serde_json::from_str::<Value>(&result.masked_output) {
                            align_screen_shot_for_send(&mut look, encoded.width, encoded.height);
                            if let Ok(aligned) = serde_json::to_string_pretty(&look) {
                                result.masked_output = aligned;
                            }
                        }
                    }
                    latest_screen_image = Some(shot);
                }
            }
            let mut content =
                process_tool_result(&call.name, &serialize_tool_receipt(&parsed, &result)?);
            if let Some(note) = &recovered_note {
                content = format!("⚠️ {note}\n\n{content}");
            }
            if !result.success {
                screen_step_failed |= screen_action;
                if let Some(warning) = loop_state.record_failure(&call.name, &content) {
                    content = format!("{content}\n{warning}");
                }
                if loop_state.consecutive_failures >= MAX_CONSECUTIVE_FAILURES {
                    messages.push(json!({
                        "role": "tool",
                        "tool_call_id": call.id,
                        "content": content
                    }));
                    stopped_for_failures = true;
                    break;
                }
            } else {
                loop_state.record_success();
            }
            messages.push(json!({
                "role": "tool",
                "tool_call_id": call.id,
                "content": content
            }));
        }

        if stopped_for_failures {
            break;
        }
        if vision_supported {
            if let Some(shot) = latest_screen_image {
                attach_screen_image(&mut messages, &shot, zh);
            }
        }
    }

    // Out of rounds (or out of patience): answer with what is known.
    ensure_not_cancelled(cancel)?;
    // Nothing more can be done in this turn, so stop accepting added words.
    loop {
        let notes = gate.take_notes_or_close();
        if notes.is_empty() {
            break;
        }
        append_notes(&mut messages, &mut screen_task.allowed, &notes, zh);
    }
    messages.push(json!({
        "role": "user",
        "content": if zh {
            "请根据目前掌握的信息直接回答，不要再调用工具。"
        } else {
            "Answer now with what you have. Do not call more tools."
        }
    }));
    let turn = {
        let mut saw_text = false;
        let mut on_delta = |delta: LlmStreamDelta| match delta {
            LlmStreamDelta::Text(text) => {
                saw_text = true;
                on_event(OfficialAgentEvent::Delta { text });
            }
            LlmStreamDelta::Reasoning(text) => {
                on_event(OfficialAgentEvent::Reasoning { text });
            }
        };
        let infer_started = std::time::Instant::now();
        let call_result = chat_with_tool_set_stream(config, &messages, None, &mut on_delta);
        if computer_enabled {
            let infer_ms = infer_started.elapsed().as_millis() as u64;
            agent_doctor_core::computer_clock::record_clock(
                &agent_doctor_core::computer_clock::ClockRecord {
                    ts_ms: agent_doctor_core::computer_clock::ClockRecord::now_ms(),
                    source: "infer".to_string(),
                    tool: format!("llm:{}", config.model),
                    mode: agent_doctor_core::computer_prefs::effective_computer_mode()
                        .as_str()
                        .to_string(),
                    ok: call_result.is_ok(),
                    infer_ms: Some(infer_ms),
                    total_ms: infer_ms,
                    ..Default::default()
                },
            );
        }
        streamed_any = streamed_any || saw_text;
        call_result?
    };
    let (answer, reasoning) = strip_think_blocks(turn.content.as_deref().unwrap_or(""));
    used.add(&turn.usage);
    let transcript = parked_transcript(&mut messages, &answer);
    Ok(OfficialAgentReport {
        answer,
        reasoning,
        streamed: streamed_any,
        model: config.model.clone(),
        tool_calls: loop_state.tool_calls,
        rounds: rounds_used,
        usage: used,
        transcript,
    })
}

/// Copy the turn, without the system prompt, for the next message.
/// Tool text is shortened. An oversized or image-heavy transcript is dropped
/// so the next message falls back to the chat's own history instead of
/// sending a broken tool sequence.
fn parked_transcript(messages: &mut Vec<Value>, answer: &str) -> Vec<Value> {
    if !answer.is_empty() {
        messages.push(json!({ "role": "assistant", "content": answer }));
    }
    let mut parked: Vec<Value> = messages.iter().skip(1).cloned().collect();
    strip_screen_images(&mut parked);
    truncate_tool_messages(&mut parked, 4_000);
    let bytes: usize = parked.iter().map(|message| message.to_string().len()).sum();
    if bytes > 80_000 {
        Vec::new()
    } else {
        parked
    }
}

fn ensure_not_cancelled(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::SeqCst) {
        bail!("cancelled: stopped by user");
    }
    Ok(())
}

fn is_read_only(kind: RepairToolKind) -> bool {
    matches!(
        kind,
        RepairToolKind::Read | RepairToolKind::ListDir | RepairToolKind::GrepFiles
    )
}

fn needs_permission(kind: RepairToolKind) -> bool {
    matches!(
        kind,
        RepairToolKind::WriteFile
            | RepairToolKind::SearchReplace
            | RepairToolKind::PatchConfig
            | RepairToolKind::Bash
    )
}

/// One computer task. `allowed` starts as the person's sentence. Approved
/// app names and typed text are added so the same step is not asked twice.
struct ScreenTask {
    open: bool,
    allowed: String,
}

/// Longer names that contain a shorter app name. 企业微信 is not 微信.
const LONGER_APP_NAMES: &[&str] = &["微信开发者工具", "企业微信"];

/// Common Chinese/English names for the same desktop app so saying "打开微信"
/// and calling `screen_open(app: "WeChat")` do not trigger a second card.
const APP_ALIASES: &[&[&str]] = &[
    &["微信", "wechat"],
    &["企业微信", "wecom", "wxwork"],
    &["钉钉", "dingtalk"],
    &["飞书", "feishu", "lark"],
    &["千牛", "qianniu", "aliworkbench"],
    &["备忘录", "notes"],
    &["访达", "finder"],
    &["短信", "信息", "messages"],
    &["邮件", "mail"],
    &["日历", "calendar"],
    &["计算器", "calculator"],
];

fn app_alias_names(app: &str) -> Vec<&str> {
    let lower = app.to_lowercase();
    for group in APP_ALIASES {
        if group.iter().any(|name| name.eq_ignore_ascii_case(&lower)) {
            return group.to_vec();
        }
    }
    vec![app]
}

fn single_app_in_text(allowed: &str, candidate: &str) -> bool {
    let mut haystack = allowed.to_lowercase();
    let needle = candidate.to_lowercase();
    for name in LONGER_APP_NAMES {
        let name = name.to_lowercase();
        if name != needle && name.contains(&needle) {
            haystack = haystack.replace(&name, " ");
        }
    }
    haystack.contains(&needle)
}

/// The app name (or its known bilingual alias) has to appear on its own.
/// A longer name that merely contains those characters does not count.
fn app_is_allowed(allowed: &str, app: &str) -> bool {
    let app = app.trim();
    if app.is_empty() {
        return true;
    }
    app_alias_names(app)
        .into_iter()
        .any(|candidate| single_app_in_text(allowed, candidate))
}

/// Strip punctuation and spaces so a trailing `？` or `。` does not force a
/// second confirmation card when the words themselves are the same.
fn normalize_words(text: &str) -> String {
    text.chars()
        .filter(|ch| {
            !ch.is_whitespace()
                && !matches!(
                    ch,
                    '。' | '，'
                        | '！'
                        | '？'
                        | '：'
                        | '；'
                        | '、'
                        | '“'
                        | '”'
                        | '‘'
                        | '’'
                        | '（'
                        | '）'
                        | '「'
                        | '」'
                        | '.'
                        | ','
                        | '!'
                        | '?'
                        | ':'
                        | ';'
                        | '"'
                        | '\''
                        | '('
                        | ')'
                )
        })
        .flat_map(char::to_lowercase)
        .collect()
}

fn text_is_allowed(allowed: &str, text: &str) -> bool {
    let needle = normalize_words(text);
    if needle.is_empty() {
        return true;
    }
    normalize_words(allowed).contains(&needle)
}

/// Only the last screen step in one reply needs to bring the window back.
fn window_is_seen_later(later: &[String]) -> bool {
    later
        .iter()
        .any(|name| name == "screen_snapshot" || agent_doctor_mcp::is_computer_action(name))
}

fn assess_single_screen_risk(tool: &str, arguments: &Value) -> Option<RiskFinding> {
    let mut base = arguments.clone();
    let missing_app = base
        .get("app")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .is_empty();
    if missing_app {
        if let Some(last_app) = agent_doctor_mcp::last_computer_app() {
            if let Some(obj) = base.as_object_mut() {
                obj.insert("app".to_string(), Value::String(last_app));
            }
        }
    }
    // Always resolve `@eN` refs even when a benign `label` was also
    // supplied, so a decoy label cannot mask a high-risk target.
    if let Some(refer) = base.get("ref").and_then(Value::as_str) {
        if let Some(resolved) = agent_doctor_mcp::lookup_computer_target_label(refer) {
            let mut by_ref = base.clone();
            if let Some(obj) = by_ref.as_object_mut() {
                obj.insert("label".to_string(), Value::String(resolved));
            }
            if let Some(risk) = assess_screen_action(tool, &by_ref) {
                return Some(risk);
            }
        }
    }
    assess_screen_action(tool, &base)
}

fn assess_computer_risk_with_context(
    tool: &str,
    arguments: &Value,
) -> Option<(RiskFinding, Value)> {
    if tool == "screen_batch" {
        let top_app = arguments
            .get("app")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let steps = arguments.get("steps").and_then(Value::as_array)?;
        for step in steps {
            let action = step
                .get("action")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            let mapped_tool = match action {
                "click" => "screen_click",
                "type" => "screen_type",
                "press" => "screen_press",
                "set" => "screen_set",
                _ => continue,
            };
            let mut step_args = step.clone();
            if !top_app.is_empty()
                && step_args
                    .get("app")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("")
                    .is_empty()
            {
                if let Some(obj) = step_args.as_object_mut() {
                    obj.insert("app".to_string(), Value::String(top_app.to_string()));
                }
            }
            if let Some(risk) = assess_single_screen_risk(mapped_tool, &step_args) {
                return Some((risk, step_args));
            }
        }
        return None;
    }
    assess_single_screen_risk(tool, arguments).map(|risk| (risk, arguments.clone()))
}

/// A later click asks again when it opens an app, or types words, that the
/// person has not already allowed.
fn screen_action_outside(allowed: &str, arguments: &serde_json::Value) -> bool {
    for key in ["app", "text"] {
        let Some(value) = arguments.get(key).and_then(serde_json::Value::as_str) else {
            continue;
        };
        let value = value.trim();
        if value.is_empty() || value.starts_with("@e") {
            continue;
        }
        let named = if key == "app" {
            app_is_allowed(allowed, value)
        } else {
            text_is_allowed(allowed, value)
        };
        if !named {
            return true;
        }
    }
    if let Some(steps) = arguments.get("steps").and_then(serde_json::Value::as_array) {
        if steps
            .iter()
            .any(|step| screen_action_outside(allowed, step))
        {
            return true;
        }
    }
    false
}

fn remember_screen_args(allowed: &mut String, arguments: &serde_json::Value) {
    for key in ["app", "text"] {
        let Some(value) = arguments.get(key).and_then(serde_json::Value::as_str) else {
            continue;
        };
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        allowed.push(' ');
        allowed.push_str(value);
    }
    if let Some(steps) = arguments.get("steps").and_then(serde_json::Value::as_array) {
        for step in steps {
            remember_screen_args(allowed, step);
        }
    }
}

/// The first card shows the person's sentence. A changed app or message
/// shows only the new part.
fn screen_confirm_detail(
    prompt: &str,
    allowed: &str,
    arguments: &serde_json::Value,
    first: bool,
    outside: bool,
    zh: bool,
) -> String {
    if first || !outside {
        let text = prompt.trim();
        let cut: String = text.chars().take(200).collect();
        return if cut.chars().count() < text.chars().count() {
            format!("{cut}…")
        } else {
            cut
        };
    }
    let mut parts = Vec::new();
    if let Some(app) = arguments
        .get("app")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty() && !app_is_allowed(allowed, value))
    {
        parts.push(if zh {
            format!("打开{app}")
        } else {
            format!("Open {app}")
        });
    }
    if let Some(text) = arguments
        .get("text")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty() && !text_is_allowed(allowed, value))
    {
        parts.push(if zh {
            format!("输入「{text}」")
        } else {
            format!("Type \"{text}\"")
        });
    }
    if parts.is_empty() {
        return prompt.trim().to_string();
    }
    parts.join(if zh { "，" } else { ", " })
}

struct PendingScreenImage {
    path: String,
    point_width: Option<f64>,
    point_height: Option<f64>,
    crop_offset: Option<(f64, f64)>,
    /// Already shrunk for send; reused when attaching so scale text and bytes match.
    encoded: Option<EncodedImage>,
}

fn json_number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_i64().map(|n| n as f64))
        .or_else(|| value.as_u64().map(|n| n as f64))
        .filter(|n| *n > 0.0)
}

fn json_coord(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_i64().map(|n| n as f64))
        .or_else(|| value.as_u64().map(|n| n as f64))
        .filter(|n| n.is_finite())
}

fn prepare_screen_image(tool_output: &str) -> Option<PendingScreenImage> {
    let parsed: Value = serde_json::from_str(tool_output).ok()?;
    let path = parsed.get("image").and_then(Value::as_str)?.trim();
    if path.is_empty() {
        return None;
    }
    let path = path.to_string();
    let encoded = encode_screen_image(std::path::Path::new(&path));
    let crop_offset = match (
        parsed.get("crop_offset_x").and_then(json_coord),
        parsed.get("crop_offset_y").and_then(json_coord),
    ) {
        (Some(ox), Some(oy)) => Some((ox, oy)),
        _ => None,
    };
    Some(PendingScreenImage {
        path,
        point_width: parsed.get("point_width").and_then(json_number),
        point_height: parsed.get("point_height").and_then(json_number),
        crop_offset,
        encoded,
    })
}

fn is_screen_image_message(message: &Value) -> bool {
    message.get("role").and_then(Value::as_str) == Some("user")
        && message
            .get("content")
            .and_then(Value::as_array)
            .is_some_and(|parts| {
                parts
                    .iter()
                    .any(|p| p.get("type").and_then(Value::as_str) == Some("image_url"))
            })
}

fn is_crop_image_message(message: &Value) -> bool {
    if !is_screen_image_message(message) {
        return false;
    }
    message
        .get("content")
        .and_then(Value::as_array)
        .is_some_and(|parts| {
            parts.iter().any(|p| {
                p.get("type").and_then(Value::as_str) == Some("text")
                    && p.get("text").and_then(Value::as_str).is_some_and(|t| {
                        t.contains("局部截图") || t.contains("Local crop screenshot")
                    })
            })
        })
}

fn has_screen_image(messages: &[Value]) -> bool {
    messages.iter().any(is_screen_image_message)
}

fn strip_screen_images(messages: &mut Vec<Value>) {
    messages.retain(|msg| !is_screen_image_message(msg));
}

fn strip_crop_images(messages: &mut Vec<Value>) {
    messages.retain(|msg| !is_crop_image_message(msg));
}

fn screen_image_caption(
    shot: &PendingScreenImage,
    encoded_w: u32,
    encoded_h: u32,
    zh: bool,
) -> String {
    let scale = shot
        .point_width
        .and_then(|pw| click_scale_for_send(encoded_w, pw))
        .map(|s| (s * 1000.0).round() / 1000.0);
    if let Some((ox, oy)) = shot.crop_offset {
        let ox = ox.round() as i64;
        let oy = oy.round() as i64;
        return match (zh, scale, encoded_w > 0 && encoded_h > 0) {
            (true, Some(scale), true) => {
                let point_w = shot.point_width.unwrap_or(0.0).round() as i64;
                let point_h = shot
                    .point_height
                    .or(shot.point_width)
                    .unwrap_or(0.0)
                    .round() as i64;
                format!(
                    "这是刚才放大或变化区域的局部截图（发给你的图是 {encoded_w}×{encoded_h} 像素，scale={scale}，起点偏移=({ox}, {oy}) pt，区域大小约 {point_w}×{point_h} pt）。如果要从这张小图估坐标，点击点 = ({ox}, {oy}) + 像素 ÷ scale；清单里的 @eN 已经是完整窗口坐标，直接用，不要再换算。"
                )
            }
            (false, Some(scale), true) => {
                let point_w = shot.point_width.unwrap_or(0.0).round() as i64;
                let point_h = shot
                    .point_height
                    .or(shot.point_width)
                    .unwrap_or(0.0)
                    .round() as i64;
                format!(
                    "Local crop screenshot ({encoded_w}×{encoded_h} px as sent, scale={scale}, snapshot offset=({ox}, {oy}) pt, crop size about {point_w}×{point_h} pt). Click points = ({ox}, {oy}) + image pixels ÷ scale. @eN rows are already full-window click points — use them as-is."
                )
            }
            (true, _, _) => format!(
                "这是局部截图（起点偏移=({ox}, {oy}) pt）。优先直接用清单里的 @eN；如按图估坐标，需加上起点偏移 ({ox}, {oy})。"
            ),
            (false, _, _) => format!(
                "Local crop screenshot (snapshot offset=({ox}, {oy}) pt). Prefer @eN; add offset ({ox}, {oy}) if estimating coordinates from pixels."
            ),
        };
    }
    match (zh, scale, encoded_w > 0 && encoded_h > 0) {
        (true, Some(scale), true) => {
            let point_w = shot.point_width.unwrap_or(0.0).round() as i64;
            let point_h = shot
                .point_height
                .or(shot.point_width)
                .unwrap_or(0.0)
                .round() as i64;
            format!(
                "这是刚才看屏幕得到的当前窗口截图（发给你的图是 {encoded_w}×{encoded_h} 像素，scale={scale}）。从图上量到的像素 ÷ scale 就是点击用的点（点的范围约 {point_w}×{point_h}）。清单里的 @eN 已经是点击点，直接用，不要再换算。"
            )
        }
        (false, Some(scale), true) => {
            let point_w = shot.point_width.unwrap_or(0.0).round() as i64;
            let point_h = shot
                .point_height
                .or(shot.point_width)
                .unwrap_or(0.0)
                .round() as i64;
            format!(
                "Current window screenshot ({encoded_w}×{encoded_h} px as sent, scale={scale}). Click points = image pixels ÷ scale (point size about {point_w}×{point_h}). @eN rows are already click points — use them as-is."
            )
        }
        (true, _, _) => {
            "这是刚才看屏幕得到的当前窗口截图，请结合上面的控件编号和画面判断下一步。优先用 @eN；只有清单没有的控件才按图估坐标。".into()
        }
        (false, _, _) => {
            "Current window screenshot from screen_snapshot. Prefer @eN; estimate x,y from the image only when a control is not listed.".into()
        }
    }
}

fn attach_screen_image(messages: &mut Vec<Value>, shot: &PendingScreenImage, zh: bool) {
    let encoded = match shot.encoded.as_ref() {
        Some(encoded) => encoded.clone(),
        None => match encode_image(std::path::Path::new(&shot.path)) {
            Some(encoded) => encoded,
            None => return,
        },
    };
    // For a local crop (ROI or `screen_zoom`), keep the latest full-window
    // screenshot intact and only replace any prior crop so the model never
    // loses global layout context.
    if shot.crop_offset.is_some() {
        strip_crop_images(messages);
    } else {
        strip_screen_images(messages);
    }
    let caption = screen_image_caption(shot, encoded.width, encoded.height, zh);
    messages.push(json!({
        "role": "user",
        "content": [
            {
                "type": "text",
                "text": caption
            },
            {
                "type": "image_url",
                "image_url": {
                    "url": format!("data:{};base64,{}", encoded.media_type, encoded.base64)
                }
            }
        ]
    }));
}

fn is_image_rejected_error(message: &str) -> bool {
    let lower = message.to_lowercase();
    [
        "image_url",
        "vision",
        "multimodal",
        "image input",
        "image is not supported",
        "images are not supported",
        "does not support image",
        "does not support images",
        "unsupported image",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// Screen read-only looks skip the approval card; everything that clicks,
/// types, or moves the real desktop asks first.
fn screen_tool_needs_approval(tool: &str) -> bool {
    !matches!(
        tool,
        "screen_snapshot"
            | "screen_zoom"
            | "screen_apps"
            | "screen_windows"
            | "screen_state"
            | "screen_point"
    )
}

/// Writes outside the project workspace are refused: runtime config edits must
/// go through the repair flow (backup → typed actions → audit).
fn check_write_scope(
    kind: RepairToolKind,
    path: Option<&str>,
    workspace: Option<&Path>,
    zh: bool,
) -> std::result::Result<(), String> {
    if kind == RepairToolKind::Bash {
        return Ok(());
    }
    let Some(path) = path else {
        return Ok(()); // executor reports the missing path itself
    };
    let in_workspace = workspace
        .map(|root| path_is_allowed(Path::new(path), &[root.to_path_buf()]))
        .unwrap_or(false);
    if in_workspace {
        return Ok(());
    }
    Err(if zh {
        "这个文件不在当前项目文件夹里。runtime 配置只能在修复流程里修改（会先备份）：诊断页「让 Agent Doctor 修」，或命令行 agent-doctor repair <runtime> --apply。".to_string()
    } else {
        "That file is outside the project folder. Runtime configs can only be changed in the repair flow (backed up first): the diagnose screen's \"Let Agent Doctor fix it\", or `agent-doctor repair <runtime> --apply`.".to_string()
    })
}

fn permission_detail(kind: RepairToolKind, path: Option<&str>, command: Option<&str>) -> String {
    match kind {
        RepairToolKind::Bash => command.unwrap_or_default().to_string(),
        RepairToolKind::PatchConfig => path.unwrap_or_default().to_string(),
        _ => path.unwrap_or_default().to_string(),
    }
}
fn system_prompt(
    options: &OfficialAgentOptions,
    zh: bool,
    browser_enabled: bool,
    computer_enabled: bool,
) -> String {
    let mut prompt = if zh {
        "你是 Agent Doctor，这台电脑上官方内置的助手。\n\
        - 你可以读取本机各 Agent（OpenClaw、Hermes、Claude Code、Codex、DeepSeek Harness）的配置文件来回答问题，密钥会显示成 {{{{SECRET:n}}}}。不要猜密钥，也不要让用户把密钥发给你。\n\
        - 下结论必须分级，不许越级：有报错日志、401/403、启动失败或实际调用失败证据的，才是「已确认故障」；只有静态配置差异、没有运行失败证据的，写「待验证」；配置偏宽松但功能正常，是「安全加固」建议。用户亲测能用是最直接的运行证据，优先于扫描发现的配置缺口。\n\
        - 凭据来源不止 .env：进程继承的环境变量、Shell 启动文件、凭据存储、应用自身的凭据机制、外部启动器都可能提供密钥。「配置文件里没看到某个变量」只能写「凭据来源未确认，属待验证」，禁止写成「无法调用」或「高概率失败」。\n\
        - 你可以在当前项目文件夹里新建或修改文件，但每次写入或改动前都会先征求用户同意。\n\
        - 你可以运行白名单里的官方安装/更新命令（同样先征求同意）。不在此列的命令不要尝试。\n\
        - runtime 的配置文件不要直接改：引导用户走修复流程（会先备份）。这个对话里只能改项目文件夹内的文件。\n\
        - 需要多步才能完成的任务，先用 update_plan 列出步骤，边做边更新。\n\
        - 工具调用的每一步界面都会自动聚合展示，回复里不要逐条复述（“我打开了…然后我读取了…”这类流水账不要写）。遇到需要多步探查或修改的任务时，请在开始阶段或阶段切换、取得阶段性发现时先写一两句简短的阶段摘要交代进展与判断，再执行这一批工具；最后给出清晰结论与必要细节，用简体中文。不确定就直说，不要编造。"
        .to_string()
    } else {
        "You are Agent Doctor, the built-in assistant on this computer.\n\
        - You may read the config files of the agents installed here (OpenClaw, Hermes, Claude Code, Codex, DeepSeek Harness) to answer questions. Secrets appear as {{{{SECRET:n}}}}. Never guess them or ask the person to send a key.\n\
        - Grade every conclusion, never escalate: a confirmed fault needs evidence — error logs, 401/403, a startup failure, or a failed real call. A static config difference with no runtime failure evidence is \"unverified\". A loose config that still works is a hardening tip. First-hand \"it works\" from the person outranks a gap found by static scanning.\n\
        - Credentials do not live only in the .env: inherited process env, shell startup files, credential stores, the agent's own lookup, or external launchers can all supply keys. \"The variable is not in this file\" may only be worded as \"credential source unverified\" — never as \"cannot call\" or \"likely failing\".\n\
        - You may create or edit files inside the current project folder; every write asks the user for approval first.\n\
        - You may run allowlisted official install/update commands (also approved first). Never try commands outside that list.\n\
        - Do not edit runtime config files directly: guide the person to the repair flow (which backs up first). In this chat you only edit files inside the project folder.\n\
        - For multi-step requests, publish your steps with update_plan first and keep it current.\n\
        - Every tool call is already grouped live in the UI, so never narrate individual tool calls (no play-by-play like \"I opened… then I read…\"). On multi-step investigations or edits, write a brief 1–2 sentence stage summary at the start of a phase or when sharing a key intermediate finding before running the next batch of tools.\n\
        - Lead with the answer, then the details. If you are unsure, say so. Do not make things up."
        .to_string()
    };
    if browser_enabled {
        if zh {
            prompt.push_str(
                "\n- 你可以操作网页（用户已打开「操作网页」开关）。只有这句话要打开网页、查看页面、点击或填写时才用这些工具。问问题、看附件、改文件、写代码都不要打开浏览器。browser_navigate 打开网页，browser_snapshot 获取可点击元素及其 @eN 引用（点击/填写前必须先调用），browser_click / browser_fill 点击和填写，browser_find 按文字或角色找元素，browser_screenshot 截图并告诉用户图片保存在哪，browser_get_text 读取页面文字。浏览器用独立的自动化配置，不共享日常浏览器的登录态。",
            );
        } else {
            prompt.push_str(
                "\n- You can drive the browser (the person turned Use web pages on). Use these tools only when this request needs a page: open it, look at it, click, or fill. Do not open the browser for a question, an attached picture, a file, or code. browser_navigate opens a URL, browser_snapshot lists clickable elements with @eN refs (always call it before click/fill), browser_click / browser_fill act on elements, browser_find locates by text or role, browser_screenshot saves a PNG (tell the person where), browser_get_text reads page text. The browser runs an isolated automation profile; it does not share the everyday browser's logins.",
            );
        }
    } else if !options.read_only {
        if zh {
            prompt.push_str(
                "\n- 操作网页还关着。不要打开或点击网页。如果这句话要打开网页、查看页面或点击，用一句话说：要先在设置的对话里打开「操作网页」。",
            );
        } else {
            prompt.push_str(
                "\n- Use web pages is off. Do not open or click pages. If this request needs a web page, say in one sentence that they should turn on Use web pages in Settings → Chat.",
            );
        }
    }
    if computer_enabled {
        let mode = agent_doctor_core::computer_prefs::effective_computer_mode();
        if zh {
            prompt.push_str(
                "\n- 你可以操作这台电脑上的软件（用户已打开「操作这台电脑」开关）。只有这句话要打开、查看、点击或发送到另一个软件时才用这些工具。问问题、看附件、改文件、写代码都不要截屏，也不要动鼠标键盘。用户已经附上的图就在这条消息里，不要为了看它去截当前屏幕。一件事只问一次：打开、点击、输入、发送都算同一件事。换了软件或换了要输入的内容，才再问。screen_open 用软件全名打开或切换（微信不是微信开发者工具；不要点 Dock、Spotlight、启动台）。screen_snapshot 会返回当前窗口截图和编号好的控件（@e1、@e2…，含按钮、输入框、列表行），点击和输入前必须先看。打开、点击、填写等操作的结果里已经带了操作后的截图和新编号，直接接着做，不要再截一次。后一步用不到前一步的新画面时（比如点输入框→输入文字→按回车，或连着填几个字段），优先用 screen_batch 一次发 2–4 步（遇到弹窗或前台切换会自动熔断停下）。优先用 @eN 或控件名点击，只有清单里没列出的自绘控件才按截图坐标点。如果用户问「某个按钮在哪」「怎么开」「指给我看」，先用 screen_point 在屏幕上圈出来并附一句简短提示，不要直接替他点。给某人发消息时，用这个软件的搜索对上对方名字，核对截图里已经切到对方聊天框后再输入并发送。只看窗口用 screen_snapshot / screen_state / screen_apps / screen_windows，不要为了看而点击。",
            );
            match mode {
                agent_doctor_core::computer_prefs::ComputerMode::Background => prompt.push_str(
                    "\n- 【当前模式：后台模式（Background）】不要移动用户的真实鼠标或抢占前台窗口。用 screen_open 打开软件，窗口留在后台。看、点、核对都对着这个软件自己的窗口，窗口被挡住或在别的桌面也一样。下一步要看结果才能定时，等这一下的结果回来再做。点击用 screen_click，带上 @eN 或控件名。填写用 screen_set，菜单用 screen_menu。不要按坐标点，也不要调用 screen_type、screen_press 或 screen_scroll。",
                ),
                agent_doctor_core::computer_prefs::ComputerMode::Guide => prompt.push_str(
                    "\n- 【当前模式：只指不点（Guide）】系统已禁止所有点击、输入、按键、滚屏和打开应用工具。你只能看屏并用 screen_point 在屏幕上画圈附短提示，由用户自己操作。",
                ),
                agent_doctor_core::computer_prefs::ComputerMode::DryRun => prompt.push_str(
                    "\n- 【当前模式：试运行（Dry-run）】系统不会发送任何真实鼠标或键盘事件。你可以正常规划并调用工具预览，点击操作只会画圈展示「将点这里」，请告诉用户这只是预览。",
                ),
                agent_doctor_core::computer_prefs::ComputerMode::Drive => {}
            }
        } else {
            prompt.push_str(
                "\n- You can operate apps on this computer (the person turned Use this computer on). Use these tools only when this request needs another app: open it, look at it, click, type, or send. Do not screenshot or move the mouse for a question, an attached picture, a file, or code. An attached picture is already in this message; do not capture the screen to look at it. One task asks once: opening, clicking, typing, and sending are the same task. Ask again only for a different app or different words. screen_open uses the app's exact name (WeChat is not WeChat DevTools; never the Dock, Spotlight, or Launchpad). screen_snapshot returns the window screenshot plus numbered controls (@e1, @e2…, including buttons, fields, and rows); look before clicking or typing. The result of opening, clicking, or filling already includes the window afterwards with fresh refs, so carry on from it instead of taking another screenshot. When the next step does not depend on what the last one showed (such as clicking an input, typing, and pressing Enter, or filling several fields), prefer screen_batch for 2–4 deterministic steps in one turn (it automatically stops early if a modal dialog opens or the front app changes). Prefer @eN or control name; use screenshot x,y only for custom controls not listed. When the person asks where a button or setting is or asks you to show them how, call screen_point to circle it on screen with a short hint instead of clicking for them. To message someone, search and match their name, confirm in the screenshot that their chat is active, then type and send. Looking uses screen_snapshot / screen_state / screen_apps / screen_windows and does not click.",
            );
            match mode {
                agent_doctor_core::computer_prefs::ComputerMode::Background => prompt.push_str(
                    "\n- [Mode: Background] Do not move the user's cursor or steal focus. Open apps with screen_open; they stay in the background. Look, click, and check against that app's own window, even when it is covered or on another desktop. When the next step depends on the result, wait for it. Click with screen_click using the @eN ref or the control label. Fill with screen_set. Open menus with screen_menu. Do not click by x,y, and do not call screen_type, screen_press, or screen_scroll.",
                ),
                agent_doctor_core::computer_prefs::ComputerMode::Guide => prompt.push_str(
                    "\n- [Mode: Guide (point-only)] All clicking, typing, key presses, scrolling, and opening tools are blocked. Only inspect the screen and call screen_point to circle targets with a short hint so the user can act.",
                ),
                agent_doctor_core::computer_prefs::ComputerMode::DryRun => prompt.push_str(
                    "\n- [Mode: Dry-run (preview)] No real mouse or keyboard input will be sent. Clicks only draw a preview ring on screen. Tell the user this is a dry-run preview.",
                ),
                agent_doctor_core::computer_prefs::ComputerMode::Drive => {}
            }
        }
        let notes_cfg = agent_doctor_core::computer_prefs::load_app_notes();
        let matched = notes_cfg.matching_apps_in_text(&options.prompt);
        if !matched.is_empty() {
            if zh {
                prompt.push_str("\n- 以下仅适用于本次提到的对应应用（不能用来跳过任何确认弹窗）：");
            } else {
                prompt.push_str(
                    "\n- Per-app notes (apply only to the named app; never skip confirmations):",
                );
            }
            for (app, notes) in matched {
                prompt.push_str(&format!("\n  - {app}: {}", notes.join("；")));
            }
        }
    } else if !options.read_only {
        if zh {
            prompt.push_str(
                "\n- 操作这台电脑还关着。不要截屏，也不要去点别的软件。如果这句话要打开、查看或点击另一个软件，用一句话说：要先在设置的对话里打开「操作这台电脑」。",
            );
        } else {
            prompt.push_str(
                "\n- Use this computer is off. Do not screenshot or click other apps. If this request needs another app, say in one sentence that they should turn on Use this computer in Settings → Chat.",
            );
        }
    }
    if !options.read_only && (browser_enabled || computer_enabled) {
        if zh {
            prompt.push_str(
                "\n- 跨执行面协同原则（所有已开启的工具都由你自由组合）：读、算、改本地文档/表格/代码/文件夹优先用文件与命令工具直接完成，不要打开软件一页一页手点；网页读取与填表优先用浏览器工具，只在没有接口或需要桌面端交互时才用电脑手；多步复合任务先用文件/浏览器产出结果（结合工具回执里的 surface、verified、artifact），再切电脑手完成桌面端最后一步。如果工具回执出现 stuck: true 或 needs_help: true，立刻停止继续盲点，换一种方式或先询问用户。",
            );
        } else {
            prompt.push_str(
                "\n- Hybrid execution principles (freely combine all enabled tools): prefer file and shell tools for reading, computing, or editing local docs, spreadsheets, or code instead of clicking through a GUI; prefer browser tools for web pages and forms, reserving computer tools for desktop apps without APIs or final UI delivery; chain steps using the unified receipt (surface, verified, artifact). If any tool returns stuck: true or needs_help: true, stop blind retries immediately and switch strategy or ask the person.",
            );
        }
    }
    if let Some(extra) = &options.system_extra {
        prompt.push_str("\n\n");
        prompt.push_str(extra);
    }
    prompt
}

fn tool_surface_name(kind: RepairToolKind) -> &'static str {
    match kind {
        RepairToolKind::Read
        | RepairToolKind::ListDir
        | RepairToolKind::GrepFiles
        | RepairToolKind::WriteFile
        | RepairToolKind::SearchReplace
        | RepairToolKind::PatchConfig => "file",
        RepairToolKind::Bash => "shell",
        RepairToolKind::BrowserNavigate
        | RepairToolKind::BrowserSnapshot
        | RepairToolKind::BrowserClick
        | RepairToolKind::BrowserFill
        | RepairToolKind::BrowserFind
        | RepairToolKind::BrowserScreenshot
        | RepairToolKind::BrowserGetText => "browser",
        RepairToolKind::Screen => "computer",
    }
}

fn extract_tool_artifact(parsed: &RepairToolCall, inner: Option<&Value>) -> Option<String> {
    if let Some(path) = parsed
        .path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(path.to_string());
    }
    if let Some(browser) = parsed.browser.as_ref() {
        if let Some(path) = browser
            .path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(path.to_string());
        }
        if let Some(url) = browser
            .url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(url.to_string());
        }
    }
    if let Some(computer) = parsed.computer.as_ref() {
        if let Some(app) = computer
            .arguments
            .get("app")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(app.to_string());
        }
    }
    if let Some(obj) = inner.and_then(Value::as_object) {
        for key in ["artifact", "path", "url", "app"] {
            if let Some(v) = obj
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                return Some(v.to_string());
            }
        }
    }
    None
}

/// Serialize a `RepairToolResult` with unified cross-surface receipt fields
/// (`surface`, `verified`, optional `artifact`, and lifted `stuck`/`needs_help`)
/// so the model can seamlessly chain file, shell, browser, and computer steps.
fn serialize_tool_receipt(parsed: &RepairToolCall, result: &RepairToolResult) -> Result<String> {
    let mut envelope = serde_json::to_value(result)?;
    let inner = serde_json::from_str::<Value>(&result.masked_output).ok();
    let surface = tool_surface_name(result.kind);
    let verified = match result.kind {
        RepairToolKind::Screen => inner
            .as_ref()
            .and_then(|v| {
                v.get("verified").and_then(Value::as_bool).or_else(|| {
                    v.get("done")
                        .and_then(|d| d.get("verified"))
                        .and_then(Value::as_bool)
                })
            })
            .unwrap_or(result.success),
        RepairToolKind::WriteFile | RepairToolKind::SearchReplace | RepairToolKind::PatchConfig => {
            result.success && result.applied
        }
        _ => result.success,
    };
    let artifact = extract_tool_artifact(parsed, inner.as_ref());
    let needs_help = inner.as_ref().is_some_and(|v| {
        v.get("needs_help").and_then(Value::as_bool) == Some(true)
            || v.get("done")
                .and_then(|d| d.get("needs_help"))
                .and_then(Value::as_bool)
                == Some(true)
    });
    let stuck = inner.as_ref().is_some_and(|v| {
        v.get("stuck").and_then(Value::as_bool) == Some(true)
            || v.get("done")
                .and_then(|d| d.get("stuck"))
                .and_then(Value::as_bool)
                == Some(true)
    });

    if let Some(obj) = envelope.as_object_mut() {
        obj.insert("surface".into(), json!(surface));
        obj.insert("verified".into(), json!(verified));
        if let Some(art) = artifact {
            obj.insert("artifact".into(), json!(art));
        }
        if stuck {
            obj.insert("stuck".into(), json!(true));
        }
        if needs_help {
            obj.insert("needs_help".into(), json!(true));
        }
    }
    Ok(serde_json::to_string(&envelope)?)
}

#[cfg(test)]
mod tests {
    use super::super::tools::ComputerToolArgs;
    use super::*;

    /// Streams the given replies one request after another, then hands back
    /// the request bodies it saw.
    fn scripted_model(replies: Vec<Value>) -> (LlmConfig, std::thread::JoinHandle<Vec<Value>>) {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let config = LlmConfig {
            api_url: format!("http://{}/chat", listener.local_addr().unwrap()),
            api_key: "k".into(),
            model: "test".into(),
            protocol: agent_doctor_core::repair_types::LlmProtocol::OpenAi,
            turn_id: None,
            fast_turn: false,
        };
        let server = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for delta in replies {
                let (mut tcp, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(tcp.try_clone().unwrap());
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if let Some(value) = line.to_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                    if line.trim().is_empty() {
                        break;
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                seen.push(serde_json::from_slice(&body).unwrap());
                let event = json!({ "choices": [{ "delta": delta }] });
                write!(
                    tcp,
                    "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\ndata: {event}\n\ndata: [DONE]\n\n"
                )
                .unwrap();
            }
            seen
        });
        (config, server)
    }

    /// The person speaks up at a chosen moment.
    #[derive(Default)]
    struct SpeakingGate {
        waiting: Vec<String>,
        on_confirm: Option<String>,
        on_close: Option<String>,
    }

    impl PermissionGate for SpeakingGate {
        fn confirm(&mut self, _request_id: &str, _tool: &str, _detail: &str) -> bool {
            self.waiting.extend(self.on_confirm.take());
            self.waiting.is_empty()
        }
        fn has_notes(&self) -> bool {
            !self.waiting.is_empty()
        }
        fn take_notes(&mut self) -> Vec<String> {
            std::mem::take(&mut self.waiting)
        }
        fn take_notes_or_close(&mut self) -> Vec<String> {
            self.waiting.extend(self.on_close.take());
            self.take_notes()
        }
    }

    fn last_user_text(body: &Value) -> String {
        let last = body["messages"].as_array().unwrap().last().unwrap();
        assert_eq!(last["role"], "user");
        last["content"].as_str().unwrap().to_string()
    }

    #[test]
    fn a_change_of_mind_replaces_the_steps_not_yet_done() {
        let dir = std::env::temp_dir().join(format!("ad-note-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = |name: &str| dir.join(name).to_string_lossy().into_owned();
        let write = |index: usize, name: &str| {
            json!({ "index": index, "id": format!("c{index}"), "function": {
                "name": "write_file",
                "arguments": json!({ "path": file(name), "content": "x" }).to_string(),
            }})
        };
        let (config, server) = scripted_model(vec![
            json!({ "tool_calls": [write(0, "a.txt"), write(1, "b.txt")] }),
            json!({ "content": "好，改成明天。" }),
        ]);
        let options = OfficialAgentOptions::for_chat("写到今天".into(), None, Some(dir.clone()));
        let mut gate = SpeakingGate {
            on_confirm: Some("不对，改成明天".into()),
            ..Default::default()
        };
        let mut events = Vec::new();
        let report = run_official_agent_turn(
            &options,
            &config,
            &AtomicBool::new(false),
            |event| events.push(event),
            &mut gate,
        )
        .unwrap();
        let seen = server.join().unwrap();

        assert_eq!(report.answer, "好，改成明天。");
        assert!(!dir.join("a.txt").exists() && !dir.join("b.txt").exists());
        assert!(events
            .iter()
            .any(|event| matches!(event, OfficialAgentEvent::ConfirmationDropped { .. })));
        assert!(last_user_text(&seen[1]).ends_with("不对，改成明天"));
        // A call without an answer makes the next request fail.
        let answered = seen[1]["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|message| message["role"] == "tool")
            .count();
        assert_eq!(answered, 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn words_that_arrive_with_the_final_answer_get_their_own_answer() {
        let (config, server) = scripted_model(vec![
            json!({ "content": "三张。" }),
            json!({ "content": "加上昨天的是五张。" }),
        ]);
        let options = OfficialAgentOptions::for_chat("今天几张发票".into(), None, None);
        let mut gate = SpeakingGate {
            on_close: Some("昨天的也算".into()),
            ..Default::default()
        };
        let report = run_official_agent_turn(
            &options,
            &config,
            &AtomicBool::new(false),
            |_| {},
            &mut gate,
        )
        .unwrap();
        let seen = server.join().unwrap();
        assert_eq!(report.answer, "加上昨天的是五张。");
        assert!(last_user_text(&seen[1]).ends_with("昨天的也算"));
    }

    #[test]
    fn system_prompt_offers_browser_only_when_enabled() {
        let options = OfficialAgentOptions::for_chat("hi".into(), None, None);
        let with_browser = system_prompt(&options, true, true, false);
        assert!(with_browser.contains("browser_navigate"));
        assert!(with_browser.contains("browser_snapshot"));
        assert!(!with_browser.contains("screen_snapshot"));
        let without_browser = system_prompt(&options, true, false, false);
        assert!(!without_browser.contains("browser_navigate"));
        assert!(without_browser.contains("操作网页还关着"));
        let mut diagnose = options.clone();
        diagnose.read_only = true;
        let diagnose_prompt = system_prompt(&diagnose, true, false, false);
        assert!(!diagnose_prompt.contains("操作网页还关着"));
        let english = system_prompt(&options, false, true, false);
        assert!(english.contains("isolated automation profile"));
    }

    #[test]
    fn system_prompt_offers_screen_only_when_enabled() {
        let options = OfficialAgentOptions::for_chat("hi".into(), None, None);
        let with_screen = system_prompt(&options, true, false, true);
        assert!(with_screen.contains("screen_open"));
        assert!(with_screen.contains("screen_snapshot"));
        assert!(!with_screen.contains("browser_navigate"));
        let without_screen = system_prompt(&options, true, false, false);
        assert!(!without_screen.contains("screen_open"));
        assert!(without_screen.contains("操作这台电脑还关着"));
        let mut diagnose = options.clone();
        diagnose.read_only = true;
        let diagnose_prompt = system_prompt(&diagnose, true, false, false);
        assert!(!diagnose_prompt.contains("操作这台电脑还关着"));
    }

    #[test]
    fn system_prompt_includes_hybrid_execution_principles_when_surface_enabled() {
        let options = OfficialAgentOptions::for_chat("hi".into(), None, None);
        let zh_prompt = system_prompt(&options, true, true, true);
        assert!(zh_prompt.contains("跨执行面协同原则"));
        assert!(zh_prompt.contains("needs_help: true"));
        let en_prompt = system_prompt(&options, false, false, true);
        assert!(en_prompt.contains("Hybrid execution principles"));
        assert!(en_prompt.contains("needs_help: true"));
        let mut read_only = options.clone();
        read_only.read_only = true;
        assert!(!system_prompt(&read_only, true, true, true).contains("跨执行面协同原则"));
    }

    #[test]
    fn serialize_tool_receipt_unifies_surface_verified_artifact_and_stuck() {
        let file_call = RepairToolCall {
            kind: RepairToolKind::WriteFile,
            path: Some("/tmp/report.md".into()),
            content: None,
            old_string: None,
            new_string: None,
            key_path: None,
            value: None,
            pattern: None,
            command: None,
            browser: None,
            computer: None,
        };
        let file_res = RepairToolResult {
            kind: RepairToolKind::WriteFile,
            success: true,
            masked_output: "written".into(),
            applied: true,
            preview_diff: None,
            error: None,
        };
        let file_json: Value =
            serde_json::from_str(&serialize_tool_receipt(&file_call, &file_res).unwrap()).unwrap();
        assert_eq!(file_json["surface"], "file");
        assert_eq!(file_json["verified"], true);
        assert_eq!(file_json["artifact"], "/tmp/report.md");

        let screen_call = RepairToolCall {
            kind: RepairToolKind::Screen,
            path: None,
            content: None,
            old_string: None,
            new_string: None,
            key_path: None,
            value: None,
            pattern: None,
            command: None,
            browser: None,
            computer: Some(ComputerToolArgs {
                tool: "screen_click".into(),
                arguments: json!({ "app": "WeChat", "label": "确定" }),
            }),
        };
        let screen_res = RepairToolResult {
            kind: RepairToolKind::Screen,
            success: true,
            masked_output: r#"{"done":{"verified":false,"stuck":true,"needs_help":true}}"#.into(),
            applied: false,
            preview_diff: None,
            error: None,
        };
        let screen_json: Value =
            serde_json::from_str(&serialize_tool_receipt(&screen_call, &screen_res).unwrap())
                .unwrap();
        assert_eq!(screen_json["surface"], "computer");
        assert_eq!(screen_json["verified"], false);
        assert_eq!(screen_json["artifact"], "WeChat");
        assert_eq!(screen_json["stuck"], true);
        assert_eq!(screen_json["needs_help"], true);
    }

    #[test]
    fn serialize_tool_receipt_prefers_inner_artifact_field() {
        let call = RepairToolCall {
            kind: RepairToolKind::Read,
            path: None,
            content: None,
            old_string: None,
            new_string: None,
            key_path: None,
            value: None,
            pattern: None,
            command: None,
            browser: None,
            computer: None,
        };
        let res = RepairToolResult {
            kind: RepairToolKind::Read,
            success: true,
            masked_output: r#"{"artifact":"/tmp/carried.txt","text":"hello"}"#.into(),
            applied: false,
            preview_diff: None,
            error: None,
        };
        let parsed: Value =
            serde_json::from_str(&serialize_tool_receipt(&call, &res).unwrap()).unwrap();
        assert_eq!(parsed["artifact"], "/tmp/carried.txt");
    }

    #[test]
    fn system_prompt_grades_evidence_before_calling_something_broken() {
        let options = OfficialAgentOptions::for_chat("hi".into(), None, None);
        for prompt in [
            system_prompt(&options, true, false, false),
            system_prompt(&options, false, false, false),
        ] {
            // A static gap alone is never a fault; user-verified wins.
            assert!(prompt.contains("401/403"), "evidence bar: {prompt}");
            assert!(prompt.contains("待验证") || prompt.contains("unverified"));
            assert!(
                prompt.contains("亲测能用") || prompt.contains("it works"),
                "user-verified outranks static gaps: {prompt}"
            );
            // Credential sources beyond the .env file, and the forbidden wording.
            assert!(prompt.contains(".env"), "credential sources: {prompt}");
            assert!(
                prompt.contains("凭据来源未确认")
                    || prompt.contains("credential source unverified"),
                "unverified wording: {prompt}"
            );
            assert!(
                prompt.contains("禁止写成「无法调用」")
                    || prompt.contains("never as \"cannot call\""),
                "forbidden phrasing: {prompt}"
            );
        }
    }

    #[test]
    fn one_computer_task_asks_again_only_for_new_words() {
        let allowed = "给张三发微信：在干嘛";
        assert!(!screen_action_outside(allowed, &json!({"app": "微信"})));
        assert!(!screen_action_outside(allowed, &json!({"app": "WeChat"})));
        assert!(!screen_action_outside(allowed, &json!({"text": "在干嘛"})));
        assert!(!screen_action_outside(
            allowed,
            &json!({"text": "在干嘛？"})
        ));
        assert!(screen_action_outside(allowed, &json!({"text": "你好吗"})));
        assert!(screen_action_outside(
            allowed,
            &json!({"app": "微信开发者工具"})
        ));
        assert!(screen_action_outside(
            "打开企业微信",
            &json!({"app": "微信"})
        ));
        assert!(screen_action_outside(
            "打开企业微信",
            &json!({"app": "WeChat"})
        ));
        assert!(!screen_action_outside(
            "打开企业微信",
            &json!({"app": "WeCom"})
        ));
        assert!(!screen_action_outside(
            "打开企业微信，再打开微信",
            &json!({"app": "微信"})
        ));
        assert!(screen_action_outside(
            "打开微信开发者工具",
            &json!({"app": "微信"})
        ));
        let mut grown = allowed.to_string();
        remember_screen_args(&mut grown, &json!({"text": "你好吗"}));
        assert!(!screen_action_outside(&grown, &json!({"text": "你好吗"})));
        let detail = screen_confirm_detail(
            allowed,
            allowed,
            &json!({"text": "你好吗"}),
            false,
            true,
            true,
        );
        assert_eq!(detail, "输入「你好吗」");
        let switched = screen_confirm_detail(
            "打开企业微信",
            "打开企业微信",
            &json!({"app": "微信"}),
            false,
            true,
            true,
        );
        assert_eq!(switched, "打开微信");
        let first =
            screen_confirm_detail(allowed, allowed, &json!({"app": "微信"}), true, false, true);
        assert_eq!(first, allowed);
    }

    #[test]
    fn screen_image_attachment_keeps_only_latest_and_strips_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let img1 = dir.path().join("s1.png");
        let img2 = dir.path().join("s2.png");
        std::fs::write(&img1, [0x89u8, b'P', b'N', b'G']).unwrap();
        std::fs::write(&img2, [0x89u8, b'P', b'N', b'G', 1]).unwrap();

        let mut messages = vec![json!({"role": "user", "content": "看微信"})];
        attach_screen_image(
            &mut messages,
            &PendingScreenImage {
                path: img1.to_string_lossy().into(),
                point_width: None,
                point_height: None,
                crop_offset: None,
                encoded: None,
            },
            true,
        );
        assert_eq!(messages.len(), 2);
        assert!(has_screen_image(&messages));

        attach_screen_image(
            &mut messages,
            &PendingScreenImage {
                path: img2.to_string_lossy().into(),
                point_width: None,
                point_height: None,
                crop_offset: None,
                encoded: None,
            },
            true,
        );
        assert_eq!(messages.len(), 2, "older screenshot must be replaced");
        assert!(messages[1]["content"][1]["image_url"]["url"]
            .as_str()
            .unwrap()
            .contains("iVBORwE="));

        // Attaching a local crop keeps the latest full screenshot intact.
        attach_screen_image(
            &mut messages,
            &PendingScreenImage {
                path: img1.to_string_lossy().into(),
                point_width: Some(300.0),
                point_height: Some(200.0),
                crop_offset: Some((120.0, 80.0)),
                encoded: None,
            },
            true,
        );
        assert_eq!(
            messages.len(),
            3,
            "local crop must preserve full screenshot"
        );
        let crop_caption = messages[2]["content"][0]["text"].as_str().unwrap();
        assert!(crop_caption.contains("(120, 80)"));

        strip_screen_images(&mut messages);
        assert_eq!(messages.len(), 1);
        assert!(!has_screen_image(&messages));
    }

    #[test]
    fn screen_image_attachment_uses_shared_encode_media_type() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.png");
        // Minimal PNG signature: encode_image keeps bytes when decode/shrink fails.
        std::fs::write(&path, [0x89u8, b'P', b'N', b'G']).unwrap();
        let mut messages = Vec::new();
        attach_screen_image(
            &mut messages,
            &PendingScreenImage {
                path: path.to_string_lossy().into(),
                point_width: None,
                point_height: None,
                crop_offset: None,
                encoded: None,
            },
            false,
        );
        assert_eq!(messages.len(), 1);
        let url = messages[0]["content"][1]["image_url"]["url"]
            .as_str()
            .unwrap();
        assert!(
            url.starts_with("data:image/png;base64,"),
            "screen shot must carry encode_image media type, got {url}"
        );
    }

    #[test]
    fn screen_image_caption_states_send_scale_for_click_points() {
        let caption = screen_image_caption(
            &PendingScreenImage {
                path: "/tmp/x.png".into(),
                point_width: Some(1440.0),
                point_height: Some(900.0),
                crop_offset: None,
                encoded: None,
            },
            1600,
            1000,
            true,
        );
        assert!(caption.contains("1600×1000"));
        assert!(caption.contains("scale="));
        assert!(caption.contains("1440×900"));
        assert!(caption.contains("@eN"));
        let scale = (click_scale_for_send(1600, 1440.0).unwrap() * 1000.0).round() / 1000.0;
        assert!(caption.contains(&scale.to_string()));
    }

    #[test]
    fn image_reject_error_is_not_any_http_400() {
        assert!(is_image_rejected_error(
            "this model does not support image input"
        ));
        assert!(is_image_rejected_error("images are not supported"));
        assert!(!is_image_rejected_error("http 400 invalid api key"));
        assert!(!is_image_rejected_error(
            "HTTP 400: tool call arguments invalid"
        ));
        assert!(!is_image_rejected_error("invalid content"));
    }

    #[test]
    fn screen_action_tools_ask_but_reads_do_not() {
        assert!(!screen_tool_needs_approval("screen_snapshot"));
        assert!(!screen_tool_needs_approval("screen_apps"));
        assert!(!screen_tool_needs_approval("screen_windows"));
        assert!(!screen_tool_needs_approval("screen_state"));
        assert!(!screen_tool_needs_approval("screen_point"));
        assert!(screen_tool_needs_approval("screen_click"));
        assert!(screen_tool_needs_approval("screen_batch"));
        assert!(screen_tool_needs_approval("screen_open"));
        assert!(screen_tool_needs_approval("screen_type"));
        assert!(screen_tool_needs_approval("screen_press"));
        assert!(screen_tool_needs_approval("screen_menu"));
    }

    #[test]
    fn screen_batch_assesses_risk_per_step_and_checks_scope() {
        let batch = json!({
            "app": "微信",
            "steps": [
                { "action": "click", "label": "输入框" },
                { "action": "type", "text": "在干嘛" },
                { "action": "press", "key": "Enter" }
            ]
        });
        let (risk, risky_args) =
            assess_computer_risk_with_context("screen_batch", &batch).expect("chat enter risk");
        assert_eq!(risk.category, RiskCategory::Send);
        assert_eq!(risky_args["key"], "Enter");

        assert!(screen_action_outside("打开微信", &batch));
        assert!(!screen_action_outside("打开微信发在干嘛", &batch));
    }

    #[test]
    fn failure_loop_detection_warns_on_repeat() {
        let mut state = LoopState::default();
        assert!(state
            .record_failure("bash", "command not on repair allowlist")
            .is_none());
        let warning = state
            .record_failure("bash", "command not on repair allowlist")
            .expect("second identical failure warns");
        assert!(warning.contains("loop detected"));
        assert!(state
            .record_failure("bash", "different error entirely")
            .is_none());
    }

    #[test]
    fn success_resets_failure_counters() {
        let mut state = LoopState::default();
        state.record_failure("bash", "boom");
        state.record_success();
        assert_eq!(state.consecutive_failures, 0);
        assert!(
            state.record_failure("bash", "boom").is_none(),
            "fresh failure starts over"
        );
    }

    #[test]
    fn consecutive_failure_limit_stops_the_loop() {
        let mut state = LoopState::default();
        for _ in 0..MAX_CONSECUTIVE_FAILURES {
            state.record_failure("bash", "boom");
        }
        assert!(state.consecutive_failures >= MAX_CONSECUTIVE_FAILURES);
    }

    #[test]
    fn overflow_detector_matches_provider_phrases() {
        assert!(is_context_overflow_error(
            "LLM HTTP 400: {\"error\":{\"code\":\"context_length_exceeded\"}}"
        ));
        assert!(is_context_overflow_error(
            "This model's maximum context length is 8192 tokens"
        ));
        assert!(!is_context_overflow_error("LLM HTTP 401: bad key"));
    }

    #[test]
    fn truncation_shrinks_only_tool_messages() {
        let mut messages = vec![
            json!({"role": "user", "content": "x".repeat(5_000)}),
            json!({"role": "tool", "tool_call_id": "t", "content": "y".repeat(5_000)}),
        ];
        truncate_tool_messages(&mut messages, 1_000);
        assert!(
            messages[0]["content"].as_str().unwrap().len() > 4_000,
            "user text untouched"
        );
        let squeezed = messages[1]["content"].as_str().unwrap();
        assert!(squeezed.chars().count() < 5_000);
        assert!(squeezed.contains("[content truncated"));
    }

    #[test]
    fn write_scope_refuses_runtime_configs_but_allows_workspace() {
        let workspace = std::env::temp_dir().join("ad-official-agent-scope-test");
        std::fs::create_dir_all(&workspace).unwrap();
        let inside = workspace.join("notes.md");
        std::fs::write(&inside, "x").unwrap();
        assert!(check_write_scope(
            RepairToolKind::SearchReplace,
            Some(&inside.to_string_lossy()),
            Some(&workspace),
            true
        )
        .is_ok());

        let outside = std::env::temp_dir().join("outside-scope.md");
        let error = check_write_scope(
            RepairToolKind::SearchReplace,
            Some(&outside.to_string_lossy()),
            Some(&workspace),
            true,
        )
        .unwrap_err();
        assert!(error.contains("修复流程") || error.contains("repair flow"));

        assert!(check_write_scope(RepairToolKind::Bash, None, Some(&workspace), true).is_ok());
        assert!(check_write_scope(
            RepairToolKind::SearchReplace,
            Some(&inside.to_string_lossy()),
            None,
            true
        )
        .is_err());
    }

    #[test]
    fn think_blocks_are_stripped_and_kept_as_reasoning() {
        let (clean, reasoning) = strip_think_blocks("<think>推理 A</think>回答正文");
        assert_eq!(clean, "回答正文");
        assert_eq!(reasoning.as_deref(), Some("推理 A"));

        let (clean, reasoning) = strip_think_blocks("<think>a</think>中<think>b</think>尾");
        assert_eq!(clean, "中尾");
        assert_eq!(reasoning.as_deref(), Some("a\n\nb"));

        // Unclosed block running to the end (truncated output budget).
        let (clean, reasoning) = strip_think_blocks("<think>只写了一半");
        assert_eq!(clean, "");
        assert_eq!(reasoning.as_deref(), Some("只写了一半"));

        let (clean, reasoning) = strip_think_blocks("没有标签");
        assert_eq!(clean, "没有标签");
        assert!(reasoning.is_none());
    }

    #[test]
    fn only_the_last_screen_step_brings_the_window_back() {
        let names = |list: &[&str]| list.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        assert!(window_is_seen_later(&names(&["screen_click"])));
        assert!(window_is_seen_later(&names(&["screen_snapshot"])));
        assert!(!window_is_seen_later(&names(&[
            "screen_state",
            "read_file"
        ])));
        assert!(!window_is_seen_later(&[]));
    }

    #[test]
    fn cancel_flag_stops_before_anything_runs() {
        let cancel = AtomicBool::new(true);
        let error = ensure_not_cancelled(&cancel).unwrap_err().to_string();
        assert!(error.starts_with("cancelled"));
    }

    #[test]
    fn chat_options_are_write_enabled_and_read_only_options_are_not() {
        let chat = OfficialAgentOptions::for_chat("hi".into(), None, None);
        assert!(!chat.read_only && chat.apply_writes);
    }
}
