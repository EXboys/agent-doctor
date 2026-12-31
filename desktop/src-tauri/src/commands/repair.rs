use agent_doctor_core::{
    build_repair_preview_from_bundle, execute_install_with_progress, needs_binary_install,
    probe_current_service, probe_runtime, probe_runtime_live, run_doctor, suggest_runtime_repairs,
    uninstall_runtime, CurrentServiceProbeReport, InstallOptions, InstallProgressEvent,
    InstallReport, ProbeCategory, ProbeStatus, RuntimeLiveProbeReport, RuntimeProbeReport,
};
use agent_doctor_mcp::{smoke_browser_navigate, SmokeOptions};
use agent_doctor_repair::{
    execute_repair, list_runtime_backup_ids, restore_runtime_backup, RepairExecuteOptions,
    RepairExecuteReport, RestoreReport,
};
use serde::Serialize;
use std::collections::HashSet;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager};

use crate::{remember_tray_health, update_tray_tooltip};

#[derive(Debug, Default, Serialize)]
struct RepairPreviewSummary {
    pass: usize,
    warn: usize,
    fail: usize,
    not_applicable: usize,
    not_checked: usize,
}

#[derive(Debug, Serialize)]
struct RepairPreviewCheck {
    id: String,
    title: String,
    status: String,
    /// `fault` / `unverified` / `hardening` / `healthy` — the claim's evidence
    /// class, so the UI never shows a static gap as a runtime failure.
    category: String,
    message: String,
    details: Vec<String>,
}

#[derive(Debug, Serialize)]
struct SuggestedRepairItem {
    id: String,
    title: String,
    description: String,
    auto_fixable: bool,
}

#[derive(Debug, Serialize)]
struct SkippedRepairItem {
    id: String,
    reason: String,
}

#[derive(Debug, Serialize)]
pub struct BrowserSmokeSummary {
    ok: bool,
    detail: String,
}

#[derive(Debug, Serialize)]
struct RepairExecuteSummary {
    backup_id: String,
    backup_root: String,
    executed: Vec<String>,
    skipped: Vec<SkippedRepairItem>,
    verification_summary: String,
    rollback_hint: String,
    guide_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    browser_smoke: Option<BrowserSmokeSummary>,
}

impl From<&RepairExecuteReport> for RepairExecuteSummary {
    fn from(report: &RepairExecuteReport) -> Self {
        Self {
            backup_id: report.backup.id.clone(),
            backup_root: report.backup.root.clone(),
            executed: report.executed_action_ids.clone(),
            skipped: report
                .skipped_actions
                .iter()
                .map(|item| SkippedRepairItem {
                    id: item.id.clone(),
                    reason: item.reason.clone(),
                })
                .collect(),
            verification_summary: report.audit.verification_summary.clone(),
            rollback_hint: report.audit.rollback_hint.clone(),
            guide_path: report.guide_path.clone(),
            browser_smoke: None,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct RestoreSummary {
    backup_id: String,
    backup_root: String,
    restored_files: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    notices: Vec<String>,
}

impl From<&RestoreReport> for RestoreSummary {
    fn from(report: &RestoreReport) -> Self {
        Self {
            backup_id: report.backup_id.clone(),
            backup_root: report.backup_root.clone(),
            restored_files: report.restored_files.clone(),
            notices: report.notices.clone(),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct InstallRuntimeResponse {
    runtime_id: String,
    install_needed: bool,
    install_succeeded: bool,
    install_attempts: u8,
    install_log_path: Option<String>,
    manual_fallback: Vec<String>,
    skipped: Vec<SkippedRepairItem>,
    after_installed: bool,
}

impl From<&InstallReport> for InstallRuntimeResponse {
    fn from(report: &InstallReport) -> Self {
        Self {
            runtime_id: report.runtime_id.clone(),
            install_needed: report.install_needed,
            install_succeeded: report.install_succeeded,
            install_attempts: report.install_attempts,
            install_log_path: report.install_log_path.clone(),
            manual_fallback: report.manual_fallback.clone(),
            skipped: report
                .skipped_actions
                .iter()
                .map(|item| SkippedRepairItem {
                    id: item.id.clone(),
                    reason: item.reason.clone(),
                })
                .collect(),
            after_installed: !needs_binary_install(&report.after_probe),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct RepairPreviewResponse {
    runtime_id: String,
    display_name: String,
    summary: RepairPreviewSummary,
    checks: Vec<RepairPreviewCheck>,
    /// Where the agent's API key actually lives (`.env`, process environment,
    /// app wiring…) when the probe could tell. Answers "why is this still ok".
    #[serde(skip_serializing_if = "Option::is_none")]
    credential_source: Option<String>,
    plan_summary: String,
    suggested_repairs: Vec<SuggestedRepairItem>,
    can_apply_repair: bool,
    backup_ids: Vec<String>,
    last_execute: Option<RepairExecuteSummary>,
}

fn probe_status_label(status: ProbeStatus) -> &'static str {
    match status {
        ProbeStatus::Pass => "pass",
        ProbeStatus::Warn => "warn",
        ProbeStatus::Fail => "fail",
        ProbeStatus::NotApplicable => "n/a",
        ProbeStatus::NotChecked => "not checked",
    }
}

fn probe_category_label(category: ProbeCategory) -> &'static str {
    match category {
        ProbeCategory::Fault => "fault",
        ProbeCategory::Unverified => "unverified",
        ProbeCategory::Hardening => "hardening",
        ProbeCategory::Healthy => "healthy",
    }
}

/// The probes use per-runtime fact wording; the desktop knows a few tokens.
fn normalize_credential_source(value: &str) -> String {
    match value {
        "process environment" => "process_env".into(),
        "Agent Doctor wiring" => "app_wiring".into(),
        "subscription" => "subscription".into(),
        other => other.to_string(),
    }
}

fn build_repair_preview_response(
    report: RuntimeProbeReport,
    last_execute: Option<RepairExecuteSummary>,
) -> RepairPreviewResponse {
    let plan = build_repair_preview_from_bundle(report.to_diagnostic_bundle());
    let suggested = suggest_runtime_repairs(&report.runtime_id, &report);
    // Show Apply only when there is at least one auto-fixable suggestion.
    // Playbook registration alone is not enough (avoids empty "Apply" on healthy runtimes).
    let can_apply_repair = suggested.iter().any(|item| item.auto_fixable);
    let backup_ids = list_runtime_backup_ids(&report.runtime_id).unwrap_or_default();
    let mut summary = RepairPreviewSummary::default();
    let credential_source = report
        .facts
        .iter()
        .find(|fact| fact.key == format!("{}.api_key.source", report.runtime_id))
        .map(|fact| normalize_credential_source(fact.value.trim()));
    let checks = report
        .checks
        .into_iter()
        .map(|check| {
            match check.status {
                ProbeStatus::Pass => summary.pass += 1,
                ProbeStatus::Warn => summary.warn += 1,
                ProbeStatus::Fail => summary.fail += 1,
                ProbeStatus::NotApplicable => summary.not_applicable += 1,
                ProbeStatus::NotChecked => summary.not_checked += 1,
            }
            RepairPreviewCheck {
                id: check.id,
                title: check.title,
                status: probe_status_label(check.status).to_string(),
                category: probe_category_label(check.category).to_string(),
                message: check.message,
                details: check.details,
            }
        })
        .collect();

    RepairPreviewResponse {
        runtime_id: report.runtime_id,
        display_name: report.display_name,
        summary,
        checks,
        credential_source,
        plan_summary: plan.summary,
        suggested_repairs: suggested
            .into_iter()
            .map(|item| SuggestedRepairItem {
                id: item.id,
                title: item.title,
                description: item.description,
                auto_fixable: item.auto_fixable,
            })
            .collect(),
        can_apply_repair,
        backup_ids,
        last_execute,
    }
}

#[tauri::command]
pub async fn run_repair_preview_command(runtime: String) -> Result<RepairPreviewResponse, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let report = probe_runtime(&runtime).map_err(|error| error.to_string())?;
        Ok(build_repair_preview_response(report, None))
    })
    .await
    .map_err(|error| error.to_string())?
}

/// One minimal real call against the runtime's gateway — the runtime evidence
/// that upgrades a "待验证" credential to confirmed-healthy / confirmed-fault.
#[tauri::command]
pub async fn probe_runtime_live_command(runtime: String) -> Result<RuntimeLiveProbeReport, String> {
    tauri::async_runtime::spawn_blocking(move || {
        probe_runtime_live(&runtime).map_err(|e| e.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Real call against the current service. Separate from one assistant's live probe.
#[tauri::command]
pub async fn probe_current_service_command() -> Result<CurrentServiceProbeReport, String> {
    tauri::async_runtime::spawn_blocking(|| probe_current_service().map_err(|e| e.to_string()))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn run_repair_execute_command(
    app: AppHandle,
    runtime: String,
    allow_browser_tools: Option<bool>,
) -> Result<RepairPreviewResponse, String> {
    let allow_browser_tools = allow_browser_tools.unwrap_or(true);
    let result = tauri::async_runtime::spawn_blocking(move || {
        let _hold = (!allow_browser_tools).then(agent_doctor_repair::HoldBrowserToolsOff::new);
        execute_repair(
            &runtime,
            &RepairExecuteOptions {
                apply_confirmed_writes: true,
            },
        )
        .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())??;
    let mut execute = RepairExecuteSummary::from(&result);
    // Do not auto-launch Chrome here — CDP smoke can block the UI for ~10s.
    // The diagnose panel has an explicit "Browser CDP smoke" button.
    execute.browser_smoke = None;
    // Tray refresh can spawn npm/version probes; never block Apply Repair on it.
    let app_tray = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let doctor = run_doctor();
        remember_tray_health(&app_tray, &doctor);
        crate::commands::remember_doctor_report(&doctor);
        update_tray_tooltip(&app_tray);
    });
    Ok(build_repair_preview_response(
        result.after_probe,
        Some(execute),
    ))
}

/// CDP navigate smoke (Chrome launch). Keep this off the Repair/Diagnose hot path.
fn run_browser_smoke_summary() -> BrowserSmokeSummary {
    match smoke_browser_navigate(&SmokeOptions {
        headless: true,
        ..SmokeOptions::default()
    }) {
        Ok(report) => BrowserSmokeSummary {
            ok: report.ok,
            detail: if report.ok {
                format!(
                    "CDP navigate ok → {} ({}) — not an MCP tool-path check",
                    report.title.unwrap_or_else(|| report.url.clone()),
                    report.final_url.unwrap_or(report.url)
                )
            } else {
                format!("CDP navigate failed: {}", report.detail)
            },
        },
        Err(err) => BrowserSmokeSummary {
            ok: false,
            detail: format!("CDP navigate failed: {err}"),
        },
    }
}

#[tauri::command]
pub async fn run_browser_smoke_command() -> Result<BrowserSmokeSummary, String> {
    tauri::async_runtime::spawn_blocking(run_browser_smoke_summary)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn run_repair_rollback_command(
    app: AppHandle,
    runtime: String,
    backup: Option<String>,
) -> Result<RestoreSummary, String> {
    let report = tauri::async_runtime::spawn_blocking(move || {
        restore_runtime_backup(&runtime, backup.as_deref())
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(|error| error.to_string())?;
    // Tray refresh runs doctor probes; never block the rollback result on it.
    let app_tray = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let doctor = run_doctor();
        remember_tray_health(&app_tray, &doctor);
        crate::commands::remember_doctor_report(&doctor);
        update_tray_tooltip(&app_tray);
    });
    Ok(RestoreSummary::from(&report))
}

#[tauri::command]
pub async fn uninstall_runtime_command(app: AppHandle, runtime: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || uninstall_runtime(&runtime))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())?;
    // PATH refresh re-runs the npm prefix probe and doctor spawns probe
    // children; keep both off the async executor.
    let app_tray = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        agent_doctor_core::refresh_managed_runtime_path();
        let doctor = run_doctor();
        remember_tray_health(&app_tray, &doctor);
        crate::commands::remember_doctor_report(&doctor);
        update_tray_tooltip(&app_tray);
        if let Some(window) = app_tray.get_webview_window("main") {
            let _ = window.emit("doctor-report", &doctor);
        }
    });
    Ok(())
}

#[tauri::command]
pub fn submit_install_input_command(line: String) -> Result<(), String> {
    agent_doctor_core::submit_install_line(&line).map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn install_runtime_command(
    app: AppHandle,
    runtime: String,
    force: Option<bool>,
    update: Option<bool>,
) -> Result<InstallRuntimeResponse, String> {
    if !begin_install(&runtime) {
        return Err("正在安装，请等这一轮结束。".into());
    }
    let app_for_emit = app.clone();
    let force = force.unwrap_or(false);
    let update = update.unwrap_or(false);
    let runtime_for_end = runtime.clone();
    let response = tauri::async_runtime::spawn_blocking(move || {
        let report = execute_install_with_progress(
            &runtime,
            &InstallOptions {
                explain: false,
                plan_ai_repair: false,
                repair_after: false,
                // Store installs download hundreds of MB on flaky home
                // connections; one automatic retry beats a failed card.
                retry_count: 1,
                force,
                update,
            },
            |event: InstallProgressEvent| {
                let _ = app_for_emit.emit("install-progress", &event);
            },
        )
        .map_err(|error| error.to_string())?;
        Ok::<InstallRuntimeResponse, String>(InstallRuntimeResponse::from(&report))
    })
    .await
    .map_err(|error| error.to_string());
    end_install(&runtime_for_end);
    let response = response??;
    if runtime_for_end == "codex" {
        let _ = agent_doctor_core::refresh_account_models("codex");
    }
    // Install may have mutated the OS user PATH; keep this process in sync before
    // the post-install doctor pass updates tray health. The refresh re-runs the
    // npm prefix probe and doctor spawns probe children, so both stay off the
    // async executor.
    let app_tray = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        agent_doctor_core::refresh_managed_runtime_path();
        let doctor = run_doctor();
        remember_tray_health(&app_tray, &doctor);
        crate::commands::remember_doctor_report(&doctor);
        update_tray_tooltip(&app_tray);
        if let Some(window) = app_tray.get_webview_window("main") {
            let _ = window.emit("doctor-report", &doctor);
        }
    });
    Ok(response)
}

fn begin_install(runtime: &str) -> bool {
    installing_runtimes()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert(runtime.to_string())
}

fn end_install(runtime: &str) {
    let mut guard = installing_runtimes()
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    guard.remove(runtime);
}

fn installing_runtimes() -> &'static Mutex<HashSet<String>> {
    static INSTALLING: std::sync::OnceLock<Mutex<HashSet<String>>> = std::sync::OnceLock::new();
    INSTALLING.get_or_init(|| Mutex::new(HashSet::new()))
}
