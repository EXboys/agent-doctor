//! Fine-grained safety gate for computer-use actions.
//!
//! Shared between Agent Doctor's built-in Ask loop and the external MCP
//! computer server (`agent-doctor mcp computer`). Actions classified as
//! sending, deleting, paying, entering credentials, or running dangerous
//! terminal commands must stop for explicit confirmation.
//!
//! Uses linear substring / word-boundary matching (no backtracking regexes) to
//! stay immune to ReDoS and keep overhead well under a millisecond.
//!
//! Idea reference: `walidboulanouar/freefall` (`clients/brain/gate`, MIT).

use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RiskCategory {
    Payment,
    Delete,
    Send,
    Credential,
    TerminalDanger,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RiskFinding {
    pub category: RiskCategory,
    pub reason_zh: &'static str,
    pub reason_en: &'static str,
}

const PAYMENT_ZH: &[&str] = &[
    "立即支付",
    "确认支付",
    "去支付",
    "支付",
    "确认付款",
    "付款",
    "转账",
    "提交订单",
    "立即下单",
    "下单",
    "立即购买",
    "确认购买",
    "购买",
    "结算",
    "充值",
    "打赏",
    "扣款",
    "提现",
];
const PAYMENT_EN: &[&str] = &[
    "pay now",
    "confirm payment",
    "pay",
    "purchase",
    "checkout",
    "check out",
    "place order",
    "transfer",
    "buy now",
    "wire",
    "charge card",
    "withdraw",
];

const DELETE_ZH: &[&str] = &[
    "永久删除",
    "彻底删除",
    "确认删除",
    "删除",
    "移到废纸篓",
    "移至废纸篓",
    "清空废纸篓",
    "废纸篓",
    "回收站",
    "清空",
    "移除",
    "注销账号",
    "注销",
    "卸载",
    "格式化",
    "抹掉",
    "销毁",
];
const DELETE_EN: &[&str] = &[
    "delete forever",
    "delete",
    "move to trash",
    "empty trash",
    "trash",
    "recycle bin",
    "erase",
    "wipe",
    "uninstall",
    "format disk",
    "destroy",
    "remove permanently",
    "purge",
];

const SEND_ZH: &[&str] = &[
    "确认发送",
    "立即发送",
    "发送",
    "发给",
    "群发",
    "全部回复",
    "提交",
    "发布",
    "发表",
    "转发",
];
const SEND_EN: &[&str] = &[
    "send",
    "send now",
    "submit",
    "post",
    "publish",
    "reply all",
    "forward",
    "broadcast",
    "tweet",
];

const CREDENTIAL_ZH: &[&str] = &[
    "密码",
    "口令",
    "验证码",
    "私钥",
    "密钥",
    "令牌",
    "银行卡",
    "信用卡",
    "安全码",
    "身份证",
];
const CREDENTIAL_EN: &[&str] = &[
    "password",
    "passcode",
    "pin code",
    "otp",
    "one-time code",
    "verification code",
    "api key",
    "secret key",
    "private key",
    "access token",
    "credit card",
    "cvv",
    "cvc",
    "ssn",
];

const TERMINAL_APPS: &[&str] = &[
    "terminal",
    "iterm",
    "iterm2",
    "warp",
    "alacritty",
    "kitty",
    "ghostty",
    "wezterm",
    "hyper",
    "powershell",
    "pwsh",
    "cmd",
    "windows terminal",
    "终端",
];

const CHAT_APPS: &[&str] = &[
    "wechat",
    "微信",
    "wecom",
    "企业微信",
    "feishu",
    "lark",
    "飞书",
    "dingtalk",
    "钉钉",
    "slack",
    "discord",
    "telegram",
    "qq",
    "messages",
    "信息",
    "短信",
];

const TERMINAL_DANGER: &[&str] = &[
    "rm -rf",
    "rm -fr",
    "sudo ",
    "mkfs",
    "dd if=",
    "shutdown",
    "reboot",
    "chmod 777",
    "chmod -r 777",
    "chown -r",
    "curl | sh",
    "curl | bash",
    "| sh",
    "| bash",
    ":(){",
    "killall -9",
    "pkill -9",
    "> /dev/",
    "diskutil erase",
    "format c:",
    "del /f /s /q",
    "rd /s /q",
];

/// Assess a `screen_*` tool call for high-risk actions that warrant an explicit
/// confirmation prompt even inside an already-approved `ScreenTask` or MCP call.
pub fn assess_screen_action(tool: &str, args: &Value) -> Option<RiskFinding> {
    if tool == "screen_batch" {
        let default_app = args.get("app").and_then(Value::as_str).unwrap_or("");
        let steps = args.get("steps").and_then(Value::as_array)?;
        for step in steps {
            let action = step.get("action").and_then(Value::as_str).unwrap_or("");
            let mapped = match action {
                "click" => "screen_click",
                "type" => "screen_type",
                "press" => "screen_press",
                "set" => "screen_set",
                "drag" => "screen_drag",
                _ => continue,
            };
            let mut step_args = step.clone();
            if !default_app.is_empty()
                && step_args
                    .get("app")
                    .and_then(Value::as_str)
                    .map(|s| s.trim().is_empty())
                    .unwrap_or(true)
            {
                if let Some(obj) = step_args.as_object_mut() {
                    obj.insert("app".into(), json!(default_app));
                }
            }
            if let Some(found) = assess_screen_action(mapped, &step_args) {
                return Some(found);
            }
        }
        return None;
    }

    let app = args.get("app").and_then(Value::as_str).unwrap_or("");
    let label = args.get("label").and_then(Value::as_str).unwrap_or("");
    let text = args.get("text").and_then(Value::as_str).unwrap_or("");
    let key = args.get("key").and_then(Value::as_str).unwrap_or("");
    let menu_path: String = args
        .get("path")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default();

    match tool {
        "screen_press" => {
            if let Some(f) = assess_key_chord(key) {
                return Some(f);
            }
            let norm = key.trim().to_ascii_lowercase();
            if is_chat_app(app) && matches!(norm.as_str(), "enter" | "return") {
                return Some(finding(RiskCategory::Send));
            }
            None
        }
        "screen_type" => {
            if is_terminal_app(app) || looks_like_shell_danger(text) {
                if let Some(f) = assess_terminal_text(text) {
                    return Some(f);
                }
            }
            if is_chat_app(app) && (text.contains('\n') || text.contains('\r')) {
                return Some(finding(RiskCategory::Send));
            }
            if matches_category(label, CREDENTIAL_ZH, CREDENTIAL_EN) {
                return Some(finding(RiskCategory::Credential));
            }
            None
        }
        "screen_set" => {
            if matches_category(label, CREDENTIAL_ZH, CREDENTIAL_EN) {
                return Some(finding(RiskCategory::Credential));
            }
            if is_terminal_app(app) {
                if let Some(f) = assess_terminal_text(text) {
                    return Some(f);
                }
            }
            None
        }
        "screen_click" | "screen_click_label" | "screen_menu" => {
            let surface = if !label.is_empty() {
                label
            } else if !menu_path.is_empty() {
                &menu_path
            } else {
                ""
            };
            if surface.is_empty() {
                return None;
            }
            // Highest severity first.
            if matches_category(surface, PAYMENT_ZH, PAYMENT_EN) {
                return Some(finding(RiskCategory::Payment));
            }
            if matches_category(surface, DELETE_ZH, DELETE_EN) {
                return Some(finding(RiskCategory::Delete));
            }
            if matches_category(surface, CREDENTIAL_ZH, CREDENTIAL_EN) {
                return Some(finding(RiskCategory::Credential));
            }
            if matches_category(surface, SEND_ZH, SEND_EN) {
                return Some(finding(RiskCategory::Send));
            }
            None
        }
        "screen_drag" => {
            let to_label = args.get("to_label").and_then(Value::as_str).unwrap_or("");
            let from_label = args.get("from_label").and_then(Value::as_str).unwrap_or("");
            for surface in [to_label, label, from_label] {
                if surface.trim().is_empty() {
                    continue;
                }
                if matches_category(surface, PAYMENT_ZH, PAYMENT_EN) {
                    return Some(finding(RiskCategory::Payment));
                }
                if matches_category(surface, DELETE_ZH, DELETE_EN) {
                    return Some(finding(RiskCategory::Delete));
                }
                if matches_category(surface, CREDENTIAL_ZH, CREDENTIAL_EN) {
                    return Some(finding(RiskCategory::Credential));
                }
                if matches_category(surface, SEND_ZH, SEND_EN) {
                    return Some(finding(RiskCategory::Send));
                }
            }
            None
        }
        _ => None,
    }
}

pub fn assess_terminal_text(text: &str) -> Option<RiskFinding> {
    let lower = text.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }
    if TERMINAL_DANGER.iter().any(|pat| lower.contains(pat)) {
        return Some(finding(RiskCategory::TerminalDanger));
    }
    None
}

fn looks_like_shell_danger(text: &str) -> bool {
    let lower = text.trim().to_ascii_lowercase();
    lower.starts_with("rm -rf")
        || lower.starts_with("rm -fr")
        || lower.starts_with("sudo ")
        || lower.starts_with("diskutil erase")
        || lower.starts_with("dd if=")
}

fn assess_key_chord(spec: &str) -> Option<RiskFinding> {
    let lower = spec.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }
    let parts: Vec<&str> = lower.split('+').map(str::trim).collect();
    let has_cmd_or_ctrl = parts
        .iter()
        .any(|p| matches!(*p, "command" | "cmd" | "meta" | "control" | "ctrl"));
    if !has_cmd_or_ctrl {
        return None;
    }
    if parts.iter().any(|p| matches!(*p, "enter" | "return")) {
        return Some(finding(RiskCategory::Send));
    }
    if parts
        .iter()
        .any(|p| matches!(*p, "backspace" | "delete" | "del" | "bksp"))
    {
        return Some(finding(RiskCategory::Delete));
    }
    None
}

fn is_terminal_app(app: &str) -> bool {
    let norm = app
        .trim()
        .trim_end_matches(".app")
        .trim_end_matches(".exe")
        .to_ascii_lowercase();
    !norm.is_empty() && TERMINAL_APPS.contains(&norm.as_str())
}

fn is_chat_app(app: &str) -> bool {
    let norm = app
        .trim()
        .trim_end_matches(".app")
        .trim_end_matches(".exe")
        .to_ascii_lowercase();
    !norm.is_empty() && CHAT_APPS.contains(&norm.as_str())
}

fn matches_category(text: &str, zh_list: &[&str], en_list: &[&str]) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }
    if zh_list.iter().any(|kw| trimmed.contains(kw)) {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    en_list.iter().any(|kw| contains_ascii_phrase(&lower, kw))
}

fn contains_ascii_phrase(haystack: &str, needle: &str) -> bool {
    let bytes = haystack.as_bytes();
    let nlen = needle.len();
    let mut start = 0;
    while let Some(pos) = haystack[start..].find(needle) {
        let idx = start + pos;
        let left_ok = idx == 0 || !bytes[idx - 1].is_ascii_alphanumeric();
        let right_idx = idx + nlen;
        let right_ok = right_idx >= bytes.len() || !bytes[right_idx].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        start = idx + 1;
    }
    false
}

fn finding(category: RiskCategory) -> RiskFinding {
    match category {
        RiskCategory::Payment => RiskFinding {
            category,
            reason_zh: "涉及付款或下单",
            reason_en: "involves a payment or purchase",
        },
        RiskCategory::Delete => RiskFinding {
            category,
            reason_zh: "涉及删除或清空内容",
            reason_en: "involves deleting or clearing content",
        },
        RiskCategory::Send => RiskFinding {
            category,
            reason_zh: "涉及对外发送或提交",
            reason_en: "involves sending or submitting externally",
        },
        RiskCategory::Credential => RiskFinding {
            category,
            reason_zh: "涉及密码或敏感凭据",
            reason_en: "involves a password or sensitive credential",
        },
        RiskCategory::TerminalDanger => RiskFinding {
            category,
            reason_zh: "涉及高危终端命令",
            reason_en: "involves a potentially destructive terminal command",
        },
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn flags_high_risk_labels_and_chords() {
        assert_eq!(
            assess_screen_action("screen_click_label", &json!({ "label": "立即支付" }))
                .map(|f| f.category),
            Some(RiskCategory::Payment)
        );
        assert_eq!(
            assess_screen_action("screen_click", &json!({ "label": "Delete forever" }))
                .map(|f| f.category),
            Some(RiskCategory::Delete)
        );
        assert_eq!(
            assess_screen_action("screen_click_label", &json!({ "label": "发送" }))
                .map(|f| f.category),
            Some(RiskCategory::Send)
        );
        assert_eq!(
            assess_screen_action("screen_set", &json!({ "label": "Password", "text": "x" }))
                .map(|f| f.category),
            Some(RiskCategory::Credential)
        );
        assert_eq!(
            assess_screen_action("screen_press", &json!({ "key": "command+enter" }))
                .map(|f| f.category),
            Some(RiskCategory::Send)
        );
        assert_eq!(
            assess_screen_action("screen_press", &json!({ "app": "微信", "key": "return" }))
                .map(|f| f.category),
            Some(RiskCategory::Send)
        );
        assert_eq!(
            assess_screen_action("screen_type", &json!({ "app": "WeChat", "text": "你好\n" }))
                .map(|f| f.category),
            Some(RiskCategory::Send)
        );
        assert_eq!(
            assess_screen_action("screen_press", &json!({ "app": "Notes", "key": "return" })),
            None
        );
        assert_eq!(
            assess_screen_action("screen_press", &json!({ "key": "cmd+backspace" }))
                .map(|f| f.category),
            Some(RiskCategory::Delete)
        );
        assert_eq!(
            assess_screen_action(
                "screen_type",
                &json!({ "app": "Terminal", "text": "rm -rf /tmp/x" })
            )
            .map(|f| f.category),
            Some(RiskCategory::TerminalDanger)
        );
        assert_eq!(
            assess_screen_action("screen_menu", &json!({ "path": ["文件", "移到废纸篓"] }))
                .map(|f| f.category),
            Some(RiskCategory::Delete)
        );
        assert_eq!(
            assess_screen_action(
                "screen_batch",
                &json!({
                    "app": "微信",
                    "steps": [
                        { "action": "type", "text": "hello" },
                        { "action": "press", "key": "return" }
                    ]
                })
            )
            .map(|f| f.category),
            Some(RiskCategory::Send)
        );
        assert_eq!(
            assess_screen_action(
                "screen_drag",
                &json!({ "from_label": "draft.txt", "to_label": "废纸篓" })
            )
            .map(|f| f.category),
            Some(RiskCategory::Delete)
        );
        assert_eq!(
            assess_screen_action(
                "screen_drag",
                &json!({ "from_label": "report.pdf", "to_label": "Trash" })
            )
            .map(|f| f.category),
            Some(RiskCategory::Delete)
        );
    }

    #[test]
    fn allows_benign_labels_and_decoy_substrings() {
        for (tool, args) in [
            ("screen_click_label", json!({ "label": "搜索" })),
            ("screen_click_label", json!({ "label": "设置" })),
            ("screen_click_label", json!({ "label": "Cancel" })),
            ("screen_click_label", json!({ "label": "Payload" })),
            ("screen_click_label", json!({ "label": "Postman" })),
            ("screen_click_label", json!({ "label": "Sender" })),
            ("screen_press", json!({ "key": "command+c" })),
            (
                "screen_type",
                json!({ "app": "Notes", "text": "hello world" }),
            ),
        ] {
            assert_eq!(
                assess_screen_action(tool, &args),
                None,
                "should not flag benign action: {tool} {args}"
            );
        }
    }
}
