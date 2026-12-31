//! Read-only provider cooldown snapshots for Dock preflight and status UI.

use std::collections::HashMap;

use super::list_personal_providers;
use super::provider_failover::snapshot_provider_cooldowns;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderCooldownStatus {
    pub provider_id: String,
    pub provider_name: String,
    pub outage: String,
    pub remaining_ms: u64,
}

fn outage_reason_zh(outage: &str) -> &'static str {
    match outage {
        "quota" => "额度不足",
        "auth" => "密钥被拒绝",
        _ => "服务暂时不可用或限流",
    }
}

/// Read-only snapshot of providers still inside their cooldown window.
pub fn list_provider_cooldowns() -> Vec<ProviderCooldownStatus> {
    let names: HashMap<String, String> = list_personal_providers()
        .ok()
        .map(|doc| {
            doc.providers
                .into_iter()
                .map(|p| (p.id.clone(), p.name.clone()))
                .collect()
        })
        .unwrap_or_default();

    let mut out: Vec<ProviderCooldownStatus> = snapshot_provider_cooldowns()
        .into_iter()
        .map(
            |(provider_id, outage, remaining_ms)| ProviderCooldownStatus {
                provider_name: names
                    .get(&provider_id)
                    .cloned()
                    .unwrap_or_else(|| provider_id.clone()),
                provider_id,
                outage: outage.to_string(),
                remaining_ms,
            },
        )
        .collect();
    out.sort_by(|a, b| a.provider_id.cmp(&b.provider_id));
    out
}

/// Short Chinese reason for a cooldown status (Dock / preflight copy).
pub fn cooldown_reason(status: &ProviderCooldownStatus) -> String {
    let secs = status.remaining_ms.div_ceil(1000);
    format!(
        "服务商「{}」冷却中（{}，约 {} 秒）",
        status.provider_name,
        outage_reason_zh(&status.outage),
        secs
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cooldown_reason_formats_provider_window() {
        let status = ProviderCooldownStatus {
            provider_id: "p1".into(),
            provider_name: "Demo".into(),
            outage: "quota".into(),
            remaining_ms: 1500,
        };
        let reason = cooldown_reason(&status);
        assert!(reason.contains("Demo"));
        assert!(reason.contains("冷却"));
        assert!(reason.contains("额度不足"));
    }

    #[test]
    fn list_provider_cooldowns_returns_sorted_unique_ids() {
        let rows = list_provider_cooldowns();
        let ids: Vec<_> = rows.iter().map(|r| r.provider_id.clone()).collect();
        let mut sorted = ids.clone();
        sorted.sort();
        assert_eq!(ids, sorted);
        let mut seen = std::collections::HashSet::new();
        for id in &ids {
            assert!(seen.insert(id), "duplicate provider id {id}");
        }
    }
}
