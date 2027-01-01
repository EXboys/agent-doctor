use super::mcp::stdio_mcp_server;
use super::*;

#[test]
fn drain_waits_for_quiet_or_the_cap() {
    assert!(!acp_drain_finished(
        Duration::from_millis(40),
        Duration::from_millis(40),
        true
    ));
    assert!(acp_drain_finished(
        Duration::from_millis(200),
        Duration::from_millis(240),
        true
    ));
    assert!(!acp_drain_finished(
        Duration::from_millis(400),
        Duration::from_millis(400),
        false
    ));
    assert!(acp_drain_finished(
        Duration::from_millis(10),
        Duration::from_millis(1500),
        false
    ));
}

fn browser_server() -> Value {
    stdio_mcp_server(
        "browser",
        "/opt/agent-doctor",
        &[
            "mcp".into(),
            "browser".into(),
            "--port".into(),
            "9222".into(),
        ],
    )
}

#[test]
fn session_new_carries_managed_browser_mcp_when_enabled() {
    let cwd = std::env::temp_dir();
    let params = session_params(&cwd, None, &json!([browser_server()]));
    assert!(params.get("sessionId").is_none());
    assert_eq!(
        params["mcpServers"],
        json!([{
            "name": "browser",
            "command": "/opt/agent-doctor",
            "args": ["mcp", "browser", "--port", "9222"],
            "env": [],
        }])
    );
}

#[test]
fn session_resume_carries_managed_browser_mcp_when_enabled() {
    let cwd = std::env::temp_dir();
    let params = session_params(&cwd, Some("sess-1"), &json!([browser_server()]));
    assert_eq!(params["sessionId"], json!("sess-1"));
    assert_eq!(params["mcpServers"][0]["name"], json!("browser"));
    assert_eq!(params["mcpServers"][0]["env"], json!([]));
    assert_eq!(params["mcpServers"].as_array().map(Vec::len), Some(1));
}

#[test]
fn session_new_and_resume_send_no_mcp_servers_when_browser_is_disabled() {
    let cwd = std::env::temp_dir();
    let mut options = super::super::PromptSessionOptions {
        runtime: "antigravity".into(),
        prompt: "hello".into(),
        cwd: None,
        timeout_sec: 30,
        dangerously_skip_permissions: false,
        full_auto: false,
        resume_thread_id: None,
        selected_mcps: Vec::new(),
        image_paths: Vec::new(),
        workspace_name: None,
        provider_id: None,
        model: None,
        browser_tools_enabled: Some(false),
        computer_use_enabled: None,
        resume_fallback: None,
        think_level: None,
    };
    let servers = managed_browser_mcp_servers(&options);
    assert_eq!(servers, json!([]));
    assert_eq!(
        session_params(&cwd, None, &servers)["mcpServers"],
        json!([])
    );
    assert_eq!(
        session_params(&cwd, Some("sess-1"), &servers)["mcpServers"],
        json!([])
    );

    // Switch unset and no `@mcp:browser` selection: still off.
    options.browser_tools_enabled = None;
    assert_eq!(managed_browser_mcp_servers(&options), json!([]));
}

#[test]
fn malformed_mcp_server_list_falls_back_to_empty() {
    let cwd = std::env::temp_dir();
    assert_eq!(
        session_params(&cwd, None, &Value::Null)["mcpServers"],
        json!([])
    );
}
