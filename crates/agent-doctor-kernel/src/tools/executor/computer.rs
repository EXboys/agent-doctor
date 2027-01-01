use anyhow::Result;

use crate::browser_tools_gate::browser_tools_allowed;

use agent_doctor_core::mask::SecretVault;
use agent_doctor_core::repair_types::{RepairToolKind, RepairToolResult};
use agent_doctor_mcp::call_computer_tool_with_view;

use super::{failed, ok, RepairToolCall, RepairToolExecutor};

impl RepairToolExecutor {
    /// Run one `screen_*` computer-use tool. The click itself happens in the
    /// desktop app over its local socket, so these calls fail with a clear
    /// message when the app is closed. Arguments pass through untouched —
    /// the computer server owns their shape, same as over stdio.
    pub(super) fn run_computer(&mut self, call: &RepairToolCall) -> Result<RepairToolResult> {
        let Some(computer) = call.computer.as_ref() else {
            return Ok(failed(
                RepairToolKind::Screen,
                false,
                "screen call is missing its tool name".to_string(),
            ));
        };
        if agent_doctor_mcp::is_desktop_context_tool(&computer.tool) {
            if !browser_tools_allowed() {
                return Ok(failed(
                    RepairToolKind::Screen,
                    false,
                    "desktop context tools are switched off for this turn".to_string(),
                ));
            }
            return match agent_doctor_mcp::call_desktop_context_tool(
                &computer.tool,
                &computer.arguments,
            ) {
                Ok(val) => {
                    let rendered =
                        serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string());
                    Ok(ok(RepairToolKind::Screen, false, None, rendered))
                }
                Err(e) => Ok(failed(RepairToolKind::Screen, false, format!("{e:#}"))),
            };
        }
        let read_only_screen = matches!(
            computer.tool.as_str(),
            "screen_snapshot"
                | "screen_zoom"
                | "screen_apps"
                | "screen_windows"
                | "screen_state"
                | "screen_point"
        );
        if !browser_tools_allowed() {
            return Ok(failed(
                RepairToolKind::Screen,
                false,
                "screen tools are switched off for this turn".to_string(),
            ));
        }
        if !self.screen_enabled {
            return Ok(failed(
                RepairToolKind::Screen,
                false,
                "screen tools are not available in this session".to_string(),
            ));
        }
        let started = std::time::Instant::now();
        match call_computer_tool_with_view(&computer.tool, &computer.arguments) {
            Ok(value) => {
                let elapsed_ms = started.elapsed().as_millis() as u64;
                agent_doctor_core::computer_clock::record_clock(
                    &agent_doctor_core::computer_clock::ClockRecord {
                        ts_ms: agent_doctor_core::computer_clock::ClockRecord::now_ms(),
                        source: "agent".to_string(),
                        tool: computer.tool.clone(),
                        mode: agent_doctor_core::computer_prefs::effective_computer_mode()
                            .as_str()
                            .to_string(),
                        ok: true,
                        transport_ms: Some(elapsed_ms),
                        total_ms: elapsed_ms,
                        ..Default::default()
                    },
                );
                let mut snippet_vault = SecretVault::default();
                let mut value = value;
                if matches!(
                    computer.tool.as_str(),
                    "screen_snapshot" | "screen_state" | "screen_open"
                ) {
                    if let Some(app_name) =
                        Self::detect_active_app_name(&computer.arguments, &value)
                    {
                        let notes = agent_doctor_core::computer_prefs::load_app_notes()
                            .notes_for_app(&app_name);
                        add_app_notes(&mut value, &app_name, &notes);
                    }
                }
                let rendered =
                    serde_json::to_string_pretty(&value).unwrap_or_else(|_| value.to_string());
                let masked = snippet_vault.mask_text(&rendered);
                self.vault.absorb(snippet_vault);
                Ok(ok(RepairToolKind::Screen, !read_only_screen, None, masked))
            }
            Err(error) => Ok(failed(
                RepairToolKind::Screen,
                !read_only_screen,
                format!("{error:#}"),
            )),
        }
    }

    fn detect_active_app_name(
        args: &serde_json::Value,
        value: &serde_json::Value,
    ) -> Option<String> {
        if let Some(app) = args.get("app").and_then(|v| v.as_str()) {
            let trimmed = app.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
        if let Some(app) = value.get("app").and_then(|v| v.as_str()) {
            let trimmed = app.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
        if let Some(opened) = value.get("opened").and_then(|v| v.as_str()) {
            let trimmed = opened.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
        if let Some(text) = value.get("text").and_then(|v| v.as_str()) {
            for line in text.lines().take(12) {
                if let Some(rest) = line.strip_prefix("front app:") {
                    let trimmed = rest.trim();
                    if !trimmed.is_empty() {
                        return Some(trimmed.to_string());
                    }
                }
            }
        }
        None
    }
}

/// Notes go inside the result. Text after the JSON makes it unreadable, and the
/// window picture named in it is then lost.
pub(super) fn add_app_notes(value: &mut serde_json::Value, app: &str, notes: &[String]) {
    if notes.is_empty() {
        return;
    }
    if let Some(result) = value.as_object_mut() {
        result.insert(
            "app_notes".into(),
            serde_json::Value::String(format!(
                "Notes for {app} (never skip confirmations): {}",
                notes.join("；")
            )),
        );
    }
}
