//! MCP servers handed to ACP sessions (`session/new`, `session/resume`, `session/load`).

use std::path::{Path, PathBuf};

use anyhow::Context;
use serde_json::{json, Value};

use super::{acp_cwd, strip_windows_verbatim};

/// Parameters for `session/new` (no `session_id`) or `session/resume` /
/// `session/load`. `mcpServers` is an ACP `McpServer[]`: stdio servers are
/// `{ "name", "command", "args", "env": [{ "name", "value" }] }`.
pub(super) fn session_params(cwd: &Path, session_id: Option<&str>, mcp_servers: &Value) -> Value {
    let servers = if mcp_servers.is_array() {
        mcp_servers.clone()
    } else {
        json!([])
    };
    let mut params = json!({
        "cwd": acp_cwd(cwd),
        "mcpServers": servers,
    });
    if let Some(sid) = session_id {
        params["sessionId"] = json!(sid);
    }
    params
}

/// The managed browser MCP as an ACP stdio `McpServer`, or `None` when this
/// turn did not ask for browser tools or the server cannot be launched.
///
/// Every ACP backend goes through [`pump_acp`], so each ACP agent gets the
/// browser the same way, without writing that agent's own config files.
pub(crate) fn managed_browser_mcp_servers(
    options: &crate::prompt_session::PromptSessionOptions,
) -> Value {
    if !crate::prompt_session::mcp_ensure::wants_browser_mcp(options) {
        return json!([]);
    }
    match managed_browser_mcp_server() {
        Some(server) => json!([server]),
        None => json!([]),
    }
}

fn managed_browser_mcp_server() -> Option<Value> {
    // Same preconditions as wiring the browser into other runtimes' configs.
    agent_doctor_core::browser_wire::ensure_chrome_for_wire().ok()?;
    let binary = resolve_mcp_binary().ok()?;
    let launch = agent_doctor_core::workspace::mcp_inventory::mcp_server_launch_path(&binary);
    let command = strip_windows_verbatim(&launch).display().to_string();
    // Same arguments the config writers give other runtimes: headed, default port.
    let args = vec![
        "mcp".to_string(),
        "browser".to_string(),
        "--port".to_string(),
        agent_doctor_core::browser_wire::DEFAULT_BROWSER_MCP_PORT.to_string(),
    ];
    Some(stdio_mcp_server("browser", &command, &args))
}

fn resolve_mcp_binary() -> anyhow::Result<PathBuf> {
    if let Ok(path) = std::env::var("AGENT_DOCTOR_BIN") {
        let path = PathBuf::from(path.trim());
        if !path.as_os_str().is_empty() && path.exists() {
            return Ok(path);
        }
    }
    let resolved = agent_doctor_core::workspace::resolve_agent_doctor_binary()
        .context("resolve agent-doctor MCP binary")?;
    agent_doctor_core::ensure_stable_agent_doctor_cli(&resolved)
}

/// ACP stdio `McpServer` shape (protocol v1): no `type` tag, `env` is a list.
pub(super) fn stdio_mcp_server(name: &str, command: &str, args: &[String]) -> Value {
    json!({
        "name": name,
        "command": command,
        "args": args,
        "env": [],
    })
}
