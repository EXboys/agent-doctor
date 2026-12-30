use anyhow::Result;
use serde_json::{json, Value};

use agent_doctor_core::repair_types::{RepairToolKind, RepairToolResult};

use crate::tools::RepairToolCall;

fn tool_surface_name(kind: RepairToolKind) -> &'static str {
    match kind {
        RepairToolKind::Read
        | RepairToolKind::ListDir
        | RepairToolKind::GrepFiles
        | RepairToolKind::WriteFile
        | RepairToolKind::SearchReplace
        | RepairToolKind::PatchConfig => "file",
        RepairToolKind::Bash => "shell",
        RepairToolKind::BrowserNavigate
        | RepairToolKind::BrowserSnapshot
        | RepairToolKind::BrowserClick
        | RepairToolKind::BrowserFill
        | RepairToolKind::BrowserFind
        | RepairToolKind::BrowserScreenshot
        | RepairToolKind::BrowserGetText => "browser",
        RepairToolKind::Screen => "computer",
    }
}

fn extract_tool_artifact(parsed: &RepairToolCall, inner: Option<&Value>) -> Option<String> {
    if let Some(path) = parsed
        .path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(path.to_string());
    }
    if let Some(browser) = parsed.browser.as_ref() {
        if let Some(path) = browser
            .path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(path.to_string());
        }
        if let Some(url) = browser
            .url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(url.to_string());
        }
    }
    if let Some(computer) = parsed.computer.as_ref() {
        if let Some(app) = computer
            .arguments
            .get("app")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(app.to_string());
        }
    }
    if let Some(obj) = inner.and_then(Value::as_object) {
        for key in ["artifact", "path", "url", "app"] {
            if let Some(v) = obj
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                return Some(v.to_string());
            }
        }
    }
    None
}

/// Serialize a `RepairToolResult` with unified cross-surface receipt fields
/// (`surface`, `verified`, optional `artifact`, and lifted `stuck`/`needs_help`)
/// so the model can seamlessly chain file, shell, browser, and computer steps.
pub(super) fn serialize_tool_receipt(
    parsed: &RepairToolCall,
    result: &RepairToolResult,
) -> Result<String> {
    let mut envelope = serde_json::to_value(result)?;
    let inner = serde_json::from_str::<Value>(&result.masked_output).ok();
    let surface = tool_surface_name(result.kind);
    let verified = match result.kind {
        RepairToolKind::Screen => inner
            .as_ref()
            .and_then(|v| {
                v.get("verified").and_then(Value::as_bool).or_else(|| {
                    v.get("done")
                        .and_then(|d| d.get("verified"))
                        .and_then(Value::as_bool)
                })
            })
            .unwrap_or(result.success),
        RepairToolKind::WriteFile | RepairToolKind::SearchReplace | RepairToolKind::PatchConfig => {
            result.success && result.applied
        }
        _ => result.success,
    };
    let artifact = extract_tool_artifact(parsed, inner.as_ref());
    let needs_help = inner.as_ref().is_some_and(|v| {
        v.get("needs_help").and_then(Value::as_bool) == Some(true)
            || v.get("done")
                .and_then(|d| d.get("needs_help"))
                .and_then(Value::as_bool)
                == Some(true)
    });
    let stuck = inner.as_ref().is_some_and(|v| {
        v.get("stuck").and_then(Value::as_bool) == Some(true)
            || v.get("done")
                .and_then(|d| d.get("stuck"))
                .and_then(Value::as_bool)
                == Some(true)
    });

    if let Some(obj) = envelope.as_object_mut() {
        obj.insert("surface".into(), json!(surface));
        obj.insert("verified".into(), json!(verified));
        if let Some(art) = artifact {
            obj.insert("artifact".into(), json!(art));
        }
        if stuck {
            obj.insert("stuck".into(), json!(true));
        }
        if needs_help {
            obj.insert("needs_help".into(), json!(true));
        }
    }
    Ok(serde_json::to_string(&envelope)?)
}
