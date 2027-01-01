//! Browser login for TeamUps (device code → open site → poll → save license).

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

use crate::store::{default_teamups_base_url, open_settings_store, SkillsSourceKind};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TeamupsLoginStart {
    pub device_code: String,
    pub user_code: String,
    pub verification_url: String,
    pub interval_sec: u64,
    pub expires_in_sec: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeamupsLoginPollStatus {
    Pending,
    Approved,
    Expired,
    Denied,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TeamupsLoginPoll {
    pub status: TeamupsLoginPollStatus,
    #[serde(default)]
    pub packs: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TeamupsAccountStatus {
    pub base_url: String,
    pub signed_in: bool,
    /// Stable account identifier across devices signed into the same TeamUps account.
    #[serde(default)]
    pub account_id: Option<String>,
    /// Website account name (WeChat nickname, email, or phone).
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub pack_count: u32,
    #[serde(default)]
    pub packs: Vec<String>,
    #[serde(default)]
    pub official: Option<TeamupsOfficialStatus>,
    /// Built-in agent channel (`/api/v1/agent`): monthly free calls, independent
    /// of the official chat line's trial/member balance.
    #[serde(default)]
    pub agent: Option<TeamupsAgentStatus>,
    /// Official live duplex. `enabled` is true only when this account is granted
    /// and the server switch and pool are ready.
    #[serde(default)]
    pub live: Option<TeamupsLiveStatus>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TeamupsLiveStatus {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub granted: bool,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default, alias = "monthlySeconds")]
    pub monthly_seconds: u32,
    #[serde(default, alias = "secondsLeft")]
    pub seconds_left: u32,
    #[serde(default, alias = "resetDate")]
    pub reset_date: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TeamupsAgentStatus {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default, alias = "callsLeft")]
    pub calls_left: u32,
    #[serde(default, alias = "monthlyCalls")]
    pub monthly_calls: u32,
    #[serde(default, alias = "resetDate")]
    pub reset_date: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TeamupsOfficialStatus {
    pub active: bool,
    pub via: String,
    #[serde(default, alias = "trialCallsLeft")]
    pub trial_calls_left: u32,
    #[serde(alias = "memberUntil")]
    pub member_until: Option<String>,
    #[serde(default, alias = "tokenCap")]
    pub token_cap: u64,
    #[serde(default, alias = "tokensUsed")]
    pub tokens_used: u64,
    #[serde(default, alias = "tokensRemaining")]
    pub tokens_remaining: u64,
    #[serde(default, alias = "tokensSaved")]
    pub tokens_saved: u64,
    #[serde(default, alias = "tokensBefore")]
    pub tokens_before: u64,
    pub period: Option<String>,
}

pub(crate) fn mall_base_url() -> Result<String> {
    let store = open_settings_store()?;
    let configured = store.get_skills_source_settings()?;
    let kind = configured.source.unwrap_or(SkillsSourceKind::Teamups);
    if matches!(kind, SkillsSourceKind::Teamups | SkillsSourceKind::Custom) {
        if let Some(url) = configured
            .base_url
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            return Ok(url.trim_end_matches('/').to_string());
        }
    }
    Ok(default_teamups_base_url())
}

/// Local credentials used to keep the built-in TeamUps model service present
/// for people who signed in before that service was introduced.
pub(crate) fn saved_teamups_provider_credentials() -> Result<Option<(String, String)>> {
    let store = open_settings_store()?;
    let license = store
        .get_teamups_license()?
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    Ok(license.map(|license| {
        (
            mall_base_url().unwrap_or_else(|_| default_teamups_base_url()),
            license,
        )
    }))
}

/// Error bodies from the site's HTML 404 page are useless to show; keep JSON/text short.
pub(crate) fn error_body(body: &str) -> String {
    let trimmed = body.trim();
    if trimmed.starts_with('<') {
        return "(html page)".to_string();
    }
    trimmed.chars().take(300).collect()
}

pub(crate) fn http_client() -> Result<reqwest::blocking::Client> {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .context("failed to build TeamUps auth HTTP client")
}

const ACCOUNT_STATUS_CACHE_KEY: &str = "teamups_account_status_cache";

/// Account status is read while the provider list is on screen. Give `/doctor/me`
/// (which returns 365-day token history) enough headroom for proxy routes, and
/// fall back to the cached status on transient network timeouts.
fn status_http_client() -> Result<reqwest::blocking::Client> {
    reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(15))
        .build()
        .context("failed to build TeamUps status HTTP client")
}

/// Start device login; caller opens `verification_url` in the system browser.
pub fn start_teamups_login() -> Result<TeamupsLoginStart> {
    let base = mall_base_url()?;
    let url = format!("{base}/api/v1/doctor/device/start");
    let resp = http_client()?
        .post(&url)
        .header("Accept", "application/json")
        .send()
        .with_context(|| format!("POST {url}"))?;
    let status = resp.status();
    let body_text = resp.text().unwrap_or_default();
    if !status.is_success() {
        bail!(
            "TeamUps login start failed ({status}): {}",
            error_body(&body_text)
        );
    }
    let body: Value =
        serde_json::from_str(&body_text).context("invalid TeamUps device start JSON")?;
    let device_code = body
        .get("deviceCode")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .context("device start missing deviceCode")?
        .to_string();
    let user_code = body
        .get("userCode")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let verification_url = body
        .get("verificationUriComplete")
        .or_else(|| body.get("verificationUri"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .context("device start missing verification URL")?
        .to_string();
    let interval_sec = body
        .get("interval")
        .and_then(Value::as_u64)
        .unwrap_or(3)
        .max(1);
    let expires_in_sec = body.get("expiresIn").and_then(Value::as_u64).unwrap_or(900);
    Ok(TeamupsLoginStart {
        device_code,
        user_code,
        verification_url,
        interval_sec,
        expires_in_sec,
    })
}

/// One poll tick. On approved, persists license locally.
pub fn poll_teamups_login(device_code: &str) -> Result<TeamupsLoginPoll> {
    let device_code = device_code.trim();
    if device_code.is_empty() {
        bail!("device code must not be empty");
    }
    let base = mall_base_url()?;
    let url = format!("{base}/api/v1/doctor/device/poll");
    let resp = http_client()?
        .post(&url)
        .header("Accept", "application/json")
        .json(&serde_json::json!({ "deviceCode": device_code }))
        .send()
        .with_context(|| format!("POST {url}"))?;
    let status = resp.status();
    let body_text = resp.text().unwrap_or_default();
    if !status.is_success() {
        bail!(
            "TeamUps login poll failed ({status}): {}",
            error_body(&body_text)
        );
    }
    let body: Value =
        serde_json::from_str(&body_text).context("invalid TeamUps device poll JSON")?;
    let poll_status = body
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("expired");
    match poll_status {
        "pending" => Ok(TeamupsLoginPoll {
            status: TeamupsLoginPollStatus::Pending,
            packs: Vec::new(),
        }),
        "denied" => Ok(TeamupsLoginPoll {
            status: TeamupsLoginPollStatus::Denied,
            packs: Vec::new(),
        }),
        "expired" => Ok(TeamupsLoginPoll {
            status: TeamupsLoginPollStatus::Expired,
            packs: Vec::new(),
        }),
        "approved" => {
            let license = body
                .get("license")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .context("approved login missing license")?;
            let packs = body
                .get("packs")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let store = open_settings_store()?;
            store.set_teamups_license(license)?;
            let _ = crate::setup::ensure_teamups_official_provider(&base, license);
            Ok(TeamupsLoginPoll {
                status: TeamupsLoginPollStatus::Approved,
                packs,
            })
        }
        other => bail!("unknown TeamUps login status: {other}"),
    }
}

pub fn teamups_account_status() -> Result<TeamupsAccountStatus> {
    let store = open_settings_store()?;
    let base_url = mall_base_url()?;
    let Some(license) = store
        .get_teamups_license()?
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
    else {
        let _ = store.set_meta(ACCOUNT_STATUS_CACHE_KEY, "");
        return Ok(TeamupsAccountStatus {
            base_url,
            signed_in: false,
            account_id: None,
            name: None,
            pack_count: 0,
            packs: Vec::new(),
            official: None,
            agent: None,
            live: None,
        });
    };

    let url = format!("{base_url}/api/v1/doctor/me");
    let resp = match status_http_client().and_then(|client| {
        client
            .get(&url)
            .header("Accept", "application/json")
            .header("Authorization", format!("Bearer {license}"))
            .send()
            .with_context(|| format!("GET {url}"))
    }) {
        Ok(resp) => resp,
        Err(_) => return Ok(cached_or_signed_in_account_status(&store, base_url)),
    };
    let status = resp.status();
    let body_text = resp.text().unwrap_or_default();
    if status.as_u16() == 401 || status.as_u16() == 403 {
        let _ = store.clear_teamups_license();
        let _ = store.set_meta(ACCOUNT_STATUS_CACHE_KEY, "");
        let _ = crate::setup::delete_personal_provider(crate::setup::TEAMUPS_OFFICIAL_PROVIDER_ID);
        return Ok(TeamupsAccountStatus {
            base_url,
            signed_in: false,
            account_id: None,
            name: None,
            pack_count: 0,
            packs: Vec::new(),
            official: None,
            agent: None,
            live: None,
        });
    }
    if !status.is_success() {
        return Ok(cached_or_signed_in_account_status(&store, base_url));
    }
    let Ok(body) = serde_json::from_str::<Value>(&body_text) else {
        return Ok(cached_or_signed_in_account_status(&store, base_url));
    };
    let packs = body
        .get("packs")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let official = body
        .get("official")
        .cloned()
        .and_then(|value| serde_json::from_value(value).ok());
    let agent = body
        .get("agent")
        .cloned()
        .and_then(|value| serde_json::from_value(value).ok());
    let live = body
        .get("live")
        .cloned()
        .and_then(|value| serde_json::from_value(value).ok());
    let name = body
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let account_id = extract_account_id(&body).or_else(|| name.clone());
    let fresh = TeamupsAccountStatus {
        base_url,
        signed_in: true,
        account_id,
        name,
        pack_count: packs.len() as u32,
        packs,
        official,
        agent,
        live,
    };
    if let Ok(serialized) = serde_json::to_string(&fresh) {
        let _ = store.set_meta(ACCOUNT_STATUS_CACHE_KEY, &serialized);
    }
    Ok(fresh)
}

fn cached_or_signed_in_account_status(
    store: &crate::store::SettingsStore,
    base_url: String,
) -> TeamupsAccountStatus {
    if let Ok(Some(raw)) = store.get_meta(ACCOUNT_STATUS_CACHE_KEY) {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            if let Ok(mut cached) = serde_json::from_str::<TeamupsAccountStatus>(trimmed) {
                cached.base_url = base_url;
                cached.signed_in = true;
                return cached;
            }
        }
    }
    TeamupsAccountStatus {
        base_url,
        signed_in: true,
        account_id: None,
        name: None,
        pack_count: 0,
        packs: Vec::new(),
        official: None,
        agent: None,
        live: None,
    }
}

fn extract_account_id(body: &Value) -> Option<String> {
    for key in ["id", "userId", "user_id", "accountId", "account_id"] {
        if let Some(val) = body.get(key) {
            if let Some(s) = val.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                return Some(s.to_string());
            }
            if let Some(n) = val.as_u64() {
                return Some(n.to_string());
            }
            if let Some(n) = val.as_i64() {
                return Some(n.to_string());
            }
        }
    }
    None
}

/// Fast local read of `(base_url, account_key)` from `settings.db` without a network call.
/// Used by `agent-doctor-cluster` so devices signed into the same TeamUps account derive
/// the exact same LAN cluster namespace even when offline.
pub fn cached_teamups_account_identity() -> Option<(String, String)> {
    let store = open_settings_store().ok()?;
    let _license = store
        .get_teamups_license()
        .ok()?
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())?;
    let base_url = mall_base_url().unwrap_or_else(|_| default_teamups_base_url());
    let raw = store.get_meta(ACCOUNT_STATUS_CACHE_KEY).ok()??;
    let cached: TeamupsAccountStatus = serde_json::from_str(raw.trim()).ok()?;
    let key = cached
        .account_id
        .or(cached.name)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())?;
    Some((base_url, key))
}

/// One signed dictation socket. `kind` is `spark_v2`, `spark_v1`, or `classic`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamupsIatUrl {
    pub kind: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamupsVoiceTicket {
    pub app_id: String,
    /// Best service first.
    pub iat: Vec<TeamupsIatUrl>,
    pub tts_url: String,
}

/// Signed iFlytek sockets from the TeamUps server. The API secret stays there.
pub fn teamups_voice_ticket() -> Result<TeamupsVoiceTicket> {
    let Some((base, license)) = saved_teamups_provider_credentials()? else {
        bail!("cloud_unready");
    };
    let url = format!("{base}/api/v1/doctor/voice");
    let resp = status_http_client()?
        .get(&url)
        .header("Accept", "application/json")
        .header("Authorization", format!("Bearer {license}"))
        .send()
        .context("cloud_down")?;
    let status = resp.status();
    let body = resp.text().unwrap_or_default();
    if status.as_u16() == 401 || status.as_u16() == 403 || status.as_u16() == 503 {
        bail!("cloud_unready");
    }
    if !status.is_success() {
        bail!("cloud_down");
    }
    let value: Value = serde_json::from_str(&body).context("cloud_down")?;
    if value.get("error").and_then(Value::as_str) == Some("cloud_unready") {
        bail!("cloud_unready");
    }
    let app_id = value
        .get("appId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let iat: Vec<TeamupsIatUrl> = value
        .get("iat")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let kind = item.get("kind")?.as_str()?.trim().to_string();
                    let url = item.get("url")?.as_str()?.trim().to_string();
                    (!kind.is_empty() && url.starts_with("wss://"))
                        .then_some(TeamupsIatUrl { kind, url })
                })
                .collect()
        })
        .unwrap_or_default();
    let tts_url = value
        .get("ttsUrl")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if app_id.is_empty() || iat.is_empty() || !tts_url.starts_with("wss://") {
        bail!("cloud_unready");
    }
    Ok(TeamupsVoiceTicket {
        app_id,
        iat,
        tts_url,
    })
}

pub fn sign_out_teamups() -> Result<TeamupsAccountStatus> {
    let store = open_settings_store()?;
    store.clear_teamups_license()?;
    let _ = store.set_meta(ACCOUNT_STATUS_CACHE_KEY, "");
    let _ = crate::setup::delete_personal_provider(crate::setup::TEAMUPS_OFFICIAL_PROVIDER_ID);
    crate::remote::clear_account_peers();
    teamups_account_status()
}

#[cfg(test)]
mod tests {
    use super::TeamupsOfficialStatus;

    #[test]
    fn official_status_reads_api_camel_case_and_serializes_for_desktop() {
        let status: TeamupsOfficialStatus = serde_json::from_value(serde_json::json!({
            "active": true,
            "via": "member",
            "trialCallsLeft": 2,
            "memberUntil": "2026-11-05T00:00:00.000Z",
            "tokenCap": 6_000_000,
            "tokensUsed": 125,
            "tokensRemaining": 5_999_875,
            "period": "2026-10"
        }))
        .expect("official status should deserialize");
        assert_eq!(status.token_cap, 6_000_000);

        let desktop = serde_json::to_value(status).expect("official status should serialize");
        assert_eq!(desktop["tokens_remaining"], 5_999_875);
        assert!(desktop.get("tokensRemaining").is_none());
    }
}
