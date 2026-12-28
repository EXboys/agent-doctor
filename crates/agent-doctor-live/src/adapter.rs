//! Vendor adapter trait + P0 local loopback adapter.
//!
//! P1 (Doubao Seed-Realtime / Qwen Omni) and P2 (Gemini Live Duplex / GPT-Live)
//! implement [`LiveAdapter`] without changing the desktop audio loop or UI.

use std::collections::VecDeque;

use anyhow::Result;

use crate::types::{LiveClientEvent, LiveRegion, LiveServerEvent};

pub trait LiveAdapter: Send {
    /// Short identifier shown in debug/status snapshots (e.g. `local-loopback`,
    /// `doubao-seed-realtime`, `gemini-live-duplex`).
    fn id(&self) -> &'static str;

    /// Target region this adapter serves.
    fn region(&self) -> LiveRegion;

    /// Establish the session (or prepare local state) and enqueue `SessionReady`.
    fn connect(&mut self) -> Result<()>;

    /// Send one outbound client event (audio frame, screen frame, tool result, cancel).
    fn send(&mut self, event: LiveClientEvent) -> Result<()>;

    /// Drain any normalized inbound server events ready right now (non-blocking).
    fn poll(&mut self) -> Vec<LiveServerEvent>;

    /// The model decides when to yield. Mic speech must not cut its playback.
    fn model_led_turns(&self) -> bool {
        false
    }

    /// Whether the vendor charges for the time this session is open.
    fn metered(&self) -> bool {
        true
    }

    /// Another headset can gain or lose echo cancellation during a call.
    fn set_aec_active(&mut self, _active: bool) {}

    /// Optional local speaker test playback (implemented by [`LoopbackAdapter`]).
    fn queue_test_playback(&mut self, _pcm16: Vec<u8>, _sample_rate: u32) {}
}

/// P0 local adapter: binds to no cloud vendor yet. Accepts audio frames cleanly
/// and lets the user trigger a local speaker test tone to verify hardware AEC
/// and barge-in on their real speakers.
pub struct LoopbackAdapter {
    region: LiveRegion,
    inbox: VecDeque<LiveServerEvent>,
}

impl LoopbackAdapter {
    pub fn new(region: LiveRegion) -> Self {
        Self {
            region,
            inbox: VecDeque::new(),
        }
    }
}

impl LiveAdapter for LoopbackAdapter {
    fn id(&self) -> &'static str {
        "local-loopback"
    }

    fn region(&self) -> LiveRegion {
        self.region
    }

    fn metered(&self) -> bool {
        false
    }

    fn connect(&mut self) -> Result<()> {
        self.inbox.push_back(LiveServerEvent::SessionReady {
            session_id: "p0-local".into(),
        });
        Ok(())
    }

    fn send(&mut self, event: LiveClientEvent) -> Result<()> {
        if matches!(event, LiveClientEvent::CancelResponse) {
            self.inbox.push_back(LiveServerEvent::ResponseCanceled);
        }
        Ok(())
    }

    fn poll(&mut self) -> Vec<LiveServerEvent> {
        self.inbox.drain(..).collect()
    }

    fn queue_test_playback(&mut self, pcm16: Vec<u8>, sample_rate: u32) {
        self.inbox.push_back(LiveServerEvent::ResponseStarted);
        self.inbox
            .push_back(LiveServerEvent::AudioOut { pcm16, sample_rate });
        self.inbox.push_back(LiveServerEvent::ResponseDone);
    }
}
