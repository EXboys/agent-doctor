//! Shared direct-to-agent handoff for every live adapter.
//!
//! The voice model only acknowledges. Once the person finishes a sentence, the
//! session itself passes those words to the desktop agent as `speak_task`.

use std::time::{Duration, Instant};

use serde_json::json;
use uuid::Uuid;

use crate::types::LiveServerEvent;

/// Collects one finished user sentence and turns it into a local tool call.
#[derive(Default)]
pub struct DirectHandoff {
    speaking: bool,
    pending: String,
    stopped: Option<Instant>,
    model_replied: bool,
    muted: bool,
}

impl DirectHandoff {
    pub fn on_transcript(&mut self, text: &str, is_final: bool, now: Instant) {
        if self.muted {
            return;
        }
        let piece = crate::tasks::tidy_spoken_request(text);
        if is_final {
            self.speaking = false;
            if !piece.is_empty() {
                // A final transcript is the finished sentence, not another fragment.
                self.pending = piece;
                self.stopped = Some(now);
            }
        } else if !piece.is_empty() {
            self.speaking = true;
            self.stopped = None;
            self.model_replied = false;
        }
    }

    pub fn note_model_reply(&mut self) {
        if !self.speaking && !self.pending.is_empty() {
            self.model_replied = true;
        }
    }

    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
        if muted {
            self.discard();
        }
    }

    pub fn discard(&mut self) {
        self.speaking = false;
        self.pending.clear();
        self.stopped = None;
        self.model_replied = false;
    }

    pub fn take_request(&mut self, now: Instant) -> Option<LiveServerEvent> {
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
            call_id: format!("local-{}", Uuid::new_v4()),
            name: crate::tasks::TOOL_SPEAK.into(),
            arguments: json!({ "request": request }),
        })
    }
}

pub fn is_local_handoff(call_id: &str) -> bool {
    call_id.starts_with("local-")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finished_sentence_hands_off_after_the_model_replies() {
        let now = Instant::now();
        let mut turns = DirectHandoff::default();
        turns.on_transcript("帮忙 打开 一下", false, now);
        turns.on_transcript("帮忙打开一下计算器", true, now);
        assert!(turns.take_request(now).is_none());
        turns.note_model_reply();
        match turns.take_request(now) {
            Some(LiveServerEvent::ToolCall {
                call_id,
                name,
                arguments,
            }) => {
                assert!(is_local_handoff(&call_id));
                assert_eq!(name, "speak_task");
                assert_eq!(arguments["request"], "帮忙打开一下计算器");
            }
            other => panic!("expected local handoff, got {other:?}"),
        }
        assert!(turns.take_request(now).is_none());
    }

    #[test]
    fn mute_drops_the_pending_sentence() {
        let now = Instant::now();
        let mut turns = DirectHandoff::default();
        turns.on_transcript("打开计算器", true, now);
        turns.set_muted(true);
        turns.note_model_reply();
        assert!(turns.take_request(now + Duration::from_secs(1)).is_none());
    }
}
