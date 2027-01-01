//! Universal mid-turn steer capability and structured receipt protocol.
//!
//! Each [`AskBackend`](super::backend::AskBackend) declares its [`SteerCapability`],
//! and [`PromptSessionControl::steer_turn`](super::PromptSessionControl::steer_turn)
//! returns a structured [`SteerReceipt`] (`accepted` | `queued` | `unsupported`)
//! so callers never guess whether a steer message landed or silently drop it.

use std::collections::HashMap;
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// How a runtime handles mid-turn steering while a turn is still running.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SteerCapability {
    /// Injects mid-turn via a native protocol RPC (e.g. Codex `turn/steer`).
    NativeInTurn,
    /// Drains user notes at the next tool/step boundary in-process (e.g. Doctor).
    NextToolBoundary,
    /// Cannot steer a running turn; callers must queue or stop-and-reask.
    Unsupported,
}

/// Outcome of a single mid-turn steer attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SteerStatus {
    /// The running turn accepted the steer text; caller may dequeue it.
    Accepted,
    /// The turn can steer but is not yet ready (e.g. waiting for turn start or ack);
    /// caller should retain the item in its queue rather than dropping it.
    Queued,
    /// This turn/runtime cannot accept mid-turn steer (or turn already ended / mismatched).
    Unsupported,
}

/// Structured receipt returned by steer endpoints so clients can act deterministically.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteerReceipt {
    pub status: SteerStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl SteerReceipt {
    pub fn accepted(turn_id: Option<String>) -> Self {
        Self {
            status: SteerStatus::Accepted,
            turn_id,
            reason: None,
        }
    }

    pub fn queued(turn_id: Option<String>, reason: impl Into<String>) -> Self {
        Self {
            status: SteerStatus::Queued,
            turn_id,
            reason: Some(reason.into()),
        }
    }

    pub fn unsupported(turn_id: Option<String>, reason: impl Into<String>) -> Self {
        Self {
            status: SteerStatus::Unsupported,
            turn_id,
            reason: Some(reason.into()),
        }
    }

    pub fn with_turn_id(mut self, turn_id: Option<String>) -> Self {
        if turn_id.is_some() {
            self.turn_id = turn_id;
        }
        self
    }
}

/// How long `steer_turn` waits for Codex app-server to acknowledge `turn/steer`.
pub(crate) const CODEX_STEER_ACK_TIMEOUT: Duration = Duration::from_secs(3);

/// Pending Codex `turn/steer` RPC awaiting a JSON-RPC response on stdout.
pub(crate) struct PendingCodexSteer {
    pub rpc_id: u64,
    pub thread_id: String,
    pub expected_turn_id: String,
    pub rx: mpsc::Receiver<Result<String, String>>,
}

/// Per-session steer channel state owned by `PromptSessionControl`.
#[derive(Default)]
pub(crate) enum SteerState {
    #[default]
    Closed,
    /// Built-in Doctor agent: notes are drained at tool/step boundaries.
    Doctor { notes: Vec<String> },
    /// Codex app-server: native `turn/steer` once `turn/started` supplies `turn_id`.
    Codex {
        thread_id: Option<String>,
        active_turn_id: Option<String>,
        pending_rpcs: HashMap<u64, SyncSender<Result<String, String>>>,
    },
}

pub(crate) enum SteerAttempt {
    Immediate(SteerReceipt),
    CodexRpc(PendingCodexSteer),
}

impl SteerState {
    pub(crate) fn open_doctor(&mut self) {
        if !matches!(self, Self::Doctor { .. }) {
            *self = Self::Doctor { notes: Vec::new() };
        }
    }

    pub(crate) fn close_doctor(&mut self) {
        if matches!(self, Self::Doctor { .. }) {
            *self = Self::Closed;
        }
    }

    pub(crate) fn has_doctor_notes(&self) -> bool {
        matches!(self, Self::Doctor { notes } if !notes.is_empty())
    }

    pub(crate) fn take_doctor_notes(&mut self) -> Vec<String> {
        match self {
            Self::Doctor { notes } => std::mem::take(notes),
            _ => Vec::new(),
        }
    }

    pub(crate) fn take_doctor_notes_or_close(&mut self) -> Vec<String> {
        match self {
            Self::Doctor { notes } => {
                let waiting = std::mem::take(notes);
                if waiting.is_empty() {
                    *self = Self::Closed;
                }
                waiting
            }
            _ => Vec::new(),
        }
    }

    pub(crate) fn open_codex(&mut self) {
        self.fail_pending_codex("turn_reset");
        *self = Self::Codex {
            thread_id: None,
            active_turn_id: None,
            pending_rpcs: HashMap::new(),
        };
    }

    pub(crate) fn set_codex_active_turn(&mut self, thread_id: String, turn_id: String) {
        match self {
            Self::Codex {
                thread_id: slot_thread,
                active_turn_id: slot_turn,
                ..
            } => {
                *slot_thread = Some(thread_id);
                *slot_turn = Some(turn_id);
            }
            _ => {
                *self = Self::Codex {
                    thread_id: Some(thread_id),
                    active_turn_id: Some(turn_id),
                    pending_rpcs: HashMap::new(),
                };
            }
        }
    }

    pub(crate) fn resolve_codex_rpc(
        &mut self,
        rpc_id: u64,
        result: Result<String, String>,
    ) -> bool {
        let Self::Codex { pending_rpcs, .. } = self else {
            return false;
        };
        let Some(tx) = pending_rpcs.remove(&rpc_id) else {
            return false;
        };
        let _ = tx.send(result);
        true
    }

    pub(crate) fn forget_codex_rpc(&mut self, rpc_id: u64) {
        if let Self::Codex { pending_rpcs, .. } = self {
            pending_rpcs.remove(&rpc_id);
        }
    }

    pub(crate) fn close_codex(&mut self, reason: &str) {
        if matches!(self, Self::Codex { .. }) {
            self.fail_pending_codex(reason);
            *self = Self::Closed;
        }
    }

    pub(crate) fn close_all(&mut self) {
        self.fail_pending_codex("session_closed");
        *self = Self::Closed;
    }

    fn fail_pending_codex(&mut self, reason: &str) {
        if let Self::Codex { pending_rpcs, .. } = self {
            for (_, tx) in pending_rpcs.drain() {
                let _ = tx.send(Err(reason.to_string()));
            }
        }
    }

    pub(crate) fn begin_steer(
        &mut self,
        text: &str,
        next_rpc_id: impl FnOnce() -> u64,
    ) -> SteerAttempt {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return SteerAttempt::Immediate(SteerReceipt::unsupported(None, "empty_text"));
        }
        match self {
            Self::Closed => {
                SteerAttempt::Immediate(SteerReceipt::unsupported(None, "steer_channel_closed"))
            }
            Self::Doctor { notes } => {
                notes.push(trimmed.to_string());
                SteerAttempt::Immediate(SteerReceipt::accepted(None))
            }
            Self::Codex {
                thread_id,
                active_turn_id,
                pending_rpcs,
            } => {
                let (Some(tid), Some(turn)) = (thread_id.clone(), active_turn_id.clone()) else {
                    return SteerAttempt::Immediate(SteerReceipt::queued(
                        None,
                        "waiting_for_turn_start",
                    ));
                };
                let rpc_id = next_rpc_id();
                let (tx, rx) = mpsc::sync_channel(1);
                pending_rpcs.insert(rpc_id, tx);
                SteerAttempt::CodexRpc(PendingCodexSteer {
                    rpc_id,
                    thread_id: tid,
                    expected_turn_id: turn,
                    rx,
                })
            }
        }
    }
}

pub(crate) fn await_codex_steer_ack(
    rx: mpsc::Receiver<Result<String, String>>,
    timeout: Duration,
) -> SteerReceipt {
    match rx.recv_timeout(timeout) {
        Ok(Ok(turn_id)) => SteerReceipt::accepted(if turn_id.is_empty() {
            None
        } else {
            Some(turn_id)
        }),
        Ok(Err(reason)) => SteerReceipt::unsupported(None, reason),
        Err(RecvTimeoutError::Timeout) => SteerReceipt::queued(None, "waiting_for_codex_ack"),
        Err(RecvTimeoutError::Disconnected) => {
            SteerReceipt::unsupported(None, "steer_channel_closed")
        }
    }
}

impl super::PromptSessionControl {
    /// Steer the running turn and return a structured receipt.
    pub fn steer_turn(&self, text: &str) -> SteerReceipt {
        let attempt = match self.steer.lock() {
            Ok(mut guard) => guard.begin_steer(text, super::codex_app_server::next_rpc_id),
            Err(_) => return SteerReceipt::unsupported(None, "steer_lock_poisoned"),
        };
        match attempt {
            SteerAttempt::Immediate(receipt) => receipt,
            SteerAttempt::CodexRpc(pending) => {
                let req = super::codex_app_server::steer::turn_steer_request(
                    pending.rpc_id,
                    &pending.thread_id,
                    &pending.expected_turn_id,
                    text.trim(),
                );
                if self.write_line(&req.to_string()).is_err() {
                    if let Ok(mut guard) = self.steer.lock() {
                        guard.forget_codex_rpc(pending.rpc_id);
                    }
                    return SteerReceipt::unsupported(None, "codex_stdin_closed");
                }
                await_codex_steer_ack(pending.rx, CODEX_STEER_ACK_TIMEOUT)
            }
        }
    }

    /// Legacy boolean wrapper over [`Self::steer_turn`].
    pub fn add_note(&self, text: &str) -> bool {
        self.steer_turn(text).status == SteerStatus::Accepted
    }

    pub(crate) fn open_notes(&self) {
        if let Ok(mut g) = self.steer.lock() {
            g.open_doctor();
        }
    }

    pub(crate) fn close_notes(&self) {
        if let Ok(mut g) = self.steer.lock() {
            g.close_doctor();
        }
    }

    pub(crate) fn has_notes(&self) -> bool {
        self.steer.lock().is_ok_and(|g| g.has_doctor_notes())
    }

    pub(crate) fn take_notes(&self) -> Vec<String> {
        self.steer
            .lock()
            .map(|mut g| g.take_doctor_notes())
            .unwrap_or_default()
    }

    pub(crate) fn take_notes_or_close(&self) -> Vec<String> {
        self.steer
            .lock()
            .map(|mut g| g.take_doctor_notes_or_close())
            .unwrap_or_default()
    }

    pub(crate) fn open_codex_steer(&self) {
        if let Ok(mut g) = self.steer.lock() {
            g.open_codex();
        }
    }

    pub(crate) fn set_codex_active_turn(&self, thread_id: String, turn_id: String) {
        if let Ok(mut g) = self.steer.lock() {
            g.set_codex_active_turn(thread_id, turn_id);
        }
    }

    pub(crate) fn resolve_codex_steer_rpc(
        &self,
        rpc_id: u64,
        result: Result<String, String>,
    ) -> bool {
        self.steer
            .lock()
            .is_ok_and(|mut g| g.resolve_codex_rpc(rpc_id, result))
    }

    pub(crate) fn close_codex_steer(&self, reason: &str) {
        if let Ok(mut g) = self.steer.lock() {
            g.close_codex(reason);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steer_receipt_serializes_snake_case_and_omits_empty_fields() {
        let accepted = serde_json::to_value(SteerReceipt::accepted(Some("t-1".into()))).unwrap();
        assert_eq!(
            accepted,
            serde_json::json!({ "status": "accepted", "turn_id": "t-1" })
        );

        let queued =
            serde_json::to_value(SteerReceipt::queued(None, "waiting_for_turn_start")).unwrap();
        assert_eq!(
            queued,
            serde_json::json!({ "status": "queued", "reason": "waiting_for_turn_start" })
        );

        let unsupported = serde_json::to_value(SteerReceipt::unsupported(
            Some("t-2".into()),
            "turn_id_mismatch",
        ))
        .unwrap();
        assert_eq!(
            unsupported,
            serde_json::json!({
                "status": "unsupported",
                "turn_id": "t-2",
                "reason": "turn_id_mismatch"
            })
        );
    }

    #[test]
    fn codex_steer_queues_before_turn_started_and_resolves_when_active() {
        let mut state = SteerState::default();
        state.open_codex();
        match state.begin_steer("change direction", || 10) {
            SteerAttempt::Immediate(receipt) => {
                assert_eq!(receipt.status, SteerStatus::Queued);
                assert_eq!(receipt.reason.as_deref(), Some("waiting_for_turn_start"));
            }
            SteerAttempt::CodexRpc(_) => panic!("expected queued before turn/started"),
        }

        state.set_codex_active_turn("thr_1".into(), "turn_1".into());
        let pending = match state.begin_steer("change direction", || 42) {
            SteerAttempt::CodexRpc(pending) => pending,
            SteerAttempt::Immediate(other) => panic!("expected rpc, got {other:?}"),
        };
        assert_eq!(pending.rpc_id, 42);
        assert_eq!(pending.thread_id, "thr_1");
        assert_eq!(pending.expected_turn_id, "turn_1");
        assert!(state.resolve_codex_rpc(42, Ok("turn_1".into())));

        let receipt = await_codex_steer_ack(pending.rx, Duration::from_millis(50));
        assert_eq!(receipt.status, SteerStatus::Accepted);
        assert_eq!(receipt.turn_id.as_deref(), Some("turn_1"));
    }

    #[test]
    fn closing_codex_wakes_pending_steer_as_unsupported() {
        let mut state = SteerState::default();
        state.open_codex();
        state.set_codex_active_turn("thr_1".into(), "turn_1".into());
        let pending = match state.begin_steer("late note", || 99) {
            SteerAttempt::CodexRpc(pending) => pending,
            SteerAttempt::Immediate(_) => panic!("expected pending rpc"),
        };
        state.close_codex("turn_completed");
        let receipt = await_codex_steer_ack(pending.rx, Duration::from_millis(50));
        assert_eq!(receipt.status, SteerStatus::Unsupported);
        assert_eq!(receipt.reason.as_deref(), Some("turn_completed"));
    }

    #[test]
    fn ask_steer_capability_matches_declared_backends() {
        use crate::prompt_session::{ask_steer_capability, PromptSessionControl};
        assert_eq!(ask_steer_capability("codex"), SteerCapability::NativeInTurn);
        assert_eq!(
            ask_steer_capability(agent_doctor_kernel::OFFICIAL_AGENT_RUNTIME_ID),
            SteerCapability::NextToolBoundary
        );
        assert_eq!(
            ask_steer_capability("claude-code"),
            SteerCapability::Unsupported
        );
        assert_eq!(ask_steer_capability("acp"), SteerCapability::Unsupported);
        assert_eq!(
            ask_steer_capability("unknown-runtime"),
            SteerCapability::Unsupported
        );

        let control = PromptSessionControl::new();
        assert_eq!(control.steer_turn("hi").status, SteerStatus::Unsupported);
        control.open_notes();
        let receipt = control.steer_turn("  switch to tests  ");
        assert_eq!(receipt.status, SteerStatus::Accepted);
        assert_eq!(control.take_notes(), vec!["switch to tests".to_string()]);
        control.close_notes();
        assert_eq!(control.steer_turn("late").status, SteerStatus::Unsupported);
    }
}
