use super::prompt::system_prompt;
use super::receipt::serialize_tool_receipt;
use super::*;
use crate::tools::{ComputerToolArgs, RepairToolCall};
use agent_doctor_core::repair_types::{LlmConfig, RepairToolKind, RepairToolResult};
use serde_json::json;
use std::sync::atomic::AtomicBool;

/// Streams the given replies one request after another, then hands back
/// the request bodies it saw.
pub(super) fn scripted_model(
    replies: Vec<Value>,
) -> (LlmConfig, std::thread::JoinHandle<Vec<Value>>) {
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
        serde_json::from_str(&serialize_tool_receipt(&screen_call, &screen_res).unwrap()).unwrap();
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
            prompt.contains("凭据来源未确认") || prompt.contains("credential source unverified"),
            "unverified wording: {prompt}"
        );
        assert!(
            prompt.contains("禁止写成「无法调用」") || prompt.contains("never as \"cannot call\""),
            "forbidden phrasing: {prompt}"
        );
    }
}
