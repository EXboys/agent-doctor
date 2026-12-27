use std::fs;
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::adapter::RuntimeAdapter;
use crate::adapters::util::{find_all_binaries, read_version_result};
use crate::repair_types::{DiagnosticBundle, DiagnosticFact, SensitivityLevel};
use crate::runtime::{adapter_by_id, all_adapters, descriptor_by_id, ConfigFormat};

pub(crate) mod config;
mod live;
mod mode_drift;
pub mod node_engine;
pub(crate) mod runtimes;
mod schema;

pub use live::{
    probe_current_service, probe_runtime_live, CurrentServiceProbeReport, LiveProbeOutcome,
    RuntimeLiveProbeReport,
};
pub use node_engine::{
    minimum_from_range, node_version_on_path, probe_node_engine, version_satisfies_range,
};

pub(crate) use config::ParsedConfig;
use config::{config_format_for_path, parse_config};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProbeStatus {
    Pass,
    Warn,
    Fail,
    NotApplicable,
    NotChecked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProbeSeverity {
    Info,
    Warning,
    Error,
}

/// What kind of claim a check makes. A static config gap is `unverified`, never
/// a fault — the Hermes misjudgment ("key not in .env, so calls will fail")
/// happened because this distinction lived only in prompt wording.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProbeCategory {
    /// Runtime failure evidence: error logs, 401/403, startup or call failures.
    Fault,
    /// A static config difference with no runtime failure evidence.
    Unverified,
    /// Loose or risky config that still works today; a hardening tip.
    Hardening,
    /// Checked and healthy, or not applicable.
    #[default]
    Healthy,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProbeCheck {
    pub id: String,
    pub title: String,
    pub status: ProbeStatus,
    pub severity: ProbeSeverity,
    pub message: String,
    pub details: Vec<String>,
    pub sensitivity: SensitivityLevel,
    /// Derived from `status` unless stated otherwise; deviations must be deliberate.
    #[serde(default)]
    pub category: ProbeCategory,
}

impl ProbeCheck {
    pub fn new(
        id: impl Into<String>,
        title: impl Into<String>,
        status: ProbeStatus,
        severity: ProbeSeverity,
        message: impl Into<String>,
        sensitivity: SensitivityLevel,
    ) -> Self {
        let category = match status {
            ProbeStatus::Warn => ProbeCategory::Unverified,
            ProbeStatus::Fail => ProbeCategory::Fault,
            ProbeStatus::Pass | ProbeStatus::NotApplicable | ProbeStatus::NotChecked => {
                ProbeCategory::Healthy
            }
        };
        Self {
            id: id.into(),
            title: title.into(),
            status,
            severity,
            message: message.into(),
            details: Vec::new(),
            sensitivity,
            category,
        }
    }

    /// Override the derived category — e.g. a permissions warning is a
    /// hardening tip, not an unverified config difference.
    pub fn with_category(mut self, category: ProbeCategory) -> Self {
        self.category = category;
        self
    }

    pub(crate) fn with_details(mut self, details: Vec<String>) -> Self {
        self.details = details;
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeProbeReport {
    pub runtime_id: String,
    pub display_name: String,
    pub binary_name: String,
    pub checks: Vec<ProbeCheck>,
    pub facts: Vec<DiagnosticFact>,
}

impl RuntimeProbeReport {
    pub fn to_diagnostic_bundle(&self) -> DiagnosticBundle {
        DiagnosticBundle {
            runtime_id: self.runtime_id.clone(),
            facts: self.facts.clone(),
            notes: self
                .checks
                .iter()
                .filter(|check| matches!(check.status, ProbeStatus::Warn | ProbeStatus::Fail))
                .map(|check| {
                    let tag = match check.category {
                        ProbeCategory::Fault => "fault",
                        ProbeCategory::Unverified => "unverified",
                        ProbeCategory::Hardening => "hardening",
                        ProbeCategory::Healthy => "ok",
                    };
                    format!("[{tag}] {}: {}", check.title, check.message)
                })
                .collect(),
        }
    }
}

#[derive(Clone, Copy)]
struct RuntimeProbeContext<'a> {
    runtime_id: &'a str,
    binary_name: &'a str,
    config_format: ConfigFormat,
    env_keywords: &'a [&'static str],
}

pub fn probe_all_runtimes() -> Vec<RuntimeProbeReport> {
    use std::thread;

    crate::adapters::util::ensure_managed_runtime_path();
    let adapters = all_adapters();
    thread::scope(|scope| {
        let handles: Vec<_> = adapters
            .iter()
            .map(|adapter| scope.spawn(|| probe_adapter(adapter.as_ref()).ok()))
            .collect();
        handles
            .into_iter()
            .filter_map(|handle| handle.join().ok().flatten())
            .collect()
    })
}

pub fn probe_runtime(runtime_id: &str) -> Result<RuntimeProbeReport> {
    let adapter =
        adapter_by_id(runtime_id).with_context(|| format!("unknown runtime '{runtime_id}'"))?;
    probe_adapter(adapter.as_ref())
}

fn probe_adapter(adapter: &dyn RuntimeAdapter) -> Result<RuntimeProbeReport> {
    let descriptor = descriptor_by_id(adapter.id())
        .with_context(|| format!("no runtime descriptor for '{}'", adapter.id()))?;
    let spec = &descriptor.probe;
    let ctx = RuntimeProbeContext {
        runtime_id: descriptor.id,
        binary_name: spec.binary_name,
        config_format: spec.config_format,
        env_keywords: spec.env_keywords,
    };
    let mut checks = Vec::new();
    let mut facts = Vec::new();

    probe_binary(&ctx, &mut checks, &mut facts);
    adopt_adapter_discovery(adapter, &mut checks, &mut facts);
    enforce_dual_install_bundle(adapter.id(), &mut checks, &mut facts);
    probe_configs(adapter, &ctx, &mut checks, &mut facts);
    probe_env_conflicts(&ctx, &mut checks, &mut facts);
    descriptor.run_deep_probe(&mut checks, &mut facts);
    probe_gateway(adapter, &mut checks, &mut facts);
    mode_drift::probe_mode_drift(adapter.id(), &mut checks, &mut facts);
    apply_subscription_usability(
        adapter.id(),
        crate::setup::runtime_has_usable_subscription(adapter.id()),
        crate::setup::is_native_subscription(adapter.id()),
        &mut checks,
        &mut facts,
    );
    crate::workspace::probe_browser_mcp_for_runtime(adapter.id(), &mut checks);
    let binary_ok = checks
        .iter()
        .any(|check| check.id == "binary.exists" && check.status == ProbeStatus::Pass);
    let raw_version = checks
        .iter()
        .find(|check| check.id == "binary.version" && check.status == ProbeStatus::Pass)
        .map(|check| check.message.clone());
    probe_upstream_version(adapter.id(), binary_ok, raw_version, &mut checks);

    Ok(RuntimeProbeReport {
        runtime_id: adapter.id().to_string(),
        display_name: adapter.display_name().to_string(),
        binary_name: spec.binary_name.to_string(),
        checks,
        facts,
    })
}

/// Read-only upstream compare from cache. A newer release is not a problem to fix.
fn probe_upstream_version(
    runtime_id: &str,
    binary_ok: bool,
    raw_version: Option<String>,
    checks: &mut Vec<ProbeCheck>,
) {
    if !binary_ok {
        return;
    }
    let status = crate::version_check::check_runtime_versions_cached(&[(
        runtime_id.to_string(),
        raw_version,
    )])
    .into_iter()
    .next();
    let Some(status) = status else {
        return;
    };
    match status.status {
        crate::version_check::VersionCompareStatus::UpdateAvailable => {
            let local = status.installed.unwrap_or_else(|| "unknown".into());
            let latest = status.latest.unwrap_or_else(|| "unknown".into());
            let mut details = vec![format!("local={local}"), format!("latest={latest}")];
            if let Some(recommended) = status.recommended {
                details.push(format!("recommended={recommended}"));
            }
            checks.push(
                ProbeCheck::new(
                    "binary.upstream_version",
                    "Upstream version",
                    ProbeStatus::Pass,
                    ProbeSeverity::Info,
                    format!(
                        "Installed {local}; latest is {latest}. The installed version can stay."
                    ),
                    SensitivityLevel::Public,
                )
                .with_details(details),
            );
        }
        crate::version_check::VersionCompareStatus::UpToDate => {
            let local = status.installed.unwrap_or_else(|| "unknown".into());
            checks.push(ProbeCheck::new(
                "binary.upstream_version",
                "Upstream version",
                ProbeStatus::Pass,
                ProbeSeverity::Info,
                format!("Installed {local} matches the latest known release"),
                SensitivityLevel::Public,
            ));
        }
        crate::version_check::VersionCompareStatus::BelowMinimum => {
            let local = status.installed.unwrap_or_else(|| "unknown".into());
            let floor = status.minimum.unwrap_or_else(|| "unknown".into());
            checks.push(ProbeCheck::new(
                "binary.client_version",
                "Client version",
                ProbeStatus::Fail,
                ProbeSeverity::Error,
                format!("Installed {local} is older than this app can use ({floor})"),
                SensitivityLevel::Public,
            ));
        }
        crate::version_check::VersionCompareStatus::Unknown => {
            // Cache empty / offline — stay quiet so diagnose is not noisy.
        }
    }
}

fn adopt_adapter_discovery(
    adapter: &dyn RuntimeAdapter,
    checks: &mut [ProbeCheck],
    facts: &mut Vec<DiagnosticFact>,
) {
    let discovery = adapter.discover();
    if !discovery.installed {
        return;
    }
    let Some(check) = checks.iter_mut().find(|item| item.id == "binary.exists") else {
        return;
    };
    if check.status != ProbeStatus::Fail {
        return;
    }
    check.status = ProbeStatus::Pass;
    check.severity = ProbeSeverity::Info;
    check.message = format!("{} is on this computer", adapter.display_name());
    check.sensitivity = SensitivityLevel::LocalPath;
    if let Some(path) = discovery.binary_path {
        check.details = vec![path.display().to_string()];
        facts.retain(|fact| fact.key != "binary.path");
        facts.push(DiagnosticFact::new(
            "binary.path",
            path.display().to_string(),
            SensitivityLevel::LocalPath,
        ));
    }
    if let Some(fact) = facts.iter_mut().find(|item| item.key == "binary.installed") {
        fact.value = "true".into();
    }
}

/// Dual-install runtimes need their Ask CLI. WorkBuddy / Qoder also want the
/// desktop app on macOS and Windows. Cursor's installer only ships the CLI, so
/// a missing desktop IDE alone is not treated as incomplete here.
fn enforce_dual_install_bundle(
    runtime_id: &str,
    checks: &mut [ProbeCheck],
    facts: &mut [DiagnosticFact],
) {
    let missing = match runtime_id {
        "workbuddy" => crate::adapters::workbuddy_missing_install_part(),
        "qoder" => crate::adapters::qoder_missing_install_part(),
        "cursor" => crate::adapters::cursor_missing_install_part(),
        // A desktop app or an IDE launcher named `agy` is not the CLI.
        "antigravity" if crate::adapters::agy_cli_path().is_some() => None,
        "antigravity" => crate::adapters::antigravity_missing_install_part()
            .or(Some("Antigravity 命令行还没装。")),
        _ => None,
    };
    let Some(reason) = missing else {
        return;
    };
    if let Some(check) = checks.iter_mut().find(|item| item.id == "binary.exists") {
        check.status = ProbeStatus::Fail;
        check.severity = ProbeSeverity::Error;
        check.message = reason.to_string();
        check.sensitivity = SensitivityLevel::Public;
    }
    if let Some(fact) = facts.iter_mut().find(|item| item.key == "binary.installed") {
        fact.value = "false".into();
    }
}

fn probe_binary(
    ctx: &RuntimeProbeContext<'_>,
    checks: &mut Vec<ProbeCheck>,
    facts: &mut Vec<DiagnosticFact>,
) {
    let binaries = find_all_binaries(ctx.binary_name);
    if binaries.is_empty() {
        checks.push(ProbeCheck::new(
            "binary.exists",
            "Binary exists",
            ProbeStatus::Fail,
            ProbeSeverity::Error,
            format!(
                "{} was not found in PATH or common bin directories",
                ctx.binary_name
            ),
            SensitivityLevel::Public,
        ));
        facts.push(DiagnosticFact::new(
            "binary.installed",
            "false",
            SensitivityLevel::Public,
        ));
        return;
    }

    let default_binary = binaries[0].display().to_string();
    checks.push(
        ProbeCheck::new(
            "binary.exists",
            "Binary exists",
            ProbeStatus::Pass,
            ProbeSeverity::Info,
            format!("{} was found", ctx.binary_name),
            SensitivityLevel::LocalPath,
        )
        .with_details(vec![default_binary.clone()]),
    );
    facts.push(DiagnosticFact::new(
        "binary.path",
        default_binary,
        SensitivityLevel::LocalPath,
    ));

    let conflict_status = ProbeStatus::Pass;
    checks.push(
        ProbeCheck::new(
            "binary.path_conflict",
            "Multiple installs",
            conflict_status,
            ProbeSeverity::Info,
            if binaries.len() > 1 {
                format!(
                    "found {} candidate binaries (PATH order wins; not a defect)",
                    binaries.len()
                )
            } else {
                "no duplicate install candidates found".to_string()
            },
            SensitivityLevel::LocalPath,
        )
        .with_details(
            binaries
                .iter()
                .map(|path| path.display().to_string())
                .collect(),
        ),
    );

    match read_first_version(&binaries) {
        Ok(Some(version)) => {
            checks.push(ProbeCheck::new(
                "binary.version",
                "Version command",
                ProbeStatus::Pass,
                ProbeSeverity::Info,
                version.clone(),
                SensitivityLevel::Public,
            ));
            facts.push(DiagnosticFact::new(
                "binary.version",
                version,
                SensitivityLevel::Public,
            ));
        }
        Ok(None) => checks.push(ProbeCheck::new(
            "binary.version",
            "Version command",
            ProbeStatus::NotApplicable,
            ProbeSeverity::Info,
            "version command ran but returned no output",
            SensitivityLevel::Public,
        )),
        Err(error) => {
            // No version string (slow first start, or empty output) is not a defect
            // and stays out of the readiness score.
            let (status, severity) = version_command_status(&error);
            checks.push(ProbeCheck::new(
                "binary.version",
                "Version command",
                status,
                severity,
                error,
                SensitivityLevel::SensitiveLog,
            ));
        }
    }
}

fn version_command_status(error: &str) -> (ProbeStatus, ProbeSeverity) {
    if error.contains("timed out") || error.contains("no output") {
        (ProbeStatus::NotApplicable, ProbeSeverity::Info)
    } else {
        (ProbeStatus::Fail, ProbeSeverity::Error)
    }
}

fn read_first_version(binaries: &[PathBuf]) -> std::result::Result<Option<String>, String> {
    let mut last_error = None;
    for binary in binaries {
        match read_version_result(binary) {
            Ok(Some(version)) => return Ok(Some(version)),
            Ok(None) => {
                last_error = Some("version command ran but returned no output".to_string());
            }
            Err(error) => last_error = Some(error),
        }
    }
    Err(last_error.unwrap_or_else(|| "version command failed".to_string()))
}

fn probe_configs(
    adapter: &dyn RuntimeAdapter,
    ctx: &RuntimeProbeContext<'_>,
    checks: &mut Vec<ProbeCheck>,
    facts: &mut Vec<DiagnosticFact>,
) {
    let required_paths = adapter.config_paths();
    let optional_paths = adapter.optional_config_paths();
    if required_paths.is_empty() && optional_paths.is_empty() {
        checks.push(ProbeCheck::new(
            "config.paths",
            "Config paths",
            ProbeStatus::NotApplicable,
            ProbeSeverity::Info,
            "adapter has no config paths",
            SensitivityLevel::Public,
        ));
        return;
    }

    let config_paths_required = adapter.config_paths_required();
    let mut existing_paths = 0usize;
    let config_paths = required_paths
        .into_iter()
        .map(|path| (path, true))
        .chain(optional_paths.into_iter().map(|path| (path, false)));
    for (path, required) in config_paths {
        let path_text = path.display().to_string();
        facts.push(DiagnosticFact::new(
            "config.path",
            path_text.clone(),
            SensitivityLevel::LocalPath,
        ));

        if !path.exists() {
            if required && config_paths_required {
                checks.push(ProbeCheck::new(
                    format!("config.exists:{}", path.display()),
                    "Config exists",
                    ProbeStatus::Warn,
                    ProbeSeverity::Warning,
                    format!("config file not found at {}", path.display()),
                    SensitivityLevel::LocalPath,
                ));
            }
            continue;
        }
        existing_paths += 1;

        checks.push(ProbeCheck::new(
            format!("config.exists:{}", path.display()),
            "Config exists",
            ProbeStatus::Pass,
            ProbeSeverity::Info,
            format!("config file exists at {}", path.display()),
            SensitivityLevel::LocalPath,
        ));

        let format = config_format_for_path(&path, ctx.config_format);
        match fs::read_to_string(&path) {
            Ok(raw) => match parse_config(&raw, format) {
                Ok(parsed) => {
                    checks.push(ProbeCheck::new(
                        format!("config.parse:{}", path.display()),
                        "Config parse",
                        ProbeStatus::Pass,
                        ProbeSeverity::Info,
                        "config parsed successfully",
                        SensitivityLevel::ConfigShape,
                    ));
                    probe_schema(ctx.runtime_id, &path, &parsed, checks, facts);
                    probe_path_references(&path, &parsed, checks, facts);
                }
                Err(error) => checks.push(ProbeCheck::new(
                    format!("config.parse:{}", path.display()),
                    "Config parse",
                    ProbeStatus::Fail,
                    ProbeSeverity::Error,
                    error,
                    SensitivityLevel::SensitiveLog,
                )),
            },
            Err(error) => checks.push(ProbeCheck::new(
                format!("config.read:{}", path.display()),
                "Config read",
                ProbeStatus::Fail,
                ProbeSeverity::Error,
                format!("failed to read {}: {}", path.display(), error),
                SensitivityLevel::LocalPath,
            )),
        }
    }
    if !config_paths_required && existing_paths == 0 {
        checks.push(ProbeCheck::new(
            "config.optional",
            "Optional configuration",
            ProbeStatus::NotApplicable,
            ProbeSeverity::Info,
            "no optional configuration files exist; runtime defaults and environment wiring are used",
            SensitivityLevel::Public,
        ));
    }
}

fn probe_schema(
    runtime_id: &str,
    path: &Path,
    parsed: &ParsedConfig,
    checks: &mut Vec<ProbeCheck>,
    facts: &mut Vec<DiagnosticFact>,
) {
    if let Some(descriptor) = descriptor_by_id(runtime_id) {
        descriptor.run_schema_probe(path, parsed, checks, facts);
    }
}

fn probe_env_conflicts(
    ctx: &RuntimeProbeContext<'_>,
    checks: &mut Vec<ProbeCheck>,
    facts: &mut Vec<DiagnosticFact>,
) {
    let entries = collect_env_conflicts(ctx.env_keywords);
    let (status, severity, message) = env_entries_check(&entries);
    if entries.is_empty() {
        checks.push(ProbeCheck::new(
            "env.conflicts",
            "Environment variables",
            status,
            severity,
            message,
            SensitivityLevel::ConfigShape,
        ));
        return;
    }

    for entry in &entries {
        facts.push(DiagnosticFact::new(
            "env.entry",
            entry.clone(),
            SensitivityLevel::SensitiveLog,
        ));
    }
    checks.push(
        ProbeCheck::new(
            "env.conflicts",
            "Environment variables",
            status,
            severity,
            message,
            SensitivityLevel::SensitiveLog,
        )
        .with_details(entries),
    );
}

/// Presence of API/gateway env vars is expected after wiring. Do not warn.
fn env_entries_check(entries: &[String]) -> (ProbeStatus, ProbeSeverity, String) {
    if entries.is_empty() {
        (
            ProbeStatus::Pass,
            ProbeSeverity::Info,
            "no matching environment variables found in process or common shell files".to_string(),
        )
    } else {
        (
            ProbeStatus::Pass,
            ProbeSeverity::Info,
            format!(
                "found {} environment entries (wiring and shells often set these; not a defect)",
                entries.len()
            ),
        )
    }
}

fn collect_env_conflicts(keywords: &[&str]) -> Vec<String> {
    let mut conflicts = Vec::new();
    for (key, value) in std::env::vars() {
        if keywords
            .iter()
            .any(|keyword| key.to_uppercase().contains(keyword))
        {
            let visible = if looks_sensitive_env_key(&key) {
                "[REDACTED]".to_string()
            } else {
                value
            };
            conflicts.push(format!("process:{key}={visible}"));
        }
    }

    for path in shell_config_paths() {
        if let Ok(raw) = fs::read_to_string(&path) {
            for (idx, line) in raw.lines().enumerate() {
                let trimmed = line.trim();
                if trimmed.starts_with('#') || !trimmed.contains('=') {
                    continue;
                }
                let assignment = trimmed.strip_prefix("export ").unwrap_or(trimmed);
                let Some((name, _)) = assignment.split_once('=') else {
                    continue;
                };
                let name = name.trim();
                if keywords
                    .iter()
                    .any(|keyword| name.to_uppercase().contains(keyword))
                {
                    conflicts.push(format!("{}:{}:{}", path.display(), idx + 1, name));
                }
            }
        }
    }
    conflicts
}

fn looks_sensitive_env_key(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    ["key", "token", "secret", "password", "auth"]
        .iter()
        .any(|needle| key.contains(needle))
}

fn shell_config_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(home) = dirs::home_dir() {
        paths.extend([
            home.join(".bashrc"),
            home.join(".bash_profile"),
            home.join(".zshrc"),
            home.join(".zprofile"),
            home.join(".profile"),
        ]);
    }
    paths
}

fn probe_gateway(
    adapter: &dyn RuntimeAdapter,
    checks: &mut Vec<ProbeCheck>,
    facts: &mut Vec<DiagnosticFact>,
) {
    let profile = match adapter.read_profile() {
        Ok(profile) => profile,
        Err(error) => {
            checks.push(ProbeCheck::new(
                "gateway.profile_read",
                "Gateway profile",
                ProbeStatus::Warn,
                ProbeSeverity::Warning,
                format!("failed to read gateway profile: {error}"),
                SensitivityLevel::SensitiveLog,
            ));
            return;
        }
    };

    let Some(url) = profile.gateway_url.filter(|url| !url.trim().is_empty()) else {
        checks.push(ProbeCheck::new(
            "gateway.configured",
            "Gateway configured",
            ProbeStatus::NotApplicable,
            ProbeSeverity::Info,
            "no gateway/base_url configured",
            SensitivityLevel::ConfigShape,
        ));
        return;
    };

    facts.push(DiagnosticFact::new(
        "gateway.url",
        url.clone(),
        SensitivityLevel::ConfigShape,
    ));

    match gateway_socket_addr(&url) {
        Some(addr) => match resolve_socket_addrs(&addr, GATEWAY_DNS_TIMEOUT) {
            Ok(mut addrs) => {
                prefer_ipv4(&mut addrs);
                let https = url.starts_with("https://");
                let outcome = probe_tcp_outcome(&addrs, GATEWAY_TCP_BUDGET);
                let (status, severity, message) = match outcome {
                    TcpProbeOutcome::Reachable => (
                        ProbeStatus::Pass,
                        ProbeSeverity::Info,
                        if https {
                            "gateway host accepted TCP (TLS/HTTP not verified)".to_string()
                        } else {
                            "gateway host accepted a TCP connection".to_string()
                        },
                    ),
                    TcpProbeOutcome::Refused => (
                        ProbeStatus::Warn,
                        ProbeSeverity::Warning,
                        "gateway host unreachable (TCP connection refused)".to_string(),
                    ),
                    TcpProbeOutcome::TimedOut => (
                        ProbeStatus::Warn,
                        ProbeSeverity::Warning,
                        if https {
                            "gateway TCP timed out — host may be filtered; TLS/HTTP not checked"
                                .to_string()
                        } else {
                            "gateway TCP timed out — host may be filtered or slow".to_string()
                        },
                    ),
                    TcpProbeOutcome::Failed(detail) => (
                        ProbeStatus::Warn,
                        ProbeSeverity::Warning,
                        format!("gateway TCP connect failed: {detail}"),
                    ),
                    TcpProbeOutcome::NoAttempt => (
                        ProbeStatus::Warn,
                        ProbeSeverity::Warning,
                        "gateway TCP check ran out of time before attempting a connection"
                            .to_string(),
                    ),
                };
                checks.push(ProbeCheck::new(
                    "gateway.connectivity",
                    "Gateway connectivity",
                    status,
                    severity,
                    message,
                    SensitivityLevel::ConfigShape,
                ));
            }
            Err(error) => {
                let timed_out = error.kind() == std::io::ErrorKind::TimedOut;
                checks.push(ProbeCheck::new(
                    "gateway.connectivity",
                    "Gateway connectivity",
                    ProbeStatus::Warn,
                    ProbeSeverity::Warning,
                    if timed_out {
                        format!("gateway DNS timed out: {error}")
                    } else {
                        format!("gateway host unreachable (DNS failed): {error}")
                    },
                    SensitivityLevel::ConfigShape,
                ));
            }
        },
        None => checks.push(ProbeCheck::new(
            "gateway.connectivity",
            "Gateway connectivity",
            ProbeStatus::Warn,
            ProbeSeverity::Warning,
            "gateway URL could not be parsed for connectivity check",
            SensitivityLevel::ConfigShape,
        )),
    }
}

#[derive(Debug, PartialEq, Eq)]
enum TcpProbeOutcome {
    Reachable,
    Refused,
    TimedOut,
    Failed(String),
    NoAttempt,
}

const GATEWAY_DNS_TIMEOUT: Duration = Duration::from_secs(3);
const GATEWAY_TCP_BUDGET: Duration = Duration::from_secs(5);
const GATEWAY_TCP_PER_ADDR: Duration = Duration::from_secs(3);

/// IPv6 is often listed first and then blackholed. A cold IPv4 connect still
/// fits in a few seconds once it is tried before that dead address.
fn prefer_ipv4(addrs: &mut [std::net::SocketAddr]) {
    addrs.sort_by_key(|addr| u8::from(addr.is_ipv6()));
}

fn probe_tcp_outcome(addrs: &[std::net::SocketAddr], budget: Duration) -> TcpProbeOutcome {
    let deadline = Instant::now() + budget;
    let mut saw_timeout = false;
    let mut last_err: Option<String> = None;
    let mut attempted = false;

    for addr in addrs {
        if Instant::now() >= deadline {
            break;
        }
        attempted = true;
        let remain = deadline.saturating_duration_since(Instant::now());
        match TcpStream::connect_timeout(addr, remain.min(GATEWAY_TCP_PER_ADDR)) {
            Ok(_) => return TcpProbeOutcome::Reachable,
            Err(error) => match error.kind() {
                std::io::ErrorKind::ConnectionRefused => return TcpProbeOutcome::Refused,
                std::io::ErrorKind::TimedOut => {
                    saw_timeout = true;
                    last_err = Some(error.to_string());
                }
                _ => {
                    last_err = Some(error.to_string());
                }
            },
        }
    }

    if !attempted {
        TcpProbeOutcome::NoAttempt
    } else if saw_timeout {
        TcpProbeOutcome::TimedOut
    } else if let Some(detail) = last_err {
        TcpProbeOutcome::Failed(detail)
    } else {
        TcpProbeOutcome::TimedOut
    }
}

fn resolve_socket_addrs(
    host_port: &str,
    timeout: Duration,
) -> Result<Vec<std::net::SocketAddr>, std::io::Error> {
    let host_port = host_port.to_string();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(
            host_port
                .to_socket_addrs()
                .map(|iter| iter.collect::<Vec<_>>()),
        );
    });
    match rx.recv_timeout(timeout) {
        Ok(result) => result,
        Err(_) => Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            format!("DNS timed out after {}ms", timeout.as_millis()),
        )),
    }
}

fn gateway_socket_addr(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("https://")
        .map(|value| (value, 443))
        .or_else(|| url.strip_prefix("http://").map(|value| (value, 80)))?;
    let (host_port_path, default_port) = rest;
    let host_port = host_port_path.split('/').next()?.split('?').next()?;
    if host_port.is_empty() {
        return None;
    }
    if host_port.contains(':') {
        Some(host_port.to_string())
    } else {
        Some(format!("{host_port}:{default_port}"))
    }
}

fn probe_path_references(
    config_path: &Path,
    parsed: &ParsedConfig,
    checks: &mut Vec<ProbeCheck>,
    facts: &mut Vec<DiagnosticFact>,
) {
    let mut refs = Vec::new();
    collect_path_references(parsed, &mut refs);
    if refs.is_empty() {
        return;
    }

    let mut missing = Vec::new();
    for reference in refs {
        facts.push(DiagnosticFact::new(
            "path.reference",
            reference.clone(),
            SensitivityLevel::LocalPath,
        ));
        if !Path::new(&reference).exists() {
            missing.push(reference);
        }
    }

    checks.push(
        ProbeCheck::new(
            format!("paths.references:{}", config_path.display()),
            "MCP/Skills path references",
            if missing.is_empty() {
                ProbeStatus::Pass
            } else {
                ProbeStatus::Warn
            },
            if missing.is_empty() {
                ProbeSeverity::Info
            } else {
                ProbeSeverity::Warning
            },
            if missing.is_empty() {
                "all obvious MCP/Skills path references exist".to_string()
            } else {
                format!("{} obvious path references are missing", missing.len())
            },
            SensitivityLevel::LocalPath,
        )
        .with_details(missing),
    );
}

fn collect_path_references(parsed: &ParsedConfig, out: &mut Vec<String>) {
    match parsed {
        ParsedConfig::Json(value) => collect_json_paths("", value, out),
        ParsedConfig::Yaml(value) => collect_yaml_paths("", value, out),
        ParsedConfig::Toml(value) => collect_toml_paths("", value, out),
        ParsedConfig::Env(_) => {}
    }
}

fn collect_json_paths(key_path: &str, value: &serde_json::Value, out: &mut Vec<String>) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, value) in map {
                let next = join_key(key_path, key);
                collect_json_paths(&next, value, out);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                collect_json_paths(key_path, item, out);
            }
        }
        serde_json::Value::String(text)
            if is_interesting_path_key(key_path) && is_path_like(text) =>
        {
            out.push(expand_home(text));
        }
        _ => {}
    }
}

fn collect_yaml_paths(key_path: &str, value: &serde_yaml::Value, out: &mut Vec<String>) {
    match value {
        serde_yaml::Value::Mapping(map) => {
            for (key, value) in map {
                let key = key.as_str().unwrap_or_default();
                let next = join_key(key_path, key);
                collect_yaml_paths(&next, value, out);
            }
        }
        serde_yaml::Value::Sequence(items) => {
            for item in items {
                collect_yaml_paths(key_path, item, out);
            }
        }
        serde_yaml::Value::String(text)
            if is_interesting_path_key(key_path) && is_path_like(text) =>
        {
            out.push(expand_home(text));
        }
        _ => {}
    }
}

fn collect_toml_paths(key_path: &str, value: &toml::Value, out: &mut Vec<String>) {
    match value {
        toml::Value::Table(map) => {
            for (key, value) in map {
                let next = join_key(key_path, key);
                collect_toml_paths(&next, value, out);
            }
        }
        toml::Value::Array(items) => {
            for item in items {
                collect_toml_paths(key_path, item, out);
            }
        }
        toml::Value::String(text) if is_interesting_path_key(key_path) && is_path_like(text) => {
            out.push(expand_home(text));
        }
        _ => {}
    }
}

fn join_key(base: &str, key: &str) -> String {
    if base.is_empty() {
        key.to_string()
    } else {
        format!("{base}.{key}")
    }
}

fn is_interesting_path_key(key_path: &str) -> bool {
    let key_path = key_path.to_ascii_lowercase();
    ["mcp", "skill", "skills", "manifest", "path", "command"]
        .iter()
        .any(|needle| key_path.contains(needle))
}

fn is_path_like(value: &str) -> bool {
    value.starts_with('/')
        || value.starts_with("~/")
        || value.starts_with("./")
        || value.starts_with("../")
}

fn expand_home(value: &str) -> String {
    if let Some(rest) = value.strip_prefix("~/") {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest).display().to_string();
        }
    }
    value.to_string()
}

/// A signed-in subscription is a usable credential. Missing key / gateway
/// wiring is then not a reason to call the agent unavailable.
pub(crate) fn apply_subscription_usability(
    runtime_id: &str,
    usable_subscription: bool,
    on_subscription: bool,
    checks: &mut [ProbeCheck],
    facts: &mut Vec<DiagnosticFact>,
) {
    if !usable_subscription {
        return;
    }
    let key_already_ok = checks.iter().any(|check| {
        check.id.ends_with(".api_key.configured") && check.status == ProbeStatus::Pass
    });
    if key_already_ok && !on_subscription {
        return;
    }

    for check in checks.iter_mut() {
        if check.id.ends_with(".api_key.configured") && check.status != ProbeStatus::Pass {
            check.status = ProbeStatus::Pass;
            check.severity = ProbeSeverity::Info;
            check.category = ProbeCategory::Healthy;
            check.message =
                "subscription login is available; an API key is not required".to_string();
        } else if is_subscription_wiring_gap(check) {
            check.status = ProbeStatus::Pass;
            check.severity = ProbeSeverity::Info;
            check.category = ProbeCategory::Healthy;
            check.message =
                "subscription login does not need a provider address or API key".to_string();
        }
    }

    let configured_key = format!("{runtime_id}.api_key.configured");
    let source_key = format!("{runtime_id}.api_key.source");
    let mut saw_configured = false;
    for fact in facts.iter_mut() {
        if fact.key.ends_with(".api_key.configured") {
            fact.value = "true".into();
            saw_configured = true;
        }
    }
    if !saw_configured {
        facts.push(DiagnosticFact::new(
            configured_key,
            "true",
            SensitivityLevel::Public,
        ));
    }
    if !facts
        .iter()
        .any(|fact| fact.key.ends_with(".api_key.source"))
    {
        facts.push(DiagnosticFact::new(
            source_key,
            "subscription",
            SensitivityLevel::Public,
        ));
    }
}

fn is_subscription_wiring_gap(check: &ProbeCheck) -> bool {
    if !matches!(check.status, ProbeStatus::Warn | ProbeStatus::Fail) {
        return false;
    }
    if check.id == "mode.overlay_mismatch"
        || check.id == "codex.schema.openai_base_url_missing"
        || check.id == "claude.schema.base_url_mismatch"
    {
        return true;
    }
    let message = check.message.as_str();
    message.contains("ANTHROPIC_BASE_URL / anthropicBaseUrl is missing")
        || message.contains("model_provider is missing")
        || message.contains("openai_base_url is missing")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_version_is_not_scored() {
        let (status, severity) = version_command_status("--version timed out after 12s");
        assert_eq!(status, ProbeStatus::NotApplicable);
        assert_eq!(severity, ProbeSeverity::Info);
        let (status, _) = version_command_status("version command ran but returned no output");
        assert_eq!(status, ProbeStatus::NotApplicable);
        let (status, severity) = version_command_status("--version: No such file or directory");
        assert_eq!(status, ProbeStatus::Fail);
        assert_eq!(severity, ProbeSeverity::Error);
    }

    #[test]
    fn tries_ipv4_before_ipv6() {
        let mut addrs = vec![
            "[2001:db8::1]:443".parse().unwrap(),
            "1.2.3.4:443".parse().unwrap(),
        ];
        prefer_ipv4(&mut addrs);
        assert!(addrs[0].is_ipv4());
        assert!(addrs[1].is_ipv6());
    }

    #[test]
    fn parses_gateway_socket_addr() {
        assert_eq!(
            gateway_socket_addr("https://gateway.example/v1").as_deref(),
            Some("gateway.example:443")
        );
        assert_eq!(
            gateway_socket_addr("http://127.0.0.1:11434/v1").as_deref(),
            Some("127.0.0.1:11434")
        );
    }

    #[test]
    fn collects_path_references_from_interesting_keys() {
        let value = serde_json::json!({
            "mcp": { "servers": [{ "path": "~/missing-mcp" }] },
            "ordinary": "/not/collected"
        });
        let mut refs = Vec::new();
        collect_json_paths("", &value, &mut refs);
        assert_eq!(refs.len(), 1);
        assert!(refs[0].contains("missing-mcp"));
    }

    #[test]
    fn env_entries_are_informational_not_warnings() {
        let (empty_status, _, empty_msg) = env_entries_check(&[]);
        assert_eq!(empty_status, ProbeStatus::Pass);
        assert!(empty_msg.contains("no matching"));

        let (present_status, present_severity, present_msg) =
            env_entries_check(&["process:OPENAI_API_KEY=[REDACTED]".into()]);
        assert_eq!(present_status, ProbeStatus::Pass);
        assert_eq!(present_severity, ProbeSeverity::Info);
        assert!(present_msg.contains("not a defect"));
    }

    #[test]
    fn check_categories_follow_status_unless_stated() {
        let pass = ProbeCheck::new(
            "x.pass",
            "X",
            ProbeStatus::Pass,
            ProbeSeverity::Info,
            "ok",
            SensitivityLevel::Public,
        );
        let warn = ProbeCheck::new(
            "x.warn",
            "X",
            ProbeStatus::Warn,
            ProbeSeverity::Warning,
            "static difference",
            SensitivityLevel::ConfigShape,
        );
        let fail = ProbeCheck::new(
            "x.fail",
            "X",
            ProbeStatus::Fail,
            ProbeSeverity::Error,
            "401 from gateway",
            SensitivityLevel::Public,
        );
        assert_eq!(pass.category, ProbeCategory::Healthy);
        assert_eq!(warn.category, ProbeCategory::Unverified);
        assert_eq!(fail.category, ProbeCategory::Fault);

        // A permissions warning is a hardening tip, not an unverified gap.
        let hardening = warn.clone().with_category(ProbeCategory::Hardening);
        assert_eq!(hardening.category, ProbeCategory::Hardening);
        assert_eq!(hardening.status, ProbeStatus::Warn);
    }

    #[test]
    fn bundle_notes_carry_the_category_tag() {
        let report = RuntimeProbeReport {
            runtime_id: "hermes".into(),
            display_name: "Hermes".into(),
            binary_name: "hermes".into(),
            checks: vec![ProbeCheck::new(
                "hermes.api_key.configured",
                "Hermes API key configured",
                ProbeStatus::Warn,
                ProbeSeverity::Warning,
                "CUSTOM_API_KEY was not found in ~/.hermes/.env or the process environment",
                SensitivityLevel::ConfigShape,
            )],
            facts: Vec::new(),
        };
        let notes = report.to_diagnostic_bundle().notes;
        assert!(
            notes[0].starts_with("[unverified] "),
            "tag first: {notes:?}"
        );
        assert!(notes[0].contains("unverified"));
    }

    #[test]
    fn subscription_login_makes_a_missing_key_usable() {
        let mut checks = vec![
            ProbeCheck::new(
                "claude.api_key.configured",
                "Claude API key configured",
                ProbeStatus::Warn,
                ProbeSeverity::Warning,
                "ANTHROPIC_API_KEY is missing in settings and Agent Doctor wiring",
                SensitivityLevel::ConfigShape,
            ),
            ProbeCheck::new(
                "config.schema:/tmp/settings.json",
                "Config schema",
                ProbeStatus::Warn,
                ProbeSeverity::Warning,
                "ANTHROPIC_BASE_URL / anthropicBaseUrl is missing",
                SensitivityLevel::ConfigShape,
            ),
        ];
        let mut facts = vec![DiagnosticFact::new(
            "claude.api_key.configured",
            "false",
            SensitivityLevel::Public,
        )];
        apply_subscription_usability("claude-code", true, true, &mut checks, &mut facts);
        assert!(checks.iter().all(|check| check.status == ProbeStatus::Pass));
        assert!(facts
            .iter()
            .any(|fact| fact.key == "claude.api_key.configured" && fact.value == "true"));
        assert!(facts
            .iter()
            .any(|fact| fact.key == "claude-code.api_key.source" && fact.value == "subscription"));
    }

    #[test]
    fn missing_key_stays_a_warning_without_subscription() {
        let mut checks = vec![ProbeCheck::new(
            "claude.api_key.configured",
            "Claude API key configured",
            ProbeStatus::Warn,
            ProbeSeverity::Warning,
            "ANTHROPIC_API_KEY is missing in settings and Agent Doctor wiring",
            SensitivityLevel::ConfigShape,
        )];
        let mut facts = Vec::new();
        apply_subscription_usability("claude-code", false, false, &mut checks, &mut facts);
        assert_eq!(checks[0].status, ProbeStatus::Warn);
    }
}
