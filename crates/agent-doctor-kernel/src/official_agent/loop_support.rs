//! Loop bookkeeping and transcript trimming shared by the built-in agent turn.

const REPEATED_FAILURE_THRESHOLD: usize = 2;

use serde_json::{json, Value};

use super::screen::strip_screen_images;
use super::text::head_tail;
use super::working_memory::{strip_memory_messages, TaskWorkingMemory};

/// Failure bookkeeping: repeated
/// same-failure signatures surface a loop warning, consecutive failures stop
/// the loop.
#[derive(Default)]
pub(super) struct LoopState {
    pub(super) tool_calls: usize,
    pub(super) consecutive_failures: usize,
    repeated_sig: Option<(String, String)>,
    repeated_count: usize,
}

impl LoopState {
    fn signature(tool: &str, content: &str) -> (String, String) {
        let head: String = content.chars().take(80).collect();
        (tool.to_string(), head)
    }

    pub(super) fn record_success(&mut self) {
        self.consecutive_failures = 0;
        self.repeated_sig = None;
        self.repeated_count = 0;
    }

    /// Returns the loop-detected warning to append when this failure keeps
    /// repeating.
    pub(super) fn record_failure(&mut self, tool: &str, content: &str) -> Option<&'static str> {
        self.consecutive_failures += 1;
        let sig = Self::signature(tool, content);
        if self.repeated_sig.as_ref() == Some(&sig) {
            self.repeated_count += 1;
        } else {
            self.repeated_sig = Some(sig);
            self.repeated_count = 1;
        }
        (self.repeated_count >= REPEATED_FAILURE_THRESHOLD)
            .then_some("⚠️ loop detected: this tool call keeps failing the same way; change approach or answer without it.")
    }
}

/// Shrink every tool result in the transcript to `max_chars` (head+tail).
pub(super) fn truncate_tool_messages(messages: &mut [Value], max_chars: usize) {
    for message in messages.iter_mut() {
        if message.get("role").and_then(Value::as_str) == Some("tool") {
            if let Some(content) = message.get("content").and_then(Value::as_str) {
                let truncated = head_tail(content, max_chars);
                message["content"] = json!(truncated);
            }
        }
    }
}

/// Copy the turn, without the system prompt, for the next message.
/// Tool text is shortened. An oversized or image-heavy transcript is dropped
/// so the next message falls back to the chat's own history instead of
/// sending a broken tool sequence; the compact working-memory sheet is kept
/// in its place so the next message still knows the goal and progress.
fn parked_transcript(
    messages: &mut Vec<Value>,
    answer: &str,
    memory: &TaskWorkingMemory,
    zh: bool,
) -> Vec<Value> {
    if !answer.is_empty() {
        messages.push(json!({ "role": "assistant", "content": answer }));
    }
    let mut parked: Vec<Value> = messages.iter().skip(1).cloned().collect();
    strip_screen_images(&mut parked);
    strip_memory_messages(&mut parked);
    truncate_tool_messages(&mut parked, 4_000);
    let bytes: usize = parked.iter().map(|message| message.to_string().len()).sum();
    if bytes > 80_000 {
        vec![json!({ "role": "user", "content": memory.render(zh) })]
    } else {
        parked
    }
}

pub(super) fn park_turn(
    messages: &mut Vec<Value>,
    answer: &str,
    memory: &TaskWorkingMemory,
    zh: bool,
) -> Vec<Value> {
    parked_transcript(messages, answer, memory, zh)
}
