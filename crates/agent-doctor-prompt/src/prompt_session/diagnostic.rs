//! Shared runtime diagnostic classification, secret redaction, and reason extraction.
//!
//! All ask adapters route raw runtime stderr/error output through this module so
//! noise filtering, transient-error detection, auth classification, secret
//! redaction, and plain-language Chinese summaries follow one consistent pipeline
//! (see `docs/zh-CN/chat-experience.md`).

use super::util::{is_general_runtime_stderr_noise, is_runtime_log_line, strip_log_ansi};

const DEFAULT_REASON_MAX_CHARS: usize = 480;

pub(crate) const AGY_NEEDS_LOGIN: &str =
    "Antigravity 还没登录。先用自己的 Google 账号登录，再回到这里问。";
const AGY_AUTH_REFRESH_TRANSIENT: &str =
    "检测到本机已登录 Antigravity，但这次刷新登录状态失败。请检查网络或代理设置后重试。";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeDiagnosticKind {
    Noise,
    TransientRecoverable,
    AuthRefreshTransient,
    AuthRequired,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeDiagnostic {
    pub kind: RuntimeDiagnosticKind,
    pub plain_message: String,
    pub detail: String,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct DiagnosticContext<'a> {
    pub runtime: &'a str,
    pub has_local_login: Option<bool>,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
}

/// Unified 6-step pipeline: strip ANSI -> filter noise -> classify -> extract reason -> redact -> summarize.
pub fn classify_runtime_output(raw: &str, ctx: &DiagnosticContext<'_>) -> RuntimeDiagnostic {
    let cleaned = strip_log_ansi(raw);
    let meaningful_lines: Vec<&str> = cleaned
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !is_runtime_noise_for(ctx.runtime, line))
        .collect();
    let detail = redact_runtime_log(&cleaned).trim().to_string();
    let exit_failed = ctx.exit_code.is_some_and(|code| code != 0);
    let kind = if meaningful_lines.is_empty() {
        if ctx.timed_out || exit_failed {
            RuntimeDiagnosticKind::Failed
        } else {
            RuntimeDiagnosticKind::Noise
        }
    } else if meaningful_lines
        .iter()
        .any(|line| has_real_failure_keyword(line))
    {
        RuntimeDiagnosticKind::Failed
    } else if meaningful_lines
        .iter()
        .any(|line| is_auth_required_line(ctx.runtime, line))
    {
        if ctx.has_local_login == Some(true) {
            RuntimeDiagnosticKind::AuthRefreshTransient
        } else {
            RuntimeDiagnosticKind::AuthRequired
        }
    } else if !ctx.timed_out
        && !exit_failed
        && meaningful_lines
            .iter()
            .all(|line| is_transient_recoverable_line(ctx.runtime, line))
    {
        RuntimeDiagnosticKind::TransientRecoverable
    } else {
        RuntimeDiagnosticKind::Failed
    };

    let reason = if kind == RuntimeDiagnosticKind::Noise {
        None
    } else {
        extract_readable_reason(&meaningful_lines.join("\n"), DEFAULT_REASON_MAX_CHARS)
    };
    let plain_message = build_plain_message(kind, ctx, reason.as_deref());

    RuntimeDiagnostic {
        kind,
        plain_message,
        detail,
        reason,
    }
}

fn build_plain_message(
    kind: RuntimeDiagnosticKind,
    ctx: &DiagnosticContext<'_>,
    reason: Option<&str>,
) -> String {
    match kind {
        RuntimeDiagnosticKind::Noise => String::new(),
        RuntimeDiagnosticKind::TransientRecoverable => {
            "网络或服务暂时波动，运行时正在自动重试。".to_string()
        }
        RuntimeDiagnosticKind::AuthRequired => {
            if ctx.runtime == "antigravity" {
                AGY_NEEDS_LOGIN.to_string()
            } else {
                "当前助手还没登录，请先完成登录后再试。".to_string()
            }
        }
        RuntimeDiagnosticKind::AuthRefreshTransient => {
            if ctx.runtime == "antigravity" {
                AGY_AUTH_REFRESH_TRANSIENT.to_string()
            } else {
                "检测到本机已有登录记录，但这次刷新登录状态失败。请检查网络或代理设置后重试。"
                    .to_string()
            }
        }
        RuntimeDiagnosticKind::Failed => {
            let prefix = if ctx.timed_out {
                "这一轮超时了".to_string()
            } else if let Some(code) = ctx.exit_code.filter(|code| *code != 0) {
                format!("这一轮没有完成（退出码 {code}）")
            } else {
                "这一轮没有完成".to_string()
            };
            match reason {
                Some(r) if !r.is_empty() => format!("{prefix}：{r}"),
                _ => format!("{prefix}。详情在下面的运行记录里。"),
            }
        }
    }
}

fn has_real_failure_keyword(line: &str) -> bool {
    let lower = strip_log_ansi(line).to_ascii_lowercase();
    lower.contains("exhausted")
        || lower.contains("unauthorized")
        || lower.contains("forbidden")
        || lower.contains("permission denied")
}

fn is_auth_required_line(_runtime: &str, line: &str) -> bool {
    let lower = strip_log_ansi(line).to_ascii_lowercase();
    lower.contains("authentication required")
        || lower.contains("not logged in")
        || lower.contains("login required")
}

fn is_transient_recoverable_line(_runtime: &str, line: &str) -> bool {
    is_codex_transient_recoverable_line(line)
}

/// Self-healing Codex app-server stderr lines that should not surface as errors
/// unless paired with a real failure keyword.
pub(crate) fn is_codex_transient_recoverable_line(line: &str) -> bool {
    let cleaned = strip_log_ansi(line);
    let trimmed = cleaned.trim();
    if trimmed.is_empty() || has_real_failure_keyword(trimmed) {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    (lower.contains("codex_models_manager") && lower.contains("refresh timed out"))
        || (lower.contains("responses_websocket") && lower.contains("reconnecting"))
}

/// Per-runtime pure noise rule table (excludes transient-recoverable lines so
/// `classify_runtime_output` can distinguish `Noise` vs `TransientRecoverable`).
pub(crate) fn is_runtime_noise_for(runtime: &str, line: &str) -> bool {
    let cleaned = strip_log_ansi(line);
    if is_general_runtime_stderr_noise(&cleaned) {
        return true;
    }
    match runtime {
        "hermes" => is_hermes_stderr_noise(&cleaned),
        "openclaw" => is_openclaw_stderr_noise(&cleaned),
        "zcode" => is_zcode_refresh_note(&cleaned),
        _ => false,
    }
}

pub(crate) fn is_zcode_refresh_note(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.starts_with("ZCode Built-in ") && !trimmed.contains("刷新失败")
}

pub(crate) fn is_hermes_stderr_noise(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return true;
    }
    if trimmed.to_ascii_lowercase().starts_with("session_id:") {
        return true;
    }
    let mut body = trimmed;
    for prefix in ["↻", "⚠", "⚠️"] {
        if let Some(rest) = body.strip_prefix(prefix) {
            body = rest.trim();
        }
    }
    let lower = body.to_ascii_lowercase();
    if lower.contains("resumed session") || lower.starts_with("resume this session") {
        return true;
    }
    // Embedded-agent diagnostics. A dropped connection is retried; the reply
    // still arrives. These lines are not something to show in the chat.
    if lower.starts_with("[agent/embedded]")
        || lower.contains("preserved orphaned user message")
        || lower.contains("network connection was interrupted")
        || lower.contains("transient same-model retry")
    {
        return true;
    }
    if trimmed.starts_with("⚠") || trimmed.starts_with("⚠️") {
        // Auxiliary / compression notices are not actionable Ask errors.
        if trimmed.contains("auxiliary") || trimmed.contains("OPENROUTER") {
            return true;
        }
    }
    false
}

pub(crate) fn is_openclaw_stderr_noise(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    // Gateway secret lookup falls back to local files. The reply still arrives;
    // the multi-line notice is not an Ask failure.
    // It reads like a connection failure, so a failed turn must not be blamed on it.
    lower.starts_with("[secrets]")
        || lower.contains("secrets.resolve unavailable")
        || lower.contains("resolved command secrets locally")
        || lower.contains("openclaw gateway run")
        || lower.contains("openclaw gateway status")
        || lower.starts_with("gateway target:")
        || lower.starts_with("source: local loopback")
        || lower.starts_with("bind: loopback")
        || (lower.starts_with("config:") && lower.contains("openclaw.json"))
}

/// Extract the first readable business reason from raw output, skipping JSON
/// fragments, runtime log chrome, and noise, then redacting secrets and
/// truncating to `max_chars`.
pub(crate) fn extract_readable_reason(raw: &str, max_chars: usize) -> Option<String> {
    let cleaned = strip_log_ansi(raw);
    for line in cleaned.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || is_general_runtime_stderr_noise(trimmed)
            || is_runtime_log_line(trimmed)
            || is_json_fragment_line(trimmed)
        {
            continue;
        }
        let redacted = redact_runtime_log(trimmed);
        let redacted = redacted.trim();
        if redacted.is_empty() {
            continue;
        }
        return Some(truncate_chars(redacted, max_chars));
    }
    None
}

fn is_json_fragment_line(trimmed: &str) -> bool {
    if trimmed.contains("\\\"") {
        return true;
    }
    let Some(first) = trimmed.chars().next() else {
        return true;
    };
    match first {
        '{' | '}' | ']' | '"' => true,
        '[' => !is_err_code_prefixed_line(trimmed),
        _ => false,
    }
}

/// Keep `[ERR_CODE] message`-style lines while rejecting JSON arrays and bare `[`.
fn is_err_code_prefixed_line(trimmed: &str) -> bool {
    let Some(rest) = trimmed.strip_prefix('[') else {
        return false;
    };
    let Some((code, after)) = rest.split_once(']') else {
        return false;
    };
    let code = code.trim();
    let after = after.trim();
    !code.is_empty()
        && !after.is_empty()
        && code
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ':' | '.'))
        && code.chars().any(|c| c.is_ascii_alphabetic())
        && !after.starts_with('{')
        && !after.starts_with('[')
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        format!("{}…", text.chars().take(max_chars).collect::<String>())
    }
}

/// Strip color codes and hide secrets. The original stays in the collapsed log.
pub(crate) fn redact_runtime_log(raw: &str) -> String {
    let cleaned = strip_log_ansi(raw);
    let mut out = String::with_capacity(cleaned.len());
    for token in cleaned.split_inclusive(|ch: char| ch.is_whitespace()) {
        let trimmed = token.trim_end();
        let gap = &token[trimmed.len()..];
        if looks_like_secret(trimmed) {
            out.push_str("[已隐藏]");
            out.push_str(gap);
        } else {
            out.push_str(token);
        }
    }
    out
}

pub(crate) fn looks_like_secret(token: &str) -> bool {
    let value = token.trim_matches(|ch: char| matches!(ch, '"' | '\'' | ',' | ';' | ')' | '('));
    if value.len() < 16 {
        return false;
    }
    let lower = value.to_ascii_lowercase();
    lower.starts_with("sk-")
        || lower.starts_with("bearer")
        || (value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
            && value.chars().any(|ch| ch.is_ascii_digit())
            && value.chars().any(|ch| ch.is_ascii_alphabetic())
            && value.len() >= 32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_transient_recoverable_lines_classify_and_respect_real_failures() {
        let ctx = DiagnosticContext {
            runtime: "codex",
            ..Default::default()
        };
        for line in [
            "2026-12-30T10:00:00Z WARN codex_models_manager: model catalog refresh timed out after 5s",
            "2026-12-30T10:00:01Z WARN responses_websocket: connection dropped, reconnecting (attempt 2)",
        ] {
            assert_eq!(classify_runtime_output(line, &ctx).kind, RuntimeDiagnosticKind::TransientRecoverable);
            assert!(is_codex_transient_recoverable_line(line));
        }
        for line in [
            "codex_models_manager: refresh timed out: 401 unauthorized",
            "responses_websocket: reconnecting failed, quota exhausted",
        ] {
            assert_eq!(
                classify_runtime_output(line, &ctx).kind,
                RuntimeDiagnosticKind::Failed
            );
            assert!(!is_codex_transient_recoverable_line(line));
        }
    }

    #[test]
    fn antigravity_authentication_required_distinguishes_local_login() {
        let mk = |has_local_login| DiagnosticContext {
            runtime: "antigravity",
            has_local_login,
            ..Default::default()
        };
        let logged_in = classify_runtime_output("Authentication required", &mk(Some(true)));
        assert_eq!(logged_in.kind, RuntimeDiagnosticKind::AuthRefreshTransient);
        assert_ne!(logged_in.plain_message, AGY_NEEDS_LOGIN);
        assert!(logged_in.plain_message.contains("已登录"));
        let not_logged_in = classify_runtime_output("Authentication required", &mk(Some(false)));
        assert_eq!(not_logged_in.kind, RuntimeDiagnosticKind::AuthRequired);
        assert_eq!(not_logged_in.plain_message, AGY_NEEDS_LOGIN);
    }

    #[test]
    fn zcode_failure_extracts_business_reason_and_skips_json_fragments() {
        let raw = concat!(
            "{\"type\":\"turn.\n",
            "\"}\n",
            "[\"truncated\"]\n",
            "payload: {\\\"key\\\":\\\"val\\\"}\n",
            "[ERR_RATE_LIMIT] 上游模型请求超限，请稍后重试\n",
            "trailing detail"
        );
        let diag = classify_runtime_output(
            raw,
            &DiagnosticContext {
                runtime: "zcode",
                has_local_login: None,
                exit_code: Some(1),
                timed_out: false,
            },
        );
        assert_eq!(diag.kind, RuntimeDiagnosticKind::Failed);
        assert_eq!(
            diag.reason.as_deref(),
            Some("[ERR_RATE_LIMIT] 上游模型请求超限，请稍后重试")
        );
        assert!(diag
            .plain_message
            .contains("[ERR_RATE_LIMIT] 上游模型请求超限，请稍后重试"));
        assert!(!diag.plain_message.contains("{\"type\""));
        assert!(!diag.plain_message.contains("\"}"));
    }

    #[test]
    fn redacts_secrets_and_strips_ansi_before_classification() {
        let raw = "\u{1b}[31mERROR\u{1b}[0m invalid key sk-abcdefghijklmnopqrstuvwxyz1234";
        let diag = classify_runtime_output(
            raw,
            &DiagnosticContext {
                runtime: "zcode",
                ..Default::default()
            },
        );
        assert_eq!(diag.kind, RuntimeDiagnosticKind::Failed);
        assert!(!diag.detail.contains("[31m"));
        assert!(!diag.detail.contains("sk-abcdefghijklmnopqrstuvwxyz1234"));
        assert!(diag.detail.contains("[已隐藏]"));
        assert!(!diag
            .plain_message
            .contains("sk-abcdefghijklmnopqrstuvwxyz1234"));

        let ansi_transient =
            "\u{1b}[33mWARN\u{1b}[0m responses_websocket: reconnecting after idle disconnect";
        let transient = classify_runtime_output(
            ansi_transient,
            &DiagnosticContext {
                runtime: "codex",
                ..Default::default()
            },
        );
        assert_eq!(transient.kind, RuntimeDiagnosticKind::TransientRecoverable);
    }

    #[test]
    fn openclaw_and_hermes_noise_samples_classify_as_noise() {
        let openclaw_notice = "[secrets] agent: gateway secrets.resolve unavailable (Gateway not reachable at ws://127.0.0.1:18789 (ECONNREFUSED).\n\
Start it with `openclaw gateway run` or check `openclaw gateway status`.\n\
Gateway target: ws://127.0.0.1:18789\n\
Source: local loopback\n\
Config: /Users/airlu/.openclaw/openclaw.json\n\
Bind: loopback); resolved command secrets locally.";
        let oc_diag = classify_runtime_output(
            openclaw_notice,
            &DiagnosticContext {
                runtime: "openclaw",
                ..Default::default()
            },
        );
        assert_eq!(oc_diag.kind, RuntimeDiagnosticKind::Noise);
        assert!(oc_diag.plain_message.is_empty());

        let hermes_notice = concat!(
            "↻ Resumed session 20260814_223955_a98b96 'Response style' (4 user messages)\n",
            "[agent/embedded] transient same-model retry 1/8 for personal/deepseek-v4-flash reason=timeout: delayMs=1412\n",
            "[agent/embedded] Preserved orphaned user message without removing the active session leaf."
        );
        let hermes_diag = classify_runtime_output(
            hermes_notice,
            &DiagnosticContext {
                runtime: "hermes",
                ..Default::default()
            },
        );
        assert_eq!(hermes_diag.kind, RuntimeDiagnosticKind::Noise);
        assert!(hermes_diag.plain_message.is_empty());
    }
}
