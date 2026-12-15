mod account_models;
mod account_quota;
mod coding_plan;
pub mod merge;
mod mode;
mod native_login;
mod personal;
mod pipeline;
mod provider_failover;
mod video;
mod zhipu;

pub use account_models::{
    account_model_allowed, codex_allowance, cursor_period_usage, ensure_account_models,
    load_account_models, refresh_account_models, resolve_zcode_account_launch,
    resolve_zcode_account_selection, workbuddy_account_catalog, zcode_account_catalog,
    AccountModelList, CodexAllowance, CursorPeriodUsage,
};
pub use account_quota::{
    qoder_credits, workbuddy_credits, zcode_plan_windows, CreditAllowance, PlanWindows,
};
pub use merge::{
    apply_claude_code, apply_claude_code_with_model, apply_codex_slot, apply_codex_slot_for_home,
    apply_hermes_slot, apply_openclaw_slot, clear_codex_chatgpt_auth_for_gateway,
    clear_codex_chatgpt_auth_in, clear_codex_placeholder_auth, clear_codex_placeholder_auth_in,
    strip_codex_project_denied_provider_keys, CODEX_PERSONAL_SLOT, CODEX_TEAM_SLOT,
    COMPANY_DEFAULT_MODEL, HERMES_PERSONAL_SLOT, HERMES_TEAM_SLOT, OPENCLAW_PERSONAL_SLOT,
    OPENCLAW_PROVIDER_ID, OPENCLAW_TEAM_SLOT,
};
pub use mode::{
    adopt_live_gateway_as_overlay, load_mode_status, mode_overlay_ready_from_profile,
    switch_to_personal_mode, switch_to_team_mode, ModeStatus, ModeSwitchReport, MODE_PERSONAL,
    MODE_TEAM, MODE_UNSET,
};
pub(crate) use native_login::{
    codex_chatgpt_stash_path, hide_codex_spawned_browsers, publish_codex_subscription_auth,
};
pub use native_login::{
    is_native_provider_id, is_native_subscription, is_runtime_logged_in, native_account_status,
    native_provider_id, parse_native_provider_id, resign_native_subscription,
    sign_out_native_subscription, turn_uses_native_account, use_current_service,
    use_native_subscription, NativeAccountRow, NativeAccountStatus, NativeAccountSwitch,
    NATIVE_PROVIDER_PREFIX,
};
pub(crate) use personal::persist_personal_provider_model;
pub use personal::{
    activate_personal_provider, delete_personal_provider, ensure_teamups_official_provider,
    execute_personal_provider_setup, list_personal_providers, load_active_personal_provider,
    load_personal_provider, load_personal_provider_status, normalize_personal_gateway_url,
    normalize_protocol, upsert_local_cluster_provider, upsert_personal_provider,
    verify_personal_provider, verify_personal_provider_with_protocol, PersonalProviderEntry,
    PersonalProviderListItem, PersonalProviderOptions, PersonalProviderSetupReport,
    PersonalProviderStatus, PersonalProviderVerifyReport, PersonalProvidersDocument,
    UpsertPersonalProviderOptions, LOCAL_CLUSTER_PLACEHOLDER_KEY, LOCAL_CLUSTER_PROVIDER_ID,
    LOCAL_CLUSTER_PROVIDER_NAME, MODEL_ENV, PROTOCOL_ANTHROPIC, PROTOCOL_OPENAI,
    PROVIDER_PROTOCOL_ENV, TEAMUPS_OFFICIAL_PROVIDER_ID,
};
pub use pipeline::openai_gateway_for_provider_url;
pub use pipeline::{
    anthropic_gateway_for_provider_url, apply_mode_switch, coerce_gateway_model, effector_label,
    probe_endpoint_bundle, project_bundle, provider_supports_protocol, runtime_strategies,
    strategy_for, BundleProbeReport, EffectorKind, EndpointBundle, ModeSwitchTarget,
    RuntimeStrategy, WriteSemantics,
};
pub use provider_failover::{
    clear_provider_cooldown, failover_after_outage, failover_while_cooling,
    failure_needs_a_form_fix, remember_provider_outage, FailoverSwitch,
};
pub use video::{
    get_video_config, invalidate_video_verification, select_video_provider, set_video_model,
    skill_markdown_needs_video, verify_video_key, VideoConfigDocument, VideoKeyChoice,
};

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::profile::{agent_profile_path, write_company_baseline, PROVIDER_KIND_COMPANY};

pub use crate::profile::{
    COMPANY_API_KEY_ENV, GATEWAY_URL_ENV, PROVIDER_KIND_ENV, PROVIDER_KIND_PERSONAL,
};
pub const EVOTOWN_URL_ENV: &str = "EVOTOWN_URL";
pub const EVOTOWN_API_KEY_ENV: &str = "EVOTOWN_API_KEY";
pub const EVOTOWN_RUNTIME_ENV: &str = "EVOTOWN_RUNTIME";
pub const EVOTOWN_BUNDLE_ID_ENV: &str = "EVOTOWN_BUNDLE_ID";
pub const EVOTOWN_SKILLS_DIR_ENV: &str = "EVOTOWN_SKILLS_DIR";
pub const DEFAULT_EVOTOWN_RUNTIME: &str = "openclaw";
pub const DEFAULT_EVOTOWN_BUNDLE_ID: &str = "default-agent-skills";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetupOptions {
    pub gateway_url: String,
    pub api_key: String,
    /// Hermes provider when creating or updating config (default: openai).
    pub hermes_provider: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RuntimeSetupResult {
    pub runtime_id: String,
    pub display_name: String,
    pub applied: bool,
    pub config_path: Option<String>,
    pub backup_path: Option<String>,
    pub message: String,
    /// `none` | `restart_gateway` | `manual_restart` (from runtime strategy table).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effector: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effector_ok: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effector_detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe_ok: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe_detail: Option<String>,
}

impl RuntimeSetupResult {
    pub fn basic(
        runtime_id: impl Into<String>,
        display_name: impl Into<String>,
        applied: bool,
        message: impl Into<String>,
    ) -> Self {
        Self {
            runtime_id: runtime_id.into(),
            display_name: display_name.into(),
            applied,
            config_path: None,
            backup_path: None,
            message: message.into(),
            effector: None,
            effector_ok: None,
            effector_detail: None,
            probe_ok: None,
            probe_detail: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetupReport {
    pub profile_env_path: String,
    pub gateway_url: String,
    pub evotown_base_url: String,
    pub evotown_agent_env_path: Option<String>,
    pub runtimes: Vec<RuntimeSetupResult>,
}

pub fn execute_setup(options: &SetupOptions) -> Result<SetupReport> {
    crate::edition::ensure_edition_allows_mode(MODE_TEAM)?;

    let gateway_url = normalize_gateway_url(&gateway_url_from_evotown_base(&options.gateway_url))?;
    let evotown_base = evotown_base_from_gateway(&gateway_url);
    let api_key = options.api_key.trim();
    if api_key.is_empty() {
        bail!("--key must not be empty");
    }

    let profile_path = agent_profile_path().context("could not resolve config directory")?;
    write_company_profile_with_gateway(&profile_path, &gateway_url, api_key, &evotown_base)?;
    let evotown_agent_env_path =
        write_evotown_agent_env(&evotown_base, api_key, DEFAULT_EVOTOWN_RUNTIME)
            .ok()
            .map(|path| path.display().to_string());

    // Prefer the unified projector so company default model / effectors stay consistent.
    let bundle = pipeline::EndpointBundle {
        mode: MODE_TEAM.to_string(),
        label: "Evotown".to_string(),
        gateway_url: gateway_url.clone(),
        api_key: api_key.to_string(),
        model: merge::COMPANY_DEFAULT_MODEL.to_string(),
        protocol: personal::PROTOCOL_OPENAI.to_string(),
        source_id: "team:evotown".to_string(),
        hermes_provider: options.hermes_provider.clone(),
        anthropic_gateway_url: Some(anthropic_gateway_url_from_evotown_base(&evotown_base)),
        personal_provider_id: None,
        personal_provider_name: None,
    };
    let runtimes = pipeline::project_bundle(&bundle)?;

    Ok(SetupReport {
        profile_env_path: profile_path.display().to_string(),
        gateway_url,
        evotown_base_url: evotown_base,
        evotown_agent_env_path,
        runtimes,
    })
}

pub fn normalize_gateway_url(url: &str) -> Result<String> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        bail!("--url must not be empty");
    }
    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        bail!("--url must start with http:// or https://");
    }
    Ok(trimmed.trim_end_matches('/').to_string())
}

/// Strip `/api/gateway/v1` to recover the Evotown base URL.
pub fn evotown_base_from_gateway(gateway_url: &str) -> String {
    let trimmed = gateway_url.trim().trim_end_matches('/');
    const SUFFIX: &str = "/api/gateway/v1";
    if let Some(base) = trimmed.strip_suffix(SUFFIX) {
        base.trim_end_matches('/').to_string()
    } else {
        trimmed.to_string()
    }
}

/// Append the LiteLLM gateway path when the user supplied an Evotown base URL.
pub fn gateway_url_from_evotown_base(base_url: &str) -> String {
    let base = base_url.trim().trim_end_matches('/');
    if base.ends_with("/api/gateway/v1") {
        base.to_string()
    } else {
        format!("{base}/api/gateway/v1")
    }
}

/// Claude Code speaks Anthropic Messages API; Evotown serves it under `/api/gateway/anthropic`.
/// Do not append `/v1` — Claude Code adds `/v1/messages` itself.
pub fn anthropic_gateway_url_from_evotown_base(base_url: &str) -> String {
    let base = evotown_base_from_gateway(&gateway_url_from_evotown_base(base_url));
    format!("{}/api/gateway/anthropic", base.trim_end_matches('/'))
}

pub fn evotown_agent_env_path() -> Option<PathBuf> {
    dirs::config_dir().map(|base| base.join("evotown").join("evotown.agent.env"))
}

/// Upsert a single `KEY=value` line in `evotown.agent.env` without wiping other keys.
pub fn upsert_evotown_agent_env_key(path: &Path, key: &str, value: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }

    let mut lines: Vec<String> = if path.exists() {
        fs::read_to_string(path)
            .with_context(|| format!("failed to read {}", path.display()))?
            .lines()
            .map(|l| l.to_string())
            .collect()
    } else {
        vec!["# Evotown employee agent config — written by Agent Doctor".to_string()]
    };

    let mut replaced = false;
    for line in lines.iter_mut() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || !trimmed.contains('=') {
            continue;
        }
        let Some((k, _)) = trimmed.split_once('=') else {
            continue;
        };
        if k.trim() == key {
            *line = format!("{key}={value}");
            replaced = true;
            break;
        }
    }
    if !replaced {
        lines.push(format!("{key}={value}"));
    }

    fs::write(path, lines.join("\n") + "\n")
        .with_context(|| format!("failed to write {}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// Remove KEY=… lines (used when retiring legacy `EVOTOWN_INGEST_TOKEN`).
pub fn remove_evotown_agent_env_key(path: &Path, key: &str) -> Result<()> {
    if !path.exists() {
        return Ok(());
    }
    let lines: Vec<String> = fs::read_to_string(path)?
        .lines()
        .filter(|line| {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') || !trimmed.contains('=') {
                return true;
            }
            trimmed
                .split_once('=')
                .map(|(k, _)| k.trim() != key)
                .unwrap_or(true)
        })
        .map(|l| l.to_string())
        .collect();
    fs::write(path, lines.join("\n") + "\n")
        .with_context(|| format!("failed to write {}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

pub fn default_evotown_skills_dir() -> PathBuf {
    // Brand-neutral default; keep legacy path as fallback when it already has content.
    let modern = crate::store::default_skills_cache_dir();
    let legacy = crate::store::legacy_evotown_skills_dir();
    if modern.is_dir() || !legacy.is_dir() {
        modern
    } else {
        legacy
    }
}

pub fn write_evotown_agent_env(
    base_url: &str,
    api_key: &str,
    runtime_target: &str,
) -> Result<PathBuf> {
    // Authoritative: settings.db + keychain
    if let Ok(store) = crate::store::open_settings_store() {
        let mut team = store.get_team_settings().unwrap_or_default();
        team.base_url = Some(base_url.trim().trim_end_matches('/').to_string());
        team.runtime = Some(runtime_target.to_string());
        if team.bundle_id.is_none() {
            team.bundle_id = Some(DEFAULT_EVOTOWN_BUNDLE_ID.to_string());
        }
        if team.skills_dir.is_none() {
            team.skills_dir = Some(
                crate::store::default_skills_cache_dir()
                    .display()
                    .to_string(),
            );
        }
        let _ = store.set_team_settings(&team);
        let _ = store.set_team_api_key(api_key.trim());
        let _ = store.set_overlay_api_key(api_key.trim());
        let _ = store.set_active_mode(crate::setup::MODE_TEAM);
        // Connecting team explicitly selects Evotown as skills source.
        let _ = store.set_skills_source_settings(&crate::store::SkillsSourceSettings {
            source: Some(crate::store::SkillsSourceKind::Evotown),
            base_url: Some(base_url.trim().trim_end_matches('/').to_string()),
            pack_slug: team.bundle_id.clone(),
        });
    }

    let path = evotown_agent_env_path().context("could not resolve config directory")?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }

    // Preserve engine register credentials across setup rewrites.
    let existing = if path.exists() {
        fs::read_to_string(&path).unwrap_or_default()
    } else {
        String::new()
    };
    let preserve_keys = [
        "EVOTOWN_ENGINE_ID",
        "EVOTOWN_ENGINE_INGEST_TOKEN",
        "EVOTOWN_TEAM_ID",
        "EVOTOWN_ENGINE_NAME",
        "EVOTOWN_DEPLOYMENT_KIND",
    ];
    let mut preserved: Vec<String> = Vec::new();
    for line in existing.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || !trimmed.contains('=') {
            continue;
        }
        let Some((key, _)) = trimmed.split_once('=') else {
            continue;
        };
        if preserve_keys.contains(&key.trim()) {
            preserved.push(trimmed.to_string());
        }
    }

    let base = base_url.trim().trim_end_matches('/');
    let skills_dir = crate::store::default_skills_cache_dir();
    let mut lines = vec![
        "# Evotown employee agent config — written by Agent Doctor setup".to_string(),
        "# Prefer settings.db + keychain; this file is a legacy/compat projection.".to_string(),
        format!("{EVOTOWN_URL_ENV}={base}"),
        format!("{EVOTOWN_API_KEY_ENV}={api_key}"),
        format!("{EVOTOWN_RUNTIME_ENV}={runtime_target}"),
        format!("{EVOTOWN_BUNDLE_ID_ENV}={DEFAULT_EVOTOWN_BUNDLE_ID}"),
        format!("{EVOTOWN_SKILLS_DIR_ENV}={}", skills_dir.display()),
        format!("# Gateway for OpenAI-compatible clients: {base}/api/gateway/v1"),
        format!("# Gateway for Claude Code: {base}/api/gateway/anthropic"),
    ];
    lines.extend(preserved);

    fs::write(&path, lines.join("\n") + "\n")
        .with_context(|| format!("failed to write {}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    }
    Ok(path)
}

pub fn write_company_profile_with_gateway(
    path: &Path,
    gateway_url: &str,
    api_key: &str,
    evotown_base: &str,
) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }

    let mut file = fs::File::create(path).context("failed to create profile.env")?;
    writeln!(
        file,
        "# Agent Doctor company profile — written by agent-doctor setup (Evotown)"
    )?;
    writeln!(
        file,
        "# Source before running agents: set -a && source \"{}\" && set +a",
        path.display()
    )?;
    writeln!(file, "{PROVIDER_KIND_ENV}={PROVIDER_KIND_COMPANY}")?;
    writeln!(file, "{GATEWAY_URL_ENV}={gateway_url}")?;
    writeln!(file, "AGENT_DOCTOR_EVOTOWN_URL={evotown_base}")?;
    writeln!(file, "{COMPANY_API_KEY_ENV}={api_key}")?;
    writeln!(file, "COMPANY_API_KEY={api_key}")?;
    let anthropic_url = anthropic_gateway_url_from_evotown_base(evotown_base);
    writeln!(file, "ANTHROPIC_BASE_URL={anthropic_url}")?;
    writeln!(file, "ANTHROPIC_API_KEY={api_key}")?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }

    write_company_baseline(gateway_url, api_key, Some(evotown_base))?;
    Ok(())
}

pub(crate) fn backup_file(path: &Path) -> Result<Option<PathBuf>> {
    if !path.exists() {
        return Ok(None);
    }
    let original =
        fs::read_to_string(path).with_context(|| format!("failed to read {}", path.display()))?;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let backup_path = path.with_extension(format!(
        "{}.bak.{ts}",
        path.extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("bak")
    ));
    std::fs::write(&backup_path, original)
        .with_context(|| format!("failed to write backup {}", backup_path.display()))?;
    Ok(Some(backup_path))
}

pub(crate) fn ensure_parent(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_gateway_url() {
        assert_eq!(
            normalize_gateway_url("https://gw.example/v1/").unwrap(),
            "https://gw.example/v1"
        );
    }

    #[test]
    fn rejects_invalid_gateway_url() {
        assert!(normalize_gateway_url("").is_err());
        assert!(normalize_gateway_url("ftp://x").is_err());
    }

    #[test]
    fn anthropic_gateway_url_omits_v1_suffix() {
        assert_eq!(
            anthropic_gateway_url_from_evotown_base("https://www.skilllite.ai"),
            "https://www.skilllite.ai/api/gateway/anthropic"
        );
        assert_eq!(
            anthropic_gateway_url_from_evotown_base("https://www.skilllite.ai/api/gateway/v1"),
            "https://www.skilllite.ai/api/gateway/anthropic"
        );
    }
}
