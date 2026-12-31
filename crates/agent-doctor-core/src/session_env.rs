use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result};

use crate::adapters::DEEPSEEK_OFFICIAL_BASE_URL;
use crate::profile::{
    agent_profile_path, read_env_map, COMPANY_API_KEY_ENV, GATEWAY_URL_ENV, PROVIDER_KIND_ENV,
    PROVIDER_KIND_PERSONAL,
};
use crate::setup::{
    anthropic_gateway_for_provider_url, anthropic_gateway_url_from_evotown_base,
    apply_codex_slot_for_home, clear_codex_chatgpt_auth_in, clear_codex_placeholder_auth_in,
    evotown_agent_env_path, normalize_protocol, EVOTOWN_API_KEY_ENV, EVOTOWN_URL_ENV, MODEL_ENV,
    PROTOCOL_ANTHROPIC, PROVIDER_PROTOCOL_ENV,
};
use crate::workspace::active_env_path;

/// The Ask-turn inputs [`collect_overlay_env_for_options`] needs. A plain
/// struct so this module stays independent of `agent-doctor-prompt`.
pub struct OverlayAskOptions<'a> {
    pub runtime: &'a str,
    pub model: Option<&'a str>,
    pub provider_id: Option<&'a str>,
    pub workspace_name: Option<&'a str>,
}

/// Marker placed in the per-turn overlay when the turn explicitly or implicitly
/// runs on the runtime's own signed-in account instead of a configured gateway.
pub const USE_NATIVE_ACCOUNT_ENV: &str = "AGENT_DOCTOR_USE_NATIVE_ACCOUNT";

pub fn overlay_uses_native_account(overlay: &HashMap<String, String>) -> bool {
    overlay
        .get(USE_NATIVE_ACCOUNT_ENV)
        .is_some_and(|v| v.trim() == "1")
}

/// Overlay env for an Ask turn, optionally bound to a registered workspace (not global `active` only).
pub fn collect_overlay_env_for_options(options: &OverlayAskOptions) -> HashMap<String, String> {
    let mut env = collect_overlay_env_for_workspace(options.workspace_name);
    let runtime = crate::runtime::normalize_runtime(options.runtime);
    // A DeepSeek / GLM id is the saved service. 0.86 sent that key. Login mode
    // must not strip it, or the same key comes back as 401. Conversely, a chat
    // pinned to `native:<runtime>` explicitly chose the signed-in account even
    // when a personal provider is active globally.
    if crate::setup::turn_uses_native_account(&runtime, options.model, options.provider_id) {
        // The saved service stays checked for other tools. Its address must not
        // rewrite the account model (gpt-5.6-sol on a GLM host becomes glm-5.3).
        apply_subscription_model(&mut env, &runtime, options.model);
    } else {
        // Drop a stale `native:*` pin whose account has since signed out so it
        // is not mistaken for a personal provider id.
        let provider_id = options
            .provider_id
            .filter(|id| !crate::setup::is_native_provider_id(Some(id)));
        let model = options.model.filter(|m| {
            !(crate::setup::is_native_provider_id(options.provider_id)
                && m.trim().eq_ignore_ascii_case("auto"))
        });
        apply_ask_provider_choice(&mut env, provider_id, model);
    }
    env
}

/// Keep the model this chat picked. Drop the saved service so its address and
/// key cannot send the account turn somewhere else.
fn apply_subscription_model(env: &mut HashMap<String, String>, runtime: &str, model: Option<&str>) {
    for key in SUBSCRIPTION_GATEWAY_ENV {
        env.remove(*key);
    }
    env.remove(PROVIDER_KIND_ENV);
    env.remove("DEEPSEEK_API_KEY");
    env.remove("DEEPSEEK_BASE_URL");
    env.insert(USE_NATIVE_ACCOUNT_ENV.to_string(), "1".to_string());
    match subscription_model_for(runtime, model) {
        Some(id) => {
            env.insert(MODEL_ENV.to_string(), id.to_string());
        }
        None => {
            env.remove(MODEL_ENV);
        }
    }
}

/// A ChatGPT or Claude login only answers for models that account listed.
/// Until the list is saved, the requested id is kept so the send path can
/// check it after the account answers.
/// The chat named a saved service (DeepSeek, GLM, …) or pinned one. That key
/// has to go out with the turn. A Claude / ChatGPT login must not replace it.
pub fn chat_uses_saved_service(model: Option<&str>, provider_id: Option<&str>) -> bool {
    if crate::setup::is_native_provider_id(provider_id) {
        return false;
    }
    if provider_id.map(str::trim).is_some_and(|id| !id.is_empty()) {
        return true;
    }
    saved_service_model(model)
}

pub fn codex_turn_keeps_saved_service(overlay: &HashMap<String, String>) -> bool {
    if overlay_uses_native_account(overlay) {
        return false;
    }
    saved_service_model(overlay.get(MODEL_ENV).map(String::as_str))
        || resolve_codex_overlay(overlay).is_some()
}

fn saved_service_model(model: Option<&str>) -> bool {
    let Some(model) = model.map(str::trim).filter(|id| !id.is_empty()) else {
        return false;
    };
    let lower = model.to_ascii_lowercase();
    [
        "glm", "deepseek", "qwen", "kimi", "moonshot", "minimax", "doubao", "gemini", "ernie",
    ]
    .iter()
    .any(|prefix| lower.starts_with(prefix))
}

pub fn subscription_model_for(runtime: &str, model: Option<&str>) -> Option<String> {
    let model = model
        .map(str::trim)
        .filter(|id| !id.is_empty() && !id.eq_ignore_ascii_case("auto"));
    match crate::setup::load_account_models(runtime) {
        Some(list) if runtime == "cursor" => list.choose_cursor(model),
        Some(list) => list.choose(model),
        None => model.map(str::to_string),
    }
}

/// One chat can use a saved provider other than the checked default.
fn apply_ask_provider_choice(
    env: &mut HashMap<String, String>,
    provider_id: Option<&str>,
    model: Option<&str>,
) {
    let provider_id = provider_id.map(str::trim).filter(|id| !id.is_empty());
    let model = model.map(str::trim).filter(|id| !id.is_empty());
    if provider_id.is_none() && model.is_none() {
        return;
    }
    let chosen_from_store = crate::store::SettingsStore::open_default()
        .ok()
        .and_then(|store| {
            let providers = store.list_personal_providers().ok()?;
            let has_key = |id: &str| {
                store
                    .get_personal_api_key(id)
                    .ok()
                    .flatten()
                    .is_some_and(|k| !k.trim().is_empty())
            };
            let chosen = provider_id
                .and_then(|id| providers.iter().find(|item| item.id == id))
                .or_else(|| {
                    providers
                        .iter()
                        .find(|item| item.active && has_key(&item.id))
                })
                .or_else(|| {
                    providers.iter().find(|item| {
                        item.id != crate::setup::TEAMUPS_OFFICIAL_PROVIDER_ID && has_key(&item.id)
                    })
                })
                .or_else(|| {
                    providers.iter().find(|item| {
                        item.id == crate::setup::TEAMUPS_OFFICIAL_PROVIDER_ID && has_key(&item.id)
                    })
                })?
                .clone();
            Some((store, chosen))
        });
    let Some((store, chosen)) = chosen_from_store else {
        if provider_id.is_none() {
            if let Some(model) = model {
                env.insert(MODEL_ENV.to_string(), model.to_string());
            }
        }
        return;
    };
    let model = model.unwrap_or(chosen.model.as_str());
    install_personal_ask_env(
        env,
        &store,
        &chosen.id,
        &chosen.url,
        &chosen.protocol,
        model,
        false,
    );
}

pub fn collect_overlay_env_for_workspace(workspace_name: Option<&str>) -> HashMap<String, String> {
    let mut env = collect_overlay_env();
    if let Some(name) = workspace_name.map(str::trim).filter(|n| !n.is_empty()) {
        if let Ok(session) = crate::workspace::session_env_for_workspace(name) {
            env.extend(session);
        }
    }
    env
}

fn install_personal_ask_env(
    env: &mut HashMap<String, String>,
    store: &crate::store::SettingsStore,
    id: &str,
    url: &str,
    protocol: &str,
    model: &str,
    persist_coerced: bool,
) {
    strip_team_gateway_leftovers(env);
    env.insert(
        PROVIDER_KIND_ENV.to_string(),
        PROVIDER_KIND_PERSONAL.to_string(),
    );
    if let Ok(Some(key)) = store.get_personal_api_key(id) {
        if !key.trim().is_empty() {
            let key = key.trim().to_string();
            env.insert("OPENAI_API_KEY".into(), key.clone());
            env.insert(COMPANY_API_KEY_ENV.to_string(), key.clone());
            env.insert("ANTHROPIC_API_KEY".into(), key);
        }
    }
    env.insert(GATEWAY_URL_ENV.to_string(), url.to_string());
    apply_personal_gateway_urls(env, url, protocol);
    if !model.trim().is_empty() {
        let resolved =
            crate::setup::coerce_gateway_model(url, model).unwrap_or_else(|| model.to_string());
        if persist_coerced && resolved != model {
            let _ = crate::setup::persist_personal_provider_model(id, &resolved);
        }
        env.insert(MODEL_ENV.to_string(), resolved);
    }
}

fn apply_personal_gateway_urls(env: &mut HashMap<String, String>, url: &str, protocol: &str) {
    let (openai_url, dual) = crate::setup::openai_gateway_for_provider_url(url);
    let protocol = normalize_protocol(protocol);
    if dual {
        env.insert(GATEWAY_URL_ENV.to_string(), openai_url.clone());
        env.insert("OPENAI_BASE_URL".into(), openai_url);
        env.insert(
            PROVIDER_PROTOCOL_ENV.to_string(),
            crate::setup::PROTOCOL_OPENAI.to_string(),
        );
        if let Some(anthropic_url) = anthropic_gateway_for_provider_url(url) {
            env.insert("ANTHROPIC_BASE_URL".into(), anthropic_url);
        } else {
            env.remove("ANTHROPIC_BASE_URL");
        }
    } else {
        env.insert(GATEWAY_URL_ENV.to_string(), url.to_string());
        env.insert("OPENAI_BASE_URL".into(), url.to_string());
        env.insert(PROVIDER_PROTOCOL_ENV.to_string(), protocol.clone());
        if protocol == PROTOCOL_ANTHROPIC {
            env.insert("ANTHROPIC_BASE_URL".into(), url.to_string());
        } else {
            // OpenAI-compatible personal providers must not keep a leftover
            // Anthropic/Evotown base URL — Claude Ask would call skilllite.
            env.remove("ANTHROPIC_BASE_URL");
        }
    }
}

pub fn collect_overlay_env() -> HashMap<String, String> {
    let mut env = HashMap::new();
    let personal_edition =
        crate::edition::product_edition() == crate::edition::ProductEdition::Personal;
    let mut merge = |path: Option<PathBuf>| {
        let Some(path) = path.filter(|p| p.exists()) else {
            return;
        };
        if let Ok(map) = read_env_map(&path) {
            env.extend(map);
        }
    };
    merge(active_env_path().ok());
    merge(agent_profile_path());
    // Personal builds must not inherit a leftover team/Evotown agent.env — that
    // skilllite gateway was answering Ask while the saved personal provider sat unused.
    if !personal_edition {
        merge(evotown_agent_env_path());
    }
    for key in [
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_BASE_URL",
        "OPENAI_API_KEY",
        "OPENAI_BASE_URL",
        "DEEPSEEK_API_KEY",
        "DEEPSEEK_BASE_URL",
        "CODEX_HOME",
        COMPANY_API_KEY_ENV,
        EVOTOWN_API_KEY_ENV,
        GATEWAY_URL_ENV,
        EVOTOWN_URL_ENV,
        MODEL_ENV,
        PROVIDER_PROTOCOL_ENV,
        "AGENT_DOCTOR_CLAUDE_BIN",
        "AGENT_DOCTOR_CODEX_BIN",
        "AGENT_DOCTOR_HERMES_BIN",
        "AGENT_DOCTOR_OPENCLAW_BIN",
        "AGENT_DOCTOR_DSH_BIN",
    ] {
        if let Ok(v) = std::env::var(key as &str) {
            if !v.trim().is_empty() {
                env.insert((*key).to_string(), crate::profile::unquote_env_value(&v));
            }
        }
    }
    // Apply saved personal/team settings last so they win over shell leftovers.
    merge_settings_store_overlay(&mut env);
    env
}

fn strip_team_gateway_leftovers(env: &mut HashMap<String, String>) {
    env.remove(EVOTOWN_URL_ENV);
    env.remove("AGENT_DOCTOR_EVOTOWN_URL");
    if let Some(url) = env
        .get("ANTHROPIC_BASE_URL")
        .map(|v| v.to_ascii_lowercase())
    {
        if url.contains("skilllite.ai")
            || url.contains("evotown")
            || url.contains("/api/gateway/anthropic")
        {
            env.remove("ANTHROPIC_BASE_URL");
        }
    }
}

fn merge_settings_store_overlay(env: &mut HashMap<String, String>) {
    let Ok(store) = crate::store::open_settings_store() else {
        return;
    };
    let personal_edition =
        crate::edition::product_edition() == crate::edition::ProductEdition::Personal;
    // Personal builds must not inherit a team gateway. That URL was answering
    // Ask while the saved DeepSeek provider sat unused.
    if !personal_edition {
        if let Ok(team) = store.get_team_settings() {
            if let Some(url) = team
                .base_url
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
            {
                env.insert(
                    EVOTOWN_URL_ENV.to_string(),
                    url.trim_end_matches('/').to_string(),
                );
                let gateway = crate::setup::gateway_url_from_evotown_base(url);
                env.entry(GATEWAY_URL_ENV.to_string())
                    .or_insert_with(|| gateway.clone());
                env.entry("OPENAI_BASE_URL".into()).or_insert(gateway);
                let anthropic = anthropic_gateway_url_from_evotown_base(url);
                env.entry("ANTHROPIC_BASE_URL".into()).or_insert(anthropic);
            }
        }
        if let Ok(Some(key)) = store.get_overlay_api_key() {
            if !key.trim().is_empty() {
                let key = key.trim().to_string();
                env.insert(COMPANY_API_KEY_ENV.to_string(), key.clone());
                env.insert(EVOTOWN_API_KEY_ENV.to_string(), key.clone());
                env.entry("OPENAI_API_KEY".into())
                    .or_insert_with(|| key.clone());
                env.entry("ANTHROPIC_API_KEY".into()).or_insert(key);
            }
        } else if let Ok(Some(key)) = store.get_team_api_key() {
            if !key.trim().is_empty() {
                let key = key.trim().to_string();
                env.insert(COMPANY_API_KEY_ENV.to_string(), key.clone());
                env.insert(EVOTOWN_API_KEY_ENV.to_string(), key.clone());
                env.entry("OPENAI_API_KEY".into())
                    .or_insert_with(|| key.clone());
                env.entry("ANTHROPIC_API_KEY".into()).or_insert(key);
            }
        }
    }
    let stored_personal = store
        .get_active_mode()
        .ok()
        .flatten()
        .is_some_and(|mode| mode == crate::setup::MODE_PERSONAL);
    if personal_edition || stored_personal {
        if let Ok(providers) = store.list_personal_providers() {
            // DeepSeek Harness keeps using a saved DeepSeek provider while another one is active.
            let deepseek = providers
                .iter()
                .filter(|p| p.url.to_ascii_lowercase().contains("api.deepseek.com"))
                .max_by_key(|p| p.active);
            if let Some(saved) = deepseek {
                if let Ok(Some(key)) = store.get_personal_api_key(&saved.id) {
                    if !key.trim().is_empty() {
                        env.insert("DEEPSEEK_API_KEY".into(), key.trim().to_string());
                        env.insert("DEEPSEEK_BASE_URL".into(), saved.url.clone());
                    }
                }
            }
            // The purchased official quota (Token-metered) also feeds DeepSeek
            // Harness: dsh appends `/chat/completions` to `DEEPSEEK_BASE_URL`
            // and sends the key as a Bearer token, so the official row pairs
            // with it like any OpenAI client. The per-turn-billed gift channel
            // stays built-in-agent only. A user's own DeepSeek provider above
            // wins; dsh's own sign-in beats both — its credentials service is
            // authoritative over the launching environment.
            if env.get("DEEPSEEK_API_KEY").is_none() {
                let official = crate::setup::load_personal_provider(
                    crate::setup::TEAMUPS_OFFICIAL_PROVIDER_ID,
                )
                .ok()
                .flatten();
                if let Some((url, key)) = deepseek_harness_official_pair(official.as_ref()) {
                    env.insert("DEEPSEEK_API_KEY".into(), key);
                    env.insert("DEEPSEEK_BASE_URL".into(), url);
                }
            }
            let has_key = |id: &str| {
                store
                    .get_personal_api_key(id)
                    .ok()
                    .flatten()
                    .is_some_and(|k| !k.trim().is_empty())
            };
            let chosen = providers
                .iter()
                .find(|p| p.active && has_key(&p.id))
                .or_else(|| {
                    providers.iter().find(|p| {
                        p.id != crate::setup::TEAMUPS_OFFICIAL_PROVIDER_ID && has_key(&p.id)
                    })
                })
                .or_else(|| {
                    providers.iter().find(|p| {
                        p.id == crate::setup::TEAMUPS_OFFICIAL_PROVIDER_ID && has_key(&p.id)
                    })
                });
            if let Some(active) = chosen {
                install_personal_ask_env(
                    env,
                    &store,
                    &active.id,
                    &active.url,
                    &active.protocol,
                    &active.model,
                    true,
                );
            }
        }
    }
}

/// The (endpoint, key) pair the purchased official row contributes to DeepSeek
/// Harness. Both halves must be present: dsh rejects a key without a route,
/// and a bare URL would point it back at its own public API default.
fn deepseek_harness_official_pair(
    entry: Option<&crate::setup::PersonalProviderEntry>,
) -> Option<(String, String)> {
    let entry = entry?;
    let key = entry.api_key.trim();
    let url = entry.url.trim();
    if key.is_empty() || url.is_empty() {
        return None;
    }
    Some((url.to_string(), key.to_string()))
}

pub fn apply_overlay_env(cmd: &mut Command, overlay: &HashMap<String, String>) {
    for (key, value) in overlay {
        cmd.env(key, value);
    }
}

pub fn apply_claude_env(cmd: &mut Command, overlay: &HashMap<String, String>) {
    if (overlay_uses_native_account(overlay) || crate::setup::is_native_subscription("claude-code"))
        && resolve_claude_overlay(overlay).is_none()
    {
        if !overlay.contains_key("CLAUDE_CODE_ENABLE_TODO_TOOLS") {
            cmd.env("CLAUDE_CODE_ENABLE_TODO_TOOLS", "1");
        }
        for stale in CLAUDE_PROVIDER_ENV {
            cmd.env_remove(stale);
        }
        if let Some(model_id) = claude_model(overlay) {
            cmd.env("ANTHROPIC_MODEL", model_id);
        }
        return;
    }
    // Claude Code only offers the checklist tools on some of its own models.
    // DeepSeek and other providers need this or the plan card never appears.
    if !overlay.contains_key("CLAUDE_CODE_ENABLE_TODO_TOOLS") {
        cmd.env("CLAUDE_CODE_ENABLE_TODO_TOOLS", "1");
    }
    if let Some((url, key)) = resolve_claude_overlay(overlay) {
        // A previous provider can leave these in the app's own environment.
        for stale in CLAUDE_PROVIDER_ENV {
            cmd.env_remove(stale);
        }
        for (name, value) in claude_provider_env(overlay).unwrap_or_default() {
            cmd.env(name, value);
        }
        cmd.env(COMPANY_API_KEY_ENV, &key);
        cmd.env(EVOTOWN_API_KEY_ENV, &key);
        let model = claude_model(overlay);
        if let Some(model_id) = model {
            cmd.env(MODEL_ENV, model_id);
        }
        // Keep ~/.claude/settings.json aligned — Claude CLI still reads it when env is sparse.
        let _ = crate::setup::apply_claude_code_with_model(&url, &key, model);
    }
}

/// Every variable that decides where Claude Code sends a message and with which model.
const CLAUDE_PROVIDER_ENV: &[&str] = &[
    "ANTHROPIC_BASE_URL",
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_MODEL",
    "ANTHROPIC_SMALL_FAST_MODEL",
    "ANTHROPIC_DEFAULT_SONNET_MODEL",
    "ANTHROPIC_DEFAULT_OPUS_MODEL",
    "ANTHROPIC_DEFAULT_HAIKU_MODEL",
    "CLAUDE_CODE_SUBAGENT_MODEL",
];

fn claude_model(overlay: &HashMap<String, String>) -> Option<&str> {
    overlay
        .get(MODEL_ENV)
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
}

/// The active provider for Claude Code, every slot filled. Claude prefers
/// ANTHROPIC_AUTH_TOKEN over ANTHROPIC_API_KEY, so both carry the same key.
pub fn claude_provider_env(
    overlay: &HashMap<String, String>,
) -> Option<Vec<(&'static str, String)>> {
    if (overlay_uses_native_account(overlay) || crate::setup::is_native_subscription("claude-code"))
        && resolve_claude_overlay(overlay).is_none()
    {
        return None;
    }
    let (url, key) = resolve_claude_overlay(overlay)?;
    let model = claude_model(overlay).unwrap_or_default().to_string();
    Some(
        CLAUDE_PROVIDER_ENV
            .iter()
            .map(|name| {
                let value = match *name {
                    "ANTHROPIC_BASE_URL" => url.clone(),
                    "ANTHROPIC_API_KEY" | "ANTHROPIC_AUTH_TOKEN" => key.clone(),
                    _ => model.clone(),
                };
                (*name, value)
            })
            .filter(|(_, value)| !value.is_empty())
            .collect(),
    )
}

pub fn apply_codex_env(cmd: &mut Command, overlay: &HashMap<String, String>) {
    if (overlay_uses_native_account(overlay) || crate::setup::is_native_subscription("codex"))
        && resolve_codex_overlay(overlay).is_none()
    {
        scrub_subscription_gateway_env(cmd);
        return;
    }
    if let Some((url, key, _, _)) = resolve_codex_overlay(overlay) {
        cmd.env("OPENAI_BASE_URL", url);
        cmd.env("OPENAI_API_KEY", &key);
        cmd.env(COMPANY_API_KEY_ENV, &key);
        cmd.env(EVOTOWN_API_KEY_ENV, &key);
    }
}

pub fn apply_hermes_env(cmd: &mut Command, overlay: &HashMap<String, String>) {
    let home = hermes_home_from_overlay(overlay);
    cmd.env("HERMES_HOME", &home);
    // Belt: even a profile under the installer home must not start a second
    // Python install. The home itself has to be that installer folder; see
    // `hermes_root`.
    cmd.env("HERMES_DISABLE_LAZY_INSTALLS", "1");
    if let Some((url, key, model)) = resolve_hermes_overlay(overlay) {
        cmd.env("OPENAI_BASE_URL", &url);
        cmd.env("OPENAI_API_KEY", &key);
        cmd.env(COMPANY_API_KEY_ENV, &key);
        cmd.env(EVOTOWN_API_KEY_ENV, &key);
        if let Some(model_id) = model {
            cmd.env(MODEL_ENV, &model_id);
            cmd.env("OPENAI_MODEL", &model_id);
        }
    }
}

/// Resolve `(gateway_url, api_key, model_id, protocol)` for Qoder on this turn.
///
/// Returns `None` when Qoder is actively using its signed-in Qoder subscription
/// (with no per-chat service pin) or when no custom/official provider is configured.
pub fn resolve_qoder_overlay(
    overlay: &HashMap<String, String>,
) -> Option<(String, String, String, &'static str)> {
    if overlay_uses_native_account(overlay)
        || (crate::setup::is_native_subscription("qoder")
            && resolve_hermes_overlay(overlay).is_none()
            && resolve_claude_overlay(overlay).is_none())
    {
        return None;
    }
    let protocol = overlay
        .get(PROVIDER_PROTOCOL_ENV)
        .map(String::as_str)
        .unwrap_or(crate::setup::PROTOCOL_OPENAI);
    let model_from_env = || {
        overlay
            .get(MODEL_ENV)
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };
    let resolved = if protocol.eq_ignore_ascii_case(PROTOCOL_ANTHROPIC) {
        resolve_claude_overlay(overlay)
            .map(|(url, key)| (url, key, model_from_env(), PROTOCOL_ANTHROPIC))
            .or_else(|| {
                resolve_hermes_overlay(overlay)
                    .map(|(url, key, model)| (url, key, model, crate::setup::PROTOCOL_OPENAI))
            })
    } else {
        resolve_hermes_overlay(overlay)
            .map(|(url, key, model)| (url, key, model, crate::setup::PROTOCOL_OPENAI))
            .or_else(|| {
                resolve_claude_overlay(overlay)
                    .map(|(url, key)| (url, key, model_from_env(), PROTOCOL_ANTHROPIC))
            })
    };
    resolved.map(|(url, key, model, proto)| {
        let chosen = model
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .unwrap_or("deepseek-v4.1-flash")
            .to_string();
        (url, key, chosen, proto)
    })
}

pub fn apply_qoder_env(cmd: &mut Command, overlay: &HashMap<String, String>) {
    let Some((url, key, chosen, proto)) = resolve_qoder_overlay(overlay) else {
        scrub_subscription_gateway_env(cmd);
        let _ = crate::setup::merge::clear_qoder_provider_override_in_dir(
            &crate::adapters::qoder_config_dir(),
        );
        return;
    };
    cmd.env("QODER_MODEL", crate::setup::merge::qoder_model_ref(&chosen));
    let _ = crate::setup::merge::apply_qoder_with_model(&url, &key, proto, Some(&chosen));
}

/// Cursor CLI auth: a Cursor account login, or `CURSOR_API_KEY` / `--api-key`.
/// OpenAI-compatible personal providers are not accepted by `agent`.
pub fn resolve_cursor_api_key(overlay: &HashMap<String, String>) -> Option<String> {
    for key in ["CURSOR_API_KEY", "CURSOR_AUTH_TOKEN"] {
        if let Some(value) = overlay
            .get(key)
            .map(String::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            return Some(value.to_string());
        }
        if let Ok(value) = std::env::var(key) {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

pub fn apply_cursor_env(cmd: &mut Command, overlay: &HashMap<String, String>) {
    // Never forward TeamUps / DeepSeek gateway env into Cursor — those keys are
    // not Cursor credentials and would only produce confusing auth errors.
    scrub_subscription_gateway_env(cmd);
    if crate::setup::is_native_subscription("cursor") {
        return;
    }
    // Prefer the env form so it works whether this runs before or after `acp`.
    if let Some(key) = resolve_cursor_api_key(overlay) {
        cmd.env("CURSOR_API_KEY", key);
    }
}

pub fn apply_workbuddy_env(cmd: &mut Command, overlay: &HashMap<String, String>) {
    if overlay_uses_native_account(overlay)
        || (crate::setup::is_native_subscription("workbuddy")
            && resolve_hermes_overlay(overlay).is_none())
    {
        scrub_subscription_gateway_env(cmd);
        let _ = crate::setup::merge::clear_workbuddy_provider_override_in_dir(
            &crate::adapters::util::home_join(".codebuddy"),
        );
        return;
    }
    if let Some((url, key, chosen)) = resolve_workbuddy_overlay(overlay) {
        cmd.env("CODEBUDDY_API_KEY", &key);
        cmd.env("CODEBUDDY_BASE_URL", &url);
        cmd.env("CODEBUDDY_MODEL", &chosen);
        cmd.env("CODEBUDDY_SKIP_BUILTIN_MARKETPLACE", "1");
        let _ = crate::setup::merge::apply_workbuddy_with_model(&url, &key, Some(&chosen));
    }
}

/// `(gateway_url, api_key, model_id)` of the saved service WorkBuddy uses.
/// `None` when it runs on its own account.
pub fn resolve_workbuddy_overlay(
    overlay: &HashMap<String, String>,
) -> Option<(String, String, String)> {
    if overlay_uses_native_account(overlay) {
        return None;
    }
    let (url, key, model) = resolve_hermes_overlay(overlay)?;
    let protocol = overlay
        .get(PROVIDER_PROTOCOL_ENV)
        .map(String::as_str)
        .unwrap_or(crate::setup::PROTOCOL_OPENAI);
    // Pure Anthropic-only gateways without a known OpenAI twin cannot feed
    // CodeBuddy's OpenAI custom-model client.
    if protocol.eq_ignore_ascii_case(PROTOCOL_ANTHROPIC)
        && crate::setup::merge::hermes_chat_base_url(&url) == url.trim().trim_end_matches('/')
    {
        return None;
    }
    let chosen = model
        .map(|id| id.trim().to_string())
        .filter(|id| !id.is_empty())
        .unwrap_or_else(|| "deepseek-v4.1-flash".into());
    Some((url, key, chosen))
}

pub fn apply_deepseek_harness_env(cmd: &mut Command, overlay: &HashMap<String, String>) {
    if overlay_uses_native_account(overlay) {
        cmd.env_remove("DEEPSEEK_API_KEY");
        cmd.env_remove("DEEPSEEK_BASE_URL");
    }
    let (url, key) = resolve_deepseek_harness_overlay(overlay);
    if let Some(key) = key {
        cmd.env("DEEPSEEK_API_KEY", key);
    }
    if let Some(url) = &url {
        cmd.env("DEEPSEEK_BASE_URL", url);
    }
    // The chat's chosen model reaches dsh through its cordis patch layer:
    // dsh has no model environment variable and the ACP wire carries no
    // model field, but it re-reads the patch per request. A foreign vendor
    // id left on the chat must not land there — the patch keeps the model
    // the user last chose, and coerce_gateway_model fitting the id to the
    // endpoint is exactly the check.
    let model = overlay
        .get(MODEL_ENV)
        .map(|value| value.trim())
        .filter(|value| !value.is_empty());
    if let Some(model) = model {
        let endpoint = url.as_deref().unwrap_or(DEEPSEEK_OFFICIAL_BASE_URL);
        if crate::setup::coerce_gateway_model(endpoint, model).is_none() {
            let adapter = crate::adapters::DeepSeekHarnessAdapter;
            let _ = adapter.ensure_model_patch(model);
        }
    }
}

pub fn resolve_deepseek_harness_overlay(
    overlay: &HashMap<String, String>,
) -> (Option<String>, Option<String>) {
    let direct_key = overlay
        .get("DEEPSEEK_API_KEY")
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let direct_url = overlay
        .get("DEEPSEEK_BASE_URL")
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    // DeepSeek Harness only talks to DeepSeek-endpoints. A DeepSeek key must
    // never be paired with another provider's address, or the other way round:
    // the direct pair arrives already matched (a saved DeepSeek provider, or
    // the official row that merge pairs with its own license), and the hermes
    // fallback adopts a URL only when it is api.deepseek.com itself.
    if direct_key.is_some() {
        return (direct_url, direct_key);
    }
    match resolve_hermes_overlay(overlay) {
        Some((url, key, _)) if url.to_ascii_lowercase().contains("api.deepseek.com") => {
            (Some(url), Some(key))
        }
        _ => (None, None),
    }
}

pub fn prepare_codex_home(overlay: &mut HashMap<String, String>, cwd: &Path) -> Result<()> {
    // A pinned provider can use a model id that does not start with deepseek/glm.
    // The overlay already carries that service's address and key; login must not
    // rewrite the Codex files out from under it.
    let saved_service = codex_turn_keeps_saved_service(overlay);
    if (overlay_uses_native_account(overlay) || crate::setup::is_native_subscription("codex"))
        && !saved_service
    {
        // Login writes ~/.codex/auth.json. A project home keeps the copy it was
        // seeded with, so a later sign-in never reaches the chat until we replace it.
        let home = overlay.get("CODEX_HOME").map(PathBuf::from);
        crate::setup::publish_codex_subscription_auth(home.as_deref());
        // A missing model list must not cancel the turn or fall back to clearing auth.json.
        let paths = crate::setup::merge::codex_subscription_config_paths(home.as_deref(), cwd);
        if let Ok(list) = crate::setup::ensure_account_models("codex") {
            let chosen = list.choose(overlay.get(MODEL_ENV).map(String::as_str));
            match &chosen {
                Some(id) => {
                    overlay.insert(MODEL_ENV.to_string(), id.clone());
                }
                None => {
                    overlay.remove(MODEL_ENV);
                }
            }
            // Project config wins over `-c`. Every file this turn can load is
            // rewritten to a model this account listed.
            let _ = crate::setup::merge::align_codex_subscription_configs(
                &paths,
                chosen.as_deref(),
                &list.models,
            );
        } else {
            let _ = crate::setup::merge::align_codex_subscription_configs(&paths, None, &[]);
        }
        return Ok(());
    }
    let home = overlay
        .get("CODEX_HOME")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    if let Some(ref home) = home {
        let workspace = overlay.get("AGENT_DOCTOR_WORKSPACE").map(|s| s.as_str());
        let explicit_root = overlay.get("AGENT_DOCTOR_PROJECT_ROOT").map(Path::new);
        let project = crate::session_launch::resolve_session_cwd(explicit_root, workspace);
        let _ = crate::workspace::backends::bind_codex_for_project(home, Some(&project));
    }
    let _ = clear_codex_placeholder_auth_in(home.as_deref());
    if let Some((url, key, model, slot)) = resolve_codex_overlay(overlay) {
        let _ = clear_codex_chatgpt_auth_in(home.as_deref());
        let _ =
            apply_codex_slot_for_home(&url, &key, model.as_deref(), Some(&slot), home.as_deref());
    }
    let global = crate::adapters::util::home_join(".codex");
    let _ = crate::setup::merge::drop_unreachable_codex_mcp_servers(&global.join("config.toml"));
    if let Some(ref home) = home {
        // Existing installs may still have provider keys in ~/.codex from older
        // wiring. Strip them when Ask uses an isolated CODEX_HOME so newer Codex
        // does not warn on every app-server turn.
        if !crate::workspace::path::paths_equal(home, &global) {
            let _ =
                crate::setup::strip_codex_project_denied_provider_keys(&global.join("config.toml"));
            let _ =
                crate::setup::merge::drop_unreachable_codex_mcp_servers(&home.join("config.toml"));
        }
    }
    Ok(())
}

/// Ensure the active Hermes profile (`HERMES_HOME`) has a usable model pointer + API key.
///
/// Workspace isolation points Hermes at `~/.hermes/profiles/<workspace>` which often only
/// has `terminal.cwd`. Without `model.provider`/`base_url`, Hermes falls back to OpenRouter
/// and fails with HTTP 401 when `OPENROUTER_API_KEY` is missing.
pub fn prepare_hermes_home(overlay: &HashMap<String, String>) {
    let Some((url, key, model)) = resolve_hermes_overlay(overlay) else {
        return;
    };
    let home = hermes_home_from_overlay(overlay);
    let _ = ensure_hermes_model_config(&home, &url, model.as_deref());
    let _ = upsert_dotenv_key(&home.join(".env"), "OPENAI_API_KEY", &key);
}

pub fn hermes_home_from_overlay(overlay: &HashMap<String, String>) -> PathBuf {
    overlay
        .get("HERMES_HOME")
        .map(|v| v.trim())
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::adapters::util::home_join(".hermes"))
}

/// (base_url, api_key, model)
pub fn resolve_hermes_overlay(
    env: &HashMap<String, String>,
) -> Option<(String, String, Option<String>)> {
    let url = env
        .get("OPENAI_BASE_URL")
        .or_else(|| env.get(GATEWAY_URL_ENV))
        .or_else(|| env.get(EVOTOWN_URL_ENV))
        .map(|v| v.trim())
        .filter(|v| !v.is_empty())?
        .to_string();
    let key = [
        "OPENAI_API_KEY",
        COMPANY_API_KEY_ENV,
        EVOTOWN_API_KEY_ENV,
        "ANTHROPIC_API_KEY",
    ]
    .into_iter()
    .find_map(|k| {
        env.get(k)
            .map(|v| v.trim())
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    })?;
    let model = env
        .get(MODEL_ENV)
        .or_else(|| env.get("OPENAI_MODEL"))
        .map(|v| v.trim())
        .filter(|v| !v.is_empty())
        .map(str::to_string);
    Some((url, key, model))
}

fn ensure_hermes_model_config(home: &Path, gateway_url: &str, model: Option<&str>) -> Result<()> {
    use serde_yaml::{Mapping, Value as YamlValue};
    let path = home.join("config.yaml");
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    let mut root: YamlValue = if path.exists() {
        let raw =
            std::fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
        serde_yaml::from_str(&raw).unwrap_or_else(|_| YamlValue::Mapping(Mapping::new()))
    } else {
        YamlValue::Mapping(Mapping::new())
    };
    let root_map = root
        .as_mapping_mut()
        .context("Hermes config root must be a mapping")?;
    let model_section = root_map
        .entry(YamlValue::from("model"))
        .or_insert_with(|| YamlValue::Mapping(Mapping::new()));
    let model_map = model_section
        .as_mapping_mut()
        .context("Hermes model section must be a mapping")?;
    let requested = model.map(str::trim).filter(|m| !m.is_empty());
    let existing_model = model_map
        .get(YamlValue::from("default"))
        .and_then(YamlValue::as_str)
        .unwrap_or("")
        .to_string();
    let chosen = requested.unwrap_or(existing_model.as_str());
    let pin_chat = chosen.is_empty() || !crate::setup::merge::model_is_claude(chosen);
    let gateway_url = if pin_chat {
        crate::setup::merge::hermes_chat_base_url(gateway_url)
    } else {
        gateway_url.trim().trim_end_matches('/').to_string()
    };
    model_map.insert(YamlValue::from("provider"), YamlValue::from("custom"));
    model_map.insert(
        YamlValue::from("base_url"),
        YamlValue::from(gateway_url.as_str()),
    );
    // A key written here beats OPENAI_API_KEY in .env, so an old one would stay in use.
    model_map.remove(YamlValue::from("api_key"));
    let model_id = (!chosen.is_empty()).then(|| {
        if pin_chat {
            crate::setup::merge::restore_hyphenated_vendor_model(chosen)
        } else {
            chosen.to_string()
        }
    });
    if let Some(model_id) = &model_id {
        model_map.insert(
            YamlValue::from("default"),
            YamlValue::from(model_id.as_str()),
        );
    }
    if pin_chat {
        model_map.insert(
            YamlValue::from("api_mode"),
            YamlValue::from("chat_completions"),
        );
    } else {
        model_map.remove(YamlValue::from("api_mode"));
    }
    // Keep auxiliary helpers on the same gateway so Hermes does not fall back to OpenRouter.
    let aux = root_map
        .entry(YamlValue::from("auxiliary"))
        .or_insert_with(|| YamlValue::Mapping(Mapping::new()));
    if let Some(aux_map) = aux.as_mapping_mut() {
        for section in ["title_generation", "compression"] {
            let entry = aux_map
                .entry(YamlValue::from(section))
                .or_insert_with(|| YamlValue::Mapping(Mapping::new()));
            if let Some(map) = entry.as_mapping_mut() {
                map.insert(YamlValue::from("provider"), YamlValue::from("custom"));
                map.insert(
                    YamlValue::from("base_url"),
                    YamlValue::from(gateway_url.as_str()),
                );
                map.remove(YamlValue::from("api_key"));
                // The previous provider's model id is unknown to this gateway.
                if let Some(model_id) = &model_id {
                    map.insert(YamlValue::from("model"), YamlValue::from(model_id.as_str()));
                }
            }
        }
    }
    std::fs::write(&path, serde_yaml::to_string(&root)?)
        .with_context(|| format!("write {}", path.display()))?;
    Ok(())
}

fn upsert_dotenv_key(path: &Path, key: &str, value: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    let mut lines: Vec<String> = if path.exists() {
        std::fs::read_to_string(path)?
            .lines()
            .map(str::to_string)
            .collect()
    } else {
        Vec::new()
    };
    let mut replaced = false;
    for line in &mut lines {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((name, _)) = trimmed.split_once('=') {
            if name.trim() == key {
                *line = format!("{key}={value}");
                replaced = true;
                break;
            }
        }
    }
    if !replaced {
        lines.push(format!("{key}={value}"));
    }
    std::fs::write(path, format!("{}\n", lines.join("\n")))
        .with_context(|| format!("write {}", path.display()))?;
    Ok(())
}

pub fn resolve_claude_overlay(env: &HashMap<String, String>) -> Option<(String, String)> {
    let api_key = [
        "ANTHROPIC_API_KEY",
        COMPANY_API_KEY_ENV,
        EVOTOWN_API_KEY_ENV,
        "OPENAI_API_KEY",
    ]
    .into_iter()
    .find_map(|key| {
        env.get(key)
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    })?;

    let protocol = env
        .get(PROVIDER_PROTOCOL_ENV)
        .map(|value| normalize_protocol(value));
    let personal = env
        .get(PROVIDER_KIND_ENV)
        .map(|value| value.trim())
        .is_some_and(|value| value.eq_ignore_ascii_case(PROVIDER_KIND_PERSONAL));

    let gateway = env
        .get(GATEWAY_URL_ENV)
        .or_else(|| env.get("OPENAI_BASE_URL"))
        .or_else(|| env.get("ANTHROPIC_BASE_URL"))
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .map(str::to_string);

    // Personal providers: never fall back to Evotown/skilllite leftovers.
    if personal {
        if protocol.as_deref() == Some(PROTOCOL_ANTHROPIC) {
            if let Some(url) = gateway {
                return Some((url, api_key));
            }
            return None;
        }
        if let Some(url) = gateway
            .as_deref()
            .and_then(anthropic_gateway_for_provider_url)
        {
            return Some((url, api_key));
        }
        return None;
    }

    if let Some(url) = env
        .get("ANTHROPIC_BASE_URL")
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
    {
        return Some((url.to_string(), api_key));
    }

    if protocol.as_deref() == Some(PROTOCOL_ANTHROPIC) {
        if let Some(url) = gateway {
            return Some((url, api_key));
        }
    }

    if let Some(url) = gateway
        .as_deref()
        .and_then(anthropic_gateway_for_provider_url)
    {
        return Some((url, api_key));
    }

    let evotown = env
        .get("AGENT_DOCTOR_EVOTOWN_URL")
        .or_else(|| env.get(EVOTOWN_URL_ENV))
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())?;
    Some((anthropic_gateway_url_from_evotown_base(evotown), api_key))
}

/// (base_url, api_key, model, slot)
pub fn resolve_codex_overlay(
    env: &HashMap<String, String>,
) -> Option<(String, String, Option<String>, String)> {
    let url = env
        .get("OPENAI_BASE_URL")
        .or_else(|| env.get(GATEWAY_URL_ENV))
        .map(|v| v.trim())
        .filter(|v| !v.is_empty())?
        .to_string();
    let key = [
        "OPENAI_API_KEY",
        COMPANY_API_KEY_ENV,
        EVOTOWN_API_KEY_ENV,
        "ANTHROPIC_API_KEY",
    ]
    .into_iter()
    .find_map(|k| {
        env.get(k)
            .map(|v| v.trim())
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    })?;
    let model = env
        .get(MODEL_ENV)
        .or_else(|| env.get("OPENAI_MODEL"))
        .map(|v| v.trim())
        .filter(|v| !v.is_empty())
        .map(str::to_string);
    let slot = env
        .get("AGENT_DOCTOR_PROVIDER_KIND")
        .map(|v| v.trim())
        .filter(|v| !v.is_empty())
        .map(|v| {
            if v.eq_ignore_ascii_case("personal") {
                "personal".to_string()
            } else {
                "company".to_string()
            }
        })
        .unwrap_or_else(|| "company".to_string());
    let url = crate::setup::merge::codex_responses_gateway_url(&url);
    Some((url, key, model, slot))
}

pub fn toml_string(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Gateway addresses and keys that would send a subscribed Codex or Claude Code
/// turn to the saved service instead of the account.
const SUBSCRIPTION_GATEWAY_ENV: &[&str] = &[
    "OPENAI_BASE_URL",
    "OPENAI_API_KEY",
    GATEWAY_URL_ENV,
    COMPANY_API_KEY_ENV,
    EVOTOWN_URL_ENV,
    EVOTOWN_API_KEY_ENV,
    "ANTHROPIC_BASE_URL",
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "CODEBUDDY_API_KEY",
    "CODEBUDDY_BASE_URL",
    "CODEBUDDY_MODEL",
    "QODER_MODEL",
];

pub fn scrub_subscription_gateway_env(cmd: &mut Command) {
    for key in SUBSCRIPTION_GATEWAY_ENV {
        cmd.env_remove(key);
    }
}

/// ChatGPT login: pass only the chosen model. A provider table would send the
/// turn to the saved service.
pub fn codex_subscription_model_args(model: Option<&str>) -> Vec<String> {
    let Some(model_id) = subscription_model_for("codex", model) else {
        return Vec::new();
    };
    // No saved list yet: do not pass an id the account has not confirmed.
    if crate::setup::load_account_models("codex").is_none() {
        return Vec::new();
    }
    vec![
        "-c".to_string(),
        format!("model={}", toml_string(&model_id)),
    ]
}

/// `-c` overrides shared by Codex exec / app-server for company/personal gateway.
pub fn codex_provider_config_args(
    launch: Option<&(String, String, Option<String>, String)>,
) -> Vec<String> {
    let mut argv = Vec::new();
    let Some((url, _, model, slot)) = launch else {
        return argv;
    };
    let mut set = |key: &str, value: String| {
        argv.push("-c".to_string());
        argv.push(format!("{key}={value}"));
    };
    let prefix = format!("model_providers.{slot}");
    set(
        &format!("{prefix}.name"),
        toml_string(if slot == "company" {
            "Company"
        } else {
            "Personal"
        }),
    );
    set(&format!("{prefix}.base_url"), toml_string(url));
    set(&format!("{prefix}.env_key"), toml_string("OPENAI_API_KEY"));
    set(&format!("{prefix}.wire_api"), toml_string("responses"));
    set(
        &format!("{prefix}.requires_openai_auth"),
        "false".to_string(),
    );
    set(
        &format!("{prefix}.supports_websockets"),
        "false".to_string(),
    );
    set(&format!("{prefix}.request_max_retries"), "6".to_string());
    set(&format!("{prefix}.stream_max_retries"), "6".to_string());
    set("openai_base_url", toml_string(url));
    set("model_provider", toml_string(slot));
    if let Some(model_id) = model.as_deref().map(str::trim).filter(|m| !m.is_empty()) {
        set("model", toml_string(model_id));
    }
    argv
}

pub fn format_command_display(cmd: &Command) -> String {
    let program = cmd.get_program().to_string_lossy();
    let args: Vec<String> = cmd
        .get_args()
        .map(|a| {
            let s = a.to_string_lossy();
            if s.contains(' ') || s.contains('"') {
                format!("\"{}\"", s.replace('"', "\\\""))
            } else {
                s.into_owned()
            }
        })
        .collect();
    if args.is_empty() {
        program.into_owned()
    } else {
        format!("{program} {}", args.join(" "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn subscription_keeps_the_account_model_and_drops_a_saved_service_id() {
        let codex = crate::setup::AccountModelList {
            models: vec!["gpt-5.6-sol".into(), "gpt-5.5".into()],
            default_model: Some("gpt-5.6-sol".into()),
            ..Default::default()
        };
        assert_eq!(codex.choose(Some("gpt-5.5")).as_deref(), Some("gpt-5.5"));
        assert_eq!(
            codex.choose(Some("glm-5.3")).as_deref(),
            Some("gpt-5.6-sol")
        );
        assert_eq!(
            codex.choose(Some("zhipu/glm-5.3")).as_deref(),
            Some("gpt-5.6-sol")
        );
        let claude = crate::setup::AccountModelList {
            models: vec!["claude-sonnet-5".into(), "claude-opus-5".into()],
            default_model: Some("claude-sonnet-5".into()),
            ..Default::default()
        };
        assert_eq!(
            claude.choose(Some("claude-opus-5")).as_deref(),
            Some("claude-opus-5")
        );
        assert_eq!(
            claude.choose(Some("glm-5.3")).as_deref(),
            Some("claude-sonnet-5")
        );
        assert_eq!(
            claude.choose(Some("gpt-5.6-sol")).as_deref(),
            Some("claude-sonnet-5")
        );
        assert!(codex_subscription_model_args(Some("  ")).is_empty());
        assert!(chat_uses_saved_service(Some("deepseek-flash"), None));
        assert!(chat_uses_saved_service(None, Some("provider-1")));
        assert!(!chat_uses_saved_service(Some("claude-sonnet-5"), None));
        let mut pinned = HashMap::new();
        pinned.insert(MODEL_ENV.to_string(), "my-model".to_string());
        pinned.insert(
            "OPENAI_BASE_URL".to_string(),
            "https://example.test/v1".to_string(),
        );
        pinned.insert("OPENAI_API_KEY".to_string(), "saved-key".to_string());
        assert!(codex_turn_keeps_saved_service(&pinned));
        let mut account = HashMap::new();
        account.insert(MODEL_ENV.to_string(), "gpt-5.4".to_string());
        assert!(!codex_turn_keeps_saved_service(&account));
    }

    #[test]
    fn claude_ask_enables_plan_tools_by_default() {
        let mut cmd = Command::new("claude");
        apply_claude_env(&mut cmd, &HashMap::new());
        let enabled = cmd.get_envs().any(|(key, value)| {
            key == "CLAUDE_CODE_ENABLE_TODO_TOOLS" && value.and_then(|v| v.to_str()) == Some("1")
        });
        assert!(enabled);

        let mut overlay = HashMap::new();
        overlay.insert("CLAUDE_CODE_ENABLE_TODO_TOOLS".into(), "0".into());
        let mut cmd = Command::new("claude");
        apply_claude_env(&mut cmd, &overlay);
        let overridden = cmd
            .get_envs()
            .any(|(key, _)| key == "CLAUDE_CODE_ENABLE_TODO_TOOLS");
        assert!(!overridden);
    }

    #[test]
    fn hermes_chat_uses_the_installed_copy_instead_of_rebuilding_deps() {
        let mut cmd = Command::new("hermes");
        apply_hermes_env(&mut cmd, &HashMap::new());
        let skip = cmd.get_envs().any(|(key, value)| {
            key == "HERMES_DISABLE_LAZY_INSTALLS" && value.and_then(|v| v.to_str()) == Some("1")
        });
        assert!(
            skip,
            "a profile home must not start a second Python install"
        );
    }

    #[test]
    fn resolve_claude_personal_official_maps_to_anthropic() {
        let mut env = HashMap::new();
        env.insert(PROVIDER_KIND_ENV.into(), PROVIDER_KIND_PERSONAL.into());
        env.insert(PROVIDER_PROTOCOL_ENV.into(), "openai".into());
        env.insert(
            GATEWAY_URL_ENV.into(),
            "https://teamups.vip/api/v1/official".into(),
        );
        env.insert(
            "ANTHROPIC_BASE_URL".into(),
            "https://api.deepseek.com/anthropic".into(),
        );
        env.insert("OPENAI_API_KEY".into(), "sk-test".into());

        let (url, key) = resolve_claude_overlay(&env).expect("overlay");
        assert_eq!(url, "https://teamups.vip/api/v1/official/anthropic");
        assert_eq!(key, "sk-test");
    }

    #[test]
    fn resolve_claude_personal_deepseek_openai_maps_to_anthropic() {
        let mut env = HashMap::new();
        env.insert(PROVIDER_KIND_ENV.into(), PROVIDER_KIND_PERSONAL.into());
        env.insert(PROVIDER_PROTOCOL_ENV.into(), "openai".into());
        env.insert(GATEWAY_URL_ENV.into(), "https://api.deepseek.com/v1".into());
        env.insert(
            "ANTHROPIC_BASE_URL".into(),
            "https://www.skilllite.ai/api/gateway/anthropic".into(),
        );
        env.insert("OPENAI_API_KEY".into(), "sk-test".into());

        let (url, key) = resolve_claude_overlay(&env).expect("overlay");
        assert_eq!(url, "https://api.deepseek.com/anthropic");
        assert_eq!(key, "sk-test");
    }

    #[test]
    fn resolve_claude_prefers_personal_gateway_over_skilllite_leftover() {
        let mut env = HashMap::new();
        env.insert(PROVIDER_KIND_ENV.into(), PROVIDER_KIND_PERSONAL.into());
        env.insert(PROVIDER_PROTOCOL_ENV.into(), PROTOCOL_ANTHROPIC.into());
        env.insert(
            GATEWAY_URL_ENV.into(),
            "https://api.deepseek.com/anthropic".into(),
        );
        env.insert(
            "ANTHROPIC_BASE_URL".into(),
            "https://www.skilllite.ai/api/gateway/anthropic".into(),
        );
        env.insert("ANTHROPIC_API_KEY".into(), "sk-test".into());

        let (url, key) = resolve_claude_overlay(&env).expect("overlay");
        assert_eq!(url, "https://api.deepseek.com/anthropic");
        assert_eq!(key, "sk-test");
    }

    #[test]
    fn resolve_claude_personal_does_not_fall_back_to_evotown() {
        let mut env = HashMap::new();
        env.insert(PROVIDER_KIND_ENV.into(), PROVIDER_KIND_PERSONAL.into());
        env.insert(PROVIDER_PROTOCOL_ENV.into(), "openai".into());
        env.insert(EVOTOWN_URL_ENV.into(), "https://www.skilllite.ai".into());
        env.insert("OPENAI_API_KEY".into(), "sk-test".into());

        assert!(resolve_claude_overlay(&env).is_none());
    }

    #[test]
    fn official_row_feeds_deepseek_harness_only_when_complete() {
        let entry = |url: &str, key: &str| crate::setup::PersonalProviderEntry {
            id: crate::setup::TEAMUPS_OFFICIAL_PROVIDER_ID.into(),
            name: "官方".into(),
            url: url.into(),
            api_key: key.into(),
            model: "deepseek-flash".into(),
            protocol: "openai".into(),
        };
        // A signed-in official row pairs its own endpoint with its own license.
        assert_eq!(
            deepseek_harness_official_pair(Some(&entry(
                "https://agentdoctor.cn/api/v1/official",
                "lic-1"
            ))),
            Some((
                "https://agentdoctor.cn/api/v1/official".to_string(),
                "lic-1".to_string()
            ))
        );
        // No row, or a row without a license (not signed in / not purchased):
        // nothing to inject, dsh falls back to its own sign-in.
        assert_eq!(deepseek_harness_official_pair(None), None);
        assert_eq!(
            deepseek_harness_official_pair(Some(&entry(
                "https://agentdoctor.cn/api/v1/official",
                "  "
            ))),
            None
        );
    }

    #[test]
    fn deepseek_harness_never_mixes_providers() {
        let mut env = HashMap::new();
        env.insert(
            GATEWAY_URL_ENV.to_string(),
            "https://open.bigmodel.cn/api/coding/paas/v4".to_string(),
        );
        env.insert("OPENAI_API_KEY".to_string(), "glm-key".to_string());
        assert_eq!(resolve_deepseek_harness_overlay(&env), (None, None));

        env.insert("DEEPSEEK_API_KEY".to_string(), "ds-key".to_string());
        assert_eq!(
            resolve_deepseek_harness_overlay(&env),
            (None, Some("ds-key".to_string()))
        );

        env.remove("DEEPSEEK_API_KEY");
        env.insert(
            GATEWAY_URL_ENV.to_string(),
            "https://api.deepseek.com/v1".to_string(),
        );
        assert_eq!(
            resolve_deepseek_harness_overlay(&env),
            (
                Some("https://api.deepseek.com/v1".to_string()),
                Some("glm-key".to_string())
            )
        );
    }

    #[test]
    fn strip_team_gateway_removes_skilllite_anthropic_base() {
        let mut env = HashMap::new();
        env.insert(
            "ANTHROPIC_BASE_URL".into(),
            "https://www.skilllite.ai/api/gateway/anthropic".into(),
        );
        env.insert(EVOTOWN_URL_ENV.into(), "https://www.skilllite.ai".into());
        strip_team_gateway_leftovers(&mut env);
        assert!(!env.contains_key("ANTHROPIC_BASE_URL"));
        assert!(!env.contains_key(EVOTOWN_URL_ENV));
    }

    #[test]
    fn harness_turn_pins_a_custom_model_and_skips_a_foreign_id() {
        use crate::adapters::DeepSeekHarnessAdapter;

        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = LOCK.lock().unwrap();
        let dir = tempfile::TempDir::new().unwrap();
        let previous = std::env::var_os("DSH_HOME");
        let set_home = |value: Option<std::ffi::OsString>| {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match value {
                Some(value) => unsafe { std::env::set_var("DSH_HOME", value) },
                None => unsafe { std::env::remove_var("DSH_HOME") },
            }))
            .unwrap();
        };
        set_home(Some(dir.path().into()));
        let patch = crate::adapters::DeepSeekHarnessAdapter::cordis_patch_path();

        let mut overlay = HashMap::new();
        overlay.insert(MODEL_ENV.to_string(), "my-deepseek-model".to_string());
        overlay.insert("DEEPSEEK_API_KEY".to_string(), "ds-key".to_string());
        let mut cmd = Command::new("dsh");
        apply_deepseek_harness_env(&mut cmd, &overlay);
        assert_eq!(
            cmd.get_envs()
                .find(|(key, _)| *key == "DEEPSEEK_API_KEY")
                .and_then(|(_, value)| value)
                .and_then(std::ffi::OsStr::to_str),
            Some("ds-key")
        );
        assert_eq!(
            DeepSeekHarnessAdapter::patched_model(&patch)
                .unwrap()
                .as_deref(),
            Some("my-deepseek-model"),
            "a custom id reaches dsh's patch layer"
        );

        overlay.insert(MODEL_ENV.to_string(), "glm-5.3".to_string());
        let mut cmd = Command::new("dsh");
        apply_deepseek_harness_env(&mut cmd, &overlay);
        assert_eq!(
            DeepSeekHarnessAdapter::patched_model(&patch)
                .unwrap()
                .as_deref(),
            Some("my-deepseek-model"),
            "a foreign vendor id left on the chat must not be written down"
        );

        overlay.remove(MODEL_ENV);
        let mut cmd = Command::new("dsh");
        apply_deepseek_harness_env(&mut cmd, &overlay);
        assert_eq!(
            DeepSeekHarnessAdapter::patched_model(&patch)
                .unwrap()
                .as_deref(),
            Some("my-deepseek-model"),
            "a turn without a model choice leaves the pin alone"
        );

        set_home(previous);
    }

    #[test]
    fn dual_protocol_provider_saved_under_either_protocol_serves_claude_and_codex() {
        for (saved_url, saved_proto) in [
            ("https://api.deepseek.com/v1", "openai"),
            ("https://api.deepseek.com/anthropic", "anthropic"),
        ] {
            let mut env = HashMap::new();
            env.insert(PROVIDER_KIND_ENV.into(), PROVIDER_KIND_PERSONAL.into());
            env.insert("OPENAI_API_KEY".into(), "sk-ds".into());
            env.insert("ANTHROPIC_API_KEY".into(), "sk-ds".into());
            apply_personal_gateway_urls(&mut env, saved_url, saved_proto);

            let (claude_url, claude_key) = resolve_claude_overlay(&env).expect("claude overlay");
            assert_eq!(claude_url, "https://api.deepseek.com/anthropic");
            assert_eq!(claude_key, "sk-ds");

            let (codex_url, codex_key, _, _) = resolve_codex_overlay(&env).expect("codex overlay");
            assert_eq!(codex_url, "https://api.deepseek.com/v1");
            assert_eq!(codex_key, "sk-ds");
        }
    }
}
