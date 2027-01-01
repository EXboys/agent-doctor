//! Provider-agnostic full-duplex live session core.
//!
//! P0 establishes the shared session state machine, event contract, AEC-aware
//! barge-in detector, persisted user preferences (off by default), and the
//! [`LiveAdapter`] trait so domestic (Doubao / Qwen) and overseas (Gemini /
//! GPT-Live) adapters plug into the exact same desktop loop in P1/P2.

pub mod adapter;
pub mod agent_turns;
pub mod barge;
pub mod doubao;
pub mod gemini;
pub mod keys;
mod link;
mod net;
mod playout;
pub mod prefs;
pub mod session;
pub mod tasks;
pub mod teamups;
pub mod types;

pub use adapter::{LiveAdapter, LoopbackAdapter};
pub use barge::LiveBargeDetector;
pub use doubao::{DoubaoConfig, DoubaoRealtimeAdapter};
pub use gemini::{GeminiConfig, GeminiDuplexAdapter};
pub use keys::{
    live_key_status, load_live_api_key, save_live_api_key, LiveKeyStatus, VENDOR_DOUBAO,
    VENDOR_GEMINI, VENDOR_OPENAI, VENDOR_QWEN,
};
pub use prefs::{load_live_prefs, save_live_prefs};
pub use session::{LiveEffect, LiveSession};
pub use teamups::{
    official_live_enabled, official_live_requested, teamups_live_auth, TeamupsLiveAdapter,
    TeamupsLiveConfig, TeamupsLiveMode,
};
pub use types::{
    LiveClientEvent, LivePhase, LivePrefs, LiveRegion, LiveServerEvent, LiveSnapshot, LiveTask,
    LiveTaskState, DEFAULT_IDLE_TIMEOUT_SECS,
};
