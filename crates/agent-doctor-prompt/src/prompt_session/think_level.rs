//! How hard the model thinks on one turn.
//!
//! The chat picks a plain level. This module turns it into the effort the
//! route of that turn accepts, and tells the chat which levels to offer.

use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use agent_doctor_core::session_env::{
    chat_uses_saved_service, codex_turn_keeps_saved_service, collect_overlay_env_for_options,
    overlay_uses_native_account, resolve_claude_overlay, resolve_codex_overlay, OverlayAskOptions,
};
use agent_doctor_core::setup::{self, ModelEfforts, MODEL_ENV};

use super::PromptSessionOptions;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThinkLevel {
    Quick,
    Standard,
    Deep,
    Max,
}

use ThinkLevel::{Deep, Max, Quick, Standard};

/// Levels one route offers, lowest first, each with the effort to send.
/// `None` leaves the effort to the assistant.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ThinkPlan(Vec<(ThinkLevel, Option<String>)>);

impl ThinkPlan {
    fn new(levels: &[(ThinkLevel, Option<&str>)]) -> Self {
        Self(
            levels
                .iter()
                .map(|(level, effort)| (*level, effort.map(str::to_string)))
                .collect(),
        )
    }

    fn levels(&self) -> Vec<ThinkLevel> {
        self.0.iter().map(|(level, _)| *level).collect()
    }

    /// A level this route lacks becomes the closest lower one. Nothing is
    /// below `Quick`, so that one becomes `Standard`.
    fn effort(&self, wanted: ThinkLevel) -> Option<&str> {
        self.0
            .iter()
            .rev()
            .find(|(level, _)| *level <= wanted)
            .or_else(|| self.0.iter().find(|(level, _)| *level == Standard))
            .and_then(|(_, effort)| effort.as_deref())
    }
}

fn is_official(url: &str) -> bool {
    url.to_ascii_lowercase().contains("/api/v1/official")
}

/// The official service tells three efforts apart and reads `xhigh` as `max`.
fn official_plan(deep: &str) -> ThinkPlan {
    ThinkPlan::new(&[
        (Quick, Some("low")),
        (Standard, Some("high")),
        (Deep, Some(deep)),
    ])
}

fn overlay_model(overlay: &HashMap<String, String>) -> Option<&str> {
    overlay
        .get(MODEL_ENV)
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
}

/// `claude-opus-4-7-20260101` → `("opus", (4, 7))`.
fn claude_family(model: &str) -> Option<(&str, (u32, u32))> {
    let mut parts = model.split(['-', '.']);
    if parts.next()? != "claude" {
        return None;
    }
    let family = parts.next()?;
    let major = parts.next()?.parse().ok()?;
    let minor = parts
        .next()
        .filter(|part| part.len() <= 2)
        .and_then(|part| part.parse().ok())
        .unwrap_or(0);
    Some((family, (major, minor)))
}

/// Efforts Claude Code documents per model. `Standard` sends nothing.
fn claude_account_plan(model: Option<&str>) -> ThinkPlan {
    let full = || {
        ThinkPlan::new(&[
            (Quick, Some("low")),
            (Standard, None),
            (Deep, Some("xhigh")),
            (Max, Some("max")),
        ])
    };
    // `xhigh` is what these models already run at, so `max` is the next step.
    let one_step =
        || ThinkPlan::new(&[(Quick, Some("low")), (Standard, None), (Deep, Some("max"))]);
    let id = model.unwrap_or("").trim().to_ascii_lowercase();
    if id.contains("fable") {
        return full();
    }
    if ["claude-2", "claude-3", "claude-instant"]
        .iter()
        .any(|old| id.starts_with(old))
    {
        return ThinkPlan::default();
    }
    match claude_family(&id) {
        Some(("opus", (4, 6) | (4, 7))) | Some(("sonnet", (4, 6))) => one_step(),
        Some(("opus", v)) if v >= (4, 8) => full(),
        Some(("sonnet", v)) if v >= (5, 0) => full(),
        Some(("haiku", v)) if v >= (5, 5) => full(),
        Some(("opus" | "sonnet" | "haiku", _)) => ThinkPlan::default(),
        // No model named, or one newer than this table.
        _ => full(),
    }
}

fn claude_plan(
    overlay: &HashMap<String, String>,
    model: Option<&str>,
    provider_id: Option<&str>,
) -> ThinkPlan {
    if let Some((url, _)) = resolve_claude_overlay(overlay) {
        return if is_official(&url) {
            official_plan("max")
        } else {
            ThinkPlan::new(&[(Quick, Some("low")), (Standard, None)])
        };
    }
    let on_account = (overlay_uses_native_account(overlay)
        || setup::is_native_subscription("claude-code"))
        && !chat_uses_saved_service(model, provider_id);
    if !on_account {
        return ThinkPlan::new(&[(Quick, Some("low")), (Standard, None)]);
    }
    let chosen = setup::load_account_models("claude-code")
        .and_then(|list| list.choose(overlay_model(overlay)));
    claude_account_plan(chosen.as_deref().or(overlay_model(overlay)))
}

/// Effort for `CLAUDE_CODE_EFFORT_LEVEL`.
pub(crate) fn claude_effort(
    options: &PromptSessionOptions,
    overlay: &HashMap<String, String>,
) -> Option<String> {
    let wanted = options.think_level?;
    claude_plan(
        overlay,
        options.model.as_deref(),
        options.provider_id.as_deref(),
    )
    .effort(wanted)
    .map(str::to_string)
}

const CODEX_ORDER: &[&str] = &["none", "minimal", "low", "medium", "high", "xhigh", "max"];

fn codex_rank(effort: &str) -> Option<usize> {
    CODEX_ORDER.iter().position(|known| *known == effort)
}

/// Codex keeps an effort for later turns and cannot clear it, so every level
/// here, `Standard` included, names one.
fn codex_model_plan(efforts: &ModelEfforts, configured: Option<&str>, deep: bool) -> ThinkPlan {
    let has = |effort: &str| efforts.supported.iter().any(|known| known == effort);
    let standard = configured
        .filter(|effort| has(effort))
        .unwrap_or(&efforts.default);
    let Some(base) = codex_rank(standard) else {
        return ThinkPlan::default();
    };
    let mut levels = Vec::new();
    if has("low") && codex_rank("low") < Some(base) {
        levels.push((Quick, Some("low")));
    }
    levels.push((Standard, Some(standard)));
    if deep {
        let higher = ["high", "xhigh", "max"]
            .into_iter()
            .find(|effort| has(effort) && codex_rank(effort) > Some(base));
        if let Some(effort) = higher {
            levels.push((Deep, Some(effort)));
        }
    }
    if levels.len() < 2 {
        return ThinkPlan::default();
    }
    ThinkPlan::new(&levels)
}

fn codex_plan(overlay: &HashMap<String, String>, cwd: Option<&Path>) -> ThinkPlan {
    let home = overlay
        .get("CODEX_HOME")
        .map(|home| home.trim())
        .filter(|home| !home.is_empty())
        .map(Path::new);
    let on_account = (overlay_uses_native_account(overlay)
        || setup::is_native_subscription("codex"))
        && !codex_turn_keeps_saved_service(overlay);
    if on_account {
        let Some(list) = setup::codex_models_with_efforts() else {
            return ThinkPlan::default();
        };
        let Some(efforts) = list
            .choose(overlay_model(overlay))
            .and_then(|id| list.efforts.get(&id).cloned())
        else {
            return ThinkPlan::default();
        };
        let configured = setup::codex_configured_effort(home, cwd);
        return codex_model_plan(&efforts, configured.as_deref(), true);
    }
    let Some((url, _, model, _)) = resolve_codex_overlay(overlay) else {
        return ThinkPlan::default();
    };
    if is_official(&url) {
        // Older Codex versions refuse `max`.
        return official_plan("xhigh");
    }
    // Another service: offer `Quick` only when there is a known effort to
    // come back to.
    let configured = setup::codex_configured_effort(home, cwd);
    let efforts = model
        .as_deref()
        .and_then(setup::known_codex_efforts)
        .or_else(|| {
            configured.as_ref().map(|effort| ModelEfforts {
                default: effort.clone(),
                supported: vec!["low".into(), effort.clone()],
            })
        });
    efforts
        .map(|efforts| codex_model_plan(&efforts, configured.as_deref(), false))
        .unwrap_or_default()
}

/// Effort for `turn/start`. Callers that name no level get `Standard`, so
/// they do not inherit what an earlier turn left on the thread.
pub(crate) fn codex_effort(
    options: &PromptSessionOptions,
    overlay: &HashMap<String, String>,
    cwd: &Path,
) -> Option<String> {
    codex_plan(overlay, Some(cwd))
        .effort(options.think_level.unwrap_or(Standard))
        .map(str::to_string)
}

/// Levels the chat may offer for this route. Empty hides the choice.
pub fn ask_think_levels(
    runtime: &str,
    provider_id: Option<&str>,
    model: Option<&str>,
    workspace_name: Option<&str>,
) -> Vec<ThinkLevel> {
    let runtime = agent_doctor_core::normalize_runtime(runtime);
    if !matches!(runtime.as_str(), "claude-code" | "codex") || agent_doctor_core::sandbox_enabled()
    {
        return Vec::new();
    }
    let overlay = collect_overlay_env_for_options(&OverlayAskOptions {
        runtime: &runtime,
        model,
        provider_id,
        workspace_name,
    });
    if runtime == "codex" {
        let cwd = agent_doctor_core::session_launch::resolve_session_cwd(None, workspace_name);
        codex_plan(&overlay, Some(&cwd)).levels()
    } else {
        claude_plan(&overlay, model, provider_id).levels()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn efforts(default: &str, supported: &[&str]) -> ModelEfforts {
        ModelEfforts {
            default: default.into(),
            supported: supported.iter().map(|s| s.to_string()).collect(),
        }
    }

    fn gateway(url: &str) -> HashMap<String, String> {
        [
            ("OPENAI_BASE_URL", url),
            ("OPENAI_API_KEY", "k"),
            ("ANTHROPIC_BASE_URL", url),
            ("ANTHROPIC_API_KEY", "k"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
    }

    #[test]
    fn official_route_has_three_levels() {
        let overlay = gateway("https://agentdoctor.cn/api/v1/official");
        for (plan, deep) in [
            (claude_plan(&overlay, None, None), "max"),
            (codex_plan(&overlay, None), "xhigh"),
        ] {
            assert_eq!(plan.levels(), [Quick, Standard, Deep]);
            assert_eq!(plan.effort(Quick), Some("low"));
            assert_eq!(plan.effort(Standard), Some("high"));
            assert_eq!(plan.effort(Deep), Some(deep));
            assert_eq!(plan.effort(Max), Some(deep), "falls back to deep");
        }
    }

    #[test]
    fn other_claude_services_keep_two_levels() {
        let plan = claude_plan(&gateway("https://example.com"), None, Some("p1"));
        assert_eq!(plan.levels(), [Quick, Standard]);
        assert_eq!(plan.effort(Quick), Some("low"));
        assert_eq!(plan.effort(Deep), None);
    }

    #[test]
    fn claude_account_follows_the_model() {
        let full = claude_account_plan(Some("claude-opus-5-5"));
        assert_eq!(full.levels(), [Quick, Standard, Deep, Max]);
        assert_eq!(full.effort(Standard), None);
        assert_eq!(full.effort(Deep), Some("xhigh"));
        assert_eq!(full.effort(Max), Some("max"));
        assert_eq!(claude_account_plan(Some("claude-fable-5-2")), full);
        assert_eq!(claude_account_plan(Some("claude-sonnet-5")), full);
        assert_eq!(claude_account_plan(None), full);
        for id in ["claude-opus-4-6", "claude-sonnet-4-6", "claude-opus-4-7"] {
            let plan = claude_account_plan(Some(id));
            assert_eq!(plan.levels(), [Quick, Standard, Deep], "{id}");
            assert_eq!(plan.effort(Deep), Some("max"));
        }
        for id in [
            "claude-haiku-4-5-20251001",
            "claude-sonnet-4-20250514",
            "claude-3-5-haiku-20241022",
        ] {
            assert!(claude_account_plan(Some(id)).levels().is_empty(), "{id}");
        }
    }

    #[test]
    fn codex_account_names_an_effort_on_every_level() {
        let all = ["low", "medium", "high", "xhigh", "max", "ultra"];
        let plan = codex_model_plan(&efforts("medium", &all), None, true);
        assert_eq!(plan.levels(), [Quick, Standard, Deep]);
        assert_eq!(plan.effort(Quick), Some("low"));
        assert_eq!(plan.effort(Standard), Some("medium"));
        assert_eq!(plan.effort(Deep), Some("high"));

        let own = codex_model_plan(&efforts("medium", &all), Some("high"), true);
        assert_eq!(own.effort(Standard), Some("high"));
        assert_eq!(own.effort(Deep), Some("xhigh"));

        let low = codex_model_plan(&efforts("low", &all), None, true);
        assert_eq!(low.levels(), [Standard, Deep]);
        assert_eq!(low.effort(Quick), Some("low"));
        assert_eq!(low.effort(Deep), Some("high"));

        let top = codex_model_plan(&efforts("xhigh", &["low", "xhigh", "ultra"]), None, true);
        assert_eq!(top.levels(), [Quick, Standard]);

        let service = codex_model_plan(&efforts("medium", &all), None, false);
        assert_eq!(service.levels(), [Quick, Standard]);
        assert!(
            codex_model_plan(&efforts("medium", &["medium"]), None, true)
                .levels()
                .is_empty()
        );
    }
}
