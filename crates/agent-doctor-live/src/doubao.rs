//! Volcengine Doubao Seed-Realtime (`Doubao-Seed-Realtime-1.0`) adapter.
//!
//! Protocol:
//! - WebSocket: `wss://openspeech.bytedance.com/api/v3/realtime`
//! - Header: `X-Api-Key: <voice_api_key>`
//! - Model: `1.3.0.0`
//! - Input audio: 16 kHz mono s16le PCM (`input_audio_buffer.append`, base64)
//! - Input screen frames: JPEG up to 2 FPS (`input_image_buffer.append`, base64)
//! - Output audio: 24 kHz mono s16le PCM (`response.output_audio.delta`, base64)
//! - The server alone decides when a reply starts and stops: `response.created`,
//!   `response.canceled`, `response.done`. A cough must not cancel a reply here.
//! - Audio must arrive at the pace of real time, neither faster nor slower.
//! - `session.id` in `session.create` continues an earlier talk after a drop.

use std::collections::VecDeque;
use std::io::ErrorKind;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context, Result};
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use serde_json::{json, Value};
use tungstenite::client::IntoClientRequest;
use tungstenite::http::HeaderValue;
use tungstenite::{Error as WsError, Message};
use uuid::Uuid;

use crate::adapter::LiveAdapter;
use crate::link::{send_json, Back, Heartbeat, Outbound, Retry};
use crate::net::{connect_ws, Socket};
use crate::types::{LiveClientEvent, LiveRegion, LiveServerEvent};

pub const DOUBAO_REALTIME_URL: &str = "wss://openspeech.bytedance.com/api/v3/realtime";
pub const DOUBAO_SEED_REALTIME_MODEL: &str = "1.3.0.0";
pub const DOUBAO_DEFAULT_VOICE: &str = "zh_female_vv_jupiter_bigtts";
pub const DOUBAO_OUTPUT_SAMPLE_RATE: u32 = 24_000;

// Stable error codes. The UI turns them into plain sentences.
pub const ERR_KEY: &str = "doubao_key_rejected";
pub const ERR_BUSY: &str = "doubao_busy";
pub const ERR_SERVICE: &str = "doubao_unavailable";
pub const ERR_NETWORK: &str = "doubao_network";

const READY_TIMEOUT: Duration = Duration::from_secs(10);
/// How long to wait for the server to confirm the end of a session.
const CLOSE_GRACE: Duration = Duration::from_secs(2);

type Inbox = Arc<Mutex<VecDeque<LiveServerEvent>>>;

#[derive(Debug, Clone)]
pub struct DoubaoConfig {
    pub api_key: String,
    pub voice: String,
    pub instructions: String,
    pub tools: Vec<Value>,
}

impl DoubaoConfig {
    pub fn new(api_key: impl Into<String>) -> Self {
        Self {
            api_key: api_key.into(),
            voice: DOUBAO_DEFAULT_VOICE.to_string(),
            instructions: default_instructions().to_string(),
            tools: Vec::new(),
        }
    }

    /// Let the model hand work to the desktop agent.
    pub fn with_task_tools(mut self) -> Self {
        self.instructions.push_str(crate::tasks::INSTRUCTIONS_ZH);
        self.tools = crate::tasks::task_tools();
        self
    }
}

fn default_instructions() -> &'static str {
    "你是 Agent Doctor 桌面工作台的实时语音助手（不是医疗医生）。接通后先用一句话简短打招呼，然后等对方说话。回复简短自然，像日常聊天一样说人话，不要念路径或英文报错。用户打断你时立刻顺着新话继续。"
}

fn agent_instructions() -> &'static str {
    "你是 Agent Doctor 桌面工作台的实时语音助手（不是医疗医生）。\
接通后先用一句话简短打招呼，然后等对方说话。\
对方每次说完后，立刻用一句简短自然的日常口语应一声（打招呼或表示已收到、马上开始处理）。\
不要说已经做好了，不要编造步骤或声称已经打开应用。\
应完这一句就保持安静等待，真正做完时电脑自己会播报结果。\
对方再次开口时再简短回一句。不要念路径或英文报错。"
}

/// Collects completed user transcripts in direct-to-agent mode and forwards
/// each finished utterance locally via `speak_task`.
#[derive(Default)]
struct DoubaoAgentTurns {
    speaking: bool,
    pending: String,
    stopped: Option<Instant>,
    model_replied: bool,
    muted: bool,
}

impl DoubaoAgentTurns {
    fn on_transcript(&mut self, text: &str, is_final: bool, now: Instant) {
        if self.muted {
            return;
        }
        let piece = crate::tasks::tidy_spoken_request(text);
        if is_final {
            self.speaking = false;
            if !piece.is_empty() {
                if !self.pending.is_empty() {
                    self.pending.push(' ');
                }
                self.pending.push_str(&piece);
                self.pending = crate::tasks::tidy_spoken_request(&self.pending);
                self.stopped = Some(now);
            }
        } else if !piece.is_empty() {
            self.speaking = true;
            self.stopped = None;
            self.model_replied = false;
        }
    }

    fn note_model_reply(&mut self) {
        if !self.speaking && !self.pending.is_empty() {
            self.model_replied = true;
        }
    }

    fn discard(&mut self) {
        self.speaking = false;
        self.pending.clear();
        self.stopped = None;
        self.model_replied = false;
    }

    fn take_request(&mut self, now: Instant) -> Option<LiveServerEvent> {
        let ready =
            self.model_replied || now.duration_since(self.stopped?) >= Duration::from_millis(300);
        if self.speaking || !ready {
            return None;
        }
        self.stopped = None;
        self.model_replied = false;
        let request = crate::tasks::tidy_spoken_request(&std::mem::take(&mut self.pending));
        if request.is_empty() {
            return None;
        }
        Some(LiveServerEvent::ToolCall {
            call_id: Uuid::new_v4().to_string(),
            name: crate::tasks::TOOL_SPEAK.into(),
            arguments: json!({ "request": request }),
        })
    }
}

pub struct DoubaoRealtimeAdapter {
    config: DoubaoConfig,
    outbound: Option<Sender<Outbound>>,
    inbox: Inbox,
    agent_turns: Option<DoubaoAgentTurns>,
}

impl DoubaoRealtimeAdapter {
    pub fn new(config: DoubaoConfig) -> Self {
        Self {
            config,
            outbound: None,
            inbox: Inbox::default(),
            agent_turns: None,
        }
    }

    /// Doubao answers out loud. The desktop agent still receives every finished
    /// sentence itself via `speak_task` (starts when idle, steers mid-task).
    pub fn for_agent(api_key: impl Into<String>) -> Self {
        let mut config = DoubaoConfig::new(api_key);
        config.instructions = agent_instructions().to_string();
        let mut adapter = Self::new(config);
        adapter.agent_turns = Some(DoubaoAgentTurns::default());
        adapter
    }
}

impl LiveAdapter for DoubaoRealtimeAdapter {
    fn id(&self) -> &'static str {
        if self.agent_turns.is_some() {
            "doubao-live-agent"
        } else {
            "doubao-seed-realtime"
        }
    }

    fn region(&self) -> LiveRegion {
        LiveRegion::Domestic
    }

    fn model_led_turns(&self) -> bool {
        true
    }

    fn connect(&mut self) -> Result<()> {
        let link = Link {
            url: DOUBAO_REALTIME_URL.to_string(),
            config: self.config.clone(),
            dialog_id: None,
        };
        let socket = link.open()?;
        let (tx, rx) = mpsc::channel();
        let inbox = self.inbox.clone();
        // Dropping `tx` also ends the thread, so the paid session never outlives us.
        thread::Builder::new()
            .name("live-doubao-ws".into())
            .spawn(move || run_loop(socket, link, rx, inbox))
            .context("failed to spawn doubao websocket thread")?;
        self.outbound = Some(tx);
        Ok(())
    }

    fn send(&mut self, event: LiveClientEvent) -> Result<()> {
        if let Some(turns) = &mut self.agent_turns {
            match &event {
                // Local handoffs have no corresponding Doubao function_call.
                LiveClientEvent::ToolResult { .. } => return Ok(()),
                LiveClientEvent::MuteChanged { muted } => {
                    turns.muted = *muted;
                    if *muted {
                        turns.discard();
                    }
                }
                _ => {}
            }
        }
        match event {
            LiveClientEvent::SpeakText { text } => {
                if let Some(tx) = &self.outbound {
                    let _ = tx.send(Outbound::Event(speech_text_append_event(&text)));
                    let _ = tx.send(Outbound::Event(speech_text_commit_event()));
                }
                return Ok(());
            }
            LiveClientEvent::AudioFrame { pcm16_16k, .. } => {
                if let Some(tx) = &self.outbound {
                    let _ = tx.send(Outbound::Audio(pcm16_16k));
                }
            }
            LiveClientEvent::Close => {
                if let Some(tx) = &self.outbound {
                    let _ = tx.send(Outbound::Close);
                }
            }
            event => {
                if let Some(tx) = &self.outbound {
                    let _ = tx.send(Outbound::Event(encode_client_event(&event)));
                }
            }
        }
        Ok(())
    }

    fn poll(&mut self) -> Vec<LiveServerEvent> {
        let incoming: Vec<LiveServerEvent> = match self.inbox.lock() {
            Ok(mut guard) => guard.drain(..).collect(),
            Err(_) => Vec::new(),
        };
        let Some(turns) = &mut self.agent_turns else {
            return incoming;
        };
        let now = Instant::now();
        let mut out = Vec::with_capacity(incoming.len() + 1);
        for event in incoming {
            match &event {
                LiveServerEvent::ToolCall { .. } => continue,
                LiveServerEvent::Reconnecting | LiveServerEvent::Error { .. } => {
                    turns.discard();
                }
                LiveServerEvent::UserTranscript { text, is_final } => {
                    turns.on_transcript(text, *is_final, now);
                }
                LiveServerEvent::ResponseStarted => {
                    turns.note_model_reply();
                }
                _ => {}
            }
            out.push(event);
        }
        out.extend(turns.take_request(now));
        out
    }
}

fn log_failure(code: &'static str, detail: impl std::fmt::Display) -> anyhow::Error {
    eprintln!("[live-doubao] {code}: {detail}");
    anyhow!(code)
}

/// What it takes to join one talk, again after the line dropped.
struct Link {
    url: String,
    config: DoubaoConfig,
    dialog_id: Option<String>,
}

impl Link {
    fn open(&self) -> Result<Socket> {
        let mut request = self
            .url
            .as_str()
            .into_client_request()
            .map_err(|err| log_failure(ERR_SERVICE, err))?;
        // A key with characters no header allows never leaves this computer.
        let key = HeaderValue::from_str(self.config.api_key.trim())
            .map_err(|err| log_failure(ERR_KEY, err))?;
        request.headers_mut().insert("X-Api-Key", key);
        let mut socket = connect_ws(request, None).map_err(|err| {
            let code = match err.downcast_ref::<WsError>() {
                Some(WsError::Http(response)) => classify_status(response.status().as_u16()),
                _ => ERR_NETWORK,
            };
            log_failure(code, err)
        })?;
        send_json(
            &mut socket,
            &build_session_create(&self.config, self.dialog_id.as_deref()),
        )
        .map_err(|err| log_failure(ERR_NETWORK, err))?;
        Ok(socket)
    }
}

fn classify_status(status: u16) -> &'static str {
    match status {
        400..=403 => ERR_KEY,
        429 => ERR_BUSY,
        _ => ERR_SERVICE,
    }
}

enum Leg {
    /// The user stopped, or the session loop is gone.
    Closed,
    Reconnect,
    Failed(&'static str),
}

fn run_loop(mut socket: Socket, mut link: Link, rx: Receiver<Outbound>, inbox: Inbox) {
    let push = |event: LiveServerEvent| {
        if let Ok(mut inbox) = inbox.lock() {
            inbox.push_back(event);
        }
    };
    let fail = |code: &str| {
        push(LiveServerEvent::Error {
            message: code.to_string(),
            recoverable: false,
        });
    };
    let mut retry = Retry::default();
    let mut muted = false;
    let mut waiting = Vec::new();
    loop {
        let leg_started = Instant::now();
        match run_leg(&mut socket, &mut link, &rx, &mut muted, &mut waiting, &push) {
            Leg::Closed => return,
            Leg::Failed(code) => return fail(code),
            Leg::Reconnect => {}
        }
        push(LiveServerEvent::Reconnecting);
        let _ = socket.close(None);
        let _ = socket.flush();
        retry.dropped(leg_started.elapsed());
        socket = match retry.reopen(&rx, &mut waiting, |code| code == ERR_KEY, || link.open()) {
            Back::Open(socket) => *socket,
            Back::Closing(mut socket) => return finish(&mut socket),
            Back::Closed => return,
            Back::Failed(code) => return fail(&code),
        };
    }
}

fn run_leg(
    socket: &mut Socket,
    link: &mut Link,
    rx: &Receiver<Outbound>,
    muted: &mut bool,
    waiting: &mut Vec<Value>,
    push: &dyn Fn(LiveServerEvent),
) -> Leg {
    let started = Instant::now();
    let mut heartbeat = Heartbeat::new();
    let mut ready = false;
    loop {
        loop {
            match rx.try_recv() {
                // Speech from before the server is ready would arrive as a burst.
                Ok(Outbound::Audio(_)) if !ready => {}
                Ok(Outbound::Audio(pcm16)) => {
                    if send_json(socket, &audio_event(&pcm16)).is_err() {
                        return Leg::Reconnect;
                    }
                }
                Ok(Outbound::Event(event)) => waiting.push(event),
                Ok(Outbound::Close) | Err(TryRecvError::Disconnected) => {
                    finish(socket);
                    return Leg::Closed;
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        if ready {
            for event in std::mem::take(waiting) {
                match event["type"].as_str() {
                    Some(MUTE) => *muted = true,
                    Some(UNMUTE) => *muted = false,
                    _ => {}
                }
                if send_json(socket, &event).is_err() {
                    return Leg::Reconnect;
                }
            }
        } else if started.elapsed() >= READY_TIMEOUT {
            eprintln!("[live-doubao] no answer to session.create");
            return Leg::Reconnect;
        }
        if !heartbeat.beat(socket) {
            eprintln!("[live-doubao] connection went silent");
            return Leg::Reconnect;
        }

        let message = socket.read();
        if let Ok(message) = &message {
            heartbeat.heard(message);
        }
        let text = match message {
            Ok(Message::Text(text)) => text,
            Ok(Message::Close(frame)) => {
                eprintln!("[live-doubao] closed by server: {frame:?}");
                return Leg::Reconnect;
            }
            Ok(_) => continue,
            Err(WsError::Io(err))
                if matches!(err.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
            {
                continue
            }
            Err(err) => {
                eprintln!("[live-doubao] connection lost: {err}");
                return Leg::Reconnect;
            }
        };
        let Ok(event) = serde_json::from_str::<Value>(text.as_str()) else {
            continue;
        };
        if event["type"] == "error" {
            eprintln!("[live-doubao] server error: {event}");
            match (server_trouble(&event), ready) {
                (Trouble::Server, _) => return Leg::Reconnect,
                (Trouble::Request(code), false) => return Leg::Failed(code),
                // One refused request, such as a late tool result. The talk goes on.
                (Trouble::Request(_), true) => continue,
            }
        }
        for decoded in decode_server_event(&event) {
            if let LiveServerEvent::SessionReady { session_id } = &decoded {
                ready = true;
                if !session_id.is_empty() {
                    link.dialog_id = Some(session_id.clone());
                }
                if *muted {
                    waiting.insert(0, mute_event(true));
                }
            }
            push(decoded);
        }
    }
}

enum Trouble {
    /// Theirs. The documentation says to connect again.
    Server,
    /// Ours. Trying the same thing again cannot help.
    Request(&'static str),
}

fn server_trouble(event: &Value) -> Trouble {
    let code = ["/error/code", "/error/status_code", "/status_code", "/code"]
        .iter()
        .find_map(|path| event.pointer(path))
        .map(|code| code.to_string().trim_matches('"').to_string())
        .unwrap_or_default();
    let detail = event.to_string().to_ascii_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|needle| detail.contains(needle));
    if has(&["concurren", "quota"]) {
        Trouble::Request(ERR_BUSY)
    } else if has(&[
        "api-key",
        "api key",
        "apikey",
        "unauthorized",
        "not granted",
    ]) || code.starts_with("401")
        || code.starts_with("403")
    {
        Trouble::Request(ERR_KEY)
    } else if code.starts_with('4') && !code.starts_with(SILENCE_CODE) {
        Trouble::Request(ERR_SERVICE)
    } else {
        Trouble::Server
    }
}

/// Ten quiet minutes, for instance while a long job runs. We hang up by our
/// own rules, so this one only means "join again".
const SILENCE_CODE: &str = "45000003";

/// Say goodbye and wait for the answer. An open session keeps costing money.
fn finish(socket: &mut Socket) {
    if send_json(socket, &encode_client_event(&LiveClientEvent::Close)).is_ok() {
        let until = Instant::now() + CLOSE_GRACE;
        while Instant::now() < until {
            match socket.read() {
                Ok(Message::Text(text)) if text.as_str().contains("\"session.closed\"") => break,
                Ok(Message::Close(_)) => break,
                Ok(_) => {}
                Err(WsError::Io(err))
                    if matches!(err.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                Err(_) => break,
            }
        }
    }
    let _ = socket.close(None);
    let _ = socket.flush();
}

pub fn build_session_create(config: &DoubaoConfig, dialog_id: Option<&str>) -> Value {
    let mut session = json!({
        "model": DOUBAO_SEED_REALTIME_MODEL,
        "instructions": config.instructions,
        "audio": {
            "input": {
                "format": { "type": "pcm", "rate": 16000 }
            },
            "output": {
                "format": { "type": "pcm_s16le", "rate": DOUBAO_OUTPUT_SAMPLE_RATE },
                "voice": config.voice,
                "speed": 0,
                "loudness": 0
            }
        }
    });
    if !config.tools.is_empty() {
        session["tools"] = Value::Array(config.tools.clone());
    }
    if let Some(id) = dialog_id {
        session["id"] = json!(id);
    }
    json!({
        "type": "session.create",
        "event_id": Uuid::new_v4().to_string(),
        "session": session,
        "extension": {
            "video": {
                "frame_format": "JPEG",
                "frame_rate": 2
            }
        }
    })
}

const MUTE: &str = "input_audio_mute.commit";
const UNMUTE: &str = "input_audio_unmute.commit";

fn mute_event(muted: bool) -> Value {
    json!({
        "type": if muted { MUTE } else { UNMUTE },
        "event_id": Uuid::new_v4().to_string(),
    })
}

fn audio_event(pcm16: &[u8]) -> Value {
    json!({
        "type": "input_audio_buffer.append",
        "event_id": Uuid::new_v4().to_string(),
        "audio": STANDARD.encode(pcm16),
    })
}

fn speech_text_append_event(text: &str) -> Value {
    json!({
        "type": "speech_text_buffer.replacement.append",
        "event_id": Uuid::new_v4().to_string(),
        "text": text,
    })
}

fn speech_text_commit_event() -> Value {
    json!({
        "type": "speech_text_buffer.replacement.commit",
        "event_id": Uuid::new_v4().to_string(),
    })
}

pub fn encode_client_event(event: &LiveClientEvent) -> Value {
    let event_id = Uuid::new_v4().to_string();
    match event {
        LiveClientEvent::AudioFrame { pcm16_16k, .. } => audio_event(pcm16_16k),
        LiveClientEvent::ScreenFrame { jpeg, frame_id, .. } => json!({
            "type": "input_image_buffer.append",
            "event_id": event_id,
            "image": STANDARD.encode(jpeg),
            "frame_id": format!("frame_{frame_id}"),
        }),
        LiveClientEvent::MuteChanged { muted } => mute_event(*muted),
        LiveClientEvent::ToolResult {
            call_id, output, ..
        } => json!({
            "type": "conversation.item.create",
            "event_id": event_id,
            "items": [{
                "call_id": call_id,
                "role": "tool",
                "content": [{
                    "type": "input_text",
                    "text": output,
                }]
            }]
        }),
        LiveClientEvent::SpeakText { text } => speech_text_append_event(text),
        LiveClientEvent::CancelResponse => json!({
            "type": "response.cancel",
            "event_id": event_id,
        }),
        LiveClientEvent::Close => json!({
            "type": "session.close",
            "event_id": event_id,
        }),
    }
}

pub fn decode_server_event(val: &Value) -> Vec<LiveServerEvent> {
    let Some(kind) = val.get("type").and_then(Value::as_str) else {
        return Vec::new();
    };
    match kind {
        "session.created" => {
            let id = val
                .pointer("/session/id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            vec![LiveServerEvent::SessionReady { session_id: id }]
        }
        "response.created" => vec![LiveServerEvent::ResponseStarted],
        "response.canceled" => vec![LiveServerEvent::ResponseCanceled],
        "response.done" => vec![LiveServerEvent::ResponseDone],
        "response.output_audio.delta" => {
            let encoded = val
                .get("delta")
                .or_else(|| val.get("audio"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if let Ok(pcm16) = STANDARD.decode(encoded) {
                if !pcm16.is_empty() {
                    return vec![LiveServerEvent::AudioOut {
                        pcm16,
                        sample_rate: DOUBAO_OUTPUT_SAMPLE_RATE,
                    }];
                }
            }
            Vec::new()
        }
        "conversation.item.input_audio_transcription.delta" => {
            let text = val
                .get("delta")
                .or_else(|| val.get("transcript"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if text.is_empty() {
                Vec::new()
            } else {
                vec![LiveServerEvent::UserTranscript {
                    text,
                    is_final: false,
                }]
            }
        }
        "conversation.item.input_audio_transcription.completed" => {
            let text = val
                .get("transcript")
                .or_else(|| val.get("text"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            vec![LiveServerEvent::UserTranscript {
                text,
                is_final: true,
            }]
        }
        "response.output_text.delta" => {
            let text = val
                .get("delta")
                .or_else(|| val.get("text"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if text.is_empty() {
                Vec::new()
            } else {
                vec![LiveServerEvent::AssistantTranscript {
                    text,
                    is_final: false,
                }]
            }
        }
        "response.output_text.done" => {
            let text = val
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            vec![LiveServerEvent::AssistantTranscript {
                text,
                is_final: true,
            }]
        }
        "response.function_call_arguments.done" => {
            let mut out = Vec::new();
            if let Some(items) = val.get("items").and_then(Value::as_array) {
                for item in items {
                    let call_id = item
                        .get("call_id")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let name = item
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let args_raw = item
                        .get("arguments")
                        .and_then(Value::as_str)
                        .unwrap_or("{}");
                    let arguments = serde_json::from_str::<Value>(args_raw)
                        .unwrap_or_else(|_| Value::String(args_raw.to_string()));
                    if !name.is_empty() {
                        out.push(LiveServerEvent::ToolCall {
                            call_id,
                            name,
                            arguments,
                        });
                    }
                }
            }
            out
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(raw: &str) -> Vec<LiveServerEvent> {
        decode_server_event(&serde_json::from_str(raw).unwrap())
    }

    #[test]
    fn session_create_matches_seed_realtime_1_3_0_0_schema() {
        let v = build_session_create(&DoubaoConfig::new("test-key"), None);
        assert!(v["session"].get("id").is_none());
        assert_eq!(v["type"], "session.create");
        assert_eq!(v["session"]["model"], "1.3.0.0");
        assert_eq!(v["session"]["audio"]["input"]["format"]["type"], "pcm");
        assert_eq!(v["session"]["audio"]["input"]["format"]["rate"], 16000);
        assert_eq!(
            v["session"]["audio"]["output"]["format"]["type"],
            "pcm_s16le"
        );
        assert_eq!(v["session"]["audio"]["output"]["format"]["rate"], 24000);
        assert_eq!(v["extension"]["video"]["frame_format"], "JPEG");
        assert_eq!(v["extension"]["video"]["frame_rate"], 2);
    }

    #[test]
    fn encodes_audio_screen_mute_and_tool_result() {
        let audio = encode_client_event(&LiveClientEvent::AudioFrame {
            pcm16_16k: vec![1, 2, 3, 4],
            rms: 0.05,
            duration_ms: 20,
        });
        assert_eq!(audio["type"], "input_audio_buffer.append");
        assert_eq!(audio["audio"], STANDARD.encode([1u8, 2, 3, 4]));

        let screen = encode_client_event(&LiveClientEvent::ScreenFrame {
            jpeg: vec![0xff, 0xd8],
            width: 1280,
            height: 720,
            frame_id: 7,
        });
        assert_eq!(screen["type"], "input_image_buffer.append");
        assert_eq!(screen["frame_id"], "frame_7");

        let mute = encode_client_event(&LiveClientEvent::MuteChanged { muted: true });
        assert_eq!(mute["type"], "input_audio_mute.commit");

        let tool = encode_client_event(&LiveClientEvent::ToolResult {
            call_id: "c-1".into(),
            output: "{\"ok\":true}".into(),
            is_error: false,
        });
        assert_eq!(tool["type"], "conversation.item.create");
        assert_eq!(tool["items"][0]["call_id"], "c-1");
        assert_eq!(tool["items"][0]["role"], "tool");
    }

    #[test]
    fn decodes_response_lifecycle_audio_and_tool_calls() {
        let ready = decode(r#"{"type":"session.created","session":{"id":"dlg-9"}}"#);
        assert!(matches!(
            ready.as_slice(),
            [LiveServerEvent::SessionReady { session_id }] if session_id == "dlg-9"
        ));

        let audio = decode(&format!(
            r#"{{"type":"response.output_audio.delta","delta":"{}"}}"#,
            STANDARD.encode([10u8, 20, 30, 40])
        ));
        assert!(matches!(
            audio.as_slice(),
            [LiveServerEvent::AudioOut { pcm16, sample_rate: 24000 }] if pcm16 == &[10, 20, 30, 40]
        ));

        let canceled = decode(r#"{"type":"response.canceled"}"#);
        assert!(matches!(
            canceled.as_slice(),
            [LiveServerEvent::ResponseCanceled]
        ));

        let fc = decode(
            r#"{"type":"response.function_call_arguments.done","items":[{"call_id":"call_1","name":"screen_open","arguments":"{\"app\":\"微信\"}"}]}"#,
        );
        assert!(matches!(
            fc.as_slice(),
            [LiveServerEvent::ToolCall { call_id, name, arguments }]
                if call_id == "call_1" && name == "screen_open" && arguments["app"] == "微信"
        ));
    }

    #[test]
    fn server_faults_reconnect_and_our_faults_do_not() {
        let trouble = |raw: Value| match server_trouble(&raw) {
            Trouble::Server => "again",
            Trouble::Request(code) => code,
        };
        assert_eq!(
            trouble(json!({"status_code": 55000001, "message": "x"})),
            "again"
        );
        assert_eq!(trouble(json!({"error": {"code": "45000003"}})), "again");
        assert_eq!(trouble(json!({"error": {"code": 40000010}})), ERR_SERVICE);
        assert_eq!(
            trouble(json!({"error": {"message": "Invalid X-Api-Key"}})),
            ERR_KEY
        );
        assert_eq!(
            trouble(
                json!({"error": {"code": 55000001, "message": "ExceededConcurrentDurationLimit"}})
            ),
            ERR_BUSY
        );
    }

    #[test]
    fn a_dropped_line_joins_the_same_talk_muted_and_without_old_speech() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}/realtime", listener.local_addr().unwrap());
        let (dropped, line_dropped) = mpsc::channel();
        let server = thread::spawn(move || {
            let read = |ws: &mut tungstenite::WebSocket<std::net::TcpStream>| loop {
                if let Message::Text(text) = ws.read().unwrap() {
                    return serde_json::from_str::<Value>(text.as_str()).unwrap();
                }
            };
            let accept = || {
                let (tcp, _) = listener.accept().unwrap();
                let mut ws = tungstenite::accept(tcp).unwrap();
                let hello = read(&mut ws);
                assert_eq!(hello["type"], "session.create");
                let id = hello["session"]["id"].clone();
                (ws, id)
            };
            let created = r#"{"type":"session.created","session":{"id":"talk-1"}}"#;

            let (mut first, id) = accept();
            assert!(id.is_null());
            first.send(Message::Text(created.into())).unwrap();
            while read(&mut first)["type"] != MUTE {}
            // One refused request must not end the talk.
            first
                .send(Message::Text(
                    r#"{"type":"error","error":{"code":40000010}}"#.into(),
                ))
                .unwrap();
            // Gone without a goodbye, like a Wi-Fi drop.
            drop(first);
            dropped.send(()).unwrap();

            let (mut second, id) = accept();
            assert_eq!(id, "talk-1");
            second.send(Message::Text(created.into())).unwrap();
            let mut seen = Vec::new();
            loop {
                let kind = read(&mut second)["type"].as_str().unwrap().to_string();
                if kind == "session.close" {
                    break;
                }
                seen.push(kind);
            }
            second
                .send(Message::Text(r#"{"type":"session.closed"}"#.into()))
                .unwrap();
            seen
        });

        let link = Link {
            url,
            config: DoubaoConfig::new("k"),
            dialog_id: None,
        };
        let socket = link.open().unwrap();
        let (tx, rx) = mpsc::channel();
        let inbox = Inbox::default();
        let seen = inbox.clone();
        let client = thread::spawn(move || run_loop(socket, link, rx, inbox));
        let ready = || {
            let is_ready =
                |event: &&LiveServerEvent| matches!(event, LiveServerEvent::SessionReady { .. });
            seen.lock().unwrap().iter().filter(is_ready).count()
        };
        let wait_ready = |count: usize| {
            let deadline = Instant::now() + Duration::from_secs(8);
            while ready() < count {
                assert!(Instant::now() < deadline, "never ready {count}");
                thread::sleep(Duration::from_millis(5));
            }
        };
        wait_ready(1);
        tx.send(Outbound::Event(mute_event(true))).unwrap();
        line_dropped.recv().unwrap();
        for _ in 0..20 {
            tx.send(Outbound::Audio(vec![0; 640])).unwrap();
        }
        wait_ready(2);
        thread::sleep(Duration::from_millis(100));
        drop(tx);
        client.join().unwrap();
        assert_eq!(server.join().unwrap(), [MUTE]);
    }

    #[test]
    fn voice_task_hands_final_user_words_to_the_agent_and_keeps_spoken_ack() {
        let mut adapter = DoubaoRealtimeAdapter::for_agent("k");
        assert_eq!(adapter.id(), "doubao-live-agent");
        assert!(adapter.config.tools.is_empty());
        let mut session = crate::LiveSession::new(adapter.region(), adapter.id(), true);
        {
            let mut inbox = adapter.inbox.lock().unwrap();
            inbox.push_back(LiveServerEvent::SessionReady {
                session_id: "s-1".into(),
            });
            inbox.push_back(LiveServerEvent::UserTranscript {
                text: "打开一下".into(),
                is_final: false,
            });
            inbox.push_back(LiveServerEvent::UserTranscript {
                text: "帮忙 打开 一下 计算器".into(),
                is_final: true,
            });
            inbox.push_back(LiveServerEvent::ResponseStarted);
            inbox.push_back(LiveServerEvent::AssistantTranscript {
                text: "好的，马上打开。".into(),
                is_final: true,
            });
            inbox.push_back(LiveServerEvent::ResponseDone);
        }
        let effects: Vec<_> = adapter
            .poll()
            .into_iter()
            .flat_map(|event| session.on_server_event(event))
            .collect();
        assert_eq!(session.snapshot().assistant_transcript, "好的，马上打开。");
        let [crate::LiveEffect::RunTool {
            name,
            arguments,
            call_id,
        }] = effects.as_slice()
        else {
            panic!("expected immediate local handoff once model replied, got {effects:?}");
        };
        assert_eq!(name, "speak_task");
        assert_eq!(crate::tasks::request_text(arguments), "帮忙打开一下计算器");

        let (tx, rx) = mpsc::channel();
        adapter.outbound = Some(tx);
        for effect in
            session.on_tool_finished(call_id.clone(), r#"{"status":"started"}"#.into(), false)
        {
            if let crate::LiveEffect::SendClient(event) = effect {
                adapter.send(event).unwrap();
            }
        }
        assert!(
            rx.try_recv().is_err(),
            "local replies are not Doubao function results"
        );

        adapter
            .send(LiveClientEvent::MuteChanged { muted: true })
            .unwrap();
        adapter
            .inbox
            .lock()
            .unwrap()
            .push_back(LiveServerEvent::UserTranscript {
                text: "静音后不发送".into(),
                is_final: true,
            });
        let _ = adapter.poll();
        adapter.agent_turns.as_mut().unwrap().stopped =
            Some(Instant::now() - Duration::from_secs(1));
        assert!(adapter.poll().is_empty());
    }

    #[test]
    fn speak_text_encodes_replacement_append_and_commit() {
        let encoded = encode_client_event(&LiveClientEvent::SpeakText {
            text: "已经关好了。".into(),
        });
        assert_eq!(encoded["type"], "speech_text_buffer.replacement.append");
        assert_eq!(encoded["text"], "已经关好了。");
        let commit = speech_text_commit_event();
        assert_eq!(commit["type"], "speech_text_buffer.replacement.commit");
    }

    /// Talks to Volcengine with a key that cannot work. Run by hand:
    /// `cargo test -p agent-doctor-live -- --ignored`
    #[test]
    #[ignore = "needs network"]
    fn bad_key_is_reported_as_a_key_problem() {
        let mut adapter = DoubaoRealtimeAdapter::new(DoubaoConfig::new("invalid-test"));
        let code = match adapter.connect() {
            Err(err) => err.to_string(),
            Ok(()) => loop {
                thread::sleep(Duration::from_millis(50));
                if let Some(LiveServerEvent::Error { message, .. }) = adapter.poll().pop() {
                    break message;
                }
            },
        };
        assert_eq!(code, ERR_KEY);
    }
}
