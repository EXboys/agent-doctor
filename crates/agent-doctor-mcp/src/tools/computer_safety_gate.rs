//! Local-user safety gate for external MCP callers (`agent-doctor mcp computer`).
//!
//! High-risk actions (payment, delete, external send, credential entry,
//! dangerous terminal commands) cannot be bypassed by a model-supplied
//! `confirm_risk: true` argument. They require explicit approval from the
//! person sitting at this computer via the running Agent Doctor desktop app.

use std::time::Duration;

use serde_json::{json, Value};

use super::computer::{ask_hand_with_timeout, last_computer_app, lookup_computer_target_label};

const CONFIRM_TIMEOUT: Duration = Duration::from_secs(120);

pub(super) fn enrich_for_safety_gate(args: &Value) -> Value {
    let mut out = args.clone();
    let last_app = last_computer_app().unwrap_or_default();
    if let Some(obj) = out.as_object_mut() {
        let missing_app = obj
            .get("app")
            .and_then(Value::as_str)
            .map(|s| s.trim().is_empty())
            .unwrap_or(true);
        if missing_app && !last_app.is_empty() {
            obj.insert("app".into(), json!(last_app));
        }
        let missing_label = obj
            .get("label")
            .and_then(Value::as_str)
            .map(|s| s.trim().is_empty())
            .unwrap_or(true);
        if missing_label {
            if let Some(refer) = obj
                .get("ref")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                if let Some(label) = lookup_computer_target_label(refer) {
                    obj.insert("label".into(), json!(label));
                }
            }
        }
        for (ref_key, label_key) in [("from_ref", "from_label"), ("to_ref", "to_label")] {
            let missing = obj
                .get(label_key)
                .and_then(Value::as_str)
                .map(|s| s.trim().is_empty())
                .unwrap_or(true);
            if missing {
                if let Some(refer) = obj
                    .get(ref_key)
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                {
                    if let Some(label) = lookup_computer_target_label(refer) {
                        obj.insert(label_key.into(), json!(label));
                    }
                }
            }
        }
        if let Some(steps) = obj.get_mut("steps").and_then(Value::as_array_mut) {
            for step in steps.iter_mut() {
                *step = enrich_for_safety_gate(step);
            }
        }
    }
    out
}

fn format_confirm_detail(tool_name: &str, reason_zh: &str, enriched: &Value) -> String {
    let app = enriched
        .get("app")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let target = enriched
        .get("label")
        .and_then(Value::as_str)
        .or_else(|| enriched.get("text").and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let mut lines = vec![format!(
        "外部助手请求执行高风险电脑操作（{reason_zh}）：{tool_name}"
    )];
    if let Some(app) = app {
        lines.push(format!("应用：{app}"));
    }
    if let Some(target) = target {
        lines.push(format!("目标：{target}"));
    }
    lines.push("只有在你确认要继续时再点「允许」。".to_string());
    lines.join("\n")
}

fn ask_desktop_user(title: &str, detail: &str) -> Result<bool, String> {
    let reply = ask_hand_with_timeout(
        "screen_confirm_risk",
        &json!({ "title": title, "detail": detail }),
        CONFIRM_TIMEOUT,
    )
    .map_err(|err| format!("{err:#}"))?;
    Ok(reply.get("approved").and_then(Value::as_bool) == Some(true))
}

/// Shared safety gate for external MCP callers (`agent-doctor mcp computer`).
/// Blocks payment, delete, external send, credential entry, and dangerous
/// terminal commands unless the person at this computer explicitly approves
/// them in the desktop confirmation dialog. Model-supplied `confirm_risk`
/// arguments are ignored.
pub(super) fn check_mcp_safety_gate(tool_name: &str, args: &Value) -> Result<(), String> {
    check_mcp_safety_gate_with(tool_name, args, ask_desktop_user)
}

pub(super) fn check_mcp_safety_gate_with<F>(
    tool_name: &str,
    args: &Value,
    ask_user: F,
) -> Result<(), String>
where
    F: FnOnce(&str, &str) -> Result<bool, String>,
{
    let enriched = enrich_for_safety_gate(args);
    let Some(finding) =
        agent_doctor_core::computer_safety::assess_screen_action(tool_name, &enriched)
    else {
        return Ok(());
    };
    let title = format!("需要你确认：{}", finding.reason_zh);
    let detail = format_confirm_detail(tool_name, finding.reason_zh, &enriched);
    match ask_user(&title, &detail) {
        Ok(true) => Ok(()),
        Ok(false) => Err(format!(
            "已拦截高风险操作（{}）：{}。用户未允许执行。",
            finding.reason_zh, tool_name
        )),
        Err(reason) => Err(format!(
            "已拦截高风险操作（{}）：{}。无法向这台电脑上的用户弹窗确认：{reason}",
            finding.reason_zh, tool_name
        )),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use serde_json::json;

    use super::check_mcp_safety_gate_with;

    #[test]
    fn high_risk_calls_cannot_be_bypassed_by_confirm_risk_arg() {
        let prompted = AtomicBool::new(false);
        let res = check_mcp_safety_gate_with(
            "screen_click",
            &json!({ "label": "立即支付", "confirm_risk": true }),
            |_, _| {
                prompted.store(true, Ordering::SeqCst);
                Ok(false)
            },
        );
        assert!(
            prompted.load(Ordering::SeqCst),
            "confirm_risk: true from model must still prompt local user"
        );
        assert!(res.is_err());
    }

    #[test]
    fn high_risk_calls_succeed_only_when_local_user_approves() {
        let res = check_mcp_safety_gate_with(
            "screen_click",
            &json!({ "label": "立即支付" }),
            |title, detail| {
                assert!(title.contains("需要你确认"));
                assert!(detail.contains("立即支付"));
                Ok(true)
            },
        );
        assert!(res.is_ok());

        let denied = check_mcp_safety_gate_with(
            "screen_menu",
            &json!({ "path": ["文件", "移到废纸篓"] }),
            |_, _| Ok(false),
        );
        assert!(denied.is_err());

        let unreachable = check_mcp_safety_gate_with(
            "screen_type",
            &json!({ "app": "Terminal", "text": "rm -rf /tmp/x" }),
            |_, _| Err("desktop closed".into()),
        );
        assert!(unreachable.is_err());
    }

    #[test]
    fn benign_calls_pass_without_prompting() {
        let prompted = AtomicBool::new(false);
        let res =
            check_mcp_safety_gate_with("screen_click", &json!({ "label": "搜索" }), |_, _| {
                prompted.store(true, Ordering::SeqCst);
                Ok(false)
            });
        assert!(res.is_ok());
        assert!(!prompted.load(Ordering::SeqCst));
    }
}
