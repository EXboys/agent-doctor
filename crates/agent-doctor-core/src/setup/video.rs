//! One saved choice for video: a Bailian key (HappyWan) or a Volcengine key (Seedance).
//! A coding-plan address stays for writing code, so both can be set at once.
//! The key stays on that provider. This module only remembers which one, and whether it verified.

use anyhow::{Context, Result};
use serde::Serialize;

use super::personal::verify_personal_provider_with_protocol;
use crate::store::{PersonalProviderRecord, SettingsStore};

const META_PROVIDER: &str = "video.provider_id";
const META_VERIFIED: &str = "video.verified";
const META_MODEL: &str = "video.model";

pub const VIDEO_MODEL_HAPPYWAN: &str = "happywan";
pub const VIDEO_MODEL_HAPPYWAN_PRIME: &str = "happywan-prime";

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct VideoKeyChoice {
    pub provider_id: String,
    pub name: String,
    pub vendor: String,
    pub api_key_hint: String,
    pub selected: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct VideoConfigDocument {
    pub choices: Vec<VideoKeyChoice>,
    /// `happywan` or `seedance` when a provider is selected.
    pub vendor: Option<String>,
    pub selected_provider_id: Option<String>,
    /// `happywan` or `happywan-prime`. Ignored unless the selected vendor is HappyWan.
    pub model: String,
    pub verified: bool,
    /// Empty on read. After verify: `ok`, `bad_key`, `missing`, or `unreachable`.
    pub status: String,
}

pub fn get_video_config() -> Result<VideoConfigDocument> {
    let store = crate::store::open_settings_store().context("could not open settings")?;
    video_config_from_store(&store)
}

pub fn select_video_provider(provider_id: &str) -> Result<VideoConfigDocument> {
    let store = crate::store::open_settings_store().context("could not open settings")?;
    select_video_provider_in(&store, provider_id)
}

pub fn set_video_model(model: &str) -> Result<VideoConfigDocument> {
    let store = crate::store::open_settings_store().context("could not open settings")?;
    set_video_model_in(&store, model)
}

pub fn verify_video_key() -> Result<VideoConfigDocument> {
    let store = crate::store::open_settings_store().context("could not open settings")?;
    verify_video_key_in(&store)
}

/// Drop a stale "verified" mark when the selected provider's key changes.
pub fn invalidate_video_verification(store: &SettingsStore, provider_id: &str) {
    let Ok(Some(selected)) = store.get_meta(META_PROVIDER) else {
        return;
    };
    if selected == provider_id {
        let _ = store.set_meta(META_VERIFIED, "0");
    }
}

pub fn video_config_from_store(store: &SettingsStore) -> Result<VideoConfigDocument> {
    let records = store.list_personal_providers()?;
    let selected = store.get_meta(META_PROVIDER)?.filter(|id| {
        records.iter().any(|record| {
            record.id == *id
                && video_vendor_for_provider(record).is_some()
                && provider_has_key(store, &record.id)
        })
    });
    if store.get_meta(META_PROVIDER)?.is_some() && selected.is_none() {
        let _ = store.set_meta(META_PROVIDER, "");
        let _ = store.set_meta(META_VERIFIED, "0");
    }
    Ok(document_from(store, &records, selected, String::new()))
}

pub fn select_video_provider_in(
    store: &SettingsStore,
    provider_id: &str,
) -> Result<VideoConfigDocument> {
    let records = store.list_personal_providers()?;
    let provider_id = provider_id.trim();
    let record = records
        .iter()
        .find(|record| record.id == provider_id)
        .context("that provider is not on this computer")?;
    if video_vendor_for_provider(record).is_none() {
        anyhow::bail!("this provider cannot make a video");
    }
    if !provider_has_key(store, provider_id) {
        anyhow::bail!("this provider has no key");
    }
    let previous = store.get_meta(META_PROVIDER)?;
    store.set_meta(META_PROVIDER, provider_id)?;
    if previous.as_deref() != Some(provider_id) {
        store.set_meta(META_VERIFIED, "0")?;
    }
    let selected = Some(provider_id.to_string());
    Ok(document_from(store, &records, selected, String::new()))
}

pub fn set_video_model_in(store: &SettingsStore, model: &str) -> Result<VideoConfigDocument> {
    let model = match model.trim() {
        VIDEO_MODEL_HAPPYWAN | VIDEO_MODEL_HAPPYWAN_PRIME => model.trim(),
        _ => anyhow::bail!("unknown video speed"),
    };
    store.set_meta(META_MODEL, model)?;
    video_config_from_store(store)
}

pub fn verify_video_key_in(store: &SettingsStore) -> Result<VideoConfigDocument> {
    let records = store.list_personal_providers()?;
    let Some(provider_id) = store.get_meta(META_PROVIDER)?.filter(|id| !id.is_empty()) else {
        return Ok(document_from(store, &records, None, "missing".to_string()));
    };
    let Some(record) = records.iter().find(|record| record.id == provider_id) else {
        let _ = store.set_meta(META_PROVIDER, "");
        let _ = store.set_meta(META_VERIFIED, "0");
        return Ok(document_from(store, &records, None, "missing".to_string()));
    };
    let Some(api_key) = store
        .get_personal_api_key(&record.id)?
        .filter(|key| !key.trim().is_empty())
    else {
        store.set_meta(META_VERIFIED, "0")?;
        return Ok(document_from(
            store,
            &records,
            Some(provider_id),
            "missing".to_string(),
        ));
    };
    let report =
        verify_personal_provider_with_protocol(&record.url, api_key.trim(), &record.protocol)?;
    let status = if report.ok {
        "ok"
    } else if report.status_code == Some(401) || report.status_code == Some(403) {
        "bad_key"
    } else {
        "unreachable"
    };
    store.set_meta(META_VERIFIED, if report.ok { "1" } else { "0" })?;
    Ok(document_from(
        store,
        &records,
        Some(provider_id),
        status.to_string(),
    ))
}

pub fn video_vendor_for_url(url: &str) -> Option<&'static str> {
    let url = url.trim().to_ascii_lowercase();
    // Coding-plan hosts are for writing code. Video uses its own key.
    if url.contains("coding.dashscope.")
        || url.contains("coding-intl.dashscope.")
        || url.contains("/api/coding")
    {
        return None;
    }
    if url.contains("happywan")
        || url.contains("dashscope.aliyuncs.com")
        || url.contains("dashscope-intl.")
        || url.contains("dashscope-us.")
    {
        return Some("happywan");
    }
    if url.contains("seedance") || url.contains("volces.com") || url.contains("volcengine.com") {
        return Some("seedance");
    }
    None
}

pub fn skill_markdown_needs_video(raw: &str) -> bool {
    let Some(rest) = raw.strip_prefix("---") else {
        return false;
    };
    let Some((block, _)) = rest.split_once("\n---") else {
        return false;
    };
    for line in block.lines() {
        let line = line.trim();
        let Some(value) = line
            .strip_prefix("needs:")
            .or_else(|| line.strip_prefix("agent-doctor-needs:"))
        else {
            continue;
        };
        let value = value.trim().trim_matches(|ch| matches!(ch, '[' | ']'));
        for part in value.split([',', ' ']) {
            let part = part.trim().trim_matches(|ch| matches!(ch, '"' | '\''));
            if part == "video" {
                return true;
            }
        }
    }
    false
}

fn video_vendor_for_provider(record: &PersonalProviderRecord) -> Option<&'static str> {
    if let Some(vendor) = video_vendor_for_url(&record.url) {
        return Some(vendor);
    }
    let url = record.url.trim().to_ascii_lowercase();
    if url.contains("coding.dashscope.")
        || url.contains("coding-intl.dashscope.")
        || url.contains("/api/coding")
    {
        return None;
    }
    let name = record.name.trim();
    if name.eq_ignore_ascii_case("happywan") {
        return Some("happywan");
    }
    if name.eq_ignore_ascii_case("seedance") {
        return Some("seedance");
    }
    None
}

fn provider_has_key(store: &SettingsStore, provider_id: &str) -> bool {
    store
        .get_personal_api_key(provider_id)
        .ok()
        .flatten()
        .is_some_and(|key| !key.trim().is_empty())
}

fn document_from(
    store: &SettingsStore,
    records: &[PersonalProviderRecord],
    selected: Option<String>,
    status: String,
) -> VideoConfigDocument {
    let vendor = selected.as_ref().and_then(|id| {
        records
            .iter()
            .find(|record| record.id == *id)
            .and_then(video_vendor_for_provider)
            .map(str::to_string)
    });
    let model = store
        .get_meta(META_MODEL)
        .ok()
        .flatten()
        .filter(|value| value == VIDEO_MODEL_HAPPYWAN || value == VIDEO_MODEL_HAPPYWAN_PRIME)
        .unwrap_or_else(|| VIDEO_MODEL_HAPPYWAN.to_string());
    let verified = selected.is_some()
        && store
            .get_meta(META_VERIFIED)
            .ok()
            .flatten()
            .is_some_and(|value| value == "1");
    let choices = records
        .iter()
        .filter(|record| {
            video_vendor_for_provider(record).is_some() && provider_has_key(store, &record.id)
        })
        .map(|record| VideoKeyChoice {
            provider_id: record.id.clone(),
            name: record.name.clone(),
            vendor: video_vendor_for_provider(record)
                .unwrap_or("happywan")
                .to_string(),
            api_key_hint: mask_key(
                &store
                    .get_personal_api_key(&record.id)
                    .ok()
                    .flatten()
                    .unwrap_or_default(),
            ),
            selected: selected.as_deref() == Some(record.id.as_str()),
        })
        .collect();
    VideoConfigDocument {
        choices,
        vendor,
        selected_provider_id: selected,
        model,
        verified,
        status,
    }
}

fn mask_key(key: &str) -> String {
    let key = key.trim();
    let chars: Vec<char> = key.chars().collect();
    if chars.len() <= 4 {
        return "••••".to_string();
    }
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("••••{tail}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::secrets::MemorySecretBackend;
    use std::sync::Arc;

    fn store_at(dir: &std::path::Path) -> SettingsStore {
        SettingsStore::open_at(
            &dir.join("settings.db"),
            Arc::new(MemorySecretBackend::new()),
        )
        .unwrap()
    }

    fn provider(store: &SettingsStore, id: &str, name: &str, url: &str, key: &str) {
        store
            .upsert_personal_provider(&PersonalProviderRecord {
                id: id.to_string(),
                name: name.to_string(),
                url: url.to_string(),
                model: "m".to_string(),
                protocol: "openai".to_string(),
                active: false,
            })
            .unwrap();
        if !key.is_empty() {
            store.set_personal_api_key(id, key).unwrap();
        }
    }

    #[test]
    fn qwen_and_volcengine_keys_are_the_video_choices() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_at(dir.path());
        provider(
            &store,
            "qwen",
            "通义千问",
            "https://dashscope.aliyuncs.com/compatible-mode/v1",
            "sk-qwen-1234",
        );
        provider(
            &store,
            "ark",
            "火山方舟",
            "https://ark.cn-beijing.volces.com/api/v3",
            "ark-key-9876",
        );
        provider(
            &store,
            "deepseek",
            "DeepSeek",
            "https://api.deepseek.com/v1",
            "sk-ds",
        );
        provider(
            &store,
            "empty-qwen",
            "没钥匙",
            "https://dashscope.aliyuncs.com/compatible-mode/v1",
            "",
        );

        let doc = video_config_from_store(&store).unwrap();
        let mut ids: Vec<_> = doc
            .choices
            .iter()
            .map(|choice| choice.provider_id.as_str())
            .collect();
        ids.sort();
        assert_eq!(ids, ["ark", "qwen"]);
        let qwen = doc
            .choices
            .iter()
            .find(|choice| choice.provider_id == "qwen")
            .unwrap();
        let ark = doc
            .choices
            .iter()
            .find(|choice| choice.provider_id == "ark")
            .unwrap();
        assert_eq!(qwen.vendor, "happywan");
        assert_eq!(ark.vendor, "seedance");
        assert!(doc.selected_provider_id.is_none());
        assert!(!doc.verified);
    }

    #[test]
    fn selecting_a_provider_is_the_one_saved_choice() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_at(dir.path());
        provider(
            &store,
            "qwen",
            "通义千问",
            "https://dashscope.aliyuncs.com/compatible-mode/v1",
            "sk-qwen-1234",
        );
        provider(
            &store,
            "ark",
            "火山方舟",
            "https://ark.cn-beijing.volces.com/api/v3",
            "ark-key-9876",
        );

        let picked = select_video_provider_in(&store, "ark").unwrap();
        assert_eq!(picked.selected_provider_id.as_deref(), Some("ark"));
        assert_eq!(picked.vendor.as_deref(), Some("seedance"));
        assert!(!picked.verified);
        assert!(picked
            .choices
            .iter()
            .any(|choice| choice.provider_id == "ark" && choice.selected));

        store.set_meta(META_VERIFIED, "1").unwrap();
        let again = select_video_provider_in(&store, "ark").unwrap();
        assert!(again.verified);

        let switched = select_video_provider_in(&store, "qwen").unwrap();
        assert!(!switched.verified);
        assert_eq!(switched.vendor.as_deref(), Some("happywan"));

        let speed = set_video_model_in(&store, VIDEO_MODEL_HAPPYWAN_PRIME).unwrap();
        assert_eq!(speed.model, VIDEO_MODEL_HAPPYWAN_PRIME);
        invalidate_video_verification(&store, "qwen");
        assert!(!video_config_from_store(&store).unwrap().verified);
    }

    #[test]
    fn a_skill_declares_video_in_its_frontmatter() {
        assert!(skill_markdown_needs_video(
            "---\nname: clip\nneeds: video\n---\n"
        ));
        assert!(skill_markdown_needs_video(
            "---\nneeds: [video, other]\n---\n"
        ));
        assert!(!skill_markdown_needs_video(
            "---\nname: notes\n---\nneeds: video\n"
        ));
        assert!(!skill_markdown_needs_video("# 做视频\n"));
    }

    #[test]
    fn dashscope_is_happywan_and_ark_is_seedance() {
        assert_eq!(
            video_vendor_for_url("https://dashscope.aliyuncs.com/compatible-mode/v1"),
            Some("happywan")
        );
        assert_eq!(
            video_vendor_for_url("https://ark.cn-beijing.volces.com/api/v3"),
            Some("seedance")
        );
        assert_eq!(video_vendor_for_url("https://api.deepseek.com/v1"), None);
        assert_eq!(
            video_vendor_for_url("https://coding.dashscope.aliyuncs.com/v1"),
            None
        );
        assert_eq!(
            video_vendor_for_url("https://ark.cn-beijing.volces.com/api/coding/v3"),
            None
        );
    }

    #[test]
    fn qwen_coding_stays_for_code_while_seedance_is_the_video_key() {
        let dir = tempfile::tempdir().unwrap();
        let store = store_at(dir.path());
        provider(
            &store,
            "qwen-coding",
            "通义千问",
            "https://coding.dashscope.aliyuncs.com/v1",
            "sk-coding-1234",
        );
        provider(
            &store,
            "ark",
            "火山方舟",
            "https://ark.cn-beijing.volces.com/api/v3",
            "ark-key-9876",
        );

        let doc = video_config_from_store(&store).unwrap();
        assert_eq!(
            doc.choices
                .iter()
                .map(|choice| choice.provider_id.as_str())
                .collect::<Vec<_>>(),
            ["ark"]
        );
        let picked = select_video_provider_in(&store, "ark").unwrap();
        assert_eq!(picked.vendor.as_deref(), Some("seedance"));
        assert!(select_video_provider_in(&store, "qwen-coding").is_err());
    }
}
