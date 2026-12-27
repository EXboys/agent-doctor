//! Codex and Claude Code can use their own subscription login.
//!
//! The choice is stored per tool. A provider switch skips a tool that is on
//! its subscription. The provider page only offers the login when that
//! login site answers, or when the tool is already on the subscription.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use anyhow::{bail, Result};
use serde::Serialize;
use serde_json::Value;

use crate::adapters::util::{discover_binary, home_join};
use crate::edition::ensure_edition_allows_mode;
use crate::setup::merge::{
    align_codex_subscription_configs, apply_codex_slot, clear_codex_chatgpt_auth_for_gateway,
    known_claude_subscription_dirs, known_codex_subscription_config_paths,
    repair_claude_subscription_configs, strip_codex_project_denied_provider_keys,
    CODEX_PERSONAL_SLOT,
};
use crate::setup::{
    anthropic_gateway_for_provider_url, apply_claude_code_with_model, backup_file,
    load_active_personal_provider, MODE_PERSONAL, PROTOCOL_ANTHROPIC,
};
use crate::store::open_settings_store;

const MODE_SUBSCRIPTION: &str = "subscription";
const CODEX_ID: &str = "codex";
const CLAUDE_ID: &str = "claude-code";
const QODER_ID: &str = "qoder";
const CURSOR_ID: &str = "cursor";
const WORKBUDDY_ID: &str = "workbuddy";
const ANTIGRAVITY_ID: &str = "antigravity";
const ZCODE_ID: &str = "zcode";
const DEEPSEEK_HARNESS_ID: &str = "deepseek-harness";
const CODEX_LOGIN_URL: &str = "https://auth.openai.com";
const CLAUDE_LOGIN_URL: &str = "https://claude.ai";
const LOGIN_WAIT: Duration = Duration::from_secs(180);

/// Prefix for per-session provider pins that target a runtime's own signed-in account
/// (e.g. `native:claude-code`, `native:codex`, `native:qoder`).
pub const NATIVE_PROVIDER_PREFIX: &str = "native:";

pub fn native_provider_id(runtime_id: &str) -> String {
    format!("{NATIVE_PROVIDER_PREFIX}{}", runtime_id.trim())
}

pub fn parse_native_provider_id(provider_id: Option<&str>) -> Option<&str> {
    let raw = provider_id?.trim();
    raw.strip_prefix(NATIVE_PROVIDER_PREFIX).map(str::trim)
}

pub fn is_native_provider_id(provider_id: Option<&str>) -> bool {
    parse_native_provider_id(provider_id).is_some()
}

#[derive(Debug, Clone, Serialize)]
pub struct NativeAccountRow {
    pub runtime_id: String,
    pub using_subscription: bool,
    pub logged_in: bool,
    /// True when the companion desktop IDE (e.g. Qoder / Cursor) is signed in on this machine.
    #[serde(default)]
    pub desktop_logged_in: bool,
    /// True when the companion desktop IDE has an active login that the CLI has not yet synced.
    #[serde(default)]
    pub desktop_needs_sync: bool,
    pub reachable: bool,
    pub visible: bool,
    pub provider_name: String,
    /// Models this signed-in account listed. Empty until that list arrives.
    #[serde(default)]
    pub models: Vec<String>,
    /// Menu text for `models`, same order. Empty entry keeps the id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub model_labels: Vec<String>,
    /// `auto`, `cursor`, or `other`, same order as `models`. Empty keeps one list.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub model_sections: Vec<String>,
    /// Cursor Models bar on the plan page, 0–100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota_cursor_percent: Option<u8>,
    /// Other Models bar on the plan page, 0–100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota_other_percent: Option<u8>,
    /// Short ChatGPT window length, in hours. The used percent is shared by every model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota_hours: Option<u32>,
    /// Used percent of that short window, 0–100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota_hours_percent: Option<u8>,
    /// Used percent of the weekly window, 0–100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota_week_percent: Option<u8>,
    /// Credits still left on a Qoder or WorkBuddy account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota_credits_left: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct NativeAccountStatus {
    pub rows: Vec<NativeAccountRow>,
}

#[derive(Debug, Clone, Serialize)]
pub struct NativeAccountSwitch {
    pub runtime_id: String,
    pub using_subscription: bool,
    /// `using` | `reverted` | `login_incomplete` | `unreachable` | `missing_tool` | `no_provider` | `unsupported`
    pub outcome: String,
    pub provider_name: String,
    /// What the login tool itself printed when it stopped without signing in.
    /// Empty when nothing was captured.
    #[serde(default)]
    pub detail: String,
}

pub fn is_native_subscription(runtime_id: &str) -> bool {
    if !matches!(
        runtime_id,
        CODEX_ID | CLAUDE_ID | QODER_ID | CURSOR_ID | WORKBUDDY_ID | ZCODE_ID | ANTIGRAVITY_ID
    ) || read_mode(runtime_id) != MODE_SUBSCRIPTION
    {
        return false;
    }
    // Never pretend a subscription is active when the local account is not signed in.
    logged_in(runtime_id)
}

pub fn is_runtime_logged_in(runtime_id: &str) -> bool {
    logged_in(runtime_id)
}

/// This runtime can call a model without a pasted API key.
///
/// A signed-in native account counts, and so does an enabled team-pool
/// subscription for Claude Code or Codex. Diagnosis asks whether the agent
/// can be used, not whether a key field is filled.
pub fn runtime_has_usable_subscription(runtime_id: &str) -> bool {
    if logged_in(runtime_id) {
        return true;
    }
    pool_covers_runtime(runtime_id)
}

fn pool_covers_runtime(runtime_id: &str) -> bool {
    if !matches!(runtime_id, CLAUDE_ID | CODEX_ID) {
        return false;
    }
    crate::subscription::load_reported_subscriptions()
        .unwrap_or_default()
        .into_iter()
        .any(|account| {
            if account.disabled {
                return false;
            }
            let runtime = account.runtime.trim();
            runtime.is_empty() || runtime == runtime_id
        })
}

/// Whether this Ask turn should run on `runtime_id`'s own signed-in account
/// instead of a configured API-key provider.
///
/// - `provider_id = Some("native:<rt>")`: explicit account selection — true iff
///   that runtime is currently signed in.
/// - `provider_id = Some("<saved-id>")`: explicit saved provider — false.
/// - `provider_id = None` / empty: follows global subscription mode unless the
///   session model names a foreign vendor gateway model not offered by the account.
pub fn turn_uses_native_account(
    runtime_id: &str,
    model: Option<&str>,
    provider_id: Option<&str>,
) -> bool {
    if let Some(target) = parse_native_provider_id(provider_id) {
        return (target.is_empty() || target == runtime_id) && logged_in(runtime_id);
    }
    if provider_id.map(str::trim).is_some_and(|id| !id.is_empty()) {
        return false;
    }
    if !is_native_subscription(runtime_id) {
        return false;
    }
    if matches!(runtime_id, CURSOR_ID | ZCODE_ID | ANTIGRAVITY_ID) {
        return true;
    }
    if let Some(m) = model.map(str::trim).filter(|m| !m.is_empty()) {
        if crate::setup::load_account_models(runtime_id).is_some_and(|list| list.allows(m)) {
            return true;
        }
    }
    !crate::session_env::chat_uses_saved_service(model, None)
}

pub fn native_account_status(_probe: bool) -> NativeAccountStatus {
    if ensure_edition_allows_mode(MODE_PERSONAL).is_err() {
        return NativeAccountStatus { rows: Vec::new() };
    }
    let provider_name = active_provider_name();
    let mut rows = vec![
        row(CODEX_ID, true, &provider_name),
        row(CLAUDE_ID, true, &provider_name),
    ];
    // Every installed subscription-capable CLI (or signed-in companion desktop IDE)
    // appears consistently; reachability is checked only when the user taps Sign in.
    for runtime_id in [QODER_ID, CURSOR_ID, WORKBUDDY_ID, ZCODE_ID, ANTIGRAVITY_ID] {
        if runtime_has_cli_or_headless(runtime_id) || desktop_login_state(runtime_id).0 {
            rows.push(row(runtime_id, true, &provider_name));
        }
    }
    // DeepSeek Harness signs in inside its own tool, so its row stays hidden from
    // the main-page login fold (`visible: false`) while Ask and the phone inventory
    // still learn whether its account is currently signed in.
    for runtime_id in [DEEPSEEK_HARNESS_ID] {
        if extra_account_runtime_installed(runtime_id) {
            let mut extra = row(runtime_id, false, &provider_name);
            extra.visible = false;
            rows.push(extra);
        }
    }
    NativeAccountStatus { rows }
}

pub fn use_native_subscription(runtime_id: &str) -> Result<NativeAccountSwitch> {
    ensure_edition_allows_mode(MODE_PERSONAL)?;
    let runtime_id = known_runtime(runtime_id)?;
    let provider_name = active_provider_name();
    if runtime_id == ANTIGRAVITY_ID {
        return use_agy_subscription(provider_name);
    }
    if matches!(runtime_id, QODER_ID | CURSOR_ID | WORKBUDDY_ID | ZCODE_ID) {
        return use_cli_subscription(runtime_id, provider_name);
    }
    if runtime_id == CODEX_ID {
        restore_codex_auth();
    }
    if logged_in(runtime_id) {
        finish_subscription(runtime_id)?;
        write_mode(runtime_id, MODE_SUBSCRIPTION)?;
        if runtime_id == CODEX_ID {
            publish_codex_subscription_auth(None);
        }
        return Ok(switch(runtime_id, true, "using", provider_name));
    }
    if discover_binary(binary_name(runtime_id))
        .binary_path
        .is_none()
    {
        return Ok(switch(runtime_id, false, "missing_tool", provider_name));
    }
    if !host_reachable(login_url(runtime_id)) {
        return Ok(switch(runtime_id, false, "unreachable", provider_name));
    }
    let _ = spawn_official_login(runtime_id);
    if !logged_in(runtime_id) {
        return Ok(switch(runtime_id, false, "login_incomplete", provider_name));
    }
    finish_subscription(runtime_id)?;
    write_mode(runtime_id, MODE_SUBSCRIPTION)?;
    if runtime_id == CODEX_ID {
        publish_codex_subscription_auth(None);
    }
    Ok(switch(runtime_id, true, "using", provider_name))
}

/// The saved sign-in can no longer refresh, or the user wants to switch/resync accounts.
pub fn resign_native_subscription(runtime_id: &str) -> Result<NativeAccountSwitch> {
    ensure_edition_allows_mode(MODE_PERSONAL)?;
    let runtime_id = known_runtime(runtime_id)?;
    forget_saved_login(runtime_id);
    let _ = write_mode(runtime_id, "service");
    use_native_subscription(runtime_id)
}

/// Sign out of this runtime's saved CLI account and revert it to the active personal provider.
pub fn sign_out_native_subscription(runtime_id: &str) -> Result<NativeAccountSwitch> {
    ensure_edition_allows_mode(MODE_PERSONAL)?;
    let runtime_id = known_runtime(runtime_id)?;
    forget_saved_login(runtime_id);
    let _ = write_mode(runtime_id, "service");
    if let Ok(switched) = use_current_service(runtime_id) {
        if switched.outcome == "reverted" {
            return Ok(switch(
                runtime_id,
                false,
                "signed_out",
                switched.provider_name,
            ));
        }
    }
    Ok(switch(
        runtime_id,
        false,
        "signed_out",
        active_provider_name(),
    ))
}

pub fn use_current_service(runtime_id: &str) -> Result<NativeAccountSwitch> {
    ensure_edition_allows_mode(MODE_PERSONAL)?;
    let runtime_id = known_runtime(runtime_id)?;
    let Some(provider) = load_active_personal_provider()? else {
        return Ok(switch(
            runtime_id,
            is_native_subscription(runtime_id),
            "no_provider",
            String::new(),
        ));
    };
    let name = provider.name.clone();
    match runtime_id {
        CODEX_ID => {
            if provider.protocol == PROTOCOL_ANTHROPIC {
                return Ok(switch(runtime_id, true, "unsupported", name));
            }
            stash_codex_auth();
            if let Err(error) = apply_codex_slot(
                &provider.url,
                &provider.api_key,
                Some(provider.model.as_str()),
                Some(CODEX_PERSONAL_SLOT),
            ) {
                restore_codex_auth();
                return Err(error);
            }
            // ChatGPT tokens override the address just written.
            let _ = clear_codex_chatgpt_auth_for_gateway();
        }
        CLAUDE_ID => {
            let Some(url) = claude_target_url(&provider.url, &provider.protocol) else {
                return Ok(switch(runtime_id, true, "unsupported", name));
            };
            apply_claude_code_with_model(&url, &provider.api_key, Some(provider.model.as_str()))?;
        }
        WORKBUDDY_ID => {
            if provider.protocol == PROTOCOL_ANTHROPIC
                && crate::setup::merge::hermes_chat_base_url(&provider.url)
                    == provider.url.trim().trim_end_matches('/')
            {
                return Ok(switch(runtime_id, true, "unsupported", name));
            }
            crate::setup::merge::apply_workbuddy_with_model(
                &provider.url,
                &provider.api_key,
                Some(provider.model.as_str()),
            )?;
        }
        QODER_ID => {
            crate::setup::merge::apply_qoder_with_model(
                &provider.url,
                &provider.api_key,
                &provider.protocol,
                Some(provider.model.as_str()),
            )?;
        }
        CURSOR_ID | ZCODE_ID => {}
        ANTIGRAVITY_ID => {
            if agy_url_is_gemini_api(&provider.url) {
                crate::adapters::enable_gemini_key_provider();
            } else if agy_url_is_vertex(&provider.url) {
                crate::adapters::disable_gemini_key_provider();
            } else {
                return Ok(switch(runtime_id, true, "unsupported", name));
            }
        }
        _ => bail!("unknown runtime"),
    }
    write_mode(runtime_id, "service")?;
    Ok(switch(runtime_id, false, "reverted", name))
}

fn switch(
    runtime_id: &str,
    using_subscription: bool,
    outcome: &str,
    provider_name: String,
) -> NativeAccountSwitch {
    switch_detail(
        runtime_id,
        using_subscription,
        outcome,
        provider_name,
        String::new(),
    )
}

fn switch_detail(
    runtime_id: &str,
    using_subscription: bool,
    outcome: &str,
    provider_name: String,
    detail: String,
) -> NativeAccountSwitch {
    NativeAccountSwitch {
        runtime_id: runtime_id.to_string(),
        using_subscription,
        outcome: outcome.to_string(),
        provider_name,
        detail,
    }
}

fn runtime_has_cli_or_headless(runtime_id: &str) -> bool {
    match runtime_id {
        ZCODE_ID => crate::adapters::locate_zcode_headless().is_some(),
        _ => cli_binary(runtime_id).is_some(),
    }
}

fn row(runtime_id: &str, reachable: bool, provider_name: &str) -> NativeAccountRow {
    let is_logged_in = logged_in(runtime_id);
    let mut using = is_native_subscription(runtime_id);
    // ZCode only runs on its own subscription account (never a third-party API key).
    // If the user signed in via CLI outside Agent Doctor, adopt subscription mode
    // automatically so scanning immediately surfaces the account and its models.
    if runtime_id == ZCODE_ID && is_logged_in && !using {
        if !using_test_home() {
            let _ = write_mode(ZCODE_ID, MODE_SUBSCRIPTION);
        }
        using = true;
    }
    let (desktop_logged_in, desktop_needs_sync) = desktop_login_state(runtime_id);
    let installed = if matches!(
        runtime_id,
        QODER_ID | CURSOR_ID | WORKBUDDY_ID | ZCODE_ID | ANTIGRAVITY_ID
    ) {
        runtime_has_cli_or_headless(runtime_id) || desktop_logged_in
    } else if runtime_id == DEEPSEEK_HARNESS_ID {
        extra_account_runtime_installed(runtime_id)
    } else {
        discover_binary(binary_name(runtime_id))
            .binary_path
            .is_some()
    };
    let menu = account_menu(runtime_id, is_logged_in);
    let usage = if runtime_id == CURSOR_ID && is_logged_in {
        crate::setup::cursor_period_usage()
    } else {
        crate::setup::CursorPeriodUsage::default()
    };
    let allowance = if runtime_id == CODEX_ID && is_logged_in {
        crate::setup::codex_allowance()
    } else if runtime_id == ZCODE_ID && is_logged_in {
        let windows = crate::setup::zcode_plan_windows();
        crate::setup::CodexAllowance {
            hours: windows.hours,
            hours_used_percent: windows.hours_used_percent,
            week_used_percent: windows.week_used_percent,
        }
    } else {
        crate::setup::CodexAllowance::default()
    };
    let credits = if runtime_id == QODER_ID && is_logged_in {
        crate::setup::qoder_credits()
    } else if runtime_id == WORKBUDDY_ID && is_logged_in {
        crate::setup::workbuddy_credits()
    } else {
        crate::setup::CreditAllowance::default()
    };
    NativeAccountRow {
        runtime_id: runtime_id.to_string(),
        using_subscription: using,
        logged_in: is_logged_in,
        desktop_logged_in,
        desktop_needs_sync,
        reachable,
        visible: account_row_visible(using, reachable, installed),
        provider_name: provider_name.to_string(),
        models: menu.0,
        model_labels: menu.1,
        model_sections: menu.2,
        quota_cursor_percent: usage.cursor_models_percent,
        quota_other_percent: usage.other_models_percent,
        quota_hours: allowance.hours,
        quota_hours_percent: allowance.hours_used_percent,
        quota_week_percent: allowance.week_used_percent,
        quota_credits_left: credits.left,
    }
}

fn binary_name(runtime_id: &str) -> &'static str {
    if runtime_id == CODEX_ID {
        "codex"
    } else {
        "claude"
    }
}

fn login_url(runtime_id: &str) -> &'static str {
    if runtime_id == CODEX_ID {
        CODEX_LOGIN_URL
    } else {
        CLAUDE_LOGIN_URL
    }
}

fn mode_key(runtime_id: &str) -> String {
    format!("native_login:{runtime_id}")
}

fn read_mode(runtime_id: &str) -> String {
    open_settings_store()
        .and_then(|store| store.get_meta(&mode_key(runtime_id)))
        .ok()
        .flatten()
        .unwrap_or_else(|| "service".to_string())
}

fn write_mode(runtime_id: &str, mode: &str) -> Result<()> {
    let store = open_settings_store()?;
    store.set_meta(&mode_key(runtime_id), mode)
}

fn active_provider_name() -> String {
    load_active_personal_provider()
        .ok()
        .flatten()
        .map(|entry| entry.name)
        .unwrap_or_default()
}

fn claude_target_url(url: &str, protocol: &str) -> Option<String> {
    if protocol == PROTOCOL_ANTHROPIC {
        let trimmed = url.trim().trim_end_matches('/');
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    } else {
        anthropic_gateway_for_provider_url(url)
    }
}

fn logged_in(runtime_id: &str) -> bool {
    match runtime_id {
        QODER_ID | CURSOR_ID | WORKBUDDY_ID | ZCODE_ID | ANTIGRAVITY_ID | DEEPSEEK_HARNESS_ID => {
            cli_logged_in(runtime_id)
        }
        CODEX_ID => {
            read_json(&home_join(".codex/auth.json"))
                .is_some_and(|value| codex_auth_is_chatgpt(&value))
                || stash_path()
                    .and_then(|path| read_json(&path))
                    .is_some_and(|value| codex_auth_is_chatgpt(&value))
        }
        CLAUDE_ID => {
            read_json(&home_join(".claude/.credentials.json"))
                .is_some_and(|value| claude_credentials_are_oauth(&value))
                || macos_keychain_has_claude_oauth()
        }
        _ => false,
    }
}

mod catalog;
mod credentials;
mod detect;
mod keyring;
mod official_login;
mod providers;
mod spawn;
#[cfg(test)]
mod tests;

use self::catalog::*;
use self::credentials::*;
use self::detect::*;
use self::keyring::*;
use self::official_login::*;
use self::providers::*;
use self::spawn::*;

pub(crate) use self::credentials::{codex_chatgpt_stash_path, publish_codex_subscription_auth};
pub(crate) use self::official_login::hide_codex_spawned_browsers;
