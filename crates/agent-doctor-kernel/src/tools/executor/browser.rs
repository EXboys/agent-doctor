use anyhow::Result;
use serde_json::{json, Value};

use crate::browser_tools_gate::browser_tools_allowed;
use agent_doctor_core::mask::SecretVault;
use agent_doctor_core::repair_types::{RepairToolKind, RepairToolResult};
use agent_doctor_mcp::call_browser_tool;

use super::{failed, ok, BrowserToolArgs, RepairToolCall, RepairToolExecutor};

impl RepairToolExecutor {
    /// Run a browser tool through the shared CDP session. Everything happens
    /// inside Agent Doctor's isolated automation Chrome, so these calls never
    /// touch the filesystem outside the screenshot PNG and need no approval
    /// card — the chat UI surfaces each step as it runs.
    pub(super) fn run_browser(
        &mut self,
        kind: RepairToolKind,
        call: &RepairToolCall,
    ) -> Result<RepairToolResult> {
        let applied = !matches!(
            kind,
            RepairToolKind::BrowserSnapshot | RepairToolKind::BrowserGetText
        );
        let Some(tool) = kind.browser_tool_name() else {
            return Ok(failed(kind, false, "not a browser tool".to_string()));
        };
        if !browser_tools_allowed() {
            return Ok(failed(
                kind,
                false,
                "browser tools are switched off for this turn".to_string(),
            ));
        }
        let Some(browser) = self.browser.as_ref() else {
            return Ok(failed(
                kind,
                false,
                "browser tools are not available in this session".to_string(),
            ));
        };
        let args = browser_tool_json(tool, call.browser.as_ref());
        match call_browser_tool(browser, tool, &args) {
            Ok(value) => {
                let mut snippet_vault = SecretVault::default();
                let rendered =
                    serde_json::to_string_pretty(&value).unwrap_or_else(|_| value.to_string());
                let masked = snippet_vault.mask_text(&rendered);
                self.vault.absorb(snippet_vault);
                Ok(ok(kind, applied, None, masked))
            }
            Err(error) => Ok(failed(kind, applied, format!("{error:#}"))),
        }
    }
}

/// Mirror [`RepairToolCall`] browser fields into the `agent-doctor-mcp`
/// tool-argument JSON, keeping the same tool contract as the stdio server.
pub(super) fn browser_tool_json(tool: &str, browser: Option<&BrowserToolArgs>) -> Value {
    let Some(args) = browser else {
        return json!({});
    };
    let mut json_args = json!({});
    let set = |json_args: &mut Value, key: &str, value: &Option<String>| {
        if let Some(text) = value.as_deref().filter(|t| !t.trim().is_empty()) {
            json_args[key] = json!(text);
        }
    };
    match tool {
        "browser_navigate" => set(&mut json_args, "url", &args.url),
        "browser_snapshot" => set(&mut json_args, "selector", &args.target),
        "browser_click" | "browser_fill" => {
            set(&mut json_args, "ref", &args.target);
            if tool == "browser_fill" {
                set(&mut json_args, "text", &args.text);
            }
        }
        "browser_find" => {
            set(&mut json_args, "strategy", &args.strategy);
            set(&mut json_args, "query", &args.query);
            set(&mut json_args, "action", &args.action);
            set(&mut json_args, "text", &args.text);
        }
        "browser_screenshot" => {
            set(&mut json_args, "path", &args.path);
            if args.inline {
                json_args["inline"] = json!(true);
            }
        }
        _ => {}
    }
    json_args
}
