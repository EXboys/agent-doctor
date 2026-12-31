//! Built-in "doctor" ask backend: the official Agent Doctor agent loop,
//! running in-process (no external CLI). Backs the desktop chat when no other
//! agent runtime is installed — and stays available next to them for
//! diagnosing and repairing the ones that broke.

use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{bail, Result};

use agent_doctor_core::session_launch::resolve_session_cwd;
use agent_doctor_kernel::official_agent::{
    run_official_agent_turn, try_run_instant_command, OfficialAgentEvent, OfficialAgentOptions,
    PermissionGate,
};
use agent_doctor_kernel::official_llm_config_for;
use agent_doctor_kernel::OFFICIAL_AGENT_RUNTIME_ID;

use super::plan::{PlanStep, PlanStepState};
use super::tool_step::ToolStep;
use super::{
    next_session_id, AskBackend, PromptSessionCancel, PromptSessionControl, PromptSessionEvent,
    PromptSessionOptions, PromptSessionReport, PromptSessionStatus,
};

/// One approval may stay unanswered this long before the loop treats it as a
/// decline (the chat can also auto-approve or forward it to the phone).
const CONFIRMATION_TIMEOUT: Duration = Duration::from_secs(600);

/// Error-code prefix the desktop maps to provider-setup guidance.
pub const DOCTOR_NO_PROVIDER: &str = "doctor_no_provider";
/// The official row is missing: the built-in agent only rides the official
/// account, so this points at login, not at wiring a provider.
pub const DOCTOR_NEEDS_LOGIN: &str = "doctor_needs_login";
pub const DOCTOR_CANCELLED: &str = "doctor_cancelled";

pub struct DoctorAskBackend;

impl AskBackend for DoctorAskBackend {
    fn run(
        &self,
        options: &PromptSessionOptions,
        cancel: PromptSessionCancel,
        control: Option<PromptSessionControl>,
        on_event: &mut dyn FnMut(PromptSessionEvent),
    ) -> Result<PromptSessionReport> {
        run_doctor(options, cancel, control, on_event)
    }
}

/// Blocks the official loop on the chat permission card until the user (or the
/// auto-approve default) answers through `PromptSessionControl`. A turn cancel
/// wakes the wait within a poll tick so the run slot frees up immediately.
struct ControlGate {
    control: PromptSessionControl,
    cancel: PromptSessionCancel,
}

/// How often a pending confirmation re-checks the cancel flag.
const CONFIRM_POLL: Duration = Duration::from_millis(250);

impl PermissionGate for ControlGate {
    fn confirm(&mut self, request_id: &str, _tool: &str, _detail: &str) -> bool {
        let receiver = self.control.register_doctor_confirmation(request_id);
        let deadline = Instant::now() + CONFIRMATION_TIMEOUT;
        loop {
            if self.cancel.is_requested() {
                return false;
            }
            if Instant::now() >= deadline {
                return false;
            }
            // "No, do it this way" answers the question too.
            if self.control.has_notes() {
                self.control.forget_doctor_confirmation(request_id);
                return false;
            }
            match receiver.recv_timeout(CONFIRM_POLL) {
                Ok(allow) => return allow,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return false,
            }
        }
    }

    fn has_notes(&self) -> bool {
        self.control.has_notes()
    }

    fn take_notes(&mut self) -> Vec<String> {
        self.control.take_notes()
    }

    fn take_notes_or_close(&mut self) -> Vec<String> {
        self.control.take_notes_or_close()
    }
}

/// `buildPromptWithHistory` appends "Reply in Simplified Chinese" to the style
/// block only for Chinese turns; use it as the locale signal.
fn locale_is_zh(prompt: &str) -> bool {
    prompt.contains("Reply in Simplified Chinese")
}

/// Desktop marker between the full transcript and this sentence alone.
/// Lengths are UTF-8 bytes so a forged marker in the user's text is ignored.
const DOCTOR_MARK_PREFIX: &str = "\n[[ad-current:";

/// A built-in chat keeps its tool transcript for one quiet hour, then the
/// next sentence sends the full history again. Same hour Paseo waits before
/// releasing a runtime that owes nothing.
const DOCTOR_PARK_IDLE: Duration = Duration::from_secs(60 * 60);

struct ParkedDoctor {
    fingerprint: String,
    messages: Vec<serde_json::Value>,
    touched: Instant,
}

static DOCTOR_PARK: Mutex<Vec<(String, ParkedDoctor)>> = Mutex::new(Vec::new());

pub(super) fn doctor_thread_id(resume: Option<&str>) -> String {
    let existing = resume.unwrap_or("").trim();
    if existing.starts_with("ad-doc-") {
        return existing.to_string();
    }
    // Session counters restart with every process, but parked transcripts live
    // on disk. Give each process its own part so a new chat never reuses the
    // id of a chat from before a restart.
    static PROCESS_PART: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let process = PROCESS_PART.get_or_init(|| {
        use std::hash::{BuildHasher, Hasher};
        let random = std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish();
        format!(
            "{:x}-{:x}-{random:016x}",
            super::doctor_park::now_unix_ms(),
            std::process::id()
        )
    });
    format!("ad-doc-{}-{process}", next_session_id())
}

fn doctor_fingerprint(options: &PromptSessionOptions, cwd: &Path) -> String {
    format!(
        "{}\n{}\n{}\n{:?}\n{:?}",
        options.provider_id.as_deref().unwrap_or(""),
        options.model.as_deref().unwrap_or(""),
        cwd.display(),
        options.browser_tools_enabled,
        options.computer_use_enabled,
    )
}

/// `(full history prompt, this sentence only)`.
/// `None` for the sentence means the desktop did not split the prompt.
fn split_doctor_prompt(prompt: &str) -> (String, Option<String>) {
    let Some(start) = prompt.rfind(DOCTOR_MARK_PREFIX) else {
        return (prompt.to_string(), None);
    };
    let header_and_rest = &prompt[start + DOCTOR_MARK_PREFIX.len()..];
    let Some(end) = header_and_rest.find("]]\n") else {
        return (prompt.to_string(), None);
    };
    let mut parts = header_and_rest[..end].split(':');
    let Some(current_len) = parts.next().and_then(|value| value.parse::<usize>().ok()) else {
        return (prompt.to_string(), None);
    };
    let Some(full_len) = parts.next().and_then(|value| value.parse::<usize>().ok()) else {
        return (prompt.to_string(), None);
    };
    if parts.next().is_some() {
        return (prompt.to_string(), None);
    }
    let full = &prompt[..start];
    let current = &header_and_rest[end + 3..];
    if full.len() != full_len || current.len() != current_len {
        return (prompt.to_string(), None);
    }
    (full.to_string(), Some(current.to_string()))
}

fn load_parked(id: &str, fingerprint: &str) -> Option<Vec<serde_json::Value>> {
    let mut pool = DOCTOR_PARK.lock().unwrap_or_else(|err| err.into_inner());
    let now = Instant::now();
    pool.retain(|(_, parked)| now.saturating_duration_since(parked.touched) < DOCTOR_PARK_IDLE);
    if let Some(messages) = pool
        .iter()
        .find(|(key, parked)| key == id && parked.fingerprint == fingerprint)
        .map(|(_, parked)| parked.messages.clone())
    {
        return Some(messages);
    }
    // Same chat parked in memory under another model/provider: do not revive
    // an older disk copy either.
    if pool.iter().any(|(key, _)| key == id) {
        return None;
    }
    drop(pool);
    // Memory miss (for example after an app restart): try the disk copy.
    let messages = super::doctor_park::load(id, fingerprint)?;
    let mut pool = DOCTOR_PARK.lock().unwrap_or_else(|err| err.into_inner());
    if !pool.iter().any(|(key, _)| key == id) {
        pool.push((
            id.to_string(),
            ParkedDoctor {
                fingerprint: fingerprint.to_string(),
                messages: messages.clone(),
                touched: Instant::now(),
            },
        ));
    }
    Some(messages)
}

fn save_parked(id: &str, fingerprint: String, messages: Vec<serde_json::Value>) {
    let mut pool = DOCTOR_PARK.lock().unwrap_or_else(|err| err.into_inner());
    let parked = ParkedDoctor {
        fingerprint: fingerprint.clone(),
        messages: messages.clone(),
        touched: Instant::now(),
    };
    super::doctor_park::save(id, &fingerprint, &messages);
    let now = Instant::now();
    pool.retain(|(_, item)| now.saturating_duration_since(item.touched) < DOCTOR_PARK_IDLE);
    if let Some(slot) = pool.iter_mut().find(|(key, _)| key == id) {
        slot.1 = parked;
    } else {
        pool.push((id.to_string(), parked));
    }
}

pub(crate) fn release_all_parked() {
    let mut pool = DOCTOR_PARK.lock().unwrap_or_else(|err| err.into_inner());
    pool.clear();
    drop(pool);
    super::doctor_park::forget_all();
}

pub(crate) fn forget_parked(id: &str) {
    let mut pool = DOCTOR_PARK.lock().unwrap_or_else(|err| err.into_inner());
    pool.retain(|(key, _)| key != id);
    drop(pool);
    super::doctor_park::forget(id);
}

fn run_doctor(
    options: &PromptSessionOptions,
    cancel: PromptSessionCancel,
    control: Option<PromptSessionControl>,
    on_event: &mut dyn FnMut(PromptSessionEvent),
) -> Result<PromptSessionReport> {
    let session_id = next_session_id();
    let runtime = OFFICIAL_AGENT_RUNTIME_ID.to_string();
    let prompt = options.prompt.trim().to_string();
    if prompt.is_empty() {
        bail!("prompt must not be empty");
    }
    let cwd = resolve_session_cwd(options.cwd.as_deref(), options.workspace_name.as_deref());
    if !cwd.exists() {
        bail!("session cwd does not exist: {}", cwd.display());
    }

    on_event(PromptSessionEvent::Started {
        session_id: session_id.clone(),
        runtime: runtime.clone(),
        cwd: cwd.display().to_string(),
        command: "agent-doctor built-in".to_string(),
        client_run_id: String::new(),
    });

    let thread_id = doctor_thread_id(options.resume_thread_id.as_deref());
    let (full_prompt, current_turn) = split_doctor_prompt(&prompt);
    // Instant local commands always inspect only the latest user utterance,
    // even when `parked` is empty and the LLM path falls back to `full_prompt`.
    let instant_text = current_turn
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&full_prompt)
        .to_string();
    let fingerprint = doctor_fingerprint(options, &cwd);
    let parked = load_parked(&thread_id, &fingerprint);
    // A parked transcript already holds the earlier sentences and tool results.
    // The desktop still sends both, so a restart with an empty park uses the full text.
    let (user_prompt, prelude) = match (parked, current_turn) {
        (Some(previous), Some(current)) if !current.trim().is_empty() => (current, previous),
        _ => (full_prompt, Vec::new()),
    };

    let started = Instant::now();
    let Some(control) = control else {
        return Ok(fail_run(
            &session_id,
            &runtime,
            &cwd,
            started,
            "doctor agent has no permission control",
            on_event,
            Some(&thread_id),
        ));
    };

    let locale = if locale_is_zh(&user_prompt) || locale_is_zh(&prompt) {
        None
    } else {
        Some("en".to_string())
    };
    let zh_prompt = locale.as_deref() != Some("en");
    let mut agent_options = OfficialAgentOptions::for_chat(user_prompt, locale, Some(cwd.clone()));
    agent_options.write_scope = agent_doctor_repair::repair_chat_write_scope_policy();
    agent_options.system_extra =
        Some(agent_doctor_repair::repair_chat_system_guidance(zh_prompt).to_string());
    agent_options.prelude_messages = prelude;
    // Same switches as 设置 → 对话: each hand rides only when its switch is
    // on. CLI turns that never set the browser switch keep the previous default.
    agent_options.browser_tools = options.browser_tools_enabled != Some(false);
    agent_options.computer_tools = super::mcp_ensure::wants_computer_use(options);

    // The desktop merges a result onto the row its start opened, by step id.
    let mut open_step_id = String::new();
    let mut open_tool = String::new();
    let mut _streamed_text = false;
    let mut gate = ControlGate {
        control,
        cancel: cancel.clone(),
    };
    // Fast path for unambiguous local computer-use commands (scroll, switch tab,
    // zoom, open app, safe shortcut, repeat scroll) with zero LLM round-trip.
    let instant_result = if options.image_paths.is_empty() {
        try_run_instant_command(&instant_text, &agent_options, &cancel.handle(), |event| {
            forward_doctor_event(
                &session_id,
                event,
                &mut open_step_id,
                &mut open_tool,
                &mut _streamed_text,
                on_event,
            )
        })
    } else {
        None
    };

    let result = if let Some(instant) = instant_result {
        instant
    } else {
        // The chat's pin decides: a personal provider, the gift line, or the
        // official model line; no pin rides the gift.
        let config =
            match official_llm_config_for(options.provider_id.as_deref(), options.model.as_deref())
            {
                Ok(config) => config,
                Err(error) => {
                    let text = format!("{error:#}");
                    // Missing official row = not signed in; anything else keeps the
                    // historical provider-setup guidance.
                    let code = if text.contains("official_provider_missing") {
                        DOCTOR_NEEDS_LOGIN
                    } else {
                        DOCTOR_NO_PROVIDER
                    };
                    return Ok(fail_run(
                        &session_id,
                        &runtime,
                        &cwd,
                        started,
                        &format!("{code}: {text}"),
                        on_event,
                        Some(&thread_id),
                    ));
                }
            };
        // Every request of this turn carries the same turn id: the gateway bills
        // the monthly gift once per turn, not once per LLM round.
        let mut config = config;
        config.turn_id = Some(session_id.clone());
        super::think_level::apply_doctor_effort(&mut config, options.think_level);
        gate.control.open_notes();
        let result = run_official_agent_turn(
            &agent_options,
            &config,
            &cancel.handle(),
            |event| {
                forward_doctor_event(
                    &session_id,
                    event,
                    &mut open_step_id,
                    &mut open_tool,
                    &mut _streamed_text,
                    on_event,
                )
            },
            &mut gate,
        );
        gate.control.close_notes();
        result
    };

    let duration_ms = started.elapsed().as_millis() as u64;
    match result {
        Ok(report) => {
            if report.transcript.is_empty() {
                forget_parked(&thread_id);
            } else {
                save_parked(&thread_id, fingerprint, report.transcript);
            }
            let answer = report.answer;
            if !answer.is_empty() && !report.streamed {
                _streamed_text = true;
                on_event(PromptSessionEvent::Delta {
                    session_id: session_id.clone(),
                    text: answer.clone(),
                });
            }
            // Before Completed, like the other backends: drive_prompt folds
            // this into the report and the usage ledger bills the turn.
            if !report.usage.is_empty() {
                on_event(PromptSessionEvent::Usage {
                    session_id: session_id.clone(),
                    usage: report.usage,
                    model: Some(report.model.clone()),
                });
            }
            let summary = summarize_answer(&answer);
            on_event(PromptSessionEvent::Completed {
                session_id: session_id.clone(),
                status: PromptSessionStatus::Succeeded,
                exit_code: None,
                summary: summary.clone(),
                timeout: None,
            });
            Ok(PromptSessionReport {
                usage: if report.usage.is_empty() {
                    None
                } else {
                    Some(report.usage)
                },
                session_id,
                runtime,
                cwd: cwd.display().to_string(),
                status: PromptSessionStatus::Succeeded,
                exit_code: None,
                summary,
                log_excerpt: String::new(),
                duration_ms,
                runtime_thread_id: Some(thread_id),
            })
        }
        Err(error) => {
            let message = format!("{error:#}");
            let friendly = if message.starts_with("cancelled") {
                format!("{DOCTOR_CANCELLED}: stopped by user")
            } else {
                message.clone()
            };
            fail_run(
                &session_id,
                &runtime,
                &cwd,
                started,
                &friendly,
                on_event,
                Some(&thread_id),
            );
            Ok(PromptSessionReport {
                usage: None,
                session_id,
                runtime,
                cwd: cwd.display().to_string(),
                status: if message.starts_with("cancelled") {
                    PromptSessionStatus::Cancelled
                } else {
                    PromptSessionStatus::Failed
                },
                exit_code: None,
                summary: friendly,
                log_excerpt: message,
                duration_ms,
                runtime_thread_id: Some(thread_id),
            })
        }
    }
}

fn forward_doctor_event<F>(
    session_id: &str,
    event: OfficialAgentEvent,
    open_step_id: &mut String,
    open_tool: &mut String,
    streamed_text: &mut bool,
    on_event: &mut F,
) where
    F: FnMut(PromptSessionEvent) + ?Sized,
{
    match event {
        OfficialAgentEvent::Thinking { round } => on_event(PromptSessionEvent::Status {
            session_id: session_id.to_string(),
            phase: "thinking".to_string(),
            message: format!("第 {round} 轮…"),
        }),
        OfficialAgentEvent::Tool { id, tool, target } => {
            // The structured step alone drives the row; a text status here
            // would file a second, generic row (工具 N次 …) next to it.
            let step = doctor_step(session_id, &id, &tool, target.as_deref(), "running");
            *open_step_id = step.id.clone();
            *open_tool = tool;
            on_event(PromptSessionEvent::Tool {
                session_id: session_id.to_string(),
                step: Box::new(step),
            });
        }
        OfficialAgentEvent::Reasoning { text } => {
            // One folded row per round, interleaved with the round's tool
            // rows — the industry-standard transcript layout.
            on_event(PromptSessionEvent::Thinking {
                session_id: session_id.to_string(),
                text,
            });
        }
        OfficialAgentEvent::Delta { text } => {
            *streamed_text = true;
            on_event(PromptSessionEvent::Delta {
                session_id: session_id.to_string(),
                text,
            });
        }
        OfficialAgentEvent::ToolResult { id, success, .. } => {
            if open_step_id.is_empty() {
                return;
            }
            // The same step id as the start: the desktop folds the outcome
            // onto the existing row instead of filing a second, bare one.
            let status = if success { "done" } else { "failed" };
            let mut step = doctor_step(session_id, &id, open_tool, None, status);
            step.id = open_step_id.clone();
            on_event(PromptSessionEvent::Tool {
                session_id: session_id.to_string(),
                step: Box::new(step),
            });
        }
        OfficialAgentEvent::Plan { steps } => {
            on_event(PromptSessionEvent::Plan {
                session_id: session_id.to_string(),
                items: steps
                    .into_iter()
                    .map(|step| PlanStep {
                        text: step.title,
                        state: if step.completed {
                            PlanStepState::Done
                        } else {
                            PlanStepState::Pending
                        },
                    })
                    .collect(),
            });
        }
        OfficialAgentEvent::Confirmation {
            request_id,
            tool,
            detail,
        } => {
            on_event(PromptSessionEvent::PermissionRequest {
                session_id: session_id.to_string(),
                request_id,
                tool_name: format!("doctor·{tool}"),
                detail,
                input_json: String::new(),
                input_mode: "choice".to_string(),
                suggestions_json: None,
            });
        }
        OfficialAgentEvent::ConfirmationDropped { request_id } => {
            on_event(PromptSessionEvent::PermissionResolved {
                session_id: session_id.to_string(),
                request_id,
                allowed: false,
            });
        }
    }
}

fn doctor_step(
    session_id: &str,
    call_id: &str,
    tool: &str,
    target: Option<&str>,
    status: &str,
) -> ToolStep {
    // Browser and screen tools render through the desktop's name-based alias
    // table (打开网页 / 看屏幕 …), which reads the target from `command`, not `path`.
    // The rest map to the desktop's native kinds so the collapsed trail reads
    // 查阅了哪些文件 / 搜索了几次 instead of a generic 其他 N 项.
    let (kind, command, path, query) = if tool == "bash" {
        (
            "terminal",
            target.unwrap_or_default().to_string(),
            String::new(),
            String::new(),
        )
    } else if tool.starts_with("browser_") || tool.starts_with("screen_") {
        (
            "other",
            target.unwrap_or_default().to_string(),
            String::new(),
            String::new(),
        )
    } else {
        let kind = match tool {
            "read_file" | "list_dir" => "read",
            "grep_files" => "search",
            "write_file" => "write",
            "edit_file" | "search_replace" | "patch_config" => "edit",
            _ => "other",
        };
        // The desktop reads a search target from `query`, a file target from `path`.
        let labeled = target.unwrap_or_default().to_string();
        let query = if kind == "search" {
            labeled.clone()
        } else {
            String::new()
        };
        let path = if kind == "search" {
            String::new()
        } else {
            labeled
        };
        (kind, String::new(), path, query)
    };
    ToolStep {
        id: format!("{session_id}-doctor-{call_id}"),
        kind: kind.to_string(),
        name: tool.to_string(),
        status: status.to_string(),
        title: String::new(),
        path,
        command,
        query,
        line_start: None,
        line_end: None,
        additions: 0,
        deletions: 0,
        added_lines: Vec::new(),
        deleted_lines: Vec::new(),
        output: String::new(),
        exit_code: None,
    }
}

/// Emit the failure pair (turn error + completed) other backends send, so the
/// chat shows plain guidance instead of a hanging spinner.
fn fail_run(
    session_id: &str,
    _runtime: &str,
    _cwd: &std::path::Path,
    started: Instant,
    message: &str,
    on_event: &mut dyn FnMut(PromptSessionEvent),
    thread_id: Option<&str>,
) -> PromptSessionReport {
    on_event(PromptSessionEvent::TurnError {
        session_id: session_id.to_string(),
        message: message.to_string(),
        // An HTTP body is the log. The desktop writes the sentence from it.
        plain: !message_is_provider_dump(message),
    });
    on_event(PromptSessionEvent::Completed {
        session_id: session_id.to_string(),
        status: PromptSessionStatus::Failed,
        exit_code: None,
        summary: message.to_string(),
        timeout: None,
    });
    PromptSessionReport {
        usage: None,
        session_id: session_id.to_string(),
        runtime: OFFICIAL_AGENT_RUNTIME_ID.to_string(),
        cwd: String::new(),
        status: PromptSessionStatus::Failed,
        exit_code: None,
        summary: message.to_string(),
        log_excerpt: String::new(),
        duration_ms: started.elapsed().as_millis() as u64,
        runtime_thread_id: thread_id.map(str::to_string),
    }
}

/// `LLM HTTP 401: {...}` is the provider's body. A login marker is a sentence.
fn message_is_provider_dump(message: &str) -> bool {
    let lower = message.trim().to_ascii_lowercase();
    let rest = lower.strip_prefix("llm ").unwrap_or(lower.as_str());
    let Some(after) = rest.strip_prefix("http ") else {
        return false;
    };
    after
        .split(|ch: char| !ch.is_ascii_digit())
        .next()
        .is_some_and(|part| part.len() == 3 && (part.starts_with('4') || part.starts_with('5')))
}

fn summarize_answer(answer: &str) -> String {
    let mut summary: String = answer.chars().take(400).collect();
    if summary.chars().count() < answer.chars().count() {
        summary.push('…');
    }
    summary
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_http_body_is_not_shown_as_the_sentence() {
        let mut events = Vec::new();
        let _ = fail_run(
            "ps-1",
            "doctor",
            std::path::Path::new("/tmp"),
            Instant::now(),
            r#"LLM HTTP 401 Unauthorized: {"error":{"message":"Authentication Fails, Your api key: ****e2e8 is invalid"}}"#,
            &mut |event| events.push(event),
            None,
        );
        assert!(matches!(
            &events[0],
            PromptSessionEvent::TurnError { plain: false, .. }
        ));
    }

    #[test]
    fn a_login_marker_stays_the_sentence() {
        let mut events = Vec::new();
        let _ = fail_run(
            "ps-1",
            "doctor",
            std::path::Path::new("/tmp"),
            Instant::now(),
            "doctor_needs_login: official account is not signed in",
            &mut |event| events.push(event),
            None,
        );
        assert!(matches!(
            &events[0],
            PromptSessionEvent::TurnError { plain: true, .. }
        ));
    }

    #[test]
    fn locale_signal_comes_from_the_chat_style_block() {
        assert!(locale_is_zh(
            "Response style: … Reply in Simplified Chinese."
        ));
        assert!(!locale_is_zh("Response style: answer the user directly."));
    }

    #[test]
    fn summarize_keeps_answer_short() {
        let long = "x".repeat(1_000);
        let summary = summarize_answer(&long);
        assert!(summary.chars().count() <= 401);
        assert!(summary.ends_with('…'));
        assert_eq!(summarize_answer("short"), "short");
    }

    #[test]
    fn doctor_steps_carry_desktop_kinds() {
        let read = doctor_step(
            "s",
            "call-1",
            "read_file",
            Some("/a/config.toml"),
            "running",
        );
        assert_eq!(read.kind, "read");
        assert_eq!(read.path, "/a/config.toml");
        assert!(read.query.is_empty());

        let grep = doctor_step("s", "call-2", "grep_files", Some("mcp"), "running");
        assert_eq!(grep.kind, "search");
        assert_eq!(grep.query, "mcp");
        assert!(grep.path.is_empty());

        let edit = doctor_step(
            "s",
            "call-3",
            "patch_config",
            Some("/a/settings.json"),
            "running",
        );
        assert_eq!(edit.kind, "edit");

        let bash = doctor_step("s", "call-4", "bash", Some("claude --version"), "running");
        assert_eq!(bash.kind, "terminal");
        assert_eq!(bash.command, "claude --version");

        let browser = doctor_step(
            "s",
            "call-5",
            "browser_navigate",
            Some("https://x"),
            "running",
        );
        assert_eq!(browser.kind, "other");
        assert_eq!(browser.command, "https://x");
    }

    #[test]
    fn split_keeps_this_sentence_when_the_byte_lengths_match() {
        let full = "对话到这里";
        let current = "继续";
        let prompt = format!(
            "{full}\n[[ad-current:{}:{}]]\n{current}",
            current.len(),
            full.len()
        );
        let (history, turn) = split_doctor_prompt(&prompt);
        assert_eq!(history, full);
        assert_eq!(turn.as_deref(), Some(current));
    }

    #[test]
    fn split_ignores_a_marker_whose_lengths_do_not_match() {
        let prompt = "用户写了 [[ad-current:1:1]]\n后面";
        let (history, turn) = split_doctor_prompt(prompt);
        assert_eq!(history, prompt);
        assert!(turn.is_none());
    }

    #[test]
    fn parked_transcript_is_reused_only_for_the_same_chat_and_model() {
        let id = "ad-doc-test-park";
        forget_parked(id);
        let messages = vec![serde_json::json!({"role": "user", "content": "hi"})];
        save_parked(id, "model-a".into(), messages.clone());
        assert_eq!(load_parked(id, "model-a"), Some(messages));
        assert!(load_parked(id, "model-b").is_none());
        forget_parked(id);
        assert!(load_parked(id, "model-a").is_none());
    }
}
