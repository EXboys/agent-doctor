//! The official built-in agent loop ("Agent Doctor").
//!
//! Generic multi-surface execution loop shared by chat, read-only diagnostic
//! Q&A, and future autonomous workflows. Callers supply domain policy (write
//! scope roots/messages, read-only denial wording, system prompt overrides,
//! and permission gates) through [`OfficialAgentOptions`] and [`PermissionGate`].
//!
//! Safety invariants: secrets stay masked in the vault, bash stays on the
//! allowlist, and file writes are restricted to the caller's [`WriteScopePolicy`].

mod instant;
mod plan;
mod prompt;
mod receipt;
mod recover;
mod safety_gate;
mod scope;
mod screen;
mod text;
mod turn;

pub use instant::{
    parse_instant, try_run_instant_command, InstantAction, LastScroll, ScrollDirection,
};
pub use plan::{
    parse_plan_steps, planning_control_for, update_plan_tool_definition, PlanState, PlanStep,
    PlanningControl,
};
pub use recover::{is_recoverable_write_tool, recover_truncated_arguments};
pub use safety_gate::{assess_screen_action, RiskCategory, RiskFinding};
pub use scope::{check_write_scope, WriteScopePolicy};
pub use text::{head_tail, process_tool_result, READ_FILE_RESULT_MAX_CHARS, TOOL_RESULT_MAX_CHARS};
pub use turn::{run_official_agent_turn, run_sandboxed_agent_turn, TurnSandbox};

pub(crate) use turn::ensure_not_cancelled;

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use agent_doctor_core::mask::SecretVault;
use agent_doctor_core::usage::TokenUsage;

use crate::llm::max_agent_turns;

/// Tool rounds per turn (same bound as the repair planner).
pub const OFFICIAL_AGENT_MAX_ROUNDS: usize = max_agent_turns();

#[derive(Debug, Clone)]
pub struct OfficialAgentOptions {
    /// Full user turn (chat passes the transcript-prefixed prompt).
    pub prompt: String,
    /// `en` for English replies; anything else answers in Simplified Chinese.
    pub locale: Option<String>,
    /// Project folder for this session; the only place this agent writes files.
    pub workspace: Option<PathBuf>,
    /// Read-only profile (e.g. diagnostic Q&A): no write tools, no bash, no plan tool.
    pub read_only: bool,
    /// Optional caller-supplied error returned when a non-read tool is called in read-only mode.
    pub read_only_denial_message: Option<String>,
    /// Apply approved writes; `false` keeps every write as a preview.
    pub apply_writes: bool,
    pub max_rounds: usize,
    /// Replace the default chat system prompt (callers can inject a domain prompt).
    pub system_override: Option<String>,
    /// Extra system-prompt block appended after the base prompt.
    pub system_extra: Option<String>,
    /// Narrow the tool path scope (e.g. a single runtime's config roots).
    /// `None` uses the official-agent union of all runtime roots + workspace.
    pub allowed_paths_override: Option<Vec<PathBuf>>,
    /// Session vault to keep unmasking across tool calls.
    pub vault: SecretVault,
    /// Messages inserted between the system prompt and the user turn
    /// (e.g. masked diagnostic context + trimmed history).
    pub prelude_messages: Vec<Value>,
    /// Offer the browser tools (Settings → 对话「操作网页」). Deep diagnose
    /// ignores this via `read_only`.
    pub browser_tools: bool,
    /// Offer the `screen_*` computer-use tools (Settings → 对话「操作电脑」).
    /// Off by default: these drive the person's real screen.
    pub computer_tools: bool,
    /// Policy governing allowed write roots and out-of-scope refusal wording.
    pub write_scope: WriteScopePolicy,
}

impl OfficialAgentOptions {
    /// Chat profile of the built-in agent. Browser follows the switch default
    /// (on unless held off); computer use must be explicitly enabled.
    pub fn for_chat(prompt: String, locale: Option<String>, workspace: Option<PathBuf>) -> Self {
        Self {
            prompt,
            locale,
            workspace,
            read_only: false,
            read_only_denial_message: None,
            apply_writes: true,
            max_rounds: OFFICIAL_AGENT_MAX_ROUNDS,
            system_override: None,
            system_extra: None,
            allowed_paths_override: None,
            vault: SecretVault::default(),
            prelude_messages: Vec::new(),
            browser_tools: true,
            computer_tools: false,
            write_scope: WriteScopePolicy::workspace_only(),
        }
    }

    /// Read-only profile: disables write tools, bash, plan, browser, and computer tools.
    pub fn for_read_only(
        prompt: String,
        locale: Option<String>,
        allowed_paths: Vec<PathBuf>,
    ) -> Self {
        Self {
            prompt,
            locale,
            workspace: None,
            read_only: true,
            read_only_denial_message: None,
            apply_writes: false,
            max_rounds: OFFICIAL_AGENT_MAX_ROUNDS,
            system_override: None,
            system_extra: None,
            allowed_paths_override: Some(allowed_paths),
            vault: SecretVault::default(),
            prelude_messages: Vec::new(),
            browser_tools: false,
            computer_tools: false,
            write_scope: WriteScopePolicy::workspace_only(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum OfficialAgentEvent {
    /// Waiting on the model.
    Thinking { round: u32 },
    /// The agent is reading, searching, editing, or running a command.
    Tool {
        id: String,
        tool: String,
        target: Option<String>,
    },
    /// The same call finished; hosts pair the two by `id` into one step card.
    ToolResult {
        id: String,
        tool: String,
        success: bool,
    },
    /// Reasoning text that a model inlined as `<think>…</think>`.
    Reasoning { text: String },
    /// Incremental reply text while the model writes it.
    Delta { text: String },
    /// Plan steps for the chat plan UI.
    Plan { steps: Vec<PlanStep> },
    /// A write or allowlisted command needs the user's approval.
    Confirmation {
        request_id: String,
        tool: String,
        detail: String,
    },
    /// That question no longer needs an answer: the person said something else.
    ConfirmationDropped { request_id: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OfficialAgentReport {
    pub answer: String,
    /// Reasoning models sometimes inline `<think>…</think>` in the content;
    /// the loop strips it out of the answer and hands it back separately so
    /// hosts can show it as a thinking step.
    pub reasoning: Option<String>,
    /// The reply already streamed as `Delta` events; hosts must not paint the
    /// full answer again.
    pub streamed: bool,
    pub model: String,
    pub tool_calls: usize,
    pub rounds: usize,
    /// Every model call in the turn added up, so the chat can bill the turn.
    #[serde(default)]
    pub usage: TokenUsage,
    /// Messages after the system prompt. The desktop chat parks this so the
    /// next sentence continues the tool transcript instead of pasting it again.
    #[serde(default)]
    pub transcript: Vec<Value>,
}

/// Split inline `<think>…</think>` blocks out of model content. Handles
/// several blocks and an unclosed block that runs to the end of the reply.
pub fn strip_think_blocks(content: &str) -> (String, Option<String>) {
    let mut reasoning_parts: Vec<String> = Vec::new();
    let mut clean = String::with_capacity(content.len());
    let mut rest = content;
    while let Some(start) = rest.find("<think>") {
        clean.push_str(&rest[..start]);
        let after = &rest[start + "<think>".len()..];
        match after.find("</think>") {
            Some(end) => {
                reasoning_parts.push(after[..end].trim().to_string());
                rest = &after[end + "</think>".len()..];
            }
            None => {
                reasoning_parts.push(after.trim().to_string());
                rest = "";
            }
        }
    }
    clean.push_str(rest);
    let clean = clean.trim().to_string();
    let reasoning = if reasoning_parts.is_empty() {
        None
    } else {
        Some(reasoning_parts.join("\n\n").trim().to_string())
    };
    (clean, reasoning)
}

/// Approval hook for writes and allowlisted bash. Blocks until the user
/// answers; returning `false` skips the call without counting as a failure.
pub trait PermissionGate {
    fn confirm(&mut self, request_id: &str, tool: &str, detail: &str) -> bool;

    /// The person said something more since the last [`Self::take_notes`].
    /// `confirm` must stop waiting when this turns true.
    fn has_notes(&self) -> bool {
        false
    }

    /// What the person added while this turn was running, oldest first.
    fn take_notes(&mut self) -> Vec<String> {
        Vec::new()
    }

    /// Like [`Self::take_notes`]. When nothing is waiting, later words are
    /// refused, so a sentence cannot land in a turn that is already over.
    fn take_notes_or_close(&mut self) -> Vec<String> {
        Vec::new()
    }
}

/// Gate for callers that pre-approved everything (repair planner, tests).
pub struct AutoApproveGate;

impl PermissionGate for AutoApproveGate {
    fn confirm(&mut self, _request_id: &str, _tool: &str, _detail: &str) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::prompt::system_prompt;
    use super::receipt::serialize_tool_receipt;
    use super::screen::*;
    use super::turn::*;
    use super::*;
    use crate::tools::{ComputerToolArgs, RepairToolCall};
    use agent_doctor_core::repair_types::{LlmConfig, RepairToolKind, RepairToolResult};
    use agent_doctor_core::send_image::click_scale_for_send;
    use serde_json::json;
    use std::sync::atomic::AtomicBool;

    /// Streams the given replies one request after another, then hands back
    /// the request bodies it saw.
    fn scripted_model(replies: Vec<Value>) -> (LlmConfig, std::thread::JoinHandle<Vec<Value>>) {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let config = LlmConfig {
            api_url: format!("http://{}/chat", listener.local_addr().unwrap()),
            api_key: "k".into(),
            model: "test".into(),
            protocol: agent_doctor_core::repair_types::LlmProtocol::OpenAi,
            turn_id: None,
            fast_turn: false,
            effort: None,
        };
        let server = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for delta in replies {
                let (mut tcp, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(tcp.try_clone().unwrap());
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if let Some(value) = line.to_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                    if line.trim().is_empty() {
                        break;
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                seen.push(serde_json::from_slice(&body).unwrap());
                let event = json!({ "choices": [{ "delta": delta }] });
                write!(
                    tcp,
                    "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\ndata: {event}\n\ndata: [DONE]\n\n"
                )
                .unwrap();
            }
            seen
        });
        (config, server)
    }

    /// The person speaks up at a chosen moment.
    #[derive(Default)]
    struct SpeakingGate {
        waiting: Vec<String>,
        on_confirm: Option<String>,
        on_close: Option<String>,
    }

    impl PermissionGate for SpeakingGate {
        fn confirm(&mut self, _request_id: &str, _tool: &str, _detail: &str) -> bool {
            self.waiting.extend(self.on_confirm.take());
            self.waiting.is_empty()
        }
        fn has_notes(&self) -> bool {
            !self.waiting.is_empty()
        }
        fn take_notes(&mut self) -> Vec<String> {
            std::mem::take(&mut self.waiting)
        }
        fn take_notes_or_close(&mut self) -> Vec<String> {
            self.waiting.extend(self.on_close.take());
            self.take_notes()
        }
    }

    fn last_user_text(body: &Value) -> String {
        let last = body["messages"].as_array().unwrap().last().unwrap();
        assert_eq!(last["role"], "user");
        last["content"].as_str().unwrap().to_string()
    }

    #[test]
    fn a_change_of_mind_replaces_the_steps_not_yet_done() {
        let dir = std::env::temp_dir().join(format!("ad-note-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = |name: &str| dir.join(name).to_string_lossy().into_owned();
        let write = |index: usize, name: &str| {
            json!({ "index": index, "id": format!("c{index}"), "function": {
                "name": "write_file",
                "arguments": json!({ "path": file(name), "content": "x" }).to_string(),
            }})
        };
        let (config, server) = scripted_model(vec![
            json!({ "tool_calls": [write(0, "a.txt"), write(1, "b.txt")] }),
            json!({ "content": "好，改成明天。" }),
        ]);
        let options = OfficialAgentOptions::for_chat("写到今天".into(), None, Some(dir.clone()));
        let mut gate = SpeakingGate {
            on_confirm: Some("不对，改成明天".into()),
            ..Default::default()
        };
        let mut events = Vec::new();
        let report = run_official_agent_turn(
            &options,
            &config,
            &AtomicBool::new(false),
            |event| events.push(event),
            &mut gate,
        )
        .unwrap();
        let seen = server.join().unwrap();

        assert_eq!(report.answer, "好，改成明天。");
        assert!(!dir.join("a.txt").exists() && !dir.join("b.txt").exists());
        assert!(events
            .iter()
            .any(|event| matches!(event, OfficialAgentEvent::ConfirmationDropped { .. })));
        assert!(last_user_text(&seen[1]).ends_with("不对，改成明天"));
        // A call without an answer makes the next request fail.
        let answered = seen[1]["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|message| message["role"] == "tool")
            .count();
        assert_eq!(answered, 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn words_that_arrive_with_the_final_answer_get_their_own_answer() {
        let (config, server) = scripted_model(vec![
            json!({ "content": "三张。" }),
            json!({ "content": "加上昨天的是五张。" }),
        ]);
        let options = OfficialAgentOptions::for_chat("今天几张发票".into(), None, None);
        let mut gate = SpeakingGate {
            on_close: Some("昨天的也算".into()),
            ..Default::default()
        };
        let report = run_official_agent_turn(
            &options,
            &config,
            &AtomicBool::new(false),
            |_| {},
            &mut gate,
        )
        .unwrap();
        let seen = server.join().unwrap();
        assert_eq!(report.answer, "加上昨天的是五张。");
        assert!(last_user_text(&seen[1]).ends_with("昨天的也算"));
    }

    #[test]
    fn system_prompt_offers_browser_only_when_enabled() {
        let options = OfficialAgentOptions::for_chat("hi".into(), None, None);
        let with_browser = system_prompt(&options, true, true, false);
        assert!(with_browser.contains("browser_navigate"));
        assert!(with_browser.contains("browser_snapshot"));
        assert!(!with_browser.contains("screen_snapshot"));
        let without_browser = system_prompt(&options, true, false, false);
        assert!(!without_browser.contains("browser_navigate"));
        assert!(without_browser.contains("操作网页还关着"));
        let mut diagnose = options.clone();
        diagnose.read_only = true;
        let diagnose_prompt = system_prompt(&diagnose, true, false, false);
        assert!(!diagnose_prompt.contains("操作网页还关着"));
        let english = system_prompt(&options, false, true, false);
        assert!(english.contains("isolated automation profile"));
    }

    #[test]
    fn system_prompt_offers_screen_only_when_enabled() {
        let options = OfficialAgentOptions::for_chat("hi".into(), None, None);
        let with_screen = system_prompt(&options, true, false, true);
        assert!(with_screen.contains("screen_open"));
        assert!(with_screen.contains("screen_snapshot"));
        assert!(!with_screen.contains("browser_navigate"));
        let without_screen = system_prompt(&options, true, false, false);
        assert!(!without_screen.contains("screen_open"));
        assert!(without_screen.contains("操作这台电脑还关着"));
        let mut diagnose = options.clone();
        diagnose.read_only = true;
        let diagnose_prompt = system_prompt(&diagnose, true, false, false);
        assert!(!diagnose_prompt.contains("操作这台电脑还关着"));
    }

    #[test]
    fn system_prompt_includes_hybrid_execution_principles_when_surface_enabled() {
        let options = OfficialAgentOptions::for_chat("hi".into(), None, None);
        let zh_prompt = system_prompt(&options, true, true, true);
        assert!(zh_prompt.contains("跨执行面协同原则"));
        assert!(zh_prompt.contains("needs_help: true"));
        let en_prompt = system_prompt(&options, false, false, true);
        assert!(en_prompt.contains("Hybrid execution principles"));
        assert!(en_prompt.contains("needs_help: true"));
        let mut read_only = options.clone();
        read_only.read_only = true;
        assert!(!system_prompt(&read_only, true, true, true).contains("跨执行面协同原则"));
    }

    #[test]
    fn serialize_tool_receipt_unifies_surface_verified_artifact_and_stuck() {
        let file_call = RepairToolCall {
            kind: RepairToolKind::WriteFile,
            path: Some("/tmp/report.md".into()),
            content: None,
            old_string: None,
            new_string: None,
            key_path: None,
            value: None,
            pattern: None,
            command: None,
            browser: None,
            computer: None,
        };
        let file_res = RepairToolResult {
            kind: RepairToolKind::WriteFile,
            success: true,
            masked_output: "written".into(),
            applied: true,
            preview_diff: None,
            error: None,
        };
        let file_json: Value =
            serde_json::from_str(&serialize_tool_receipt(&file_call, &file_res).unwrap()).unwrap();
        assert_eq!(file_json["surface"], "file");
        assert_eq!(file_json["verified"], true);
        assert_eq!(file_json["artifact"], "/tmp/report.md");

        let screen_call = RepairToolCall {
            kind: RepairToolKind::Screen,
            path: None,
            content: None,
            old_string: None,
            new_string: None,
            key_path: None,
            value: None,
            pattern: None,
            command: None,
            browser: None,
            computer: Some(ComputerToolArgs {
                tool: "screen_click".into(),
                arguments: json!({ "app": "WeChat", "label": "确定" }),
            }),
        };
        let screen_res = RepairToolResult {
            kind: RepairToolKind::Screen,
            success: true,
            masked_output: r#"{"done":{"verified":false,"stuck":true,"needs_help":true}}"#.into(),
            applied: false,
            preview_diff: None,
            error: None,
        };
        let screen_json: Value =
            serde_json::from_str(&serialize_tool_receipt(&screen_call, &screen_res).unwrap())
                .unwrap();
        assert_eq!(screen_json["surface"], "computer");
        assert_eq!(screen_json["verified"], false);
        assert_eq!(screen_json["artifact"], "WeChat");
        assert_eq!(screen_json["stuck"], true);
        assert_eq!(screen_json["needs_help"], true);
    }

    #[test]
    fn serialize_tool_receipt_prefers_inner_artifact_field() {
        let call = RepairToolCall {
            kind: RepairToolKind::Read,
            path: None,
            content: None,
            old_string: None,
            new_string: None,
            key_path: None,
            value: None,
            pattern: None,
            command: None,
            browser: None,
            computer: None,
        };
        let res = RepairToolResult {
            kind: RepairToolKind::Read,
            success: true,
            masked_output: r#"{"artifact":"/tmp/carried.txt","text":"hello"}"#.into(),
            applied: false,
            preview_diff: None,
            error: None,
        };
        let parsed: Value =
            serde_json::from_str(&serialize_tool_receipt(&call, &res).unwrap()).unwrap();
        assert_eq!(parsed["artifact"], "/tmp/carried.txt");
    }

    #[test]
    fn system_prompt_grades_evidence_before_calling_something_broken() {
        let options = OfficialAgentOptions::for_chat("hi".into(), None, None);
        for prompt in [
            system_prompt(&options, true, false, false),
            system_prompt(&options, false, false, false),
        ] {
            // A static gap alone is never a fault; user-verified wins.
            assert!(prompt.contains("401/403"), "evidence bar: {prompt}");
            assert!(prompt.contains("待验证") || prompt.contains("unverified"));
            assert!(
                prompt.contains("亲测能用") || prompt.contains("it works"),
                "user-verified outranks static gaps: {prompt}"
            );
            // Credential sources beyond the .env file, and the forbidden wording.
            assert!(prompt.contains(".env"), "credential sources: {prompt}");
            assert!(
                prompt.contains("凭据来源未确认")
                    || prompt.contains("credential source unverified"),
                "unverified wording: {prompt}"
            );
            assert!(
                prompt.contains("禁止写成「无法调用」")
                    || prompt.contains("never as \"cannot call\""),
                "forbidden phrasing: {prompt}"
            );
        }
    }

    #[test]
    fn one_computer_task_asks_again_only_for_new_words() {
        let allowed = "给张三发微信：在干嘛";
        assert!(!screen_action_outside(allowed, &json!({"app": "微信"})));
        assert!(!screen_action_outside(allowed, &json!({"app": "WeChat"})));
        assert!(!screen_action_outside(allowed, &json!({"text": "在干嘛"})));
        assert!(!screen_action_outside(
            allowed,
            &json!({"text": "在干嘛？"})
        ));
        assert!(screen_action_outside(allowed, &json!({"text": "你好吗"})));
        assert!(screen_action_outside(
            allowed,
            &json!({"app": "微信开发者工具"})
        ));
        assert!(screen_action_outside(
            "打开企业微信",
            &json!({"app": "微信"})
        ));
        assert!(screen_action_outside(
            "打开企业微信",
            &json!({"app": "WeChat"})
        ));
        assert!(!screen_action_outside(
            "打开企业微信",
            &json!({"app": "WeCom"})
        ));
        assert!(!screen_action_outside(
            "打开企业微信，再打开微信",
            &json!({"app": "微信"})
        ));
        assert!(screen_action_outside(
            "打开微信开发者工具",
            &json!({"app": "微信"})
        ));
        let mut grown = allowed.to_string();
        remember_screen_args(&mut grown, &json!({"text": "你好吗"}));
        assert!(!screen_action_outside(&grown, &json!({"text": "你好吗"})));
        let detail = screen_confirm_detail(
            allowed,
            allowed,
            &json!({"text": "你好吗"}),
            false,
            true,
            true,
        );
        assert_eq!(detail, "输入「你好吗」");
        let switched = screen_confirm_detail(
            "打开企业微信",
            "打开企业微信",
            &json!({"app": "微信"}),
            false,
            true,
            true,
        );
        assert_eq!(switched, "打开微信");
        let first =
            screen_confirm_detail(allowed, allowed, &json!({"app": "微信"}), true, false, true);
        assert_eq!(first, allowed);
    }

    #[test]
    fn screen_image_attachment_keeps_only_latest_and_strips_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let img1 = dir.path().join("s1.png");
        let img2 = dir.path().join("s2.png");
        std::fs::write(&img1, [0x89u8, b'P', b'N', b'G']).unwrap();
        std::fs::write(&img2, [0x89u8, b'P', b'N', b'G', 1]).unwrap();

        let mut messages = vec![json!({"role": "user", "content": "看微信"})];
        attach_screen_image(
            &mut messages,
            &PendingScreenImage {
                path: img1.to_string_lossy().into(),
                point_width: None,
                point_height: None,
                crop_offset: None,
                encoded: None,
            },
            true,
        );
        assert_eq!(messages.len(), 2);
        assert!(has_screen_image(&messages));

        attach_screen_image(
            &mut messages,
            &PendingScreenImage {
                path: img2.to_string_lossy().into(),
                point_width: None,
                point_height: None,
                crop_offset: None,
                encoded: None,
            },
            true,
        );
        assert_eq!(messages.len(), 2, "older screenshot must be replaced");
        assert!(messages[1]["content"][1]["image_url"]["url"]
            .as_str()
            .unwrap()
            .contains("iVBORwE="));

        // Attaching a local crop keeps the latest full screenshot intact.
        attach_screen_image(
            &mut messages,
            &PendingScreenImage {
                path: img1.to_string_lossy().into(),
                point_width: Some(300.0),
                point_height: Some(200.0),
                crop_offset: Some((120.0, 80.0)),
                encoded: None,
            },
            true,
        );
        assert_eq!(
            messages.len(),
            3,
            "local crop must preserve full screenshot"
        );
        let crop_caption = messages[2]["content"][0]["text"].as_str().unwrap();
        assert!(crop_caption.contains("(120, 80)"));

        strip_screen_images(&mut messages);
        assert_eq!(messages.len(), 1);
        assert!(!has_screen_image(&messages));
    }

    #[test]
    fn screen_image_attachment_uses_shared_encode_media_type() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.png");
        // Minimal PNG signature: encode_image keeps bytes when decode/shrink fails.
        std::fs::write(&path, [0x89u8, b'P', b'N', b'G']).unwrap();
        let mut messages = Vec::new();
        attach_screen_image(
            &mut messages,
            &PendingScreenImage {
                path: path.to_string_lossy().into(),
                point_width: None,
                point_height: None,
                crop_offset: None,
                encoded: None,
            },
            false,
        );
        assert_eq!(messages.len(), 1);
        let url = messages[0]["content"][1]["image_url"]["url"]
            .as_str()
            .unwrap();
        assert!(
            url.starts_with("data:image/png;base64,"),
            "screen shot must carry encode_image media type, got {url}"
        );
    }

    #[test]
    fn screen_image_caption_states_send_scale_for_click_points() {
        let caption = screen_image_caption(
            &PendingScreenImage {
                path: "/tmp/x.png".into(),
                point_width: Some(1440.0),
                point_height: Some(900.0),
                crop_offset: None,
                encoded: None,
            },
            1600,
            1000,
            true,
        );
        assert!(caption.contains("1600×1000"));
        assert!(caption.contains("scale="));
        assert!(caption.contains("1440×900"));
        assert!(caption.contains("@eN"));
        let scale = (click_scale_for_send(1600, 1440.0).unwrap() * 1000.0).round() / 1000.0;
        assert!(caption.contains(&scale.to_string()));
    }

    #[test]
    fn image_reject_error_is_not_any_http_400() {
        assert!(is_image_rejected_error(
            "this model does not support image input"
        ));
        assert!(is_image_rejected_error("images are not supported"));
        assert!(!is_image_rejected_error("http 400 invalid api key"));
        assert!(!is_image_rejected_error(
            "HTTP 400: tool call arguments invalid"
        ));
        assert!(!is_image_rejected_error("invalid content"));
    }

    #[test]
    fn screen_action_tools_ask_but_reads_do_not() {
        assert!(!screen_tool_needs_approval("screen_snapshot"));
        assert!(!screen_tool_needs_approval("screen_apps"));
        assert!(!screen_tool_needs_approval("screen_windows"));
        assert!(!screen_tool_needs_approval("screen_state"));
        assert!(!screen_tool_needs_approval("screen_point"));
        assert!(screen_tool_needs_approval("screen_click"));
        assert!(screen_tool_needs_approval("screen_batch"));
        assert!(screen_tool_needs_approval("screen_open"));
        assert!(screen_tool_needs_approval("screen_type"));
        assert!(screen_tool_needs_approval("screen_press"));
        assert!(screen_tool_needs_approval("screen_menu"));
    }

    #[test]
    fn screen_batch_assesses_risk_per_step_and_checks_scope() {
        let batch = json!({
            "app": "微信",
            "steps": [
                { "action": "click", "label": "输入框" },
                { "action": "type", "text": "在干嘛" },
                { "action": "press", "key": "Enter" }
            ]
        });
        let (risk, risky_args) =
            assess_computer_risk_with_context("screen_batch", &batch).expect("chat enter risk");
        assert_eq!(risk.category, RiskCategory::Send);
        assert_eq!(risky_args["key"], "Enter");

        assert!(screen_action_outside("打开微信", &batch));
        assert!(!screen_action_outside("打开微信发在干嘛", &batch));
    }

    #[test]
    fn failure_loop_detection_warns_on_repeat() {
        let mut state = LoopState::default();
        assert!(state
            .record_failure("bash", "command not on repair allowlist")
            .is_none());
        let warning = state
            .record_failure("bash", "command not on repair allowlist")
            .expect("second identical failure warns");
        assert!(warning.contains("loop detected"));
        assert!(state
            .record_failure("bash", "different error entirely")
            .is_none());
    }

    #[test]
    fn success_resets_failure_counters() {
        let mut state = LoopState::default();
        state.record_failure("bash", "boom");
        state.record_success();
        assert_eq!(state.consecutive_failures, 0);
        assert!(
            state.record_failure("bash", "boom").is_none(),
            "fresh failure starts over"
        );
    }

    #[test]
    fn consecutive_failure_limit_stops_the_loop() {
        let mut state = LoopState::default();
        for _ in 0..MAX_CONSECUTIVE_FAILURES {
            state.record_failure("bash", "boom");
        }
        assert!(state.consecutive_failures >= MAX_CONSECUTIVE_FAILURES);
    }

    #[test]
    fn overflow_detector_matches_provider_phrases() {
        assert!(is_context_overflow_error(
            "LLM HTTP 400: {\"error\":{\"code\":\"context_length_exceeded\"}}"
        ));
        assert!(is_context_overflow_error(
            "This model's maximum context length is 8192 tokens"
        ));
        assert!(!is_context_overflow_error("LLM HTTP 401: bad key"));
    }

    #[test]
    fn truncation_shrinks_only_tool_messages() {
        let mut messages = vec![
            json!({"role": "user", "content": "x".repeat(5_000)}),
            json!({"role": "tool", "tool_call_id": "t", "content": "y".repeat(5_000)}),
        ];
        truncate_tool_messages(&mut messages, 1_000);
        assert!(
            messages[0]["content"].as_str().unwrap().len() > 4_000,
            "user text untouched"
        );
        let squeezed = messages[1]["content"].as_str().unwrap();
        assert!(squeezed.chars().count() < 5_000);
        assert!(squeezed.contains("[content truncated"));
    }

    #[test]
    fn think_blocks_are_stripped_and_kept_as_reasoning() {
        let (clean, reasoning) = strip_think_blocks("<think>推理 A</think>回答正文");
        assert_eq!(clean, "回答正文");
        assert_eq!(reasoning.as_deref(), Some("推理 A"));

        let (clean, reasoning) = strip_think_blocks("<think>a</think>中<think>b</think>尾");
        assert_eq!(clean, "中尾");
        assert_eq!(reasoning.as_deref(), Some("a\n\nb"));

        // Unclosed block running to the end (truncated output budget).
        let (clean, reasoning) = strip_think_blocks("<think>只写了一半");
        assert_eq!(clean, "");
        assert_eq!(reasoning.as_deref(), Some("只写了一半"));

        let (clean, reasoning) = strip_think_blocks("没有标签");
        assert_eq!(clean, "没有标签");
        assert!(reasoning.is_none());
    }

    #[test]
    fn only_the_last_screen_step_brings_the_window_back() {
        let names = |list: &[&str]| list.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        assert!(window_is_seen_later(&names(&["screen_click"])));
        assert!(window_is_seen_later(&names(&["screen_snapshot"])));
        assert!(!window_is_seen_later(&names(&[
            "screen_state",
            "read_file"
        ])));
        assert!(!window_is_seen_later(&[]));
    }

    #[test]
    fn cancel_flag_stops_before_anything_runs() {
        let cancel = AtomicBool::new(true);
        let error = ensure_not_cancelled(&cancel).unwrap_err().to_string();
        assert!(error.starts_with("cancelled"));
    }

    #[test]
    fn chat_options_are_write_enabled_and_read_only_options_are_not() {
        let chat = OfficialAgentOptions::for_chat("hi".into(), None, None);
        assert!(!chat.read_only && chat.apply_writes);

        let ro = OfficialAgentOptions::for_read_only("check".into(), None, vec![]);
        assert!(ro.read_only && !ro.apply_writes && !ro.browser_tools && !ro.computer_tools);
        assert!(ro.read_only_denial_message.is_none());
    }

    #[test]
    fn read_only_profile_uses_caller_denial_message_when_provided() {
        let write = json!({
            "index": 0,
            "id": "c0",
            "function": {
                "name": "write_file",
                "arguments": json!({ "path": "/tmp/a.txt", "content": "x" }).to_string(),
            }
        });
        let (config, server) = scripted_model(vec![
            json!({ "tool_calls": [write] }),
            json!({ "content": "done" }),
        ]);
        let mut options = OfficialAgentOptions::for_read_only("inspect".into(), None, vec![]);
        options.read_only_denial_message = Some("custom read-only denial".into());
        let cancel = AtomicBool::new(false);
        let report =
            run_official_agent_turn(&options, &config, &cancel, |_| {}, &mut AutoApproveGate)
                .unwrap();
        let seen = server.join().unwrap();
        assert_eq!(report.answer, "done");
        let tool_msg = seen[1]["messages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["role"] == "tool")
            .unwrap();
        assert!(tool_msg["content"]
            .as_str()
            .unwrap()
            .contains("custom read-only denial"));
    }
}
