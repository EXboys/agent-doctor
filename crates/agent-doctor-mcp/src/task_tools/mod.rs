//! Thin MCP task primitives: `task_list`, `task_start`, `task_get`.
//!
//! External agents (Claude Code, Codex, ...) delegate a local task and poll its
//! real state instead of blocking on one long call. Delivery and execution are
//! separate: `task_start` records the task in the desktop app's `task-runs.db`
//! (same table and `TaskRun` JSON as `desktop/src-tauri/src/task_runs*.rs`),
//! hands it to a detached `agent-doctor mcp task-worker` process and returns
//! the `task_id` at once. The worker runs `agent-doctor ask <runtime> --json`
//! and writes the final status back, so the task survives the MCP server
//! exiting. This crate stays below `agent-doctor-prompt`: execution only
//! happens through the CLI subprocess.

mod store;
mod worker;

use std::path::Path;

use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};

use store::{task_get, task_list, task_start};
use worker::DetachedCliLauncher;

pub use store::{task_db_path, TASK_DB_ENV};
pub use worker::{
    finish_task, load_task_job, run_task_worker, TaskJob, TaskLauncher, TASK_CLI_ENV,
};

const DEFAULT_LIMIT: usize = 20;
const MAX_LIMIT: usize = 50;

pub fn is_task_tool(name: &str) -> bool {
    matches!(name, "task_list" | "task_start" | "task_get")
}

pub fn task_tool_definitions() -> Vec<crate::mcp::ToolDefinition> {
    use crate::mcp::ToolDefinition;
    vec![
        ToolDefinition {
            name: "task_list".into(),
            description: "List recent Agent Doctor tasks (desktop and MCP-started), newest first. Read-only.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "limit": {
                        "type": "integer",
                        "description": "Max tasks to return (default 20, max 50)",
                        "minimum": 1,
                        "maximum": MAX_LIMIT,
                        "default": DEFAULT_LIMIT
                    },
                    "status": {
                        "type": "string",
                        "description": "Only tasks with this status",
                        "enum": ["running", "waiting_approval", "interrupted", "succeeded", "failed", "cancelled", "timed_out"]
                    }
                }
            }),
        },
        ToolDefinition {
            name: "task_start".into(),
            description: "Start a local Agent Doctor task in the background and return its task_id immediately (status running). Poll task_get for the result. Pass idempotency_key so a retry after a timeout returns the existing task instead of starting it twice.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "prompt": { "type": "string", "description": "The task to run" },
                    "cwd": { "type": "string", "description": "Working directory (default: current directory)" },
                    "runtime": { "type": "string", "description": "Runtime id: doctor (default), claude-code, codex, ..." },
                    "idempotency_key": { "type": "string", "description": "Caller-chosen key; the same key always maps to the same task" }
                },
                "required": ["prompt"]
            }),
        },
        ToolDefinition {
            name: "task_get".into(),
            description: "Get one task by id: status, phase, detail, plan, steps, artifacts, summary, error. Use it after a timeout before deciding whether to retry.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "task_id returned by task_start or task_list" }
                },
                "required": ["id"]
            }),
        },
    ]
}

/// Run one task tool against the configured database and production launcher.
pub fn call_task_tool(name: &str, args: &Value) -> Result<Value> {
    let db =
        task_db_path().ok_or_else(|| anyhow!("cannot resolve the Agent Doctor data directory"))?;
    call_task_tool_with(name, args, &db, &DetachedCliLauncher)
}

fn call_task_tool_with(
    name: &str,
    args: &Value,
    db: &Path,
    launcher: &dyn TaskLauncher,
) -> Result<Value> {
    match name {
        "task_list" => task_list(db, args),
        "task_get" => task_get(db, args),
        "task_start" => task_start(db, args, launcher),
        _ => bail!("unknown task tool: {name}"),
    }
}

/// Append the task tools to either MCP server's tool list.
pub(crate) fn with_task_tools(
    mut tools: Vec<crate::mcp::ToolDefinition>,
) -> Vec<crate::mcp::ToolDefinition> {
    tools.extend(task_tool_definitions());
    tools.extend(crate::desktop_context::desktop_context_tool_definitions());
    tools
}

/// Build the browser server's tool-list response, including task tools.
pub(crate) fn list_response(
    id: Option<Value>,
    tools: Vec<crate::mcp::ToolDefinition>,
) -> crate::mcp::McpResponse {
    crate::mcp::McpResponse {
        jsonrpc: "2.0",
        id,
        result: Some(json!({ "tools": with_task_tools(tools) })),
        error: None,
    }
}

/// Route browser-server calls to a task tool or the existing browser executor.
pub(crate) fn route(
    name: &str,
    args: &Value,
    execute: fn(&str, &Value, &crate::session::SharedBrowser) -> Result<Value>,
    browser: &crate::session::SharedBrowser,
) -> Result<Value> {
    if is_task_tool(name) {
        call_task_tool(name, args)
    } else if crate::desktop_context::is_desktop_context_tool(name) {
        crate::desktop_context::call_desktop_context_tool(name, args)
    } else {
        execute(name, args, browser)
    }
}

/// Handle task discovery and delegation for the computer MCP server.
/// Other requests retain the computer server's existing dispatch and safety gate.
pub(crate) fn dispatch_computer(
    request: &crate::mcp::McpRequest,
    fallback: fn(&crate::mcp::McpRequest) -> Result<crate::mcp::HandleResult>,
    definitions: fn() -> Vec<crate::mcp::ToolDefinition>,
) -> Result<crate::mcp::HandleResult> {
    let response = |result: Value| {
        crate::mcp::HandleResult::Respond(crate::mcp::McpResponse {
            jsonrpc: "2.0",
            id: request.id.clone(),
            result: Some(result),
            error: None,
        })
    };
    if request.method == "tools/list" {
        return Ok(response(json!({ "tools": with_task_tools(definitions()) })));
    }
    if request.method == "tools/call" {
        let name = request
            .params
            .as_ref()
            .and_then(|p| p.get("name"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if crate::desktop_context::is_desktop_context_tool(name) {
            let args = request
                .params
                .as_ref()
                .and_then(|p| p.get("arguments"))
                .cloned()
                .unwrap_or(json!({}));
            return match crate::desktop_context::call_desktop_context_tool(name, &args) {
                Ok(result) => Ok(response(
                    json!({ "content": crate::desktop_context::format_mcp_tool_content(&result)?, "isError": false }),
                )),
                Err(e) => Ok(response(
                    json!({ "content": [{ "type": "text", "text": format!("{e:#}") }], "isError": true }),
                )),
            };
        }
        if is_task_tool(name) {
            let args = request
                .params
                .as_ref()
                .and_then(|p| p.get("arguments"))
                .cloned()
                .unwrap_or(json!({}));
            let (text, is_error) = match call_task_tool(name, &args) {
                Ok(result) => (serde_json::to_string_pretty(&result)?, false),
                Err(e) => (format!("{e:#}"), true),
            };
            return Ok(response(json!({
                "content": [{ "type": "text", "text": text }],
                "isError": is_error,
            })));
        }
    }
    fallback(request)
}

#[cfg(test)]
mod tests;
