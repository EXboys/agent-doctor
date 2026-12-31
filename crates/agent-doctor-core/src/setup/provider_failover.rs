//! One saved provider is down. The next compatible one takes this chat.
//!
//! A wrong model name stays on that provider so the typo is visible. Transient
//! outages (rate limits, 5xx, timeouts) rest briefly; empty quota or a rejected
//! key rests longer until the person saves the provider again. When every
//! compatible backup is resting, the one closest to waking up is probed once.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::{
    list_personal_providers, normalize_protocol, provider_supports_protocol,
    PersonalProviderListItem,
};

/// Transient network / 429 / 5xx faults clear quickly.
const DOWN_COOLDOWN: Duration = Duration::from_secs(60);
/// Empty balance or a rejected key stays out of the way until topped up or re-saved.
const ACCOUNT_COOLDOWN: Duration = Duration::from_secs(30 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outage {
    /// Cannot connect, timed out, rate limited, or the service returned an error.
    Down,
    /// The account has no quota left.
    Quota,
    /// This provider's key was rejected. The next provider has its own key.
    Auth,
}

fn cooldown_for(outage: Outage) -> Duration {
    match outage {
        Outage::Down => DOWN_COOLDOWN,
        Outage::Quota | Outage::Auth => ACCOUNT_COOLDOWN,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailoverSwitch {
    pub id: String,
    pub model: String,
    pub notice: String,
}

#[derive(Debug, Clone, Copy)]
struct Cool {
    at: Instant,
    outage: Outage,
}

static COOL: Mutex<Option<HashMap<String, Cool>>> = Mutex::new(None);

fn with_cool<T>(body: impl FnOnce(&mut HashMap<String, Cool>) -> T) -> T {
    let mut guard = COOL.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    body(map)
}

fn remember_in(map: &mut HashMap<String, Cool>, id: &str, outage: Outage) {
    map.insert(
        id.to_string(),
        Cool {
            at: Instant::now(),
            outage,
        },
    );
}

fn remaining_in(map: &mut HashMap<String, Cool>, id: &str) -> Option<(Outage, Duration)> {
    let (outage, total, elapsed) = {
        let cool = map.get(id)?;
        (cool.outage, cooldown_for(cool.outage), cool.at.elapsed())
    };
    if elapsed >= total {
        map.remove(id);
        None
    } else {
        Some((outage, total - elapsed))
    }
}

/// Saving, activating, or deleting a provider resets its cooldown so a fresh key
/// or topped-up balance works on the very next send.
pub fn clear_provider_cooldown(provider_id: &str) {
    let id = provider_id.trim();
    if id.is_empty() {
        return;
    }
    with_cool(|map| {
        map.remove(id);
    });
}

/// Read-only cooldown snapshot: (provider_id, outage_label, remaining_ms).
pub(crate) fn snapshot_provider_cooldowns() -> Vec<(String, &'static str, u64)> {
    with_cool(|map| {
        let ids: Vec<String> = map.keys().cloned().collect();
        let mut out = Vec::new();
        for id in ids {
            let Some((outage, remaining)) = remaining_in(map, &id) else {
                continue;
            };
            let label = match outage {
                Outage::Down => "down",
                Outage::Quota => "quota",
                Outage::Auth => "auth",
            };
            out.push((id, label, remaining.as_millis() as u64));
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    })
}

/// The provider this turn would call is still in its cooldown. Use another one.
pub fn failover_while_cooling(
    provider_id: Option<&str>,
    required_protocol: Option<&str>,
) -> Option<FailoverSwitch> {
    let doc = list_personal_providers().ok()?;
    let current = current_provider(&doc.providers, provider_id.or(doc.active_id.as_deref()))?;
    with_cool(|map| choose_while_cooling(map, &doc.providers, &current.id, required_protocol))
}

/// A wrong model name, a retired model, or a key on the wrong product line.
/// The person fixes that in the form. Switching providers repeats it, and a
/// rate-limit retry only waits on the same mistake.
pub fn failure_needs_a_form_fix(failure: &str) -> bool {
    is_model_mistake(failure) || is_plan_line_mismatch(failure)
}

/// `failure` is an outage. Cool this provider and name the one to try once.
pub fn failover_after_outage(
    provider_id: Option<&str>,
    required_protocol: Option<&str>,
    failure: &str,
) -> Option<FailoverSwitch> {
    let outage = classify_provider_outage(failure)?;
    let doc = list_personal_providers().ok()?;
    let current = current_provider(&doc.providers, provider_id.or(doc.active_id.as_deref()))?;
    with_cool(|map| {
        choose_after_outage(map, &doc.providers, &current.id, required_protocol, outage)
    })
}

/// The fallback itself failed the same way. Skip it on the next message too.
pub fn remember_provider_outage(provider_id: Option<&str>, failure: &str) {
    let Some(outage) = classify_provider_outage(failure) else {
        return;
    };
    let Ok(doc) = list_personal_providers() else {
        return;
    };
    let Some(current) = current_provider(&doc.providers, provider_id.or(doc.active_id.as_deref()))
    else {
        return;
    };
    with_cool(|map| remember_in(map, &current.id, outage));
}

fn current_provider<'a>(
    providers: &'a [PersonalProviderListItem],
    provider_id: Option<&str>,
) -> Option<&'a PersonalProviderListItem> {
    let id = provider_id.map(str::trim).filter(|id| !id.is_empty())?;
    providers.iter().find(|item| item.id == id)
}

fn candidate_fits(
    item: &PersonalProviderListItem,
    current: &PersonalProviderListItem,
    required_protocol: Option<&str>,
) -> bool {
    match required_protocol {
        Some("*") => true,
        Some(proto) => provider_supports_protocol(&item.protocol, &item.url, proto),
        None => provider_supports_protocol(
            &item.protocol,
            &item.url,
            &normalize_protocol(&current.protocol),
        ),
    }
}

fn choose_while_cooling(
    map: &mut HashMap<String, Cool>,
    providers: &[PersonalProviderListItem],
    current_id: &str,
    required_protocol: Option<&str>,
) -> Option<FailoverSwitch> {
    let (outage, current_remaining) = remaining_in(map, current_id)?;
    if let Some(awake) = pick_awake_fallback(map, providers, current_id, required_protocol) {
        return Some(switch_to(awake, outage));
    }
    // Every compatible provider is cooling (`probeOne`): switch only when another
    // candidate wakes up sooner than the one already chosen.
    let (soonest, rem) = pick_soonest_cooling(map, providers, current_id, required_protocol)?;
    (rem < current_remaining).then(|| switch_to(soonest, outage))
}

fn choose_after_outage(
    map: &mut HashMap<String, Cool>,
    providers: &[PersonalProviderListItem],
    current_id: &str,
    required_protocol: Option<&str>,
    outage: Outage,
) -> Option<FailoverSwitch> {
    let next =
        pick_awake_fallback(map, providers, current_id, required_protocol).or_else(|| {
            pick_soonest_cooling(map, providers, current_id, required_protocol)
                .map(|(item, _)| item)
        })?;
    remember_in(map, current_id, outage);
    Some(switch_to(next, outage))
}

fn pick_awake_fallback<'a>(
    map: &mut HashMap<String, Cool>,
    providers: &'a [PersonalProviderListItem],
    current_id: &str,
    required_protocol: Option<&str>,
) -> Option<&'a PersonalProviderListItem> {
    let start = providers.iter().position(|item| item.id == current_id)?;
    let current = &providers[start];
    let count = providers.len();
    for step in 1..count {
        let item = &providers[(start + step) % count];
        if item.id == current_id {
            continue;
        }
        if !candidate_fits(item, current, required_protocol) {
            continue;
        }
        if remaining_in(map, &item.id).is_some() {
            continue;
        }
        return Some(item);
    }
    None
}

/// Among cooling alternates that fit this runtime's protocol, pick the one closest
/// to waking up (`probeOne`). Ties preserve list order after `current_id`.
fn pick_soonest_cooling<'a>(
    map: &mut HashMap<String, Cool>,
    providers: &'a [PersonalProviderListItem],
    current_id: &str,
    required_protocol: Option<&str>,
) -> Option<(&'a PersonalProviderListItem, Duration)> {
    let start = providers.iter().position(|item| item.id == current_id)?;
    let current = &providers[start];
    let count = providers.len();
    let mut best: Option<(&'a PersonalProviderListItem, Duration)> = None;
    for step in 1..count {
        let item = &providers[(start + step) % count];
        if item.id == current_id || !candidate_fits(item, current, required_protocol) {
            continue;
        }
        let Some((_, rem)) = remaining_in(map, &item.id) else {
            return Some((item, Duration::ZERO));
        };
        if best.map_or(true, |(_, best_rem)| rem < best_rem) {
            best = Some((item, rem));
        }
    }
    best
}

fn switch_to(next: &PersonalProviderListItem, outage: Outage) -> FailoverSwitch {
    let name = next.name.trim();
    let notice = match outage {
        Outage::Quota => format!("刚才那家额度用完了，这次改用{name}。"),
        Outage::Auth => format!("刚才那家密钥不能用了，这次改用{name}。"),
        Outage::Down => format!("刚才那家连不上，这次改用{name}。"),
    };
    FailoverSwitch {
        id: next.id.clone(),
        model: next.model.clone(),
        notice,
    }
}

fn classify_provider_outage(text: &str) -> Option<Outage> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_lowercase();
    // A wrong model name stays. A rejected key does not: the next provider
    // answers with its own key.
    if is_model_mistake(trimmed) {
        return None;
    }
    // A coding-plan key on the pay-as-you-go address often says "no balance".
    // That is the wrong door, not an empty account.
    if is_plan_line_mismatch(trimmed) {
        return None;
    }
    if is_quota(trimmed, &lower) {
        return Some(Outage::Quota);
    }
    if is_auth(&lower) {
        return Some(Outage::Auth);
    }
    if is_down(&lower) {
        return Some(Outage::Down);
    }
    None
}

fn is_model_mistake(raw: &str) -> bool {
    let lower = raw.to_ascii_lowercase();
    const PHRASES: &[&str] = &[
        "model_not_found",
        "model_deprecated",
        "invalid_model",
        "unknown_model",
        "invalid model",
        "unknown model",
        "no such model",
        "model not found",
        "model is not supported",
        "model is deprecated",
        "model has been deprecated",
        "model was deprecated",
        "deprecated model",
        "model does not exist",
        "model doesn't exist",
    ];
    if PHRASES.iter().any(|phrase| lower.contains(phrase)) {
        return true;
    }
    // "The model `gpt-x` does not exist" keeps the id between the two words.
    // Match the whole word so "bigmodel" is not a model, and slice on characters
    // so a Chinese message cannot split a byte.
    let bytes = lower.as_bytes();
    let mut index = 0;
    for ch in lower.chars() {
        let next = index + ch.len_utf8();
        if lower[index..].starts_with("model") {
            let after = index + "model".len();
            let before_ok = index == 0 || !bytes[index - 1].is_ascii_alphanumeric();
            let after_ok = after >= bytes.len() || !bytes[after].is_ascii_alphanumeric();
            if before_ok && after_ok {
                let end = lower[after..]
                    .char_indices()
                    .nth(80)
                    .map(|(offset, _)| after + offset)
                    .unwrap_or(lower.len());
                let window = &lower[index..end];
                if window.contains("does not exist")
                    || window.contains("doesn't exist")
                    || window.contains("not found")
                    || window.contains("is deprecated")
                    || window.contains("has been deprecated")
                    || window.contains("was deprecated")
                    || window.contains("is not supported")
                {
                    return true;
                }
            }
        }
        index = next;
    }
    raw.contains("模型不存在")
        || raw.contains("模型已下线")
        || raw.contains("模型已下架")
        || raw.contains("无此模型")
        || raw.contains("没有这个模型")
}

/// Pay-as-you-go address plus a body that means "this key belongs to the other line".
/// A bare "余额不足" with no pay-as-you-go address stays a real empty balance.
/// A plain 401 on Qwen or Kimi stays a rejected key.
fn is_plan_line_mismatch(raw: &str) -> bool {
    if raw.contains("编程套餐") || raw.to_ascii_lowercase().contains("coding plan") {
        return true;
    }
    let lower = raw.to_ascii_lowercase();
    let glm_payg = (lower.contains("open.bigmodel.cn") || lower.contains("api.z.ai"))
        && lower.contains("/api/paas/v4")
        && !lower.contains("/api/coding/");
    glm_payg && super::zhipu::zhipu_plan_mismatch(raw)
}

fn is_auth(lower: &str) -> bool {
    lower.contains("invalid api key")
        || lower.contains("incorrect api key")
        || lower.contains("invalid_api_key")
        || lower.contains("invalid access token")
        || lower.contains("token expired")
        || lower.contains("token_expired")
        || lower.contains("failed to authenticate")
        || status_code_present(lower, "401")
        || status_code_present(lower, "403")
}

fn is_quota(raw: &str, lower: &str) -> bool {
    raw.contains("余额不足")
        || raw.contains("无可用资源包")
        || raw.contains("请充值")
        || raw.contains("欠费")
        || raw.contains("额度用完")
        || lower.contains("insufficient_quota")
        || lower.contains("insufficient quota")
        || lower.contains("insufficient balance")
        || lower.contains("insufficient credit")
        || lower.contains("exceeded your current quota")
        || lower.contains("billing hard limit")
        || lower.contains("account balance")
        || status_code_present(lower, "402")
}

fn is_down(lower: &str) -> bool {
    status_code_present(lower, "429")
        || status_code_present(lower, "500")
        || status_code_present(lower, "502")
        || status_code_present(lower, "503")
        || status_code_present(lower, "504")
        || status_code_present(lower, "529")
        || lower.contains("too many requests")
        || lower.contains("rate limit")
        || lower.contains("rate_limit")
        || lower.contains("overloaded")
        || lower.contains("timeout")
        || lower.contains("timed out")
        || lower.contains("connection refused")
        || lower.contains("connection reset")
        || lower.contains("econnrefused")
        || lower.contains("econnreset")
        || lower.contains("enotfound")
        || lower.contains("unreachable")
        || lower.contains("temporary failure")
        || lower.contains("network error")
        || lower.contains("fetch failed")
        || lower.contains("限流")
        || lower.contains("请求过于频繁")
        || lower.contains("服务不可用")
        || lower.contains("服务繁忙")
}

/// A status code as its own token, so a model id like `claude-3-5-sonnet` is not a 500.
fn status_code_present(lower: &str, code: &str) -> bool {
    lower
        .split(|ch: char| !ch.is_ascii_digit())
        .any(|part| part == code)
}

#[cfg(test)]
#[path = "provider_failover_tests.rs"]
mod tests;
