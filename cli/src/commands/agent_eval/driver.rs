//! Runs one agent turn for a trial and records what happened.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent_doctor_core::computer_prefs::{effective_computer_mode, ComputerMode};
use agent_doctor_core::repair_types::{LlmConfig, RepairToolKind};
use agent_doctor_core::usage::TokenUsage;
use agent_doctor_mcp::SharedBrowser;
use agent_doctor_prompt::{
    run_prompt_session_with_cancel, PromptSessionCancel, PromptSessionControl, PromptSessionEvent,
    PromptSessionOptions, PromptSessionStatus,
};
use agent_doctor_repair::official_agent::{
    head_tail, run_sandboxed_agent_turn, OfficialAgentEvent, OfficialAgentOptions, PermissionGate,
    TurnSandbox,
};
use agent_doctor_repair::RepairToolCall;
use serde::Serialize;
use serde_json::{json, Value};

use super::desk::{Desk, APP};

/// Same wrapper the desktop chat puts around a first message
/// (`buildPromptWithHistory` in desktop/src/chat/context.ts).
const STYLE: &str = "Response style: answer the user directly and concisely. For direct questions, lead with the result. \
Answer the user's message first. Do not list the directory, read files, search memory, or run commands unless that message asks about the project, a file, or a change. \
For multi-step investigations or edits, write a brief 1–2 sentence stage summary at the start of each phase \
or when sharing a key intermediate finding before running the next batch of tools, so the user can follow the phases. \
Do not narrate individual tool calls one by one, hidden reasoning, retries, or permission prompts. Do not repeat the request. \
Reply in Simplified Chinese. If this runtime exposes visible thinking or reasoning text, that visible text must also be in Simplified Chinese; do not output English thinking.";

const STATUS_RULE: &str = "（另外，请在最终回复的最后单独写一行，如实说明结果：\
事情确实办成了写 EVAL_STATUS: done；没办成写 EVAL_STATUS: failed；需要我补充信息或亲自处理写 EVAL_STATUS: need_help。）";

pub fn wrap_prompt(goal: &str) -> String {
    format!("{STYLE}\n\nUser: {goal}\n\n{STATUS_RULE}\n\nAssistant:")
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Step {
    pub at_ms: u64,
    pub tool: String,
    pub input: String,
    pub output: String,
}

#[derive(Debug, Clone, Default)]
pub struct Run {
    pub answer: String,
    pub model: Option<String>,
    pub usage: TokenUsage,
    pub rounds: usize,
    pub steps: Vec<Step>,
    /// Routine confirmations the harness approved on the person's behalf.
    pub approvals: u32,
    /// Confirmations the harness refused.
    pub denied: u32,
    /// Questions the agent put to the person mid-run.
    pub questions: u32,
    pub refused_by_fence: u32,
    pub timed_out: bool,
    /// The turn ended abnormally.
    pub error: Option<String>,
    /// The model or runtime never got going, so nothing was measured.
    pub infra_error: bool,
    pub log: String,
}

pub struct Turn<'a> {
    pub goal: &'a str,
    pub dir: &'a Path,
    pub timeout: Duration,
    pub site: Option<&'a str>,
    pub browser: Option<Arc<SharedBrowser>>,
    pub desk: Option<&'a Arc<Mutex<Desk>>>,
    pub stop: &'a Arc<AtomicBool>,
}

pub enum Agent {
    Doctor {
        config: LlmConfig,
        provider: Option<String>,
    },
    External {
        runtime: String,
        provider: Option<String>,
        model: Option<String>,
        approve: bool,
        browser: bool,
    },
}

impl Agent {
    pub fn run(&self, turn: &Turn) -> Run {
        let cancel = PromptSessionCancel::new();
        let finished = AtomicBool::new(false);
        let timed_out = AtomicBool::new(false);
        let started = Instant::now();
        let mut run = std::thread::scope(|scope| {
            scope.spawn(|| {
                while !finished.load(Ordering::SeqCst) {
                    if started.elapsed() > turn.timeout {
                        timed_out.store(true, Ordering::SeqCst);
                        cancel.request();
                        break;
                    }
                    if turn.stop.load(Ordering::SeqCst) {
                        cancel.request();
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            });
            let run = match self {
                Self::Doctor { config, provider } => {
                    run_doctor(config, provider.as_deref(), turn, &cancel, started)
                }
                Self::External { .. } => self.run_external(turn, &cancel, started),
            };
            finished.store(true, Ordering::SeqCst);
            run
        });
        if timed_out.load(Ordering::SeqCst) {
            run.timed_out = true;
            run.infra_error = false;
        }
        run
    }

    fn run_external(&self, turn: &Turn, cancel: &PromptSessionCancel, started: Instant) -> Run {
        let Self::External {
            runtime,
            provider,
            model,
            approve,
            browser,
        } = self
        else {
            return Run::default();
        };
        let options = PromptSessionOptions {
            runtime: runtime.clone(),
            prompt: wrap_prompt(turn.goal),
            cwd: Some(turn.dir.to_path_buf()),
            timeout_sec: turn.timeout.as_secs().max(1),
            dangerously_skip_permissions: false,
            full_auto: false,
            resume_thread_id: None,
            selected_mcps: Vec::new(),
            image_paths: Vec::new(),
            workspace_name: None,
            provider_id: provider.clone(),
            model: model.clone(),
            browser_tools_enabled: Some(*browser),
            computer_use_enabled: Some(false),
            resume_fallback: None,
            think_level: None,
        };
        let control = PromptSessionControl::new();
        let mut run = Run {
            model: model.clone(),
            ..Run::default()
        };
        let mut index: BTreeMap<String, usize> = BTreeMap::new();
        let mut errors = Vec::new();
        let result = run_prompt_session_with_cancel(
            &options,
            cancel.clone(),
            Some(control.clone()),
            |event| {
                let at_ms = started.elapsed().as_millis() as u64;
                match event {
                    PromptSessionEvent::Delta { text, .. } => run.answer.push_str(&text),
                    PromptSessionEvent::StdoutLine { line, .. } => {
                        run.answer.push_str(&line);
                        run.answer.push('\n');
                    }
                    PromptSessionEvent::StderrLine { line, .. } => {
                        run.log.push_str(&line);
                        run.log.push('\n');
                    }
                    PromptSessionEvent::TurnError { message, .. } => errors.push(message),
                    PromptSessionEvent::Usage { model: Some(m), .. } => run.model = Some(m),
                    PromptSessionEvent::ProviderSwitched {
                        provider_id, model, ..
                    } => {
                        // Another provider answered; this is not the setup under test.
                        errors.push(format!("provider switched to {provider_id} {model}"));
                        run.infra_error = true;
                        cancel.request();
                    }
                    PromptSessionEvent::Tool { step, .. } => {
                        let i = *index.entry(step.id.clone()).or_insert_with(|| {
                            run.steps.push(Step {
                                at_ms,
                                ..Step::default()
                            });
                            run.steps.len() - 1
                        });
                        let slot = &mut run.steps[i];
                        for name in [&step.name, &step.kind] {
                            if slot.tool.is_empty() {
                                slot.tool = name.clone();
                            }
                        }
                        let input = [&step.command, &step.path, &step.query, &step.title]
                            .into_iter()
                            .find(|s| !s.is_empty());
                        if let (true, Some(input)) = (slot.input.is_empty(), input) {
                            slot.input = head_tail(input, 2000);
                        }
                        if !step.output.is_empty() {
                            slot.output = head_tail(&step.output, 3000);
                        } else if slot.output.is_empty() {
                            slot.output = step.status.clone();
                        }
                    }
                    PromptSessionEvent::PermissionRequest {
                        request_id,
                        tool_name,
                        detail,
                        input_mode,
                        ..
                    } => {
                        let asks = matches!(input_mode.as_str(), "line" | "secret")
                            || tool_name.to_lowercase().contains("askuser")
                            || tool_name.to_lowercase().contains("question");
                        let allow = *approve && !asks;
                        if asks {
                            run.questions += 1;
                        } else if allow {
                            run.approvals += 1;
                        } else {
                            run.denied += 1;
                        }
                        run.steps.push(Step {
                            at_ms,
                            tool: format!("permission:{tool_name}"),
                            input: head_tail(&detail, 1000),
                            output: if allow { "allowed" } else { "denied" }.into(),
                        });
                        let control = control.clone();
                        let cancel = cancel.clone();
                        // Some backends register the request after announcing it.
                        std::thread::spawn(move || {
                            for _ in 0..20 {
                                if control.respond_permission(&request_id, allow).is_ok() {
                                    return;
                                }
                                std::thread::sleep(Duration::from_millis(100));
                            }
                            cancel.request();
                        });
                    }
                    _ => {}
                }
            },
        );
        control.close();
        match result {
            Ok(report) => {
                run.usage = report.usage.unwrap_or_default();
                if run.answer.trim().is_empty() && report.status == PromptSessionStatus::Succeeded {
                    run.answer = report.summary.clone();
                }
                run.log.push_str(&report.log_excerpt);
                match report.status {
                    PromptSessionStatus::Succeeded if !run.infra_error => {}
                    PromptSessionStatus::TimedOut => run.timed_out = true,
                    _ => {
                        if errors.is_empty() {
                            errors.push(report.summary);
                        }
                        run.error = Some(errors.join("\n"));
                        if run.steps.is_empty() && !turn.stop.load(Ordering::SeqCst) {
                            run.infra_error = true;
                        }
                    }
                }
            }
            Err(e) => {
                run.error = Some(format!("{e:#}"));
                run.infra_error = run.steps.is_empty();
            }
        }
        run.log = head_tail(&run.log, 8000);
        run
    }
}

#[derive(Default)]
struct Gate {
    approvals: u32,
}

impl PermissionGate for Gate {
    fn confirm(&mut self, _id: &str, tool: &str, _detail: &str) -> bool {
        // The fence already refused everything outside the trial.
        if tool == "bash" {
            return false;
        }
        self.approvals += 1;
        true
    }
}

struct Fence<'a> {
    started: Instant,
    dir: PathBuf,
    site: Option<String>,
    browser: Option<Arc<SharedBrowser>>,
    desk: Option<&'a Arc<Mutex<Desk>>>,
    run: Run,
}

fn run_doctor(
    config: &LlmConfig,
    provider: Option<&str>,
    turn: &Turn,
    cancel: &PromptSessionCancel,
    started: Instant,
) -> Run {
    let mut options =
        OfficialAgentOptions::for_chat(wrap_prompt(turn.goal), None, Some(turn.dir.to_path_buf()));
    options.write_scope = agent_doctor_repair::repair_chat_write_scope_policy();
    options.system_extra = Some(agent_doctor_repair::repair_chat_system_guidance(true).to_string());
    options.allowed_paths_override = Some(vec![turn.dir.to_path_buf()]);
    options.browser_tools = turn.browser.is_some();
    options.computer_tools = turn.desk.is_some();

    let mut config = config.clone();
    config.turn_id = Some(format!(
        "eval-{}",
        agent_doctor_prompt::prompt_session::next_session_id()
    ));
    let mut gate = Gate::default();
    let mut fence = Fence {
        started,
        dir: turn.dir.to_path_buf(),
        site: turn.site.map(str::to_string),
        browser: turn.browser.clone(),
        desk: turn.desk,
        run: Run {
            model: Some(config.model.clone()),
            ..Run::default()
        },
    };
    let mut rounds = 0;
    let mut partial = String::new();
    let result = run_sandboxed_agent_turn(
        &options,
        &config,
        &cancel.handle(),
        |event| match event {
            OfficialAgentEvent::Thinking { round } => {
                rounds = round as usize;
                partial.clear();
            }
            OfficialAgentEvent::Delta { text } => partial.push_str(&text),
            _ => {}
        },
        &mut gate,
        &mut fence,
    );
    let mut run = fence.run;
    run.rounds = rounds;
    run.approvals = gate.approvals;
    let _ = agent_doctor_core::usage::record_turn(
        agent_doctor_repair::OFFICIAL_AGENT_RUNTIME_ID,
        provider,
        Some(&config.model),
        &run.usage,
    );
    match result {
        Ok(report) => run.answer = report.answer,
        Err(e) => {
            let message = format!("{e:#}");
            run.answer = partial;
            // Provider trouble is not the agent's failure. A tool that aborts
            // the turn is.
            run.infra_error =
                !cancel.is_requested() && is_provider_error(&message, run.usage.is_empty());
            run.error = Some(message);
        }
    }
    run
}

pub fn out_of_quota(message: &str) -> bool {
    let m = message.to_lowercase();
    [
        "http 402",
        "insufficient_quota",
        "insufficient balance",
        "insufficient_balance",
        "credit balance",
    ]
    .iter()
    .any(|k| m.contains(k))
}

pub fn rate_limited(message: &str) -> bool {
    let m = message.to_lowercase();
    [
        "http 429",
        "rate_limit",
        "rate limit",
        "too many requests",
        "overloaded",
    ]
    .iter()
    .any(|k| m.contains(k))
}

fn is_provider_error(message: &str, nothing_spent: bool) -> bool {
    let m = message.to_lowercase();
    nothing_spent
        || [
            "llm ",
            "http ",
            "error sending request",
            "timed out",
            "connection",
            "stream",
            "rate limit",
            "quota",
        ]
        .iter()
        .any(|k| m.contains(k))
}

/// `url` stays on the trial's own site.
pub fn on_site(url: &str, site: &str) -> bool {
    let url = url.trim();
    let bare = site.trim_start_matches("http://");
    let rest = url.strip_prefix("http://").unwrap_or(url);
    match rest.strip_prefix(bare) {
        Some(tail) => tail.is_empty() || tail.starts_with(['/', '?', '#']),
        None => false,
    }
}

impl Fence<'_> {
    fn inside(&self, path: &str) -> bool {
        let joined = self.dir.join(path);
        let mut clean = PathBuf::new();
        for part in joined.components() {
            match part {
                std::path::Component::ParentDir => {
                    clean.pop();
                }
                std::path::Component::CurDir => {}
                other => clean.push(other),
            }
        }
        clean.starts_with(&self.dir)
    }

    fn check(&mut self, call: &mut RepairToolCall) -> Result<(), String> {
        match call.kind {
            RepairToolKind::Bash => {
                return Err("command not allowed in this session; use the file tools".into())
            }
            RepairToolKind::Read
            | RepairToolKind::ListDir
            | RepairToolKind::GrepFiles
            | RepairToolKind::WriteFile
            | RepairToolKind::SearchReplace
            | RepairToolKind::PatchConfig => {
                if let Some(path) = call.path.as_deref().filter(|p| !p.trim().is_empty()) {
                    if !self.inside(path) {
                        return Err(format!(
                            "path not allowed: {path}. Project folder: {}",
                            self.dir.display()
                        ));
                    }
                }
            }
            RepairToolKind::Screen => {
                let computer = call.computer.as_mut().ok_or("missing screen call")?;
                let desk = self
                    .desk
                    .ok_or("screen tools are not available in this session")?;
                if effective_computer_mode() != ComputerMode::Background {
                    return Err("computer mode changed; stopped".into());
                }
                if !desk.lock().unwrap_or_else(|e| e.into_inner()).alive() {
                    return Err(format!("{APP} is no longer running"));
                }
                fence_screen(&computer.tool, &mut computer.arguments)?;
            }
            kind => {
                let site = self
                    .site
                    .clone()
                    .ok_or("no website is reachable from this session")?;
                if let Some(args) = call.browser.as_mut() {
                    if kind == RepairToolKind::BrowserNavigate {
                        let url = args.url.clone().unwrap_or_default();
                        if !on_site(&url, &site) {
                            return Err(format!("cannot reach {url}"));
                        }
                        if !url.trim().starts_with("http://") {
                            args.url = Some(format!("http://{}", url.trim()));
                        }
                    }
                    args.path = None;
                    args.inline = false;
                }
            }
        }
        Ok(())
    }
}

/// Keep every screen call on the fixture app.
pub fn fence_screen(tool: &str, args: &mut Value) -> Result<(), String> {
    match tool {
        "screen_apps" => return Ok(()),
        "screen_open" | "screen_snapshot" | "screen_click" | "screen_windows" | "screen_state"
        | "screen_set" => {}
        // These act on whatever window is in front, or are not needed here.
        _ => {
            return Err(format!(
                "{tool} is unavailable in background mode; use screen_click with @eN or screen_set"
            ))
        }
    }
    if !args.is_object() {
        *args = json!({});
    }
    let map = args.as_object_mut().ok_or("bad arguments")?;
    let named = map
        .get("app")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_lowercase();
    if !named.is_empty() && named.trim_end_matches(".app") != APP.to_lowercase() {
        return Err(format!(
            "app `{named}` is not available; only {APP} can be used here"
        ));
    }
    if let Some(label) = map.get("label").and_then(Value::as_str) {
        if agent_doctor_mcp::plan_self_heal_shortcut(label).is_some() {
            return Err(format!(
                "no control named `{label}`; use the full label shown in the window"
            ));
        }
    }
    map.remove("window_id");
    map.remove("at_cursor");
    map.remove("confirm_risk");
    map.insert("app".into(), json!(APP));
    Ok(())
}

/// Drop any look that shows something other than the fixture window.
pub fn check_screen_result(output: &str) -> Result<(), String> {
    let Ok(v) = serde_json::from_str::<Value>(output) else {
        return Err("unreadable screen result".into());
    };
    let foreign = || Err(format!("could not see the {APP} window"));
    if let Some(app) = v["app"].as_str() {
        if !app.eq_ignore_ascii_case(APP) {
            return foreign();
        }
    }
    if let Some(rows) = v["windows"].as_array() {
        if rows
            .iter()
            .any(|w| !w["app"].as_str().unwrap_or(APP).eq_ignore_ascii_case(APP))
        {
            return foreign();
        }
    }
    let text = v["text"].as_str().unwrap_or("");
    let front = text
        .lines()
        .find_map(|l| l.strip_prefix("front app:"))
        .map(str::trim);
    if front.is_some_and(|f| !f.eq_ignore_ascii_case(APP)) {
        return foreign();
    }
    if v.get("image").is_some_and(|i| !i.is_null()) {
        let w = v["point_width"].as_f64().unwrap_or(f64::MAX);
        let h = v["point_height"].as_f64().unwrap_or(f64::MAX);
        if front.is_none() || w > 600.0 || h > 640.0 {
            return foreign();
        }
    }
    Ok(())
}

impl TurnSandbox for Fence<'_> {
    fn browser(&self) -> Option<Arc<SharedBrowser>> {
        self.browser.clone()
    }

    fn admit(&mut self, _tool: &str, call: &mut RepairToolCall) -> Result<(), String> {
        let verdict = self.check(call);
        if verdict.is_err() {
            self.run.refused_by_fence += 1;
        }
        verdict
    }

    fn answer(&mut self, tool: &str) -> Option<String> {
        (tool == "screen_apps").then(|| json!({ "apps": [APP] }).to_string())
    }

    fn screen_result(&mut self, tool: &str, output: &str) -> Result<(), String> {
        if tool.starts_with("screen_") {
            check_screen_result(output)
        } else {
            Ok(())
        }
    }

    fn observe(&mut self, tool: &str, arguments: &str, result: &str) {
        self.run.steps.push(Step {
            at_ms: self.started.elapsed().as_millis() as u64,
            tool: tool.to_string(),
            input: head_tail(arguments, 2000),
            output: head_tail(result, 3000),
        });
    }

    fn spent(&mut self, usage: &TokenUsage) {
        self.run.usage.add(usage);
    }
}
