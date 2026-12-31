use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use anyhow::{bail, Result};
use serde_json::{json, Value};

use agent_doctor_core::repair_types::{LlmConfig, RepairToolKind};
use agent_doctor_core::send_image::align_screen_shot_for_send;
use agent_doctor_core::usage::TokenUsage;
use agent_doctor_mcp::{LazyBrowser, SharedBrowser, DEFAULT_BROWSER_MCP_PORT};

use super::plan::{
    parse_plan_steps, planning_control_for, update_plan_tool_definition, PlanState, PlanningControl,
};
use super::prompt::system_prompt;
use super::receipt::serialize_tool_receipt;
use super::recover::{is_recoverable_write_tool, recover_truncated_arguments};
use super::scope::{check_write_scope, permission_detail};
use super::screen::{
    assess_computer_risk_with_context, attach_screen_image, has_screen_image,
    is_image_rejected_error, prepare_screen_image, remember_screen_args, screen_action_outside,
    screen_confirm_detail, screen_tool_needs_approval, strip_screen_images, window_is_seen_later,
    PendingScreenImage, ScreenTask,
};
use super::text::{head_tail, process_tool_result};
use super::{
    strip_think_blocks, OfficialAgentEvent, OfficialAgentOptions, OfficialAgentReport,
    PermissionGate,
};
use crate::llm::stream::{chat_with_tool_set_stream, LlmStreamDelta};
use crate::llm::{
    browser_tool_definitions, computer_tool_definitions, read_only_tool_definitions,
    repair_tool_definitions,
};
use crate::tools::{
    allowed_paths_for_official_agent, parse_tool_call, RepairToolExecutor,
    OFFICIAL_AGENT_RUNTIME_ID,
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

/// Consecutive failed tool calls before the loop stops and answers anyway.
pub(super) const MAX_CONSECUTIVE_FAILURES: usize = 5;
/// Repeat signature threshold that appends the loop-detected warning.
const REPEATED_FAILURE_THRESHOLD: usize = 2;
/// Context-overflow recovery: at most this many shrink-and-retry attempts.
const MAX_OVERFLOW_RETRIES: usize = 3;
/// Tool-message char budget the overflow recovery truncates down to.
const OVERFLOW_RECOVERY_BUDGET: usize = 3_000;
/// Browser flows need more rounds than file repairs (navigate → snapshot →
/// click → snapshot …), so chat turns with browser tools get this floor.
const BROWSER_AGENT_MIN_ROUNDS: usize = 16;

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

/// Failure bookkeeping: repeated
/// same-failure signatures surface a loop warning, consecutive failures stop
/// the loop.
#[derive(Default)]
pub(super) struct LoopState {
    tool_calls: usize,
    pub(super) consecutive_failures: usize,
    repeated_sig: Option<(String, String)>,
    repeated_count: usize,
}

impl LoopState {
    fn signature(tool: &str, content: &str) -> (String, String) {
        let head: String = content.chars().take(80).collect();
        (tool.to_string(), head)
    }

    pub(super) fn record_success(&mut self) {
        self.consecutive_failures = 0;
        self.repeated_sig = None;
        self.repeated_count = 0;
    }

    /// Returns the loop-detected warning to append when this failure keeps
    /// repeating.
    pub(super) fn record_failure(&mut self, tool: &str, content: &str) -> Option<&'static str> {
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

pub(super) fn is_context_overflow_error(message: &str) -> bool {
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
pub(super) fn truncate_tool_messages(messages: &mut [Value], max_chars: usize) {
    for message in messages.iter_mut() {
        if message.get("role").and_then(Value::as_str) == Some("tool") {
            if let Some(content) = message.get("content").and_then(Value::as_str) {
                let truncated = head_tail(content, max_chars);
                message["content"] = json!(truncated);
            }
        }
    }
}

/// Fences one turn for callers that measure the agent (the end-to-end eval).
/// Chat turns never set it.
pub trait TurnSandbox {
    /// Browser session for this turn, in place of the shared chat browser.
    fn browser(&self) -> Option<Arc<SharedBrowser>>;
    /// Runs before every parsed tool call. May rewrite the call; `Err` refuses
    /// it and hands that reason back to the model.
    fn admit(&mut self, tool: &str, call: &mut crate::tools::RepairToolCall) -> Result<(), String>;
    /// A ready answer for an admitted call, in place of running it.
    fn answer(&mut self, _tool: &str) -> Option<String> {
        None
    }
    /// Runs on a raw tool result before any of it, pictures included, reaches
    /// the model. `Err` replaces the result with that reason.
    fn screen_result(&mut self, _tool: &str, _output: &str) -> Result<(), String> {
        Ok(())
    }
    /// What the model is about to read for one tool call.
    fn observe(&mut self, _tool: &str, _arguments: &str, _result: &str) {}
    /// Usage of each model call, so a stopped turn still has a number.
    fn spent(&mut self, _usage: &TokenUsage) {}
}

pub fn run_official_agent_turn(
    options: &OfficialAgentOptions,
    config: &LlmConfig,
    cancel: &AtomicBool,
    on_event: impl FnMut(OfficialAgentEvent),
    gate: &mut dyn PermissionGate,
) -> Result<OfficialAgentReport> {
    run_turn(options, config, cancel, on_event, gate, None)
}

/// The same loop as [`run_official_agent_turn`], inside a caller's fence.
pub fn run_sandboxed_agent_turn(
    options: &OfficialAgentOptions,
    config: &LlmConfig,
    cancel: &AtomicBool,
    on_event: impl FnMut(OfficialAgentEvent),
    gate: &mut dyn PermissionGate,
    sandbox: &mut dyn TurnSandbox,
) -> Result<OfficialAgentReport> {
    run_turn(options, config, cancel, on_event, gate, Some(sandbox))
}

fn run_turn(
    options: &OfficialAgentOptions,
    config: &LlmConfig,
    cancel: &AtomicBool,
    mut on_event: impl FnMut(OfficialAgentEvent),
    gate: &mut dyn PermissionGate,
    mut sandbox: Option<&mut dyn TurnSandbox>,
) -> Result<OfficialAgentReport> {
    let prompt = options.prompt.trim();
    if prompt.is_empty() {
        bail!("prompt must not be empty");
    }
    ensure_not_cancelled(cancel)?;

    let zh = options.locale.as_deref() != Some("en");
    // Hands tools ride only on write-capable turns: read-only profiles stay
    // file-read-only, the thread-local gate can still hold them off for a
    // turn, and computer use additionally needs its explicit switch.
    let browser_enabled = !options.read_only
        && options.browser_tools
        && crate::browser_tools_gate::browser_tools_allowed();
    let computer_enabled = !options.read_only
        && options.computer_tools
        && crate::browser_tools_gate::browser_tools_allowed();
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
        match sandbox.as_ref() {
            Some(sandbox) => {
                if let Some(browser) = sandbox.browser() {
                    executor.set_browser(browser);
                }
            }
            None => executor.set_browser(chat_browser_session().clone()),
        }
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
        if let Some(sandbox) = sandbox.as_mut() {
            sandbox.spent(&turn.usage);
        }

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
                let denial = options
                    .read_only_denial_message
                    .as_deref()
                    .unwrap_or("read-only mode can only run read tools");
                messages.push(json!({
                    "role": "tool",
                    "tool_call_id": call.id,
                    "content": json!({ "error": denial }).to_string()
                }));
                continue;
            }

            if let Some(sandbox) = sandbox.as_mut() {
                let early = match sandbox.admit(&call.name, &mut parsed) {
                    Ok(()) => sandbox.answer(&call.name),
                    Err(refuse) => {
                        screen_step_failed |= agent_doctor_mcp::is_computer_action(&call.name);
                        Some(json!({ "error": refuse }).to_string())
                    }
                };
                if let Some(content) = early {
                    sandbox.observe(&call.name, &call.arguments, &content);
                    messages.push(json!({
                        "role": "tool",
                        "tool_call_id": call.id,
                        "content": content
                    }));
                    continue;
                }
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
            // Writes outside the caller's WriteScopePolicy are refused before
            // prompting the user. Screen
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
                    &options.write_scope,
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
            if let Some(sandbox) = sandbox.as_mut() {
                if result.success {
                    if let Err(reason) = sandbox.screen_result(&call.name, &result.masked_output) {
                        result.success = false;
                        result.masked_output.clear();
                        result.error = Some(reason);
                    }
                }
            }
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
                    if let Some(sandbox) = sandbox.as_mut() {
                        sandbox.observe(&call.name, &call.arguments, &content);
                    }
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
            if let Some(sandbox) = sandbox.as_mut() {
                sandbox.observe(&call.name, &call.arguments, &content);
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
    if let Some(sandbox) = sandbox.as_mut() {
        sandbox.spent(&turn.usage);
    }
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

pub(crate) fn ensure_not_cancelled(cancel: &AtomicBool) -> Result<()> {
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
