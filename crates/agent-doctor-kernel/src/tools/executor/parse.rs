use anyhow::{bail, Context, Result};
use serde_json::Value;

use agent_doctor_core::repair_types::RepairToolKind;

use super::{BrowserToolArgs, ComputerToolArgs, RepairToolCall};

pub fn parse_tool_call(name: &str, arguments: &str) -> Result<RepairToolCall> {
    let value: serde_json::Value =
        serde_json::from_str(arguments).context("tool arguments must be JSON object")?;
    let path = value
        .get("path")
        .and_then(|item| item.as_str())
        .map(str::to_string);
    let content = value
        .get("content")
        .and_then(|item| item.as_str())
        .map(str::to_string);
    let old_string = value
        .get("old_string")
        .and_then(|item| item.as_str())
        .map(str::to_string);
    let new_string = value
        .get("new_string")
        .and_then(|item| item.as_str())
        .map(str::to_string);
    let key_path = value
        .get("key_path")
        .and_then(|item| item.as_str())
        .map(str::to_string);
    let value_field = value
        .get("value")
        .and_then(|item| item.as_str())
        .map(str::to_string);
    let command = value
        .get("command")
        .and_then(|item| item.as_str())
        .map(str::to_string);
    let pattern = value
        .get("pattern")
        .and_then(|item| item.as_str())
        .map(str::to_string);

    // `ref` wins over `selector` for click/fill, like the MCP server's own
    // target merge; `selector` doubles as the snapshot scope.
    let browser = if name.starts_with("browser_") {
        let target = value
            .get("ref")
            .and_then(Value::as_str)
            .filter(|t| !t.trim().is_empty())
            .or_else(|| {
                value
                    .get("selector")
                    .and_then(Value::as_str)
                    .filter(|t| !t.trim().is_empty())
            })
            .map(str::to_string);
        let text_field = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_string);
        Some(BrowserToolArgs {
            url: text_field("url"),
            text: text_field("text"),
            target,
            strategy: text_field("strategy"),
            query: text_field("query"),
            action: text_field("action"),
            path: text_field("path"),
            inline: value
                .get("inline")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        })
    } else {
        None
    };

    let computer = if name.starts_with("screen_") {
        Some(ComputerToolArgs {
            tool: name.to_string(),
            arguments: value.clone(),
        })
    } else {
        None
    };

    let kind = match name {
        "read_file" => RepairToolKind::Read,
        "list_dir" => RepairToolKind::ListDir,
        "grep_files" => RepairToolKind::GrepFiles,
        "write_file" | "edit_file" => RepairToolKind::WriteFile,
        "search_replace" => RepairToolKind::SearchReplace,
        "patch_config" => RepairToolKind::PatchConfig,
        "bash" => RepairToolKind::Bash,
        "browser_navigate" => RepairToolKind::BrowserNavigate,
        "browser_snapshot" => RepairToolKind::BrowserSnapshot,
        "browser_click" => RepairToolKind::BrowserClick,
        "browser_fill" | "browser_type" => RepairToolKind::BrowserFill,
        "browser_find" => RepairToolKind::BrowserFind,
        "browser_screenshot" => RepairToolKind::BrowserScreenshot,
        "browser_get_text" => RepairToolKind::BrowserGetText,
        "screen_current"
        | "screen_history_search"
        | "screen_apps"
        | "screen_open"
        | "screen_snapshot"
        | "screen_zoom"
        | "screen_click"
        | "screen_point"
        | "screen_type"
        | "screen_press"
        | "screen_scroll"
        | "screen_drag"
        | "screen_windows"
        | "screen_state"
        | "screen_set"
        | "screen_menu"
        | "screen_batch" => RepairToolKind::Screen,
        other => bail!("unknown tool: {other}"),
    };

    Ok(RepairToolCall {
        kind,
        path,
        content,
        old_string,
        new_string,
        key_path,
        value: value_field,
        pattern,
        command,
        browser,
        computer,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_computer_tool_definition_parses_including_screen_batch() {
        let defs = crate::llm::computer_tool_definitions();
        let arr = defs.as_array().expect("computer tools array");
        let names: Vec<&str> = arr
            .iter()
            .filter_map(|item| item.pointer("/function/name").and_then(Value::as_str))
            .collect();
        assert!(
            names.contains(&"screen_batch"),
            "screen_batch must be exposed to built-in agent"
        );
        for name in names {
            let parsed = parse_tool_call(name, "{}").unwrap_or_else(|e| {
                panic!("parse_tool_call({name}) failed: {e}");
            });
            assert_eq!(parsed.kind, RepairToolKind::Screen);
            assert_eq!(
                parsed.computer.as_ref().map(|c| c.tool.as_str()),
                Some(name)
            );
        }
    }
}
