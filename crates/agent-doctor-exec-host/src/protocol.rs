//! Loopback JSON protocol for the out-of-process prompt execution host.

use serde::{Deserialize, Serialize};

/// Default loopback port when not written into the discovery file.
pub const EXEC_HOST_DEFAULT_PORT: u16 = 18_766;
/// Marks a stored `permission_resolved` event that the UI itself caused.
pub const ANSWERED_BY_CLIENT: &str = "answered_by_client";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostRequest {
    pub id: String,
    pub method: String,
    #[serde(default)]
    pub params: serde_json::Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostResponse {
    pub id: String,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostPush {
    #[serde(rename = "type")]
    pub kind: String,
    pub channel: String,
    pub payload: serde_json::Value,
}

impl HostPush {
    pub fn turn_event(payload: serde_json::Value) -> Self {
        Self {
            kind: "push".into(),
            channel: "turn".into(),
            payload,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostHello {
    pub version: String,
    pub daemon_port: u16,
}

/// One persisted turn event envelope surfaced to subscribers.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TurnStreamEvent {
    pub seq: u64,
    pub client_run_id: String,
    pub turn_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    pub payload: serde_json::Value,
    pub at_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ActiveTurnRow {
    pub client_run_id: String,
    pub turn_id: String,
    pub runtime: String,
    pub status: String,
    pub started_at_ms: u64,
    pub updated_at_ms: u64,
    pub last_seq: u64,
}

pub mod methods {
    pub const PING: &str = "ping";
    pub const HELLO: &str = "hello";
    pub const START_TURN: &str = "start_turn";
    pub const CANCEL_TURN: &str = "cancel_turn";
    pub const RESOLVE_PERMISSION: &str = "resolve_permission";
    pub const SUBSCRIBE_TURN: &str = "subscribe_turn";
    pub const LIST_ACTIVE_TURNS: &str = "list_active_turns";
    pub const STEER_TURN: &str = "steer_turn";
}
