use std::sync::atomic::AtomicBool;
use std::time::Instant;

use anyhow::Result;
use serde_json::json;

use agent_doctor_core::computer_clock::{record_clock, ClockRecord};
use agent_doctor_core::computer_prefs::{effective_computer_mode, ComputerMode};
use agent_doctor_core::usage::TokenUsage;
use agent_doctor_mcp::call_computer_tool;

use super::super::safety_gate::assess_screen_action;
use super::super::{
    ensure_not_cancelled, OfficialAgentEvent, OfficialAgentOptions, OfficialAgentReport,
};
use super::parse::parse_instant;
use super::{load_last_scroll, store_last_scroll, InstantAction, ScrollDirection};

fn instant_tool_spec(action: &InstantAction) -> (&'static str, serde_json::Value, String) {
    match action {
        InstantAction::Scroll { direction, amount } => (
            "screen_scroll",
            json!({
                "direction": direction.as_str(),
                "amount": amount,
                "at_cursor": true,
            }),
            direction.as_str().to_string(),
        ),
        InstantAction::Press { key, .. } => ("screen_press", json!({ "key": key }), key.clone()),
        InstantAction::Open { app } => ("screen_open", json!({ "app": app }), app.clone()),
        InstantAction::ClickCursor => (
            "screen_click",
            json!({ "at_cursor": true }),
            "cursor".to_string(),
        ),
        InstantAction::Type { text } => (
            "screen_type",
            json!({ "text": text }),
            format!("{} chars", text.chars().count()),
        ),
    }
}

pub(super) fn instant_hits_safety_gate(action: &InstantAction, active_app: Option<&str>) -> bool {
    let (tool, mut args, _) = instant_tool_spec(action);
    if let Some(app) = active_app.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(obj) = args.as_object_mut() {
            obj.entry("app").or_insert_with(|| json!(app));
        }
    }
    assess_screen_action(tool, &args).is_some()
}

pub(super) fn instant_allowed_in_mode(mode: ComputerMode, action: &InstantAction) -> bool {
    match mode {
        ComputerMode::Guide => false,
        ComputerMode::Background => matches!(action, InstantAction::Open { .. }),
        ComputerMode::Drive | ComputerMode::DryRun => true,
    }
}

/// Try to match and execute a single short local computer-use command.
///
/// Returns `None` when computer use is off, the utterance does not match an
/// unambiguous instant action, or the action is potentially destructive.
pub fn try_run_instant_command<F>(
    raw_text: &str,
    options: &OfficialAgentOptions,
    cancel: &AtomicBool,
    mut on_event: F,
) -> Option<Result<OfficialAgentReport>>
where
    F: FnMut(OfficialAgentEvent),
{
    if options.read_only
        || !options.computer_tools
        || !crate::browser_tools_gate::browser_tools_allowed()
    {
        return None;
    }
    let mode = effective_computer_mode();
    if matches!(mode, ComputerMode::Guide) {
        return None;
    }

    let action = parse_instant(raw_text, load_last_scroll(), Instant::now())?;
    if !instant_allowed_in_mode(mode, &action) {
        return None;
    }
    let active_app = agent_doctor_mcp::last_computer_app();
    if instant_hits_safety_gate(&action, active_app.as_deref()) {
        return None;
    }
    let is_en = options
        .locale
        .as_deref()
        .is_some_and(|loc| loc.eq_ignore_ascii_case("en"));

    Some(execute_instant(
        raw_text.trim(),
        action,
        options,
        cancel,
        is_en,
        &mut on_event,
    ))
}

fn execute_instant<F>(
    user_text: &str,
    action: InstantAction,
    options: &OfficialAgentOptions,
    cancel: &AtomicBool,
    is_en: bool,
    on_event: &mut F,
) -> Result<OfficialAgentReport>
where
    F: FnMut(OfficialAgentEvent),
{
    ensure_not_cancelled(cancel)?;

    let (tool, args, target) = instant_tool_spec(&action);

    let call_id = "instant-1".to_string();
    on_event(OfficialAgentEvent::Tool {
        id: call_id.clone(),
        tool: tool.to_string(),
        target: Some(target),
    });

    let started = Instant::now();
    let call_result = call_computer_tool(tool, &args);
    let elapsed_ms = started.elapsed().as_millis() as u64;
    let success = call_result.is_ok();
    record_clock(&ClockRecord {
        ts_ms: ClockRecord::now_ms(),
        source: "instant".to_string(),
        tool: tool.to_string(),
        mode: effective_computer_mode().as_str().to_string(),
        ok: success,
        dispatch_ms: Some(elapsed_ms),
        total_ms: elapsed_ms,
        ..Default::default()
    });
    on_event(OfficialAgentEvent::ToolResult {
        id: call_id,
        tool: tool.to_string(),
        success,
    });

    let answer = match call_result {
        Ok(value) => {
            let dry_run = value
                .get("dry_run")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let unverified = value.get("verified").and_then(|v| v.as_bool()) == Some(false);
            if !dry_run {
                if let InstantAction::Scroll { direction, amount } = &action {
                    store_last_scroll(*direction, *amount);
                }
                if unverified {
                    if is_en {
                        "Action sent, but the screen and focus did not change. Please check the target before trying again.".to_string()
                    } else {
                        "操作已发出，但画面与焦点未见明显变化，请核对目标状态后再试。".to_string()
                    }
                } else {
                    format_done(&action, is_en)
                }
            } else if is_en {
                format!(
                    "Dry-run preview (not executed): {}",
                    format_done(&action, true)
                )
            } else {
                format!("试运行预览（未实际执行）：{}", format_done(&action, false))
            }
        }
        Err(err) => {
            let detail = err.to_string();
            format_failure(&detail, is_en)
        }
    };

    // Preserve the existing parked transcript when continuing an active turn.
    // If there is no prelude (e.g. first turn after restart where the desktop
    // sends the full history string), return an empty transcript so the next
    // model turn still receives the full history cleanly.
    let transcript = if options.prelude_messages.is_empty() {
        Vec::new()
    } else {
        let mut messages = options.prelude_messages.clone();
        messages.push(json!({ "role": "user", "content": user_text }));
        messages.push(json!({ "role": "assistant", "content": answer }));
        messages
    };

    Ok(OfficialAgentReport {
        answer,
        reasoning: None,
        streamed: false,
        model: "instant-local".to_string(),
        tool_calls: 1,
        rounds: 0,
        usage: TokenUsage::default(),
        transcript,
        working_memory: None,
    })
}

fn format_done(action: &InstantAction, is_en: bool) -> String {
    match action {
        InstantAction::Scroll { direction, .. } => match (direction, is_en) {
            (ScrollDirection::Down, false) => "已向下滚动。".to_string(),
            (ScrollDirection::Up, false) => "已向上滚动。".to_string(),
            (ScrollDirection::Down, true) => "Scrolled down.".to_string(),
            (ScrollDirection::Up, true) => "Scrolled up.".to_string(),
        },
        InstantAction::Press {
            zh_done, en_done, ..
        } => {
            if is_en {
                en_done.clone()
            } else {
                zh_done.clone()
            }
        }
        InstantAction::Open { app } => {
            if is_en {
                format!("Opened {app}.")
            } else {
                format!("已打开 {app}。")
            }
        }
        InstantAction::ClickCursor => {
            if is_en {
                "Clicked.".to_string()
            } else {
                "已点击。".to_string()
            }
        }
        InstantAction::Type { .. } => {
            if is_en {
                "Typed the text.".to_string()
            } else {
                "已输入文字。".to_string()
            }
        }
    }
}

fn format_failure(detail: &str, is_en: bool) -> String {
    let trimmed = detail.trim();
    if trimmed.is_empty() {
        if is_en {
            "Could not run that action right now.".to_string()
        } else {
            "刚才没能执行这个操作。".to_string()
        }
    } else if is_en {
        format!("Could not finish that action: {trimmed}")
    } else if trimmed
        .chars()
        .any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
    {
        trimmed.to_string()
    } else {
        format!("刚才没能执行这个操作：{trimmed}")
    }
}
