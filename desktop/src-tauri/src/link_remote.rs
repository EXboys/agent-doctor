//! Linked computers can work in two ways:
//! - this computer's agent edits a local copy of the other computer's files
//! - the other computer's agent runs there, and this window only watches

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use agent_doctor_core::exec::shell_quote;
use agent_doctor_core::remote::link_methods;
use agent_doctor_core::{
    register_link_method, LinkClient, LinkMethodOutcome, LinkResponse, LinkRpcContext,
    LINK_DAEMON_PORT,
};
use agent_doctor_prompt::{
    run_prompt_session_with_cancel, PromptSessionCancel, PromptSessionControl, PromptSessionEvent,
    PromptSessionOptions, PromptSessionReport,
};
use anyhow::Context;
use base64::Engine as _;
use serde_json::json;

use crate::link_mirror::{
    forget_mirror, local_mirror_dir, pull_mirror, push_mirror, remember_mirror,
    sync_after_remote_exec, sync_before_remote_exec, watch_mirror,
};
use crate::link_place::{linked_agent_place, AgentPlace};
use crate::link_session::LinkSessionState;

#[derive(Clone, Default)]
pub struct LinkedPromptIndex {
    by_client: Arc<Mutex<HashMap<String, String>>>,
    by_backend: Arc<Mutex<HashMap<String, String>>>,
}

impl LinkedPromptIndex {
    pub fn remember(&self, client_run_id: &str, host_id: &str) {
        if let Ok(mut guard) = self.by_client.lock() {
            guard.insert(client_run_id.to_string(), host_id.to_string());
        }
    }

    pub fn note_backend(&self, session_id: &str, client_run_id: &str) {
        if session_id.is_empty() || client_run_id.is_empty() {
            return;
        }
        if let Ok(mut guard) = self.by_backend.lock() {
            guard.insert(session_id.to_string(), client_run_id.to_string());
        }
    }

    pub fn forget_client(&self, client_run_id: &str) {
        if let Ok(mut guard) = self.by_client.lock() {
            guard.remove(client_run_id);
        }
        if let Ok(mut guard) = self.by_backend.lock() {
            guard.retain(|_, client| client != client_run_id);
        }
    }

    pub fn host_for_client(&self, client_run_id: &str) -> Option<String> {
        self.by_client
            .lock()
            .ok()
            .and_then(|g| g.get(client_run_id).cloned())
    }

    pub fn host_for_backend(&self, session_id: &str) -> Option<String> {
        let client = self
            .by_backend
            .lock()
            .ok()
            .and_then(|g| g.get(session_id).cloned())?;
        self.host_for_client(&client)
    }

    pub fn is_remote_client(&self, client_run_id: &str) -> bool {
        self.host_for_client(client_run_id).is_some()
    }
}

/// `hostId::projectName` → (hostId, projectName).
pub fn split_linked_workspace(name: Option<&str>) -> Option<(String, String)> {
    let raw = name?.trim();
    let (host, project) = raw.split_once("::")?;
    let host = host.trim();
    let project = project.trim();
    if host.is_empty() || project.is_empty() {
        return None;
    }
    Some((host.to_string(), project.to_string()))
}

/// Register `proxy_exec` on this computer's loopback daemon so local CLI tools
/// (`--remote-exec <host> <cmd>` or `agent-doctor remote exec <host> <cmd>`)
/// reuse the desktop app's passwordless LAN / SSH link session.
pub fn register_proxy_exec_method(link_sessions: LinkSessionState) {
    register_link_method(
        link_methods::PROXY_EXEC,
        Arc::new(move |ctx: LinkRpcContext| {
            let sessions = link_sessions.clone();
            thread::Builder::new()
                .name("ad-proxy-exec".into())
                .spawn(move || {
                    let outcome = (|| -> anyhow::Result<serde_json::Value> {
                        let host_id = ctx
                            .request
                            .params
                            .get("host_id")
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .context("缺少远程电脑标识")?;
                        let script = ctx
                            .request
                            .params
                            .get("script")
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .context("缺少要执行的命令")?;
                        let cwd = ctx
                            .request
                            .params
                            .get("cwd")
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty());
                        sync_before_remote_exec(&sessions, host_id);
                        let mut client = sessions
                            .open_fresh_client(host_id)
                            .map_err(|e| anyhow::anyhow!("{e}"))?;
                        let res = client.exec(script, cwd)?;
                        sync_after_remote_exec(&sessions, host_id);
                        Ok(serde_json::to_value(res)?)
                    })();
                    let response = match outcome {
                        Ok(result) => LinkResponse {
                            id: ctx.request.id,
                            ok: true,
                            result: Some(result),
                            error: None,
                        },
                        Err(err) => LinkResponse {
                            id: ctx.request.id,
                            ok: false,
                            result: None,
                            error: Some(format!("{err:#}")),
                        },
                    };
                    let _ = ctx.socket.send_response(&response);
                })
                .ok();
            LinkMethodOutcome::Deferred
        }),
    );
}

/// Handle `<app-exe> --remote-exec <host_id> <script...>` before Tauri starts,
/// behaving identically to `ssh <host> '<script>'`.
pub fn maybe_run_remote_exec_cli() -> bool {
    let args: Vec<String> = std::env::args().collect();
    let Some(pos) = args.iter().position(|a| a == "--remote-exec") else {
        return false;
    };
    let code = run_remote_exec_from_args(&args[pos + 1..]);
    std::process::exit(code);
}

fn run_remote_exec_from_args(rest: &[String]) -> i32 {
    use std::io::Write;
    let Some((host_id, tail)) = rest.split_first() else {
        eprintln!("usage: --remote-exec <host_id> [--cwd <dir>] <command...>");
        return 2;
    };
    let (cwd, cmd_parts) = if tail.len() >= 2 && tail[0] == "--cwd" {
        (Some(tail[1].as_str()), &tail[2..])
    } else {
        (None, tail)
    };
    let script = cmd_parts.join(" ");
    if script.trim().is_empty() {
        eprintln!("remote command must not be empty");
        return 2;
    }
    let mut client = match LinkClient::connect_local(LINK_DAEMON_PORT) {
        Ok(c) => c,
        Err(err) => {
            eprintln!("{err:#}");
            return 1;
        }
    };
    match client.proxy_exec(host_id.trim(), &script, cwd) {
        Ok(res) => {
            if !res.stdout.is_empty() {
                let _ = std::io::stdout().write_all(res.stdout.as_bytes());
                let _ = std::io::stdout().flush();
            }
            if !res.stderr.is_empty() {
                let _ = std::io::stderr().write_all(res.stderr.as_bytes());
                let _ = std::io::stderr().flush();
            }
            res.status
        }
        Err(err) => {
            eprintln!("{err:#}");
            1
        }
    }
}

fn remote_exec_command_prefix(host_id: &str) -> String {
    #[cfg(unix)]
    if let Ok(exe) = std::env::current_exe() {
        if exe.is_file() {
            return format!(
                "{} --remote-exec {}",
                shell_quote(&exe.to_string_lossy()),
                shell_quote(host_id)
            );
        }
    }
    if let Ok(cli) = agent_doctor_core::workspace::resolve_agent_doctor_binary() {
        let stable =
            agent_doctor_core::workspace::ensure_stable_agent_doctor_cli(&cli).unwrap_or(cli);
        return format!(
            "{} remote exec {}",
            shell_quote(&stable.to_string_lossy()),
            shell_quote(host_id)
        );
    }
    format!("agent-doctor remote exec {}", shell_quote(host_id))
}

fn resolve_remote_cwd(
    client: &mut LinkClient,
    remote_workspace_name: &str,
    options: &PromptSessionOptions,
) -> String {
    options
        .cwd
        .as_ref()
        .and_then(|p| p.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            let workspaces = client.list_workspaces().unwrap_or_default();
            workspaces
                .iter()
                .find(|w| w.name == remote_workspace_name)
                .or_else(|| workspaces.iter().find(|w| w.active))
                .or_else(|| workspaces.first())
                .map(|w| w.path.clone())
        })
        .unwrap_or_else(|| "~".to_string())
}

pub struct LinkedPromptRun<'a> {
    pub link_sessions: &'a LinkSessionState,
    pub linked_index: &'a LinkedPromptIndex,
    pub client_key: &'a str,
    pub host_id: &'a str,
    pub remote_workspace_name: &'a str,
    pub workspace_key: &'a str,
    pub options: &'a PromptSessionOptions,
    pub cancel: PromptSessionCancel,
    pub control: PromptSessionControl,
}

pub fn run_linked_prompt(
    run: LinkedPromptRun<'_>,
    on_event: impl FnMut(PromptSessionEvent),
) -> Result<PromptSessionReport, String> {
    if linked_agent_place(run.workspace_key) == AgentPlace::Remote {
        return run_remote_linked_prompt(
            run.link_sessions,
            run.linked_index,
            run.client_key,
            run.host_id,
            run.remote_workspace_name,
            run.options,
            on_event,
        );
    }
    run_local_linked_prompt(
        run.link_sessions,
        run.host_id,
        run.remote_workspace_name,
        run.options,
        run.cancel,
        run.control,
        on_event,
    )
}

fn run_local_linked_prompt(
    link_sessions: &LinkSessionState,
    host_id: &str,
    remote_workspace_name: &str,
    options: &PromptSessionOptions,
    cancel: PromptSessionCancel,
    control: PromptSessionControl,
    mut on_event: impl FnMut(PromptSessionEvent),
) -> Result<PromptSessionReport, String> {
    let mut client = link_sessions.open_fresh_client(host_id)?;
    let hello = client.ping().map_err(|e| format!("{e:#}"))?;
    let remote_cwd = resolve_remote_cwd(&mut client, remote_workspace_name, options);
    let local_root = local_mirror_dir(host_id, remote_workspace_name);
    pull_mirror(link_sessions, host_id, &remote_cwd, &local_root)?;
    remember_mirror(
        host_id,
        remote_workspace_name,
        &remote_cwd,
        local_root.clone(),
    );

    let stop = Arc::new(AtomicBool::new(false));
    watch_mirror(
        link_sessions.clone(),
        host_id.to_string(),
        remote_cwd.clone(),
        local_root.clone(),
        stop.clone(),
    );

    let exec_prefix = remote_exec_command_prefix(host_id);
    let preamble =
        build_local_agent_preamble(&hello.computer_name, host_id, &remote_cwd, &exec_prefix);

    let mut local_options = options.clone();
    local_options.cwd = Some(local_root.clone());
    local_options.workspace_name = None;
    local_options.prompt = format!("{preamble}\n\n{}", options.prompt);

    let needs_control = {
        let rt = local_options.runtime.as_str();
        (rt == "claude-code" && !local_options.dangerously_skip_permissions)
            || (rt == "codex" && !local_options.full_auto)
            || rt == "deepseek-harness"
            || rt == "acp"
            || rt == agent_doctor_repair::OFFICIAL_AGENT_RUNTIME_ID
    };
    let control_for_run = if needs_control { Some(control) } else { None };
    let display_cwd = format!("{} · {}", hello.computer_name, remote_cwd);

    let run = run_prompt_session_with_cancel(&local_options, cancel, control_for_run, |event| {
        let patched = match event {
            PromptSessionEvent::Started {
                session_id,
                runtime,
                command,
                client_run_id,
                ..
            } => PromptSessionEvent::Started {
                session_id,
                runtime,
                cwd: display_cwd.clone(),
                command,
                client_run_id,
            },
            other => other,
        };
        on_event(patched);
    });

    stop.store(true, Ordering::SeqCst);
    let _ = push_mirror(link_sessions, host_id, &remote_cwd, &local_root);
    forget_mirror(host_id, remote_workspace_name);

    let mut report = run.map_err(|err| format!("{err:#}"))?;
    report.cwd = display_cwd;
    Ok(report)
}

fn encode_images(paths: &[PathBuf]) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    for path in paths {
        let Ok(bytes) = fs::read(path) else {
            continue;
        };
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("image.png")
            .to_string();
        let base64 = base64::engine::general_purpose::STANDARD.encode(bytes);
        out.push(json!({ "name": name, "base64": base64 }));
    }
    out
}

fn event_session_id(event: &PromptSessionEvent) -> Option<&str> {
    match event {
        PromptSessionEvent::Started { session_id, .. }
        | PromptSessionEvent::Status { session_id, .. }
        | PromptSessionEvent::Delta { session_id, .. }
        | PromptSessionEvent::Thinking { session_id, .. }
        | PromptSessionEvent::StdoutLine { session_id, .. }
        | PromptSessionEvent::StderrLine { session_id, .. }
        | PromptSessionEvent::TurnError { session_id, .. }
        | PromptSessionEvent::PermissionRequest { session_id, .. }
        | PromptSessionEvent::PermissionResolved { session_id, .. }
        | PromptSessionEvent::Tool { session_id, .. }
        | PromptSessionEvent::Plan { session_id, .. }
        | PromptSessionEvent::Usage { session_id, .. }
        | PromptSessionEvent::Completed { session_id, .. }
        | PromptSessionEvent::ProviderSwitched { session_id, .. }
        | PromptSessionEvent::WorkingMemory { session_id, .. } => Some(session_id.as_str()),
    }
}

fn run_remote_linked_prompt(
    link_sessions: &LinkSessionState,
    linked_index: &LinkedPromptIndex,
    client_key: &str,
    host_id: &str,
    remote_workspace_name: &str,
    options: &PromptSessionOptions,
    mut on_event: impl FnMut(PromptSessionEvent),
) -> Result<PromptSessionReport, String> {
    let mut client = link_sessions.open_fresh_client(host_id)?;
    let hello = client.ping().map_err(|e| format!("{e:#}"))?;
    let remote_cwd = resolve_remote_cwd(&mut client, remote_workspace_name, options);
    linked_index.remember(client_key, host_id);

    let images = encode_images(&options.image_paths);
    let params = json!({
        "client_run_id": client_key,
        "runtime": options.runtime,
        "prompt": options.prompt,
        "cwd": remote_cwd,
        "timeout_sec": options.timeout_sec,
        "dangerously_skip_permissions": options.dangerously_skip_permissions,
        "full_auto": options.full_auto,
        "resume_thread_id": options.resume_thread_id,
        "selected_mcps": options.selected_mcps,
        "workspace_name": remote_workspace_name,
        "provider_id": options.provider_id,
        "model": options.model,
        "browser_tools_enabled": options.browser_tools_enabled,
        "computer_use_enabled": options.computer_use_enabled,
        "images": images,
    });

    let result = client.start_prompt(params, |payload| {
        let Ok(event) = serde_json::from_value::<PromptSessionEvent>(payload) else {
            return;
        };
        if let Some(session_id) = event_session_id(&event) {
            linked_index.note_backend(session_id, client_key);
        }
        on_event(event);
    });
    linked_index.forget_client(client_key);

    match result {
        Ok(value) => {
            let mut report = serde_json::from_value::<PromptSessionReport>(value)
                .map_err(|err| format!("对面回应格式不对：{err}"))?;
            if report.cwd.trim().is_empty() {
                report.cwd = format!("{} · {}", hello.computer_name, remote_cwd);
            }
            Ok(report)
        }
        Err(err) => Err(format!(
            "那边的助手没能开始。可以改用这台电脑的助手。{err:#}"
        )),
    }
}

fn build_local_agent_preamble(
    computer_name: &str,
    host_id: &str,
    remote_cwd: &str,
    exec_prefix: &str,
) -> String {
    format!(
        "LINKED PROJECT CONTEXT:\n\
         - The project files belong to `{computer_name}` (id `{host_id}`), folder `{remote_cwd}`.\n\
         - Those files are already in your current folder. Open and edit them here; the changes go back to `{computer_name}`.\n\
         - Your agent process is running on THIS computer, using this computer's login.\n\
         - When a command must run on `{computer_name}` (tests, builds, processes), use `{exec_prefix} --cwd '{remote_cwd}' '<shell command>'`.\n\
         - Do not treat other folders on this computer as this project."
    )
}

pub fn cancel_linked_prompt(
    link_sessions: &LinkSessionState,
    index: &LinkedPromptIndex,
    client_run_id: &str,
) -> Result<bool, String> {
    let Some(host_id) = index.host_for_client(client_run_id) else {
        return Ok(false);
    };
    let mut client = link_sessions.open_fresh_client(&host_id)?;
    client
        .cancel_prompt(client_run_id)
        .map_err(|err| format!("{err:#}"))
}

pub fn resolve_linked_permission(
    link_sessions: &LinkSessionState,
    index: &LinkedPromptIndex,
    session_id: &str,
    request_id: &str,
    allow: bool,
    text: Option<&str>,
    updated_permissions_json: Option<&str>,
) -> Result<bool, String> {
    let Some(host_id) = index.host_for_backend(session_id) else {
        return Ok(false);
    };
    let mut client = link_sessions.open_fresh_client(&host_id)?;
    client
        .resolve_permission(
            session_id,
            request_id,
            allow,
            text,
            updated_permissions_json,
        )
        .map_err(|err| format!("{err:#}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_linked_workspace_parses_host_and_project() {
        assert_eq!(
            split_linked_workspace(Some("lan-abc::default")),
            Some(("lan-abc".into(), "default".into()))
        );
        assert_eq!(split_linked_workspace(Some("local-only")), None);
    }
    #[test]
    fn local_agent_preamble_points_at_the_working_copy() {
        let text = build_local_agent_preamble(
            "yydeMac-Mini",
            "lan-123",
            "/Users/yy/.agent-doctor/workspaces/default",
            "'/Applications/Agent Doctor.app/Contents/MacOS/agent-doctor-desktop' --remote-exec 'lan-123'",
        );
        assert!(text.contains("yydeMac-Mini"));
        assert!(text.contains("already in your current folder"));
        assert!(text.contains("--remote-exec 'lan-123'"));
    }
}
