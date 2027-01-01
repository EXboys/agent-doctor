//! WorkBuddy ask backend (`codebuddy --acp`). This path only starts the official
//! `codebuddy` command line, which speaks ACP on stdin/stdout.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Instant;

use anyhow::{bail, Result};

use super::acp::{pump_acp, AcpProfile};
use super::backend::AskBackend;
use super::control::PromptSessionControl;
use super::mcp_ensure::wire_hands;
use super::util::{command_from_cli, summarize, turn_error};
use super::vision::{encode_image, turn_images, EncodedImage};
use super::warm::{self, LivePipes};
use super::{
    next_session_id, PromptSessionCancel, PromptSessionEvent, PromptSessionOptions,
    PromptSessionReport, PromptSessionStatus, MAX_TIMEOUT_SEC, MIN_TIMEOUT_SEC,
};
use agent_doctor_core::adapters::workbuddy_cli_path;
use agent_doctor_core::session_env::{
    apply_overlay_env, apply_workbuddy_env, format_command_display, overlay_uses_native_account,
    resolve_hermes_overlay,
};
use agent_doctor_core::setup::MODEL_ENV;
use agent_doctor_core::{exec::spawn_agent, session_launch::resolve_session_cwd};

const RUNTIME_ID: &str = "workbuddy";
const WORKBUDDY_CLI_MISSING: &str =
    "桌面里的 WorkBuddy 留在那边。这里要用它的命令行，这台电脑还没装。";

pub struct WorkbuddyAskBackend;

impl AskBackend for WorkbuddyAskBackend {
    fn run(
        &self,
        options: &PromptSessionOptions,
        cancel: PromptSessionCancel,
        control: Option<PromptSessionControl>,
        on_event: &mut dyn FnMut(PromptSessionEvent),
    ) -> Result<PromptSessionReport> {
        run_workbuddy(options, cancel, control, on_event)
    }

    fn prewarm(&self, options: &PromptSessionOptions) -> Result<()> {
        prewarm_workbuddy(options)
    }
}

fn workbuddy_profile() -> AcpProfile {
    AcpProfile {
        incomplete_turn: "WorkBuddy 这一轮没有完成".into(),
        resume_fallback: "上次对话接不上，正在新开一轮。".into(),
        no_session: "WorkBuddy 没有返回这一轮的会话。".into(),
        refusal: "WorkBuddy 拒绝继续这一轮。".into(),
        images_note: "这个 WorkBuddy 收不了图片，这次只带上了图里的字。".into(),
        default_tool: "这一步操作".into(),
        auth_method: None,
        // `internal` is CodeBuddy's Chinese Site / WeChat browser login; only
        // invoked when `session/new` says the CLI is not signed in yet.
        auth_on_demand: Some("internal"),
        resume_method: "session/resume",
        think: None,
    }
}

fn workbuddy_launch_cmd(
    binary: &str,
    cwd: &Path,
    overlay: &std::collections::HashMap<String, String>,
    computer_mcp: bool,
) -> Command {
    let mut cmd = command_from_cli(binary);
    let using_native = overlay_uses_native_account(overlay)
        || (agent_doctor_core::is_native_subscription(RUNTIME_ID)
            && resolve_hermes_overlay(overlay).is_none());
    if using_native {
        if let Some(account_model) = overlay
            .get(MODEL_ENV)
            .map(String::as_str)
            .map(str::trim)
            .filter(|m| !m.is_empty() && !m.eq_ignore_ascii_case("auto"))
        {
            cmd.arg("--model").arg(account_model);
        }
    }
    if computer_mcp {
        if let Some(path) = agent_doctor_core::claude_computer_mcp_config_path() {
            if path.is_file() {
                cmd.arg("--mcp-config").arg(path);
            }
        }
    }
    cmd.arg("--acp")
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    apply_overlay_env(&mut cmd, overlay);
    apply_workbuddy_env(&mut cmd, overlay);
    cmd
}

fn prewarm_workbuddy(options: &PromptSessionOptions) -> Result<()> {
    if !warm::enabled() || warm::standby_key().is_none() {
        return Ok(());
    }
    let cwd = resolve_session_cwd(options.cwd.as_deref(), options.workspace_name.as_deref());
    if !cwd.exists() {
        return Ok(());
    }
    let Some(binary) = std::env::var("AGENT_DOCTOR_WORKBUDDY_BIN")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .or_else(|| workbuddy_cli_path().map(|path| path.display().to_string()))
    else {
        return Ok(());
    };
    let resume_session_id = options
        .resume_thread_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty());
    if let Some(sid) = resume_session_id {
        if warm::has_live_thread(RUNTIME_ID, sid) {
            return Ok(());
        }
    }
    let overlay = super::collect_overlay_env_for_options(options);
    let mut cmd = workbuddy_launch_cmd(
        &binary,
        &cwd,
        &overlay,
        super::mcp_ensure::wants_computer_use(options),
    );
    let fp = warm::fingerprint(&cmd, &[]);
    if warm::standby_matches(RUNTIME_ID, fp) {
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
    warm::park_standby(
        RUNTIME_ID,
        fp,
        child,
        stdin,
        pipes,
        warm::command_uses_app_provider(&cmd),
    );
    Ok(())
}

fn run_workbuddy(
    options: &PromptSessionOptions,
    cancel: PromptSessionCancel,
    control: Option<PromptSessionControl>,
    on_event: &mut dyn FnMut(PromptSessionEvent),
) -> Result<PromptSessionReport> {
    let session_id = next_session_id();
    let prompt = options.prompt.trim();
    if prompt.is_empty() {
        bail!("prompt must not be empty");
    }
    let cwd = resolve_session_cwd(options.cwd.as_deref(), options.workspace_name.as_deref());
    if !cwd.exists() {
        bail!("session cwd does not exist: {}", cwd.display());
    }
    let binary = std::env::var("AGENT_DOCTOR_WORKBUDDY_BIN")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .or_else(|| workbuddy_cli_path().map(|path| path.display().to_string()))
        .ok_or_else(|| anyhow::Error::msg(WORKBUDDY_CLI_MISSING))?;
    let timeout_sec = options.timeout_sec.clamp(MIN_TIMEOUT_SEC, MAX_TIMEOUT_SEC);
    let resume_session_id = options
        .resume_thread_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string);
    let auto_allow = options.dangerously_skip_permissions || options.full_auto;
    let overlay = super::collect_overlay_env_for_options(options);
    let hands = wire_hands(RUNTIME_ID, options, &cwd, &overlay, |phase, message| {
        on_event(PromptSessionEvent::Status {
            session_id: session_id.clone(),
            phase: phase.into(),
            message,
        })
    });
    let effective_prompt = hands.prompt(prompt);
    let _ = agent_doctor_core::forget_project_computer_mcp(&cwd);
    let images: Vec<EncodedImage> = turn_images(RUNTIME_ID, &options.image_paths, &overlay)
        .iter()
        .filter_map(|path| encode_image(path))
        .collect();

    let mut cmd = workbuddy_launch_cmd(&binary, &cwd, &overlay, hands.computer);
    let command_display = format_command_display(&cmd);
    // Same launch (program, model, env, folder) can stay open for the next sentence.
    let fingerprint = warm::enabled().then(|| warm::fingerprint(&cmd, &[]));
    on_event(PromptSessionEvent::Started {
        session_id: session_id.clone(),
        runtime: RUNTIME_ID.to_string(),
        cwd: cwd.display().to_string(),
        command: command_display,
        client_run_id: String::new(),
    });

    let started = Instant::now();
    let writer = control.unwrap_or_default();
    let mut reused = None;
    // A parked process already finished `initialize`, so a picture turn starts fresh.
    if let (Some(fp), Some(sid), true) =
        (fingerprint, resume_session_id.as_deref(), images.is_empty())
    {
        if let Some(parked) = warm::take(RUNTIME_ID, sid, fp) {
            let warm::WarmProcess {
                child,
                stdin,
                pipes,
                ..
            } = parked;
            writer.close();
            writer.attach_stdin(stdin);
            reused = Some((child, pipes, sid.to_string()));
        }
    }

    let (mut child, mut pipes, already_open) = match reused {
        Some((child, pipes, sid)) => (child, pipes, Some(sid)),
        None => {
            if let Some(ready) = fingerprint.and_then(|fp| warm::take_standby(RUNTIME_ID, fp)) {
                writer.close();
                writer.attach_stdin(ready.stdin);
                (ready.child, ready.pipes, None)
            } else {
                let mut child = spawn_agent(&mut cmd).map_err(|err| {
                    if err.kind() == std::io::ErrorKind::NotFound {
                        anyhow::Error::msg(WORKBUDDY_CLI_MISSING)
                    } else {
                        anyhow::anyhow!("WorkBuddy 命令行启动失败：{err}")
                    }
                })?;
                let pipes = match LivePipes::attach(&mut child) {
                    Ok(pipes) => pipes,
                    Err(err) => {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(err);
                    }
                };
                if let Some(stdin) = child.stdin.take() {
                    writer.close();
                    writer.attach_stdin(stdin);
                }
                (child, pipes, None)
            }
        }
    };

    let mut display = String::new();
    let result = {
        let mut emit = |event: PromptSessionEvent| {
            if let PromptSessionEvent::Delta { text, .. } = &event {
                display.push_str(text);
            }
            on_event(event);
        };
        pump_acp(
            &session_id,
            &cwd,
            &mut child,
            &mut pipes,
            timeout_sec,
            cancel.handle(),
            &writer,
            &effective_prompt,
            images,
            already_open,
            resume_session_id.as_deref(),
            auto_allow,
            workbuddy_profile()
                .thinking(super::think_level::acp_think(RUNTIME_ID, options, &overlay)),
            super::acp::managed_browser_mcp_servers(options),
            &mut emit,
        )
    };
    let park_as = match (&result, fingerprint) {
        (Ok(turn), Some(fp)) if turn.status == PromptSessionStatus::Succeeded => {
            turn.acp_session.clone().map(|sid| (sid, fp))
        }
        _ => None,
    };
    warm::keep_or_close(
        RUNTIME_ID,
        park_as,
        child,
        pipes,
        &writer,
        warm::ParkPolicy {
            bound_to_app_provider: warm::command_uses_app_provider(&cmd),
            ..warm::ParkPolicy::default()
        },
    );

    let duration_ms = started.elapsed().as_millis() as u64;
    let runtime = RUNTIME_ID.to_string();
    match result {
        Ok(turn) => {
            if display.trim().is_empty() && turn.status != PromptSessionStatus::Succeeded {
                if let Some(error) = turn.error.as_deref() {
                    on_event(turn_error(&session_id, error));
                }
            }
            let readable = if display.trim().is_empty() {
                turn.error.clone().unwrap_or(turn.stderr.clone())
            } else {
                display.clone()
            };
            let summary = summarize(&readable, &turn.status, &runtime);
            on_event(PromptSessionEvent::Completed {
                session_id: session_id.clone(),
                status: turn.status.clone(),
                exit_code: turn.exit_code,
                summary: summary.clone(),
                timeout: turn.timeout,
            });
            Ok(PromptSessionReport {
                usage: None,
                session_id,
                runtime,
                cwd: cwd.display().to_string(),
                status: turn.status,
                exit_code: turn.exit_code,
                summary,
                log_excerpt: readable,
                duration_ms,
                runtime_thread_id: turn.acp_session,
            })
        }
        Err(error) => {
            let summary = summarize(&error.to_string(), &PromptSessionStatus::Failed, &runtime);
            on_event(turn_error(&session_id, &error.to_string()));
            on_event(PromptSessionEvent::Completed {
                session_id: session_id.clone(),
                status: PromptSessionStatus::Failed,
                exit_code: None,
                summary: summary.clone(),
                timeout: None,
            });
            Ok(PromptSessionReport {
                usage: None,
                session_id,
                runtime,
                cwd: cwd.display().to_string(),
                status: PromptSessionStatus::Failed,
                exit_code: None,
                summary,
                log_excerpt: error.to_string(),
                duration_ms,
                runtime_thread_id: None,
            })
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::prompt_session::util::TEST_ENV_LOCK;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use tempfile::tempdir;

    const FAKE_CODEBUDDY_ACP: &str = r#"#!/usr/bin/env python3
import json, os, sys
log_path = os.environ["AD_WB_LOG"]
with open(log_path, "a") as handle:
    handle.write("argv=" + " ".join(sys.argv[1:]) + "\n")
for raw in sys.stdin:
    raw = raw.strip()
    if not raw:
        continue
    msg = json.loads(raw)
    method = msg.get("method", "")
    mid = msg.get("id")
    if method == "initialize":
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": mid, "result": {"protocolVersion": 1}}) + "\n")
        sys.stdout.flush()
    elif method == "session/new":
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": mid, "result": {"sessionId": "wb-1"}}) + "\n")
        sys.stdout.flush()
    elif method == "session/prompt":
        sid = msg.get("params", {}).get("sessionId", "")
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "method": "session/update", "params": {
            "sessionId": sid,
            "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "wb-ok"}}
        }}) + "\n")
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": mid, "result": {"stopReason": "end_turn"}}) + "\n")
        sys.stdout.flush()
"#;

    #[test]
    fn workbuddy_speaks_acp_on_its_cli() {
        let _guard = TEST_ENV_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        warm::disable_for_test();
        let dir = tempdir().unwrap();
        let log_path = dir.path().join("wb.log");
        let bin = dir.path().join("fake-codebuddy");
        fs::write(&bin, FAKE_CODEBUDDY_ACP).unwrap();
        let mut perms = fs::metadata(&bin).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&bin, perms).unwrap();

        std::env::set_var("AGENT_DOCTOR_WORKBUDDY_BIN", &bin);
        std::env::set_var("AD_WB_LOG", &log_path);

        let opts = PromptSessionOptions {
            runtime: "workbuddy".into(),
            prompt: "hi".into(),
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
        };
        let report = WorkbuddyAskBackend
            .run(&opts, PromptSessionCancel::new(), None, &mut |_| {})
            .unwrap();

        std::env::remove_var("AGENT_DOCTOR_WORKBUDDY_BIN");
        std::env::remove_var("AD_WB_LOG");

        assert_eq!(
            report.status,
            PromptSessionStatus::Succeeded,
            "{}",
            report.summary
        );
        assert_eq!(report.runtime_thread_id.as_deref(), Some("wb-1"));
        assert!(report.log_excerpt.contains("wb-ok"));
        let calls = fs::read_to_string(log_path).unwrap();
        assert!(
            calls
                .split_whitespace()
                .any(|part| part == "--acp" || part.ends_with("=--acp")),
            "{calls}"
        );
    }

    const FAKE_CODEBUDDY_AUTH_ON_DEMAND: &str = r#"#!/usr/bin/env python3
import json, os, sys
log_path = os.environ["AD_WB_LOG"]
authed = False
for raw in sys.stdin:
    raw = raw.strip()
    if not raw:
        continue
    msg = json.loads(raw)
    method = msg.get("method", "")
    mid = msg.get("id")
    with open(log_path, "a") as handle:
        handle.write(method + "\n")
    if method == "initialize":
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": mid, "result": {"protocolVersion": 1}}) + "\n")
        sys.stdout.flush()
    elif method == "session/new":
        if not authed:
            sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": mid, "error": {"code": -32000, "message": "Authentication required", "data": {"category": "auth"}}}) + "\n")
        else:
            sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": mid, "result": {"sessionId": "wb-auth-1"}}) + "\n")
        sys.stdout.flush()
    elif method == "authenticate":
        assert msg.get("params", {}).get("methodId") == "internal"
        authed = True
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": mid, "result": {}}) + "\n")
        sys.stdout.flush()
    elif method == "session/prompt":
        sid = msg.get("params", {}).get("sessionId", "")
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "method": "session/update", "params": {
            "sessionId": sid,
            "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "wb-after-login"}}
        }}) + "\n")
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": mid, "result": {"stopReason": "end_turn"}}) + "\n")
        sys.stdout.flush()
"#;

    #[test]
    fn workbuddy_authenticates_on_demand_when_not_signed_in() {
        let _guard = TEST_ENV_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        warm::disable_for_test();
        let dir = tempdir().unwrap();
        let log_path = dir.path().join("wb-auth.log");
        let bin = dir.path().join("fake-codebuddy-auth");
        fs::write(&bin, FAKE_CODEBUDDY_AUTH_ON_DEMAND).unwrap();
        let mut perms = fs::metadata(&bin).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&bin, perms).unwrap();

        std::env::set_var("AGENT_DOCTOR_WORKBUDDY_BIN", &bin);
        std::env::set_var("AD_WB_LOG", &log_path);

        let opts = PromptSessionOptions {
            runtime: "workbuddy".into(),
            prompt: "你好".into(),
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
        };
        let report = WorkbuddyAskBackend
            .run(&opts, PromptSessionCancel::new(), None, &mut |_| {})
            .unwrap();

        std::env::remove_var("AGENT_DOCTOR_WORKBUDDY_BIN");
        std::env::remove_var("AD_WB_LOG");

        assert_eq!(
            report.status,
            PromptSessionStatus::Succeeded,
            "{}",
            report.summary
        );
        assert_eq!(report.runtime_thread_id.as_deref(), Some("wb-auth-1"));
        assert!(report.log_excerpt.contains("wb-after-login"));
        let calls = fs::read_to_string(log_path).unwrap();
        assert!(
            calls.contains("session/new\nauthenticate\nsession/new\nsession/prompt"),
            "{calls}"
        );
    }

    const FAKE_CODEBUDDY_WARM: &str = r#"#!/usr/bin/env python3
import json, os, sys
log_path = os.environ["AD_WB_LOG"]
with open(log_path, "a") as handle:
    handle.write(f"pid={os.getpid()}\n")
for raw in sys.stdin:
    raw = raw.strip()
    if not raw:
        continue
    msg = json.loads(raw)
    method = msg.get("method", "")
    mid = msg.get("id")
    with open(log_path, "a") as handle:
        handle.write(method + "\n")
    if method == "initialize":
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": mid, "result": {"protocolVersion": 1}}) + "\n")
        sys.stdout.flush()
    elif method == "session/new":
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": mid, "result": {"sessionId": "wb-warm"}}) + "\n")
        sys.stdout.flush()
    elif method == "session/prompt":
        sid = msg.get("params", {}).get("sessionId", "")
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "method": "session/update", "params": {
            "sessionId": sid,
            "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "wb-ok"}}
        }}) + "\n")
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": mid, "result": {"stopReason": "end_turn"}}) + "\n")
        sys.stdout.flush()
"#;

    #[test]
    fn warm_process_accepts_the_next_prompt_without_restarting() {
        let _guard = TEST_ENV_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let dir = tempdir().unwrap();
        let log_path = dir.path().join("wb-warm.log");
        let bin = dir.path().join("fake-codebuddy-warm");
        fs::write(&bin, FAKE_CODEBUDDY_WARM).unwrap();
        let mut perms = fs::metadata(&bin).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&bin, perms).unwrap();

        std::env::set_var("AGENT_DOCTOR_WORKBUDDY_BIN", &bin);
        std::env::set_var("AD_WB_LOG", &log_path);
        warm::enable_warm_sessions();

        let opts = |prompt: &str, resume: Option<&str>| PromptSessionOptions {
            runtime: "workbuddy".into(),
            prompt: prompt.into(),
            cwd: Some(dir.path().to_path_buf()),
            timeout_sec: 30,
            dangerously_skip_permissions: false,
            full_auto: false,
            resume_thread_id: resume.map(str::to_string),
            selected_mcps: Vec::new(),
            image_paths: Vec::new(),
            workspace_name: None,
            provider_id: None,
            model: None,
            browser_tools_enabled: None,
            computer_use_enabled: None,
            resume_fallback: None,
            think_level: None,
        };
        let first = WorkbuddyAskBackend
            .run(
                &opts("hi", None),
                PromptSessionCancel::new(),
                None,
                &mut |_| {},
            )
            .unwrap();
        let second = WorkbuddyAskBackend
            .run(
                &opts("again", first.runtime_thread_id.as_deref()),
                PromptSessionCancel::new(),
                None,
                &mut |_| {},
            )
            .unwrap();

        warm::shutdown_warm_sessions();
        warm::disable_for_test();
        std::env::remove_var("AGENT_DOCTOR_WORKBUDDY_BIN");
        std::env::remove_var("AD_WB_LOG");

        assert_eq!(
            first.status,
            PromptSessionStatus::Succeeded,
            "{}",
            first.summary
        );
        assert_eq!(
            second.status,
            PromptSessionStatus::Succeeded,
            "{}",
            second.summary
        );
        let calls = fs::read_to_string(log_path).unwrap();
        let pids: Vec<_> = calls
            .lines()
            .filter_map(|line| line.strip_prefix("pid="))
            .collect();
        assert_eq!(pids.len(), 1, "{calls}");
        assert_eq!(calls.matches("initialize").count(), 1, "{calls}");
        assert_eq!(calls.matches("session/prompt").count(), 2, "{calls}");
        assert_eq!(calls.matches("session/new").count(), 1, "{calls}");
    }
}
