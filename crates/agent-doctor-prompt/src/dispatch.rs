//! Execution bridge for [`agent_doctor_core::proactive::dispatch`].
//!
//! Resolves the target specialist from [`BrainConfig`], runs it through the
//! shared `prompt_session` machinery with safe defaults, and writes the
//! outcome back into Agent Doctor's `proactive-log.md`.

use std::collections::HashSet;

use anyhow::Result;

use agent_doctor_core::proactive::{
    assemble_dispatch_prompt, record_dispatch_outcome, resolve_dispatch, BrainConfig,
    DispatchDecision, DispatchOutcome, DispatchRequest, DEFAULT_BRAIN_RUNTIME,
};

use crate::prompt_session::{
    installed_ask_agents, run_prompt_session_with_cancel, PromptSessionCancel,
    PromptSessionControl, PromptSessionEvent, PromptSessionOptions, PromptSessionReport,
    PromptSessionStatus,
};

/// Execute a [`DispatchRequest`] using the installed runtimes on this machine.
pub fn execute_dispatch<F>(
    config: &BrainConfig,
    request: &DispatchRequest,
    on_event: F,
) -> Result<DispatchOutcome>
where
    F: FnMut(PromptSessionEvent),
{
    execute_dispatch_with_cancel(config, request, PromptSessionCancel::new(), None, on_event)
}

/// Execute a [`DispatchRequest`] with cooperative cancellation and optional
/// interactive permission control.
pub fn execute_dispatch_with_cancel<F>(
    config: &BrainConfig,
    request: &DispatchRequest,
    cancel: PromptSessionCancel,
    control: Option<PromptSessionControl>,
    mut on_event: F,
) -> Result<DispatchOutcome>
where
    F: FnMut(PromptSessionEvent),
{
    let available: HashSet<String> = installed_ask_agents()
        .into_iter()
        .map(|agent| agent.id)
        .collect();

    execute_dispatch_with_runner(
        config,
        request,
        |runtime| runtime == DEFAULT_BRAIN_RUNTIME || available.contains(runtime),
        |options| {
            let mut collected_text = String::new();
            let report = run_prompt_session_with_cancel(
                options,
                cancel.clone(),
                control.clone(),
                |event| {
                    if let PromptSessionEvent::Delta { ref text, .. } = event {
                        collected_text.push_str(text);
                    }
                    on_event(event);
                },
            )?;
            Ok((report, collected_text))
        },
    )
}

/// Testable core of the dispatch closed loop:
/// resolve specialist -> assemble context prompt -> run session -> write memory.
pub fn execute_dispatch_with_runner<Avail, Run>(
    config: &BrainConfig,
    request: &DispatchRequest,
    is_available: Avail,
    mut run: Run,
) -> Result<DispatchOutcome>
where
    Avail: Fn(&str) -> bool,
    Run: FnMut(&PromptSessionOptions) -> Result<(PromptSessionReport, String)>,
{
    let decision: DispatchDecision = resolve_dispatch(config, request, is_available);
    let assembled_prompt = assemble_dispatch_prompt(request, &decision);

    let options = PromptSessionOptions {
        runtime: decision.runtime.clone(),
        prompt: assembled_prompt,
        cwd: request.project_path.clone(),
        timeout_sec: 300,
        // Unattended or dispatched runs never escalate permissions silently.
        dangerously_skip_permissions: false,
        full_auto: false,
        resume_thread_id: None,
        selected_mcps: Vec::new(),
        image_paths: Vec::new(),
        workspace_name: request.workspace_name.clone(),
        provider_id: None,
        model: decision.model.clone(),
        browser_tools_enabled: Some(request.browser_tools_enabled),
        computer_use_enabled: Some(request.computer_use_enabled),
        resume_fallback: None,
        think_level: None,
    };

    let mut outcome = match run(&options) {
        Ok((report, delta_text)) => {
            let succeeded = report.status == PromptSessionStatus::Succeeded;
            let text = delta_text.trim();
            let summary = if !text.is_empty() {
                text.to_string()
            } else {
                report.summary.trim().to_string()
            };
            DispatchOutcome {
                task_id: request.task_id.clone(),
                title: request.title.clone(),
                decision,
                succeeded,
                summary: if succeeded { summary } else { String::new() },
                error: if succeeded {
                    None
                } else {
                    Some(if !report.summary.trim().is_empty() {
                        report.summary
                    } else {
                        format!("session ended with status {:?}", report.status)
                    })
                },
                memory_entry_written: false,
            }
        }
        Err(err) => DispatchOutcome {
            task_id: request.task_id.clone(),
            title: request.title.clone(),
            decision,
            succeeded: false,
            summary: String::new(),
            error: Some(err.to_string()),
            memory_entry_written: false,
        },
    };

    if config.remember_outcomes
        && record_dispatch_outcome(request.project_path.as_deref(), &outcome).is_ok()
    {
        outcome.memory_entry_written = true;
    }

    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_doctor_core::proactive::{DispatchPermission, SpecialistSlot, TaskKind};

    fn fake_report(
        runtime: &str,
        status: PromptSessionStatus,
        summary: &str,
    ) -> PromptSessionReport {
        let exit_code = Some(if status == PromptSessionStatus::Succeeded {
            0
        } else {
            1
        });
        PromptSessionReport {
            session_id: "sess-1".to_string(),
            runtime: runtime.to_string(),
            cwd: ".".to_string(),
            status,
            exit_code,
            summary: summary.to_string(),
            log_excerpt: String::new(),
            duration_ms: 42,
            runtime_thread_id: None,
            usage: None,
        }
    }

    #[test]
    fn closed_loop_routes_to_specialist_runs_and_writes_memory() {
        let project = tempfile::tempdir().unwrap();
        let cfg = BrainConfig {
            brain_runtime: "doctor".to_string(),
            brain_model: None,
            default_worker_runtime: None,
            specialists: vec![SpecialistSlot {
                id: "coding".to_string(),
                label: "写代码".to_string(),
                kinds: vec![TaskKind::Coding],
                runtime: "claude-code".to_string(),
                model: Some("claude-sonnet".to_string()),
                fallback_runtime: Some("codex".to_string()),
                enabled: true,
            }],
            remember_outcomes: true,
        };

        let req = DispatchRequest {
            task_id: "t-100".to_string(),
            title: "梳理接口改动".to_string(),
            kind: TaskKind::Coding,
            prompt: "Summarize API changes in this project.".to_string(),
            project_path: Some(project.path().to_path_buf()),
            workspace_name: Some("agent-doctor".to_string()),
            preferred_runtime: None,
            permission: DispatchPermission::Readonly,
            context_notes: vec!["输出用中文一句话总结".to_string()],
            browser_tools_enabled: false,
            computer_use_enabled: false,
        };

        let mut seen_runtime = String::new();
        let mut seen_prompt = String::new();
        let mut seen_skip_perms = true;

        let outcome = execute_dispatch_with_runner(
            &cfg,
            &req,
            |rt| rt == "claude-code",
            |opts| {
                seen_runtime = opts.runtime.clone();
                seen_prompt = opts.prompt.clone();
                seen_skip_perms = opts.dangerously_skip_permissions;
                Ok((
                    fake_report(&opts.runtime, PromptSessionStatus::Succeeded, "done"),
                    "新增了 BrainConfig 与派活接口，现有链路未受影响。".to_string(),
                ))
            },
        )
        .unwrap();

        assert_eq!(seen_runtime, "claude-code");
        assert!(seen_prompt.contains("输出用中文一句话总结"));
        assert!(!seen_skip_perms);
        assert!(outcome.succeeded);
        assert!(outcome.memory_entry_written);
        assert_eq!(outcome.decision.slot_id.as_deref(), Some("coding"));

        let log_path =
            agent_doctor_core::proactive::proactive_log_path(Some(project.path())).unwrap();
        let log_text = std::fs::read_to_string(&log_path).unwrap();
        assert!(log_text.contains("[结论] 梳理接口改动（claude-code）：新增了 BrainConfig"));
    }

    #[test]
    fn closed_loop_falls_back_to_builtin_doctor_when_specialists_missing() {
        let project = tempfile::tempdir().unwrap();
        let cfg = BrainConfig {
            brain_runtime: "doctor".to_string(),
            brain_model: Some("fast-local".to_string()),
            default_worker_runtime: Some("openclaw".to_string()),
            specialists: vec![SpecialistSlot {
                id: "coding".to_string(),
                label: "写代码".to_string(),
                kinds: vec![TaskKind::Coding],
                runtime: "claude-code".to_string(),
                model: None,
                fallback_runtime: None,
                enabled: true,
            }],
            remember_outcomes: false,
        };

        let req = DispatchRequest {
            task_id: "t-101".to_string(),
            title: "巡检状态".to_string(),
            kind: TaskKind::Coding,
            prompt: "Check health.".to_string(),
            project_path: Some(project.path().to_path_buf()),
            workspace_name: None,
            preferred_runtime: None,
            permission: DispatchPermission::Readonly,
            context_notes: Vec::new(),
            browser_tools_enabled: false,
            computer_use_enabled: false,
        };

        let outcome = execute_dispatch_with_runner(
            &cfg,
            &req,
            |_| false,
            |opts| {
                assert_eq!(opts.runtime, "doctor");
                assert_eq!(opts.model.as_deref(), Some("fast-local"));
                Ok((
                    fake_report("doctor", PromptSessionStatus::Succeeded, "健康"),
                    String::new(),
                ))
            },
        )
        .unwrap();

        assert!(outcome.succeeded);
        assert!(outcome.decision.fell_back);
        assert!(!outcome.memory_entry_written);
        assert_eq!(outcome.summary, "健康");
    }
}
