//! Hermes ask backend (`hermes chat -q --format stream-json` + optional `--resume` / `--yolo`).
//!
//! `stream-json` (implies quiet) emits JSONL on stdout: `system` / `text` / `tool_use` /
//! `tool_result` / `result`. Ask maps those into live Status + Delta events so the UI is not
//! stuck on “waiting for the model” during long tool loops. `session_id:` stays on stderr.

use std::collections::HashMap;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};

use super::backend::AskBackend;
use super::control::PromptSessionControl;
use super::plan::{tool_carries_plan, PlanBoard};
use super::resume::resolve_runtime_thread_id;
use super::tool_step::{tool_result_text, tool_step, tool_step_result};
use super::util::{
    combine_output, command_from_cli, format_tool_status, summarize, tool_activity_detail,
    tool_chip, turn_error, ToolWatch,
};
use super::{
    next_session_id, PromptSessionCancel, PromptSessionEvent, PromptSessionOptions,
    PromptSessionReport, PromptSessionStatus, MAX_TIMEOUT_SEC, MIN_TIMEOUT_SEC,
};
use agent_doctor_core::session_env::{
    apply_hermes_env, apply_overlay_env, format_command_display, prepare_hermes_home,
};
use agent_doctor_core::session_launch::resolve_session_cwd;

/// Shown instead of Hermes's usage dump when the installed copy is too old to chat.
const HERMES_TOO_OLD: &str =
    "这台电脑上的 Hermes 太旧，这里还用不了。点「更新」，换成这个软件能用的版本。";

/// Shown between the refused turn and the retried one.
const HERMES_GATEWAY_RESTARTING: &str =
    "Hermes 的常驻网关还没接上这个会话的配置（多半是网关启动得比它早）。正在重启 Hermes 网关，然后自动再试一次。";

/// New Hermes one-shot turns attach to the resident host gateway before any
/// model call. A gateway that booted before this workspace profile existed
/// counted "only one profile", went standalone, and refuses the profile with
/// "profile parked" until it restarts. Matched loosely on purpose: hermes
/// moves this wording between releases.
fn gateway_park_refusal(text: &str) -> bool {
    let lowered = text.to_ascii_lowercase();
    lowered.contains("gateway inaccessible")
        || lowered.contains("profile parked")
        || lowered.contains("only one profile exists")
}

/// Best-effort `hermes gateway restart` on the default home. The verb covers
/// both topologies: it SIGTERMs a resident daemon (argv scan, no service
/// needed) and restarts the installed service when there is one. HERMES_HOME
/// is dropped afterwards so the verb targets the host gateway, not the
/// workspace profile — the stale verdict lives in the default home's
/// gateway_state.json, and a fresh boot re-counts the profiles that exist now.
fn restart_hermes_gateway(overlay: &HashMap<String, String>) -> bool {
    let bin = std::env::var("AGENT_DOCTOR_HERMES_BIN").unwrap_or_else(|_| "hermes".into());
    let mut cmd = command_from_cli(&bin);
    cmd.arg("gateway")
        .arg("restart")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    apply_overlay_env(&mut cmd, overlay);
    cmd.env_remove("HERMES_HOME");
    let Ok(mut child) = cmd.spawn() else {
        return false;
    };
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return true,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
            Ok(None) => thread::sleep(Duration::from_millis(100)),
            Err(_) => return false,
        }
    }
}

pub struct HermesAskBackend;

impl AskBackend for HermesAskBackend {
    fn run(
        &self,
        options: &PromptSessionOptions,
        cancel: PromptSessionCancel,
        _control: Option<PromptSessionControl>,
        on_event: &mut dyn FnMut(PromptSessionEvent),
    ) -> Result<PromptSessionReport> {
        run_hermes(options, cancel, on_event)
    }
}

fn run_hermes(
    options: &PromptSessionOptions,
    cancel: PromptSessionCancel,
    on_event: &mut dyn FnMut(PromptSessionEvent),
) -> Result<PromptSessionReport> {
    let session_id = next_session_id();
    let runtime = "hermes".to_string();

    let prompt = options.prompt.trim();
    if prompt.is_empty() {
        bail!("prompt must not be empty");
    }

    let cwd = resolve_session_cwd(options.cwd.as_deref(), options.workspace_name.as_deref());
    if !cwd.exists() {
        bail!("session cwd does not exist: {}", cwd.display());
    }

    let timeout_sec = options.timeout_sec.clamp(MIN_TIMEOUT_SEC, MAX_TIMEOUT_SEC);
    let resume_session_id = options
        .resume_thread_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let yolo = options.dangerously_skip_permissions || options.full_auto;

    let overlay = super::collect_overlay_env_for_options(options);
    let hands =
        super::mcp_ensure::wire_hands("hermes", options, &cwd, &overlay, |phase, message| {
            on_event(PromptSessionEvent::Status {
                session_id: session_id.clone(),
                phase: phase.into(),
                message,
            })
        });
    let prompt_text = hands.prompt(prompt);

    let mut cmd = build_hermes_command(&prompt_text, &cwd, resume_session_id, yolo, &overlay)?;
    let effort = super::think_level::hermes_effort(options, &overlay);
    if let Some(effort) = &effort {
        cmd.arg("--reasoning").arg(effort);
    }
    let command_display = format_command_display(&cmd);

    on_event(PromptSessionEvent::Started {
        session_id: session_id.clone(),
        runtime: runtime.clone(),
        cwd: cwd.display().to_string(),
        command: command_display,
        client_run_id: String::new(),
    });

    let started = Instant::now();
    let mut child = cmd.spawn().context("failed to spawn hermes")?;

    let display_text = Arc::new(Mutex::new(String::new()));
    let display_for_cb = Arc::clone(&display_text);
    let mut emit = |event: PromptSessionEvent| {
        if let PromptSessionEvent::Delta { text, .. } = &event {
            if let Ok(mut guard) = display_for_cb.lock() {
                guard.push_str(text);
            }
        }
        on_event(event);
    };

    let mut result = super::pump::pump_oneshot(
        &session_id,
        &mut child,
        timeout_sec,
        cancel.handle(),
        "failed waiting for hermes ask",
        &mut HermesPump::default(),
        &mut emit,
    );

    // The gateway-park refusal kills the turn at the attach (~100 ms, nothing
    // streamed). Restart the host gateway once and run this same session
    // again — never a loop: whatever the retry returns is what gets reported.
    if let Ok((PromptSessionStatus::Failed, _, ref stdout, ref stderr, _)) = result {
        if !cancel.is_requested() && gateway_park_refusal(&combine_output(stdout, stderr)) {
            emit(PromptSessionEvent::Status {
                session_id: session_id.clone(),
                phase: "setup".into(),
                message: HERMES_GATEWAY_RESTARTING.into(),
            });
            restart_hermes_gateway(&overlay);
            if let Ok(mut guard) = display_text.lock() {
                guard.clear();
            }
            let _ = child.kill();
            let _ = child.wait();
            let mut retry_cmd =
                build_hermes_command(&prompt_text, &cwd, resume_session_id, yolo, &overlay)?;
            if let Some(effort) = &effort {
                retry_cmd.arg("--reasoning").arg(effort);
            }
            child = retry_cmd.spawn().context("failed to spawn hermes")?;
            result = super::pump::pump_oneshot(
                &session_id,
                &mut child,
                timeout_sec,
                cancel.handle(),
                "failed waiting for hermes ask",
                &mut HermesPump::default(),
                &mut emit,
            );
        }
    }

    let duration_ms = started.elapsed().as_millis() as u64;
    let report = match result {
        Ok((status, exit_code, stdout, stderr, timeout)) => {
            let failed = status != PromptSessionStatus::Succeeded;
            let stream = extract_hermes_stream_final(&stdout);
            let reply = if stream.saw_json {
                stream.text.unwrap_or_default()
            } else if !failed {
                extract_hermes_reply(&stdout)
            } else {
                String::new()
            };
            let extracted = stream
                .session_id
                .or_else(|| extract_hermes_session_id(&stderr))
                .or_else(|| extract_hermes_session_id(&stdout))
                .or_else(|| extract_hermes_session_id(&combine_output(&stdout, &stderr)));
            let runtime_thread_id =
                resolve_runtime_thread_id(&status, extracted, resume_session_id, false);

            let error = if failed && hermes_rejected_stream_format(&stderr, &stdout) {
                Some((HERMES_TOO_OLD.to_string(), true))
            } else if failed {
                stream
                    .error
                    .or_else(|| extract_hermes_error_text(&stderr))
                    .or_else(|| {
                        (!stream.saw_json)
                            .then(|| extract_hermes_reply(&stdout))
                            .filter(|text| !text.trim().is_empty())
                    })
                    .map(|text| (text, false))
            } else {
                None
            };
            let combined = match &error {
                Some((text, _)) => text.clone(),
                None if !reply.trim().is_empty() => reply.clone(),
                None if failed => combine_output(&stdout, &stderr),
                None => String::new(),
            };

            let display = display_text.lock().map(|g| g.clone()).unwrap_or_default();
            // Live `text` deltas already filled the bubble — only fall back when nothing streamed.
            if error.is_none() && display.trim().is_empty() && !reply.trim().is_empty() {
                emit(PromptSessionEvent::Delta {
                    session_id: session_id.clone(),
                    text: reply.clone(),
                });
            }
            if let Some((message, plain)) = error {
                emit(PromptSessionEvent::TurnError {
                    session_id: session_id.clone(),
                    message,
                    plain,
                });
            }

            let summary = summarize(&combined, &status, &runtime);
            emit(PromptSessionEvent::Completed {
                session_id: session_id.clone(),
                status: status.clone(),
                exit_code,
                summary: summary.clone(),
                timeout,
            });
            PromptSessionReport {
                usage: None,
                session_id,
                runtime,
                cwd: cwd.display().to_string(),
                status,
                exit_code,
                summary: summary.clone(),
                log_excerpt: combined,
                duration_ms,
                runtime_thread_id,
            }
        }
        Err(err) => {
            let _ = child.kill();
            let _ = child.wait();
            let summary = format!("{err:#}");
            emit(turn_error(&session_id, &summary));
            emit(PromptSessionEvent::Completed {
                session_id: session_id.clone(),
                status: PromptSessionStatus::Failed,
                exit_code: None,
                summary: summary.clone(),
                timeout: None,
            });
            PromptSessionReport {
                usage: None,
                session_id,
                runtime,
                cwd: cwd.display().to_string(),
                status: PromptSessionStatus::Failed,
                exit_code: None,
                summary: summary.clone(),
                log_excerpt: summary,
                duration_ms,
                runtime_thread_id: resolve_runtime_thread_id(
                    &PromptSessionStatus::Failed,
                    None,
                    resume_session_id,
                    false,
                ),
            }
        }
    };
    Ok(report)
}

/// The installed Hermes predates `--format stream-json` and printed its usage instead.
/// The version number cannot decide this: git installs between tags already have the flag.
fn hermes_rejected_stream_format(stderr: &str, stdout: &str) -> bool {
    [stderr, stdout].iter().any(|text| {
        text.lines()
            .any(|line| line.contains("unrecognized arguments") && line.contains("--format"))
    })
}

fn build_hermes_command(
    prompt: &str,
    cwd: &Path,
    resume_session_id: Option<&str>,
    yolo: bool,
    overlay: &std::collections::HashMap<String, String>,
) -> Result<Command> {
    prepare_hermes_home(overlay);
    let bin = std::env::var("AGENT_DOCTOR_HERMES_BIN").unwrap_or_else(|_| "hermes".into());
    let mut cmd = command_from_cli(&bin);
    // stream-json implies quiet and yields live text/tool events (not a blank “waiting” spinner).
    cmd.arg("chat")
        .arg("-q")
        .arg(prompt)
        .arg("--format")
        .arg("stream-json")
        .current_dir(cwd)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(Stdio::null());
    if let Some(sid) = resume_session_id {
        cmd.arg("-r").arg(sid);
    }
    if yolo {
        cmd.arg("--yolo");
    }
    apply_overlay_env(&mut cmd, overlay);
    apply_hermes_env(&mut cmd, overlay);
    Ok(cmd)
}

/// Hermes's half of the shared pump: stream-json stdout becomes live
/// deltas and tool chips, its own banner/diagnostic stderr lines stay hidden.
#[derive(Default)]
struct HermesPump {
    plan_board: PlanBoard,
    tools: ToolWatch,
}

impl super::pump::OneShotHandler for HermesPump {
    fn on_stdout(
        &mut self,
        session_id: &str,
        line: &str,
        on_event: &mut dyn FnMut(PromptSessionEvent),
    ) {
        observe_hermes_tools(line, &mut self.tools);
        handle_hermes_stream_line(session_id, line, &mut self.plan_board, on_event);
    }

    fn hides_stderr(&mut self, line: &str) -> bool {
        is_hermes_stderr_noise(line)
    }

    fn tool_running(&self) -> bool {
        self.tools.running()
    }

    fn stall_guard(&self) -> bool {
        true
    }

    fn timeout_label(&self) -> String {
        self.tools.last_label().to_string()
    }
}

fn observe_hermes_tools(line: &str, tools: &mut ToolWatch) {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(line.trim()) else {
        return;
    };
    let id = |key: &str| value.get(key).and_then(|v| v.as_str()).unwrap_or("");
    match value.get("type").and_then(|v| v.as_str()) {
        Some("tool_use" | "tool_call") => {
            tools.start(id("id"));
            let name = value
                .get("name")
                .or_else(|| value.get("tool"))
                .and_then(|v| v.as_str())
                .unwrap_or("tool");
            let detail = value
                .get("input")
                .or_else(|| value.get("arguments"))
                .or_else(|| value.get("args"))
                .map(|input| tool_activity_detail(name, input))
                .unwrap_or_default();
            tools.remember(&tool_chip(hermes_tool_label(name), &detail));
        }
        Some("tool_result") => {
            let tool_id = id("tool_use_id");
            tools.finish(if tool_id.is_empty() {
                id("id")
            } else {
                tool_id
            });
        }
        Some("result") => tools.clear(),
        _ => {}
    }
}

#[derive(Default)]
struct HermesStreamFinal {
    saw_json: bool,
    text: Option<String>,
    session_id: Option<String>,
    error: Option<String>,
}

/// Map one Hermes `stream-json` stdout line into Ask events (live text + tool chips).
fn handle_hermes_stream_line(
    session_id: &str,
    line: &str,
    plan_board: &mut PlanBoard,
    on_event: &mut dyn FnMut(PromptSessionEvent),
) {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return;
    }
    let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed) else {
        // Legacy plain-text quiet mode (or a non-JSON banner) — ignore live; final extract handles it.
        return;
    };
    let Some(ty) = value.get("type").and_then(|v| v.as_str()) else {
        return;
    };
    match ty {
        "system" => {
            on_event(PromptSessionEvent::Status {
                session_id: session_id.to_string(),
                phase: "thinking".into(),
                message: "正在准备…".into(),
            });
        }
        "text" | "delta" | "assistant" | "message" => {
            if let Some(text) = hermes_text(&value) {
                on_event(PromptSessionEvent::Delta {
                    session_id: session_id.to_string(),
                    text,
                });
            }
        }
        "tool_use" | "tool_call" => {
            let name = value
                .get("name")
                .or_else(|| value.get("tool"))
                .and_then(|v| v.as_str())
                .unwrap_or("tool")
                .trim();
            let tool_use_id = value.get("id").and_then(|v| v.as_str()).unwrap_or("");
            let input = value
                .get("input")
                .or_else(|| value.get("arguments"))
                .or_else(|| value.get("args"))
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            if let Some(items) = plan_board.observe_tool(name, tool_use_id, &input) {
                on_event(PromptSessionEvent::Plan {
                    session_id: session_id.to_string(),
                    items,
                });
            } else if !tool_carries_plan(name) {
                let label = hermes_tool_label(name);
                let detail = tool_activity_detail(name, &input);
                on_event(PromptSessionEvent::Status {
                    session_id: session_id.to_string(),
                    phase: "tool".into(),
                    message: format_tool_status(label, &detail),
                });
                if !tool_use_id.is_empty() {
                    on_event(PromptSessionEvent::Tool {
                        session_id: session_id.to_string(),
                        step: Box::new(tool_step(tool_use_id, name, &input)),
                    });
                }
            }
        }
        "tool_result" => {
            let id = value
                .get("tool_use_id")
                .or_else(|| value.get("id"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if !id.is_empty() {
                let output = ["content", "output", "result"]
                    .iter()
                    .find_map(|key| value.get(*key))
                    .map(tool_result_text)
                    .unwrap_or_default();
                let failed = value
                    .get("is_error")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                on_event(PromptSessionEvent::Tool {
                    session_id: session_id.to_string(),
                    step: Box::new(tool_step_result(id, &output, failed)),
                });
            }
        }
        "result" => {
            // Final text is read after the process exits via `extract_hermes_stream_final`.
            if let Some(usage) = agent_doctor_core::usage::find_usage(&value) {
                on_event(PromptSessionEvent::Usage {
                    session_id: session_id.to_string(),
                    usage,
                    model: value
                        .get("model")
                        .and_then(|v| v.as_str())
                        .map(str::to_string),
                });
            }
        }
        _ => {}
    }
}

fn hermes_text(value: &serde_json::Value) -> Option<String> {
    ["text", "delta", "content", "message"]
        .iter()
        .find_map(|key| value.get(*key).and_then(|v| v.as_str()))
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

fn hermes_session_id(value: &serde_json::Value) -> Option<String> {
    value
        .get("session_id")
        .or_else(|| value.get("sessionId"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

fn hermes_tool_label(name: &str) -> &str {
    match name {
        "terminal" | "bash" | "shell" => "终端",
        "execute_code" | "code_execution" | "code_execution_tool" => "运行代码",
        "web_search" | "search" => "搜索",
        "browser" | "browser_navigate" => "浏览器",
        "read_file" | "read" => "读文件",
        "write_file" | "write" | "edit_file" | "edit" => "改文件",
        other => other,
    }
}

/// Pull final reply + session id from stream-json stdout (prefers `result.text`, else joined `text`).
fn extract_hermes_stream_final(stdout: &str) -> HermesStreamFinal {
    let mut acc = String::new();
    let mut out = HermesStreamFinal::default();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            continue;
        };
        let Some(ty) = value.get("type").and_then(|v| v.as_str()) else {
            continue;
        };
        out.saw_json = true;
        match ty {
            "system" => {
                if out.session_id.is_none() {
                    out.session_id = hermes_session_id(&value);
                }
            }
            "text" | "delta" | "assistant" | "message" => {
                if let Some(text) = hermes_text(&value) {
                    acc.push_str(&text);
                }
            }
            "result" => {
                if let Some(sid) = hermes_session_id(&value) {
                    out.session_id = Some(sid);
                }
                let exit_failed = value
                    .get("exit_code")
                    .and_then(|v| v.as_i64())
                    .is_some_and(|code| code != 0)
                    || value
                        .get("is_error")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                if let Some(err) = value.get("error").and_then(|v| v.as_str()) {
                    if !err.trim().is_empty() {
                        out.error = Some(err.to_string());
                    }
                }
                if let Some(text) = hermes_text(&value) {
                    if !text.trim().is_empty() {
                        if exit_failed {
                            // On non-zero exit, Hermes puts its abnormal-exit explainer in
                            // `result.text` (appended after any partial fragment). Never emit
                            // that as an assistant reply; keep it for the collapsed run log.
                            let trailing = if !acc.is_empty() && text.starts_with(&acc) {
                                text[acc.len()..].trim()
                            } else {
                                text.trim()
                            };
                            if out.error.is_none() && !trailing.is_empty() {
                                out.error = Some(trailing.to_string());
                            }
                        } else {
                            out.text = Some(text);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if out.text.is_none() && !acc.trim().is_empty() {
        out.text = Some(acc);
    }
    out
}

fn extract_hermes_session_id(text: &str) -> Option<String> {
    for line in text.lines() {
        let trimmed = line.trim();
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed) {
            if let Some(sid) = value
                .get("session_id")
                .or_else(|| value.get("sessionId"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                return Some(sid.to_string());
            }
        }
        if let Some((key, rest)) = trimmed.split_once(':') {
            let key = key.trim().to_ascii_lowercase().replace(' ', "_");
            if matches!(key.as_str(), "session" | "session_id") {
                let id = rest
                    .trim()
                    .trim_matches(|c: char| c == '`' || c == '"' || c == '\'')
                    .trim();
                // Ignore "Session:        <id>" metadata rows that include trailing labels.
                let id = id.split_whitespace().next().unwrap_or(id);
                if !id.is_empty()
                    && !id.eq_ignore_ascii_case("with")
                    && id.chars().any(|c| c.is_ascii_alphanumeric())
                {
                    return Some(id.to_string());
                }
            }
        }
    }
    None
}

fn extract_hermes_reply(stdout: &str) -> String {
    if let Some(boxed) = extract_hermes_box_reply(stdout) {
        return boxed;
    }
    let mut kept: Vec<&str> = Vec::new();
    for line in stdout.lines() {
        if is_hermes_cli_chrome(line) {
            continue;
        }
        kept.push(line);
    }
    // Trim leading/trailing blank lines only. Keep the indent of the reply.
    while kept.first().is_some_and(|l| l.trim().is_empty()) {
        kept.remove(0);
    }
    while kept.last().is_some_and(|l| l.trim().is_empty()) {
        kept.pop();
    }
    kept.join("\n")
}

fn extract_hermes_box_reply(text: &str) -> Option<String> {
    let mut inside = false;
    let mut parts: Vec<String> = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with('╭') || trimmed.starts_with("+--") {
            inside = true;
            continue;
        }
        if inside && (trimmed.starts_with('╰') || trimmed.starts_with("+--")) {
            break;
        }
        if inside {
            let content = if let Some(rest) = trimmed.strip_prefix('│') {
                // The box draws one padding space after the border. Anything
                // past that is the reply, including code indent.
                rest.strip_prefix(' ').unwrap_or(rest).trim_end()
            } else {
                line.trim_end()
            };
            parts.push(content.to_string());
        }
    }
    while parts.first().is_some_and(|line| line.trim().is_empty()) {
        parts.remove(0);
    }
    while parts.last().is_some_and(|line| line.trim().is_empty()) {
        parts.pop();
    }
    let joined = parts.join("\n");
    if joined.trim().is_empty() {
        None
    } else {
        Some(joined)
    }
}

fn extract_hermes_error_text(stderr: &str) -> Option<String> {
    let mut lines: Vec<&str> = Vec::new();
    for line in stderr.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || is_hermes_stderr_noise(line) {
            continue;
        }
        if trimmed.starts_with("Error:")
            || trimmed.starts_with("❌")
            || trimmed.contains("HTTP 401")
            || trimmed.contains("AuthenticationError")
            || trimmed.contains("API call failed")
        {
            lines.push(trimmed);
        }
    }
    if lines.is_empty() {
        None
    } else {
        Some(lines.join("\n"))
    }
}

fn is_hermes_cli_chrome(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return false;
    }
    trimmed.starts_with("Query:")
        || trimmed.starts_with("Initializing agent")
        || trimmed.starts_with("Resume this session")
        || trimmed.starts_with("hermes --resume")
        || trimmed.starts_with("hermes chat")
        || trimmed.starts_with("Session:")
        || trimmed.starts_with("Duration:")
        || trimmed.starts_with("Messages:")
        || trimmed.starts_with("↻")
        || trimmed.starts_with("⚠")
        || trimmed.starts_with("⚠️")
        || trimmed.starts_with("🔌")
        || trimmed.starts_with("🌐")
        || trimmed.starts_with("📝")
        || trimmed.starts_with("📋")
        || trimmed.starts_with("💡")
        || trimmed.starts_with("─ ⚕ Hermes")
        || (trimmed.contains('─') && trimmed.chars().filter(|c| *c == '─').count() >= 8)
        || trimmed.starts_with('╭')
        || trimmed.starts_with('╰')
        || trimmed.starts_with('│')
}

fn is_hermes_stderr_noise(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return true;
    }
    if trimmed.to_ascii_lowercase().starts_with("session_id:") {
        return true;
    }
    let mut body = trimmed;
    for prefix in ["↻", "⚠", "⚠️"] {
        if let Some(rest) = body.strip_prefix(prefix) {
            body = rest.trim();
        }
    }
    let lower = body.to_ascii_lowercase();
    if lower.contains("resumed session") || lower.starts_with("resume this session") {
        return true;
    }
    // Embedded-agent diagnostics. A dropped connection is retried; the reply
    // still arrives. These lines are not something to show in the chat.
    if lower.starts_with("[agent/embedded]")
        || lower.contains("preserved orphaned user message")
        || lower.contains("network connection was interrupted")
        || lower.contains("transient same-model retry")
    {
        return true;
    }
    if trimmed.starts_with("⚠") || trimmed.starts_with("⚠️") {
        // Auxiliary / compression notices are not actionable Ask errors.
        if trimmed.contains("auxiliary") || trimmed.contains("OPENROUTER") {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::prompt_session::util::TEST_ENV_LOCK;
    use std::fs;
    #[cfg(unix)]
    use std::path::PathBuf;
    #[cfg(unix)]
    use std::sync::Mutex as StdMutex;
    use tempfile::tempdir;

    #[cfg(unix)]
    fn write_fake_bin(dir: &Path, name: &str, script: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        fs::write(&path, script).expect("write fake bin");
        let mut perms = fs::metadata(&path).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&path, perms).unwrap();
        path
    }

    #[test]
    fn hides_embedded_agent_diagnostics_from_ask() {
        assert!(is_hermes_stderr_noise(
            "[agent/embedded] embedded run agent end: runId=1 isError=true model=deepseek-v4-flash provider=personal error=LLM request failed: network connection was interrupted. rawError=Connection error."
        ));
        assert!(is_hermes_stderr_noise(
            "[agent/embedded] transient same-model retry 1/8 for personal/deepseek-v4-flash reason=timeout: delayMs=1412"
        ));
        assert!(is_hermes_stderr_noise(
            "[agent/embedded] Preserved orphaned user message without removing the active session leaf."
        ));
    }

    #[test]
    fn hides_resume_banner_from_ask() {
        assert!(is_hermes_stderr_noise(
            "↻ Resumed session 20260814_223955_a98b96 'Response style: answer the user directly and...' (4 user messages, 8 total messages)"
        ));
    }

    #[test]
    fn extracts_session_id_from_banner() {
        assert_eq!(
            extract_hermes_session_id("Session: abc-123\nok").as_deref(),
            Some("abc-123")
        );
        assert_eq!(
            extract_hermes_session_id("session_id: 20260814_225743_6916aa").as_deref(),
            Some("20260814_225743_6916aa")
        );
    }

    #[test]
    fn extracts_reply_from_quiet_and_boxed_output() {
        assert_eq!(extract_hermes_reply("OK\n"), "OK");
        let boxed = r#"Query: 你好
Initializing agent...
────────────────────────────────────────
╭─ ⚕ Hermes ───────────────────────────────────────────────────────────────────╮
你好！我是 Hermes Agent。
╰──────────────────────────────────────────────────────────────────────────────╯
Resume this session with:
hermes --resume 20260814223955a98b96
Session: 20260814223955a98b96
"#;
        assert_eq!(extract_hermes_reply(boxed), "你好！我是 Hermes Agent。");
    }

    #[test]
    fn boxed_reply_keeps_code_indent() {
        let boxed = "╭─ ⚕ Hermes ─╮\n│ fn main() {\n│     return;\n│ }\n╰────────────╯\n";
        assert_eq!(extract_hermes_reply(boxed), "fn main() {\n    return;\n}");
        assert_eq!(
            hermes_text(&serde_json::json!({"delta": "\n"})).as_deref(),
            Some("\n")
        );
        assert_eq!(
            hermes_text(&serde_json::json!({"text": "    indented"})).as_deref(),
            Some("    indented")
        );
    }

    #[test]
    fn prepare_hermes_home_writes_model_pointer_and_env() {
        use agent_doctor_core::session_env::prepare_hermes_home;
        use std::collections::HashMap;
        let dir = tempdir().unwrap();
        let mut overlay = HashMap::new();
        overlay.insert("HERMES_HOME".into(), dir.path().display().to_string());
        overlay.insert(
            "AGENT_DOCTOR_GATEWAY_URL".into(),
            "https://example.test/v1".into(),
        );
        overlay.insert("OPENAI_API_KEY".into(), "sk-test-key".into());
        overlay.insert("AGENT_DOCTOR_MODEL".into(), "demo-model".into());
        prepare_hermes_home(&overlay);
        let cfg = fs::read_to_string(dir.path().join("config.yaml")).unwrap();
        assert!(cfg.contains("provider: custom"));
        assert!(cfg.contains("https://example.test/v1"));
        assert!(cfg.contains("demo-model"));
        let env = fs::read_to_string(dir.path().join(".env")).unwrap();
        assert!(env.contains("OPENAI_API_KEY=sk-test-key"));
    }

    #[test]
    fn prepare_hermes_home_clears_the_previous_provider() {
        use agent_doctor_core::session_env::prepare_hermes_home;
        use std::collections::HashMap;
        let dir = tempdir().unwrap();
        fs::write(
            dir.path().join("config.yaml"),
            "model:\n  provider: custom\n  base_url: https://api.deepseek.com/v1\n  default: deepseek-v4-flash\n  api_key: old-key\n\
             auxiliary:\n  compression:\n    provider: custom\n    model: deepseek-v4-flash\n    api_key: old-key\n",
        )
        .unwrap();
        let mut overlay = HashMap::new();
        overlay.insert("HERMES_HOME".into(), dir.path().display().to_string());
        overlay.insert(
            "AGENT_DOCTOR_GATEWAY_URL".into(),
            "https://open.bigmodel.cn/api/coding/paas/v4".into(),
        );
        overlay.insert("OPENAI_API_KEY".into(), "new-key".into());
        overlay.insert("AGENT_DOCTOR_MODEL".into(), "glm-5.3".into());
        prepare_hermes_home(&overlay);
        let cfg = fs::read_to_string(dir.path().join("config.yaml")).unwrap();
        assert!(!cfg.contains("old-key"), "{cfg}");
        assert!(!cfg.contains("deepseek"), "{cfg}");
        assert!(cfg.contains("glm-5.3"), "{cfg}");
    }

    #[cfg(unix)]
    #[test]
    fn streams_stdout_and_succeeds() {
        let _guard = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempdir().unwrap();
        let bin = write_fake_bin(
            dir.path(),
            "fake-hermes",
            r#"#!/bin/bash
echo '{"type":"system","subtype":"init","session_id":"hermes-sid-1"}'
echo '{"type":"tool_use","name":"terminal","input":{"command":"git status"}}'
echo '{"type":"text","text":"hermes-ok"}'
echo '{"type":"result","session_id":"hermes-sid-1","exit_code":0,"text":"hermes-ok"}'
echo 'session_id: hermes-sid-1' >&2
exit 0
"#,
        );
        std::env::set_var("AGENT_DOCTOR_HERMES_BIN", &bin);
        let events = StdMutex::new(Vec::new());
        let report = HermesAskBackend
            .run(
                &PromptSessionOptions {
                    runtime: "hermes".into(),
                    prompt: "hello".into(),
                    cwd: Some(dir.path().to_path_buf()),
                    timeout_sec: 30,
                    dangerously_skip_permissions: true,
                    full_auto: false,
                    resume_thread_id: None,
                    selected_mcps: Vec::new(),
                    image_paths: Vec::new(),
                    workspace_name: None,
                    provider_id: None,
                    model: None,
                    browser_tools_enabled: None,
                    computer_use_enabled: None,
                    resume_fallback: None,
                    think_level: None,
                },
                PromptSessionCancel::new(),
                None,
                &mut |ev| events.lock().unwrap().push(ev),
            )
            .expect("session");
        std::env::remove_var("AGENT_DOCTOR_HERMES_BIN");
        assert_eq!(report.status, PromptSessionStatus::Succeeded);
        assert_eq!(report.runtime_thread_id.as_deref(), Some("hermes-sid-1"));
        let evs = events.lock().unwrap();
        assert!(evs.iter().any(|e| matches!(
            e,
            PromptSessionEvent::Delta { text, .. } if text.contains("hermes-ok")
        )));
        assert!(evs.iter().any(|e| matches!(
            e,
            PromptSessionEvent::Status { phase, message, .. }
                if phase == "tool" && message.contains("终端") && message.contains("git status")
        )));
        assert!(!evs
            .iter()
            .any(|e| matches!(e, PromptSessionEvent::StdoutLine { .. })));
    }

    #[test]
    fn gateway_park_refusal_matches_the_wordings_hermes_shipped() {
        // What the customer's 0.22+ prints on stdout.
        assert!(gateway_park_refusal(
            "Gateway inaccessible: profile parked (only one profile exists (nothing to multiplex))"
        ));
        // Older split wordings, matched loosely on purpose.
        assert!(gateway_park_refusal(
            "Gateway state: inaccessible (only one profile exists (nothing to multiplex))"
        ));
        assert!(!gateway_park_refusal(
            "LLM request failed: network connection was interrupted."
        ));
        assert!(!gateway_park_refusal("hermes-ok"));
    }

    #[cfg(unix)]
    #[test]
    fn gateway_park_refusal_restarts_gateway_and_retries_once() {
        let _guard = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempdir().unwrap();
        let bin = write_fake_bin(
            dir.path(),
            "parking-hermes",
            r#"#!/bin/bash
DIR="$(cd "$(dirname "$0")" && pwd)"
if [ "$1" = "gateway" ] && [ "$2" = "restart" ]; then
  echo restarted >> "$DIR/commands.log"
  touch "$DIR/restarted"
  exit 0
fi
echo "$1 $2" >> "$DIR/commands.log"
if [ -f "$DIR/restarted" ]; then
  echo '{"type":"system","subtype":"init","session_id":"sid-after-restart"}'
  echo '{"type":"result","session_id":"sid-after-restart","exit_code":0,"text":"recovered"}'
  exit 0
fi
echo '{"type":"system","subtype":"init","model":"","session_id":""}'
echo '{"type":"result","session_id":"","exit_code":1,"text":"","error":"Gateway inaccessible: profile parked (only one profile exists (nothing to multiplex))"}'
exit 1
"#,
        );
        std::env::set_var("AGENT_DOCTOR_HERMES_BIN", &bin);
        let events = StdMutex::new(Vec::new());
        let report = HermesAskBackend
            .run(
                &PromptSessionOptions {
                    runtime: "hermes".into(),
                    prompt: "hello".into(),
                    cwd: Some(dir.path().to_path_buf()),
                    timeout_sec: 30,
                    dangerously_skip_permissions: true,
                    full_auto: false,
                    resume_thread_id: None,
                    selected_mcps: Vec::new(),
                    image_paths: Vec::new(),
                    workspace_name: None,
                    provider_id: None,
                    model: None,
                    browser_tools_enabled: None,
                    computer_use_enabled: None,
                    resume_fallback: None,
                    think_level: None,
                },
                PromptSessionCancel::new(),
                None,
                &mut |ev| events.lock().unwrap().push(ev),
            )
            .expect("session");
        std::env::remove_var("AGENT_DOCTOR_HERMES_BIN");
        assert_eq!(report.status, PromptSessionStatus::Succeeded);
        assert_eq!(
            report.runtime_thread_id.as_deref(),
            Some("sid-after-restart")
        );
        let log = fs::read_to_string(dir.path().join("commands.log")).unwrap();
        assert_eq!(
            log.lines()
                .filter(|line| line.trim() == "restarted")
                .count(),
            1,
            "restart exactly once, got: {log}"
        );
        let events = events.lock().unwrap();
        assert!(events.iter().any(|e| matches!(
            e,
            PromptSessionEvent::Status { message, .. } if message.contains("重启 Hermes 网关")
        )));
        assert!(events.iter().any(|e| matches!(
            e,
            PromptSessionEvent::Delta { text, .. } if text.contains("recovered")
        )));
    }

    #[cfg(unix)]
    #[test]
    fn a_refusal_that_survives_the_restart_fails_without_looping() {
        let _guard = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempdir().unwrap();
        let bin = write_fake_bin(
            dir.path(),
            "always-parking-hermes",
            r#"#!/bin/bash
DIR="$(cd "$(dirname "$0")" && pwd)"
if [ "$1" = "gateway" ] && [ "$2" = "restart" ]; then
  echo restarted >> "$DIR/commands.log"
  exit 0
fi
echo "$1 $2" >> "$DIR/commands.log"
echo '{"type":"result","session_id":"","exit_code":1,"text":"","error":"Gateway inaccessible: profile parked (only one profile exists (nothing to multiplex))"}'
exit 1
"#,
        );
        std::env::set_var("AGENT_DOCTOR_HERMES_BIN", &bin);
        let events = StdMutex::new(Vec::new());
        let report = HermesAskBackend
            .run(
                &PromptSessionOptions {
                    runtime: "hermes".into(),
                    prompt: "hello".into(),
                    cwd: Some(dir.path().to_path_buf()),
                    timeout_sec: 30,
                    dangerously_skip_permissions: true,
                    full_auto: false,
                    resume_thread_id: None,
                    selected_mcps: Vec::new(),
                    image_paths: Vec::new(),
                    workspace_name: None,
                    provider_id: None,
                    model: None,
                    browser_tools_enabled: None,
                    computer_use_enabled: None,
                    resume_fallback: None,
                    think_level: None,
                },
                PromptSessionCancel::new(),
                None,
                &mut |ev| events.lock().unwrap().push(ev),
            )
            .expect("session");
        std::env::remove_var("AGENT_DOCTOR_HERMES_BIN");
        assert_eq!(report.status, PromptSessionStatus::Failed);
        assert!(report.log_excerpt.contains("Gateway inaccessible"));
        let evs = events.lock().unwrap();
        assert!(!evs
            .iter()
            .any(|ev| matches!(ev, PromptSessionEvent::Delta { .. })));
        assert!(evs.iter().any(|ev| matches!(
            ev,
            PromptSessionEvent::TurnError { message, plain: false, .. }
                if message.contains("Gateway inaccessible")
        )));
        drop(evs);
        let log = fs::read_to_string(dir.path().join("commands.log")).unwrap();
        assert_eq!(
            log.lines()
                .filter(|line| line.trim() == "restarted")
                .count(),
            1,
            "still exactly one restart, got: {log}"
        );
    }

    #[test]
    fn accepts_plan_tools_and_alternate_text_fields() {
        let mut board = PlanBoard::default();
        let mut events = Vec::new();
        let mut emit = |event| events.push(event);
        handle_hermes_stream_line(
            "s1",
            r#"{"type":"delta","content":"半句"}"#,
            &mut board,
            &mut emit,
        );
        handle_hermes_stream_line(
            "s1",
            r#"{"type":"tool_call","name":"update_plan","arguments":{"plan":[{"step":"改按钮","status":"in_progress"}]}}"#,
            &mut board,
            &mut emit,
        );
        assert!(events.iter().any(|event| matches!(
            event,
            PromptSessionEvent::Delta { text, .. } if text == "半句"
        )));
        assert!(events.iter().any(|event| matches!(
            event,
            PromptSessionEvent::Plan { items, .. } if items.len() == 1 && items[0].text == "改按钮"
        )));
        let got = extract_hermes_stream_final(
            r#"{"type":"system","sessionId":"sid-new"}
{"type":"result","sessionId":"sid-new","message":"做完了"}"#,
        );
        assert_eq!(got.session_id.as_deref(), Some("sid-new"));
        assert_eq!(got.text.as_deref(), Some("做完了"));
    }

    #[test]
    fn parses_stream_json_final_reply() {
        let stdout = r#"
{"type":"system","subtype":"init","session_id":"s1"}
{"type":"text","text":"hel"}
{"type":"text","text":"lo"}
{"type":"result","session_id":"s1","exit_code":0,"text":"hello"}
"#;
        let got = extract_hermes_stream_final(stdout);
        assert_eq!(got.text.as_deref(), Some("hello"));
        assert_eq!(got.session_id.as_deref(), Some("s1"));
    }

    #[cfg(unix)]
    #[test]
    fn failed_result_explainer_stays_out_of_assistant_deltas() {
        let _guard = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempdir().unwrap();
        let bin = write_fake_bin(
            dir.path(),
            "persistence-failed-hermes",
            r#"#!/bin/bash
echo '{"type":"system","subtype":"init","session_id":"sid-disk"}'
echo '{"type":"result","session_id":"sid-disk","exit_code":1,"text":"⚠️ No reply: Hermes couldn'\''t save this conversation, so it stopped rather than lose your messages."}'
exit 1
"#,
        );
        std::env::set_var("AGENT_DOCTOR_HERMES_BIN", &bin);
        let events = StdMutex::new(Vec::new());
        let report = HermesAskBackend
            .run(
                &PromptSessionOptions {
                    runtime: "hermes".into(),
                    prompt: "hello".into(),
                    cwd: Some(dir.path().to_path_buf()),
                    timeout_sec: 30,
                    dangerously_skip_permissions: true,
                    full_auto: false,
                    resume_thread_id: None,
                    selected_mcps: Vec::new(),
                    image_paths: Vec::new(),
                    workspace_name: None,
                    provider_id: None,
                    model: None,
                    browser_tools_enabled: None,
                    computer_use_enabled: None,
                    resume_fallback: None,
                    think_level: None,
                },
                PromptSessionCancel::new(),
                None,
                &mut |ev| events.lock().unwrap().push(ev),
            )
            .expect("session");
        std::env::remove_var("AGENT_DOCTOR_HERMES_BIN");
        assert_eq!(report.status, PromptSessionStatus::Failed);
        assert!(report
            .log_excerpt
            .contains("couldn't save this conversation"));
        let evs = events.lock().unwrap();
        assert!(
            !evs.iter()
                .any(|ev| matches!(ev, PromptSessionEvent::Delta { .. })),
            "failed result text must not masquerade as an assistant reply: {evs:?}"
        );
        assert!(evs.iter().any(|ev| matches!(
            ev,
            PromptSessionEvent::TurnError { message, plain: false, .. }
                if message.contains("couldn't save this conversation")
        )));
    }

    #[cfg(unix)]
    #[test]
    fn an_older_hermes_asks_to_update_instead_of_printing_usage() {
        let _guard = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempdir().unwrap();
        let bin = write_fake_bin(
            dir.path(),
            "old-hermes",
            r#"#!/bin/bash
if [ "$1" = "--version" ]; then
  echo "Hermes Agent v0.20.1"
  exit 0
fi
echo "usage: hermes"
echo "hermes: error: unrecognized arguments: --format stream-json" >&2
exit 2
"#,
        );
        std::env::set_var("AGENT_DOCTOR_HERMES_BIN", &bin);
        let events = StdMutex::new(Vec::new());
        let report = HermesAskBackend
            .run(
                &PromptSessionOptions {
                    runtime: "hermes".into(),
                    prompt: "在吗".into(),
                    cwd: Some(dir.path().to_path_buf()),
                    timeout_sec: 30,
                    dangerously_skip_permissions: false,
                    full_auto: false,
                    resume_thread_id: None,
                    selected_mcps: Vec::new(),
                    image_paths: Vec::new(),
                    workspace_name: None,
                    provider_id: None,
                    model: None,
                    browser_tools_enabled: None,
                    computer_use_enabled: None,
                    resume_fallback: None,
                    think_level: None,
                },
                PromptSessionCancel::new(),
                None,
                &mut |ev| events.lock().unwrap().push(ev),
            )
            .expect("session");
        std::env::remove_var("AGENT_DOCTOR_HERMES_BIN");
        assert_eq!(report.status, PromptSessionStatus::Failed);
        assert!(report.summary.contains("太旧"));
        assert!(!report.summary.contains("unrecognized"));
        assert!(!report.summary.contains("usage:"));
        let events = events.lock().unwrap();
        assert!(events.iter().any(|ev| matches!(
            ev,
            PromptSessionEvent::TurnError { message, plain: true, .. } if message.contains("太旧")
        )));
        assert!(!events
            .iter()
            .any(|ev| matches!(ev, PromptSessionEvent::Delta { .. })));
    }
}
