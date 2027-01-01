//! Light Ask sessions for Claude Code, Codex, DeepSeek Harness, Hermes, OpenClaw, and ZCode.
//! UI consumes a shared [`PromptSessionEvent`] stream. Each runtime is an
//! [`AskBackend`] adapter (Claude: `control_request`; Codex: `app-server`;
//! Hermes/OpenClaw: headless CLI).

mod acp;
mod acp_backend;
mod antigravity;
mod backend;
mod claude;
mod codex_app_server;
mod control;
mod cursor;
mod deepseek_harness;
mod diagnostic;
pub mod doctor;
mod doctor_park;
mod hermes;
mod mcp_ensure;
mod openclaw;
mod pi;
mod plan;
mod pump;
mod qoder;
mod resume;
mod sandbox_ask;
mod think_level;
mod think_probe;
mod tool_step;
mod util;
mod vision;
mod warm;
mod workbuddy;
mod zcode;

use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

use agent_doctor_core::normalize_runtime;
pub use agent_doctor_core::usage::TokenUsage;

pub use backend::AskBackend;
pub use control::{send_error_class, PromptSessionControl};
pub use mcp_ensure::turn_wants_computer_use;
pub use plan::{PlanStep, PlanStepState};
pub use think_level::{ask_think_levels, ThinkLevel};
pub use tool_step::ToolStep;
pub use vision::{
    ask_image_support, ask_image_support_for_session, AskImageSupport, SENDABLE_IMAGE_EXTS,
};
pub use warm::{
    enable_warm_sessions, enter_standby_chat, retire_warm_runtime, retire_warm_sessions,
    shutdown_warm_sessions, StandbyChat,
};

/// The app's key or model changed. Close processes started with that key, and
/// drop built-in transcripts so the next sentence uses the new service.
/// An assistant signed in on its own account stays up.
pub fn retire_app_provider_sessions() {
    warm::retire_app_bound();
    doctor::release_all_parked();
}

pub(crate) use claude::ClaudeAskBackend;
pub(crate) use codex_app_server::CodexAskBackend;
pub(crate) use cursor::CursorAskBackend;
pub(crate) use deepseek_harness::DeepSeekHarnessAskBackend;
pub(crate) use hermes::HermesAskBackend;
pub(crate) use openclaw::OpenClawAskBackend;
pub(crate) use pi::PiAskBackend;
pub(crate) use qoder::QoderAskBackend;
pub(crate) use workbuddy::WorkbuddyAskBackend;
pub(crate) use zcode::ZcodeAskBackend;

type AskSession = &'static (dyn AskBackend + Sync);

static OPENCLAW_ASK: OpenClawAskBackend = OpenClawAskBackend;
static HERMES_ASK: HermesAskBackend = HermesAskBackend;
static DEEPSEEK_HARNESS_ASK: DeepSeekHarnessAskBackend = DeepSeekHarnessAskBackend;
static GENERIC_ACP_ASK: acp_backend::GenericAcpAskBackend = acp_backend::GenericAcpAskBackend;
static CLAUDE_ASK: ClaudeAskBackend = ClaudeAskBackend;
static CODEX_ASK: CodexAskBackend = CodexAskBackend;
static ZCODE_ASK: ZcodeAskBackend = ZcodeAskBackend;
static QODER_ASK: QoderAskBackend = QoderAskBackend;
static CURSOR_ASK: CursorAskBackend = CursorAskBackend;
static WORKBUDDY_ASK: WorkbuddyAskBackend = WorkbuddyAskBackend;
static PI_ASK: PiAskBackend = PiAskBackend;
static ANTIGRAVITY_ASK: antigravity::AntigravityAskBackend = antigravity::AntigravityAskBackend;
static DOCTOR_ASK: doctor::DoctorAskBackend = doctor::DoctorAskBackend;

/// Which runtimes have an [`AskBackend`] here. The registry in
/// `agent-doctor-core` deliberately knows nothing about ask sessions.
pub(crate) fn ask_backend(runtime_id: &str) -> Option<AskSession> {
    match runtime_id {
        "openclaw" => Some(&OPENCLAW_ASK),
        "hermes" => Some(&HERMES_ASK),
        agent_doctor_core::DEEPSEEK_HARNESS_RUNTIME_ID => Some(&DEEPSEEK_HARNESS_ASK),
        "acp" => Some(&GENERIC_ACP_ASK),
        "claude-code" => Some(&CLAUDE_ASK),
        "codex" => Some(&CODEX_ASK),
        "zcode" => Some(&ZCODE_ASK),
        "qoder" => Some(&QODER_ASK),
        "cursor" => Some(&CURSOR_ASK),
        "workbuddy" => Some(&WORKBUDDY_ASK),
        "pi" => Some(&PI_ASK),
        "antigravity" => Some(&ANTIGRAVITY_ASK),
        agent_doctor_kernel::OFFICIAL_AGENT_RUNTIME_ID => Some(&DOCTOR_ASK),
        _ => None,
    }
}

pub fn ask_runtime_ids() -> Vec<&'static str> {
    vec![
        "openclaw",
        "hermes",
        agent_doctor_core::DEEPSEEK_HARNESS_RUNTIME_ID,
        "acp",
        "claude-code",
        "codex",
        "zcode",
        "qoder",
        "cursor",
        "workbuddy",
        "pi",
        "antigravity",
        agent_doctor_kernel::OFFICIAL_AGENT_RUNTIME_ID,
    ]
}

/// Chat agents whose program is on this computer and can run ask sessions.
pub fn installed_ask_agents() -> Vec<agent_doctor_core::InstalledAgent> {
    let mut agents: Vec<agent_doctor_core::InstalledAgent> =
        agent_doctor_core::installed_agents_with_binary()
            .into_iter()
            .filter(|agent| ask_backend(&agent.id).is_some())
            .filter(|agent| ask_cli_installed(&agent.id))
            .collect();
    // The built-in doctor agent has no binary to find; it is always available.
    agents.push(agent_doctor_core::InstalledAgent {
        id: agent_doctor_kernel::OFFICIAL_AGENT_RUNTIME_ID.to_string(),
        label: "Agent Doctor".to_string(),
    });
    agents
}

/// Desktop bundles count as "installed" for the status cards, not for unified chat.
fn ask_cli_installed(runtime_id: &str) -> bool {
    match runtime_id {
        "qoder" => agent_doctor_core::adapters::qoder_cli_path().is_some(),
        "cursor" => agent_doctor_core::adapters::cursor_cli_path().is_some(),
        "workbuddy" => agent_doctor_core::adapters::workbuddy_cli_path().is_some(),
        "antigravity" => agent_doctor_core::adapters::agy_cli_path().is_some(),
        "zcode" => agent_doctor_core::adapters::locate_zcode_headless().is_some(),
        _ => true,
    }
}

static SESSION_SEQ: AtomicU64 = AtomicU64::new(1);

/// Bridge so backends keep passing `&PromptSessionOptions` while
/// `agent_doctor_core::session_env` stays free of prompt types.
pub(crate) fn collect_overlay_env_for_options(
    options: &PromptSessionOptions,
) -> std::collections::HashMap<String, String> {
    agent_doctor_core::session_env::collect_overlay_env_for_options(
        &agent_doctor_core::session_env::OverlayAskOptions {
            runtime: &options.runtime,
            model: options.model.as_deref(),
            provider_id: options.provider_id.as_deref(),
            workspace_name: options.workspace_name.as_deref(),
        },
    )
}

pub(crate) const DEFAULT_TIMEOUT_SEC: u64 = 600;
pub(crate) const MAX_TIMEOUT_SEC: u64 = 86_400;
pub(crate) const MIN_TIMEOUT_SEC: u64 = 1;
/// Cap retained combined output for the final report (UI still streams live).
pub(crate) const MAX_CAPTURE_CHARS: usize = 200_000;
pub(crate) const SUMMARY_CHARS: usize = 1_500;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromptSessionOptions {
    pub runtime: String,
    pub prompt: String,
    pub cwd: Option<std::path::PathBuf>,
    #[serde(default = "default_timeout_sec")]
    pub timeout_sec: u64,
    /// Claude Code / Hermes. Default false — UI must confirm before enabling.
    #[serde(default)]
    pub dangerously_skip_permissions: bool,
    /// Codex / OpenClaw elevated mode. Default false.
    #[serde(default)]
    pub full_auto: bool,
    /// Resume an existing thread/session id when set (Codex/Claude/Hermes/OpenClaw).
    #[serde(default)]
    pub resume_thread_id: Option<String>,
    /// MCP server names selected in Ask (e.g. `browser`). Wired into Claude/Codex config before spawn.
    #[serde(default)]
    pub selected_mcps: Vec<String>,
    /// Local pictures for this turn. Sent as real images only when the runtime
    /// and its model can see them; otherwise the prompt carries their text.
    #[serde(default)]
    pub image_paths: Vec<std::path::PathBuf>,
    /// Registered workspace name from `workspaces.yaml` (Ask session binding).
    #[serde(default)]
    pub workspace_name: Option<String>,
    /// Saved provider for this chat. Empty keeps the checked default.
    #[serde(default)]
    pub provider_id: Option<String>,
    /// Model for this chat. Empty keeps that provider's saved model.
    #[serde(default)]
    pub model: Option<String>,
    /// Desktop "操作网页" switch. `None` keeps the old prompt detection (CLI).
    /// `Some(false)` never wires browser tools for this turn.
    #[serde(default)]
    pub browser_tools_enabled: Option<bool>,
    /// Desktop "操作这台电脑" switch. `Some(true)` wires the computer MCP tools.
    #[serde(default)]
    pub computer_use_enabled: Option<bool>,
    /// Recent questions and answers, length-capped. Codex attaches this only
    /// after a resume has failed and the new thread has not started yet.
    /// A successful resume already has the thread history, so this stays unused.
    #[serde(default)]
    pub resume_fallback: Option<String>,
    /// How hard the model should think. Each backend maps it to an effort its
    /// route accepts. `None` keeps the assistant's usual behavior.
    #[serde(default)]
    pub think_level: Option<ThinkLevel>,
}

fn default_timeout_sec() -> u64 {
    DEFAULT_TIMEOUT_SEC
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PromptSessionStatus {
    Succeeded,
    Failed,
    Cancelled,
    TimedOut,
}

fn default_input_mode() -> String {
    "choice".to_string()
}

/// Why this process stopped a turn. The runtime's own tool and API timeouts
/// do not set this — they come back as tool errors or a failed turn.
/// What a runtime's read loop hands back: status, exit code, stdout, stderr,
/// and the timeout note when this process stopped the turn.
pub(crate) type PumpResult = (
    PromptSessionStatus,
    Option<i32>,
    String,
    String,
    Option<TimeoutNote>,
);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TimeoutNote {
    /// `idle`: nothing was running. `tool`: a tool was still running.
    /// `absolute`: the turn hit the hard stop.
    pub kind: String,
    pub quiet_sec: u64,
    pub elapsed_sec: u64,
    #[serde(default)]
    pub last_tool: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PromptSessionEvent {
    Started {
        session_id: String,
        runtime: String,
        cwd: String,
        command: String,
        /// Chat session that started this run. Empty for callers that still
        /// use one slot per window.
        #[serde(default)]
        client_run_id: String,
    },
    /// Live status for the ask UI (requesting / thinking / writing / tool).
    Status {
        session_id: String,
        phase: String,
        message: String,
    },
    /// Incremental assistant text (may be partial; not necessarily a full line).
    Delta {
        session_id: String,
        text: String,
    },
    /// Incremental reasoning text: Claude thinking, or Codex reasoning summary.
    Thinking {
        session_id: String,
        text: String,
    },
    StdoutLine {
        session_id: String,
        line: String,
    },
    /// Raw process output. A log, never a reply; the UI keeps it collapsed.
    StderrLine {
        session_id: String,
        line: String,
    },
    /// Why this turn failed, as the runtime reported it. `plain` means this app already
    /// wrote it for a person; otherwise it is the runtime's own words.
    TurnError {
        session_id: String,
        message: String,
        #[serde(default)]
        plain: bool,
    },
    /// Tool / command permission prompt (Claude control_request or Codex app-server).
    PermissionRequest {
        session_id: String,
        request_id: String,
        tool_name: String,
        detail: String,
        input_json: String,
        /// `choice` (allow/deny), `line` (one reply), or `secret` (one hidden reply).
        #[serde(default = "default_input_mode")]
        input_mode: String,
        /// Claude Code permission suggestions (`PermissionUpdate[]` JSON) that
        /// offer allow variants (always / this session). `None` elsewhere.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        suggestions_json: Option<String>,
    },
    /// User (or host) resolved a permission prompt.
    PermissionResolved {
        session_id: String,
        request_id: String,
        allowed: bool,
    },
    /// One tool call as fixed fields. Sent when it starts, and again with the same id
    /// once its result arrives. The matching `Status` with phase `tool` is still sent.
    Tool {
        session_id: String,
        step: Box<ToolStep>,
    },
    /// Latest checklist from a plan tool. Replaces the previous list.
    Plan {
        session_id: String,
        items: Vec<PlanStep>,
    },
    /// Tokens the runtime reported. Several in one turn add up.
    Usage {
        session_id: String,
        usage: TokenUsage,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
    },
    Completed {
        session_id: String,
        status: PromptSessionStatus,
        exit_code: Option<i32>,
        summary: String,
        /// Set only when this process stopped the turn.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout: Option<TimeoutNote>,
    },
    /// This chat moved to another saved provider; the global default stays as chosen.
    ProviderSwitched {
        session_id: String,
        provider_id: String,
        model: String,
        #[serde(default)]
        notice: String,
    },
    /// Built-in agent's structured task working memory (compact JSON sheet).
    WorkingMemory {
        session_id: String,
        memory: serde_json::Value,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromptSessionReport {
    pub session_id: String,
    pub runtime: String,
    pub cwd: String,
    pub status: PromptSessionStatus,
    pub exit_code: Option<i32>,
    pub summary: String,
    pub log_excerpt: String,
    pub duration_ms: u64,
    /// Codex thread id or Claude session id for the next turn's resume.
    #[serde(default)]
    pub runtime_thread_id: Option<String>,
    /// Tokens for this turn, when the runtime reported them.
    #[serde(default)]
    pub usage: Option<TokenUsage>,
}

/// Cooperative cancel flag shared with a running session.
#[derive(Debug, Clone, Default)]
pub struct PromptSessionCancel {
    inner: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl PromptSessionCancel {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn request(&self) {
        self.inner.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    pub fn is_requested(&self) -> bool {
        self.inner.load(std::sync::atomic::Ordering::SeqCst)
    }
    pub fn handle(&self) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
        std::sync::Arc::clone(&self.inner)
    }
}

pub fn next_session_id() -> String {
    let n = SESSION_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("ps-{n}")
}

/// Open this chat's process before the first sentence, the way a kept runtime
/// starts when its conversation is shown. Sending attaches to that process.
pub fn prewarm_prompt_session(chat_id: &str, options: &PromptSessionOptions) -> Result<()> {
    if !warm::enabled() {
        return Ok(());
    }
    let _scope = warm::StandbyScope::enter(chat_id);
    if warm::standby_key().is_none() {
        return Ok(());
    }
    warm::focus_standby();
    match options.runtime.as_str() {
        "claude-code" | "codex" | "deepseek-harness" | "workbuddy" => {}
        _ => return Ok(()),
    }
    let Some(backend) = ask_backend(&options.runtime) else {
        return Ok(());
    };
    backend.prewarm(options)
}

/// Run a one-shot prompt session, streaming lines via `on_event`.
pub fn run_prompt_session<F>(
    options: &PromptSessionOptions,
    on_event: F,
) -> Result<PromptSessionReport>
where
    F: FnMut(PromptSessionEvent),
{
    run_prompt_session_with_cancel(options, PromptSessionCancel::new(), None, on_event)
}

pub fn run_prompt_session_with_cancel<F>(
    options: &PromptSessionOptions,
    cancel: PromptSessionCancel,
    control: Option<PromptSessionControl>,
    mut on_event: F,
) -> Result<PromptSessionReport>
where
    F: FnMut(PromptSessionEvent),
{
    if options.prompt.trim().is_empty() {
        bail!("prompt must not be empty");
    }
    let runtime = normalize_runtime(&options.runtime);
    let Some(backend) = ask_backend(&runtime) else {
        let supported = ask_runtime_ids().join(", ");
        bail!("ask supports {supported} (got '{runtime}')");
    };
    let cwd = agent_doctor_core::session_launch::resolve_session_cwd(
        options.cwd.as_deref(),
        options.workspace_name.as_deref(),
    );
    // Every assistant starts its tools as part of sending. Drop missing
    // programs first so that failure never shows up on the message.
    agent_doctor_core::setup::merge::drop_unreachable_ask_tools(&cwd);
    agent_doctor_core::setup::merge::retarget_windows_mcp_hosts(&cwd);
    let mut options_slot = options.clone();
    let required_protocol = required_protocol_for_runtime(&runtime);
    let mut pending_switch: Option<agent_doctor_core::setup::FailoverSwitch> = None;
    if !cfg!(test) && failover_allowed(&runtime, &options_slot) {
        let origin = effective_provider_id(&runtime, &options_slot);
        if let Some(choice) =
            agent_doctor_core::setup::failover_while_cooling(origin, required_protocol)
        {
            prepare_failover(&runtime, &mut options_slot, &choice);
            pending_switch = Some(choice);
        }
    }
    let switched = pending_switch.is_some();
    let cancel_again = cancel.clone();
    let control_again = control.clone();
    let mut driven = drive_prompt(
        backend,
        &options_slot,
        cancel,
        control,
        pending_switch.as_ref(),
        &mut on_event,
    )?;
    if !cfg!(test)
        && failover_allowed(&runtime, &options_slot)
        && driven.report.status != PromptSessionStatus::Cancelled
        && !driven.saw_work
        && !cancel_again.is_requested()
    {
        // A hang stops as a timeout and often has no error text. Name it so
        // the outage check can see it.
        let hung = matches!(driven.report.status, PromptSessionStatus::TimedOut);
        let blob = format!(
            "{}\n{}\n{}{}",
            driven.report.summary,
            driven.report.log_excerpt,
            driven.notes,
            if hung { "\ntimeout" } else { "" }
        );
        let origin = effective_provider_id(&runtime, &options_slot);
        if switched {
            agent_doctor_core::setup::remember_provider_outage(origin, &blob);
        } else if let Some(choice) =
            agent_doctor_core::setup::failover_after_outage(origin, required_protocol, &blob)
        {
            record_turn_usage(&runtime, &options_slot, &driven);
            prepare_failover(&runtime, &mut options_slot, &choice);
            let second = drive_prompt(
                backend,
                &options_slot,
                cancel_again,
                control_again,
                Some(&choice),
                &mut on_event,
            )?;
            if second.report.status != PromptSessionStatus::Cancelled && !second.saw_work {
                let second_hung = matches!(second.report.status, PromptSessionStatus::TimedOut);
                let second_blob = format!(
                    "{}\n{}\n{}{}",
                    second.report.summary,
                    second.report.log_excerpt,
                    second.notes,
                    if second_hung { "\ntimeout" } else { "" }
                );
                let fallback_origin = effective_provider_id(&runtime, &options_slot);
                agent_doctor_core::setup::remember_provider_outage(fallback_origin, &second_blob);
            }
            driven = second;
        } else if !agent_doctor_core::setup::failure_needs_a_form_fix(&blob)
            && is_transient_rate_limit(&blob)
        {
            // Single-provider setups (e.g. 官方 alone) have no second provider to
            // fail over to. Pause briefly so a burst 429 window can clear, then
            // try once more before surfacing a failure. This chat's process was
            // not parked (the turn did not succeed); other conversations stay.
            on_event(PromptSessionEvent::Status {
                session_id: driven.report.session_id.clone(),
                phase: "requesting".into(),
                message: "模型线路正忙，正在自动重试…".into(),
            });
            if wait_unless_cancelled(&cancel_again, std::time::Duration::from_secs(4)) {
                driven = drive_prompt(
                    backend,
                    &options_slot,
                    cancel_again,
                    control_again,
                    None,
                    &mut on_event,
                )?;
            }
        }
    }
    for event in driven.held.drain(..) {
        on_event(event);
    }
    if let Some(event) = driven.completed.take() {
        on_event(event);
    }
    record_turn_usage(&runtime, &options_slot, &driven);
    Ok(driven.report)
}

struct DrivenPrompt {
    report: PromptSessionReport,
    saw_work: bool,
    notes: String,
    used_model: Option<String>,
    /// Errors from a turn that has not answered yet. Dropped when this turn
    /// switches provider, so the raw failure is not the thing left on screen.
    held: Vec<PromptSessionEvent>,
    completed: Option<PromptSessionEvent>,
}

fn drive_prompt<F>(
    backend: AskSession,
    options: &PromptSessionOptions,
    cancel: PromptSessionCancel,
    control: Option<PromptSessionControl>,
    mut pending_switch: Option<&agent_doctor_core::setup::FailoverSwitch>,
    on_event: &mut F,
) -> Result<DrivenPrompt>
where
    F: FnMut(PromptSessionEvent),
{
    let mut used = TokenUsage::default();
    let mut used_model = None;
    let mut saw_work = false;
    let mut notes = String::new();
    let mut held = Vec::new();
    let mut completed = None;
    let mut report = backend.run(options, cancel, control, &mut |event| {
        if let PromptSessionEvent::Started { session_id, .. } = &event {
            let sid = session_id.clone();
            on_event(event);
            if let Some(choice) = pending_switch.take() {
                on_event(PromptSessionEvent::ProviderSwitched {
                    session_id: sid,
                    provider_id: choice.id.clone(),
                    model: choice.model.clone(),
                    notice: choice.notice.clone(),
                });
            }
            return;
        }
        if let PromptSessionEvent::Usage { usage, model, .. } = &event {
            used.add(usage);
            if model.is_some() {
                used_model = model.clone();
            }
        }
        if event_is_work(&event) {
            saw_work = true;
            for pending in held.drain(..) {
                on_event(pending);
            }
        }
        if let Some(line) = event_failure_line(&event) {
            push_failure_note(&mut notes, line);
            if !saw_work {
                held.push(event);
                return;
            }
        }
        if matches!(event, PromptSessionEvent::Completed { .. }) {
            completed = Some(event);
        } else {
            on_event(event);
        }
    })?;
    if !used.is_empty() {
        report.usage = Some(used);
    }
    Ok(DrivenPrompt {
        report,
        saw_work,
        notes,
        used_model,
        held,
        completed,
    })
}

fn event_is_work(event: &PromptSessionEvent) -> bool {
    match event {
        PromptSessionEvent::Delta { text, .. }
        | PromptSessionEvent::Thinking { text, .. }
        | PromptSessionEvent::StdoutLine { line: text, .. } => !text.trim().is_empty(),
        PromptSessionEvent::Tool { .. } | PromptSessionEvent::PermissionRequest { .. } => true,
        _ => false,
    }
}

fn event_failure_line(event: &PromptSessionEvent) -> Option<&str> {
    match event {
        PromptSessionEvent::StderrLine { line, .. } => Some(line.as_str()),
        PromptSessionEvent::TurnError { message, .. } => Some(message.as_str()),
        _ => None,
    }
}

fn push_failure_note(notes: &mut String, line: &str) {
    const LIMIT: usize = 8_000;
    if notes.len() >= LIMIT {
        return;
    }
    if !notes.is_empty() {
        notes.push('\n');
    }
    let room = LIMIT.saturating_sub(notes.len());
    let line = line.trim();
    if line.len() <= room {
        notes.push_str(line);
    } else {
        // `room` is a byte count, so it can land inside a multi-byte character.
        notes.push_str(agent_doctor_core::text::clip_bytes(line, room));
    }
}

fn failover_allowed(runtime: &str, options: &PromptSessionOptions) -> bool {
    if matches!(
        runtime,
        agent_doctor_core::DEEPSEEK_HARNESS_RUNTIME_ID | "zcode" | "cursor" | "antigravity"
    ) {
        return false;
    }
    if agent_doctor_core::sandbox_enabled() && matches!(runtime, "claude-code" | "codex") {
        return false;
    }
    // A ChatGPT / Claude / Qoder / WorkBuddy subscription login is not one of the saved providers.
    if agent_doctor_core::turn_uses_native_account(
        runtime,
        options.model.as_deref(),
        options.provider_id.as_deref(),
    ) {
        return false;
    }
    true
}

/// Wire protocol this runtime speaks. `doctor` and `qoder` speak both OpenAI and Anthropic natively.
fn required_protocol_for_runtime(runtime: &str) -> Option<&'static str> {
    match runtime {
        "claude-code" => Some(agent_doctor_core::setup::PROTOCOL_ANTHROPIC),
        "codex" | "hermes" | "openclaw" | "workbuddy" | "acp" => {
            Some(agent_doctor_core::setup::PROTOCOL_OPENAI)
        }
        agent_doctor_kernel::OFFICIAL_AGENT_RUNTIME_ID | "qoder" | "pi" => Some("*"),
        _ => None,
    }
}

/// Which provider row this turn actually rides before any failover.
///
/// An unpinned `doctor` chat always calls `teamups-official` (never `doc.active_id`),
/// so an outage on the official line must cool `teamups-official` and fail over from
/// there instead of blaming whichever personal provider is globally active for CLI tools.
fn effective_provider_id<'a>(runtime: &str, options: &'a PromptSessionOptions) -> Option<&'a str> {
    let explicit = options
        .provider_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty());
    if explicit.is_some() {
        return explicit;
    }
    if runtime == agent_doctor_kernel::OFFICIAL_AGENT_RUNTIME_ID {
        return Some(agent_doctor_core::setup::TEAMUPS_OFFICIAL_PROVIDER_ID);
    }
    None
}

fn apply_failover(
    options: &mut PromptSessionOptions,
    choice: &agent_doctor_core::setup::FailoverSwitch,
) {
    options.provider_id = Some(choice.id.clone());
    options.model = Some(choice.model.clone());
    options.resume_thread_id = None;
}

/// Scope the failover to this chat's options without rewriting the global default
/// provider or other chats' configurations.
fn prepare_failover(
    runtime: &str,
    options: &mut PromptSessionOptions,
    choice: &agent_doctor_core::setup::FailoverSwitch,
) {
    if let Some(thread_id) = options.resume_thread_id.as_deref() {
        warm::retire_warm_thread(runtime, thread_id);
        if runtime == agent_doctor_kernel::OFFICIAL_AGENT_RUNTIME_ID {
            doctor::forget_parked(thread_id);
        }
    }
    apply_failover(options, choice);
}

fn is_transient_rate_limit(text: &str) -> bool {
    let lower = text.to_lowercase();
    let has_429 = lower
        .split(|ch: char| !ch.is_ascii_digit())
        .any(|part| part == "429");
    has_429
        || lower.contains("too many requests")
        || lower.contains("rate limit")
        || lower.contains("rate_limit")
        || text.contains("请求过于频繁")
        || text.contains("线路繁忙")
        || text.contains("都在忙")
}

fn wait_unless_cancelled(cancel: &PromptSessionCancel, total: std::time::Duration) -> bool {
    let started = std::time::Instant::now();
    while started.elapsed() < total {
        if cancel.is_requested() {
            return false;
        }
        let step = (total - started.elapsed()).min(std::time::Duration::from_millis(100));
        std::thread::sleep(step);
    }
    !cancel.is_requested()
}

fn record_turn_usage(runtime: &str, options: &PromptSessionOptions, driven: &DrivenPrompt) {
    let Some(used) = driven.report.usage else {
        return;
    };
    if cfg!(test) {
        return;
    }
    // The built-in agent defaults to the official row when the chat has no
    // pin. DeepSeek Harness receives the chat's model through its patch
    // layer — the id arriving here is already fitted to the DeepSeek
    // endpoint — so its usage attributes to the model that actually ran.
    // Its provider stays unset: usage.rs resolves the saved DeepSeek row
    // by endpoint, and the chat may be riding another provider's pin.
    let official = runtime == agent_doctor_kernel::OFFICIAL_AGENT_RUNTIME_ID;
    let model = driven.used_model.as_deref().or(options.model.as_deref());
    let provider_id = if official {
        Some(
            options
                .provider_id
                .as_deref()
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .unwrap_or(agent_doctor_core::setup::TEAMUPS_OFFICIAL_PROVIDER_ID),
        )
    } else {
        options.provider_id.as_deref()
    };
    let _ = agent_doctor_core::usage::record_turn(runtime, provider_id, model, &used);
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use super::util::TEST_ENV_LOCK;
    use super::*;
    #[cfg(unix)]
    use std::thread;
    #[cfg(unix)]
    use std::time::Duration;
    #[cfg(unix)]
    use tempfile::tempdir;
    #[cfg(unix)]
    fn write_fake_bin(dir: &std::path::Path, name: &str, script: &str) -> std::path::PathBuf {
        use std::fs;
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        fs::write(&path, script).expect("write fake bin");
        let mut perms = fs::metadata(&path).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&path, perms).unwrap();
        path
    }

    #[test]
    fn rejects_empty_prompt_and_unknown_runtime() {
        let err = run_prompt_session(
            &PromptSessionOptions {
                runtime: "claude-code".into(),
                prompt: "   ".into(),
                cwd: None,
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
            |_| {},
        )
        .unwrap_err();
        assert!(format!("{err:#}").contains("empty"));

        let err = run_prompt_session(
            &PromptSessionOptions {
                runtime: "not-a-runtime".into(),
                prompt: "hi".into(),
                cwd: None,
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
            |_| {},
        )
        .unwrap_err();
        let message = format!("{err:#}");
        assert!(message.contains("ask supports"));
        assert!(message.contains("openclaw"));
        assert!(message.contains("got 'not-a-runtime'"));
        assert!(ask_runtime_ids().contains(&"qoder"));
        assert!(ask_runtime_ids().contains(&"cursor"));
        assert!(ask_runtime_ids().contains(&"workbuddy"));
        assert!(ask_runtime_ids().contains(&"pi"));
        assert!(ask_runtime_ids().contains(&"antigravity"));
    }

    #[test]
    fn filters_harmless_lines_that_read_like_errors() {
        assert!(util::is_runtime_stderr_noise(
            "Ignored unsupported project-local config keys in C:\\Users\\Admin\\.codex\\config.toml: openai_base_url, model_provider, model_providers. If you want these settings to apply, manually set them in your user-level config.toml."
        ));
        assert!(util::is_runtime_stderr_noise(
            "[claude-code:unrecognized_model] {\"model\":\"deepseek-v4-flash\",\"query_source\":\"sdk\"}"
        ));
        assert!(!util::is_runtime_stderr_noise(
            "ERROR: Missing environment variable"
        ));
    }

    #[cfg(unix)]
    #[test]
    fn cancels_long_running_process() {
        let _guard = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempdir().unwrap();
        // Codex path now uses app-server; fake script answers handshake then sleeps.
        let bin = write_fake_bin(
            dir.path(),
            "fake-codex",
            r##"#!/usr/bin/env python3
import json, sys, time
def read():
    line=sys.stdin.readline()
    return json.loads(line) if line else None
msg=read(); print(json.dumps({"id":msg["id"],"result":{}}), flush=True)
msg=read()  # initialized
msg=read(); print(json.dumps({"id":msg["id"],"result":{"thread":{"id":"t1"}}}), flush=True)
msg=read(); print(json.dumps({"id":msg["id"],"result":{"turn":{"id":"u1"}}}), flush=True)
time.sleep(30)
"##,
        );
        std::env::set_var("AGENT_DOCTOR_CODEX_BIN", &bin);

        let cancel = PromptSessionCancel::new();
        let cancel_bg = cancel.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(200));
            cancel_bg.request();
        });

        let report = run_prompt_session_with_cancel(
            &PromptSessionOptions {
                runtime: "codex".into(),
                prompt: "hello".into(),
                cwd: Some(dir.path().to_path_buf()),
                timeout_sec: 60,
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
            cancel,
            None,
            |_| {},
        )
        .expect("session");

        std::env::remove_var("AGENT_DOCTOR_CODEX_BIN");
        assert_eq!(report.status, PromptSessionStatus::Cancelled);
        assert!(report.duration_ms < 10_000);
    }

    #[test]
    fn a_cjk_failure_note_over_the_cap_does_not_panic() {
        // The cap used to slice on a raw byte index, so a long Chinese line cut
        // inside a character and panicked the turn.
        let mut notes = String::new();
        let line = "错".repeat(3_000);
        push_failure_note(&mut notes, &line);
        assert!(notes.len() <= 8_000);
        assert!(
            line.starts_with(&notes),
            "the note stays a prefix of the line"
        );
    }

    #[test]
    fn transient_rate_limit_matches_429_and_ignores_model_ids() {
        assert!(is_transient_rate_limit(
            "exceeded retry limit, last status: 429 Too Many Requests"
        ));
        assert!(is_transient_rate_limit("官方线路繁忙，请稍后再试"));
        assert!(!is_transient_rate_limit("gpt-4290 invalid model"));
    }

    #[test]
    fn session_failover_attaches_backend_session_id_and_maps_runtime_protocols() {
        struct StubBackend;
        impl AskBackend for StubBackend {
            fn run(
                &self,
                options: &PromptSessionOptions,
                _cancel: PromptSessionCancel,
                _control: Option<PromptSessionControl>,
                on_event: &mut dyn FnMut(PromptSessionEvent),
            ) -> Result<PromptSessionReport> {
                assert_eq!(options.provider_id.as_deref(), Some("fallback-b"));
                assert_eq!(options.model.as_deref(), Some("deepseek-chat"));
                assert!(options.resume_thread_id.is_none());
                on_event(PromptSessionEvent::Started {
                    session_id: "ask-77".into(),
                    runtime: "claude-code".into(),
                    cwd: "/tmp".into(),
                    command: "claude".into(),
                    client_run_id: String::new(),
                });
                on_event(PromptSessionEvent::Delta {
                    session_id: "ask-77".into(),
                    text: "ok".into(),
                });
                Ok(PromptSessionReport {
                    session_id: "ask-77".into(),
                    runtime: "claude-code".into(),
                    cwd: "/tmp".into(),
                    status: PromptSessionStatus::Succeeded,
                    exit_code: Some(0),
                    summary: "ok".into(),
                    log_excerpt: String::new(),
                    duration_ms: 5,
                    runtime_thread_id: Some("thread-b".into()),
                    usage: None,
                })
            }
        }

        static STUB: StubBackend = StubBackend;
        let mut options = PromptSessionOptions {
            runtime: "claude-code".into(),
            prompt: "hi".into(),
            cwd: None,
            timeout_sec: 30,
            dangerously_skip_permissions: false,
            full_auto: false,
            resume_thread_id: Some("old-thread-a".into()),
            selected_mcps: Vec::new(),
            image_paths: Vec::new(),
            workspace_name: None,
            provider_id: Some("primary-a".into()),
            model: Some("claude-sonnet".into()),
            browser_tools_enabled: None,
            computer_use_enabled: None,
            resume_fallback: None,
            think_level: None,
        };
        let choice = agent_doctor_core::setup::FailoverSwitch {
            id: "fallback-b".into(),
            model: "deepseek-chat".into(),
            notice: "刚才那家连不上，这次改用 DeepSeek。".into(),
        };
        prepare_failover("claude-code", &mut options, &choice);

        let mut events = Vec::new();
        let driven = drive_prompt(
            &STUB,
            &options,
            PromptSessionCancel::new(),
            None,
            Some(&choice),
            &mut |event| events.push(event),
        )
        .expect("stub turn");
        assert!(driven.saw_work);
        assert!(matches!(
            &events[0],
            PromptSessionEvent::Started { session_id, .. } if session_id == "ask-77"
        ));
        assert!(matches!(
            &events[1],
            PromptSessionEvent::ProviderSwitched {
                session_id,
                provider_id,
                model,
                notice,
            } if session_id == "ask-77"
                && provider_id == "fallback-b"
                && model == "deepseek-chat"
                && notice.contains("DeepSeek")
        ));

        assert_eq!(
            required_protocol_for_runtime("claude-code"),
            Some("anthropic")
        );
        assert_eq!(required_protocol_for_runtime("codex"), Some("openai"));
        assert_eq!(required_protocol_for_runtime("hermes"), Some("openai"));
        assert_eq!(required_protocol_for_runtime("openclaw"), Some("openai"));
        assert_eq!(required_protocol_for_runtime("doctor"), Some("*"));

        // Unpinned `doctor` originates from `teamups-official`, not `None` (which
        // would fall back to `doc.active_id` and blame a personal CLI provider).
        let unpinned_doctor = PromptSessionOptions {
            runtime: "doctor".into(),
            provider_id: None,
            ..options.clone()
        };
        assert_eq!(
            effective_provider_id("doctor", &unpinned_doctor),
            Some(agent_doctor_core::setup::TEAMUPS_OFFICIAL_PROVIDER_ID)
        );
        let pinned_doctor = PromptSessionOptions {
            runtime: "doctor".into(),
            provider_id: Some("my-deepseek".into()),
            ..options.clone()
        };
        assert_eq!(
            effective_provider_id("doctor", &pinned_doctor),
            Some("my-deepseek")
        );
        let unpinned_codex = PromptSessionOptions {
            runtime: "codex".into(),
            provider_id: None,
            ..options
        };
        assert_eq!(effective_provider_id("codex", &unpinned_codex), None);
    }
}
