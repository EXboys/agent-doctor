//! Team sandbox turns. When the sandbox is on, Claude Code and Codex asks
//! start in `skilllite agent-sandbox` against the current project folder.

use std::collections::HashSet;
use std::io::{BufRead, BufReader};
use std::process::Stdio;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Result;
use serde_json::Value;

use super::claude::{parse_claude_stream_line, BackgroundTasks};
use super::plan::PlanBoard;
use super::tool_step::{tool_step, tool_step_result, ToolStep};
use super::util::{format_tool_status, stderr_event, strip_log_ansi, turn_error};
use super::{
    next_session_id, PromptSessionCancel, PromptSessionEvent, PromptSessionOptions,
    PromptSessionReport, PromptSessionStatus,
};

const MAX_SUMMARY_CHARS: usize = 1_500;
const MAX_STDERR_CHARS: usize = 8_000;

pub(crate) fn run_if_enabled(
    runtime: &str,
    options: &PromptSessionOptions,
    cancel: &PromptSessionCancel,
    on_event: &mut dyn FnMut(PromptSessionEvent),
) -> Result<Option<PromptSessionReport>> {
    if !agent_doctor_core::sandbox_enabled() {
        return Ok(None);
    }
    let prompt = options.prompt.trim();
    if prompt.is_empty() {
        anyhow::bail!("prompt must not be empty");
    }
    let started = Instant::now();
    let session_id = next_session_id();
    let cwd = super::acp::strip_windows_verbatim(
        &agent_doctor_core::session_launch::resolve_session_cwd(
            options.cwd.as_deref(),
            options.workspace_name.as_deref(),
        ),
    );
    let cwd_str = cwd.display().to_string();

    let mut cmd = match agent_doctor_core::sandbox_launch(runtime, prompt, &cwd) {
        Ok(Some(cmd)) => cmd,
        Ok(None) => return Ok(None),
        Err(err) => {
            return Ok(Some(fail_immediately(
                &session_id,
                runtime,
                &cwd_str,
                &format!("{err:#}"),
                started,
                on_event,
            )));
        }
    };

    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    on_event(PromptSessionEvent::Started {
        session_id: session_id.clone(),
        runtime: runtime.to_string(),
        cwd: cwd_str.clone(),
        command: "skilllite agent-sandbox".into(),
        client_run_id: String::new(),
    });
    on_event(PromptSessionEvent::Status {
        session_id: session_id.clone(),
        phase: "requesting".into(),
        message: "正在沙箱里做…".into(),
    });

    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(err) => {
            return Ok(Some(fail_after_start(
                &session_id,
                runtime,
                &cwd_str,
                &format!("没能打开沙箱：{err}"),
                started,
                on_event,
            )));
        }
    };
    let pid = child.id();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let (tx, rx) = std::sync::mpsc::channel::<(bool, String)>();
    if let Some(pipe) = stdout {
        let tx = tx.clone();
        thread::spawn(move || {
            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                if tx.send((true, line)).is_err() {
                    break;
                }
            }
        });
    }
    if let Some(pipe) = stderr {
        let tx = tx.clone();
        thread::spawn(move || {
            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                if tx.send((false, line)).is_err() {
                    break;
                }
            }
        });
    }
    drop(tx);

    let timeout = Duration::from_secs(options.timeout_sec.clamp(1, 86_400));
    let mut parser = SandboxParser::new(runtime, &session_id);
    let mut status = PromptSessionStatus::Succeeded;
    let mut exit_code = None;
    let mut stderr_log = String::new();
    let mut emitted_turn_error = false;
    let mut handle_line = |is_stdout: bool, line: String| {
        if is_stdout {
            for event in parser.push_stdout(&line) {
                if matches!(event, PromptSessionEvent::TurnError { .. }) {
                    emitted_turn_error = true;
                }
                on_event(event);
            }
        } else {
            let cleaned = strip_log_ansi(&line);
            let trimmed = cleaned.trim();
            if trimmed.is_empty() {
                return;
            }
            if stderr_log.len() < MAX_STDERR_CHARS {
                if !stderr_log.is_empty() {
                    stderr_log.push('\n');
                }
                stderr_log.push_str(trimmed);
            }
            let event = stderr_event(&session_id, trimmed);
            if matches!(event, PromptSessionEvent::TurnError { .. }) {
                emitted_turn_error = true;
            }
            on_event(event);
        }
    };

    loop {
        if cancel.is_requested() {
            agent_doctor_core::exec::kill_process_tree(pid);
            status = PromptSessionStatus::Cancelled;
            break;
        }
        if started.elapsed() > timeout {
            agent_doctor_core::exec::kill_process_tree(pid);
            status = PromptSessionStatus::TimedOut;
            break;
        }
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok((is_stdout, line)) => handle_line(is_stdout, line),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if let Ok(Some(code)) = child.try_wait() {
                    exit_code = code.code();
                    while let Ok((is_stdout, line)) = rx.try_recv() {
                        handle_line(is_stdout, line);
                    }
                    break;
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                exit_code = child.wait().ok().and_then(|s| s.code());
                break;
            }
        }
    }
    let _ = child.wait();

    let final_code = parser.runtime_exit_code.or(exit_code);
    if status == PromptSessionStatus::Succeeded
        && (parser.saw_error || final_code.is_some_and(|code| code != 0))
    {
        status = PromptSessionStatus::Failed;
    }

    if status == PromptSessionStatus::Failed && !emitted_turn_error {
        let reason = parser
            .last_error
            .clone()
            .or_else(|| last_meaningful_line(&stderr_log))
            .unwrap_or_else(|| "沙箱里的任务没有做完。".into());
        on_event(turn_error(&session_id, &reason));
    }

    let summary: String = if !parser.reply.trim().is_empty() {
        parser
            .reply
            .trim()
            .chars()
            .take(MAX_SUMMARY_CHARS)
            .collect()
    } else {
        match status {
            PromptSessionStatus::Succeeded => "沙箱里的任务做完了。".into(),
            PromptSessionStatus::Cancelled => "已停下。".into(),
            PromptSessionStatus::TimedOut => "沙箱超过时间还没做完。".into(),
            PromptSessionStatus::Failed => parser
                .last_error
                .or_else(|| last_meaningful_line(&stderr_log))
                .unwrap_or_else(|| "沙箱里的任务没有做完。".into())
                .chars()
                .take(MAX_SUMMARY_CHARS)
                .collect(),
        }
    };

    on_event(PromptSessionEvent::Completed {
        session_id: session_id.clone(),
        status: status.clone(),
        exit_code: final_code,
        summary: summary.clone(),
        timeout: None,
    });

    Ok(Some(PromptSessionReport {
        session_id,
        runtime: runtime.to_string(),
        cwd: cwd_str,
        status,
        exit_code: final_code,
        summary,
        log_excerpt: stderr_log,
        duration_ms: started.elapsed().as_millis() as u64,
        runtime_thread_id: parser.thread_id,
        usage: None,
    }))
}

fn fail_immediately(
    session_id: &str,
    runtime: &str,
    cwd: &str,
    message: &str,
    started: Instant,
    on_event: &mut dyn FnMut(PromptSessionEvent),
) -> PromptSessionReport {
    on_event(PromptSessionEvent::Started {
        session_id: session_id.to_string(),
        runtime: runtime.to_string(),
        cwd: cwd.to_string(),
        command: "skilllite agent-sandbox".into(),
        client_run_id: String::new(),
    });
    fail_after_start(session_id, runtime, cwd, message, started, on_event)
}

fn fail_after_start(
    session_id: &str,
    runtime: &str,
    cwd: &str,
    message: &str,
    started: Instant,
    on_event: &mut dyn FnMut(PromptSessionEvent),
) -> PromptSessionReport {
    let summary = strip_log_ansi(message).trim().to_string();
    on_event(PromptSessionEvent::TurnError {
        session_id: session_id.to_string(),
        message: summary.clone(),
        plain: true,
    });
    on_event(PromptSessionEvent::Completed {
        session_id: session_id.to_string(),
        status: PromptSessionStatus::Failed,
        exit_code: None,
        summary: summary.clone(),
        timeout: None,
    });
    PromptSessionReport {
        session_id: session_id.to_string(),
        runtime: runtime.to_string(),
        cwd: cwd.to_string(),
        status: PromptSessionStatus::Failed,
        exit_code: None,
        summary: summary.clone(),
        log_excerpt: summary,
        duration_ms: started.elapsed().as_millis() as u64,
        runtime_thread_id: None,
        usage: None,
    }
}

fn last_meaningful_line(stderr: &str) -> Option<String> {
    stderr
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with("agent sandbox exited with code"))
        .or_else(|| stderr.lines().rev().map(str::trim).find(|l| !l.is_empty()))
        .map(str::to_string)
}

struct SandboxParser {
    is_codex: bool,
    session_id: String,
    plan_board: PlanBoard,
    background: BackgroundTasks,
    saw_stream_delta: bool,
    emitted_codex_messages: HashSet<String>,
    reply: String,
    last_error: Option<String>,
    saw_error: bool,
    runtime_exit_code: Option<i32>,
    thread_id: Option<String>,
}

impl SandboxParser {
    fn new(runtime: &str, session_id: &str) -> Self {
        Self {
            is_codex: runtime.trim() == "codex",
            session_id: session_id.to_string(),
            plan_board: PlanBoard::default(),
            background: BackgroundTasks::default(),
            saw_stream_delta: false,
            emitted_codex_messages: HashSet::new(),
            reply: String::new(),
            last_error: None,
            saw_error: false,
            runtime_exit_code: None,
            thread_id: None,
        }
    }

    fn push_stdout(&mut self, line: &str) -> Vec<PromptSessionEvent> {
        let cleaned = strip_log_ansi(line);
        let trimmed = cleaned.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
            if value.get("type").and_then(Value::as_str) == Some("runtime") {
                if let Some(code) = value.get("exit_code").and_then(Value::as_i64) {
                    self.runtime_exit_code = Some(code as i32);
                }
                return Vec::new();
            }
            if self.is_codex {
                return self.parse_codex(&value);
            }
            return self.parse_claude(trimmed, &value);
        }
        vec![PromptSessionEvent::StdoutLine {
            session_id: self.session_id.clone(),
            line: cleaned,
        }]
    }

    fn record_reply(&mut self, text: &str) {
        self.reply.push_str(text);
    }

    fn parse_claude(&mut self, raw_line: &str, value: &Value) -> Vec<PromptSessionEvent> {
        if self.thread_id.is_none() {
            self.thread_id = value
                .get("session_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
        }
        let mut out = parse_claude_stream_line(
            &self.session_id,
            raw_line,
            None,
            None,
            &mut self.plan_board,
            &mut self.background,
        );
        let mut has_delta = false;
        for event in &out {
            match event {
                PromptSessionEvent::Delta { text, .. } => {
                    has_delta = true;
                    self.saw_stream_delta = true;
                    self.reply.push_str(text);
                }
                PromptSessionEvent::TurnError { message, .. } => {
                    self.saw_error = true;
                    self.last_error = Some(message.clone());
                }
                _ => {}
            }
        }
        let event_type = value.get("type").and_then(Value::as_str).unwrap_or("");
        // `skilllite agent-sandbox` runs `claude -p --output-format stream-json --verbose`
        // without `--include-partial-messages`, so assistant text arrives inside `assistant`
        // messages instead of `stream_event` deltas.
        if event_type == "assistant" && !self.saw_stream_delta && !has_delta {
            if let Some(blocks) = value.pointer("/message/content").and_then(Value::as_array) {
                for block in blocks {
                    if block.get("type").and_then(Value::as_str) == Some("text") {
                        if let Some(text) = block
                            .get("text")
                            .and_then(Value::as_str)
                            .filter(|t| !t.is_empty())
                        {
                            self.record_reply(text);
                            out.push(PromptSessionEvent::Delta {
                                session_id: self.session_id.clone(),
                                text: text.to_string(),
                            });
                        }
                    }
                }
            }
        } else if event_type == "result" {
            let is_error = value
                .get("is_error")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if !is_error && self.reply.trim().is_empty() {
                if let Some(text) = value
                    .get("result")
                    .and_then(Value::as_str)
                    .filter(|t| !t.trim().is_empty())
                {
                    self.record_reply(text);
                    out.insert(
                        0,
                        PromptSessionEvent::Delta {
                            session_id: self.session_id.clone(),
                            text: text.to_string(),
                        },
                    );
                }
            }
        }
        out
    }

    fn parse_codex(&mut self, value: &Value) -> Vec<PromptSessionEvent> {
        let mut out = Vec::new();
        let event_type = value.get("type").and_then(Value::as_str).unwrap_or("");
        match event_type {
            "thread.started" => {
                if self.thread_id.is_none() {
                    self.thread_id = value
                        .get("thread_id")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                }
            }
            "turn.started" => {
                out.push(PromptSessionEvent::Status {
                    session_id: self.session_id.clone(),
                    phase: "thinking".into(),
                    message: "正在思考…".into(),
                });
            }
            "item.started" => {
                if let Some(item) = value.get("item") {
                    self.codex_item_started(item, &mut out);
                }
            }
            "item.completed" => {
                if let Some(item) = value.get("item") {
                    self.codex_item_completed(item, &mut out);
                }
            }
            "turn.failed" => {
                let msg = value
                    .pointer("/error/message")
                    .or_else(|| value.get("message"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Codex 没有完成这次任务。");
                self.saw_error = true;
                self.last_error = Some(msg.to_string());
                out.push(turn_error(&self.session_id, msg));
            }
            "error" => {
                let msg = value
                    .get("message")
                    .or_else(|| value.pointer("/error/message"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Codex 报错了。");
                self.saw_error = true;
                self.last_error = Some(msg.to_string());
                out.push(turn_error(&self.session_id, msg));
            }
            "turn.completed" => {
                out.push(PromptSessionEvent::Status {
                    session_id: self.session_id.clone(),
                    phase: "done".into(),
                    message: "回复已完成".into(),
                });
            }
            _ => {}
        }
        out
    }

    fn codex_item_started(&self, item: &Value, out: &mut Vec<PromptSessionEvent>) {
        let id = item.get("id").and_then(Value::as_str).unwrap_or("");
        let kind = item.get("type").and_then(Value::as_str).unwrap_or("");
        match kind {
            "command_execution" => {
                let command = item.get("command").and_then(Value::as_str).unwrap_or("");
                out.push(PromptSessionEvent::Status {
                    session_id: self.session_id.clone(),
                    phase: "tool".into(),
                    message: format_tool_status("Bash", command),
                });
                if !id.is_empty() {
                    out.push(PromptSessionEvent::Tool {
                        session_id: self.session_id.clone(),
                        step: Box::new(ToolStep {
                            id: id.to_string(),
                            kind: "terminal".into(),
                            name: "Bash".into(),
                            status: "running".into(),
                            command: command.to_string(),
                            ..Default::default()
                        }),
                    });
                }
            }
            "file_change" => {
                let summary = codex_file_change_summary(item);
                out.push(PromptSessionEvent::Status {
                    session_id: self.session_id.clone(),
                    phase: "tool".into(),
                    message: format_tool_status("Edit", &summary),
                });
                if !id.is_empty() {
                    out.push(PromptSessionEvent::Tool {
                        session_id: self.session_id.clone(),
                        step: Box::new(ToolStep {
                            id: id.to_string(),
                            kind: "edit".into(),
                            name: "Edit".into(),
                            status: "running".into(),
                            path: summary,
                            ..Default::default()
                        }),
                    });
                }
            }
            "mcp_tool_call" => {
                let name = item.get("tool").and_then(Value::as_str).unwrap_or("tool");
                let input = item.get("arguments").cloned().unwrap_or(Value::Null);
                let step = tool_step(id, name, &input);
                out.push(PromptSessionEvent::Status {
                    session_id: self.session_id.clone(),
                    phase: "tool".into(),
                    message: format_tool_status(name, &step.title),
                });
                if !id.is_empty() {
                    out.push(PromptSessionEvent::Tool {
                        session_id: self.session_id.clone(),
                        step: Box::new(step),
                    });
                }
            }
            "web_search" => {
                let query = item.get("query").and_then(Value::as_str).unwrap_or("");
                out.push(PromptSessionEvent::Status {
                    session_id: self.session_id.clone(),
                    phase: "tool".into(),
                    message: format_tool_status("WebSearch", query),
                });
                if !id.is_empty() {
                    out.push(PromptSessionEvent::Tool {
                        session_id: self.session_id.clone(),
                        step: Box::new(ToolStep {
                            id: id.to_string(),
                            kind: "search".into(),
                            name: "WebSearch".into(),
                            status: "running".into(),
                            query: query.to_string(),
                            ..Default::default()
                        }),
                    });
                }
            }
            _ => {}
        }
    }

    fn codex_item_completed(&mut self, item: &Value, out: &mut Vec<PromptSessionEvent>) {
        let id = item.get("id").and_then(Value::as_str).unwrap_or("");
        let kind = item.get("type").and_then(Value::as_str).unwrap_or("");
        match kind {
            "agent_message" => {
                if !id.is_empty() && !self.emitted_codex_messages.insert(id.to_string()) {
                    return;
                }
                if let Some(text) = item
                    .get("text")
                    .and_then(Value::as_str)
                    .filter(|t| !t.is_empty())
                {
                    self.record_reply(text);
                    out.push(PromptSessionEvent::Delta {
                        session_id: self.session_id.clone(),
                        text: text.to_string(),
                    });
                }
            }
            "reasoning" => {
                if let Some(text) = item
                    .get("text")
                    .and_then(Value::as_str)
                    .filter(|t| !t.trim().is_empty())
                {
                    out.push(PromptSessionEvent::Thinking {
                        session_id: self.session_id.clone(),
                        text: text.to_string(),
                    });
                }
            }
            "command_execution" => {
                if id.is_empty() {
                    return;
                }
                let output = item
                    .get("aggregated_output")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let exit_code = item.get("exit_code").and_then(Value::as_i64);
                let failed = item.get("status").and_then(Value::as_str) == Some("failed")
                    || exit_code.is_some_and(|code| code != 0);
                let mut step = tool_step_result(id, output, failed);
                step.exit_code = exit_code;
                out.push(PromptSessionEvent::Tool {
                    session_id: self.session_id.clone(),
                    step: Box::new(step),
                });
            }
            "file_change" => {
                if id.is_empty() {
                    return;
                }
                let failed = item.get("status").and_then(Value::as_str) == Some("failed");
                let summary = codex_file_change_summary(item);
                out.push(PromptSessionEvent::Tool {
                    session_id: self.session_id.clone(),
                    step: Box::new(tool_step_result(id, &summary, failed)),
                });
            }
            "mcp_tool_call" => {
                if id.is_empty() {
                    return;
                }
                let failed = item.get("status").and_then(Value::as_str) == Some("failed")
                    || item.get("error").is_some_and(|v| !v.is_null());
                let output = item
                    .pointer("/error/message")
                    .or_else(|| item.pointer("/result/content/0/text"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                out.push(PromptSessionEvent::Tool {
                    session_id: self.session_id.clone(),
                    step: Box::new(tool_step_result(id, output, failed)),
                });
            }
            "error" => {
                if let Some(msg) = item
                    .get("message")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    self.saw_error = true;
                    self.last_error = Some(msg.to_string());
                    out.push(turn_error(&self.session_id, msg));
                }
            }
            _ => {}
        }
    }
}

fn codex_file_change_summary(item: &Value) -> String {
    item.get("changes")
        .and_then(Value::as_array)
        .map(|changes| {
            changes
                .iter()
                .filter_map(|c| c.get("path").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_assistant_text_and_tools_emit_without_partial_messages() {
        let mut parser = SandboxParser::new("claude-code", "ps-1");
        let events = parser.push_stdout(
            r#"{"type":"assistant","session_id":"s1","message":{"content":[{"type":"text","text":"先看下目录。"},{"type":"tool_use","id":"tu-1","name":"Bash","input":{"command":"ls"}}]}}"#,
        );
        assert_eq!(parser.thread_id.as_deref(), Some("s1"));
        assert!(events.iter().any(|e| matches!(e, PromptSessionEvent::Tool { step, .. } if step.id == "tu-1" && step.status == "running")));
        assert!(events.iter().any(
            |e| matches!(e, PromptSessionEvent::Delta { text, .. } if text == "先看下目录。")
        ));

        let res = parser.push_stdout(
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"tu-1","content":"README.md","is_error":false}]}}"#,
        );
        assert!(res.iter().any(|e| matches!(e, PromptSessionEvent::Tool { step, .. } if step.id == "tu-1" && step.status == "done" && step.output.contains("README.md"))));
    }

    #[test]
    fn claude_stream_event_does_not_duplicate_assistant_text() {
        let mut parser = SandboxParser::new("claude-code", "ps-1");
        let first = parser.push_stdout(
            r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"hello"}}}"#,
        );
        assert!(first
            .iter()
            .any(|e| matches!(e, PromptSessionEvent::Delta { text, .. } if text == "hello")));
        let second = parser.push_stdout(
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"hello"}]}}"#,
        );
        assert!(!second
            .iter()
            .any(|e| matches!(e, PromptSessionEvent::Delta { .. })));
        assert_eq!(parser.reply, "hello");
    }

    #[test]
    fn codex_exec_json_emits_tools_reply_and_failure() {
        let mut parser = SandboxParser::new("codex", "ps-2");
        let started = parser.push_stdout(
            r#"{"type":"item.started","item":{"id":"i1","type":"command_execution","command":"cargo test","status":"in_progress"}}"#,
        );
        assert!(started.iter().any(|e| matches!(e, PromptSessionEvent::Tool { step, .. } if step.id == "i1" && step.status == "running")));

        let done = parser.push_stdout(
            r#"{"type":"item.completed","item":{"id":"i1","type":"command_execution","aggregated_output":"ok","exit_code":0,"status":"completed"}}"#,
        );
        assert!(done.iter().any(|e| matches!(e, PromptSessionEvent::Tool { step, .. } if step.id == "i1" && step.status == "done" && step.output == "ok")));

        let msg = parser.push_stdout(
            r#"{"type":"item.completed","item":{"id":"i2","type":"agent_message","text":"测试全过了。"}}"#,
        );
        assert!(msg.iter().any(
            |e| matches!(e, PromptSessionEvent::Delta { text, .. } if text == "测试全过了。")
        ));

        let failed = parser.push_stdout(r#"{"type":"turn.failed","error":{"message":"boom"}}"#);
        assert!(parser.saw_error);
        assert!(failed
            .iter()
            .any(|e| matches!(e, PromptSessionEvent::TurnError { .. })));
    }

    #[test]
    fn runtime_footer_records_exit_code_and_emits_nothing() {
        let mut parser = SandboxParser::new("claude-code", "ps-3");
        let events = parser.push_stdout(r#"{"type":"runtime","exit_code":2}"#);
        assert!(events.is_empty());
        assert_eq!(parser.runtime_exit_code, Some(2));
    }
}
