use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Automatically disconnect an idle live session so a forgotten switch cannot
/// keep billing or holding the microphone.
pub const DEFAULT_IDLE_TIMEOUT_SECS: u64 = 60;

/// High-level model route chosen by the user. Concrete vendor selection stays
/// behind the adapter layer (P1 domestic: Doubao/Qwen, P2 overseas: Gemini/GPT-Live).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LiveRegion {
    #[default]
    Domestic,
    Overseas,
    Official,
}

impl LiveRegion {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Domestic => "domestic",
            Self::Overseas => "overseas",
            Self::Official => "official",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "domestic" | "cn" | "china" => Some(Self::Domestic),
            "overseas" | "global" | "intl" => Some(Self::Overseas),
            "official" => Some(Self::Official),
            _ => None,
        }
    }
}

/// Persisted preferences for the live duplex feature. Always off by default.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LivePrefs {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub region: LiveRegion,
    #[serde(default = "default_true")]
    pub aec_enabled: bool,
    #[serde(default = "default_idle_timeout")]
    pub idle_timeout_secs: u64,
}

fn default_true() -> bool {
    true
}

fn default_idle_timeout() -> u64 {
    DEFAULT_IDLE_TIMEOUT_SECS
}

impl Default for LivePrefs {
    fn default() -> Self {
        Self {
            enabled: false,
            region: LiveRegion::Domestic,
            aec_enabled: true,
            idle_timeout_secs: DEFAULT_IDLE_TIMEOUT_SECS,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LivePhase {
    #[default]
    Off,
    Connecting,
    /// The line dropped during the call and we are dialing again.
    Reconnecting,
    Listening,
    Speaking,
    Working,
    Interrupted,
    Error,
}

/// Where the job the person handed over by voice stands.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveTaskState {
    #[default]
    Idle,
    Running,
    /// Waiting for a click on the computer.
    NeedsYou,
    Done,
    Failed,
}

impl LiveTaskState {
    /// The job is not over, so the call should stay open for its result.
    pub fn is_open(self) -> bool {
        matches!(self, Self::Running | Self::NeedsYou)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveTask {
    pub state: LiveTaskState,
    /// The person's own words for the job.
    pub text: String,
}

/// Outbound events from the shared desktop session to whichever vendor adapter
/// is connected.
#[derive(Debug, Clone)]
pub enum LiveClientEvent {
    AudioFrame {
        pcm16_16k: Vec<u8>,
        rms: f32,
        duration_ms: u64,
    },
    ScreenFrame {
        jpeg: Vec<u8>,
        width: u32,
        height: u32,
        frame_id: u64,
    },
    MuteChanged {
        muted: bool,
    },
    ToolResult {
        call_id: String,
        output: String,
        is_error: bool,
    },
    /// Ask the live voice model to speak a fixed notice in its own voice.
    SpeakText {
        text: String,
    },
    CancelResponse,
    Close,
}

/// Inbound events normalized from any vendor adapter into the shared session.
#[derive(Debug, Clone)]
pub enum LiveServerEvent {
    SessionReady {
        session_id: String,
    },
    /// The line dropped. `SessionReady` follows once it is back.
    Reconnecting,
    UserTranscript {
        text: String,
        is_final: bool,
    },
    AssistantTranscript {
        text: String,
        is_final: bool,
    },
    AudioOut {
        pcm16: Vec<u8>,
        sample_rate: u32,
    },
    ResponseStarted,
    ResponseDone,
    ResponseCanceled,
    ToolCall {
        call_id: String,
        name: String,
        arguments: Value,
    },
    Error {
        message: String,
        recoverable: bool,
    },
}

/// UI-facing status snapshot emitted to the Ask window and Island.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveSnapshot {
    pub active: bool,
    pub phase: LivePhase,
    pub region: LiveRegion,
    pub adapter: String,
    pub aec_active: bool,
    pub muted: bool,
    pub mic_rms: f32,
    pub elapsed_secs: u64,
    /// Connected time the vendor charges for. Zero for a microphone test.
    #[serde(default)]
    pub billed_secs: u64,
    /// The call ended by itself because nobody spoke.
    #[serde(default)]
    pub ended_idle: bool,
    pub barge_count: u64,
    pub user_transcript: String,
    pub assistant_transcript: String,
    pub error: String,
    #[serde(default)]
    pub task: LiveTask,
}

impl Default for LiveSnapshot {
    fn default() -> Self {
        Self {
            active: false,
            phase: LivePhase::Off,
            region: LiveRegion::Domestic,
            adapter: "local-loopback".into(),
            aec_active: false,
            muted: false,
            mic_rms: 0.0,
            elapsed_secs: 0,
            billed_secs: 0,
            ended_idle: false,
            barge_count: 0,
            user_transcript: String::new(),
            assistant_transcript: String::new(),
            error: String::new(),
            task: LiveTask::default(),
        }
    }
}
