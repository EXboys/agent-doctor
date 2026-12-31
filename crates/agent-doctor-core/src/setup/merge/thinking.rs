//! Thinking efforts for the models Agent Doctor writes into other assistants.
//!
//! Pi, OpenClaw, Qoder and WorkBuddy send no effort for a custom model unless
//! its entry says the model can think. Only routes known to accept an effort
//! get that entry; any other service keeps the plain entry it always had.

use serde_json::{json, Map, Value};

use crate::setup::ModelEfforts;

/// The official service, on its paid line or the gift line.
pub fn is_official_gateway(url: &str) -> bool {
    let url = url.to_ascii_lowercase();
    url.contains("/api/v1/official") || url.contains("/api/v1/agent")
}

fn host_is(url: &str, domain: &str) -> bool {
    url::Url::parse(url.trim())
        .ok()
        .and_then(|url| url.host_str().map(str::to_ascii_lowercase))
        .is_some_and(|host| host == domain || host.ends_with(&format!(".{domain}")))
}

/// `glm-5.3-flash` → `(5, 3)`.
pub(crate) fn glm_version(model: &str) -> Option<(u32, u32)> {
    let lower = model.trim().to_ascii_lowercase();
    let tail = lower.rsplit('/').next().unwrap_or(&lower);
    let rest = tail.strip_prefix("glm-")?;
    let digits = |text: &str| -> Option<(u32, usize)> {
        let len = text.chars().take_while(char::is_ascii_digit).count();
        Some((text[..len].parse().ok()?, len))
    };
    let (major, len) = digits(rest)?;
    let minor = rest[len..]
        .strip_prefix('.')
        .and_then(digits)
        .map_or(0, |(minor, _)| minor);
    Some((major, minor))
}

/// Efforts a custom model on this service is known to accept.
pub fn service_efforts(url: &str, model: &str) -> Option<ModelEfforts> {
    let efforts = |default: &str, supported: &[&str]| {
        Some(ModelEfforts {
            default: default.into(),
            supported: supported.iter().map(|s| s.to_string()).collect(),
        })
    };
    if is_official_gateway(url) {
        return efforts("high", &["low", "high", "max"]);
    }
    let id = model.trim().to_ascii_lowercase();
    if host_is(url, "api.deepseek.com") {
        let known = ["deepseek-flash", "deepseek-pro", "deepseek-v4"]
            .iter()
            .any(|name| {
                id.strip_prefix(name)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with(['-', '.']))
            });
        return known.then(|| efforts("high", &["low", "high", "max"]))?;
    }
    if host_is(url, "bigmodel.cn") || host_is(url, "z.ai") {
        return matches!(glm_version(&id), Some((5, 3 | 4)))
            .then(|| efforts("high", &["low", "high", "max"]))?;
    }
    if host_is(url, "api.openai.com") && (id.starts_with("gpt-5") || id.starts_with("o3")) {
        return efforts("medium", &["low", "medium", "high"]);
    }
    None
}

fn merge(entry: &mut Value, extra: Value) {
    if let (Some(entry), Value::Object(extra)) = (entry.as_object_mut(), extra) {
        entry.extend(extra);
    }
}

/// The level Pi is told for an effort. Every Pi knows `xhigh`; `max` is newer.
pub fn pi_thinking_level(effort: &str) -> &str {
    if effort == "max" {
        "xhigh"
    } else {
        effort
    }
}

pub(crate) fn add_pi_thinking(entry: &mut Value, url: &str, model: &str, anthropic: bool) {
    let Some(efforts) = service_efforts(url, model) else {
        return;
    };
    let mut map = Map::new();
    if efforts.supported.iter().any(|e| e == "max") {
        map.insert("xhigh".into(), json!("max"));
    }
    let compat = if anthropic {
        json!({ "forceAdaptiveThinking": true })
    } else {
        json!({
            "supportsDeveloperRole": false,
            "supportsReasoningEffort": true,
            "thinkingFormat": "openai",
        })
    };
    merge(
        entry,
        json!({ "reasoning": true, "thinkingLevelMap": map, "compat": compat }),
    );
}

/// The level OpenClaw is told for an effort. Only `low`, `medium` and `high`
/// exist in every version, and an unknown level fails the turn, so the entry
/// maps those three onto the service's own efforts.
pub fn openclaw_thinking_level(efforts: &ModelEfforts, effort: &str) -> &'static str {
    if effort == "low" {
        "low"
    } else if effort == efforts.default {
        "medium"
    } else {
        "high"
    }
}

pub(crate) fn openclaw_thinking(url: &str, model: &str) -> Option<Value> {
    let efforts = service_efforts(url, model)?;
    let mut extra = json!({
        "reasoning": true,
        "compat": {
            "thinkingFormat": "openai",
            "supportsReasoningEffort": true,
            "supportsDeveloperRole": false,
        }
    });
    if efforts.default == "high" {
        extra["thinkingLevelMap"] = json!({ "medium": "high", "high": "max" });
    }
    if is_official_gateway(url) {
        // OpenClaw's own 8192 leaves little room once the model thinks.
        extra["maxTokens"] = json!(32000);
    }
    Some(extra)
}

pub(crate) fn add_openclaw_thinking(entry: &mut Value, url: &str, model: &str) {
    if let Some(extra) = openclaw_thinking(url, model) {
        merge(entry, extra);
    }
}

/// True when an entry written earlier lacks what [`add_openclaw_thinking`] adds.
pub fn openclaw_thinking_stale(entry: &Value, url: &str, model: &str) -> bool {
    match openclaw_thinking(url, model) {
        Some(Value::Object(extra)) => extra
            .iter()
            .any(|(key, value)| entry.get(key) != Some(value)),
        _ => false,
    }
}

pub(crate) fn add_qoder_thinking(capabilities: &mut Value, url: &str, model: &str) {
    if let Some(efforts) = service_efforts(url, model) {
        capabilities["thinking"] = json!({
            "modes": ["adaptive"],
            "supportsEffort": true,
            "supportedEffortLevels": efforts.supported,
        });
    }
}

pub(crate) fn add_workbuddy_thinking(entry: &mut Value, url: &str, model: &str) {
    let Some(efforts) = service_efforts(url, model) else {
        return;
    };
    let map: Map<String, Value> = ["off", "minimal", "low", "medium", "high", "xhigh", "max"]
        .into_iter()
        .map(|level| {
            let known = efforts.supported.iter().any(|e| e == level);
            (
                level.to_string(),
                if known { json!(level) } else { Value::Null },
            )
        })
        .collect();
    merge(
        entry,
        json!({
            "supportsReasoning": true,
            "reasoning": {
                "defaultEffort": efforts.default,
                "supportedEfforts": efforts.supported,
            },
            "thinkingLevelMap": map,
            "compat": { "thinkingFormat": "openai", "supportsReasoningEffort": true },
        }),
    );
}

/// `agent.reasoning_effort` in a Hermes profile.
pub fn hermes_configured_effort(home: &std::path::Path) -> Option<String> {
    let raw = std::fs::read_to_string(home.join("config.yaml")).ok()?;
    let config: serde_yaml::Value = serde_yaml::from_str(&raw).ok()?;
    let effort = config
        .get("agent")?
        .get("reasoning_effort")?
        .as_str()?
        .trim();
    (!effort.is_empty()).then(|| effort.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_routes_get_efforts() {
        let official = service_efforts("https://agentdoctor.cn/api/v1/official", "x").unwrap();
        assert_eq!(official.supported, ["low", "high", "max"]);
        assert!(service_efforts("https://api.deepseek.com/v1", "deepseek-v4-pro").is_some());
        assert!(service_efforts("https://open.bigmodel.cn/api/paas/v4", "glm-5.3").is_some());
        assert!(service_efforts("https://open.bigmodel.cn/api/paas/v4", "glm-4.6").is_none());
        assert!(service_efforts("https://example.com/v1", "deepseek-v4-pro").is_none());
        assert!(service_efforts("https://api.deepseek.com.example.com", "deepseek-v4").is_none());
    }

    #[test]
    fn openclaw_maps_three_old_levels() {
        let url = "https://agentdoctor.cn/api/v1/official";
        let mut entry = json!({ "id": "m" });
        assert!(openclaw_thinking_stale(&entry, url, "m"));
        add_openclaw_thinking(&mut entry, url, "m");
        assert!(!openclaw_thinking_stale(&entry, url, "m"));
        assert_eq!(entry["thinkingLevelMap"]["high"], "max");
        let efforts = service_efforts(url, "m").unwrap();
        assert_eq!(openclaw_thinking_level(&efforts, "low"), "low");
        assert_eq!(openclaw_thinking_level(&efforts, "high"), "medium");
        assert_eq!(openclaw_thinking_level(&efforts, "max"), "high");
        assert!(!openclaw_thinking_stale(&entry, "https://example.com", "m"));
    }
}
