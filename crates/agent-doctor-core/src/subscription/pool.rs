//! Named subscription accounts stored on this computer (team edition).
//!
//! Login files and Gemini keys stay in per-account directories and the local
//! secrets file. They are not written into the global Codex or Claude account files.

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

use crate::edition::{product_edition, ProductEdition};
use crate::store::{open_settings_store, SettingsStore};

const META_KEY: &str = "team.subscription.accounts";

/// Account this computer logged in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportedSubscription {
    pub name: String,
    pub remaining: i64,
    pub expires_at: String,
    /// This account is turned off.
    #[serde(default)]
    pub disabled: bool,
    /// Optional per-checkout ceiling. Absent means this run may use the remaining quota.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cap: Option<i64>,
    /// Who currently holds the account. Empty when it is free.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holder: Option<String>,
    /// `host:port` for this sandbox. Absent means the run uses this computer's network.
    /// Not sent on a quota report.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<String>,
    /// `claude-code`, `codex`, `gemini`, or `gemini-cloud`. Empty on rows saved before this field existed.
    #[serde(default)]
    pub runtime: String,
    /// False until this computer has reported a real remaining amount.
    #[serde(default = "quota_is_known")]
    pub quota_known: bool,
}

fn quota_is_known() -> bool {
    true
}

/// One row of the team provider pool list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SubscriptionPoolRow {
    pub name: String,
    pub remaining: i64,
    pub expires_at: String,
    pub disabled: bool,
    pub holder: String,
    pub cap: Option<i64>,
    /// Bound egress `host:port`. Empty when this sandbox uses the computer's own network.
    #[serde(default)]
    pub proxy: String,
    #[serde(default)]
    pub runtime: String,
    #[serde(default = "quota_is_known")]
    pub quota_known: bool,
}

pub fn team_pool_build() -> bool {
    product_edition() == ProductEdition::Team
}

fn normalize_account(account: ReportedSubscription) -> Result<ReportedSubscription> {
    let name = account.name.trim();
    let expires_at = account.expires_at.trim();
    if name.is_empty() || name.chars().count() > 64 {
        bail!("订阅号名字无效");
    }
    if expires_at.is_empty() || expires_at.chars().count() > 64 {
        bail!("订阅号有效期无效");
    }
    if account.remaining < 0 {
        bail!("订阅号剩余额度无效");
    }
    let holder = account
        .holder
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let proxy = normalize_proxy(account.proxy)?;
    if let Some(cap) = account.cap {
        if cap < 0 {
            bail!("一次上限无效");
        }
    }
    Ok(ReportedSubscription {
        name: name.to_string(),
        remaining: account.remaining,
        expires_at: expires_at.to_string(),
        disabled: account.disabled,
        cap: account.cap,
        holder,
        proxy,
        runtime: normalize_runtime(&account.runtime),
        quota_known: account.quota_known,
    })
}

pub fn load_reported_subscriptions() -> Result<Vec<ReportedSubscription>> {
    if !team_pool_build() {
        return Ok(Vec::new());
    }
    let store = open_settings_store()?;
    load_reported_subscriptions_from(&store)
}

pub fn load_reported_subscriptions_from(
    store: &SettingsStore,
) -> Result<Vec<ReportedSubscription>> {
    let Some(raw) = store.meta_get(META_KEY)? else {
        return Ok(Vec::new());
    };
    let parsed = serde_json::from_str::<Vec<ReportedSubscription>>(&raw).unwrap_or_default();
    Ok(parsed
        .into_iter()
        .filter_map(|account| normalize_account(account).ok())
        .collect())
}

pub fn remember_reported_subscription(account: ReportedSubscription) -> Result<()> {
    if !team_pool_build() {
        bail!("订阅号上报只在团队版里");
    }
    let store = open_settings_store()?;
    remember_reported_subscription_in(&store, account)
}

pub fn remember_reported_subscription_in(
    store: &SettingsStore,
    account: ReportedSubscription,
) -> Result<()> {
    let account = normalize_account(account)?;
    let mut accounts = load_reported_subscriptions_from(store)?;
    if let Some(existing) = accounts.iter_mut().find(|item| item.name == account.name) {
        existing.remaining = account.remaining;
        existing.expires_at = account.expires_at;
        if !account.runtime.is_empty() {
            existing.runtime = account.runtime;
        }
    } else {
        accounts.push(account);
    }
    save_reported_subscriptions(store, &accounts)
}

pub fn list_subscription_pool() -> Result<Vec<SubscriptionPoolRow>> {
    if !team_pool_build() {
        return Ok(Vec::new());
    }
    let store = open_settings_store()?;
    Ok(list_subscription_pool_from(&store))
}

pub fn list_subscription_pool_from(store: &SettingsStore) -> Vec<SubscriptionPoolRow> {
    load_reported_subscriptions_from(store)
        .unwrap_or_default()
        .into_iter()
        .map(pool_row)
        .collect()
}

pub fn set_subscription_disabled(name: &str, disabled: bool) -> Result<SubscriptionPoolRow> {
    if !team_pool_build() {
        bail!("订阅号号池只在团队版里");
    }
    let store = open_settings_store()?;
    set_subscription_disabled_in(&store, name, disabled)
}

pub fn set_subscription_disabled_in(
    store: &SettingsStore,
    name: &str,
    disabled: bool,
) -> Result<SubscriptionPoolRow> {
    update_subscription(store, name, |account| {
        account.disabled = disabled;
    })
}

pub fn reclaim_subscription(name: &str) -> Result<SubscriptionPoolRow> {
    if !team_pool_build() {
        bail!("订阅号号池只在团队版里");
    }
    let store = open_settings_store()?;
    reclaim_subscription_in(&store, name)
}

pub fn reclaim_subscription_in(store: &SettingsStore, name: &str) -> Result<SubscriptionPoolRow> {
    update_subscription(store, name, |account| {
        account.holder = None;
    })
}

pub fn set_subscription_cap(name: &str, cap: Option<i64>) -> Result<SubscriptionPoolRow> {
    if !team_pool_build() {
        bail!("订阅号号池只在团队版里");
    }
    let store = open_settings_store()?;
    set_subscription_cap_in(&store, name, cap)
}

pub fn set_subscription_cap_in(
    store: &SettingsStore,
    name: &str,
    cap: Option<i64>,
) -> Result<SubscriptionPoolRow> {
    if let Some(cap) = cap {
        if cap < 0 {
            bail!("一次上限无效");
        }
    }
    update_subscription(store, name, |account| {
        account.cap = cap.filter(|value| *value > 0);
    })
}

pub fn set_subscription_proxy(name: &str, proxy: Option<String>) -> Result<SubscriptionPoolRow> {
    if !team_pool_build() {
        bail!("订阅号号池只在团队版里");
    }
    let store = open_settings_store()?;
    set_subscription_proxy_in(&store, name, proxy)
}

pub fn set_subscription_proxy_in(
    store: &SettingsStore,
    name: &str,
    proxy: Option<String>,
) -> Result<SubscriptionPoolRow> {
    let proxy = normalize_proxy(proxy)?;
    update_subscription(store, name, |account| {
        account.proxy = proxy;
    })
}

/// Accept `1.2.3.4:8080` or `http://1.2.3.4:8080`. Empty clears the binding.
fn normalize_runtime(runtime: &str) -> String {
    match runtime.trim() {
        "claude-code" | "codex" | "gemini" | "gemini-cloud" => runtime.trim().to_string(),
        _ => String::new(),
    }
}

fn normalize_proxy(proxy: Option<String>) -> Result<Option<String>> {
    let Some(proxy) = proxy else {
        return Ok(None);
    };
    let text = proxy.trim();
    if text.is_empty() {
        return Ok(None);
    }
    if text.chars().count() > 200 {
        bail!("要写成地址加端口，例如 1.2.3.4:8080。");
    }
    let without_scheme = text
        .strip_prefix("https://")
        .or_else(|| text.strip_prefix("http://"))
        .unwrap_or(text);
    if without_scheme.contains('@') || without_scheme.contains('/') || without_scheme.contains(' ')
    {
        bail!("要写成地址加端口，例如 1.2.3.4:8080。");
    }
    let (host, port) = split_proxy_host_port(without_scheme)?;
    if host.is_empty() || port == 0 {
        bail!("要写成地址加端口，例如 1.2.3.4:8080。");
    }
    Ok(Some(format!("{host}:{port}")))
}

fn split_proxy_host_port(text: &str) -> Result<(String, u16)> {
    let invalid = || anyhow::anyhow!("要写成地址加端口，例如 1.2.3.4:8080。");
    if let Some(rest) = text.strip_prefix('[') {
        let Some((host, port_part)) = rest.split_once(']') else {
            bail!("要写成地址加端口，例如 1.2.3.4:8080。");
        };
        let Some(port) = port_part.strip_prefix(':') else {
            return Err(invalid());
        };
        let port: u16 = port.parse().map_err(|_| invalid())?;
        if host.is_empty() {
            return Err(invalid());
        }
        return Ok((format!("[{host}]"), port));
    }
    let Some((host, port)) = text.rsplit_once(':') else {
        return Err(invalid());
    };
    if host.is_empty() || host.contains(':') {
        return Err(invalid());
    }
    let port: u16 = port.parse().map_err(|_| invalid())?;
    Ok((host.to_string(), port))
}

fn update_subscription(
    store: &SettingsStore,
    name: &str,
    change: impl FnOnce(&mut ReportedSubscription),
) -> Result<SubscriptionPoolRow> {
    let name = name.trim();
    let mut accounts = load_reported_subscriptions_from(store)?;
    let Some(account) = accounts.iter_mut().find(|item| item.name == name) else {
        bail!("号池里没有这个订阅号");
    };
    change(account);
    let row = pool_row(account.clone());
    save_reported_subscriptions(store, &accounts)?;
    Ok(row)
}

fn pool_row(account: ReportedSubscription) -> SubscriptionPoolRow {
    SubscriptionPoolRow {
        name: account.name,
        remaining: account.remaining,
        expires_at: account.expires_at,
        disabled: account.disabled,
        holder: account.holder.unwrap_or_default(),
        cap: account.cap,
        proxy: account.proxy.unwrap_or_default(),
        runtime: account.runtime,
        quota_known: account.quota_known,
    }
}

pub fn forget_reported_subscription(name: &str) -> Result<()> {
    if !team_pool_build() {
        bail!("订阅号上报只在团队版里");
    }
    let store = open_settings_store()?;
    forget_reported_subscription_in(&store, name)
}

pub fn forget_reported_subscription_in(store: &SettingsStore, name: &str) -> Result<()> {
    let name = name.trim();
    let _ = store.delete_subscription_gemini_secret(name);
    let accounts = load_reported_subscriptions_from(store)?
        .into_iter()
        .filter(|account| account.name != name)
        .collect::<Vec<_>>();
    save_reported_subscriptions(store, &accounts)
}

fn save_reported_subscriptions(
    store: &SettingsStore,
    accounts: &[ReportedSubscription],
) -> Result<()> {
    store.meta_set(META_KEY, &serde_json::to_string(accounts)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::secrets::MemorySecretBackend;
    use crate::store::SettingsStore;
    use std::sync::Arc;

    fn account(name: &str, remaining: i64) -> ReportedSubscription {
        ReportedSubscription {
            name: name.into(),
            remaining,
            expires_at: "2026-12-01T00:00:00Z".into(),
            disabled: false,
            cap: None,
            holder: None,
            proxy: None,
            runtime: String::new(),
            quota_known: true,
        }
    }

    #[test]
    fn personal_build_refuses_to_record_an_account() {
        if team_pool_build() {
            return;
        }
        let err = remember_reported_subscription(account("甲", 1)).unwrap_err();
        assert!(err.to_string().contains("团队版"));
        assert!(load_reported_subscriptions().unwrap().is_empty());
    }

    #[test]
    fn stored_accounts_roundtrip_without_login_fields() {
        let dir = tempfile::tempdir().unwrap();
        let store = SettingsStore::open_at(
            &dir.path().join("settings.db"),
            Arc::new(MemorySecretBackend::new()),
        )
        .unwrap();
        remember_reported_subscription_in(&store, account("甲", 8)).unwrap();
        remember_reported_subscription_in(&store, account("甲", 4)).unwrap();
        let loaded = load_reported_subscriptions_from(&store).unwrap();
        assert_eq!(loaded, vec![account("甲", 4)]);
        let raw = store.meta_get(META_KEY).unwrap().unwrap();
        assert!(!raw.to_ascii_lowercase().contains("token"));
        assert!(!raw.to_ascii_lowercase().contains("api_key"));
        forget_reported_subscription_in(&store, "甲").unwrap();
        assert!(load_reported_subscriptions_from(&store).unwrap().is_empty());
    }

    #[test]
    fn pool_admin_keeps_a_later_quota_report() {
        let dir = tempfile::tempdir().unwrap();
        let store = SettingsStore::open_at(
            &dir.path().join("settings.db"),
            Arc::new(MemorySecretBackend::new()),
        )
        .unwrap();
        remember_reported_subscription_in(&store, account("甲", 8)).unwrap();
        set_subscription_disabled_in(&store, "甲", true).unwrap();
        set_subscription_cap_in(&store, "甲", Some(3)).unwrap();
        let mut accounts = load_reported_subscriptions_from(&store).unwrap();
        accounts[0].holder = Some("这台电脑".into());
        save_reported_subscriptions(&store, &accounts).unwrap();
        remember_reported_subscription_in(&store, account("甲", 2)).unwrap();
        let row = reclaim_subscription_in(&store, "甲").unwrap();
        assert!(row.disabled);
        assert_eq!(row.remaining, 2);
        assert_eq!(row.cap, Some(3));
        assert_eq!(row.holder, "");
    }

    #[test]
    fn proxy_binding_stays_on_the_account_and_off_the_report() {
        let dir = tempfile::tempdir().unwrap();
        let store = SettingsStore::open_at(
            &dir.path().join("settings.db"),
            Arc::new(MemorySecretBackend::new()),
        )
        .unwrap();
        remember_reported_subscription_in(&store, account("甲", 8)).unwrap();
        let row =
            set_subscription_proxy_in(&store, "甲", Some("http://1.2.3.4:8080".into())).unwrap();
        assert_eq!(row.proxy, "1.2.3.4:8080");
        remember_reported_subscription_in(&store, account("甲", 2)).unwrap();
        let row = list_subscription_pool_from(&store)
            .into_iter()
            .next()
            .unwrap();
        assert_eq!(row.remaining, 2);
        assert_eq!(row.proxy, "1.2.3.4:8080");
        let cleared = set_subscription_proxy_in(&store, "甲", None).unwrap();
        assert_eq!(cleared.proxy, "");
        let err = set_subscription_proxy_in(&store, "甲", Some("1.2.3.4".into())).unwrap_err();
        assert!(err.to_string().contains("1.2.3.4:8080"));
    }
}
