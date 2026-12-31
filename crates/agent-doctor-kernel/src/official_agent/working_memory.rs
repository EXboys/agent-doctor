//! Structured task working memory for the built-in agent loop.
//!
//! One compact, bounded state sheet per turn: the person's goal, the explicit
//! constraints in their words, verified progress (writes, browser and screen
//! outcomes), changed files, and the latest blocker. It is updated
//! deterministically from the user turn and tool receipts — no extra model
//! call — and kept apart from the raw tool transcript. Once a run grows past
//! a small recent window, older bulky tool results are shortened and this
//! sheet is refreshed at the end of the context, so the model keeps the goal,
//! constraints and verified progress without re-reading stale tool dumps.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use agent_doctor_core::repair_types::RepairToolKind;

use super::text::head_tail;
use crate::tools::RepairToolCall;

const GOAL_MAX_CHARS: usize = 240;
const LINE_MAX_CHARS: usize = 120;
const MAX_CONSTRAINTS: usize = 6;
const MAX_VERIFIED: usize = 8;
const MAX_ARTIFACTS: usize = 8;
/// Tool results kept verbatim at the tail of the transcript.
pub(super) const RECENT_TOOL_RESULTS: usize = 6;
/// Older tool results are shortened to this many characters once compacted.
const OLD_TOOL_RESULT_CHARS: usize = 320;
/// Marks the injected sheet so it can be replaced instead of duplicated.
pub(super) const MEMORY_MARK: &str = "[task-working-memory]";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskWorkingMemory {
    pub goal: String,
    pub constraints: Vec<String>,
    /// Latest verified outcomes, oldest first.
    pub verified: Vec<String>,
    /// Files written or modified by verified writes.
    pub artifacts: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_blocker: Option<String>,
    pub step_count: usize,
}

fn clip(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        return flat;
    }
    let mut out: String = flat.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn push_bounded(list: &mut Vec<String>, item: String, max: usize) {
    if item.is_empty() {
        return;
    }
    list.retain(|existing| existing != &item);
    list.push(item);
    if list.len() > max {
        list.drain(..list.len() - max);
    }
}

/// The person's own words inside a built-in prompt: the text after the last
/// "User:" line, without the trailing "Assistant:" cue, the response-style
/// block, or the doctor split marker.
pub(super) fn user_words(prompt: &str) -> String {
    let mut text = prompt;
    if let Some(start) = text.rfind("\n[[ad-current:") {
        text = &text[..start];
    }
    let body = match text.rfind("\nUser: ") {
        Some(at) => &text[at + "\nUser: ".len()..],
        None if text.starts_with("User: ") => &text["User: ".len()..],
        None => {
            // Turn-only prompt: style block first, then attachments, then the words.
            let mut rest = text.trim_start();
            if rest.starts_with("Response style:") {
                rest = rest.split_once("\n\n").map(|(_, tail)| tail).unwrap_or("");
            }
            rest
        }
    };
    let body = body.trim_end();
    let body = body.strip_suffix("Assistant:").unwrap_or(body);
    body.trim().to_string()
}

const CONSTRAINT_MARKERS: &[&str] = &[
    "不要",
    "不能",
    "不许",
    "不得",
    "禁止",
    "别",
    "勿",
    "仅",
    "只",
    "必须",
    "务必",
    "除了",
    "保留",
    "不超过",
    "至少",
    "最多",
    "don't",
    "do not",
    "never",
    "only",
    "must",
    "without",
    "except",
    "avoid",
    "keep",
    "at most",
    "at least",
    "no more than",
];

fn sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        current.push(ch);
        if matches!(ch, '\n' | '。' | '！' | '？' | '；' | ';' | '!' | '?') {
            out.push(std::mem::take(&mut current));
        }
    }
    out.push(current);
    out.into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn is_constraint(sentence: &str) -> bool {
    let lower = sentence.to_lowercase();
    let words = format!(
        " {} ",
        lower
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '\'')
            .filter(|w| !w.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    );
    CONSTRAINT_MARKERS.iter().any(|marker| {
        if marker.is_ascii() {
            words.contains(&format!(" {marker} "))
        } else {
            sentence.contains(marker)
        }
    })
}

impl TaskWorkingMemory {
    pub fn from_prompt(prompt: &str) -> Self {
        let mut memory = Self::default();
        memory.absorb_user_words(&user_words(prompt));
        memory
    }

    /// Words the person adds mid-run win where they differ: new constraints
    /// are appended, and the goal line records the addition.
    pub fn add_notes(&mut self, notes: &[String]) {
        for note in notes {
            for sentence in sentences(note) {
                if is_constraint(&sentence) {
                    push_bounded(
                        &mut self.constraints,
                        clip(&sentence, LINE_MAX_CHARS),
                        MAX_CONSTRAINTS,
                    );
                }
            }
            let added = clip(note, LINE_MAX_CHARS);
            if !added.is_empty() {
                self.goal = clip(&format!("{} + {added}", self.goal), GOAL_MAX_CHARS * 2);
            }
        }
    }

    fn absorb_user_words(&mut self, words: &str) {
        self.goal = clip(words, GOAL_MAX_CHARS);
        for sentence in sentences(words) {
            if is_constraint(&sentence) {
                push_bounded(
                    &mut self.constraints,
                    clip(&sentence, LINE_MAX_CHARS),
                    MAX_CONSTRAINTS,
                );
            }
        }
    }

    /// Record one executed tool call from its unified receipt JSON.
    pub fn record_receipt(&mut self, tool: &str, parsed: &RepairToolCall, receipt: &str) {
        self.step_count += 1;
        let value: Value = serde_json::from_str(receipt).unwrap_or(Value::Null);
        let flag = |key: &str| value.get(key).and_then(Value::as_bool) == Some(true);
        let success = value.get("success").and_then(Value::as_bool) != Some(false);
        let verified = value.get("verified").and_then(Value::as_bool) == Some(true);
        let target = receipt_target(parsed, &value);
        let label = clip(
            &if target.is_empty() {
                tool.to_string()
            } else {
                format!("{tool} {target}")
            },
            LINE_MAX_CHARS,
        );
        if !success || !verified || flag("stuck") || flag("needs_help") {
            let error = value
                .get("error")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|e| !e.is_empty());
            let reason = match error {
                Some(error) => format!("{label}: {error}"),
                None if flag("needs_help") => format!("{label}: needs help"),
                None if flag("stuck") => format!("{label}: stuck"),
                None if success => format!("{label}: not verified"),
                None => format!("{label}: failed"),
            };
            self.last_blocker = Some(clip(&reason, LINE_MAX_CHARS * 2));
            return;
        }
        let outcome = matches!(
            parsed.kind,
            RepairToolKind::WriteFile
                | RepairToolKind::SearchReplace
                | RepairToolKind::PatchConfig
                | RepairToolKind::Bash
                | RepairToolKind::BrowserNavigate
                | RepairToolKind::BrowserClick
                | RepairToolKind::BrowserFill
                | RepairToolKind::Screen
        );
        if !outcome {
            return;
        }
        // A later verified step on the same target clears its blocker.
        if self
            .last_blocker
            .as_deref()
            .is_some_and(|b| !target.is_empty() && b.contains(&target))
        {
            self.last_blocker = None;
        }
        if matches!(
            parsed.kind,
            RepairToolKind::WriteFile | RepairToolKind::SearchReplace | RepairToolKind::PatchConfig
        ) && !target.is_empty()
        {
            push_bounded(
                &mut self.artifacts,
                clip(&target, LINE_MAX_CHARS),
                MAX_ARTIFACTS,
            );
        }
        push_bounded(&mut self.verified, label, MAX_VERIFIED);
    }

    /// A call that never ran (bad arguments, refused, declined).
    pub fn record_blocker(&mut self, tool: &str, reason: &str) {
        self.last_blocker = Some(clip(&format!("{tool}: {reason}"), LINE_MAX_CHARS * 2));
    }

    pub fn render(&self, zh: bool) -> String {
        let mut lines = vec![MEMORY_MARK.to_string()];
        let (goal, rules, done, files, blocker_label, steps) = if zh {
            (
                "目标",
                "约束",
                "已核验完成",
                "改动的文件",
                "最近的阻碍",
                "已执行步骤",
            )
        } else {
            (
                "Goal",
                "Constraints",
                "Verified done",
                "Changed files",
                "Last blocker",
                "Steps run",
            )
        };
        lines.push(format!("{goal}: {}", self.goal));
        if !self.constraints.is_empty() {
            lines.push(format!("{rules}:"));
            lines.extend(self.constraints.iter().map(|c| format!("- {c}")));
        }
        if !self.verified.is_empty() {
            lines.push(format!("{done}:"));
            lines.extend(self.verified.iter().map(|c| format!("- {c}")));
        }
        if !self.artifacts.is_empty() {
            lines.push(format!("{files}: {}", self.artifacts.join(", ")));
        }
        if let Some(blocker) = &self.last_blocker {
            lines.push(format!("{blocker_label}: {blocker}"));
        }
        lines.push(format!("{steps}: {}", self.step_count));
        lines.push(
            if zh {
                "这是本轮任务的结构化记录，较早的工具输出已缩短。请以此核对进度和约束，结束前确认目标都已完成。"
            } else {
                "Structured record of this task; older tool output was shortened. Use it to check progress and constraints, and confirm the goal is done before finishing."
            }
            .to_string(),
        );
        lines.join("\n")
    }
}

fn receipt_target(parsed: &RepairToolCall, value: &Value) -> String {
    if let Some(path) = parsed
        .path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return path.to_string();
    }
    if let Some(command) = parsed
        .command
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return command.to_string();
    }
    value
        .get("artifact")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string()
}

fn is_memory_message(message: &Value) -> bool {
    message.get("role").and_then(Value::as_str) == Some("user")
        && message
            .get("content")
            .and_then(Value::as_str)
            .is_some_and(|c| c.starts_with(MEMORY_MARK))
}

/// Once more than RECENT_TOOL_RESULTS tool results exist, shorten the
/// older ones and refresh the working-memory sheet at the end of the context.
/// Recent results, the system prompt and the person's words stay verbatim.
pub(super) fn compact_with_memory(messages: &mut Vec<Value>, memory: &TaskWorkingMemory, zh: bool) {
    messages.retain(|m| !is_memory_message(m));
    let tool_positions: Vec<usize> = messages
        .iter()
        .enumerate()
        .filter(|(_, m)| m.get("role").and_then(Value::as_str) == Some("tool"))
        .map(|(i, _)| i)
        .collect();
    if tool_positions.len() <= RECENT_TOOL_RESULTS {
        return;
    }
    let first_recent = tool_positions[tool_positions.len() - RECENT_TOOL_RESULTS];
    for message in messages.iter_mut().take(first_recent) {
        if message.get("role").and_then(Value::as_str) != Some("tool") {
            continue;
        }
        if let Some(content) = message.get("content").and_then(Value::as_str) {
            if content.chars().count() > OLD_TOOL_RESULT_CHARS {
                let short = head_tail(content, OLD_TOOL_RESULT_CHARS);
                message["content"] = json!(short);
            }
        }
    }
    messages.push(json!({ "role": "user", "content": memory.render(zh) }));
}

/// Drop the injected sheet from a transcript copy.
pub(super) fn strip_memory_messages(messages: &mut Vec<Value>) {
    messages.retain(|m| !is_memory_message(m));
}

#[cfg(test)]
#[path = "working_memory_tests.rs"]
mod tests;
