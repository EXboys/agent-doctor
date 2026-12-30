//! Google Gemini Live Duplex (`gemini-live-duplex-1`) adapter.
//!
//! Protocol (Live Interactions API, `v1beta`):
//! - `POST /v1beta/interactions` creates the session and returns its id.
//! - `wss://.../v1beta/interactions/live`, then `interaction.connect` with that id.
//! - Header on both: `x-goog-api-key`.
//! - Input: 16 kHz mono s16le PCM without gaps. Muted time is sent as silence,
//!   because a stalled stream stalls the model and ends the session.
//! - Output: 24 kHz mono s16le PCM, ahead of real time, with no "interrupted"
//!   event. [`Playout`] keeps the speaker close to live.
//! - The server asks for a reconnect now and then; the same id continues.

use std::collections::{HashMap, VecDeque};
use std::io::ErrorKind;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use serde_json::{json, Value};
use tungstenite::client::IntoClientRequest;
use tungstenite::http::HeaderValue;
use tungstenite::protocol::frame::coding::CloseCode;
use tungstenite::{Error as WsError, Message};

use crate::adapter::LiveAdapter;
use crate::link::{send_json, Back, Heartbeat, Outbound, Retry};
use crate::net::{connect_ws, https_proxy, Socket};
use crate::playout::Playout;
use crate::types::{LiveClientEvent, LiveRegion, LiveServerEvent};

pub const GEMINI_DUPLEX_MODEL: &str = "gemini-live-duplex-1";
pub const GEMINI_TTS_MODEL: &str = "gemini-2.5-flash-preview-tts";
/// Shared prebuilt voice supported by both `gemini-live-duplex-1` and
/// `gemini-2.5-flash-preview-tts`, keeping live talk and task notices in one voice.
pub const GEMINI_VOICE: &str = "Kore";
pub const GEMINI_OUTPUT_SAMPLE_RATE: u32 = 24_000;
const CREATE_URL: &str = "https://generativelanguage.googleapis.com/v1beta/interactions";
const TTS_URL: &str = "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash-preview-tts:generateContent";
const LIVE_URL: &str = "wss://generativelanguage.googleapis.com/v1beta/interactions/live";
const API_REVISION: &str = "2026-05-20";
const TTS_TIMEOUT: Duration = Duration::from_secs(8);

// Stable error codes. The UI turns them into plain sentences.
pub const ERR_KEY: &str = "gemini_key_rejected";
pub const ERR_REGION: &str = "gemini_region_blocked";
pub const ERR_QUOTA: &str = "gemini_quota";
pub const ERR_SERVICE: &str = "gemini_unavailable";
pub const ERR_NETWORK: &str = "gemini_network";
pub const ERR_ENDED: &str = "gemini_ended";

const CREATE_TIMEOUT: Duration = Duration::from_secs(15);
/// Lines of talk carried into a new session when the old one is lost.
const RECAP_LINES: usize = 16;
/// How long to wait for the server to confirm the end of a session.
const CLOSE_GRACE: Duration = Duration::from_secs(2);

/// 16 kHz mono s16le.
const INPUT_BYTES_PER_MS: usize = 32;
const INPUT_CHUNK_BYTES: usize = 100 * INPUT_BYTES_PER_MS;
const INPUT_GAP_MS: u64 = 200;
const INPUT_MAX_FILL_MS: u64 = 500;

const INSTRUCTIONS: &str = "You are the live voice assistant inside Agent Doctor, a desktop AI workspace app (not a medical doctor). \
Greet the user in Chinese as soon as the call starts, in one short sentence, then wait. \
After that, speak the language the user is speaking. \
Keep every spoken reply to one or two short, everyday sentences. \
Never read out file paths or raw error messages. \
Let brief acknowledgements pass without losing your train of thought, \
and yield right away when the user changes direction.";

#[derive(Debug, Clone)]
pub struct GeminiConfig {
    pub api_key: String,
    pub instructions: String,
    pub voice: String,
    pub tools: Vec<Value>,
    /// Without echo cancellation our own voice looks like user speech, so the
    /// skip-ahead in [`Playout`] stays off.
    pub aec_active: bool,
}

impl GeminiConfig {
    pub fn new(api_key: impl Into<String>, aec_active: bool) -> Self {
        Self {
            api_key: api_key.into(),
            instructions: INSTRUCTIONS.to_string(),
            voice: GEMINI_VOICE.to_string(),
            tools: Vec::new(),
            aec_active,
        }
    }

    /// Let the model hand work to the desktop agent.
    pub fn with_task_tools(mut self) -> Self {
        self.instructions.push_str(crate::tasks::INSTRUCTIONS_EN);
        self.tools = crate::tasks::task_tools();
        self
    }
}

enum Inbound {
    Audio(Vec<u8>),
    Event(LiveServerEvent),
    UserStart(String),
    UserEnd(String, String),
}

/// Only the explicit voice-task mode forwards speech. Gemini can split one
/// utterance across caption streams. Wait for their stops and a short pause,
/// never for a model acknowledgement (which may not include a tool call).
#[derive(Default)]
struct AgentTurns {
    active: Vec<String>,
    finished: VecDeque<String>,
    pending: String,
    stopped: Option<Instant>,
    model_replied: bool,
    muted: bool,
}

impl AgentTurns {
    fn start(&mut self, id: String) {
        if !self.muted
            && !id.is_empty()
            && !self.active.contains(&id)
            && !self.finished.contains(&id)
        {
            self.active.push(id);
            self.model_replied = false;
        }
    }

    fn end(&mut self, id: String, text: String, now: Instant) {
        let Some(index) = self.active.iter().position(|key| key == &id) else {
            return;
        };
        self.active.remove(index);
        self.finished.push_back(id);
        if self.finished.len() > 128 {
            self.finished.pop_front();
        }
        let piece = crate::tasks::tidy_spoken_request(&text);
        if !piece.is_empty() {
            if !self.pending.is_empty() {
                self.pending.push(' ');
            }
            self.pending.push_str(&piece);
            self.pending = crate::tasks::tidy_spoken_request(&self.pending);
            self.stopped = Some(now);
        }
    }

    fn note_model_reply(&mut self) {
        if self.active.is_empty() && !self.pending.is_empty() {
            self.model_replied = true;
        }
    }

    fn discard(&mut self) {
        self.active.clear();
        self.pending.clear();
        self.stopped = None;
        self.model_replied = false;
    }

    fn take_request(&mut self, now: Instant) -> Option<LiveServerEvent> {
        let ready =
            self.model_replied || now.duration_since(self.stopped?) >= Duration::from_millis(350);
        if !self.active.is_empty() || !ready {
            return None;
        }
        self.stopped = None;
        self.model_replied = false;
        Some(LiveServerEvent::ToolCall {
            call_id: uuid::Uuid::new_v4().to_string(),
            name: crate::tasks::TOOL_SPEAK.into(),
            arguments: json!({ "request": crate::tasks::tidy_spoken_request(&std::mem::take(&mut self.pending)) }),
        })
    }
}

type Inbox = Arc<Mutex<VecDeque<Inbound>>>;

pub struct GeminiDuplexAdapter {
    config: GeminiConfig,
    outbound: Option<Sender<Outbound>>,
    inbox: Inbox,
    playout: Playout,
    started: Instant,
    tool_names: HashMap<String, String>,
    agent_turns: Option<AgentTurns>,
}

impl GeminiDuplexAdapter {
    pub fn new(config: GeminiConfig) -> Self {
        Self {
            config,
            outbound: None,
            inbox: Inbox::default(),
            playout: Playout::new(GEMINI_OUTPUT_SAMPLE_RATE),
            started: Instant::now(),
            tool_names: HashMap::new(),
            agent_turns: None,
        }
    }

    /// Gemini answers out loud. The desktop agent still receives the finished
    /// sentence itself, so a skipped tool call cannot leave the work undone.
    pub fn for_agent(api_key: String, aec_active: bool) -> Self {
        let mut config = GeminiConfig::new(api_key, aec_active);
        config.instructions = "You are the live voice of Agent Doctor, a desktop AI workspace (not a medical doctor). \
Greet the user in Chinese in one short sentence when the call starts, then wait. \
Speak the language the user is speaking. \
As soon as the user finishes a sentence, reply immediately in one short everyday sentence: greet them back, or say you heard the request and are starting it. \
Never say the work is already done. Never describe steps or claim you opened an app. \
After that one sentence, stay quiet and wait. The computer itself says the real result when the work finishes. \
If the user speaks again, answer once more in one short sentence. \
Never read file paths or raw errors."
            .into();
        let mut adapter = Self::new(config);
        adapter.agent_turns = Some(AgentTurns::default());
        adapter
    }
}

impl LiveAdapter for GeminiDuplexAdapter {
    fn id(&self) -> &'static str {
        if self.agent_turns.is_some() {
            "gemini-live-agent"
        } else {
            "gemini-live-duplex"
        }
    }

    fn region(&self) -> LiveRegion {
        LiveRegion::Overseas
    }

    fn model_led_turns(&self) -> bool {
        true
    }

    fn set_aec_active(&mut self, active: bool) {
        self.config.aec_active = active;
    }

    fn connect(&mut self) -> Result<()> {
        let id = create_interaction(&self.config)?;
        let link = Link {
            url: LIVE_URL.to_string(),
            config: self.config.clone(),
            id,
            create: create_interaction,
        };
        let socket = link.open()?;
        let (tx, rx) = mpsc::channel();
        let inbox = self.inbox.clone();
        // Dropping `tx` also ends the thread, so the paid session never outlives us.
        thread::Builder::new()
            .name("live-gemini-ws".into())
            .spawn(move || run_loop(socket, link, rx, inbox))?;
        self.outbound = Some(tx);
        Ok(())
    }

    fn send(&mut self, event: LiveClientEvent) -> Result<()> {
        if let Some(turns) = &mut self.agent_turns {
            match &event {
                // Local handoffs have no corresponding Gemini function_call.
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
        let outbound = match event {
            LiveClientEvent::AudioFrame {
                pcm16_16k,
                rms,
                duration_ms,
            } => {
                if self.config.aec_active {
                    self.playout.observe_user(rms, duration_ms);
                }
                Outbound::Audio(pcm16_16k)
            }
            LiveClientEvent::ScreenFrame { jpeg, .. } => Outbound::Event(json!({
                "event_type": "input.video.append",
                "mime_type": "image/jpeg",
                "data": STANDARD.encode(jpeg),
            })),
            LiveClientEvent::ToolResult {
                call_id,
                output,
                is_error,
            } => {
                let name = self.tool_names.remove(&call_id).unwrap_or_default();
                Outbound::Event(json!({
                    "event_type": "function_result",
                    "call_id": call_id,
                    "name": name,
                    "is_error": is_error,
                    "result": serde_json::from_str::<Value>(&output)
                        .unwrap_or(Value::String(output)),
                }))
            }
            // The model yields by itself once it hears the user.
            LiveClientEvent::CancelResponse => {
                self.playout.skip();
                return Ok(());
            }
            // `gemini-live-duplex-1` does not accept mid-session discrete text
            // turns; notices are synthesized with `synthesize_tts` in the same voice.
            LiveClientEvent::SpeakText { .. } => return Ok(()),
            // The uplink fills the gap with silence.
            LiveClientEvent::MuteChanged { .. } => return Ok(()),
            LiveClientEvent::Close => Outbound::Close,
        };
        if let Some(tx) = &self.outbound {
            let _ = tx.send(outbound);
        }
        Ok(())
    }

    fn poll(&mut self) -> Vec<LiveServerEvent> {
        let incoming: Vec<Inbound> = match self.inbox.lock() {
            Ok(mut inbox) => inbox.drain(..).collect(),
            Err(_) => Vec::new(),
        };
        let mut out = Vec::new();
        for item in incoming {
            match item {
                Inbound::UserStart(id) => {
                    if let Some(turns) = &mut self.agent_turns {
                        turns.start(id);
                    }
                }
                Inbound::UserEnd(id, text) => {
                    if let Some(turns) = &mut self.agent_turns {
                        turns.end(id, text, Instant::now());
                    }
                }
                // The finished sentence is handed over locally. A late Gemini
                // tool call would start the same job twice.
                Inbound::Event(LiveServerEvent::ToolCall { .. }) if self.agent_turns.is_some() => {
                    continue
                }
                Inbound::Audio(pcm16) => {
                    if let Some(turns) = &mut self.agent_turns {
                        turns.note_model_reply();
                    }
                    self.playout.push(&pcm16);
                }
                Inbound::Event(event) => {
                    if matches!(event, LiveServerEvent::AssistantTranscript { .. }) {
                        if let Some(turns) = &mut self.agent_turns {
                            turns.note_model_reply();
                        }
                    }
                    if matches!(
                        event,
                        LiveServerEvent::Reconnecting | LiveServerEvent::Error { .. }
                    ) {
                        if let Some(turns) = &mut self.agent_turns {
                            turns.discard();
                        }
                    }
                    if let LiveServerEvent::ToolCall { call_id, name, .. } = &event {
                        self.tool_names.insert(call_id.clone(), name.clone());
                    }
                    out.push(event);
                }
            }
        }
        if let Some(turns) = &mut self.agent_turns {
            out.extend(turns.take_request(Instant::now()));
        }
        let step = self.playout.poll(self.started.elapsed().as_millis() as u64);
        if !step.pcm16.is_empty() {
            out.push(LiveServerEvent::AudioOut {
                pcm16: step.pcm16,
                sample_rate: GEMINI_OUTPUT_SAMPLE_RATE,
            });
        }
        if step.finished {
            out.push(LiveServerEvent::ResponseDone);
        }
        out
    }
}

pub fn build_create_body(config: &GeminiConfig) -> Value {
    let mut generation_config = json!({
        "thinking_level": "low",
        "audio_config": { "input_stream": "audio/pcm;rate=16000" },
    });
    if !config.voice.trim().is_empty() {
        generation_config["speech_config"] = json!([{ "voice": config.voice.trim() }]);
    }
    let mut body = json!({
        "model": GEMINI_DUPLEX_MODEL,
        "store": false,
        "system_instruction": config.instructions,
        "generation_config": generation_config,
    });
    if !config.tools.is_empty() {
        body["tools"] = Value::Array(config.tools.clone());
    }
    eprintln!(
        "[live-gemini] create_body model={} voice={} tools={}",
        GEMINI_DUPLEX_MODEL,
        config.voice,
        config.tools.len()
    );
    body
}

/// Synthesize a short spoken notice using Gemini TTS in the same prebuilt voice
/// as the live call. Returns raw 24 kHz mono 16-bit little-endian PCM.
pub fn synthesize_tts(api_key: &str, text: &str, voice: &str) -> Result<(Vec<u8>, u32)> {
    let text = text.trim();
    if text.is_empty() {
        return Err(anyhow!("empty text"));
    }
    let key = api_key.trim();
    if key.is_empty() {
        return Err(anyhow!(ERR_KEY));
    }
    let voice = if voice.trim().is_empty() {
        GEMINI_VOICE
    } else {
        voice.trim()
    };
    let mut builder = reqwest::blocking::Client::builder().timeout(TTS_TIMEOUT);
    builder = match https_proxy() {
        Some(proxy) => builder
            .proxy(reqwest::Proxy::https(&proxy).map_err(|err| log_failure(ERR_NETWORK, err))?),
        None => builder.no_proxy(),
    };
    let client = builder
        .build()
        .map_err(|err| log_failure(ERR_NETWORK, err))?;
    let body = build_tts_body(text, voice);
    let response = client
        .post(TTS_URL)
        .header("x-goog-api-key", key)
        .json(&body)
        .send()
        .map_err(|err| log_failure(ERR_NETWORK, err))?;
    let status = response.status().as_u16();
    let payload = response.text().unwrap_or_default();
    if !(200..300).contains(&status) {
        let preview: String = payload.chars().take(160).collect();
        return Err(log_failure(
            ERR_SERVICE,
            format!("tts HTTP {status}: {preview}"),
        ));
    }
    let parsed: Value =
        serde_json::from_str(&payload).map_err(|err| log_failure(ERR_SERVICE, err))?;
    let pcm16 = extract_tts_pcm(&parsed).ok_or_else(|| {
        let preview: String = payload.chars().take(160).collect();
        log_failure(ERR_SERVICE, format!("tts response had no audio: {preview}"))
    })?;
    Ok((pcm16, GEMINI_OUTPUT_SAMPLE_RATE))
}

pub fn build_tts_body(text: &str, voice: &str) -> Value {
    json!({
        "contents": [{
            "parts": [{ "text": text }]
        }],
        "generationConfig": {
            "responseModalities": ["AUDIO"],
            "speechConfig": {
                "voiceConfig": {
                    "prebuiltVoiceConfig": {
                        "voiceName": voice
                    }
                }
            }
        }
    })
}

pub fn extract_tts_pcm(payload: &Value) -> Option<Vec<u8>> {
    let parts = payload
        .get("candidates")?
        .as_array()?
        .first()?
        .get("content")?
        .get("parts")?
        .as_array()?;
    let mut pcm = Vec::new();
    for part in parts {
        let Some(data) = part
            .get("inlineData")
            .and_then(|v| v.get("data"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        if let Ok(bytes) = STANDARD.decode(data) {
            pcm.extend_from_slice(&bytes);
        }
    }
    (!pcm.is_empty()).then_some(pcm)
}

/// Map a server failure to one of the codes above.
fn classify(status: u16, detail: &str) -> &'static str {
    let detail = detail.to_ascii_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|needle| detail.contains(needle));
    if has(&["location is not supported"]) {
        ERR_REGION
    } else if status == 429
        || status == 402
        || has(&[
            "resource_exhausted",
            "quota",
            "payment_required",
            "credits are depleted",
            "prepayment",
        ])
    {
        ERR_QUOTA
    } else if matches!(status, 401 | 403)
        || has(&[
            "api_key_invalid",
            "api key",
            "permission_denied",
            "unauthenticated",
        ])
    {
        ERR_KEY
    } else {
        ERR_SERVICE
    }
}

fn log_failure(code: &'static str, detail: impl std::fmt::Display) -> anyhow::Error {
    eprintln!("[live-gemini] {code}: {detail}");
    anyhow!(code)
}

fn create_interaction(config: &GeminiConfig) -> Result<String> {
    // Tauri runs the start command on its async runtime. A blocking HTTP client
    // builds a second runtime and panics if that runtime is dropped there, so
    // the request has to leave on a plain thread.
    let config = config.clone();
    thread::Builder::new()
        .name("live-gemini-create".into())
        .spawn(move || create_interaction_blocking(&config))
        .map_err(|err| log_failure(ERR_SERVICE, err))?
        .join()
        .unwrap_or_else(|_| Err(log_failure(ERR_SERVICE, "create thread panicked")))
}

fn create_interaction_blocking(config: &GeminiConfig) -> Result<String> {
    let mut builder = reqwest::blocking::Client::builder().timeout(CREATE_TIMEOUT);
    builder = match https_proxy() {
        Some(proxy) => builder
            .proxy(reqwest::Proxy::https(&proxy).map_err(|err| log_failure(ERR_NETWORK, err))?),
        None => builder.no_proxy(),
    };
    let response = builder
        .build()
        .and_then(|client| {
            client
                .post(CREATE_URL)
                .header("x-goog-api-key", config.api_key.trim())
                .json(&build_create_body(config))
                .send()
        })
        .map_err(|err| {
            // A key with characters no header allows never leaves this computer.
            let code = if err.is_builder() {
                ERR_KEY
            } else {
                ERR_NETWORK
            };
            log_failure(code, err)
        })?;
    let status = response.status().as_u16();
    let text = response
        .text()
        .map_err(|err| log_failure(ERR_NETWORK, err))?;
    if status != 200 {
        return Err(log_failure(classify(status, &text), text));
    }
    serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|body| body.get("id")?.as_str().map(str::to_string))
        .filter(|id| !id.is_empty())
        .ok_or_else(|| log_failure(ERR_SERVICE, "created session has no id"))
}

/// What it takes to attach to one session, again after a reconnect notice.
struct Link {
    url: String,
    config: GeminiConfig,
    id: String,
    create: fn(&GeminiConfig) -> Result<String>,
}

impl Link {
    fn open(&self) -> Result<Socket> {
        let mut request = self
            .url
            .as_str()
            .into_client_request()
            .map_err(|err| log_failure(ERR_SERVICE, err))?;
        let key = HeaderValue::from_str(self.config.api_key.trim())
            .map_err(|err| log_failure(ERR_KEY, err))?;
        request.headers_mut().insert("x-goog-api-key", key);
        request
            .headers_mut()
            .insert("api-revision", HeaderValue::from_static(API_REVISION));
        let mut socket = connect_ws(request, https_proxy().as_deref()).map_err(|err| {
            let code = match err.downcast_ref::<WsError>() {
                Some(WsError::Http(response)) => classify(response.status().as_u16(), ""),
                _ => ERR_NETWORK,
            };
            log_failure(code, err)
        })?;
        send_json(
            &mut socket,
            &json!({ "event_type": "interaction.connect", "id": self.id }),
        )
        .map_err(|err| log_failure(ERR_NETWORK, err))?;
        Ok(socket)
    }

    /// The server forgot this session, so start another that knows the talk.
    fn renew(&mut self, recap: &str) -> Result<()> {
        let mut config = self.config.clone();
        config.instructions.push_str(recap);
        self.id = (self.create)(&config)?;
        Ok(())
    }
}

/// Turns mic frames into an unbroken stream of ~100 ms chunks.
#[derive(Default)]
struct Uplink {
    pending: Vec<u8>,
    last_ms: u64,
}

impl Uplink {
    fn push(&mut self, pcm16: &[u8]) {
        self.pending.extend_from_slice(pcm16);
    }

    fn due(&mut self, now_ms: u64) -> Option<Vec<u8>> {
        if self.pending.len() >= INPUT_CHUNK_BYTES {
            self.last_ms = now_ms;
            return Some(self.pending.drain(..INPUT_CHUNK_BYTES).collect());
        }
        let gap = now_ms.saturating_sub(self.last_ms);
        if gap < INPUT_GAP_MS {
            return None;
        }
        self.last_ms = now_ms;
        let mut chunk = std::mem::take(&mut self.pending);
        let fill = gap.min(INPUT_MAX_FILL_MS) as usize * INPUT_BYTES_PER_MS;
        chunk.resize(fill.max(chunk.len()), 0);
        Some(chunk)
    }

    fn restart(&mut self, now_ms: u64) {
        self.pending.clear();
        self.last_ms = now_ms;
    }
}

enum Leg {
    /// The user stopped, or the session loop is gone.
    Closed,
    Reconnect,
    Failed(&'static str),
}

fn run_loop(mut socket: Socket, mut link: Link, rx: Receiver<Outbound>, inbox: Inbox) {
    let push = |item: Inbound| {
        if let Ok(mut inbox) = inbox.lock() {
            inbox.push_back(item);
        }
    };
    let fail = |code: &str| {
        push(Inbound::Event(LiveServerEvent::Error {
            message: code.to_string(),
            recoverable: false,
        }));
    };
    let clock = Instant::now();
    let mut uplink = Uplink::default();
    let mut decoder = Decoder::default();
    let mut retry = Retry::default();
    let mut first = true;
    loop {
        let leg_started = Instant::now();
        decoder.attached = false;
        let leg = run_leg(&mut socket, &rx, &mut uplink, &mut decoder, &clock, &push);
        // Turned away on the way back: the old session is gone, not the service.
        let mut forgotten = false;
        match leg {
            Leg::Closed => return,
            Leg::Failed(ERR_SERVICE | ERR_ENDED) if !first && !decoder.attached => {
                forgotten = true;
            }
            Leg::Failed(code) => return fail(code),
            Leg::Reconnect => {}
        }
        first = false;
        push(Inbound::Event(LiveServerEvent::Reconnecting));
        let _ = send_json(
            &mut socket,
            &json!({ "event_type": "interaction.disconnect" }),
        );
        let _ = socket.close(None);
        let _ = socket.flush();
        retry.dropped(leg_started.elapsed());
        let mut keep = Vec::new();
        let back = retry.reopen(
            &rx,
            &mut keep,
            |code| code == ERR_KEY,
            || {
                if forgotten {
                    link.renew(&decoder.recap())?;
                    forgotten = false;
                }
                link.open()
            },
        );
        socket = match back {
            Back::Open(socket) => *socket,
            Back::Closing(mut socket) => return finish(&mut socket),
            Back::Closed => return,
            Back::Failed(code) => return fail(&code),
        };
        for event in keep {
            let _ = send_json(&mut socket, &event);
        }
        uplink.restart(clock.elapsed().as_millis() as u64);
    }
}

fn run_leg(
    socket: &mut Socket,
    rx: &Receiver<Outbound>,
    uplink: &mut Uplink,
    decoder: &mut Decoder,
    clock: &Instant,
    push: &dyn Fn(Inbound),
) -> Leg {
    let mut heartbeat = Heartbeat::new();
    loop {
        loop {
            match rx.try_recv() {
                Ok(Outbound::Audio(pcm16)) => uplink.push(&pcm16),
                Ok(Outbound::Event(event)) => {
                    if send_json(socket, &event).is_err() {
                        return Leg::Reconnect;
                    }
                }
                Ok(Outbound::Close) | Err(TryRecvError::Disconnected) => {
                    finish(socket);
                    return Leg::Closed;
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        while let Some(chunk) = uplink.due(clock.elapsed().as_millis() as u64) {
            let event = json!({
                "event_type": "input.audio.append",
                "data": STANDARD.encode(chunk),
            });
            if send_json(socket, &event).is_err() {
                return Leg::Reconnect;
            }
        }

        if !heartbeat.beat(socket) {
            eprintln!("[live-gemini] connection went silent");
            return Leg::Reconnect;
        }

        let message = socket.read();
        if let Ok(message) = &message {
            heartbeat.heard(message);
        }
        let text = match message {
            Ok(Message::Text(text)) => text.as_str().to_string(),
            Ok(Message::Binary(bytes)) => String::from_utf8_lossy(&bytes).into_owned(),
            Ok(Message::Close(frame)) => {
                let Some(frame) = frame else {
                    return Leg::Reconnect;
                };
                return match frame.code {
                    // A drained server closes cleanly after its reconnect notice.
                    CloseCode::Normal | CloseCode::Away | CloseCode::Restart => Leg::Reconnect,
                    code => {
                        let code = u16::from(code);
                        let kind = classify(0, &frame.reason);
                        eprintln!("[live-gemini] closed {code}: {}", frame.reason);
                        Leg::Failed(kind)
                    }
                };
            }
            Ok(_) => continue,
            Err(WsError::Io(err))
                if matches!(err.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
            {
                continue
            }
            Err(err) => {
                eprintln!("[live-gemini] connection lost: {err}");
                return Leg::Reconnect;
            }
        };
        for decoded in decoder.decode(&text) {
            match decoded {
                Decoded::Item(item) => push(item),
                Decoded::Reconnect => return Leg::Reconnect,
                Decoded::Ended => return Leg::Failed(ERR_ENDED),
                Decoded::Failed(code) => return Leg::Failed(code),
            }
        }
    }
}

/// End the session on the server. An open session keeps costing money.
fn finish(socket: &mut Socket) {
    if send_json(socket, &json!({ "event_type": "interaction.complete" })).is_ok() {
        let until = Instant::now() + CLOSE_GRACE;
        let mut decoder = Decoder::default();
        while Instant::now() < until {
            match socket.read() {
                Ok(Message::Text(text)) => {
                    let ended = |item: &Decoded| matches!(item, Decoded::Ended);
                    if decoder.decode(text.as_str()).iter().any(ended) {
                        break;
                    }
                }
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

enum Decoded {
    Item(Inbound),
    Reconnect,
    Ended,
    Failed(&'static str),
}

/// Both speakers can talk at once, so transcripts are tracked per stream.
#[derive(Default)]
struct Decoder {
    transcripts: HashMap<String, (bool, String)>,
    /// Finished lines, oldest first, for [`Link::renew`].
    said: VecDeque<(bool, String)>,
    /// The server accepted this connection.
    attached: bool,
}

impl Decoder {
    fn recap(&self) -> String {
        if self.said.is_empty() {
            return String::new();
        }
        let mut recap = String::from(
            "\n\nThe line dropped and is back now. Do not greet the user again. The talk so far:",
        );
        for (from_user, text) in &self.said {
            let who = if *from_user { "User" } else { "You" };
            recap.push_str(&format!("\n{who}: {text}"));
        }
        recap
    }

    fn decode(&mut self, raw: &str) -> Vec<Decoded> {
        let Ok(frame) = serde_json::from_str::<Value>(raw) else {
            return Vec::new();
        };
        match frame.get("events").and_then(Value::as_array) {
            Some(events) => events.iter().filter_map(|e| self.decode_one(e)).collect(),
            None => self.decode_one(&frame).into_iter().collect(),
        }
    }

    fn decode_one(&mut self, event: &Value) -> Option<Decoded> {
        let text = |key: &str| event.get(key).and_then(Value::as_str).unwrap_or("");
        let item = match text("event_type") {
            "interaction.connected" => {
                self.attached = true;
                Inbound::Event(LiveServerEvent::SessionReady {
                    session_id: String::new(),
                })
            }
            "output.audio.append" => Inbound::Audio(
                STANDARD
                    .decode(text("data"))
                    .ok()
                    .filter(|p| !p.is_empty())?,
            ),
            "output.transcript.start" => {
                let from_user = text("source") == "user";
                let id = text("transcript_id").to_string();
                self.transcripts
                    .insert(id.clone(), (from_user, String::new()));
                if from_user {
                    return Some(Decoded::Item(Inbound::UserStart(id)));
                }
                return None;
            }
            "output.transcript.delta" => {
                if text("transcription_type") == "interim" || text("text").is_empty() {
                    return None;
                }
                let (from_user, so_far) = self.transcripts.get_mut(text("transcript_id"))?;
                so_far.push_str(text("text"));
                // `is_final` replaces the shown line, so each delta sends all of it.
                let text = so_far.trim().to_string();
                Inbound::Event(if *from_user {
                    LiveServerEvent::UserTranscript {
                        text,
                        is_final: true,
                    }
                } else {
                    LiveServerEvent::AssistantTranscript {
                        text,
                        is_final: true,
                    }
                })
            }
            "output.transcript.stop" => {
                let (from_user, line) = self.transcripts.remove(text("transcript_id"))?;
                if !line.trim().is_empty() {
                    self.said.push_back((from_user, line.trim().to_string()));
                    if self.said.len() > RECAP_LINES {
                        self.said.pop_front();
                    }
                }
                if from_user {
                    return Some(Decoded::Item(Inbound::UserEnd(
                        text("transcript_id").to_string(),
                        line,
                    )));
                }
                return None;
            }
            "function_call" => {
                eprintln!(
                    "[live-gemini] function_call name={} call_id={}",
                    text("name"),
                    text("call_id")
                );
                Inbound::Event(LiveServerEvent::ToolCall {
                    call_id: text("call_id").to_string(),
                    name: text("name").to_string(),
                    arguments: event.get("arguments").cloned().unwrap_or_else(|| json!({})),
                })
            }
            "interaction.requires_reconnection" => return Some(Decoded::Reconnect),
            "interaction.completed" | "interaction.cancelled" | "interaction.canceled" => {
                return Some(Decoded::Ended)
            }
            "interaction.status_update" => {
                return match text("status") {
                    "failed" => Some(Decoded::Failed(ERR_SERVICE)),
                    "completed" | "cancelled" => Some(Decoded::Ended),
                    _ => None,
                }
            }
            "error" => {
                let detail = event.get("error").unwrap_or(event).to_string();
                eprintln!("[live-gemini] server error: {detail}");
                return Some(Decoded::Failed(classify(0, &detail)));
            }
            other => {
                if !other.is_empty()
                    && !other.starts_with("output.audio")
                    && !other.starts_with("output.transcript")
                {
                    eprintln!("[live-gemini] unhandled event_type={other}");
                }
                return None;
            }
        };
        Some(Decoded::Item(item))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn events(decoder: &mut Decoder, raw: Value) -> Vec<LiveServerEvent> {
        decoder
            .decode(&raw.to_string())
            .into_iter()
            .filter_map(|item| match item {
                Decoded::Item(Inbound::Event(event)) => Some(event),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn create_body_uses_only_what_the_duplex_model_accepts() {
        let body = build_create_body(&GeminiConfig::new("k", true));
        assert_eq!(body["model"], "gemini-live-duplex-1");
        assert_eq!(body["store"], false);
        // "minimal" is rejected by this model.
        assert_eq!(body["generation_config"]["thinking_level"], "low");
        assert!(body.get("input").is_none());
        assert!(!body.to_string().contains("vad_mode"));
    }

    #[test]
    fn real_error_bodies_map_to_plain_reasons() {
        let bad_key = r#"[{"error":{"code":400,"message":"API key not valid. Please pass a valid API key.","status":"INVALID_ARGUMENT","details":[{"reason":"API_KEY_INVALID"}]}}]"#;
        assert_eq!(classify(400, bad_key), ERR_KEY);
        assert_eq!(
            classify(
                400,
                "User location is not supported for the API use without a billing account linked."
            ),
            ERR_REGION
        );
        assert_eq!(classify(429, ""), ERR_QUOTA);
        assert_eq!(
            classify(
                402,
                r#"{"error":{"code":"payment_required","message":"Your prepayment credits are depleted."}}"#
            ),
            ERR_QUOTA
        );
        assert_eq!(classify(503, "overloaded"), ERR_SERVICE);
    }

    #[test]
    fn mic_stream_never_has_a_gap() {
        let mut uplink = Uplink::default();
        for _ in 0..5 {
            uplink.push(&[1; 640]);
        }
        assert_eq!(uplink.due(100).unwrap(), vec![1; 3200]);
        assert!(uplink.due(250).is_none());

        // Muted: silence covers exactly the time that passed.
        let mut sent = 0;
        for now in (100..=2_100).step_by(20) {
            if let Some(chunk) = uplink.due(now) {
                assert!(chunk.iter().all(|byte| *byte == 0));
                sent += chunk.len();
            }
        }
        assert_eq!(sent, 2_000 * INPUT_BYTES_PER_MS);
    }

    #[test]
    fn overlapping_transcripts_stay_apart() {
        let mut decoder = Decoder::default();
        for (id, source) in [("m", "model"), ("u", "user")] {
            events(
                &mut decoder,
                json!({"event_type": "output.transcript.start", "transcript_id": id, "source": source}),
            );
        }
        let delta = |id: &str, kind: &str, text: &str| json!({"event_type": "output.transcript.delta", "transcript_id": id, "transcription_type": kind, "text": text});
        events(&mut decoder, delta("m", "final", "The first"));
        let user = events(&mut decoder, delta("u", "final", "uh-huh"));
        assert!(events(&mut decoder, delta("m", "interim", " guess")).is_empty());
        let model = events(&mut decoder, delta("m", "final", " step"));
        assert!(
            matches!(&user[..], [LiveServerEvent::UserTranscript { text, .. }] if text == "uh-huh")
        );
        assert!(
            matches!(&model[..], [LiveServerEvent::AssistantTranscript { text, .. }] if text == "The first step")
        );
    }

    #[test]
    fn batched_frames_and_control_events_decode() {
        let mut decoder = Decoder::default();
        let batch = json!({"events": [
            {"event_type": "interaction.connected"},
            {"event_type": "output.audio.append", "data": STANDARD.encode([1u8, 2])},
            {"event_type": "step.start"},
            {"event_type": "interaction.requires_reconnection"},
        ]});
        let decoded = decoder.decode(&batch.to_string());
        assert!(matches!(
            &decoded[..],
            [
                Decoded::Item(Inbound::Event(LiveServerEvent::SessionReady { .. })),
                Decoded::Item(Inbound::Audio(pcm)),
                Decoded::Reconnect,
            ] if pcm == &[1, 2]
        ));
    }

    #[test]
    fn voice_task_hands_final_user_words_to_the_agent_once_without_a_function_call() {
        let mut decoder = Decoder::default();
        let mut adapter = GeminiDuplexAdapter::for_agent("k".into(), false);
        assert!(adapter.config.tools.is_empty());
        let mut session = crate::LiveSession::new(adapter.region(), adapter.id(), false);
        let batch = json!({"events": [
            {"event_type":"interaction.connected"},
            {"event_type":"output.transcript.start","source":"user","transcript_id":"u"},
            {"event_type":"output.transcript.delta","transcript_id":"u","transcription_type":"interim","text":"打开一下别的"},
            {"event_type":"output.transcript.delta","transcript_id":"u","text":"打开一下"},
            {"event_type":"output.transcript.start","source":"model","transcript_id":"m"},
            {"event_type":"output.transcript.delta","transcript_id":"m","text":"正在打开，请稍等"},
            {"event_type":"output.audio.append","data":"AQI="},
            {"event_type":"output.transcript.stop","transcript_id":"m"},
            {"event_type":"output.transcript.delta","transcript_id":"u","text":"计算器"},
            {"event_type":"output.transcript.stop","transcript_id":"u"},
            {"event_type":"output.transcript.stop","transcript_id":"u"}
        ]});
        for event in decoder.decode(&batch.to_string()) {
            if let Decoded::Item(item) = event {
                adapter.inbox.lock().unwrap().push_back(item);
            }
        }
        for event in adapter.poll() {
            let _ = session.on_server_event(event);
        }
        assert_eq!(session.snapshot().user_transcript, "打开一下计算器");
        assert_eq!(session.snapshot().assistant_transcript, "正在打开，请稍等");
        adapter.agent_turns.as_mut().unwrap().stopped =
            Some(Instant::now() - Duration::from_secs(1));
        let effects: Vec<_> = adapter
            .poll()
            .into_iter()
            .flat_map(|event| session.on_server_event(event))
            .collect();
        let handoffs: Vec<_> = effects
            .iter()
            .filter(|effect| matches!(effect, crate::LiveEffect::RunTool { .. }))
            .collect();
        let [crate::LiveEffect::RunTool {
            name,
            arguments,
            call_id,
        }] = handoffs.as_slice()
        else {
            panic!("expected one local handoff, got {effects:?}");
        };
        assert_eq!(name, "speak_task");
        assert_eq!(crate::tasks::request_text(arguments), "打开一下计算器");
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
            "local replies are not Gemini function results"
        );
        adapter
            .inbox
            .lock()
            .unwrap()
            .push_back(Inbound::Event(LiveServerEvent::ToolCall {
                name: "start_task".into(),
                call_id: "late".into(),
                arguments: json!({"request":"重复"}),
            }));
        assert!(adapter
            .poll()
            .iter()
            .all(|event| !matches!(event, LiveServerEvent::ToolCall { .. })));
    }

    #[test]
    fn voice_task_waits_for_the_last_fragment_and_discards_muted_speech() {
        let now = Instant::now();
        let mut turns = AgentTurns::default();
        turns.start("a".into());
        turns.end("a".into(), "open".into(), now);
        turns.start("b".into());
        assert!(turns.take_request(now + Duration::from_secs(2)).is_none());
        turns.end("b".into(), "it".into(), now + Duration::from_secs(2));
        let later = now + Duration::from_secs(3);
        assert!(
            matches!(turns.take_request(later), Some(LiveServerEvent::ToolCall { arguments, .. }) if arguments["request"] == "open it")
        );
        turns.start("b".into());
        turns.end("b".into(), "it".into(), now);
        assert!(turns.take_request(later).is_none());
        turns.start("d".into());
        turns.end("d".into(), "帮忙 打开 一下 计算器".into(), now);
        assert!(
            matches!(turns.take_request(later), Some(LiveServerEvent::ToolCall { arguments, .. }) if arguments["request"] == "帮忙打开一下计算器")
        );
        let mut adapter = GeminiDuplexAdapter::for_agent("k".into(), false);
        adapter
            .send(LiveClientEvent::MuteChanged { muted: true })
            .unwrap();
        let turns = adapter.agent_turns.as_mut().unwrap();
        turns.start("c".into());
        turns.end("c".into(), "not sent".into(), now);
        assert!(turns.take_request(later).is_none());
    }

    #[test]
    fn tool_result_carries_the_name_of_its_call() {
        let mut adapter = GeminiDuplexAdapter::new(GeminiConfig::new("k", true));
        let (tx, rx) = mpsc::channel();
        adapter.outbound = Some(tx);
        adapter
            .inbox
            .lock()
            .unwrap()
            .push_back(Inbound::Event(LiveServerEvent::ToolCall {
                call_id: "c1".into(),
                name: "screen_open".into(),
                arguments: json!({}),
            }));
        adapter.poll();
        adapter
            .send(LiveClientEvent::ToolResult {
                call_id: "c1".into(),
                output: r#"{"ok":true}"#.into(),
                is_error: false,
            })
            .unwrap();
        let Ok(Outbound::Event(event)) = rx.try_recv() else {
            panic!("no event sent");
        };
        assert_eq!(event["event_type"], "function_result");
        assert_eq!(event["name"], "screen_open");
        assert_eq!(event["result"]["ok"], true);
    }

    #[test]
    fn session_survives_a_reconnect_notice_and_ends_on_the_server() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}/live", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            let accept = || {
                let (tcp, _) = listener.accept().unwrap();
                let mut ws = tungstenite::accept(tcp).unwrap();
                let hello: Value =
                    serde_json::from_str(ws.read().unwrap().to_text().unwrap()).unwrap();
                assert_eq!(hello["event_type"], "interaction.connect");
                assert_eq!(hello["id"], "same-id");
                ws.send(Message::Text(
                    r#"{"event_type":"interaction.connected"}"#.into(),
                ))
                .unwrap();
                ws
            };
            let mut first = accept();
            first
                .send(Message::Text(
                    r#"{"event_type":"interaction.requires_reconnection"}"#.into(),
                ))
                .unwrap();
            while first.read().is_ok() {}

            let mut second = accept();
            let mut audio_chunks = 0;
            loop {
                let message = second.read().unwrap();
                let Ok(text) = message.to_text() else {
                    continue;
                };
                let event: Value = serde_json::from_str(text).unwrap();
                match event["event_type"].as_str().unwrap() {
                    "input.audio.append" => audio_chunks += 1,
                    "interaction.complete" => break,
                    other => panic!("unexpected {other}"),
                }
            }
            second
                .send(Message::Text(
                    r#"{"event_type":"interaction.completed"}"#.into(),
                ))
                .unwrap();
            audio_chunks
        });

        let link = Link {
            url,
            config: GeminiConfig::new("k", true),
            id: "same-id".into(),
            create: |_| panic!("the session is still there"),
        };
        let socket = link.open().unwrap();
        let (tx, rx) = mpsc::channel();
        let inbox = Inbox::default();
        let seen = inbox.clone();
        let client = thread::spawn(move || run_loop(socket, link, rx, inbox));
        let deadline = Instant::now() + Duration::from_secs(5);
        while seen.lock().unwrap().len() < 3 {
            assert!(Instant::now() < deadline, "never reconnected");
            thread::sleep(Duration::from_millis(10));
        }
        // No mic frames at all, like a muted mic: silence must still flow.
        thread::sleep(Duration::from_millis(600));
        drop(tx);
        client.join().unwrap();
        assert!(server.join().unwrap() >= 2);
        assert!(matches!(
            seen.lock().unwrap().make_contiguous(),
            [
                Inbound::Event(LiveServerEvent::SessionReady { .. }),
                Inbound::Event(LiveServerEvent::Reconnecting),
                Inbound::Event(LiveServerEvent::SessionReady { .. }),
            ]
        ));
    }

    #[test]
    fn a_forgotten_session_starts_again_with_the_talk_so_far() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}/live", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            let accept = |id: &str, replies: &[Value]| {
                let (tcp, _) = listener.accept().unwrap();
                let mut ws = tungstenite::accept(tcp).unwrap();
                let hello: Value =
                    serde_json::from_str(ws.read().unwrap().to_text().unwrap()).unwrap();
                assert_eq!(hello["id"], id);
                for reply in replies {
                    ws.send(Message::Text(reply.to_string().into())).unwrap();
                }
                ws
            };
            let mut cut = accept(
                "old",
                &[
                    json!({"event_type": "interaction.connected"}),
                    json!({"event_type": "output.transcript.start", "transcript_id": "u", "source": "user"}),
                    json!({"event_type": "output.transcript.delta", "transcript_id": "u", "text": "book a table"}),
                    json!({"event_type": "output.transcript.stop", "transcript_id": "u"}),
                    json!({"event_type": "interaction.requires_reconnection"}),
                ],
            );
            while cut.read().is_ok() {}
            let mut gone = accept(
                "old",
                &[json!({"event_type": "error", "error": {"message": "interaction not found"}})],
            );
            while gone.read().is_ok() {}
            let mut fresh = accept("new", &[json!({"event_type": "interaction.connected"})]);
            while fresh.read().is_ok() {}
        });

        let link = Link {
            url,
            config: GeminiConfig::new("k", true),
            id: "old".into(),
            create: |config| {
                assert!(config.instructions.contains("User: book a table"));
                Ok("new".into())
            },
        };
        let socket = link.open().unwrap();
        let (tx, rx) = mpsc::channel();
        let inbox = Inbox::default();
        let seen = inbox.clone();
        let client = thread::spawn(move || run_loop(socket, link, rx, inbox));
        let ready = || {
            let is_ready = |item: &&Inbound| {
                matches!(item, Inbound::Event(LiveServerEvent::SessionReady { .. }))
            };
            seen.lock().unwrap().iter().filter(is_ready).count()
        };
        let deadline = Instant::now() + Duration::from_secs(8);
        while ready() < 2 {
            assert!(Instant::now() < deadline, "never came back");
            thread::sleep(Duration::from_millis(10));
        }
        drop(tx);
        client.join().unwrap();
        server.join().unwrap();
        let failed = |item: &Inbound| matches!(item, Inbound::Event(LiveServerEvent::Error { .. }));
        assert!(!seen.lock().unwrap().iter().any(failed));
    }

    /// Proves TLS and the upgrade request reach Google. Run by hand.
    #[test]
    #[ignore = "needs network"]
    fn live_socket_reaches_google() {
        let link = Link {
            url: LIVE_URL.to_string(),
            config: GeminiConfig::new("invalid-test", true),
            id: "none".into(),
            create: |_| Err(anyhow!(ERR_KEY)),
        };
        let code = match link.open() {
            Err(err) => err.to_string(),
            Ok(socket) => {
                let (_tx, rx) = mpsc::channel();
                let inbox = Inbox::default();
                run_loop(socket, link, rx, inbox.clone());
                let mut inbox = inbox.lock().unwrap();
                match inbox.pop_back() {
                    Some(Inbound::Event(LiveServerEvent::Error { message, .. })) => message,
                    _ => panic!("no error reported"),
                }
            }
        };
        assert_ne!(code, ERR_NETWORK);
        eprintln!("google answered: {code}");
    }

    #[test]
    fn create_and_tts_bodies_share_same_prebuilt_voice() {
        let create = build_create_body(&GeminiConfig::new("k", true));
        assert_eq!(
            create["generation_config"]["speech_config"][0]["voice"],
            GEMINI_VOICE
        );
        let tts = build_tts_body("已经关好了。", GEMINI_VOICE);
        assert_eq!(tts["generationConfig"]["responseModalities"][0], "AUDIO");
        assert_eq!(
            tts["generationConfig"]["speechConfig"]["voiceConfig"]["prebuiltVoiceConfig"]
                ["voiceName"],
            GEMINI_VOICE
        );
        let sample = vec![1u8, 2, 3, 4];
        let payload = json!({
            "candidates": [{
                "content": {
                    "parts": [{
                        "inlineData": {
                            "mimeType": "audio/L16;codec=pcm;rate=24000",
                            "data": STANDARD.encode(&sample),
                        }
                    }]
                }
            }]
        });
        assert_eq!(extract_tts_pcm(&payload), Some(sample));
    }

    /// Talks to Google with a key that cannot work. Run by hand:
    /// `cargo test -p agent-doctor-live -- --ignored`
    #[test]
    #[ignore = "needs network"]
    fn bad_key_is_reported_as_a_key_problem() {
        let mut adapter = GeminiDuplexAdapter::new(GeminiConfig::new("invalid-test", true));
        assert_eq!(adapter.connect().unwrap_err().to_string(), ERR_KEY);
    }
}
