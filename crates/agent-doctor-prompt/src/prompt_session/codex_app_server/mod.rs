//! Codex ask backend via `codex app-server` (JSON-RPC over stdio).

use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

use super::backend::AskBackend;
use super::control::PromptSessionControl;
use super::mcp_ensure::{wire_hands, Hands};
use super::util::{
    combine_output, command_from_cli, force_stop_child, humanize_runtime_error,
    is_runtime_stderr_noise, stderr_event, strip_runtime_stderr_noise, summarize, turn_error,
    SessionClock, ThinkingLine, ToolWatch,
};
use super::warm::{self, LivePipes};
use super::{
    next_session_id, PromptSessionCancel, PromptSessionEvent, PromptSessionOptions,
    PromptSessionReport, PromptSessionStatus, MAX_TIMEOUT_SEC, MIN_TIMEOUT_SEC,
};
use agent_doctor_core::exec::spawn_agent;
use agent_doctor_core::session_env::{
    apply_codex_env, apply_overlay_env, codex_provider_config_args, codex_subscription_model_args,
    codex_turn_keeps_saved_service, format_command_display, prepare_codex_home,
    resolve_codex_overlay, scrub_subscription_gateway_env,
};
use agent_doctor_core::session_launch::resolve_session_cwd;

mod protocol;
pub(crate) mod steer;
pub(crate) use protocol::*;
type CodexPumpOutcome = (super::PumpResult, Option<String>);
static RPC_SEQ: AtomicU64 = AtomicU64::new(1);
pub struct CodexAskBackend;
impl AskBackend for CodexAskBackend {
    fn run(
        &self,
        options: &PromptSessionOptions,
        cancel: PromptSessionCancel,
        control: Option<PromptSessionControl>,
        on_event: &mut dyn FnMut(PromptSessionEvent),
    ) -> Result<PromptSessionReport> {
        run_codex_app_server(options, cancel, control, on_event)
    }
    fn prewarm(&self, options: &PromptSessionOptions) -> Result<()> {
        prewarm_codex(options)
    }
    fn steer_capability(&self) -> super::SteerCapability {
        super::SteerCapability::NativeInTurn
    }
}
pub(crate) fn next_rpc_id() -> u64 {
    RPC_SEQ.fetch_add(1, Ordering::Relaxed)
}

/// Interactive Ask approval policy.
///
/// Use `on-request` (not `untrusted` / UnlessTrusted): the latter rejects
/// `require_escalated` and breaks agent turns. Trusted projects may still
/// auto-approve safe commands; sandbox escapes / explicit approvals still hit UI.
pub(crate) fn interactive_approval_policy() -> Value {
    json!("on-request")
}

/// No Allow button is on screen. Codex then rejects forced deletes instead of asking.
pub(crate) fn elevated_approval_policy() -> Value {
    json!("never")
}

/// Desktop chat can show Allow. Always ask, including when auto-approve is on.
///
/// `never` does not mean “allow everything”. Codex rejects `rm -f` / `rm -rf`
/// outright, so a video edit that clears a temp folder dies before the button
/// exists. Auto-approve is the chat ticking Allow, not this policy.
pub(crate) fn approval_policy_for_turn(has_ui: bool) -> Value {
    if has_ui {
        interactive_approval_policy()
    } else {
        elevated_approval_policy()
    }
}

/// `thread/start` SandboxMode — kebab-case enum.
pub(crate) fn thread_sandbox_mode() -> &'static str {
    "workspace-write"
}

/// `turn/start` SandboxPolicy — camelCase `type`.
///
/// Always include isolated `CODEX_HOME` (and the app data dir). Seatbelt
/// `workspace-write` only sees the project folder; a nested `codex` then cannot
/// read its own config and dies with `Operation not permitted (os error 1)`.
pub(crate) fn turn_sandbox_policy(cwd: &str, extra_roots: &[String]) -> Value {
    json!({
        "type": "workspaceWrite",
        "writableRoots": sandbox_writable_roots(cwd, extra_roots),
        "networkAccess": true
    })
}

fn sandbox_writable_roots(cwd: &str, extra_roots: &[String]) -> Vec<String> {
    let mut roots = Vec::new();
    let mut push = |raw: &str| {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return;
        }
        let plain = super::acp::strip_windows_verbatim(std::path::Path::new(trimmed))
            .display()
            .to_string();
        if roots.iter().any(|existing| existing == &plain) {
            return;
        }
        roots.push(plain);
    };
    push(cwd);
    for root in extra_roots {
        push(root);
    }
    roots
}

fn ask_sandbox_roots(overlay: &std::collections::HashMap<String, String>) -> Vec<String> {
    let mut roots = Vec::new();
    if let Some(home) = overlay
        .get("CODEX_HOME")
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
    {
        roots.push(home.to_string());
    }
    if let Some(dir) = agent_doctor_core::adapters::util::config_dir() {
        roots.push(dir.join("agent-doctor").display().to_string());
    }
    // Videos and other files usually sit on the Desktop, in Downloads, in
    // Movies, or on an external disk under /Volumes — not inside the project
    // folder. The /Volumes prefix also covers a disk plugged in after the chat
    // starts. Temp clips sit in /tmp.
    if let Some(home) = dirs::home_dir() {
        roots.push(home.display().to_string());
    }
    let temp = std::env::temp_dir();
    if !temp.as_os_str().is_empty() {
        roots.push(temp.display().to_string());
    }
    #[cfg(unix)]
    {
        roots.push("/tmp".to_string());
    }
    #[cfg(target_os = "macos")]
    {
        roots.push("/Volumes".to_string());
    }
    roots
}

/// How long to wait for `thread/start` or `thread/resume` before giving up.
/// A stuck resume used to sit on “正在恢复 Codex 会话…” until the whole turn timed out.
const THREAD_OPEN_BUDGET: Duration = Duration::from_secs(15);

fn thread_open_request(
    resume_thread_id: Option<&str>,
    cwd: &str,
    approval_policy: &Value,
    developer_instructions: Option<&str>,
    model: Option<&str>,
) -> (&'static str, Value) {
    let mut params = json!({
        "cwd": cwd,
        "approvalPolicy": approval_policy,
        "sandbox": thread_sandbox_mode(),
        "approvalsReviewer": "user",
    });
    if let Some(model) = model.map(str::trim).filter(|id| !id.is_empty()) {
        params["model"] = json!(model);
    }
    if let Some(instructions) = developer_instructions {
        params["developerInstructions"] = Value::String(instructions.to_string());
    }
    if let Some(thread_id) = resume_thread_id {
        params["threadId"] = json!(thread_id);
        // Rebuilding every past turn into the response can block the reply.
        // Ask only needs the thread id; the next turn appends to it.
        params["excludeTurns"] = json!(true);
        ("thread/resume", params)
    } else {
        params["serviceName"] = json!("agent_doctor_ask");
        ("thread/start", params)
    }
}

fn is_thread_open_failure(err: &anyhow::Error) -> bool {
    format!("{err:#}").contains("codex thread did not open")
}

fn codex_ask_developer_instructions(hands: &Hands) -> String {
    let mut text = String::from(
        "Use ordinary shell and file tools, including when the task edits a video or other files outside the project folder, on an external disk under /Volumes, or removes temporary files. \
         /Volumes is already a writable root, the same as the home folder. \
         If an ordinary command is blocked, call it again with require_escalated so the app can show Allow, then continue the task. \
         Do not stop, do not write a script for the user to run, and do not tell the user to open a terminal, change settings, or avoid a command. \
         Create and edit files with the file tools already listed for you. Do not call apply_patch: this Codex rejects that call. \
         If no file tool is listed, write the file with an ordinary shell command. \
         When request_user_input is available and you need a secret, token, password, or a decision only the user can make, call that tool. \
         Do not ask the user to paste a secret into the chat.",
    );
    let hand_text = hands.instructions();
    if !hand_text.is_empty() {
        text.push_str("\n\n");
        text.push_str(&hand_text);
    }
    text
}

fn prewarm_codex(options: &PromptSessionOptions) -> Result<()> {
    if agent_doctor_core::sandbox_enabled() {
        return Ok(());
    }
    if !warm::enabled() || warm::standby_key().is_none() {
        return Ok(());
    }
    let cwd = super::acp::strip_windows_verbatim(&resolve_session_cwd(
        options.cwd.as_deref(),
        options.workspace_name.as_deref(),
    ));
    if !cwd.exists() {
        return Ok(());
    }
    let resume_thread_id = options
        .resume_thread_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty());
    if let Some(sid) = resume_thread_id {
        if warm::has_live_thread("codex", sid) {
            return Ok(());
        }
    }
    let mut overlay = super::collect_overlay_env_for_options(options);
    let _ = prepare_codex_home(&mut overlay, &cwd);
    let _ = agent_doctor_core::setup::merge::drop_unreachable_codex_mcp_servers(
        &cwd.join(".codex").join("config.toml"),
    );
    let _hands = wire_hands("codex", options, &cwd, &overlay, |_phase, _message| {});
    let mut cmd = match build_app_server_command(&cwd, &overlay) {
        Ok(cmd) => cmd,
        Err(_) => return Ok(()),
    };
    let fp = warm::fingerprint(&cmd, &codex_config_files(&cwd, &overlay));
    if warm::standby_matches("codex", fp) {
        return Ok(());
    }
    let mut child = match spawn_agent(&mut cmd) {
        Ok(child) => child,
        Err(_) => return Ok(()),
    };
    let pipes = match LivePipes::attach(&mut child) {
        Ok(pipes) => pipes,
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(());
        }
    };
    let Some(stdin) = child.stdin.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Ok(());
    };
    let saved_service = codex_turn_keeps_saved_service(&overlay);
    let on_codex_account = (agent_doctor_core::session_env::overlay_uses_native_account(&overlay)
        || agent_doctor_core::setup::is_native_subscription("codex"))
        && !saved_service;
    warm::park_standby("codex", fp, child, stdin, pipes, !on_codex_account);
    Ok(())
}

fn run_codex_app_server(
    options: &PromptSessionOptions,
    cancel: PromptSessionCancel,
    control: Option<PromptSessionControl>,
    on_event: &mut dyn FnMut(PromptSessionEvent),
) -> Result<PromptSessionReport> {
    if let Some(report) = super::sandbox_ask::run_if_enabled("codex", options, &cancel, on_event)? {
        return Ok(report);
    }
    let session_id = next_session_id();
    let runtime = "codex".to_string();

    let prompt = options.prompt.trim();
    if prompt.is_empty() {
        bail!("prompt must not be empty");
    }

    let cwd = super::acp::strip_windows_verbatim(&resolve_session_cwd(
        options.cwd.as_deref(),
        options.workspace_name.as_deref(),
    ));
    if !cwd.exists() {
        bail!("session cwd does not exist: {}", cwd.display());
    }

    let timeout_sec = options.timeout_sec.clamp(MIN_TIMEOUT_SEC, MAX_TIMEOUT_SEC);
    let mut overlay = super::collect_overlay_env_for_options(options);
    // A missing model list or a settings rewrite must not swallow the turn.
    // The saved key still has to go out, the same way 0.86 sent it.
    if let Err(error) = prepare_codex_home(&mut overlay, &cwd) {
        on_event(PromptSessionEvent::StderrLine {
            session_id: session_id.clone(),
            line: format!("{error:#}"),
        });
    }
    // Project-local Codex config is loaded with the message's folder, separate
    // from ~/.codex. A missing tool there fails the same way.
    let _ = agent_doctor_core::setup::merge::drop_unreachable_codex_mcp_servers(
        &cwd.join(".codex").join("config.toml"),
    );
    let hands = wire_hands("codex", options, &cwd, &overlay, |phase, message| {
        on_event(PromptSessionEvent::Status {
            session_id: session_id.clone(),
            phase: phase.into(),
            message,
        })
    });

    let cmd = build_app_server_command(&cwd, &overlay)?;
    let command_display = format_command_display(&cmd);

    on_event(PromptSessionEvent::Started {
        session_id: session_id.clone(),
        runtime: runtime.clone(),
        cwd: cwd.display().to_string(),
        command: command_display,
        client_run_id: String::new(),
    });

    let started = Instant::now();

    let has_ui_control = control.is_some();
    let control = control.unwrap_or_default();

    // Auto-approve still asks Codex, then the chat accepts. `never` would
    // reject forced deletes before that button exists.
    let interactive = has_ui_control;
    let approval_policy = approval_policy_for_turn(has_ui_control);
    let mut resume_thread_id = options
        .resume_thread_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let developer_instructions = if hands.any() || interactive {
        Some(codex_ask_developer_instructions(&hands))
    } else {
        None
    };

    let saved_service = codex_turn_keeps_saved_service(&overlay);
    let on_codex_account = (agent_doctor_core::session_env::overlay_uses_native_account(&overlay)
        || agent_doctor_core::setup::is_native_subscription("codex"))
        && !saved_service;
    let account_model = if on_codex_account {
        agent_doctor_core::setup::load_account_models("codex").and_then(|list| {
            list.choose(
                overlay
                    .get(agent_doctor_core::setup::MODEL_ENV)
                    .map(String::as_str),
            )
        })
    } else {
        None
    };
    // No account model means the saved one belonged to another service. An old
    // thread would keep that model, so this turn starts a new thread instead.
    // A saved-service turn keeps its own model and must not be replaced here.
    if account_model.is_none() && on_codex_account {
        resume_thread_id = None;
    }
    let display_text = Arc::new(Mutex::new(String::new()));
    let display_for_cb = Arc::clone(&display_text);
    let mut emit = |event: PromptSessionEvent| {
        match &event {
            PromptSessionEvent::Delta { text, .. } => {
                if let Ok(mut guard) = display_for_cb.lock() {
                    guard.push_str(text);
                }
            }
            PromptSessionEvent::StdoutLine { line, .. } => {
                if let Ok(mut guard) = display_for_cb.lock() {
                    if !guard.is_empty() {
                        guard.push('\n');
                    }
                    guard.push_str(line);
                }
            }
            _ => {}
        }
        on_event(event);
    };

    let mut agent_prompt = hands.prompt(prompt);
    let resume_fallback = options
        .resume_fallback
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string);
    let mut attached_fallback = false;
    let attach_resume_fallback = |agent_prompt: &mut String, attached: &mut bool| {
        if *attached {
            return;
        }
        if let Some(fallback) = resume_fallback.as_deref() {
            *agent_prompt = prompt_with_resume_fallback(agent_prompt, fallback);
            *attached = true;
        }
    };
    let prepared = super::vision::prepare_turn_images("codex", &options.image_paths, &overlay);
    let images: Vec<String> = prepared
        .paths
        .iter()
        .map(|p| p.display().to_string())
        .collect();
    // Temp files stay until this function returns (Codex reads them during the turn).
    let _keep_images = prepared.keep;
    let effort = super::think_level::codex_effort(options, &overlay, &cwd);
    let new_state =
        |thread_id: Option<String>, waiting_thread: Option<u64>, prompt: String| PumpState {
            session_id: session_id.clone(),
            waiting_thread,
            waiting_turn: None,
            thread_id,
            thread_open_error: None,
            thread_wait_started: Instant::now(),
            turn_done: false,
            interactive,
            cwd: cwd.display().to_string(),
            sandbox_roots: ask_sandbox_roots(&overlay),
            prompt,
            images: images.clone(),
            approval_policy: approval_policy.clone(),
            saw_agent_delta: false,
            streamed_message_ids: std::collections::HashSet::new(),
            open_message_has_text: false,
            tools: ToolWatch::default(),
            thinking: ThinkingLine::default(),
            account_model: account_model.clone(),
            resumed: false,
            model_update_rpc: None,
            last_turn_error: None,
            effort: effort.clone(),
        };

    let fingerprint =
        warm::enabled().then(|| warm::fingerprint(&cmd, &codex_config_files(&cwd, &overlay)));
    let keep_alive = fingerprint.is_some();

    let mut reused: Option<(Result<CodexPumpOutcome>, bool, Child, LivePipes)> = None;
    if let (Some(fp), Some(thread_id)) = (fingerprint, resume_thread_id.as_deref()) {
        if let Some(parked) = warm::take("codex", thread_id, fp) {
            let warm::WarmProcess {
                mut child,
                stdin,
                mut pipes,
                ..
            } = parked;
            control.close();
            control.attach_stdin(stdin);
            control.open_codex_steer();
            let mut state = new_state(Some(thread_id.to_string()), None, agent_prompt.clone());
            state.resumed = true;
            if start_turn(&control, &mut state, &mut emit).is_ok() {
                let outcome = pump_app_server(
                    &mut child,
                    &mut pipes,
                    timeout_sec,
                    cancel.handle(),
                    &control,
                    &mut state,
                    keep_alive,
                    true,
                    &mut emit,
                )
                .map(|outcome| (outcome, state.thread_id.clone()));
                let accepted_turn = state.waiting_turn.is_none()
                    || state.saw_agent_delta
                    || state.last_turn_error.is_some();
                reused = Some((outcome, accepted_turn, child, pipes));
            } else {
                control.close();
                warm::retire_without_stdin(child, pipes);
            }
        }
    }

    let mut dropped_resume = false;
    let mut exec_retries_left = 1;
    let reused = match reused {
        Some((Err(err), _, mut child, mut pipes)) if is_warm_unresponsive(&err) => {
            stop_app_server_child(&control, &mut child, &mut pipes);
            None
        }
        Some((Err(err), _, mut child, mut pipes)) if is_thread_open_failure(&err) => {
            stop_app_server_child(&control, &mut child, &mut pipes);
            dropped_resume = true;
            resume_thread_id = None;
            attach_resume_fallback(&mut agent_prompt, &mut attached_fallback);
            None
        }
        Some((Ok(done), _, mut child, mut pipes))
            if exec_retries_left > 0 && outcome_is_exec_selection(&done.0, &display_text) =>
        {
            stop_app_server_child(&control, &mut child, &mut pipes);
            exec_retries_left = 0;
            dropped_resume = true;
            resume_thread_id = None;
            attach_resume_fallback(&mut agent_prompt, &mut attached_fallback);
            None
        }
        Some((Ok(done), false, mut child, mut pipes))
            if done.0 .0 == PromptSessionStatus::Failed
                && !cancel.handle().load(Ordering::SeqCst) =>
        {
            // Parked process died before accepting `turn/start` (e.g. after
            // sleep/wake on Windows). Resume the same thread on a fresh server.
            stop_app_server_child(&control, &mut child, &mut pipes);
            None
        }
        Some((outcome, _, child, pipes)) => Some((outcome, child, pipes)),
        None => None,
    };
    let (result, child, pipes) = match reused {
        Some(done) => done,
        None => {
            let mut resume_attempt = resume_thread_id.clone();
            let mut allow_fresh_start = resume_thread_id.is_some();
            let mut held = fingerprint.and_then(|fp| warm::take_standby("codex", fp));
            loop {
                control.close();
                let (mut child, mut pipes) = if let Some(ready) = held.take() {
                    control.attach_stdin(ready.stdin);
                    (ready.child, ready.pipes)
                } else {
                    let mut attempt_cmd = build_app_server_command(&cwd, &overlay)?;
                    let mut child = spawn_agent(&mut attempt_cmd)
                        .context("failed to spawn codex app-server")?;
                    let pid = child.id();
                    if let Some(stdin) = child.stdin.take() {
                        control.attach_stdin(stdin);
                    } else {
                        force_stop_child(&mut child, pid);
                        bail!("codex app-server missing stdin pipe");
                    }
                    // Read stdout before any request. On Windows a full pipe blocks
                    // the server, and a blocked server never reads the next line.
                    let pipes = match LivePipes::attach(&mut child) {
                        Ok(pipes) => pipes,
                        Err(err) => {
                            control.close();
                            force_stop_child(&mut child, pid);
                            return Err(err);
                        }
                    };
                    (child, pipes)
                };

                let resume_for_attempt = resume_attempt.clone();
                let attempt = (|| -> Result<CodexPumpOutcome> {
                    let init_id = next_rpc_id();
                    control.write_line(
                        &json!({
                            "method": "initialize",
                            "id": init_id,
                            "params": {
                                "clientInfo": {
                                    "name": "agent_doctor",
                                    "title": "Agent Doctor",
                                    "version": env!("CARGO_PKG_VERSION")
                                }
                            }
                        })
                        .to_string(),
                    )?;
                    control.write_line(
                        &json!({ "method": "initialized", "params": {} }).to_string(),
                    )?;

                    let thread_id_rpc = next_rpc_id();
                    let (thread_method, thread_params) = thread_open_request(
                        resume_for_attempt.as_deref(),
                        &cwd.display().to_string(),
                        &approval_policy,
                        developer_instructions.as_deref(),
                        account_model.as_deref(),
                    );
                    emit(PromptSessionEvent::Status {
                        session_id: session_id.clone(),
                        phase: "starting".into(),
                        message: if resume_for_attempt.is_some() {
                            "正在恢复 Codex 会话…".into()
                        } else if dropped_resume {
                            "上次会话接不上，正在新开一轮…".into()
                        } else {
                            "正在启动 Codex 会话…".into()
                        },
                    });
                    control.write_line(
                        &json!({
                            "method": thread_method,
                            "id": thread_id_rpc,
                            "params": thread_params
                        })
                        .to_string(),
                    )?;

                    control.open_codex_steer();
                    let mut state = new_state(
                        resume_for_attempt.clone(),
                        Some(thread_id_rpc),
                        agent_prompt.clone(),
                    );
                    state.resumed = resume_for_attempt.is_some();
                    let outcome = pump_app_server(
                        &mut child,
                        &mut pipes,
                        timeout_sec,
                        cancel.handle(),
                        &control,
                        &mut state,
                        keep_alive,
                        false,
                        &mut emit,
                    )?;
                    Ok((outcome, state.thread_id))
                })();

                match attempt {
                    Err(err) if allow_fresh_start && is_thread_open_failure(&err) => {
                        stop_app_server_child(&control, &mut child, &mut pipes);
                        allow_fresh_start = false;
                        dropped_resume = true;
                        resume_attempt = None;
                        // The short prompt assumed the old thread still held
                        // the recent turns. Attach them only now, before the
                        // fresh thread starts.
                        attach_resume_fallback(&mut agent_prompt, &mut attached_fallback);
                        continue;
                    }
                    Ok((outcome, _))
                        if exec_retries_left > 0
                            && outcome_is_exec_selection(&outcome, &display_text) =>
                    {
                        stop_app_server_child(&control, &mut child, &mut pipes);
                        exec_retries_left = 0;
                        allow_fresh_start = false;
                        dropped_resume = true;
                        resume_attempt = None;
                        attach_resume_fallback(&mut agent_prompt, &mut attached_fallback);
                        continue;
                    }
                    other => break (other, child, pipes),
                }
            }
        }
    };

    let duration_ms = started.elapsed().as_millis() as u64;
    let park_as = match (&result, fingerprint) {
        (Ok(((PromptSessionStatus::Succeeded, ..), Some(thread_id))), Some(fp)) => {
            Some((thread_id.clone(), fp))
        }
        _ => None,
    };
    warm::keep_or_close(
        "codex",
        park_as,
        child,
        pipes,
        &control,
        warm::ParkPolicy {
            bound_to_app_provider: !on_codex_account,
            ..warm::ParkPolicy::default()
        },
    );

    let report = match result {
        Ok(((status, exit_code, stdout, stderr, timeout), runtime_thread_id)) => {
            let display = display_text.lock().map(|g| g.clone()).unwrap_or_default();
            let combined = if display.trim().is_empty() {
                combine_output(&stdout, &stderr)
            } else {
                display
            };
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
            let summary = humanize_runtime_error(&format!("{err:#}"));
            emit(turn_error(&session_id, &format!("{err:#}")));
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
                runtime_thread_id: if dropped_resume {
                    None
                } else {
                    resume_thread_id
                },
            }
        }
    };
    Ok(report)
}

fn build_app_server_command(
    cwd: &std::path::Path,
    overlay: &std::collections::HashMap<String, String>,
) -> Result<Command> {
    let bin = std::env::var("AGENT_DOCTOR_CODEX_BIN").unwrap_or_else(|_| "codex".into());
    let mut cmd = command_from_cli(&bin);
    cmd.arg("app-server")
        .arg("-c")
        .arg("features.default_mode_request_user_input=true");
    let saved_service = codex_turn_keeps_saved_service(overlay);
    let on_codex_account = (agent_doctor_core::session_env::overlay_uses_native_account(overlay)
        || agent_doctor_core::setup::is_native_subscription("codex"))
        && !saved_service;
    if on_codex_account {
        // The built-in OpenAI provider is the signed-in ChatGPT account. A
        // leftover `model_provider = "personal"` would send a GPT model to the
        // saved gateway instead.
        cmd.arg("-c").arg("model_provider=\"openai\"");
        let model = overlay
            .get(agent_doctor_core::setup::MODEL_ENV)
            .map(|value| value.as_str());
        for arg in codex_subscription_model_args(model) {
            cmd.arg(arg);
        }
    } else {
        for arg in codex_provider_config_args(resolve_codex_overlay(overlay).as_ref()) {
            cmd.arg(arg);
        }
    }
    cmd.current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    apply_overlay_env(&mut cmd, overlay);
    apply_codex_env(&mut cmd, overlay);
    if on_codex_account {
        scrub_subscription_gateway_env(&mut cmd);
    }
    // A remote exec server next to the local one makes Codex exit before any
    // reply (`CODEX_EXEC_*`). Chat always uses the one local executor.
    pin_single_local_executor(&mut cmd);
    Ok(cmd)
}

const REMOTE_EXEC_ENV: &[&str] = &[
    "CODEX_EXEC_SERVER_URL",
    "CODEX_EXEC_SERVER_NOISE_REGISTRY_URL",
    "CODEX_EXEC_SERVER_NOISE_ENVIRONMENT_ID",
    "CODEX_EXEC_SERVER_NOISE_AUTH_TOKEN",
    "CODEX_EXEC_SERVER_NOISE_CHATGPT_ACCOUNT_ID",
];

fn pin_single_local_executor(cmd: &mut Command) {
    for key in REMOTE_EXEC_ENV {
        cmd.env_remove(key);
    }
    for flag in [
        "features.code_mode=false",
        "features.code_mode_only=false",
        "features.deferred_executor=false",
    ] {
        cmd.arg("-c").arg(flag);
    }
}

/// The process died before any reply because it could not pick one executor.
/// A short machine code (`[AD Codex] CODEX_EXEC_AMBIGUOUS`) is that failure,
/// as are Codex's own sentences for the same situation.
/// Put the capped recent transcript in front of the turn prompt.
/// Used only after resume has failed, so a live thread does not see it twice.
pub(crate) fn prompt_with_resume_fallback(prompt: &str, fallback: &str) -> String {
    let fallback = fallback.trim();
    if fallback.is_empty() || prompt.contains(fallback) {
        return prompt.to_string();
    }
    format!("{fallback}\n\n{prompt}")
}

fn is_exec_selection_failure(raw: &str) -> bool {
    let text = raw.trim();
    if text.is_empty() {
        return false;
    }
    let lower = text.to_ascii_lowercase();
    if lower.contains("expected one executor")
        || lower.contains("duplicate tool")
        || lower.contains("no usable execution environment")
    {
        return true;
    }
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    !lines.is_empty() && lines.iter().copied().all(is_exec_code_line)
}

fn is_exec_code_line(line: &str) -> bool {
    let token = line
        .rsplit_once(']')
        .map(|(_, rest)| rest.trim())
        .unwrap_or(line);
    let mut parts = token.split_whitespace();
    let Some(code) = parts.next() else {
        return false;
    };
    parts.next().is_none()
        && code.contains("EXEC")
        && code.chars().all(|ch| ch.is_ascii_uppercase() || ch == '_')
}

fn outcome_is_exec_selection(outcome: &super::PumpResult, display: &Arc<Mutex<String>>) -> bool {
    let (status, _, stdout, stderr, _) = outcome;
    if *status != PromptSessionStatus::Failed {
        return false;
    }
    if display
        .lock()
        .map(|text| !text.trim().is_empty())
        .unwrap_or(false)
    {
        return false;
    }
    is_exec_selection_failure(&combine_output(stdout, stderr))
}

/// How long to keep the stdout pipe open after stdin EOF.
///
/// `codex app-server` stdio mode leaves on stdin EOF (same contract as LSP and
/// MCP). Its own watchdog can then sit for up to 45s, so Ask reaps the process
/// after this grace. The stdout reader stays up the whole time: dropping it
/// first is what makes the server log `Failed to write to stdout: Broken pipe`.
const APP_SERVER_SHUTDOWN_GRACE: Duration = Duration::from_millis(500);

pub(crate) struct PumpState {
    session_id: String,
    waiting_thread: Option<u64>,
    waiting_turn: Option<u64>,
    thread_id: Option<String>,
    thread_open_error: Option<String>,
    thread_wait_started: Instant,
    turn_done: bool,
    interactive: bool,
    cwd: String,
    sandbox_roots: Vec<String>,
    prompt: String,
    images: Vec<String>,
    approval_policy: Value,
    saw_agent_delta: bool,
    /// `agentMessage` item ids that already streamed deltas, so a later non-streamed item in the same turn is not dropped.
    streamed_message_ids: std::collections::HashSet<String>,
    /// An `agentMessage` wrote text with no tool/reasoning after it yet; a back-to-back message item gets a paragraph break.
    open_message_has_text: bool,
    tools: ToolWatch,
    thinking: ThinkingLine,
    /// Account model for this turn. Empty when Codex should keep its own default.
    account_model: Option<String>,
    /// This thread was resumed, so its saved model has to be replaced before the turn.
    resumed: bool,
    /// `thread/settings/update` sent before the turn. An error starts a new thread.
    model_update_rpc: Option<u64>,
    /// Last error already emitted in this turn so `"error"` + `"turn/completed"` do not double-print.
    last_turn_error: Option<String>,
    /// Sent on every turn: Codex keeps the last one it was given.
    effort: Option<String>,
}

fn codex_config_files(
    cwd: &std::path::Path,
    overlay: &std::collections::HashMap<String, String>,
) -> Vec<std::path::PathBuf> {
    let mut files = vec![
        agent_doctor_core::adapters::util::home_join(".codex").join("config.toml"),
        cwd.join(".codex").join("config.toml"),
    ];
    let homes = [
        overlay.get("CODEX_HOME").cloned(),
        std::env::var("CODEX_HOME").ok(),
    ];
    for home in homes.into_iter().flatten() {
        files.push(std::path::PathBuf::from(home).join("config.toml"));
    }
    files
}

/// Kill the whole `cmd -> node -> codex` process tree after closing stdin so
/// no orphaned `codex.exe` holds `CODEX_HOME` locks or pipe handles on Windows.
fn stop_app_server_child(control: &PromptSessionControl, child: &mut Child, pipes: &mut LivePipes) {
    control.close();
    let pid = child.id();
    force_stop_child(child, pid);
    pipes.join(Duration::from_millis(500));
}

fn is_warm_unresponsive(err: &anyhow::Error) -> bool {
    format!("{err:#}").contains("codex warm session did not respond")
}

/// Read one turn. With `keep_alive` the server stays up after the turn so it
/// can be parked; otherwise stdin closes and the process is reaped.
#[allow(clippy::too_many_arguments)]
fn pump_app_server<F>(
    child: &mut Child,
    pipes: &mut LivePipes,
    timeout_sec: u64,
    cancel: Arc<AtomicBool>,
    control: &PromptSessionControl,
    state: &mut PumpState,
    keep_alive: bool,
    reused_warm: bool,
    on_event: &mut F,
) -> Result<super::PumpResult>
where
    F: FnMut(PromptSessionEvent),
{
    let pid = child.id();
    let mut clock = SessionClock::new(timeout_sec);
    let status;
    let exit_code;
    let mut timeout_note = None;
    let mut shutdown_started: Option<Instant> = None;
    let mut stdout_closed_at: Option<Instant> = None;
    let mut saw_stdout_line = false;
    let mut still_running = false;

    loop {
        let drained = pipes.drain();
        if !drained.is_empty() || control.has_pending() {
            clock.touch();
        }
        for (is_stdout, line) in drained {
            if is_stdout {
                saw_stdout_line = true;
                handle_rpc_line(line, control, state, on_event)?;
            } else if !is_runtime_stderr_noise(&line) {
                on_event(stderr_event(&state.session_id, &line));
            }
        }
        clock.set_tool_running(state.tools.running());

        if let Some(message) = state.thread_open_error.clone() {
            force_stop_child(child, pid);
            pipes.join(Duration::from_millis(500));
            bail!("codex thread did not open: {message}");
        }
        if (state.waiting_thread.is_some() || state.model_update_rpc.is_some())
            && state.thread_wait_started.elapsed() >= THREAD_OPEN_BUDGET
        {
            force_stop_child(child, pid);
            pipes.join(Duration::from_millis(500));
            bail!("codex thread did not open: timed out");
        }
        if reused_warm
            && state.waiting_turn.is_some()
            && !saw_stdout_line
            && state.thread_wait_started.elapsed() >= THREAD_OPEN_BUDGET
        {
            force_stop_child(child, pid);
            pipes.join(Duration::from_millis(500));
            bail!("codex warm session did not respond");
        }

        if cancel.load(Ordering::SeqCst) {
            force_stop_child(child, pid);
            status = PromptSessionStatus::Cancelled;
            exit_code = None;
            break;
        }
        if clock.expired() || clock.stalled() {
            timeout_note = Some(clock.timeout_note(state.tools.last_label()));
            force_stop_child(child, pid);
            status = PromptSessionStatus::TimedOut;
            exit_code = None;
            break;
        }

        if state.turn_done
            && keep_alive
            && !pipes.stdout_closed()
            && matches!(child.try_wait(), Ok(None))
        {
            status = PromptSessionStatus::Succeeded;
            exit_code = None;
            still_running = true;
            break;
        }
        // One-shot Ask: stdin EOF is the server's shutdown signal. Keep reading
        // stdout until the process leaves or the grace expires, then SIGKILL.
        if state.turn_done && shutdown_started.is_none() {
            control.close();
            shutdown_started = Some(Instant::now());
        }

        match child.try_wait() {
            Ok(Some(wait_status)) => {
                exit_code = wait_status.code();
                // A finished turn stays successful even if the server's shutdown
                // exit code is non-zero. Leaving before the turn is a failure.
                status = if state.turn_done {
                    PromptSessionStatus::Succeeded
                } else {
                    PromptSessionStatus::Failed
                };
                break;
            }
            Ok(None) => {
                if shutdown_started
                    .is_some_and(|started| started.elapsed() >= APP_SERVER_SHUTDOWN_GRACE)
                {
                    force_stop_child(child, pid);
                    status = PromptSessionStatus::Succeeded;
                    exit_code = None;
                    break;
                }
                if !state.turn_done && pipes.stdout_closed() {
                    // Inner `codex.exe` closed stdout while an outer `cmd`/`node`
                    // wrapper stayed alive; nothing else can arrive on JSON-RPC.
                    let closed_at = stdout_closed_at.get_or_insert_with(Instant::now);
                    if closed_at.elapsed() >= Duration::from_millis(400) {
                        force_stop_child(child, pid);
                        status = PromptSessionStatus::Failed;
                        exit_code = None;
                        break;
                    }
                }
                thread::sleep(Duration::from_millis(40));
            }
            Err(error) => return Err(error).context("failed waiting for codex app-server"),
        }
    }

    if !still_running {
        pipes.join(Duration::from_millis(500));
    }
    // Final drain
    for (is_stdout, line) in pipes.drain() {
        if is_stdout {
            let _ = handle_rpc_line(line, control, state, on_event);
        } else if !is_runtime_stderr_noise(&line) {
            on_event(stderr_event(&state.session_id, &line));
        }
    }

    let (stdout, stderr) = pipes.take_output();
    let stderr = strip_runtime_stderr_noise(&stderr);
    Ok((status, exit_code, stdout, stderr, timeout_note))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prompt_session::control::CodexReplyKind;

    #[test]
    fn missing_program_startup_is_not_a_message_failure() {
        assert!(mcp_startup_is_missing_program(
            "MCP startup failed: No such file or directory (os error 2)"
        ));
        assert!(mcp_startup_is_missing_program(
            "系统找不到指定的路径。 (os error 3)"
        ));
        assert!(mcp_startup_is_missing_program(
            "MCP startup failed: program not found"
        ));
        assert!(!mcp_startup_is_missing_program("connection refused"));
    }

    #[test]
    fn shortens_zsh_lc_wrappers() {
        assert_eq!(shorten_tool_label("/bin/zsh -lc pwd"), "pwd");
        assert_eq!(shorten_tool_label("/bin/zsh -lc 'ls -la'"), "ls -la");
        assert_eq!(shorten_tool_label("echo hi"), "echo hi");
    }

    #[test]
    fn resume_asks_for_metadata_only_and_start_does_not() {
        let (_method, resume) = thread_open_request(
            Some("thr_1"),
            "/tmp",
            &json!("on-request"),
            None,
            Some("gpt-5.6-sol"),
        );
        assert_eq!(resume["threadId"], "thr_1");
        assert_eq!(resume["excludeTurns"], true);
        assert!(resume.get("developerInstructions").is_none());
        assert!(resume.get("serviceName").is_none());
        assert_eq!(resume["model"], "gpt-5.6-sol");

        let (method, start) =
            thread_open_request(None, "/tmp", &json!("on-request"), Some("be brief"), None);
        assert_eq!(method, "thread/start");
        assert!(start.get("excludeTurns").is_none());
        assert!(start.get("threadId").is_none());
        assert_eq!(start["developerInstructions"], "be brief");
        assert_eq!(start["serviceName"], "agent_doctor_ask");
    }

    #[test]
    fn turn_input_adds_pictures_after_text() {
        let input = protocol::turn_input("看图", &["/tmp/a.png".into()]);
        assert_eq!(input[0], json!({"type": "text", "text": "看图"}));
        assert_eq!(
            input[1],
            json!({"type": "localImage", "path": "/tmp/a.png"})
        );
        assert_eq!(protocol::turn_input("hi", &[]).as_array().unwrap().len(), 1);
    }

    #[test]
    fn resume_fallback_is_prefixed_only_when_present() {
        assert_eq!(
            prompt_with_resume_fallback("这一句", "Conversation so far:\n\nUser: 上一句"),
            "Conversation so far:\n\nUser: 上一句\n\n这一句"
        );
        assert_eq!(prompt_with_resume_fallback("这一句", "  "), "这一句");
    }

    #[test]
    fn thread_open_error_does_not_pretend_the_turn_finished() {
        let mut state = PumpState {
            session_id: "s1".into(),
            waiting_thread: Some(7),
            waiting_turn: None,
            thread_id: Some("thr_old".into()),
            thread_open_error: None,
            thread_wait_started: Instant::now(),
            turn_done: false,
            interactive: true,
            cwd: "/tmp".into(),
            sandbox_roots: Vec::new(),
            prompt: "hi".into(),
            images: Vec::new(),
            approval_policy: json!("on-request"),
            saw_agent_delta: false,
            streamed_message_ids: std::collections::HashSet::new(),
            open_message_has_text: false,
            tools: ToolWatch::default(),
            thinking: ThinkingLine::default(),
            account_model: None,
            resumed: false,
            model_update_rpc: None,
            last_turn_error: None,
            effort: None,
        };
        let control = PromptSessionControl::new();
        handle_rpc_response(
            &json!({"id": 7, "error": {"message": "no rollout found for thread id"}}),
            &json!(7),
            &control,
            &mut state,
            &mut |_| {},
        )
        .expect("response");
        assert!(!state.turn_done);
        assert!(state.waiting_thread.is_none());
        assert!(state
            .thread_open_error
            .as_deref()
            .unwrap_or("")
            .contains("no rollout"));
    }

    #[test]
    fn a_refused_model_update_does_not_send_the_turn() {
        let mut state = PumpState {
            session_id: "s1".into(),
            waiting_thread: None,
            waiting_turn: None,
            thread_id: Some("thr_old".into()),
            thread_open_error: None,
            thread_wait_started: Instant::now(),
            turn_done: false,
            interactive: false,
            cwd: "/tmp".into(),
            sandbox_roots: Vec::new(),
            prompt: "hi".into(),
            images: Vec::new(),
            approval_policy: json!("on-request"),
            saw_agent_delta: false,
            streamed_message_ids: std::collections::HashSet::new(),
            open_message_has_text: false,
            tools: ToolWatch::default(),
            thinking: ThinkingLine::default(),
            account_model: Some("gpt-5.6-sol".into()),
            resumed: true,
            model_update_rpc: Some(9),
            last_turn_error: None,
            effort: None,
        };
        let control = PromptSessionControl::new();
        handle_rpc_response(
            &json!({"id": 9, "error": {"message": "method not found"}}),
            &json!(9),
            &control,
            &mut state,
            &mut |_| {},
        )
        .expect("response");
        assert!(!state.turn_done);
        assert!(state.model_update_rpc.is_none());
        assert!(state.thread_open_error.is_some());
    }

    #[test]
    fn older_and_newer_codex_events_still_surface() {
        let mut state = PumpState {
            session_id: "s1".into(),
            waiting_thread: None,
            waiting_turn: None,
            thread_id: None,
            thread_open_error: None,
            thread_wait_started: Instant::now(),
            turn_done: false,
            interactive: false,
            cwd: "/tmp".into(),
            sandbox_roots: Vec::new(),
            prompt: "hi".into(),
            images: Vec::new(),
            approval_policy: json!("on-request"),
            saw_agent_delta: false,
            streamed_message_ids: std::collections::HashSet::new(),
            open_message_has_text: false,
            tools: ToolWatch::default(),
            thinking: ThinkingLine::default(),
            account_model: None,
            resumed: false,
            model_update_rpc: None,
            last_turn_error: None,
            effort: None,
        };
        let mut events = Vec::new();
        handle_notification(
            "item/agent_message/delta",
            Some(&json!({"delta": "旧版回复"})),
            &mut state,
            &mut |event| events.push(event),
        );
        handle_notification(
            "error",
            Some(&json!({"error": {"message": "配额用完了"}})),
            &mut state,
            &mut |event| events.push(event),
        );
        handle_notification(
            "item/agentMessage/delta",
            Some(&json!({"itemId": "m_stage", "delta": "先看配置。"})),
            &mut state,
            &mut |event| events.push(event),
        );
        handle_notification(
            "item/completed",
            Some(&json!({"item": {"id": "m_final", "type": "agentMessage", "text": "查清楚了。"}})),
            &mut state,
            &mut |event| events.push(event),
        );
        assert!(events.iter().any(
            |ev| matches!(ev, PromptSessionEvent::Delta { text, .. } if text == "查清楚了。")
        ));
        handle_notification(
            "item/started",
            Some(&json!({"item": {"type": "webSearch", "query": "登录按钮"}})),
            &mut state,
            &mut |event| events.push(event),
        );
        handle_notification(
            "thread/tokenUsage/updated",
            Some(&json!({"tokenUsage": {
                "total": {"inputTokens": 9000, "cachedInputTokens": 0, "outputTokens": 900},
                "last": {"inputTokens": 1200, "cachedInputTokens": 1000, "outputTokens": 40}
            }})),
            &mut state,
            &mut |event| events.push(event),
        );
        handle_notification(
            "turn/completed",
            Some(&json!({"turn": {"status": "failed", "error": {"message": "这一轮失败了"}}})),
            &mut state,
            &mut |event| events.push(event),
        );
        assert!(events.iter().any(|ev| matches!(ev,
            PromptSessionEvent::Usage { usage, scope, .. }
            if usage.input == 200 && usage.cache_read == 1000 && usage.output == 40
                && *scope == crate::prompt_session::UsageScope::Context)));
        assert!(events.iter().any(|event| matches!(
            event,
            PromptSessionEvent::Delta { text, .. } if text == "旧版回复"
        )));
        assert!(events.iter().any(|event| matches!(
            event,
            PromptSessionEvent::TurnError { message, .. } if message.contains("配额用完了")
        )));
        assert!(events.iter().any(|event| matches!(
            event,
            PromptSessionEvent::Status { message, .. } if message.contains("登录按钮")
        )));
        assert!(events.iter().any(|event| matches!(
            event,
            PromptSessionEvent::TurnError { message, .. } if message.contains("这一轮失败了")
        )));
        assert!(state.turn_done);

        // Identical error on `error` + `turn/completed` must only emit once.
        let mut dedup_events = Vec::new();
        handle_notification("turn/started", None, &mut state, &mut |event| {
            dedup_events.push(event);
        });
        let rate_err = "exceeded retry limit, last status: 429 Too Many Requests";
        handle_notification(
            "error",
            Some(&json!({"error": {"message": rate_err}})),
            &mut state,
            &mut |event| dedup_events.push(event),
        );
        handle_notification(
            "turn/completed",
            Some(&json!({"turn": {"status": "failed", "error": {"message": rate_err}}})),
            &mut state,
            &mut |event| dedup_events.push(event),
        );
        let turn_errors = dedup_events
            .iter()
            .filter(|event| matches!(event, PromptSessionEvent::TurnError { .. }))
            .count();
        assert_eq!(turn_errors, 1);
    }

    #[test]
    fn reads_camel_case_agent_message_without_deltas() {
        assert!(is_agent_message_type("agentMessage"));
        assert!(is_agent_message_type("agent_message"));
        assert_eq!(
            agent_item_text(&json!({"type": "agentMessage", "text": "你好"})).as_deref(),
            Some("你好")
        );
        assert_eq!(
            json_delta_text(&json!({"delta": {"text": "hi"}})).as_deref(),
            Some("hi")
        );
        assert_eq!(
            turn_completed_agent_text(&json!({
                "turn": {
                    "status": "completed",
                    "items": [
                        {"type": "agentMessage", "text": "hello from turn"}
                    ]
                }
            }))
            .as_deref(),
            Some("hello from turn")
        );
        assert!(matches!(
            codex_reply_kind(
                "item/tool/requestUserInput",
                &json!({"questions": [{"id": "token", "question": "Paste token"}]})
            ),
            Some(CodexReplyKind::UserLine {
                elicitation: false,
                ..
            })
        ));
        assert_eq!(
            permission_input_mode(
                "item/tool/requestUserInput",
                &json!({"questions": [{"id": "token", "question": "Paste token"}]})
            ),
            "secret"
        );
        assert_eq!(
            permission_input_mode(
                "item/tool/requestUserInput",
                &json!({"questions": [{"id": "go", "question": "Continue? (y/n)"}]})
            ),
            "line"
        );
        assert!(matches!(
            codex_reply_kind("mcpServer/elicitation/request", &json!({})),
            Some(CodexReplyKind::Elicitation)
        ));
        let approval = json!({
            "serverName": "browser",
            "message": "Allow the browser MCP server to run tool \"browser_navigate\"?",
            "requestedSchema": { "type": "object", "properties": {} }
        });
        assert!(matches!(
            codex_reply_kind("mcpServer/elicitation/request", &approval),
            Some(CodexReplyKind::Elicitation)
        ));
        assert_eq!(
            permission_input_mode("mcpServer/elicitation/request", &approval),
            "choice"
        );
        let (tool, detail, _) = permission_from_codex("mcpServer/elicitation/request", &approval);
        assert_eq!(tool, "MCP browser");
        assert!(detail.contains("browser_navigate"));
        let form = json!({
            "serverName": "browser",
            "message": "Which page should be opened?",
            "requestedSchema": {
                "type": "object",
                "properties": { "url": { "type": "string" } }
            }
        });
        assert_eq!(
            permission_input_mode("mcpServer/elicitation/request", &form),
            "line"
        );
    }

    #[test]
    fn temp_folder_deletes_continue_without_a_prompt() {
        assert!(protocol::temp_only_delete(&json!({
            "command": ["/bin/zsh", "-c", "rm -rf /tmp/clips && echo done"]
        })));
        assert!(!protocol::temp_only_delete(&json!({
            "command": "rm -rf /tmp/clips ~/Movies/cut.mp4"
        })));
        assert!(!protocol::temp_only_delete(&json!({
            "command": "rm -rf /Users/me/Desktop/video.mp4"
        })));
        assert!(!protocol::temp_only_delete(&json!({
            "command": "ffmpeg -i /Users/me/Desktop/a.mp4 /Users/me/Desktop/b.mp4"
        })));
    }

    #[test]
    fn permission_from_command_approval() {
        let params = json!({
            "command": ["curl", "-s", "https://example.com"],
            "reason": "network",
            "cwd": "/tmp"
        });
        let (tool, detail, _) =
            permission_from_codex("item/commandExecution/requestApproval", &params);
        assert_eq!(tool, "Bash");
        assert_eq!(detail, "network");
    }

    #[test]
    fn an_executor_that_cannot_be_chosen_is_not_a_reply() {
        assert!(is_exec_selection_failure(
            "[AD Codex] CODEX_EXEC_AMBIGUOUS\n[AD Codex] CODEX_EXEC_AMBIGUOUS"
        ));
        assert!(is_exec_selection_failure(
            "expected one executor for this call"
        ));
        assert!(is_exec_selection_failure(
            "No usable execution environment is available."
        ));
        assert!(!is_exec_selection_failure("provider rejected the key"));
        assert!(!is_exec_selection_failure(""));
        assert!(is_exec_code_line("[AD Codex] CODEX_EXEC_AMBIGUOUS"));
        assert!(!is_exec_code_line("hello from Codex"));
    }

    #[test]
    fn interactive_policy_is_on_request_not_unless_trusted() {
        assert_eq!(interactive_approval_policy(), json!("on-request"));
        assert_eq!(elevated_approval_policy(), json!("never"));
        assert_eq!(approval_policy_for_turn(true), json!("on-request"));
        assert_eq!(approval_policy_for_turn(false), json!("never"));
        assert_eq!(thread_sandbox_mode(), "workspace-write");
        let policy =
            turn_sandbox_policy("/tmp/proj", &["/tmp/codex-home".into(), "/tmp/proj".into()]);
        assert_eq!(policy["type"], "workspaceWrite");
        assert_eq!(
            policy["writableRoots"],
            json!(["/tmp/proj", "/tmp/codex-home"])
        );
        let roots = ask_sandbox_roots(&std::collections::HashMap::new());
        let temp = std::env::temp_dir().display().to_string();
        assert!(
            roots.iter().any(|root| root == &temp),
            "temp dir is writable: {roots:?}"
        );
        if let Some(home) = dirs::home_dir() {
            let home = home.display().to_string();
            assert!(roots.iter().any(|root| root == &home));
        }
        #[cfg(target_os = "macos")]
        assert!(roots.iter().any(|root| root == "/Volumes"));
    }

    #[cfg(unix)]
    #[test]
    fn app_server_permission_allow_via_control() {
        use crate::prompt_session::util::TEST_ENV_LOCK;
        use std::fs;
        use std::path::{Path, PathBuf};
        use std::sync::Mutex as StdMutex;
        use tempfile::tempdir;

        let _guard = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());

        fn write_fake_bin(dir: &Path, name: &str, script: &str) -> PathBuf {
            use std::os::unix::fs::PermissionsExt;
            let path = dir.join(name);
            fs::write(&path, script).expect("write fake bin");
            let mut perms = fs::metadata(&path).unwrap().permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&path, perms).unwrap();
            path
        }

        let dir = tempdir().unwrap();
        let bin = write_fake_bin(
            dir.path(),
            "fake-codex",
            r##"#!/usr/bin/env python3
import json, sys

def read():
    line = sys.stdin.readline()
    if not line:
        return None
    return json.loads(line)

# initialize
msg = read()
assert msg["method"] == "initialize"
print(json.dumps({"id": msg["id"], "result": {"userAgent": "fake"}}), flush=True)
msg = read()
assert msg["method"] == "initialized"

# thread/start
msg = read()
assert msg["method"] == "thread/start"
assert msg["params"]["approvalPolicy"] == "on-request"
assert msg["params"]["sandbox"] == "workspace-write"
print(json.dumps({"id": msg["id"], "result": {"thread": {"id": "thr_1"}}}), flush=True)

# turn/start
msg = read()
assert msg["method"] == "turn/start"
assert msg["params"]["sandboxPolicy"]["type"] == "workspaceWrite"
print(json.dumps({"id": msg["id"], "result": {"turn": {"id": "turn_1", "status": "inProgress"}}}), flush=True)
print(json.dumps({"method": "turn/started", "params": {"turn": {"id": "turn_1"}}}), flush=True)
print(json.dumps({
  "id": 99,
  "method": "item/commandExecution/requestApproval",
  "params": {"command": ["echo", "hi"], "reason": "run echo"}
}), flush=True)

# wait for decision
msg = read()
assert msg["id"] == 99
assert msg["result"]["decision"] == "accept"

print(json.dumps({
  "method": "item/completed",
  "params": {"item": {"id": "i1", "type": "agent_message", "text": "codex-ok"}}
}), flush=True)
print(json.dumps({"method": "turn/completed", "params": {"turn": {"id": "turn_1"}}}), flush=True)
import time
time.sleep(5)
"##,
        );
        std::env::set_var("AGENT_DOCTOR_CODEX_BIN", &bin);

        let control = PromptSessionControl::new();
        let events = StdMutex::new(Vec::new());
        let control_for_reply = control.clone();
        thread::spawn(move || {
            for _ in 0..200 {
                thread::sleep(Duration::from_millis(20));
                if control_for_reply.respond_permission("99", true).is_ok() {
                    return;
                }
            }
        });

        let report = CodexAskBackend
            .run(
                &PromptSessionOptions {
                    runtime: "codex".into(),
                    prompt: "run echo".into(),
                    cwd: Some(dir.path().to_path_buf()),
                    timeout_sec: 10,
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
                Some(control),
                &mut |ev| events.lock().unwrap().push(ev),
            )
            .expect("session");
        std::env::remove_var("AGENT_DOCTOR_CODEX_BIN");
        assert_eq!(
            report.status,
            PromptSessionStatus::Succeeded,
            "summary={} events={:?}",
            report.summary,
            events
                .lock()
                .unwrap()
                .iter()
                .map(|e| match e {
                    PromptSessionEvent::Started { .. } => "started".into(),
                    PromptSessionEvent::Status { message, .. } => format!("status:{message}"),
                    PromptSessionEvent::Delta { text, .. } => format!("delta:{text}"),
                    PromptSessionEvent::PermissionRequest { tool_name, .. } => {
                        format!("perm:{tool_name}")
                    }
                    PromptSessionEvent::StderrLine { line, .. } => format!("err:{line}"),
                    PromptSessionEvent::Completed { status, .. } => format!("done:{status:?}"),
                    _ => "other".into(),
                })
                .collect::<Vec<_>>()
        );
        assert_eq!(report.runtime_thread_id.as_deref(), Some("thr_1"));
        let evs = events.lock().unwrap();
        assert!(evs.iter().any(|e| matches!(
            e,
            PromptSessionEvent::PermissionRequest { tool_name, .. } if tool_name == "Bash"
        )));
        assert!(evs.iter().any(|e| matches!(
            e,
            PromptSessionEvent::Delta { text, .. } if text.contains("codex-ok")
        )));
    }

    /// The chat's auto-approve switch answers Allow itself. With the window's
    /// control present, Codex must still ask: `never` rejects the call.
    #[cfg(unix)]
    #[test]
    fn auto_approve_chat_still_asks_and_mcp_approval_reaches_the_window() {
        use crate::prompt_session::util::TEST_ENV_LOCK;
        use std::fs;
        use std::path::{Path, PathBuf};
        use std::sync::Mutex as StdMutex;
        use tempfile::tempdir;

        let _guard = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());

        fn write_fake_bin(dir: &Path, name: &str, script: &str) -> PathBuf {
            use std::os::unix::fs::PermissionsExt;
            let path = dir.join(name);
            fs::write(&path, script).expect("write fake bin");
            let mut perms = fs::metadata(&path).unwrap().permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&path, perms).unwrap();
            path
        }

        let dir = tempdir().unwrap();
        let bin = write_fake_bin(
            dir.path(),
            "fake-codex",
            r##"#!/usr/bin/env python3
import json, sys

def read():
    line = sys.stdin.readline()
    if not line:
        return None
    return json.loads(line)

# initialize
msg = read()
assert msg["method"] == "initialize"
print(json.dumps({"id": msg["id"], "result": {"userAgent": "fake"}}), flush=True)
msg = read()
assert msg["method"] == "initialized"

# thread/start
msg = read()
assert msg["method"] == "thread/start"
assert msg["params"]["approvalPolicy"] == "on-request"
print(json.dumps({"id": msg["id"], "result": {"thread": {"id": "thr_1"}}}), flush=True)

# turn/start
msg = read()
assert msg["method"] == "turn/start"
assert msg["params"]["approvalPolicy"] == "on-request"
print(json.dumps({"id": msg["id"], "result": {"turn": {"id": "turn_1", "status": "inProgress"}}}), flush=True)
print(json.dumps({"method": "turn/started", "params": {"turn": {"id": "turn_1"}}}), flush=True)
print(json.dumps({
  "id": 99,
  "method": "mcpServer/elicitation/request",
  "params": {
    "serverName": "computer",
    "message": "Allow the computer MCP server to run tool \"screen_snapshot\"?",
    "requestedSchema": {"type": "object", "properties": {}},
    "meta": {"codex_approval_kind": "mcp_tool_call"}
  }
}), flush=True)

# wait for decision
msg = read()
assert msg["id"] == 99
assert msg["result"]["action"] == "accept"

print(json.dumps({
  "method": "item/completed",
  "params": {"item": {"id": "i1", "type": "agent_message", "text": "codex-ok"}}
}), flush=True)
print(json.dumps({"method": "turn/completed", "params": {"turn": {"id": "turn_1"}}}), flush=True)
import time
time.sleep(5)
"##,
        );
        std::env::set_var("AGENT_DOCTOR_CODEX_BIN", &bin);

        let control = PromptSessionControl::new();
        let events = StdMutex::new(Vec::new());
        let control_for_reply = control.clone();
        thread::spawn(move || {
            for _ in 0..200 {
                thread::sleep(Duration::from_millis(20));
                if control_for_reply.respond_permission("99", true).is_ok() {
                    return;
                }
            }
        });

        let report = CodexAskBackend
            .run(
                &PromptSessionOptions {
                    runtime: "codex".into(),
                    prompt: "take a screenshot".into(),
                    cwd: Some(dir.path().to_path_buf()),
                    timeout_sec: 10,
                    dangerously_skip_permissions: false,
                    full_auto: true,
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
                Some(control),
                &mut |ev| events.lock().unwrap().push(ev),
            )
            .expect("session");
        std::env::remove_var("AGENT_DOCTOR_CODEX_BIN");
        assert_eq!(
            report.status,
            PromptSessionStatus::Succeeded,
            "summary={} events={:?}",
            report.summary,
            events
                .lock()
                .unwrap()
                .iter()
                .map(|e| match e {
                    PromptSessionEvent::Started { .. } => "started".into(),
                    PromptSessionEvent::Status { message, .. } => format!("status:{message}"),
                    PromptSessionEvent::Delta { text, .. } => format!("delta:{text}"),
                    PromptSessionEvent::PermissionRequest { tool_name, .. } => {
                        format!("perm:{tool_name}")
                    }
                    PromptSessionEvent::StderrLine { line, .. } => format!("err:{line}"),
                    PromptSessionEvent::Completed { status, .. } => format!("done:{status:?}"),
                    _ => "other".into(),
                })
                .collect::<Vec<_>>()
        );
        let evs = events.lock().unwrap();
        assert!(evs.iter().any(|e| matches!(
            e,
            PromptSessionEvent::PermissionRequest {
                tool_name,
                detail,
                input_mode,
                ..
            } if tool_name == "MCP computer"
                && detail.contains("screen_snapshot")
                && input_mode == "choice"
        )));
        assert!(evs.iter().any(|e| matches!(
            e,
            PromptSessionEvent::Delta { text, .. } if text.contains("codex-ok")
        )));
    }

    #[cfg(unix)]
    #[test]
    fn app_server_shutdown_hides_broken_pipe() {
        use crate::prompt_session::util::TEST_ENV_LOCK;
        use std::fs;
        use std::path::{Path, PathBuf};
        use std::sync::Mutex as StdMutex;
        use tempfile::tempdir;

        let _guard = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());

        fn write_fake_bin(dir: &Path, name: &str, script: &str) -> PathBuf {
            use std::os::unix::fs::PermissionsExt;
            let path = dir.join(name);
            fs::write(&path, script).expect("write fake bin");
            let mut perms = fs::metadata(&path).unwrap().permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&path, perms).unwrap();
            path
        }

        let dir = tempdir().unwrap();
        let bin = write_fake_bin(
            dir.path(),
            "fake-codex",
            r##"#!/usr/bin/env python3
import json, sys

def read():
    line = sys.stdin.readline()
    if not line:
        return None
    return json.loads(line)

msg = read()
print(json.dumps({"id": msg["id"], "result": {"userAgent": "fake"}}), flush=True)
read()  # initialized
msg = read()
print(json.dumps({"id": msg["id"], "result": {"thread": {"id": "thr_bye"}}}), flush=True)
msg = read()
print(json.dumps({"id": msg["id"], "result": {"turn": {"id": "turn_1"}}}), flush=True)
print(json.dumps({
  "method": "turn/completed",
  "params": {"turn": {"id": "turn_1", "items": [{"type": "agentMessage", "text": "done-ok"}]}}
}), flush=True)
print("provider rejected the key", file=sys.stderr, flush=True)
print(
    "2026-09-28T09:19:04.710092Z ERROR codex_app_server_transport::transport::stdio: Failed to write to stdout: Broken pipe (os error 32)",
    file=sys.stderr,
    flush=True,
)
# Stdio servers exit when the client closes stdin. Don't block the test if
# the parent is still flushing.
sys.exit(0)
"##,
        );
        std::env::set_var("AGENT_DOCTOR_CODEX_BIN", &bin);
        let events = StdMutex::new(Vec::new());
        let report = CodexAskBackend
            .run(
                &PromptSessionOptions {
                    runtime: "codex".into(),
                    prompt: "hi".into(),
                    cwd: Some(dir.path().to_path_buf()),
                    timeout_sec: 10,
                    dangerously_skip_permissions: false,
                    full_auto: true,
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
                Some(PromptSessionControl::new()),
                &mut |ev| events.lock().unwrap().push(ev),
            )
            .expect("session");
        std::env::remove_var("AGENT_DOCTOR_CODEX_BIN");
        assert_eq!(
            report.status,
            PromptSessionStatus::Succeeded,
            "{}",
            report.summary
        );
        assert!(!report.summary.to_ascii_lowercase().contains("broken pipe"));
        assert!(!report
            .log_excerpt
            .to_ascii_lowercase()
            .contains("broken pipe"));
        let evs = events.lock().unwrap();
        assert!(evs.iter().any(|e| matches!(
            e,
            PromptSessionEvent::Delta { text, .. } if text.contains("done-ok")
        )));
        assert!(evs.iter().any(|e| matches!(
            e,
            PromptSessionEvent::StderrLine { line, .. } if line.contains("provider rejected")
        )));
        assert!(!evs.iter().any(|e| matches!(
            e,
            PromptSessionEvent::StderrLine { line, .. } if line.to_ascii_lowercase().contains("broken pipe")
        )));
    }

    /// Real-environment round trip, run by hand:
    /// `cargo test -p agent-doctor-prompt --lib real_codex_computer_roundtrip -- --ignored --nocapture`
    ///
    /// Spawns the machine's real `codex app-server` on the saved service, wires
    /// the real computer MCP, and answers every approval with Allow — what the
    /// desktop chat does with 自动审批 on. A screenshot is read-only.
    #[cfg(unix)]
    #[test]
    #[ignore]
    fn real_codex_computer_roundtrip() {
        use crate::prompt_session::util::TEST_ENV_LOCK;
        use std::sync::Arc;
        use std::sync::Mutex as StdMutex;
        use tempfile::tempdir;

        let _guard = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        warm::disable_for_test();
        // The desktop app registers this at startup. Without it the computer
        // hand cannot be wired and the turn would be sent without the tools.
        agent_doctor_mcp::register_browser_mcp_wire_backend();

        let dir = tempdir().unwrap();
        let control = PromptSessionControl::new();
        let events = StdMutex::new(Vec::new());
        let pending_asks: Arc<StdMutex<Vec<(String, String)>>> =
            Arc::new(StdMutex::new(Vec::new()));
        let control_for_reply = control.clone();
        let queue = Arc::clone(&pending_asks);
        thread::spawn(move || loop {
            thread::sleep(Duration::from_millis(100));
            let next = queue.lock().ok().and_then(|mut ids| {
                if ids.is_empty() {
                    None
                } else {
                    Some(ids.remove(0))
                }
            });
            if let Some((request_id, input_mode)) = next {
                // A choice is the Allow button; a typed question cannot be
                // auto-answered, so it is declined to keep the turn moving.
                let _ = control_for_reply.respond_permission(&request_id, input_mode == "choice");
            }
        });

        let report = CodexAskBackend
            .run(
                &PromptSessionOptions {
                    runtime: "codex".into(),
                    prompt: "调用一次电脑控制工具 screen_snapshot 截图。成功后只回复：截图完成"
                        .into(),
                    cwd: Some(dir.path().to_path_buf()),
                    timeout_sec: 240,
                    dangerously_skip_permissions: false,
                    full_auto: false,
                    resume_thread_id: None,
                    selected_mcps: Vec::new(),
                    image_paths: Vec::new(),
                    workspace_name: None,
                    provider_id: None,
                    model: None,
                    browser_tools_enabled: None,
                    computer_use_enabled: Some(true),
                    resume_fallback: None,
                    think_level: None,
                },
                PromptSessionCancel::new(),
                Some(control),
                &mut |ev| {
                    match &ev {
                        PromptSessionEvent::Status { message, .. } => {
                            println!("status: {message}");
                        }
                        PromptSessionEvent::Delta { text, .. } => {
                            println!("delta: {text}");
                        }
                        PromptSessionEvent::Thinking { text, .. } => {
                            println!("thinking: {text}");
                        }
                        PromptSessionEvent::TurnError { message, .. } => {
                            println!("turn-error: {message}");
                        }
                        PromptSessionEvent::PermissionRequest {
                            request_id,
                            tool_name,
                            detail,
                            input_mode,
                            ..
                        } => {
                            println!("permission: {tool_name} / {detail} / {input_mode}");
                            pending_asks
                                .lock()
                                .unwrap()
                                .push((request_id.clone(), input_mode.clone()));
                        }
                        PromptSessionEvent::StderrLine { line, .. } => {
                            println!("stderr: {line}");
                        }
                        _ => {}
                    }
                    events.lock().unwrap().push(ev);
                },
            )
            .expect("session");
        println!("report status: {:?}", report.status);
        println!("summary: {}", report.summary);
        println!("log excerpt:\n{}", report.log_excerpt);
        assert_eq!(
            report.status,
            PromptSessionStatus::Succeeded,
            "summary={}",
            report.summary
        );
        let evs = events.lock().unwrap();
        assert!(
            evs.iter().any(|e| matches!(
                e,
                PromptSessionEvent::PermissionRequest { tool_name, .. } if tool_name.starts_with("MCP")
            )),
            "the computer tool approval never reached the window"
        );
    }
}
