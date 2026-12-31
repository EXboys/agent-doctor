//! Which saved provider feeds DeepSeek Harness (`DEEPSEEK_API_KEY` + `DEEPSEEK_BASE_URL`).
//!
//! The provider the user activated wins. A saved `api.deepseek.com` provider that
//! is *not* active is only a fallback, so switching to the official gateway is
//! never silently overridden by an older DeepSeek key.

use std::collections::HashMap;
use std::process::Command;

use crate::adapters::DEEPSEEK_OFFICIAL_BASE_URL;
use crate::setup::MODEL_ENV;

use crate::setup::{normalize_protocol, PROTOCOL_ANTHROPIC, TEAMUPS_OFFICIAL_PROVIDER_ID};

/// One saved personal provider, reduced to what routing needs.
pub(crate) struct HarnessRouteCandidate<'a> {
    pub id: &'a str,
    pub url: &'a str,
    pub active: bool,
    pub key: Option<String>,
}

fn keyed(candidate: &HarnessRouteCandidate<'_>) -> Option<String> {
    candidate
        .key
        .as_deref()
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .map(str::to_string)
}

fn is_deepseek_url(url: &str) -> bool {
    url.to_ascii_lowercase().contains("api.deepseek.com")
}

/// dsh speaks the OpenAI protocol, so a dual-protocol address saved under its
/// Anthropic spelling (`…/anthropic`) is mapped to its OpenAI endpoint.
fn harness_url(url: &str) -> String {
    crate::setup::openai_gateway_for_provider_url(url).0
}

/// Pick `(base_url, api_key)` for DeepSeek Harness:
/// 1. the active provider, when it is the official gateway or `api.deepseek.com`;
/// 2. otherwise a saved `api.deepseek.com` provider with a key;
/// 3. otherwise the official gateway, when it is signed in.
pub(crate) fn select_deepseek_harness_route(
    providers: &[HarnessRouteCandidate<'_>],
    official: Option<(String, String)>,
) -> Option<(String, String)> {
    if let Some(active) = providers.iter().find(|p| p.active) {
        if active.id == TEAMUPS_OFFICIAL_PROVIDER_ID {
            if official.is_some() {
                return official;
            }
        } else if is_deepseek_url(active.url) {
            if let Some(key) = keyed(active) {
                return Some((harness_url(active.url), key));
            }
        }
    }
    let saved = providers
        .iter()
        .filter(|p| p.id != TEAMUPS_OFFICIAL_PROVIDER_ID && is_deepseek_url(p.url))
        .filter(|p| keyed(p).is_some())
        .max_by_key(|p| p.active);
    if let Some(saved) = saved {
        return keyed(saved).map(|key| (harness_url(saved.url), key));
    }
    official
}

/// The pair an explicitly chosen per-turn provider gives DeepSeek Harness.
/// `None` for an Anthropic-only endpoint, which dsh cannot call.
pub(crate) fn explicit_deepseek_harness_pair(
    url: &str,
    protocol: &str,
    key: &str,
) -> Option<(String, String)> {
    let key = key.trim();
    if key.is_empty() || url.trim().is_empty() {
        return None;
    }
    let (openai_url, dual) = crate::setup::openai_gateway_for_provider_url(url);
    if !dual && normalize_protocol(protocol) == PROTOCOL_ANTHROPIC {
        return None;
    }
    Some((openai_url, key.to_string()))
}

/// Point `DEEPSEEK_API_KEY` / `DEEPSEEK_BASE_URL` at an explicitly chosen provider.
pub(crate) fn route_explicit_provider_to_deepseek_harness(
    env: &mut HashMap<String, String>,
    url: &str,
    protocol: &str,
    key: &str,
) {
    if let Some((url, key)) = explicit_deepseek_harness_pair(url, protocol, key) {
        env.insert("DEEPSEEK_API_KEY".into(), key);
        env.insert("DEEPSEEK_BASE_URL".into(), url);
    }
}

/// The (endpoint, key) pair the purchased official row contributes to DeepSeek
/// Harness. Both halves must be present: dsh rejects a key without a route,
/// and a bare URL would point it back at its own public API default.
pub(crate) fn deepseek_harness_official_pair(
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

/// Prepare a dsh launch, adding `--patch <overlay>` when this turn pins a
/// model. Keep the returned guard alive until the child has booted; dropping
/// it deletes the overlay.
pub fn apply_deepseek_harness_env(
    cmd: &mut Command,
    overlay: &HashMap<String, String>,
) -> crate::adapters::DeepSeekHarnessRunPatch {
    if crate::session_env::overlay_uses_native_account(overlay) {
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
    // Pin an explicit model when it fits the target endpoint (or any model on
    // a custom relay) through a private `--patch` overlay; otherwise dsh
    // falls back to its own default. Stale pins older versions left in the
    // shared home patch are cleared, never rewritten.
    let model = overlay
        .get(MODEL_ENV)
        .map(|value| value.trim())
        .filter(|value| !value.is_empty() && !value.eq_ignore_ascii_case("auto"));
    let endpoint = url.as_deref().unwrap_or(DEEPSEEK_OFFICIAL_BASE_URL);
    let pinned = model.filter(|m| crate::setup::coerce_gateway_model(endpoint, m).is_none());
    let home = crate::adapters::DeepSeekHarnessAdapter::cordis_patch_path();
    let run = crate::adapters::deepseek_harness_run_patch::prepare_run_patch(&home, pinned)
        .unwrap_or_default();
    if let Some(path) = run.path() {
        cmd.arg("--patch").arg(path);
    }
    run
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
    match crate::session_env::resolve_hermes_overlay(overlay) {
        Some((url, key, _)) if url.to_ascii_lowercase().contains("api.deepseek.com") => {
            (Some(url), Some(key))
        }
        _ => (None, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate<'a>(
        id: &'a str,
        url: &'a str,
        active: bool,
        key: &str,
    ) -> HarnessRouteCandidate<'a> {
        HarnessRouteCandidate {
            id,
            url,
            active,
            key: Some(key.to_string()),
        }
    }

    fn official() -> Option<(String, String)> {
        Some((
            "https://agentdoctor.cn/api/v1/official".to_string(),
            "lic-official".to_string(),
        ))
    }

    #[test]
    fn active_official_beats_an_inactive_saved_deepseek_provider() {
        let providers = [
            candidate("b", "https://api.deepseek.com/v1", false, "ds-key"),
            candidate(
                TEAMUPS_OFFICIAL_PROVIDER_ID,
                "https://agentdoctor.cn/api/v1/official",
                true,
                "lic-official",
            ),
        ];
        assert_eq!(
            select_deepseek_harness_route(&providers, official()),
            official()
        );
    }

    #[test]
    fn active_deepseek_beats_an_inactive_official_gateway() {
        let providers = [
            candidate("b", "https://api.deepseek.com/anthropic", true, "ds-key"),
            candidate(
                TEAMUPS_OFFICIAL_PROVIDER_ID,
                "https://agentdoctor.cn/api/v1/official",
                false,
                "lic-official",
            ),
        ];
        assert_eq!(
            select_deepseek_harness_route(&providers, official()),
            Some((
                "https://api.deepseek.com/v1".to_string(),
                "ds-key".to_string()
            ))
        );
    }

    #[test]
    fn active_other_vendor_falls_back_to_saved_deepseek_then_official() {
        let with_deepseek = [
            candidate("m", "https://api.minimax.cn/v1", true, "mm-key"),
            candidate("b", "https://api.deepseek.com/v1", false, "ds-key"),
        ];
        assert_eq!(
            select_deepseek_harness_route(&with_deepseek, official()),
            Some((
                "https://api.deepseek.com/v1".to_string(),
                "ds-key".to_string()
            ))
        );
        let without_deepseek = [candidate("m", "https://api.minimax.cn/v1", true, "mm-key")];
        assert_eq!(
            select_deepseek_harness_route(&without_deepseek, official()),
            official()
        );
        let keyless_deepseek = [
            candidate("m", "https://api.minimax.cn/v1", true, "mm-key"),
            candidate("b", "https://api.deepseek.com/v1", false, "  "),
        ];
        assert_eq!(
            select_deepseek_harness_route(&keyless_deepseek, official()),
            official()
        );
        assert_eq!(select_deepseek_harness_route(&keyless_deepseek, None), None);
    }

    #[test]
    fn explicit_turn_provider_routes_openai_compatible_endpoints_only() {
        let mut env = HashMap::new();
        env.insert("DEEPSEEK_API_KEY".into(), "old".into());
        env.insert(
            "DEEPSEEK_BASE_URL".into(),
            "https://api.deepseek.com/v1".into(),
        );
        route_explicit_provider_to_deepseek_harness(
            &mut env,
            "https://agentdoctor.cn/api/v1/official",
            "openai",
            "lic-official",
        );
        assert_eq!(
            env.get("DEEPSEEK_API_KEY").map(String::as_str),
            Some("lic-official")
        );
        assert_eq!(
            env.get("DEEPSEEK_BASE_URL").map(String::as_str),
            Some("https://agentdoctor.cn/api/v1/official")
        );

        route_explicit_provider_to_deepseek_harness(
            &mut env,
            "https://api.deepseek.com/anthropic",
            "anthropic",
            "ds-key",
        );
        assert_eq!(
            env.get("DEEPSEEK_BASE_URL").map(String::as_str),
            Some("https://api.deepseek.com/v1")
        );

        route_explicit_provider_to_deepseek_harness(
            &mut env,
            "https://relay.example/v1",
            "openai",
            "relay",
        );
        assert_eq!(
            env.get("DEEPSEEK_BASE_URL").map(String::as_str),
            Some("https://relay.example/v1")
        );

        // Anthropic-only endpoint, or no key: the existing pair stays.
        route_explicit_provider_to_deepseek_harness(
            &mut env,
            "https://api.anthropic.com",
            "anthropic",
            "ak",
        );
        route_explicit_provider_to_deepseek_harness(
            &mut env,
            "https://api.deepseek.com/v1",
            "openai",
            " ",
        );
        assert_eq!(
            env.get("DEEPSEEK_API_KEY").map(String::as_str),
            Some("relay")
        );
        assert_eq!(
            env.get("DEEPSEEK_BASE_URL").map(String::as_str),
            Some("https://relay.example/v1")
        );
    }
}
