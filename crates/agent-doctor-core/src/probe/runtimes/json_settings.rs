use std::path::Path;

use crate::repair_types::{DiagnosticFact, SensitivityLevel};

use super::super::config::ParsedConfig;
use super::super::schema::schema_error;
use super::super::{ProbeCheck, ProbeSeverity, ProbeStatus};

pub(crate) fn probe_json_object_schema(
    path: &Path,
    parsed: &ParsedConfig,
    checks: &mut Vec<ProbeCheck>,
    _facts: &mut Vec<DiagnosticFact>,
    label: &str,
) {
    let ParsedConfig::Json(value) = parsed else {
        return;
    };
    if !value.is_object() {
        checks.push(schema_error(
            path,
            format!("{label} settings root must be a JSON object"),
        ));
    }
}

pub(crate) fn probe_schema_qoder(
    path: &Path,
    parsed: &ParsedConfig,
    checks: &mut Vec<ProbeCheck>,
    facts: &mut Vec<DiagnosticFact>,
) {
    probe_json_object_schema(path, parsed, checks, facts, "Qoder");
}

pub(crate) fn probe_schema_cursor(
    path: &Path,
    parsed: &ParsedConfig,
    checks: &mut Vec<ProbeCheck>,
    facts: &mut Vec<DiagnosticFact>,
) {
    probe_json_object_schema(path, parsed, checks, facts, "Cursor");
}

pub(crate) fn probe_schema_zcode(
    path: &Path,
    parsed: &ParsedConfig,
    checks: &mut Vec<ProbeCheck>,
    facts: &mut Vec<DiagnosticFact>,
) {
    probe_json_object_schema(path, parsed, checks, facts, "ZCode");
}

pub(crate) fn probe_schema_workbuddy(
    path: &Path,
    parsed: &ParsedConfig,
    checks: &mut Vec<ProbeCheck>,
    facts: &mut Vec<DiagnosticFact>,
) {
    probe_json_object_schema(path, parsed, checks, facts, "WorkBuddy");
}

pub(crate) fn probe_schema_antigravity(
    path: &Path,
    parsed: &ParsedConfig,
    checks: &mut Vec<ProbeCheck>,
    facts: &mut Vec<DiagnosticFact>,
) {
    probe_json_object_schema(path, parsed, checks, facts, "Antigravity");
}

pub(crate) fn probe_schema_pi(
    path: &Path,
    parsed: &ParsedConfig,
    checks: &mut Vec<ProbeCheck>,
    facts: &mut Vec<DiagnosticFact>,
) {
    probe_json_object_schema(path, parsed, checks, facts, "Pi");
    let ParsedConfig::Json(value) = parsed else {
        return;
    };
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return;
    };
    if name != "models.json" {
        return;
    }
    let Some(url) = value
        .pointer("/providers/agent-doctor/baseUrl")
        .and_then(serde_json::Value::as_str)
    else {
        return;
    };
    let url = url.trim();
    if url.is_empty() {
        return;
    }
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        checks.push(schema_error(
            path,
            "Pi provider address must start with http:// or https://".to_string(),
        ));
    }
}

pub(crate) fn probe_deep_noop(_checks: &mut Vec<ProbeCheck>, _facts: &mut Vec<DiagnosticFact>) {}

pub(crate) fn probe_deep_workbuddy(checks: &mut Vec<ProbeCheck>, facts: &mut Vec<DiagnosticFact>) {
    let blocked = crate::adapters::workbuddy_non_executable_cli_paths();
    if blocked.is_empty() {
        return;
    }
    let has_runnable = crate::adapters::workbuddy_cli_path().is_some();
    let (status, severity, message) = if has_runnable {
        (
            ProbeStatus::Warn,
            ProbeSeverity::Warning,
            "WorkBuddy 有新版本文件缺少运行权限，当前暂用旧版本运行。".to_string(),
        )
    } else {
        (
            ProbeStatus::Fail,
            ProbeSeverity::Error,
            "WorkBuddy 命令行文件已存在但缺少运行权限，无法启动。".to_string(),
        )
    };
    let details: Vec<String> = blocked.iter().map(|p| p.display().to_string()).collect();
    facts.push(DiagnosticFact::new(
        "workbuddy.cli.non_executable",
        details.join(", "),
        SensitivityLevel::LocalPath,
    ));
    checks.push(
        ProbeCheck::new(
            "workbuddy.cli.executable",
            "WorkBuddy CLI executable",
            status,
            severity,
            message,
            SensitivityLevel::LocalPath,
        )
        .with_details(details),
    );
}
