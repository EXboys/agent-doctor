use super::browser::browser_tool_json;
use super::computer::add_app_notes;
use super::*;
use std::io::Write;
use tempfile::TempDir;

fn executor(dir: &TempDir, apply: bool) -> RepairToolExecutor {
    RepairToolExecutor::with_allowed_paths(
        "hermes",
        SecretVault::default(),
        apply,
        vec![dir.path().to_path_buf()],
    )
}

#[test]
fn app_notes_stay_inside_the_result() {
    let mut value = serde_json::json!({ "image": "/tmp/a.png" });
    add_app_notes(&mut value, "微信", &["先搜索".to_string()]);
    assert_eq!(value["image"], "/tmp/a.png");
    assert!(value["app_notes"].as_str().unwrap().contains("先搜索"));
    let mut plain = serde_json::json!({ "image": "/tmp/a.png" });
    add_app_notes(&mut plain, "微信", &[]);
    assert!(plain.get("app_notes").is_none());
}

#[test]
fn read_masks_secrets_and_write_restores_them() {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join(".env");
    let mut file = std::fs::File::create(&path).expect("create");
    writeln!(file, "DEEPSEEK_API_KEY=sk-test-secret-key").expect("write");

    let mut exec = executor(&dir, true);
    let read = exec
        .execute(&RepairToolCall {
            kind: RepairToolKind::Read,
            path: Some(path.display().to_string()),
            content: None,
            old_string: None,
            new_string: None,
            key_path: None,
            value: None,
            pattern: None,
            command: None,
            browser: None,
            computer: None,
        })
        .expect("read");
    assert!(read.success);
    assert!(read.masked_output.contains("{{SECRET:"));
    assert!(read.masked_output.contains("|DEEPSEEK_API_KEY="));

    let body = read
        .masked_output
        .lines()
        .map(|line| line.split_once('|').map(|(_, rest)| rest).unwrap_or(line))
        .collect::<Vec<_>>()
        .join("\n");
    let write = exec
        .execute(&RepairToolCall {
            kind: RepairToolKind::WriteFile,
            path: Some(path.display().to_string()),
            content: Some(body),
            old_string: None,
            new_string: None,
            key_path: None,
            value: None,
            pattern: None,
            command: None,
            browser: None,
            computer: None,
        })
        .expect("write");
    assert!(write.success);
    assert!(write.applied);

    let on_disk = std::fs::read_to_string(&path).expect("read back");
    assert!(on_disk.contains("sk-test-secret-key"));
}

#[test]
fn search_replace_requires_unique_match() {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("config.txt");
    std::fs::write(&path, "foo\nfoo\n").expect("write");

    let mut exec = executor(&dir, true);
    let fail = exec
        .execute(&RepairToolCall {
            kind: RepairToolKind::SearchReplace,
            path: Some(path.display().to_string()),
            content: None,
            old_string: Some("foo".to_string()),
            new_string: Some("bar".to_string()),
            key_path: None,
            value: None,
            pattern: None,
            command: None,
            browser: None,
            computer: None,
        })
        .expect("replace");
    assert!(!fail.success);
    assert!(fail.error.unwrap().contains("matched 2 times"));
}

#[test]
fn search_replace_preview_includes_diff() {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("config.txt");
    std::fs::write(&path, "provider: openai\n").expect("write");

    let mut exec = executor(&dir, false);
    let preview = exec
        .execute(&RepairToolCall {
            kind: RepairToolKind::SearchReplace,
            path: Some(path.display().to_string()),
            content: None,
            old_string: Some("openai".to_string()),
            new_string: Some("deepseek".to_string()),
            key_path: None,
            value: None,
            pattern: None,
            command: None,
            browser: None,
            computer: None,
        })
        .expect("preview");
    assert!(preview.success);
    assert!(!preview.applied);
    assert!(preview
        .preview_diff
        .unwrap()
        .contains("+provider: deepseek"));
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "provider: openai\n"
    );
}

#[test]
fn write_preview_does_not_write() {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("notes.txt");
    let mut exec = executor(&dir, false);
    let result = exec
        .execute(&RepairToolCall {
            kind: RepairToolKind::WriteFile,
            path: Some(path.display().to_string()),
            content: Some("hello".to_string()),
            old_string: None,
            new_string: None,
            key_path: None,
            value: None,
            pattern: None,
            command: None,
            browser: None,
            computer: None,
        })
        .expect("write preview");
    assert!(result.success);
    assert!(!result.applied);
    assert!(!path.exists());
}

#[test]
fn list_dir_shows_children() {
    let dir = TempDir::new().expect("tempdir");
    std::fs::write(dir.path().join("config.yaml"), "ok").expect("write");
    let mut exec = executor(&dir, false);
    let result = exec
        .execute(&RepairToolCall {
            kind: RepairToolKind::ListDir,
            path: Some(dir.path().display().to_string()),
            content: None,
            old_string: None,
            new_string: None,
            key_path: None,
            value: None,
            pattern: None,
            command: None,
            browser: None,
            computer: None,
        })
        .expect("list");
    assert!(result.success);
    assert!(result.masked_output.contains("config.yaml"));
}

#[test]
fn grep_files_returns_masked_hits() {
    let dir = TempDir::new().expect("tempdir");
    std::fs::write(dir.path().join("config.yaml"), "provider: openai\n").expect("write");
    let mut exec = executor(&dir, false);
    let result = exec
        .execute(&RepairToolCall {
            kind: RepairToolKind::GrepFiles,
            path: Some(dir.path().display().to_string()),
            content: None,
            old_string: None,
            new_string: None,
            key_path: None,
            value: None,
            pattern: Some("provider".to_string()),
            command: None,
            browser: None,
            computer: None,
        })
        .expect("grep");
    assert!(result.success);
    assert!(result.masked_output.contains("config.yaml"));
    assert!(result.masked_output.contains("provider"));
}

#[test]
fn browser_calls_parse_with_ref_winning_over_selector() {
    let parsed = parse_tool_call(
        "browser_navigate",
        r#"{"url":"https://www.baidu.com/s?wd=agent%20doctor"}"#,
    )
    .expect("navigate");
    assert_eq!(parsed.kind, RepairToolKind::BrowserNavigate);
    let browser = parsed.browser.expect("browser args");
    assert_eq!(
        browser.url.as_deref(),
        Some("https://www.baidu.com/s?wd=agent%20doctor")
    );

    let parsed =
        parse_tool_call("browser_click", r##"{"ref":"@e3","selector":"#submit"}"##).expect("click");
    assert_eq!(parsed.kind, RepairToolKind::BrowserClick);
    assert_eq!(
        parsed.browser.expect("browser args").target.as_deref(),
        Some("@e3")
    );

    let parsed = parse_tool_call(
        "browser_fill",
        r##"{"selector":"#kw","text":"agent doctor"}"##,
    )
    .expect("fill");
    let browser = parsed.browser.expect("browser args");
    assert_eq!(browser.target.as_deref(), Some("#kw"));
    assert_eq!(browser.text.as_deref(), Some("agent doctor"));

    let parsed = parse_tool_call(
        "browser_find",
        r#"{"strategy":"text","query":"登录","action":"click"}"#,
    )
    .expect("find");
    assert_eq!(parsed.kind, RepairToolKind::BrowserFind);
    let browser = parsed.browser.expect("browser args");
    assert_eq!(browser.strategy.as_deref(), Some("text"));
    assert_eq!(browser.query.as_deref(), Some("登录"));
    assert_eq!(browser.action.as_deref(), Some("click"));

    let parsed =
        parse_tool_call("browser_screenshot", r#"{"path":"shot.png"}"#).expect("screenshot");
    assert_eq!(parsed.kind, RepairToolKind::BrowserScreenshot);
    assert_eq!(
        parsed.browser.expect("browser args").path.as_deref(),
        Some("shot.png")
    );
}

#[test]
fn browser_tool_json_keeps_the_mcp_contract() {
    let args = BrowserToolArgs {
        url: Some("https://example.com".to_string()),
        ..BrowserToolArgs::default()
    };
    let json = browser_tool_json("browser_navigate", Some(&args));
    assert_eq!(json["url"], "https://example.com");

    let args = BrowserToolArgs {
        target: Some("@e2".to_string()),
        text: Some("hello".to_string()),
        ..BrowserToolArgs::default()
    };
    let json = browser_tool_json("browser_fill", Some(&args));
    assert_eq!(json["ref"], "@e2");
    assert_eq!(json["text"], "hello");
    assert!(json.get("selector").is_none());

    let json = browser_tool_json("browser_get_text", None);
    assert_eq!(json, serde_json::json!({}));
}

#[test]
fn browser_calls_fail_cleanly_without_a_session() {
    let dir = TempDir::new().expect("tempdir");
    let mut exec = executor(&dir, true);
    let result = exec
        .execute(&RepairToolCall {
            kind: RepairToolKind::BrowserNavigate,
            path: None,
            content: None,
            old_string: None,
            new_string: None,
            key_path: None,
            value: None,
            pattern: None,
            command: None,
            browser: Some(BrowserToolArgs {
                url: Some("https://example.com".to_string()),
                ..BrowserToolArgs::default()
            }),
            computer: None,
        })
        .expect("browser call");
    assert!(!result.success);
    assert!(result
        .error
        .expect("error")
        .contains("browser tools are not available"));
}

#[test]
fn browser_calls_respect_the_turn_switch() {
    let dir = TempDir::new().expect("tempdir");
    let mut exec = executor(&dir, true);
    let _hold = crate::browser_tools_gate::HoldBrowserToolsOff::new();
    let result = exec
        .execute(&RepairToolCall {
            kind: RepairToolKind::BrowserGetText,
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
        })
        .expect("browser call");
    assert!(!result.success);
    assert!(result.error.expect("error").contains("switched off"));
}

#[test]
fn screen_calls_pass_tool_name_and_raw_arguments_through() {
    let parsed =
        parse_tool_call("screen_menu", r#"{"app":"访达","path":["文件","新建"]}"#).expect("menu");
    assert_eq!(parsed.kind, RepairToolKind::Screen);
    let computer = parsed.computer.expect("computer args");
    assert_eq!(computer.tool, "screen_menu");
    assert_eq!(computer.arguments["app"], "访达");
    assert_eq!(computer.arguments["path"][1], "新建");

    let parsed = parse_tool_call("screen_click", r#"{"ref":"@e2"}"#).expect("click");
    assert_eq!(parsed.computer.expect("computer args").tool, "screen_click");
}

#[test]
fn screen_calls_fail_cleanly_when_not_enabled() {
    let dir = TempDir::new().expect("tempdir");
    let mut exec = executor(&dir, true);
    let result = exec
        .execute(&RepairToolCall {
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
                tool: "screen_apps".to_string(),
                arguments: serde_json::json!({}),
            }),
        })
        .expect("screen call");
    assert!(!result.success);
    assert!(result
        .error
        .expect("error")
        .contains("screen tools are not available"));
}
