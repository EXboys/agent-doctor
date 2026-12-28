//! Secret storage for live duplex vendor API keys.
//!
//! Keys are stored through `agent-doctor-core`'s secret backend (`secrets.json`
//! on Unix with mode 0600, DPAPI on Windows) and never written into
//! `live-prefs.json` or returned to the webview.

use agent_doctor_core::store::secrets::default_secret_backend;
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

pub const VENDOR_DOUBAO: &str = "doubao";
pub const VENDOR_QWEN: &str = "qwen";
pub const VENDOR_GEMINI: &str = "gemini";
pub const VENDOR_OPENAI: &str = "openai";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveKeyStatus {
    pub doubao: bool,
    pub qwen: bool,
    pub gemini: bool,
    pub openai: bool,
}

pub fn live_api_key_account(vendor: &str) -> Result<String> {
    let normalized = vendor.trim().to_ascii_lowercase();
    match normalized.as_str() {
        VENDOR_DOUBAO | VENDOR_QWEN | VENDOR_GEMINI | VENDOR_OPENAI => {
            Ok(format!("live.{normalized}.api_key"))
        }
        _ => bail!("unsupported live vendor: {vendor}"),
    }
}

pub fn load_live_api_key(vendor: &str) -> Option<String> {
    let account = live_api_key_account(vendor).ok()?;
    default_secret_backend()
        .get(&account)
        .ok()
        .flatten()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

pub fn save_live_api_key(vendor: &str, api_key: &str) -> Result<LiveKeyStatus> {
    let account = live_api_key_account(vendor)?;
    let trimmed = api_key.trim();
    let backend = default_secret_backend();
    if trimmed.is_empty() {
        backend.delete(&account)?;
    } else {
        backend.set(&account, trimmed)?;
    }
    Ok(live_key_status())
}

pub fn live_key_status() -> LiveKeyStatus {
    LiveKeyStatus {
        doubao: load_live_api_key(VENDOR_DOUBAO).is_some(),
        qwen: load_live_api_key(VENDOR_QWEN).is_some(),
        gemini: load_live_api_key(VENDOR_GEMINI).is_some(),
        openai: load_live_api_key(VENDOR_OPENAI).is_some(),
    }
}
