//! Provider-agnostic live session state machine.
//!
//! Pure logic with no OS audio or network side effects, so every transition
//! (connecting, listening, speaking, barge-in, mute, tool handoff, idle
//! timeout) is unit-tested independently of any vendor API.

use std::collections::VecDeque;

use agent_doctor_voice::BargeAction;
use serde_json::Value;

use crate::agent_turns::{is_local_handoff, DirectHandoff};
use crate::barge::{LiveBargeDetector, AEC_SPEECH_RMS};
use crate::types::{
    LiveClientEvent, LivePhase, LiveRegion, LiveServerEvent, LiveSnapshot, LiveTask,
    DEFAULT_IDLE_TIMEOUT_SECS,
};

/// Minimum RMS considered "user activity" for resetting the idle timer.
const ACTIVITY_RMS: f32 = 0.015;

/// Gemini partials are the next fragment. Every other live line resends the
/// utterance so far, so appending those partials repeats the sentence.
fn cumulative_user_partials(adapter: &str) -> bool {
    !adapter.starts_with("gemini")
}

fn merge_user_transcript(
    current: &str,
    incoming: &str,
    is_final: bool,
    utterance_open: bool,
    cumulative: bool,
) -> String {
    let piece = incoming.trim();
    if piece.is_empty() {
        return current.to_string();
    }
    if is_final || !utterance_open || cumulative {
        return piece.to_string();
    }
    if current.ends_with(piece) {
        return current.to_string();
    }
    format!("{current}{piece}")
}

/// Sustained mic speech above this level unlocks a new model turn while a task runs.
const SPEECH_UNLOCK_RMS: f32 = 0.025;
const SPEECH_UNLOCK_MS: u64 = 160;

/// While a job runs, silence is normal, so the call stays open this long. It
/// still ends some day, because an open call can cost money.
const TASK_HOLD_MS: u64 = 10 * 60 * 1000;

/// Our own sentence waits for this much quiet, so it does not land on top of
/// the person or of the reply they are about to get.
const QUIET_BEFORE_NOTICE_MS: u64 = 450;

/// Longer than an "uh-huh", so the person really wants the floor.
const TALKING_OVER_MS: u64 = 700;

/// The room keeps ringing this long after the speaker stops.
const ECHO_TAIL_MS: u64 = 250;

/// Without echo cancellation the speaker stays silent this long after the
/// person cut in, and until they stop talking.
const YIELD_MS: u64 = 1500;
const YIELD_AFTER_SPEECH_MS: u64 = 400;

/// A sentence the app says by itself, such as "it is done".
struct Notice {
    pcm16: Vec<u8>,
    sample_rate: u32,
    text: String,
}

impl Notice {
    fn duration_ms(&self) -> u64 {
        pcm_ms(self.pcm16.len(), self.sample_rate)
    }
}

fn pcm_ms(bytes: usize, sample_rate: u32) -> u64 {
    bytes as u64 / 2 * 1000 / u64::from(sample_rate.max(1))
}

#[derive(Debug, Clone)]
pub enum LiveEffect {
    SendClient(LiveClientEvent),
    PlayAudio {
        pcm16: Vec<u8>,
        sample_rate: u32,
    },
    FlushPlayback,
    RunTool {
        call_id: String,
        name: String,
        arguments: Value,
    },
    CloseSession {
        reason: String,
    },
}

pub struct LiveSession {
    active: bool,
    phase: LivePhase,
    region: LiveRegion,
    adapter: String,
    aec_active: bool,
    muted: bool,
    mic_rms: f32,
    elapsed_ms: u64,
    idle_ms: u64,
    idle_timeout_ms: u64,
    barge_count: u64,
    user_transcript: String,
    /// Doubao and the official relay resend the whole utterance on each partial.
    /// Gemini sends only the next piece. After a final line, the next partial
    /// starts a new utterance either way.
    user_utterance_open: bool,
    assistant_transcript: String,
    error: String,
    barge: LiveBargeDetector,
    active_tool_call: Option<String>,
    model_led_turns: bool,
    metered: bool,
    billed_ms: u64,
    ended_idle: bool,
    /// Reply audio the speaker still has to play.
    play_left_ms: u64,
    /// The server is done with this reply. Only the speaker is still busy.
    reply_over: bool,
    /// The person said something while the speaker was finishing.
    heard_during_tail: bool,
    talk_over_ms: u64,
    echo_ms: u64,
    yield_ms: u64,
    task: LiveTask,
    quiet_ms: u64,
    notices: VecDeque<Notice>,
    /// The notice being played and how long it still takes.
    playing: Option<(Notice, u64)>,
    /// Whether the current model response emitted audio or transcript.
    reply_had_speech: bool,
    /// The model already spoke after the user's last turn; suppress unsolicited
    /// "still waiting" chatter while a background task is running.
    replied_since_user_spoke: bool,
    /// Currently dropping an unsolicited follow-up reply from the server.
    suppressing_reply: bool,
    /// Sustained user voice duration while idle, used to unlock the floor early.
    user_voice_ms: u64,
    /// Direct voice hands every finished sentence to the desktop agent.
    direct_handoff: bool,
    handoff: DirectHandoff,
}

impl LiveSession {
    pub fn new(region: LiveRegion, adapter: impl Into<String>, aec_active: bool) -> Self {
        Self {
            active: true,
            phase: LivePhase::Connecting,
            region,
            adapter: adapter.into(),
            aec_active,
            muted: false,
            mic_rms: 0.0,
            elapsed_ms: 0,
            idle_ms: 0,
            idle_timeout_ms: DEFAULT_IDLE_TIMEOUT_SECS * 1000,
            barge_count: 0,
            user_transcript: String::new(),
            user_utterance_open: false,
            assistant_transcript: String::new(),
            error: String::new(),
            barge: LiveBargeDetector::new(aec_active),
            active_tool_call: None,
            model_led_turns: false,
            metered: false,
            billed_ms: 0,
            ended_idle: false,
            play_left_ms: 0,
            reply_over: false,
            heard_during_tail: false,
            talk_over_ms: 0,
            echo_ms: 0,
            yield_ms: 0,
            task: LiveTask::default(),
            quiet_ms: 0,
            notices: VecDeque::new(),
            playing: None,
            reply_had_speech: false,
            replied_since_user_spoke: false,
            suppressing_reply: false,
            user_voice_ms: 0,
            direct_handoff: false,
            handoff: DirectHandoff::default(),
        }
    }

    /// The voice model only talks. Finished sentences go to the desktop agent.
    pub fn with_direct_handoff(mut self, enabled: bool) -> Self {
        self.direct_handoff = enabled;
        self
    }

    /// See [`crate::LiveAdapter::model_led_turns`].
    pub fn with_model_led_turns(mut self, model_led: bool) -> Self {
        self.model_led_turns = model_led;
        self
    }

    /// See [`crate::LiveAdapter::metered`].
    pub fn with_metered(mut self, metered: bool) -> Self {
        self.metered = metered;
        self
    }

    /// Plugging in a headset can turn echo cancellation on or off.
    pub fn set_aec_active(&mut self, active: bool) {
        if self.aec_active != active {
            self.aec_active = active;
            self.barge = LiveBargeDetector::new(active);
        }
    }

    pub fn with_idle_timeout_secs(mut self, secs: u64) -> Self {
        self.idle_timeout_ms = secs.max(10) * 1000;
        self
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn phase(&self) -> LivePhase {
        self.phase
    }

    pub fn snapshot(&self) -> LiveSnapshot {
        LiveSnapshot {
            active: self.active,
            phase: self.phase,
            region: self.region,
            adapter: self.adapter.clone(),
            aec_active: self.aec_active,
            muted: self.muted,
            mic_rms: self.mic_rms,
            elapsed_secs: self.elapsed_ms / 1000,
            billed_secs: self.billed_ms / 1000,
            ended_idle: self.ended_idle,
            barge_count: self.barge_count,
            user_transcript: self.user_transcript.clone(),
            assistant_transcript: self.assistant_transcript.clone(),
            error: self.error.clone(),
            task: self.task.clone(),
        }
    }

    pub fn set_task(&mut self, task: LiveTask) {
        self.idle_ms = 0;
        self.task = task;
    }

    /// Say something of our own as soon as nobody is talking.
    pub fn queue_notice(&mut self, pcm16: Vec<u8>, sample_rate: u32) {
        self.queue_spoken_notice(pcm16, sample_rate, String::new());
    }

    /// Same as [`Self::queue_notice`], and show the sentence that was spoken.
    pub fn queue_spoken_notice(&mut self, pcm16: Vec<u8>, sample_rate: u32, text: String) {
        if self.active && !pcm16.is_empty() {
            self.idle_ms = 0;
            self.notices.push_back(Notice {
                pcm16,
                sample_rate,
                text,
            });
        }
    }

    /// Ask the connected live voice model to speak `text` in its own native
    /// voice, unlocking the idle-chatter guard for this one announcement.
    pub fn speak_via_model(&mut self, text: String) -> Vec<LiveEffect> {
        let text = text.trim().to_string();
        if !self.active || text.is_empty() {
            return Vec::new();
        }
        self.idle_ms = 0;
        self.replied_since_user_spoke = false;
        self.suppressing_reply = false;
        self.assistant_transcript = text.clone();
        vec![LiveEffect::SendClient(LiveClientEvent::SpeakText { text })]
    }

    pub fn set_muted(&mut self, muted: bool) -> Vec<LiveEffect> {
        if !self.active || self.muted == muted {
            return Vec::new();
        }
        self.muted = muted;
        self.mic_rms = 0.0;
        self.handoff.set_muted(muted);
        vec![LiveEffect::SendClient(LiveClientEvent::MuteChanged {
            muted,
        })]
    }

    /// Hand off a finished sentence once the pause or the model's reply says so.
    pub fn poll_direct_handoff(&mut self) -> Vec<LiveEffect> {
        if !self.active || !self.direct_handoff {
            return Vec::new();
        }
        self.take_handoff()
    }

    fn take_handoff(&mut self) -> Vec<LiveEffect> {
        let Some(LiveServerEvent::ToolCall {
            call_id,
            name,
            arguments,
        }) = self.handoff.take_request(std::time::Instant::now())
        else {
            return Vec::new();
        };
        self.idle_ms = 0;
        self.phase = LivePhase::Working;
        self.active_tool_call = Some(call_id.clone());
        vec![LiveEffect::RunTool {
            call_id,
            name,
            arguments,
        }]
    }

    /// Process one captured microphone frame (typically 20 ms).
    pub fn on_audio_frame(
        &mut self,
        pcm16_16k: Vec<u8>,
        rms: f32,
        duration_ms: u64,
    ) -> Vec<LiveEffect> {
        if !self.active {
            return Vec::new();
        }
        let dt = duration_ms.max(1);
        self.advance_clocks(dt);

        if self.muted {
            self.mic_rms = 0.0;
            self.idle_ms = self.idle_ms.saturating_add(dt);
            let mut effects = self.step_notices(0.0, dt);
            effects.extend(self.check_idle_timeout());
            return effects;
        }

        self.mic_rms = rms;
        // A reply that never ends must not keep a paid call open.
        let replying = self.phase == LivePhase::Speaking && self.play_left_ms > 0;
        let busy = matches!(self.phase, LivePhase::Working | LivePhase::Reconnecting);
        if rms >= ACTIVITY_RMS || replying || busy {
            self.idle_ms = 0;
        } else {
            self.idle_ms = self.idle_ms.saturating_add(dt);
        }

        let mut effects = self.step_notices(rms, dt);
        effects.extend(self.step_barge(rms, dt));

        // Without echo cancellation the model would hear itself, take that for
        // the person, and stop its own reply.
        let only_echo = !self.aec_active && (self.playing.is_some() || self.echo_ms > 0);
        if !only_echo && self.playing.is_none() && self.play_left_ms == 0 {
            if rms >= SPEECH_UNLOCK_RMS {
                self.user_voice_ms = self.user_voice_ms.saturating_add(dt);
                if self.user_voice_ms >= SPEECH_UNLOCK_MS {
                    self.replied_since_user_spoke = false;
                }
            } else {
                self.user_voice_ms = self.user_voice_ms.saturating_sub(dt);
            }
        } else {
            self.user_voice_ms = 0;
        }
        let (pcm16_16k, rms) = if only_echo {
            (vec![0; pcm16_16k.len()], 0.0)
        } else {
            (pcm16_16k, rms)
        };
        effects.push(LiveEffect::SendClient(LiveClientEvent::AudioFrame {
            pcm16_16k,
            rms,
            duration_ms: dt,
        }));

        effects.extend(self.check_idle_timeout());
        effects
    }

    fn advance_clocks(&mut self, dt: u64) {
        self.elapsed_ms = self.elapsed_ms.saturating_add(dt);
        let connected = !matches!(self.phase, LivePhase::Connecting | LivePhase::Reconnecting);
        if self.metered && connected {
            self.billed_ms = self.billed_ms.saturating_add(dt);
        }
        if self.play_left_ms > 0 {
            self.play_left_ms = self.play_left_ms.saturating_sub(dt);
            self.echo_ms = ECHO_TAIL_MS;
        } else {
            self.echo_ms = self.echo_ms.saturating_sub(dt);
        }
        self.yield_ms = self.yield_ms.saturating_sub(dt);
        if self.reply_over && self.play_left_ms == 0 {
            self.end_reply();
        }
    }

    fn end_reply(&mut self) {
        self.reply_over = false;
        self.heard_during_tail = false;
        self.talk_over_ms = 0;
        if self.phase == LivePhase::Speaking {
            self.phase = LivePhase::Listening;
        }
    }

    fn silence_speaker(&mut self) -> LiveEffect {
        self.play_left_ms = 0;
        self.echo_ms = 0;
        LiveEffect::FlushPlayback
    }

    /// Did the person cut in, and is stopping up to us?
    fn step_barge(&mut self, rms: f32, dt: u64) -> Vec<LiveEffect> {
        // The model never heard our own sentence, so it cannot yield for us.
        if self.playing.is_some() {
            if self.barge.observe_while_speaking(rms, dt) == BargeAction::Interrupt {
                self.barge_count = self.barge_count.saturating_add(1);
                self.playing = None;
                self.phase = LivePhase::Listening;
                return vec![self.silence_speaker()];
            }
            return Vec::new();
        }
        if self.yield_ms > 0 {
            if rms >= AEC_SPEECH_RMS {
                self.yield_ms = self.yield_ms.max(YIELD_AFTER_SPEECH_MS);
            }
            return Vec::new();
        }
        if self.phase != LivePhase::Speaking {
            return Vec::new();
        }
        if !self.model_led_turns || !self.aec_active {
            if self.barge.observe_while_speaking(rms, dt) != BargeAction::Interrupt {
                return Vec::new();
            }
            self.barge_count = self.barge_count.saturating_add(1);
            self.phase = LivePhase::Interrupted;
            self.reply_over = false;
            if self.model_led_turns {
                self.yield_ms = YIELD_MS;
            }
            return vec![
                self.silence_speaker(),
                LiveEffect::SendClient(LiveClientEvent::CancelResponse),
            ];
        }
        // The model hears the person and decides by itself: a cough or an
        // "uh-huh" is no reason to stop. Once it has finished, though, only we
        // can stop what the speaker still holds.
        if self.reply_over {
            if rms >= AEC_SPEECH_RMS {
                self.talk_over_ms += dt;
            } else {
                self.talk_over_ms = self.talk_over_ms.saturating_sub(dt / 2);
            }
            if self.talk_over_ms >= TALKING_OVER_MS {
                self.barge_count = self.barge_count.saturating_add(1);
                self.end_reply();
                return vec![self.silence_speaker()];
            }
        }
        Vec::new()
    }

    /// Process one normalized event from the connected vendor adapter.
    pub fn on_server_event(&mut self, event: LiveServerEvent) -> Vec<LiveEffect> {
        if !self.active {
            return Vec::new();
        }
        // Once the previous reply has finished playing out (`play_left_ms == 0`)
        // and the model has already answered the user's last turn, drop any
        // unsolicited server follow-up chatter ("still waiting, hold on...")
        // until the user actually speaks again — whether a task is open or idle.
        // Note: Gemini duplex does not send `ResponseStarted`, so also catch
        // direct `AudioOut` / `AssistantTranscript` arriving in quiet Listening.
        match &event {
            LiveServerEvent::ResponseStarted
                if self.replied_since_user_spoke && self.play_left_ms == 0 =>
            {
                self.suppressing_reply = true;
                self.reply_had_speech = false;
                return vec![LiveEffect::SendClient(LiveClientEvent::CancelResponse)];
            }
            LiveServerEvent::AudioOut { .. } | LiveServerEvent::AssistantTranscript { .. }
                if self.suppressing_reply
                    || (self.replied_since_user_spoke
                        && self.play_left_ms == 0
                        && self.phase == LivePhase::Listening) =>
            {
                let first = !self.suppressing_reply;
                self.suppressing_reply = true;
                return if first {
                    vec![LiveEffect::SendClient(LiveClientEvent::CancelResponse)]
                } else {
                    Vec::new()
                };
            }
            LiveServerEvent::ResponseDone | LiveServerEvent::ResponseCanceled
                if self.suppressing_reply =>
            {
                self.suppressing_reply = false;
                return Vec::new();
            }
            _ => {}
        }
        let mut effects = Vec::new();
        if matches!(
            event,
            LiveServerEvent::ResponseStarted | LiveServerEvent::AudioOut { .. }
        ) {
            // The model started to talk. Say ours again afterwards.
            if let Some((notice, _)) = self.playing.take() {
                self.notices.push_front(notice);
                effects.push(LiveEffect::FlushPlayback);
            }
        }
        match event {
            LiveServerEvent::SessionReady { .. } => {
                self.phase = LivePhase::Listening;
                self.idle_ms = 0;
                self.suppressing_reply = false;
                self.reply_had_speech = false;
                self.error.clear();
            }
            LiveServerEvent::Reconnecting => {
                self.phase = LivePhase::Reconnecting;
                self.active_tool_call = None;
                self.suppressing_reply = false;
                self.reply_had_speech = false;
                self.handoff.discard();
            }
            LiveServerEvent::ResponseStarted => {
                // The answer to what they just said replaces the old sentence.
                if self.heard_during_tail {
                    effects.push(self.silence_speaker());
                }
                self.reply_over = false;
                self.reply_had_speech = false;
                self.heard_during_tail = false;
                self.talk_over_ms = 0;
                self.yield_ms = 0;
                self.idle_ms = 0;
                self.phase = LivePhase::Speaking;
                self.assistant_transcript.clear();
                self.barge.reset_for_playback();
                if self.direct_handoff {
                    self.handoff.note_model_reply();
                }
            }
            LiveServerEvent::AudioOut { pcm16, sample_rate } => {
                self.idle_ms = 0;
                if self.direct_handoff {
                    self.handoff.note_model_reply();
                }
                if self.yield_ms > 0 {
                    effects.extend(self.take_handoff_if_direct());
                    return effects;
                }
                self.reply_had_speech = true;
                if self.phase != LivePhase::Speaking {
                    self.phase = LivePhase::Speaking;
                    self.barge.reset_for_playback();
                }
                self.reply_over = false;
                self.play_left_ms += pcm_ms(pcm16.len(), sample_rate);
                effects.push(LiveEffect::PlayAudio { pcm16, sample_rate });
            }
            LiveServerEvent::ResponseCanceled => {
                if self.phase == LivePhase::Speaking {
                    self.barge_count = self.barge_count.saturating_add(1);
                }
                self.reply_over = false;
                self.reply_had_speech = false;
                self.phase = LivePhase::Listening;
                effects.push(self.silence_speaker());
            }
            LiveServerEvent::ResponseDone => {
                if self.reply_had_speech {
                    self.replied_since_user_spoke = true;
                    self.reply_had_speech = false;
                }
                if self.phase == LivePhase::Speaking && self.play_left_ms > 0 {
                    self.reply_over = true;
                } else if self.active_tool_call.is_none() {
                    self.phase = LivePhase::Listening;
                }
            }
            LiveServerEvent::ToolCall {
                call_id,
                name,
                arguments,
            } => {
                // Direct voice already hands the sentence over locally.
                if self.direct_handoff {
                    return effects;
                }
                self.idle_ms = 0;
                self.phase = LivePhase::Working;
                self.active_tool_call = Some(call_id.clone());
                effects.push(LiveEffect::RunTool {
                    call_id,
                    name,
                    arguments,
                });
            }
            LiveServerEvent::UserTranscript { text, is_final } => {
                self.idle_ms = 0;
                if !text.trim().is_empty() {
                    self.replied_since_user_spoke = false;
                    self.suppressing_reply = false;
                }
                self.heard_during_tail |= self.reply_over && !text.trim().is_empty();
                if self.direct_handoff {
                    self.handoff
                        .on_transcript(&text, is_final, std::time::Instant::now());
                }
                self.user_transcript = merge_user_transcript(
                    &self.user_transcript,
                    &text,
                    is_final,
                    self.user_utterance_open,
                    cumulative_user_partials(&self.adapter),
                );
                self.user_utterance_open = !is_final && !self.user_transcript.is_empty();
            }
            LiveServerEvent::AssistantTranscript { text, is_final } => {
                self.idle_ms = 0;
                if !text.trim().is_empty() {
                    self.reply_had_speech = true;
                }
                if is_final {
                    if !text.is_empty() {
                        self.assistant_transcript = text;
                    }
                } else {
                    self.assistant_transcript.push_str(&text);
                }
                if self.direct_handoff {
                    self.handoff.note_model_reply();
                }
            }
            LiveServerEvent::Error {
                message,
                recoverable,
            } => {
                self.error = message.clone();
                self.handoff.discard();
                if !recoverable {
                    self.active = false;
                    self.phase = LivePhase::Error;
                    effects.push(LiveEffect::FlushPlayback);
                    effects.push(LiveEffect::CloseSession { reason: message });
                }
            }
        }
        effects.extend(self.take_handoff_if_direct());
        effects
    }

    fn take_handoff_if_direct(&mut self) -> Vec<LiveEffect> {
        if self.direct_handoff {
            self.take_handoff()
        } else {
            Vec::new()
        }
    }

    pub fn on_tool_finished(
        &mut self,
        call_id: String,
        output: String,
        is_error: bool,
    ) -> Vec<LiveEffect> {
        if !self.active {
            return Vec::new();
        }
        if self.active_tool_call.as_deref() == Some(call_id.as_str()) {
            self.active_tool_call = None;
            if self.phase == LivePhase::Working {
                self.phase = LivePhase::Listening;
            }
        }
        if is_local_handoff(&call_id) {
            return Vec::new();
        }
        vec![LiveEffect::SendClient(LiveClientEvent::ToolResult {
            call_id,
            output,
            is_error,
        })]
    }

    /// Forward one change-driven JPEG screen frame to the live voice model while
    /// the session is connected. Ignored before connection, when stopped, or on
    /// empty frames.
    pub fn on_screen_frame(
        &mut self,
        jpeg: Vec<u8>,
        width: u32,
        height: u32,
        frame_id: u64,
    ) -> Vec<LiveEffect> {
        if !self.active
            || jpeg.is_empty()
            || width == 0
            || height == 0
            || matches!(
                self.phase,
                LivePhase::Off | LivePhase::Connecting | LivePhase::Reconnecting | LivePhase::Error
            )
        {
            return Vec::new();
        }
        vec![LiveEffect::SendClient(LiveClientEvent::ScreenFrame {
            jpeg,
            width,
            height,
            frame_id,
        })]
    }

    pub fn stop(&mut self) -> Vec<LiveEffect> {
        if !self.active {
            return Vec::new();
        }
        self.active = false;
        self.phase = LivePhase::Off;
        self.mic_rms = 0.0;
        // Hanging up ends the talk, not the job it started.
        self.active_tool_call = None;
        vec![
            LiveEffect::FlushPlayback,
            LiveEffect::SendClient(LiveClientEvent::Close),
            LiveEffect::CloseSession {
                reason: "user_stopped".into(),
            },
        ]
    }

    /// Advance our own sentence, or start the next one once it is quiet.
    fn step_notices(&mut self, rms: f32, dt: u64) -> Vec<LiveEffect> {
        if let Some((_, left_ms)) = self.playing.as_mut() {
            *left_ms = left_ms.saturating_sub(dt);
            if *left_ms == 0 {
                self.playing = None;
                if self.phase == LivePhase::Speaking {
                    self.phase = LivePhase::Listening;
                }
            }
            self.quiet_ms = 0;
            return Vec::new();
        }
        if rms >= ACTIVITY_RMS || self.phase != LivePhase::Listening {
            self.quiet_ms = 0;
            return Vec::new();
        }
        self.quiet_ms = self.quiet_ms.saturating_add(dt);
        if self.quiet_ms < QUIET_BEFORE_NOTICE_MS {
            return Vec::new();
        }
        let Some(notice) = self.notices.pop_front() else {
            return Vec::new();
        };
        self.quiet_ms = 0;
        self.phase = LivePhase::Speaking;
        self.assistant_transcript = notice.text.clone();
        self.barge.reset_for_playback();
        let play = LiveEffect::PlayAudio {
            pcm16: notice.pcm16.clone(),
            sample_rate: notice.sample_rate,
        };
        let left_ms = notice.duration_ms();
        self.playing = Some((notice, left_ms));
        vec![play]
    }

    fn check_idle_timeout(&mut self) -> Vec<LiveEffect> {
        let limit = if self.task.state.is_open() {
            self.idle_timeout_ms.max(TASK_HOLD_MS)
        } else {
            self.idle_timeout_ms
        };
        if self.idle_ms < limit {
            return Vec::new();
        }
        self.active = false;
        self.ended_idle = true;
        self.phase = LivePhase::Off;
        vec![
            LiveEffect::FlushPlayback,
            LiveEffect::SendClient(LiveClientEvent::Close),
            LiveEffect::CloseSession {
                reason: "idle_timeout".into(),
            },
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_lifecycle_and_barge_in_flushes_playback() {
        let mut session = LiveSession::new(LiveRegion::Domestic, "loopback", true);
        assert_eq!(session.phase(), LivePhase::Connecting);

        session.on_server_event(LiveServerEvent::SessionReady {
            session_id: "s-1".into(),
        });
        assert_eq!(session.phase(), LivePhase::Listening);

        session.on_server_event(LiveServerEvent::ResponseStarted);
        assert_eq!(session.phase(), LivePhase::Speaking);

        // Warmup (260 ms) + speech (240 ms) triggers barge-in.
        let mut flushed = false;
        let mut cancelled = false;
        for _ in 0..30 {
            let effects = session.on_audio_frame(vec![0u8; 640], 0.08, 20);
            for eff in effects {
                match eff {
                    LiveEffect::FlushPlayback => flushed = true,
                    LiveEffect::SendClient(LiveClientEvent::CancelResponse) => cancelled = true,
                    _ => {}
                }
            }
            if flushed {
                break;
            }
        }
        assert!(flushed, "barge-in must flush speaker playback immediately");
        assert!(cancelled, "barge-in must notify adapter to cancel response");
        assert_eq!(session.phase(), LivePhase::Interrupted);
        assert_eq!(session.snapshot().barge_count, 1);
    }

    #[test]
    fn model_led_session_never_cuts_playback_locally() {
        let mut session =
            LiveSession::new(LiveRegion::Overseas, "gemini", true).with_model_led_turns(true);
        session.on_server_event(LiveServerEvent::AudioOut {
            pcm16: vec![0; 4],
            sample_rate: 24_000,
        });
        for _ in 0..100 {
            for effect in session.on_audio_frame(vec![0; 640], 0.1, 20) {
                assert!(matches!(
                    effect,
                    LiveEffect::SendClient(LiveClientEvent::AudioFrame { .. })
                ));
            }
        }
        assert_eq!(session.phase(), LivePhase::Speaking);
    }

    fn listening(region: LiveRegion) -> LiveSession {
        let mut session = LiveSession::new(region, "test", true).with_idle_timeout_secs(10);
        session.on_server_event(LiveServerEvent::SessionReady {
            session_id: "s".into(),
        });
        session
    }

    fn frames(session: &mut LiveSession, ms: u64, rms: f32) -> Vec<LiveEffect> {
        (0..ms / 20)
            .flat_map(|_| session.on_audio_frame(vec![0; 640], rms, 20))
            .filter(|effect| {
                !matches!(
                    effect,
                    LiveEffect::SendClient(LiveClientEvent::AudioFrame { .. })
                )
            })
            .collect()
    }

    #[test]
    fn a_running_job_keeps_the_call_open_and_its_end_lets_it_close() {
        let mut session = listening(LiveRegion::Domestic);
        session.set_task(LiveTask {
            state: crate::types::LiveTaskState::Running,
            text: "整理发票".into(),
        });
        frames(&mut session, 60_000, 0.001);
        assert!(session.is_active());
        frames(&mut session, TASK_HOLD_MS, 0.001);
        assert!(!session.is_active(), "it must not stay open forever");

        let mut session = listening(LiveRegion::Domestic);
        session.set_task(LiveTask {
            state: crate::types::LiveTaskState::Done,
            text: "整理发票".into(),
        });
        frames(&mut session, 10_100, 0.001);
        assert!(!session.is_active());
    }

    #[test]
    fn our_own_sentence_waits_until_nobody_talks() {
        let mut session = listening(LiveRegion::Overseas).with_model_led_turns(true);
        session.queue_notice(vec![0; 48_000], 24_000);
        assert!(frames(&mut session, 3_000, 0.1).is_empty(), "talking");
        assert!(frames(&mut session, 300, 0.001).is_empty(), "too soon");
        let played = frames(&mut session, 300, 0.001);
        assert!(matches!(&played[..], [LiveEffect::PlayAudio { .. }]));
        assert_eq!(session.phase(), LivePhase::Speaking);
        frames(&mut session, 1_100, 0.001);
        assert_eq!(session.phase(), LivePhase::Listening);
    }

    #[test]
    fn a_spoken_result_is_also_shown_as_the_reply() {
        let mut session = listening(LiveRegion::Overseas).with_model_led_turns(true);
        session.queue_spoken_notice(vec![0; 48_000], 24_000, "做好了。计算器已打开。".into());
        let played = frames(&mut session, 2_200, 0.001);
        assert!(matches!(&played[..], [LiveEffect::PlayAudio { .. }]));
        assert_eq!(
            session.snapshot().assistant_transcript,
            "做好了。计算器已打开。"
        );
    }

    #[test]
    fn talking_over_our_own_sentence_stops_it_without_cancelling_the_model() {
        let mut session = listening(LiveRegion::Overseas).with_model_led_turns(true);
        session.queue_notice(vec![0; 48_000 * 5], 24_000);
        frames(&mut session, 1_600, 0.001);
        assert_eq!(session.phase(), LivePhase::Speaking);
        let effects = frames(&mut session, 800, 0.1);
        assert!(matches!(&effects[..], [LiveEffect::FlushPlayback]));
        assert_eq!(session.phase(), LivePhase::Listening);
    }

    #[test]
    fn a_model_reply_goes_first_and_our_sentence_is_said_again() {
        let mut session = listening(LiveRegion::Domestic);
        session.queue_notice(vec![0; 48_000], 24_000);
        frames(&mut session, 600, 0.001);
        let effects = session.on_server_event(LiveServerEvent::ResponseStarted);
        assert!(matches!(&effects[..], [LiveEffect::FlushPlayback]));
        session.on_server_event(LiveServerEvent::ResponseDone);
        let again = frames(&mut session, 600, 0.001);
        assert!(matches!(&again[..], [LiveEffect::PlayAudio { .. }]));
    }

    fn reply(session: &mut LiveSession, ms: usize) {
        session.on_server_event(LiveServerEvent::ResponseStarted);
        session.on_server_event(LiveServerEvent::AudioOut {
            pcm16: vec![0; ms * 48],
            sample_rate: 24_000,
        });
    }

    fn sent_rms(effects: &[LiveEffect]) -> f32 {
        effects
            .iter()
            .find_map(|effect| match effect {
                LiveEffect::SendClient(LiveClientEvent::AudioFrame { rms, .. }) => Some(*rms),
                _ => None,
            })
            .expect("a frame always goes out")
    }

    #[test]
    fn a_cough_never_stops_a_reply_the_server_is_still_giving() {
        let mut session = listening(LiveRegion::Domestic).with_model_led_turns(true);
        reply(&mut session, 5_000);
        assert!(frames(&mut session, 1_500, 0.2).is_empty());
        assert_eq!(session.phase(), LivePhase::Speaking);

        let effects = session.on_server_event(LiveServerEvent::ResponseCanceled);
        assert!(matches!(&effects[..], [LiveEffect::FlushPlayback]));
        assert_eq!(session.phase(), LivePhase::Listening);
        assert_eq!(session.snapshot().barge_count, 1);
    }

    #[test]
    fn the_tail_of_a_finished_reply_plays_on_unless_someone_really_talks() {
        let mut session = listening(LiveRegion::Domestic).with_model_led_turns(true);
        reply(&mut session, 5_000);
        session.on_server_event(LiveServerEvent::ResponseDone);
        assert!(frames(&mut session, 400, 0.2).is_empty(), "an uh-huh");
        assert!(frames(&mut session, 1_000, 0.001).is_empty());
        assert_eq!(session.phase(), LivePhase::Speaking, "still audible");
        let effects = frames(&mut session, 800, 0.2);
        assert!(matches!(&effects[..], [LiveEffect::FlushPlayback]));
        assert_eq!(session.phase(), LivePhase::Listening);

        reply(&mut session, 1_000);
        session.on_server_event(LiveServerEvent::ResponseDone);
        frames(&mut session, 1_100, 0.001);
        assert_eq!(session.phase(), LivePhase::Listening, "played to the end");
    }

    #[test]
    fn a_new_answer_replaces_the_old_tail_only_after_the_person_spoke() {
        let mut session = listening(LiveRegion::Domestic).with_model_led_turns(true);
        reply(&mut session, 3_000);
        session.on_server_event(LiveServerEvent::ResponseDone);
        let effects = session.on_server_event(LiveServerEvent::ResponseStarted);
        assert!(effects.is_empty(), "a second sentence waits for the first");

        session.on_server_event(LiveServerEvent::ResponseDone);
        session.on_server_event(LiveServerEvent::UserTranscript {
            text: "停".into(),
            is_final: true,
        });
        let effects = session.on_server_event(LiveServerEvent::ResponseStarted);
        assert!(matches!(&effects[..], [LiveEffect::FlushPlayback]));
    }

    #[test]
    fn without_echo_cancellation_the_model_never_hears_itself() {
        let mut session = LiveSession::new(LiveRegion::Domestic, "test", false)
            .with_model_led_turns(true)
            .with_metered(true);
        session.on_server_event(LiveServerEvent::SessionReady {
            session_id: "s".into(),
        });
        assert_eq!(
            sent_rms(&session.on_audio_frame(vec![1; 640], 0.1, 20)),
            0.1
        );
        reply(&mut session, 8_000);
        for _ in 0..40 {
            assert_eq!(
                sent_rms(&session.on_audio_frame(vec![1; 640], 0.02, 20)),
                0.0
            );
        }
        let effects = frames(&mut session, 1_000, 0.2);
        assert!(matches!(
            &effects[..],
            [
                LiveEffect::FlushPlayback,
                LiveEffect::SendClient(LiveClientEvent::CancelResponse)
            ]
        ));
        // Now the person is heard, and late audio of the old reply is not.
        assert_eq!(
            sent_rms(&session.on_audio_frame(vec![1; 640], 0.1, 20)),
            0.1
        );
        let late = session.on_server_event(LiveServerEvent::AudioOut {
            pcm16: vec![0; 480],
            sample_rate: 24_000,
        });
        assert!(late.is_empty());
    }

    #[test]
    fn half_an_hour_with_drops_stays_open_and_bills_only_connected_time() {
        let mut session = listening(LiveRegion::Domestic)
            .with_model_led_turns(true)
            .with_metered(true);
        for _ in 0..30 {
            frames(&mut session, 5_000, 0.1);
            reply(&mut session, 40_000);
            session.on_server_event(LiveServerEvent::ResponseDone);
            frames(&mut session, 45_000, 0.001);
            session.on_server_event(LiveServerEvent::Reconnecting);
            assert_eq!(session.phase(), LivePhase::Reconnecting);
            frames(&mut session, 10_000, 0.001);
            session.on_server_event(LiveServerEvent::SessionReady {
                session_id: "s".into(),
            });
            assert_eq!(session.phase(), LivePhase::Listening);
        }
        let snap = session.snapshot();
        assert!(snap.active);
        assert_eq!(snap.elapsed_secs, 1_800);
        assert_eq!(snap.billed_secs, 1_500);
        assert_eq!(snap.barge_count, 0);
        frames(&mut session, 10_100, 0.001);
        assert!(session.snapshot().ended_idle);
    }

    #[test]
    fn a_reply_that_never_ends_does_not_keep_the_call_open() {
        let mut session = listening(LiveRegion::Domestic).with_model_led_turns(true);
        reply(&mut session, 1_000);
        frames(&mut session, 12_000, 0.001);
        assert!(!session.is_active());
    }

    #[test]
    fn idle_timeout_closes_session_automatically() {
        let mut session =
            LiveSession::new(LiveRegion::Overseas, "loopback", true).with_idle_timeout_secs(10);
        session.on_server_event(LiveServerEvent::SessionReady {
            session_id: "s-2".into(),
        });

        let mut closed = false;
        for _ in 0..505 {
            for eff in session.on_audio_frame(vec![0u8; 640], 0.001, 20) {
                if matches!(eff, LiveEffect::CloseSession { ref reason } if reason == "idle_timeout")
                {
                    closed = true;
                }
            }
            if closed {
                break;
            }
        }
        assert!(closed);
        assert!(!session.is_active());
        assert_eq!(session.phase(), LivePhase::Off);
    }

    #[test]
    fn suppresses_unsolicited_waiting_chatter_until_user_speaks() {
        let mut session = LiveSession::new(LiveRegion::Domestic, "doubao", true);
        session.on_server_event(LiveServerEvent::SessionReady {
            session_id: "s-3".into(),
        });
        session.on_server_event(LiveServerEvent::UserTranscript {
            text: "帮我关掉计算器".into(),
            is_final: true,
        });
        session.set_task(LiveTask {
            state: crate::types::LiveTaskState::Running,
            text: "帮我关掉计算器".into(),
        });

        // First acknowledgement plays normally.
        session.on_server_event(LiveServerEvent::ResponseStarted);
        let ack_audio = session.on_server_event(LiveServerEvent::AudioOut {
            pcm16: vec![1u8; 960],
            sample_rate: 24_000,
        });
        assert!(ack_audio
            .iter()
            .any(|eff| matches!(eff, LiveEffect::PlayAudio { .. })));
        session.on_server_event(LiveServerEvent::AssistantTranscript {
            text: "好的，这就帮你关掉。".into(),
            is_final: true,
        });
        session.on_server_event(LiveServerEvent::ResponseDone);
        frames(&mut session, 200, 0.001);
        assert_eq!(session.phase(), LivePhase::Listening);

        // Unsolicited follow-up chatter during silence is suppressed and cancelled.
        let started = session.on_server_event(LiveServerEvent::ResponseStarted);
        assert!(started
            .iter()
            .any(|eff| matches!(eff, LiveEffect::SendClient(LiveClientEvent::CancelResponse))));
        let chatter_audio = session.on_server_event(LiveServerEvent::AudioOut {
            pcm16: vec![1u8; 960],
            sample_rate: 24_000,
        });
        assert!(chatter_audio.is_empty());
        session.on_server_event(LiveServerEvent::AssistantTranscript {
            text: "还在处理中，请稍等一下哈。".into(),
            is_final: true,
        });
        session.on_server_event(LiveServerEvent::ResponseDone);
        assert_eq!(
            session.snapshot().assistant_transcript,
            "好的，这就帮你关掉。"
        );
        assert_eq!(session.phase(), LivePhase::Listening);

        // Once the user speaks again, the model can reply normally.
        session.on_server_event(LiveServerEvent::UserTranscript {
            text: "好了吗？".into(),
            is_final: true,
        });
        let reply_started = session.on_server_event(LiveServerEvent::ResponseStarted);
        assert!(reply_started
            .iter()
            .all(|eff| !matches!(eff, LiveEffect::SendClient(LiveClientEvent::CancelResponse))));
        let reply_audio = session.on_server_event(LiveServerEvent::AudioOut {
            pcm16: vec![1u8; 960],
            sample_rate: 24_000,
        });
        assert!(reply_audio
            .iter()
            .any(|eff| matches!(eff, LiveEffect::PlayAudio { .. })));
    }

    #[test]
    fn speak_via_model_unlocks_idle_guard_for_task_announcement() {
        let mut session = LiveSession::new(LiveRegion::Domestic, "doubao-live-agent", true)
            .with_model_led_turns(true);
        session.on_server_event(LiveServerEvent::SessionReady {
            session_id: "s".into(),
        });
        session.on_server_event(LiveServerEvent::ResponseStarted);
        session.on_server_event(LiveServerEvent::AudioOut {
            pcm16: vec![1u8; 960],
            sample_rate: 24_000,
        });
        session.on_server_event(LiveServerEvent::ResponseDone);

        // Model already replied once; now a background task finishes and asks
        // the live model to announce the result in its own voice.
        let effects = session.speak_via_model("已经关好了。".into());
        assert!(effects.iter().any(|eff| matches!(
            eff,
            LiveEffect::SendClient(LiveClientEvent::SpeakText { text }) if text == "已经关好了。"
        )));
        let started = session.on_server_event(LiveServerEvent::ResponseStarted);
        assert!(started
            .iter()
            .all(|eff| !matches!(eff, LiveEffect::SendClient(LiveClientEvent::CancelResponse))));
        let audio = session.on_server_event(LiveServerEvent::AudioOut {
            pcm16: vec![2u8; 960],
            sample_rate: 24_000,
        });
        assert!(audio
            .iter()
            .any(|eff| matches!(eff, LiveEffect::PlayAudio { .. })));
    }

    #[test]
    fn cumulative_partials_replace_the_line_and_the_next_sentence_starts_fresh() {
        let mut session = LiveSession::new(LiveRegion::Official, "teamups-live", true);
        session.on_server_event(LiveServerEvent::SessionReady {
            session_id: "s".into(),
        });
        for partial in ["你", "你好", "你好，打开", "你好，打开计算器"] {
            session.on_server_event(LiveServerEvent::UserTranscript {
                text: partial.into(),
                is_final: false,
            });
        }
        assert_eq!(session.snapshot().user_transcript, "你好，打开计算器");
        session.on_server_event(LiveServerEvent::UserTranscript {
            text: "你好，打开计算器。".into(),
            is_final: true,
        });
        session.on_server_event(LiveServerEvent::UserTranscript {
            text: "确认".into(),
            is_final: false,
        });
        assert_eq!(session.snapshot().user_transcript, "确认");
    }

    #[test]
    fn gemini_partials_still_append_within_one_sentence() {
        let mut session = LiveSession::new(LiveRegion::Overseas, "gemini-live-agent", true);
        session.on_server_event(LiveServerEvent::SessionReady {
            session_id: "s".into(),
        });
        session.on_server_event(LiveServerEvent::UserTranscript {
            text: "打开".into(),
            is_final: false,
        });
        session.on_server_event(LiveServerEvent::UserTranscript {
            text: "一下".into(),
            is_final: false,
        });
        assert_eq!(session.snapshot().user_transcript, "打开一下");
        session.on_server_event(LiveServerEvent::UserTranscript {
            text: "打开一下计算器".into(),
            is_final: true,
        });
        session.on_server_event(LiveServerEvent::UserTranscript {
            text: "确认".into(),
            is_final: true,
        });
        assert_eq!(session.snapshot().user_transcript, "确认");
    }

    #[test]
    fn direct_handoff_passes_the_finished_sentence_to_the_desktop_agent() {
        let mut session = LiveSession::new(LiveRegion::Official, "teamups-live", true)
            .with_model_led_turns(true)
            .with_direct_handoff(true);
        session.on_server_event(LiveServerEvent::SessionReady {
            session_id: "s".into(),
        });
        session.on_server_event(LiveServerEvent::UserTranscript {
            text: "帮忙打开一下计算器".into(),
            is_final: true,
        });
        let started = session.on_server_event(LiveServerEvent::ResponseStarted);
        let effects = if started
            .iter()
            .any(|effect| matches!(effect, LiveEffect::RunTool { .. }))
        {
            started
        } else {
            session.poll_direct_handoff()
        };
        let handoff = effects.iter().find_map(|effect| match effect {
            LiveEffect::RunTool {
                call_id,
                name,
                arguments,
            } => Some((call_id.clone(), name.clone(), arguments.clone())),
            _ => None,
        });
        let (call_id, name, arguments) = handoff.expect("finished sentence is handed off");
        assert_eq!(name, "speak_task");
        assert_eq!(crate::tasks::request_text(&arguments), "帮忙打开一下计算器");
        assert!(session
            .on_tool_finished(call_id, r#"{"status":"started"}"#.into(), false)
            .is_empty());
        let late = session.on_server_event(LiveServerEvent::ToolCall {
            call_id: "vendor".into(),
            name: "start_task".into(),
            arguments: serde_json::json!({"request": "重复"}),
        });
        assert!(late
            .iter()
            .all(|effect| !matches!(effect, LiveEffect::RunTool { .. })));
    }

    #[test]
    fn screen_frame_sends_only_when_connected_and_non_empty() {
        let mut session = LiveSession::new(LiveRegion::default(), "doubao-live-agent", true);
        // Connecting phase must not emit screen frames.
        assert!(session
            .on_screen_frame(vec![0xff, 0xd8], 640, 360, 1)
            .is_empty());

        session.on_server_event(LiveServerEvent::SessionReady {
            session_id: "s1".into(),
        });
        assert!(session.on_screen_frame(Vec::new(), 640, 360, 2).is_empty());
        assert!(session
            .on_screen_frame(vec![0xff, 0xd8], 0, 360, 3)
            .is_empty());

        let effects = session.on_screen_frame(vec![0xff, 0xd8], 640, 360, 4);
        assert_eq!(effects.len(), 1);
        assert!(matches!(
            &effects[0],
            LiveEffect::SendClient(LiveClientEvent::ScreenFrame {
                width: 640,
                height: 360,
                frame_id: 4,
                ..
            })
        ));

        session.stop();
        assert!(session
            .on_screen_frame(vec![0xff, 0xd8], 640, 360, 5)
            .is_empty());
    }
}
