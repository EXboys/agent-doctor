use std::path::PathBuf;
use std::sync::Mutex;

use base64::Engine;
use serde_json::json;

use super::*;
use crate::prompt_session::acp::handle_update;
use crate::prompt_session::PromptSessionEvent;

static ENV_LOCK: Mutex<()> = Mutex::new(());

struct TempMedia {
    dir: PathBuf,
    _guard: std::sync::MutexGuard<'static, ()>,
}

impl TempMedia {
    fn new(name: &str) -> Self {
        let guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!(
            "agent-doctor-generated-media-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_var("AGENT_DOCTOR_GENERATED_MEDIA_DIR", &dir);
        Self { dir, _guard: guard }
    }
}

impl Drop for TempMedia {
    fn drop(&mut self) {
        std::env::remove_var("AGENT_DOCTOR_GENERATED_MEDIA_DIR");
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn png() -> Vec<u8> {
    let mut v = vec![0x89, b'P', b'N', b'G', 13, 10, 26, 10];
    v.extend_from_slice(&[0; 16]);
    v
}

fn mp4() -> Vec<u8> {
    let mut v = vec![0, 0, 0, 24];
    v.extend_from_slice(b"ftypisom");
    v.extend_from_slice(&[0; 16]);
    v
}

fn saved_files(dir: &PathBuf) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn deltas(events: &[PromptSessionEvent]) -> String {
    events
        .iter()
        .filter_map(|e| match e {
            PromptSessionEvent::Delta { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn saves_base64_image_and_video_with_mime_mapping() {
    let media = TempMedia::new("save");
    let image = media_markdown(Some(
        &json!({"type": "image", "data": b64(&png()), "mimeType": "image/png"}),
    ));
    assert!(image.contains("![图片]("), "{image}");
    assert!(image.contains(".png)"), "{image}");
    let video = media_markdown(Some(
        &json!({"type": "video", "data": b64(&mp4()), "mimeType": "video/mp4"}),
    ));
    assert!(video.contains("![视频]("), "{video}");
    assert!(video.contains(".mp4)"), "{video}");
    // Missing MIME falls back to sniffing the bytes.
    let sniffed = media_markdown(Some(&json!({"type": "image", "data": b64(&png())})));
    assert!(sniffed.contains(".png)"), "{sniffed}");
    let files = saved_files(&media.dir);
    assert_eq!(files.len(), 3, "{files:?}");
    assert!(files.iter().all(|f| !f.ends_with(".part")));
}

#[test]
fn claude_style_source_block_and_resource_blocks_are_saved() {
    let media = TempMedia::new("claude");
    let claude = json!({"type": "image", "source": {"type": "base64", "media_type": "image/jpeg", "data": b64(&png())}});
    assert!(media_markdown(Some(&claude)).contains(".jpg)"));
    let src = media.dir.join("clip.webm");
    std::fs::write(&src, [0x1a, 0x45, 0xdf, 0xa3, 0, 0]).unwrap();
    let resource = json!({"type": "resource", "resource": {"uri": format!("file://{}", src.display()), "mimeType": "video/webm"}});
    let text = media_markdown(Some(&resource));
    assert!(
        text.contains("![视频](") && text.contains(".webm)"),
        "{text}"
    );
    // The original stays where it was; the chat shows the managed copy.
    assert!(src.exists());
    let link = json!({"type": "resource_link", "uri": "https://example.com/a.png", "mimeType": "image/png"});
    assert!(media_markdown(Some(&link)).is_empty());
}

#[test]
fn rejects_bad_payloads_and_text_only_blocks() {
    let media = TempMedia::new("bad");
    assert!(media_markdown(Some(
        &json!({"type": "image", "data": "not base64!!", "mimeType": "image/png"})
    ))
    .is_empty());
    assert!(media_markdown(Some(&json!({"type": "text", "text": "hello.png"}))).is_empty());
    assert!(media_markdown(Some(
        &json!({"type": "resource", "resource": {"uri": "file:///etc/hosts"}})
    ))
    .is_empty());
    assert!(save_media_bytes(b"abc", "exe").is_none());
    assert!(save_media_bytes(&[], "png").is_none());
    assert!(saved_files(&media.dir).is_empty());
}

#[test]
fn tool_inputs_are_not_treated_as_output_media() {
    let _media = TempMedia::new("input");
    let value =
        json!({"rawInput": {"type": "image", "data": b64(&png()), "mimeType": "image/png"}});
    assert!(media_markdown(Some(&value)).is_empty());
}

#[test]
fn codex_image_generation_uses_saved_path_or_result() {
    let media = TempMedia::new("codex");
    let saved = media.dir.join("ig.png");
    std::fs::write(&saved, png()).unwrap();
    let item = json!({"type": "imageGeneration", "status": "completed", "savedPath": saved.display().to_string(), "result": ""});
    let text = codex_item_media_markdown(&item);
    assert!(text.contains("![图片]("), "{text}");
    let item = json!({"type": "imageGeneration", "status": "completed", "result": b64(&png())});
    assert!(codex_item_media_markdown(&item).contains(".png)"));
    let failed = json!({"type": "imageGeneration", "status": "failed", "result": b64(&png())});
    assert!(codex_item_media_markdown(&failed).is_empty());
    let mcp = json!({"type": "mcpToolCall", "result": {"content": [{"type": "image", "data": b64(&png()), "mimeType": "image/png"}]}});
    assert!(codex_item_media_markdown(&mcp).contains("![图片]("));
}

#[test]
fn claude_tool_result_image_becomes_delta() {
    let _media = TempMedia::new("claude-delta");
    let line = json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t1", "content": [
        {"type": "text", "text": "done"},
        {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": b64(&png())}}
    ]}]}});
    let events = media_deltas("s", &line);
    assert_eq!(events.len(), 1);
    assert!(deltas(&events).contains("![图片]("));
    let plain = json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t1", "content": "ok"}]}});
    assert!(media_deltas("s", &plain).is_empty());
}

fn acp_state() -> crate::prompt_session::acp::AcpState {
    crate::prompt_session::acp::AcpState {
        next_id: 1,
        waiting: Default::default(),
        authenticated: true,
        on_demand_auth_tried: false,
        acp_session: None,
        prompt_done: false,
        failed: None,
        resume_rejected: false,
        resume_target: None,
        tools: Default::default(),
        calls: Default::default(),
        images: Vec::new(),
        takes_images: false,
        profile: crate::prompt_session::acp::AcpProfile::generic(),
        mcp_servers: json!([]),
        opened: None,
        effort_since: None,
    }
}

fn replay_acp(updates: Vec<Value>) -> Vec<PromptSessionEvent> {
    let mut state = acp_state();
    let mut events = Vec::new();
    for update in updates {
        handle_update("s1", &json!({ "update": update }), &mut state, &mut |ev| {
            events.push(ev)
        });
    }
    events
}

#[test]
fn acp_message_chunk_image_and_video_become_reply_media() {
    let _media = TempMedia::new("acp-chunk");
    let events = replay_acp(vec![
        json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "画好了"}}),
        json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "image", "data": b64(&png()), "mimeType": "image/png"}}),
        json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "video", "data": b64(&mp4()), "mimeType": "video/mp4"}}),
    ]);
    let text = deltas(&events);
    assert!(text.contains("画好了"), "{text}");
    assert!(text.contains("![图片]("), "{text}");
    assert!(text.contains("![视频]("), "{text}");
}

#[test]
fn acp_tool_result_media_is_shown_once() {
    let _media = TempMedia::new("acp-tool");
    let block = json!([{"type": "content", "content": {"type": "image", "data": b64(&png()), "mimeType": "image/png"}}]);
    let events = replay_acp(vec![
        json!({"sessionUpdate": "tool_call", "toolCallId": "c1", "title": "Generate image", "status": "in_progress"}),
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed", "content": block}),
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed", "content": block}),
    ]);
    let text = deltas(&events);
    assert_eq!(text.matches("![图片](").count(), 1, "{text}");

    let raw = replay_acp(vec![
        json!({"sessionUpdate": "tool_call", "toolCallId": "c2", "title": "subagent", "status": "completed",
               "rawOutput": {"content": [{"type": "resource_link", "uri": "file:///nonexistent/clip.mp4", "mimeType": "video/mp4"}]}}),
    ]);
    assert!(!deltas(&raw).contains("![视频]("));
}
