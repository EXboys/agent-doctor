//! How hard the model thinks on one turn.
//!
//! The chat picks a plain level. This module turns it into the effort the
//! route of that turn accepts, and tells the chat which levels to offer.

use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use agent_doctor_core::repair_types::{LlmConfig, LlmProtocol};
use agent_doctor_core::session_env::{
    chat_uses_saved_service, codex_turn_keeps_saved_service, collect_overlay_env_for_options,
    hermes_home_from_overlay, overlay_uses_native_account, resolve_claude_overlay,
    resolve_codex_overlay, resolve_hermes_overlay, resolve_qoder_overlay,
    resolve_workbuddy_overlay, OverlayAskOptions,
};
use agent_doctor_core::setup::merge::{
    is_official_gateway as is_official, openclaw_thinking_level, pi_thinking_level, service_efforts,
};
use agent_doctor_core::setup::{self, ModelEfforts, MODEL_ENV};

use super::think_probe::{self, AcpThink};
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
    pub(crate) fn new(levels: &[(ThinkLevel, Option<&str>)]) -> Self {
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

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The same levels under the names one assistant uses for them.
    fn renamed(mut self, name: impl Fn(&str) -> String) -> Self {
        for (_, effort) in &mut self.0 {
            if let Some(effort) = effort {
                *effort = name(effort);
            }
        }
        self
    }

    /// `Standard` sends nothing, for assistants that keep no effort between turns.
    fn quiet_standard(mut self) -> Self {
        for (level, effort) in &mut self.0 {
            if *level == Standard {
                *effort = None;
            }
        }
        self
    }

    fn pick(&self, wanted: Option<ThinkLevel>) -> Option<String> {
        self.effort(wanted.unwrap_or(Standard)).map(str::to_string)
    }

    /// A level this route lacks becomes the closest lower one. Nothing is
    /// below `Quick`, so that one becomes `Standard`.
    pub(crate) fn effort(&self, wanted: ThinkLevel) -> Option<&str> {
        self.0
            .iter()
            .rev()
            .find(|(level, _)| *level <= wanted)
            .or_else(|| self.0.iter().find(|(level, _)| *level == Standard))
            .and_then(|(_, effort)| effort.as_deref())
    }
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

/// Order of the effort names assistants use. `off` and `none` stay out:
/// they switch thinking off, and `Quick` only shortens it.
pub(crate) fn effort_rank(effort: &str) -> Option<usize> {
    let name = match effort {
        "extra-high" => "xhigh",
        other => other,
    };
    ["minimal", "low", "medium", "high", "xhigh", "max"]
        .iter()
        .position(|known| *known == name)
}

/// Levels for a model that lists its own efforts. Every level names one.
/// `Deep` is the next step up and `Max` the top one, when that is further.
pub(crate) fn listed_plan(efforts: &ModelEfforts, deep: bool) -> ThinkPlan {
    let Some(base) = effort_rank(&efforts.default) else {
        return ThinkPlan::default();
    };
    let mut ranked: Vec<(usize, &str)> = efforts
        .supported
        .iter()
        .filter_map(|effort| Some((effort_rank(effort)?, effort.as_str())))
        .collect();
    ranked.sort();
    ranked.dedup_by_key(|(rank, _)| *rank);
    let mut levels = Vec::new();
    if let Some((_, low)) = ranked
        .iter()
        .find(|(rank, effort)| *effort == "low" && *rank < base)
    {
        levels.push((Quick, Some(*low)));
    }
    levels.push((Standard, Some(efforts.default.as_str())));
    if deep {
        let higher: Vec<&str> = ranked
            .iter()
            .filter(|(rank, _)| *rank > base)
            .map(|(_, effort)| *effort)
            .collect();
        if let Some(next) = higher.first() {
            levels.push((Deep, Some(*next)));
        }
        if higher.len() > 1 {
            levels.push((Max, higher.last().copied()));
        }
    }
    if levels.len() < 2 {
        return ThinkPlan::default();
    }
    ThinkPlan::new(&levels)
}

fn listed(default: &str, supported: &[&str]) -> ModelEfforts {
    ModelEfforts {
        default: default.into(),
        supported: supported.iter().map(|s| s.to_string()).collect(),
    }
}

/// A custom model whose entry declares its efforts. Other services keep
/// `Quick` and `Standard`.
fn service_plan(url: &str, efforts: &ModelEfforts) -> ThinkPlan {
    if is_official(url) {
        official_plan("max")
    } else {
        listed_plan(efforts, false)
    }
}

fn doctor_plan(config: &LlmConfig) -> ThinkPlan {
    if is_official(&config.api_url) {
        return official_plan("max");
    }
    if config.protocol != LlmProtocol::OpenAi {
        return ThinkPlan::default();
    }
    if let Some(efforts) = service_efforts(&config.api_url, &config.model) {
        return service_plan(&config.api_url, &efforts).quiet_standard();
    }
    if agent_doctor_kernel::llm::stream::supports_reasoning_effort(&config.api_url, &config.model) {
        return ThinkPlan::new(&[(Quick, Some("low")), (Standard, None)]);
    }
    ThinkPlan::default()
}

/// A route without levels keeps the earlier shortcut for a quick turn.
pub(crate) fn apply_doctor_effort(config: &mut LlmConfig, wanted: Option<ThinkLevel>) {
    let Some(wanted) = wanted else { return };
    let plan = doctor_plan(config);
    if plan.is_empty() {
        config.fast_turn = wanted == Quick;
    } else {
        config.effort = plan.pick(Some(wanted));
    }
}

/// DeepSeek Harness only talks to DeepSeek itself or the official service.
fn deepseek_plan() -> ThinkPlan {
    official_plan("max")
}

fn workbuddy_plan(overlay: &HashMap<String, String>) -> ThinkPlan {
    if let Some((url, _, model)) = resolve_workbuddy_overlay(overlay) {
        return service_efforts(&url, &model)
            .map(|efforts| service_plan(&url, &efforts))
            .unwrap_or_default();
    }
    let on_account =
        overlay_uses_native_account(overlay) || setup::is_native_subscription("workbuddy");
    if !on_account {
        return ThinkPlan::default();
    }
    setup::workbuddy_account_catalog()
        .and_then(|mut list| {
            let id = list.choose(overlay_model(overlay))?;
            list.efforts.remove(&id)
        })
        .map(|efforts| listed_plan(&efforts, true))
        .unwrap_or_default()
}

fn antigravity_plan() -> ThinkPlan {
    listed_plan(&listed("high", &["low", "medium", "high", "xhigh"]), true)
}

/// The model `agent acp` runs. `auto` leaves it on the one Cursor used last.
fn cursor_model<'a>(
    overlay: &'a HashMap<String, String>,
    model: Option<&'a str>,
) -> Option<&'a str> {
    let model = if overlay_uses_native_account(overlay) {
        overlay_model(overlay)
    } else {
        model
    };
    model
        .map(str::trim)
        .filter(|m| !m.is_empty() && !m.eq_ignore_ascii_case("auto"))
}

/// What an ACP turn does about thinking before it sends the prompt.
pub(crate) fn acp_think(
    runtime: &str,
    options: &PromptSessionOptions,
    overlay: &HashMap<String, String>,
) -> Option<AcpThink> {
    let wanted = options.think_level.unwrap_or(Standard);
    let fixed = |plan: ThinkPlan| {
        plan.pick(Some(wanted))
            .map(|effort| AcpThink::Fixed { effort })
    };
    match runtime {
        "deepseek-harness" => fixed(deepseek_plan()),
        "workbuddy" => fixed(workbuddy_plan(overlay)),
        "antigravity" => Some(AcpThink::Listed {
            runtime: "antigravity",
            wanted,
        }),
        "cursor" => {
            let known =
                think_probe::cursor_efforts(cursor_model(overlay, options.model.as_deref()), false);
            Some(AcpThink::Cursor { wanted, known })
        }
        "acp" => Some(AcpThink::Listed {
            runtime: "acp",
            wanted,
        }),
        _ => None,
    }
}

fn zcode_plan(model: Option<&str>) -> ThinkPlan {
    setup::zcode_model_efforts(model)
        .map(|efforts| listed_plan(&efforts, true))
        .unwrap_or_default()
}

pub(crate) fn zcode_effort(model: Option<&str>, wanted: Option<ThinkLevel>) -> Option<String> {
    match wanted {
        None | Some(Standard) => None,
        Some(wanted) => zcode_plan(model).pick(Some(wanted)),
    }
}

fn qoder_plan(overlay: &HashMap<String, String>, may_ask: bool) -> ThinkPlan {
    if let Some((url, _, model, _)) = resolve_qoder_overlay(overlay) {
        return service_efforts(&url, &model)
            .map(|efforts| service_plan(&url, &efforts))
            .unwrap_or_default();
    }
    // Qoder brings back the last effort when a session resumes.
    think_probe::qoder_efforts(overlay_model(overlay), may_ask)
        .map(|efforts| listed_plan(&efforts, true))
        .unwrap_or_default()
}

pub(crate) fn qoder_effort(
    options: &PromptSessionOptions,
    overlay: &HashMap<String, String>,
) -> Option<String> {
    qoder_plan(overlay, false).pick(options.think_level)
}

/// Pi keeps a level on a resumed session, so `Standard` names one too.
fn pi_plan(overlay: &HashMap<String, String>, model: Option<&str>) -> ThinkPlan {
    if let Some((url, model)) = super::pi::pi_turn_route(overlay, model) {
        return service_efforts(&url, &model)
            .map(|efforts| service_plan(&url, &efforts))
            .unwrap_or_default()
            .renamed(|effort| pi_thinking_level(effort).to_string());
    }
    if setup::merge::pi_saved_provider_ready() {
        return ThinkPlan::default();
    }
    // Pi's own login. Pi fits the level to whatever model it runs.
    let own = think_probe::pi_configured_effort().unwrap_or_else(|| "medium".into());
    listed_plan(&listed(&own, &["low", "medium", "high"]), true)
}

pub(crate) fn pi_effort(
    options: &PromptSessionOptions,
    overlay: &HashMap<String, String>,
) -> Option<String> {
    pi_plan(overlay, options.model.as_deref()).pick(options.think_level)
}

fn hermes_plan(overlay: &HashMap<String, String>) -> ThinkPlan {
    let route = resolve_hermes_overlay(overlay);
    let plan = match &route {
        Some((url, _, _)) if is_official(url) => official_plan("max"),
        Some(_) => ThinkPlan::new(&[(Quick, Some("low")), (Standard, None)]),
        None => {
            let own = setup::merge::hermes_configured_effort(&hermes_home_from_overlay(overlay))
                .unwrap_or_else(|| "medium".into());
            listed_plan(&listed(&own, &["low", "medium", "high", "xhigh"]), true).quiet_standard()
        }
    };
    if plan.is_empty() || !think_probe::hermes_takes_effort() {
        return ThinkPlan::default();
    }
    plan
}

pub(crate) fn hermes_effort(
    options: &PromptSessionOptions,
    overlay: &HashMap<String, String>,
) -> Option<String> {
    hermes_plan(overlay).pick(options.think_level)
}

fn openclaw_plan(route: Option<(String, String)>) -> ThinkPlan {
    let Some((url, model)) = route else {
        return ThinkPlan::default();
    };
    let Some(efforts) = service_efforts(&url, &model) else {
        return ThinkPlan::default();
    };
    service_plan(&url, &efforts)
        .renamed(|effort| openclaw_thinking_level(&efforts, effort).to_string())
}

pub(crate) fn openclaw_effort(
    options: &PromptSessionOptions,
    overlay: &HashMap<String, String>,
) -> Option<String> {
    openclaw_plan(super::openclaw::openclaw_ready_route(overlay)).pick(options.think_level)
}

/// Levels the chat may offer for this route. Empty hides the choice.
pub fn ask_think_levels(
    runtime: &str,
    provider_id: Option<&str>,
    model: Option<&str>,
    workspace_name: Option<&str>,
) -> Vec<ThinkLevel> {
    let runtime = agent_doctor_core::normalize_runtime(runtime);
    if super::ask_backend(&runtime).is_none() || agent_doctor_core::sandbox_enabled() {
        return Vec::new();
    }
    if runtime == agent_doctor_kernel::OFFICIAL_AGENT_RUNTIME_ID {
        return agent_doctor_kernel::official_llm_config_for(provider_id, model)
            .map(|config| doctor_plan(&config).levels())
            .unwrap_or_default();
    }
    let overlay = collect_overlay_env_for_options(&OverlayAskOptions {
        runtime: &runtime,
        model,
        provider_id,
        workspace_name,
    });
    let from_list = |efforts: Option<ModelEfforts>| {
        efforts
            .map(|efforts| listed_plan(&efforts, true))
            .unwrap_or_default()
    };
    let plan = match runtime.as_str() {
        "claude-code" => claude_plan(&overlay, model, provider_id),
        "codex" => {
            let cwd = agent_doctor_core::session_launch::resolve_session_cwd(None, workspace_name);
            codex_plan(&overlay, Some(&cwd))
        }
        "deepseek-harness" => deepseek_plan(),
        "workbuddy" => workbuddy_plan(&overlay),
        "antigravity" => match think_probe::seen_efforts("antigravity") {
            Some(seen) => from_list(seen),
            None => antigravity_plan(),
        },
        "acp" => from_list(think_probe::seen_efforts("acp").flatten()),
        "cursor" => from_list(think_probe::cursor_efforts(
            cursor_model(&overlay, model),
            true,
        )),
        "zcode" => {
            let picked = if overlay_uses_native_account(&overlay) {
                overlay.get(MODEL_ENV).map(String::as_str).or(model)
            } else {
                model
            };
            zcode_plan(picked)
        }
        "qoder" => qoder_plan(&overlay, true),
        "pi" => pi_plan(&overlay, model),
        "hermes" => hermes_plan(&overlay),
        "openclaw" => openclaw_plan(super::openclaw::openclaw_next_route(&overlay)),
        _ => ThinkPlan::default(),
    };
    plan.levels()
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

    const OFFICIAL: &str = "https://agentdoctor.cn/api/v1/official";

    #[test]
    fn listed_efforts_fill_the_levels() {
        let all = ["none", "low", "medium", "high", "extra-high", "max"];
        let plan = listed_plan(&listed("medium", &all), true);
        assert_eq!(plan.levels(), [Quick, Standard, Deep, Max]);
        assert_eq!(plan.effort(Quick), Some("low"));
        assert_eq!(plan.effort(Deep), Some("high"));
        assert_eq!(plan.effort(Max), Some("max"));
        let top = listed_plan(&listed("max", &["low", "high", "max"]), true);
        assert_eq!(top.levels(), [Quick, Standard]);
        let glm = listed_plan(&listed("high", &["disabled", "high", "max"]), true);
        assert_eq!(glm.levels(), [Standard, Deep]);
        assert!(listed_plan(&listed("high", &["high"]), true).is_empty());
        assert!(listed_plan(&listed("enabled", &["disabled", "enabled"]), true).is_empty());
        assert_eq!(antigravity_plan().effort(Deep), Some("xhigh"));
        assert_eq!(deepseek_plan().effort(Deep), Some("max"));
    }

    #[test]
    fn doctor_sends_an_effort_on_both_official_lines() {
        for url in [OFFICIAL, "https://agentdoctor.cn/api/v1/agent"] {
            let mut config = LlmConfig::from_gateway(url, "k", "deepseek-flash");
            assert_eq!(doctor_plan(&config).levels(), [Quick, Standard, Deep]);
            apply_doctor_effort(&mut config, None);
            assert_eq!(config.effort, None);
            apply_doctor_effort(&mut config, Some(Quick));
            assert_eq!(config.effort.as_deref(), Some("low"));
            assert!(!config.fast_turn);
            apply_doctor_effort(&mut config, Some(Max));
            assert_eq!(config.effort.as_deref(), Some("max"));
        }
        let own = LlmConfig::from_gateway("https://api.deepseek.com/v1", "k", "deepseek-v4-pro");
        let plan = doctor_plan(&own);
        assert_eq!(plan.levels(), [Quick, Standard]);
        assert_eq!(plan.effort(Standard), None);
        let mut other = LlmConfig::from_gateway("https://example.com/v1", "k", "m");
        assert!(doctor_plan(&other).is_empty());
        apply_doctor_effort(&mut other, Some(Quick));
        assert!(other.fast_turn);
    }

    #[test]
    fn custom_models_use_each_assistants_names() {
        let mut overlay = gateway(OFFICIAL);
        overlay.insert(MODEL_ENV.into(), "deepseek-flash".into());
        assert_eq!(pi_plan(&overlay, None).effort(Deep), Some("xhigh"));
        assert_eq!(qoder_plan(&overlay, false).effort(Deep), Some("max"));
        assert_eq!(workbuddy_plan(&overlay).effort(Quick), Some("low"));
        let claw = openclaw_plan(Some((OFFICIAL.into(), "deepseek-flash".into())));
        assert_eq!(claw.levels(), [Quick, Standard, Deep]);
        assert_eq!(claw.effort(Standard), Some("medium"));
        assert_eq!(claw.effort(Deep), Some("high"));
        let mut other = gateway("https://example.com/v1");
        other.insert(MODEL_ENV.into(), "m".into());
        assert!(pi_plan(&other, None).is_empty());
        assert!(qoder_plan(&other, false).is_empty());
        assert!(workbuddy_plan(&other).is_empty());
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
