use super::loop_support::*;
use super::screen::*;
use super::tests::scripted_model;
use super::turn::*;
use agent_doctor_core::send_image::click_scale_for_send;
use std::sync::atomic::AtomicBool;

use super::*;

use serde_json::json;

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
    let first = screen_confirm_detail(allowed, allowed, &json!({"app": "微信"}), true, false, true);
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
        run_official_agent_turn(&options, &config, &cancel, |_| {}, &mut AutoApproveGate).unwrap();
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
