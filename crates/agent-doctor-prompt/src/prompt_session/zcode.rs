//! ZCode ask backend.
//!
//! The desktop app does not put `zcode` on PATH. Headless chat is the bundled
//! script, launched as Node by the app binary:
//! `ELECTRON_RUN_AS_NODE=1 ZCode …/glm/zcode.cjs --prompt … --output-format stream-json`.
//! `--prompt` defaults to yolo, so this path does not wait on a permission prompt
//! the ask window cannot answer.

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use anyhow::{bail, Result};
use serde_json::Value;

use super::backend::AskBackend;
use super::claude::ask_private_dir;
use super::control::PromptSessionControl;
use super::plan::{tool_carries_plan, PlanBoard};
use super::resume::resolve_runtime_thread_id;
use super::tool_step::{tool_result_text, tool_step, tool_step_result};
use super::util::{
    combine_output, format_tool_status, is_runtime_log_line, stderr_event, strip_log_ansi,
    summarize, tool_activity_detail, tool_chip, turn_error, ToolWatch,
};
use super::{
    next_session_id, PromptSessionCancel, PromptSessionEvent, PromptSessionOptions,
    PromptSessionReport, PromptSessionStatus, MAX_TIMEOUT_SEC, MIN_TIMEOUT_SEC,
};
use agent_doctor_core::adapters::{locate_zcode_headless, zcode_headless_command};
use agent_doctor_core::session_env::{
    format_command_display, overlay_uses_native_account, scrub_subscription_gateway_env,
};
use agent_doctor_core::session_launch::resolve_session_cwd;
use agent_doctor_core::setup::MODEL_ENV;

const ZCODE_MISSING: &str = "桌面里的 ZCode 留在那边。这里要用它的命令行，这台电脑还没装。";
const ZCODE_NOT_READY: &str = "ZCode 的命令行这次没能开始。";
const ZCODE_TURN_FAILED: &str = "这一轮没有完成。详情在下面的运行记录里。";

pub struct ZcodeAskBackend;

impl AskBackend for ZcodeAskBackend {
    fn run(
        &self,
        options: &PromptSessionOptions,
        cancel: PromptSessionCancel,
        _control: Option<PromptSessionControl>,
        on_event: &mut dyn FnMut(PromptSessionEvent),
    ) -> Result<PromptSessionReport> {
        run_zcode(options, cancel, on_event)
    }
}

fn run_zcode(
    options: &PromptSessionOptions,
    cancel: PromptSessionCancel,
    on_event: &mut dyn FnMut(PromptSessionEvent),
) -> Result<PromptSessionReport> {
    let session_id = next_session_id();
    let runtime = "zcode".to_string();
    let prompt = options.prompt.trim();
    if prompt.is_empty() {
        bail!("prompt must not be empty");
    }
    let cwd = resolve_session_cwd(options.cwd.as_deref(), options.workspace_name.as_deref());
    if !cwd.exists() {
        bail!("session cwd does not exist: {}", cwd.display());
    }
    let timeout_sec = options.timeout_sec.clamp(MIN_TIMEOUT_SEC, MAX_TIMEOUT_SEC);
    // Headless `--resume` takes a ZCode session id (`sess_…`). A bare UUID is
    // a Claude session and must not be forwarded.
    let resume_session_id = zcode_resume_id(options.resume_thread_id.as_deref());
    let overlay = super::collect_overlay_env_for_options(options);
    let raw_model = if overlay_uses_native_account(&overlay) {
        overlay
            .get(MODEL_ENV)
            .map(String::as_str)
            .or(options.model.as_deref())
    } else {
        options.model.as_deref()
    };
    let requested_model = raw_model
        .map(str::trim)
        .filter(|m| !m.is_empty() && !m.eq_ignore_ascii_case("auto"));

    let mut cmd = build_zcode_command(
        prompt,
        &cwd,
        resume_session_id,
        requested_model,
        options.think_level,
    )?;
    let command_display = format_command_display(&cmd);
    on_event(PromptSessionEvent::Started {
        session_id: session_id.clone(),
        runtime: runtime.clone(),
        cwd: cwd.display().to_string(),
        command: command_display,
        client_run_id: String::new(),
    });

    let started = Instant::now();
    let mut child = cmd
        .spawn()
        .map_err(|_| anyhow::Error::msg(ZCODE_NOT_READY))?;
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
    let result = super::pump::pump_oneshot(
        &session_id,
        &mut child,
        timeout_sec,
        cancel.handle(),
        "ZCode 问答中断了",
        &mut ZcodePump::default(),
        &mut emit,
    );
    let duration_ms = started.elapsed().as_millis() as u64;

    let report = match result {
        Ok((mut status, exit_code, stdout, stderr, timeout)) => {
            let stream = extract_zcode_stream(&stdout);
            let reply = stream
                .text
                .filter(|text| !text.trim().is_empty())
                .unwrap_or_default();
            if status == PromptSessionStatus::Succeeded && stream.error.is_some() {
                status = PromptSessionStatus::Failed;
            }
            let runtime_thread_id =
                resolve_runtime_thread_id(&status, stream.session_id, resume_session_id, false);
            let failed = status != PromptSessionStatus::Succeeded
                && status != PromptSessionStatus::Cancelled
                && status != PromptSessionStatus::TimedOut;
            let error = if failed && reply.trim().is_empty() {
                let raw = stream
                    .error
                    .unwrap_or_else(|| combine_output(&stdout, &stderr));
                let (message, plain) = if zcode_cli_auth_required(&raw) {
                    ("Authentication required".to_string(), false)
                } else if raw.trim().is_empty() {
                    (ZCODE_NOT_READY.to_string(), true)
                } else {
                    let detail = redact_runtime_log(&raw);
                    if !detail.trim().is_empty() {
                        emit(PromptSessionEvent::StderrLine {
                            session_id: session_id.clone(),
                            line: detail,
                        });
                    }
                    (ZCODE_TURN_FAILED.to_string(), true)
                };
                Some((message, plain))
            } else {
                None
            };
            let combined = match &error {
                Some((text, _)) => text.clone(),
                None if !reply.trim().is_empty() => reply.clone(),
                None if failed => combine_output(&stdout, &stderr),
                None => String::new(),
            };
            let display = display_text
                .lock()
                .map(|guard| guard.clone())
                .unwrap_or_default();
            if error.is_none() && display.trim().is_empty() && !reply.trim().is_empty() {
                emit(PromptSessionEvent::Delta {
                    session_id: session_id.clone(),
                    text: reply.clone(),
                });
            }
            if let Some((message, plain)) = error {
                if plain {
                    emit(PromptSessionEvent::TurnError {
                        session_id: session_id.clone(),
                        message,
                        plain: true,
                    });
                } else {
                    emit(turn_error(&session_id, &message));
                }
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
                summary,
                log_excerpt: combined,
                duration_ms,
                runtime_thread_id,
            }
        }
        Err(err) => {
            let _ = child.kill();
            let _ = child.wait();
            let summary = format!("{err:#}");
            let detail = redact_runtime_log(&summary);
            if !detail.trim().is_empty() {
                emit(PromptSessionEvent::StderrLine {
                    session_id: session_id.clone(),
                    line: detail,
                });
            }
            emit(PromptSessionEvent::TurnError {
                session_id: session_id.clone(),
                message: ZCODE_TURN_FAILED.to_string(),
                plain: true,
            });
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

fn is_zcode_refresh_note(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.starts_with("ZCode Built-in ") && !trimmed.contains("刷新失败")
}

/// ZCode session ids are `sess_…`. A bare UUID belongs to Claude.
fn zcode_resume_id(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim)
        .filter(|value| value.starts_with("sess_") && value.len() > "sess_".len())
}

fn build_zcode_command(
    prompt: &str,
    cwd: &Path,
    resume_session_id: Option<&str>,
    requested_model: Option<&str>,
    think_level: Option<super::ThinkLevel>,
) -> Result<Command> {
    let launch = if let Some(bin) = std::env::var_os("AGENT_DOCTOR_ZCODE_BIN") {
        agent_doctor_core::adapters::ZcodeHeadless {
            program: std::path::PathBuf::from(bin),
            script: std::env::var_os("AGENT_DOCTOR_ZCODE_SCRIPT").map(std::path::PathBuf::from),
        }
    } else {
        locate_zcode_headless().ok_or_else(|| anyhow::Error::msg(ZCODE_MISSING))?
    };
    let mut cmd = zcode_headless_command(&launch);
    scrub_subscription_gateway_env(&mut cmd);
    let mut selection = agent_doctor_core::resolve_zcode_account_launch(requested_model);
    if let Some((_, model, level)) = selection.as_mut() {
        if let Some(effort) = super::think_level::zcode_effort(Some(model), think_level) {
            *level = effort;
        }
    }
    let cfg_path = write_zcode_ask_provider_config(
        selection
            .as_ref()
            .map(|(p, m, r)| (p.as_str(), m.as_str(), r.as_str())),
    )?;
    cmd.env("ZCODE_PERSONAL_PROVIDER_CONFIG_FILE", cfg_path);
    cmd.arg("--prompt")
        .arg(prompt)
        .arg("--cwd")
        .arg(cwd)
        .arg("--output-format")
        .arg("stream-json")
        .arg("--no-color")
        .arg("--surface")
        .arg("terminal")
        .arg("--mode")
        .arg("yolo")
        .arg("--disallowed-tools")
        .arg("AskUserQuestion EnterPlanMode ExitPlanMode")
        .current_dir(cwd)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(Stdio::null());
    if let Some(session) = resume_session_id {
        cmd.arg("--resume").arg(session);
    }
    Ok(cmd)
}

fn write_zcode_ask_provider_config(
    selection: Option<(&str, &str, &str)>,
) -> Result<std::path::PathBuf> {
    use anyhow::Context;
    use std::hash::{Hash, Hasher};

    // Clean-room personal provider config: never inherit `~/.zcode/v2/provider_config.json`,
    // which may contain stale third-party provider rules (e.g. MiniMax) configured in ZCode
    // Desktop. ZCode also validates `defaultModelSelection.options.reasoningLevel`; omitting
    // `options` makes `isSelectable` reject the selection and fall back across all providers.
    let mut root = serde_json::json!({
        "schemaVersion": 1,
        "config": {
            "providerConfigRules": { "providerRules": [] },
            "modelConfigRules": { "providerModelRules": [], "manualProviderModelRules": [] }
        }
    });
    if let (Some((provider_id, model_id, reasoning_level)), Some(cfg)) = (
        selection,
        root.get_mut("config").and_then(Value::as_object_mut),
    ) {
        cfg.insert(
            "defaultModelSelection".into(),
            serde_json::json!({
                "providerId": provider_id,
                "modelId": model_id,
                "options": {
                    "reasoningLevel": reasoning_level,
                },
            }),
        );
    }
    let body = root.to_string();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    body.hash(&mut hasher);
    let dir = ask_private_dir()?;
    let path = dir.join(format!("zcode-provider-{:016x}.json", hasher.finish()));
    if std::fs::read_to_string(&path).ok().as_deref() != Some(body.as_str()) {
        std::fs::write(&path, &body).with_context(|| format!("write {}", path.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
    }
    Ok(path)
}

/// ZCode's half of the shared pump: stream-json stdout becomes live
/// Strip color codes and hide secrets. The original stays in the collapsed log.
fn redact_runtime_log(raw: &str) -> String {
    let cleaned = strip_log_ansi(raw);
    let mut out = String::with_capacity(cleaned.len());
    for token in cleaned.split_inclusive(|ch: char| ch.is_whitespace()) {
        let trimmed = token.trim_end();
        let gap = &token[trimmed.len()..];
        if looks_like_secret(trimmed) {
            out.push_str("[已隐藏]");
            out.push_str(gap);
        } else {
            out.push_str(token);
        }
    }
    out
}

fn looks_like_secret(token: &str) -> bool {
    let value = token.trim_matches(|ch: char| matches!(ch, '"' | '\'' | ',' | ';' | ')' | '('));
    if value.len() < 16 {
        return false;
    }
    let lower = value.to_ascii_lowercase();
    lower.starts_with("sk-")
        || lower.starts_with("bearer")
        || (value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
            && value.chars().any(|ch| ch.is_ascii_digit())
            && value.chars().any(|ch| ch.is_ascii_alphabetic())
            && value.len() >= 32)
}

/// deltas and tool chips; plain runtime failures on stderr become turn errors.
#[derive(Default)]
struct ZcodePump {
    plan_board: PlanBoard,
    tools: ToolWatch,
    turn: ZcodeTurn,
}

impl super::pump::OneShotHandler for ZcodePump {
    fn on_stdout(
        &mut self,
        session_id: &str,
        line: &str,
        on_event: &mut dyn FnMut(PromptSessionEvent),
    ) {
        handle_zcode_stream_line(
            session_id,
            line,
            &mut self.turn,
            &mut self.plan_board,
            &mut self.tools,
            on_event,
        );
    }

    fn hides_stderr(&mut self, line: &str) -> bool {
        is_runtime_log_line(line) || is_zcode_refresh_note(line)
    }

    fn on_stderr(
        &mut self,
        session_id: &str,
        line: &str,
        on_event: &mut dyn FnMut(PromptSessionEvent),
    ) {
        on_event(stderr_event(session_id, line));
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

#[derive(Default)]
struct ZcodeTurn {
    text: String,
    session_id: Option<String>,
    error: Option<String>,
}

fn handle_zcode_stream_line(
    session_id: &str,
    line: &str,
    turn: &mut ZcodeTurn,
    plan_board: &mut PlanBoard,
    tools: &mut ToolWatch,
    on_event: &mut dyn FnMut(PromptSessionEvent),
) {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return;
    }
    let Ok(value) = serde_json::from_str::<Value>(trimmed) else {
        return;
    };
    let Some(kind) = value.get("type").and_then(Value::as_str) else {
        return;
    };
    let payload = value.get("payload").cloned().unwrap_or(Value::Null);
    let found = text_field(&value, &["sessionId", "session_id"])
        .or_else(|| text_field(&payload, &["sessionId", "session_id"]));
    if let (Some(locked), Some(found)) = (turn.session_id.as_deref(), found.as_deref()) {
        if locked != found {
            // Another session's body, tools, or ending must not rewrite this turn.
            return;
        }
    }
    if turn.session_id.is_none() {
        if let Some(found) = found {
            // Prefer a session-start event. A stream that never sends one still
            // locks the first id it shows, so later foreign events stay out.
            if matches!(kind, "session.created" | "session.resumed" | "turn.started")
                || turn.session_id.is_none()
            {
                turn.session_id = Some(found);
            }
        }
    }
    match kind {
        "session.created" | "session.resumed" | "turn.started" => {
            on_event(PromptSessionEvent::Status {
                session_id: session_id.to_string(),
                phase: "thinking".into(),
                message: "正在准备…".into(),
            });
        }
        "model.streaming" => emit_stream_delta(session_id, &payload, turn, on_event),
        "tool.updated" => emit_tool(session_id, &payload, turn, plan_board, tools, on_event),
        "turn.failed" => {
            if let Some(message) = payload_message(&payload) {
                turn.error = Some(message);
            }
            tools.clear();
        }
        "turn.completed" => {
            tools.clear();
            // The turn summary carries usage when the runtime reports it;
            // `tokens`/`usage` both parse. Absent usage stays a no-op.
            if let Some(usage) = agent_doctor_core::usage::find_usage(&payload) {
                on_event(PromptSessionEvent::Usage {
                    session_id: session_id.to_string(),
                    usage,
                    model: text_field(&payload, &["model", "modelId"]),
                });
            }
        }
        "permission.requested" => {
            on_event(PromptSessionEvent::Status {
                session_id: session_id.to_string(),
                phase: "tool".into(),
                message: "ZCode 在等确认。打开 ZCode 窗口点一下。".into(),
            });
        }
        _ => {}
    }
}

fn emit_stream_delta(
    session_id: &str,
    payload: &Value,
    turn: &mut ZcodeTurn,
    on_event: &mut dyn FnMut(PromptSessionEvent),
) {
    let stream_kind = payload.get("kind").and_then(Value::as_str).unwrap_or("");
    // Keep a lone newline or a leading space. Trimming here drops code indent
    // and collapses a chunk that is only a line break.
    let delta = raw_text_field(payload, &["delta", "text"]).unwrap_or_default();
    if delta.is_empty() {
        return;
    }
    match stream_kind {
        "reasoning_delta" => on_event(PromptSessionEvent::Thinking {
            session_id: session_id.to_string(),
            text: delta,
        }),
        "text_delta" | "" => {
            turn.text.push_str(&delta);
            on_event(PromptSessionEvent::Delta {
                session_id: session_id.to_string(),
                text: delta,
            });
        }
        _ => {}
    }
}

fn emit_tool(
    session_id: &str,
    payload: &Value,
    _turn: &mut ZcodeTurn,
    plan_board: &mut PlanBoard,
    tools: &mut ToolWatch,
    on_event: &mut dyn FnMut(PromptSessionEvent),
) {
    let update = payload.get("kind").and_then(Value::as_str).unwrap_or("");
    let name = text_field(payload, &["toolName", "name", "tool", "tool_name"])
        .unwrap_or_else(|| "tool".into());
    let tool_id =
        text_field(payload, &["toolCallId", "callId", "id", "toolUseId"]).unwrap_or_default();
    let input = payload
        .get("input")
        .or_else(|| payload.get("arguments"))
        .or_else(|| payload.get("args"))
        .cloned()
        .unwrap_or(Value::Null);
    match update {
        "scheduled" | "started" => {
            tools.start(&tool_id);
            if let Some(items) = plan_board.observe_tool(&name, &tool_id, &input) {
                on_event(PromptSessionEvent::Plan {
                    session_id: session_id.to_string(),
                    items,
                });
            } else if !tool_carries_plan(&name) {
                let detail = tool_activity_detail(&name, &input);
                let label = zcode_tool_label(&name);
                tools.remember(&tool_chip(label, &detail));
                on_event(PromptSessionEvent::Status {
                    session_id: session_id.to_string(),
                    phase: "tool".into(),
                    message: format_tool_status(label, &detail),
                });
                if !tool_id.is_empty() {
                    on_event(PromptSessionEvent::Tool {
                        session_id: session_id.to_string(),
                        step: Box::new(tool_step(&tool_id, &name, &input)),
                    });
                }
            }
        }
        "result" | "error" => {
            tools.finish(tool_id.as_str());
            if tool_id.is_empty() {
                return;
            }
            let output = ["output", "result", "content", "message", "error"]
                .iter()
                .find_map(|key| payload.get(*key))
                .map(tool_result_text)
                .unwrap_or_default();
            on_event(PromptSessionEvent::Tool {
                session_id: session_id.to_string(),
                step: Box::new(tool_step_result(&tool_id, &output, update == "error")),
            });
        }
        _ => {}
    }
}

fn zcode_tool_label(name: &str) -> &str {
    match name {
        "bash" | "shell" | "terminal" => "终端",
        "read_file" | "read" => "读文件",
        "write_file" | "write" | "edit_file" | "edit" | "str_replace" => "改文件",
        "web_search" | "search" => "搜索",
        other => other,
    }
}

struct ZcodeStreamFinal {
    text: Option<String>,
    session_id: Option<String>,
    error: Option<String>,
}

fn extract_zcode_stream(stdout: &str) -> ZcodeStreamFinal {
    let mut turn = ZcodeTurn::default();
    let mut plan = PlanBoard::default();
    let mut tools = ToolWatch::default();
    for line in stdout.lines() {
        handle_zcode_stream_line(line, line, &mut turn, &mut plan, &mut tools, &mut |_| {});
    }
    ZcodeStreamFinal {
        text: if turn.text.trim().is_empty() {
            None
        } else {
            Some(turn.text)
        },
        session_id: turn.session_id,
        error: turn.error,
    }
}

fn text_field(value: &Value, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|key| value.get(*key).and_then(Value::as_str))
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

fn raw_text_field(value: &Value, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|key| value.get(*key).and_then(Value::as_str))
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

fn payload_message(payload: &Value) -> Option<String> {
    if let Some(text) = text_field(payload, &["message", "reason", "text"]) {
        return Some(text);
    }
    match payload.get("error") {
        Some(Value::String(text)) if !text.trim().is_empty() => Some(text.trim().to_string()),
        Some(value) => text_field(value, &["message", "reason"]),
        None => None,
    }
}

fn zcode_cli_auth_required(raw: &str) -> bool {
    let lower = raw.to_ascii_lowercase();
    raw.contains("未登录")
        || raw.contains("请登录")
        || raw.contains("请先登录")
        || lower.contains("not logged")
        || lower.contains("please log in")
        || lower.contains("authentication required")
        || lower.contains("select a model before continuing")
        || lower.contains("no available models")
        || lower.contains("standalone account provider")
        || lower.contains("project_token_")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn events_for(line: &str) -> (Vec<PromptSessionEvent>, ZcodeTurn) {
        let mut events = Vec::new();
        let mut turn = ZcodeTurn::default();
        let mut plan = PlanBoard::default();
        let mut tools = ToolWatch::default();
        handle_zcode_stream_line(
            "ps-test",
            line,
            &mut turn,
            &mut plan,
            &mut tools,
            &mut |event| {
                events.push(event);
            },
        );
        (events, turn)
    }

    #[test]
    fn resume_id_keeps_zcode_sessions_only() {
        assert_eq!(
            zcode_resume_id(Some("sess_1fe74b61-77d7-466f-a6dd-f9246c751058")),
            Some("sess_1fe74b61-77d7-466f-a6dd-f9246c751058")
        );
        assert_eq!(
            zcode_resume_id(Some("1fe74b61-77d7-466f-a6dd-f9246c751058")),
            None
        );
        assert_eq!(zcode_resume_id(Some("  sess_ ")), None);
    }

    #[test]
    fn text_delta_becomes_a_reply_piece() {
        let (events, turn) = events_for(
            r#"{"type":"model.streaming","sessionId":"sess_1","payload":{"kind":"text_delta","delta":"你好"}}"#,
        );
        assert!(matches!(
            &events[0],
            PromptSessionEvent::Delta { text, .. } if text == "你好"
        ));
        assert_eq!(turn.session_id.as_deref(), Some("sess_1"));
        assert_eq!(turn.text, "你好");
    }

    #[test]
    fn a_lone_newline_and_an_indented_chunk_stay_in_the_reply() {
        let mut turn = ZcodeTurn::default();
        let mut plan = PlanBoard::default();
        let mut tools = ToolWatch::default();
        let mut events = Vec::new();
        for line in [
            r#"{"type":"model.streaming","sessionId":"sess_1","payload":{"kind":"text_delta","delta":"fn main() {"}}"#,
            r#"{"type":"model.streaming","sessionId":"sess_1","payload":{"kind":"text_delta","delta":"\n"}}"#,
            r#"{"type":"model.streaming","sessionId":"sess_1","payload":{"kind":"text_delta","delta":"    return;"}}"#,
        ] {
            handle_zcode_stream_line(
                "ps-test",
                line,
                &mut turn,
                &mut plan,
                &mut tools,
                &mut |event| events.push(event),
            );
        }
        assert_eq!(turn.text, "fn main() {\n    return;");
        assert!(events.iter().any(|event| matches!(
            event,
            PromptSessionEvent::Delta { text, .. } if text == "\n"
        )));
    }

    #[test]
    fn another_session_does_not_rewrite_this_turn() {
        let mut turn = ZcodeTurn::default();
        let mut plan = PlanBoard::default();
        let mut tools = ToolWatch::default();
        let mut events = Vec::new();
        for line in [
            r#"{"type":"session.created","sessionId":"sess_main"}"#,
            r#"{"type":"model.streaming","sessionId":"sess_other","payload":{"kind":"text_delta","delta":"别人的话"}}"#,
            r#"{"type":"turn.failed","sessionId":"sess_other","payload":{"message":"别人的错"}}"#,
            r#"{"type":"model.streaming","payload":{"kind":"text_delta","delta":"旧事件"}}"#,
            r#"{"type":"model.streaming","sessionId":"sess_main","payload":{"kind":"text_delta","delta":"本轮"}}"#,
        ] {
            handle_zcode_stream_line(
                "ps-test",
                line,
                &mut turn,
                &mut plan,
                &mut tools,
                &mut |event| events.push(event),
            );
        }
        assert_eq!(turn.session_id.as_deref(), Some("sess_main"));
        assert_eq!(turn.text, "旧事件本轮");
        assert!(turn.error.is_none());
        assert!(!events.iter().any(|event| matches!(
            event,
            PromptSessionEvent::Delta { text, .. } if text == "别人的话"
        )));
    }

    #[test]
    fn tool_start_and_failure_are_visible() {
        let (events, _) = events_for(
            r#"{"type":"tool.updated","payload":{"kind":"started","toolCallId":"t1","toolName":"read_file","input":{"path":"a.ts"}}}"#,
        );
        assert!(events.iter().any(|event| matches!(
            event,
            PromptSessionEvent::Tool { step, .. } if step.id == "t1" && step.status == "running"
        )));
        let (events, turn) = events_for(
            r#"{"type":"turn.failed","sessionId":"sess_9","payload":{"message":"未登录"}}"#,
        );
        assert!(events.is_empty());
        assert_eq!(turn.error.as_deref(), Some("未登录"));
        assert!(zcode_cli_auth_required(turn.error.as_deref().unwrap_or("")));
        assert!(zcode_cli_auth_required("Select a model before continuing"));
        assert!(!zcode_cli_auth_required(
            "HTTP 401 Unauthorized: invalid api key"
        ));
    }

    #[test]
    fn ask_provider_config_ignores_dirty_user_providers_and_sets_reasoning_level() {
        agent_doctor_core::adapters::util::with_test_home(
            tempfile::tempdir().expect("tempdir").path(),
            || {
                let zcode_v2 = agent_doctor_core::adapters::util::home_join(".zcode/v2");
                std::fs::create_dir_all(&zcode_v2).unwrap();
                std::fs::write(
                    zcode_v2.join("provider_config.json"),
                    r#"{
                        "schemaVersion": 1,
                        "config": {
                            "providerConfigRules": {
                                "providerRules": [
                                    {
                                        "providerId": "minimax-cn",
                                        "config": { "baseUrl": "https://api.minimaxi.com/anthropic" }
                                    }
                                ]
                            },
                            "modelConfigRules": { "providerModelRules": [], "manualProviderModelRules": [] }
                        }
                    }"#,
                )
                .unwrap();

                // Even before CLI login (`selection == None`), a clean empty personal config is written
                // so ZCode never falls back to stale user `providerRules` like MiniMax.
                let unauth_path = write_zcode_ask_provider_config(None).expect("clean config");
                let unauth_json: Value =
                    serde_json::from_str(&std::fs::read_to_string(&unauth_path).unwrap()).unwrap();
                assert_eq!(
                    unauth_json
                        .pointer("/config/providerConfigRules/providerRules")
                        .and_then(Value::as_array)
                        .map(Vec::len),
                    Some(0)
                );
                assert!(unauth_json
                    .pointer("/config/defaultModelSelection")
                    .is_none());

                // Once CLI identity exists, `resolve_zcode_account_launch` populates provider, model,
                // and `options.reasoningLevel` without copying anything from `~/.zcode/v2/provider_config.json`.
                std::fs::write(
                    zcode_v2.join("credentials.json"),
                    r#"{"account-provider:account:bigmodel-individual-coding-plan:identity":"cli-id"}"#,
                )
                .unwrap();
                let launch = agent_doctor_core::resolve_zcode_account_launch(Some("GLM-5.3-Flash"))
                    .expect("resolved launch");
                let auth_path =
                    write_zcode_ask_provider_config(Some((&launch.0, &launch.1, &launch.2)))
                        .expect("auth config");
                let auth_raw = std::fs::read_to_string(&auth_path).unwrap();
                assert!(!auth_raw.contains("minimaxi"));
                let auth_json: Value = serde_json::from_str(&auth_raw).unwrap();
                assert_eq!(
                    auth_json.pointer("/config/defaultModelSelection"),
                    Some(&serde_json::json!({
                        "providerId": "account:bigmodel-individual-coding-plan",
                        "modelId": "GLM-5.3-Flash",
                        "options": {
                            "reasoningLevel": "high"
                        }
                    }))
                );
            },
        );
    }

    #[test]
    fn failure_log_strips_color_and_hides_secrets() {
        let raw = "\u{1b}[31mERROR\u{1b}[0m token sk-abcdefghijklmnopqrstuvwxyz1234";
        let cleaned = redact_runtime_log(raw);
        assert!(!cleaned.contains("[31m"));
        assert!(!cleaned.contains("sk-abcdefghijklmnopqrstuvwxyz1234"));
        assert!(cleaned.contains("[已隐藏]"));
    }

    #[test]
    fn desktop_install_provider_config_sits_beside_resources() {
        let temp = tempfile::tempdir().expect("tempdir");
        let script = temp.path().join("Contents/Resources/glm/zcode.cjs");
        let builtin = temp
            .path()
            .join("Contents/Resources/config/provider/zcode-builtin.json");
        std::fs::create_dir_all(script.parent().unwrap()).unwrap();
        std::fs::create_dir_all(builtin.parent().unwrap()).unwrap();
        std::fs::write(&script, b"").unwrap();
        std::fs::write(&builtin, b"{}").unwrap();
        let found =
            agent_doctor_core::adapters::zcode_bundled_provider_config(&script).expect("builtin");
        assert_eq!(
            found.canonicalize().unwrap(),
            builtin.canonicalize().unwrap()
        );
    }
}
