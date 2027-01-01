//! Official TeamUps live relay adapter.
//!
//! The desktop keeps a License and speaks the normalized live events.
//! Vendor URLs and keys stay on the server. The desktop uses this adapter
//! when `/doctor/me` says this account has official live enabled.

use std::collections::VecDeque;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use serde_json::{json, Value};
use tungstenite::client::IntoClientRequest;
use tungstenite::http::HeaderValue;
use tungstenite::{Error as WsError, Message};

use crate::adapter::LiveAdapter;
use crate::link::send_json;
use crate::net::{connect_ws, Socket};
use crate::types::{LiveClientEvent, LiveRegion, LiveServerEvent};

pub const LIVE_PATH: &str = "/api/v1/live";
pub const ERR_DISABLED: &str = "live_disabled";
pub const ERR_BUSY: &str = "live_busy";
pub const ERR_EXHAUSTED: &str = "live_exhausted";
pub const ERR_UNAVAILABLE: &str = "live_unavailable";
pub const ERR_NETWORK: &str = "live_network";
pub const ERR_OVERSEAS: &str = "live_overseas";
pub const ERR_UNAUTHORIZED: &str = "live_unauthorized";

type Inbox = Arc<Mutex<VecDeque<LiveServerEvent>>>;

#[derive(Debug, Clone)]
pub struct TeamupsLiveConfig {
    pub url: String,
    pub license: String,
    pub region: LiveRegion,
    pub mode: TeamupsLiveMode,
    pub aec: bool,
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeamupsLiveMode {
    Task,
    Agent,
}

impl TeamupsLiveMode {
    fn as_str(self) -> &'static str {
        match self {
            Self::Task => "task",
            Self::Agent => "agent",
        }
    }
}

pub fn official_live_requested() -> bool {
    official_live_enabled()
}

/// True when the signed-in account is allowed to use official live relay.
pub fn official_live_enabled() -> bool {
    official_live_enabled_from(
        agent_doctor_core::teamups_account_status()
            .ok()
            .and_then(|status| status.live)
            .as_ref(),
    )
}

fn official_live_enabled_from(live: Option<&agent_doctor_core::TeamupsLiveStatus>) -> bool {
    live.map(|item| item.enabled).unwrap_or(false)
}

pub fn live_ws_url(http_base: &str) -> String {
    let base = http_base.trim().trim_end_matches('/');
    let (scheme, rest) = if let Some(rest) = base.strip_prefix("https://") {
        ("wss", rest)
    } else if let Some(rest) = base.strip_prefix("http://") {
        ("ws", rest)
    } else if let Some(rest) = base.strip_prefix("wss://") {
        ("wss", rest)
    } else if let Some(rest) = base.strip_prefix("ws://") {
        ("ws", rest)
    } else {
        ("wss", base)
    };
    format!("{scheme}://{rest}{LIVE_PATH}")
}

pub fn teamups_live_auth() -> Result<Option<(String, String)>> {
    let store = agent_doctor_core::open_settings_store()?;
    let Some(license) = store
        .get_teamups_license()?
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    else {
        return Ok(None);
    };
    let base = agent_doctor_core::teamups_account_status()
        .map(|status| status.base_url)
        .unwrap_or_else(|_| agent_doctor_core::default_teamups_base_url());
    Ok(Some((live_ws_url(&base), license)))
}

pub struct TeamupsLiveAdapter {
    config: TeamupsLiveConfig,
    outbound: Option<Sender<LiveClientEvent>>,
    inbox: Inbox,
}

impl TeamupsLiveAdapter {
    pub fn new(config: TeamupsLiveConfig) -> Self {
        Self {
            config,
            outbound: None,
            inbox: Inbox::default(),
        }
    }
}

impl LiveAdapter for TeamupsLiveAdapter {
    fn id(&self) -> &'static str {
        "teamups-live"
    }

    fn region(&self) -> LiveRegion {
        self.config.region
    }

    fn model_led_turns(&self) -> bool {
        true
    }

    fn connect(&mut self) -> Result<()> {
        let mut socket = open_socket(&self.config)?;
        send_json(&mut socket, &start_message(&self.config))
            .map_err(|err| anyhow!(ERR_NETWORK).context(err))?;
        let (tx, rx) = mpsc::channel();
        let inbox = self.inbox.clone();
        thread::Builder::new()
            .name("live-teamups-ws".into())
            .spawn(move || run_loop(socket, rx, inbox))
            .context("failed to spawn teamups live websocket thread")?;
        self.outbound = Some(tx);
        Ok(())
    }

    fn send(&mut self, event: LiveClientEvent) -> Result<()> {
        if let Some(tx) = &self.outbound {
            let _ = tx.send(event);
        }
        Ok(())
    }

    fn poll(&mut self) -> Vec<LiveServerEvent> {
        match self.inbox.lock() {
            Ok(mut guard) => guard.drain(..).collect(),
            Err(_) => Vec::new(),
        }
    }
}

fn start_message(config: &TeamupsLiveConfig) -> Value {
    let mut body = json!({
        "type": "start",
        "region": config.region.as_str(),
        "mode": config.mode.as_str(),
        "aec": config.aec,
    });
    if let Some(session_id) = config.session_id.as_deref().filter(|id| !id.is_empty()) {
        body["sessionId"] = json!(session_id);
    }
    body
}

fn open_socket(config: &TeamupsLiveConfig) -> Result<Socket> {
    let mut request = config
        .url
        .as_str()
        .into_client_request()
        .map_err(|err| anyhow!(ERR_UNAVAILABLE).context(err))?;
    let license = HeaderValue::from_str(&format!("Bearer {}", config.license.trim()))
        .map_err(|err| anyhow!(ERR_UNAUTHORIZED).context(err))?;
    request.headers_mut().insert("Authorization", license);
    connect_ws(request, None).map_err(|err| {
        let code = match err.downcast_ref::<WsError>() {
            Some(WsError::Http(response)) if response.status().as_u16() == 401 => ERR_UNAUTHORIZED,
            Some(WsError::Http(_)) => ERR_UNAVAILABLE,
            _ => ERR_NETWORK,
        };
        anyhow!(code)
    })
}

fn run_loop(mut socket: Socket, rx: Receiver<LiveClientEvent>, inbox: Inbox) {
    let push = |event: LiveServerEvent| {
        if let Ok(mut inbox) = inbox.lock() {
            inbox.push_back(event);
        }
    };
    loop {
        loop {
            match rx.try_recv() {
                Ok(LiveClientEvent::Close) | Err(TryRecvError::Disconnected) => {
                    let _ = send_json(&mut socket, &json!({ "type": "close" }));
                    let _ = socket.close(None);
                    return;
                }
                Ok(event) => {
                    if send_json(&mut socket, &encode_client_event(&event)).is_err() {
                        push(LiveServerEvent::Error {
                            message: ERR_NETWORK.into(),
                            recoverable: true,
                        });
                        return;
                    }
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        match socket.read() {
            Ok(Message::Text(text)) => {
                if let Ok(value) = serde_json::from_str::<Value>(text.as_str()) {
                    for event in decode_server_event(&value) {
                        let fatal = matches!(
                            &event,
                            LiveServerEvent::Error {
                                recoverable: false,
                                ..
                            }
                        );
                        push(event);
                        if fatal {
                            return;
                        }
                    }
                }
            }
            Ok(Message::Close(_)) => {
                push(LiveServerEvent::Error {
                    message: ERR_NETWORK.into(),
                    recoverable: true,
                });
                return;
            }
            Ok(_) => {}
            Err(WsError::Io(err))
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(_) => {
                push(LiveServerEvent::Error {
                    message: ERR_NETWORK.into(),
                    recoverable: true,
                });
                return;
            }
        }
        thread::sleep(Duration::from_millis(5));
    }
}

pub fn encode_client_event(event: &LiveClientEvent) -> Value {
    match event {
        LiveClientEvent::AudioFrame {
            pcm16_16k,
            rms,
            duration_ms,
        } => json!({
            "type": "audio",
            "pcm16": STANDARD.encode(pcm16_16k),
            "rms": rms,
            "durationMs": duration_ms,
        }),
        LiveClientEvent::ScreenFrame {
            jpeg,
            width,
            height,
            frame_id,
        } => json!({
            "type": "screen",
            "jpeg": STANDARD.encode(jpeg),
            "width": width,
            "height": height,
            "frameId": frame_id,
        }),
        LiveClientEvent::MuteChanged { muted } => json!({
            "type": "mute",
            "muted": muted,
        }),
        LiveClientEvent::ToolResult {
            call_id,
            output,
            is_error,
        } => json!({
            "type": "tool_result",
            "callId": call_id,
            "output": output,
            "isError": is_error,
        }),
        LiveClientEvent::SpeakText { text } => json!({
            "type": "speak",
            "text": text,
        }),
        LiveClientEvent::CancelResponse => json!({ "type": "cancel" }),
        LiveClientEvent::Close => json!({ "type": "close" }),
    }
}

pub fn decode_server_event(val: &Value) -> Vec<LiveServerEvent> {
    let Some(kind) = val.get("type").and_then(Value::as_str) else {
        return Vec::new();
    };
    match kind {
        "ready" => vec![LiveServerEvent::SessionReady {
            session_id: val
                .get("sessionId")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
        }],
        "reconnecting" => vec![LiveServerEvent::Reconnecting],
        "user_transcript" => vec![LiveServerEvent::UserTranscript {
            text: val
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            is_final: val.get("final").and_then(Value::as_bool).unwrap_or(false),
        }],
        "assistant_transcript" => vec![LiveServerEvent::AssistantTranscript {
            text: val
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            is_final: val.get("final").and_then(Value::as_bool).unwrap_or(false),
        }],
        "audio_out" => {
            let encoded = val.get("pcm16").and_then(Value::as_str).unwrap_or("");
            let Ok(pcm16) = STANDARD.decode(encoded) else {
                return Vec::new();
            };
            if pcm16.is_empty() {
                return Vec::new();
            }
            vec![LiveServerEvent::AudioOut {
                pcm16,
                sample_rate: val
                    .get("sampleRate")
                    .and_then(Value::as_u64)
                    .unwrap_or(24_000) as u32,
            }]
        }
        "response_started" => vec![LiveServerEvent::ResponseStarted],
        "response_done" => vec![LiveServerEvent::ResponseDone],
        "response_canceled" => vec![LiveServerEvent::ResponseCanceled],
        "tool_call" => vec![LiveServerEvent::ToolCall {
            call_id: val
                .get("callId")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            name: val
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            arguments: val.get("arguments").cloned().unwrap_or(json!({})),
        }],
        "error" => vec![LiveServerEvent::Error {
            message: val
                .get("code")
                .and_then(Value::as_str)
                .unwrap_or(ERR_UNAVAILABLE)
                .to_string(),
            recoverable: val
                .get("recoverable")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        }],
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn official_live_defaults_off_without_account_grant() {
        assert!(!official_live_enabled_from(None));
        assert!(!official_live_enabled_from(Some(
            &agent_doctor_core::TeamupsLiveStatus {
                enabled: false,
                granted: true,
                path: None,
                monthly_seconds: 600,
                seconds_left: 600,
                reset_date: None,
            }
        )));
        assert!(official_live_enabled_from(Some(
            &agent_doctor_core::TeamupsLiveStatus {
                enabled: true,
                granted: true,
                path: None,
                monthly_seconds: 600,
                seconds_left: 120,
                reset_date: None,
            }
        )));
    }

    #[test]
    fn live_url_keeps_normalized_path() {
        assert_eq!(
            live_ws_url("https://agentdoctor.cn"),
            "wss://agentdoctor.cn/api/v1/live"
        );
        assert_eq!(
            live_ws_url("http://127.0.0.1:3000/"),
            "ws://127.0.0.1:3000/api/v1/live"
        );
    }

    #[test]
    fn events_round_trip_without_vendor_fields() {
        let encoded = encode_client_event(&LiveClientEvent::AudioFrame {
            pcm16_16k: vec![1, 2, 3, 4],
            rms: 0.1,
            duration_ms: 20,
        });
        assert_eq!(encoded["type"], "audio");
        assert!(encoded.get("audio").is_none());
        let decoded = decode_server_event(&json!({
            "type": "error",
            "code": "live_disabled",
            "recoverable": false
        }));
        match &decoded[0] {
            LiveServerEvent::Error { message, .. } => assert_eq!(message, "live_disabled"),
            other => panic!("unexpected {other:?}"),
        }
    }
}
