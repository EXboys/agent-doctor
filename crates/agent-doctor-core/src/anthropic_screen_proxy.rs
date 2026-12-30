//! Loopback HTTP/1.1 forward proxy for Anthropic Messages requests sent by
//! external runtimes (e.g. Claude Code) during computer-use sessions.
//!
//! External runtimes keep every earlier `screen_snapshot` image in their
//! conversation history. On models/gateways without image prompt caching, each
//! new turn re-prefills all accumulated screenshots and latency grows rapidly.
//! This proxy applies four targeted rules to `POST .../messages` JSON bodies:
//!
//! 1. Keep the 2 most recent screen images (current + previous). They come
//!    from `screen_snapshot` and from actions that return the window afterwards.
//! 2. Only prune `image` blocks inside `tool_result` entries paired with a
//!    screen `tool_use`. Never touch user-uploaded images or `Read`.
//! 3. Replace pruned `image` blocks with a short text placeholder while keeping
//!    the surrounding `tool_result` text (`front app`, `@eN` controls, etc.).
//! 4. Prune only when the count exceeds the threshold (`> 2` by default; `> 4`
//!    once a model has been observed returning prompt-cache hits/creations so
//!    cached prefixes are pruned in batches rather than every turn).

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::Duration;

use reqwest::blocking::Client;
use reqwest::header::{HeaderName, HeaderValue};
use serde_json::{json, Value};

const KEEP_RECENT_SCREENSHOTS: usize = 2;
const TRIGGER_OVER_DEFAULT: usize = 2;
const TRIGGER_OVER_CACHED: usize = 4;
const OMITTED_PLACEHOLDER: &str = "[earlier screenshot omitted; text above kept]";
const MAX_PRUNE_BODY_BYTES: usize = 32 * 1024 * 1024;
const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(30);

struct ProxyState {
    upstream: String,
    client: Client,
    /// Tracks models that reported `cache_read_input_tokens > 0` or
    /// `cache_creation_input_tokens > 0` so we batch-prune them less often.
    cached_models: Mutex<HashSet<String>>,
}

static PROXIES: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();

/// Start (or reuse) a loopback proxy bound to `127.0.0.1` for `upstream_base`.
///
/// Reusing the same local port per upstream URL keeps Claude Code's `--settings`
/// hash and warm-session fingerprint deterministic across turns.
/// Returns `None` if `upstream_base` is not an `http(s)` URL or binding fails.
pub fn ensure_anthropic_screen_proxy(upstream_base: &str) -> Option<String> {
    let normalized = upstream_base.trim().trim_end_matches('/');
    if !normalized.starts_with("http://") && !normalized.starts_with("https://") {
        return None;
    }
    let map = PROXIES.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = map.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(local) = guard.get(normalized) {
        return Some(local.clone());
    }
    let listener = TcpListener::bind(("127.0.0.1", 0)).ok()?;
    let addr = listener.local_addr().ok()?;
    let client = Client::builder()
        .no_gzip()
        .timeout(None)
        .connect_timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .ok()?;
    let state = Arc::new(ProxyState {
        upstream: normalized.to_string(),
        client,
        cached_models: Mutex::new(HashSet::new()),
    });
    thread::Builder::new()
        .name("anthropic-screen-proxy".into())
        .spawn(move || accept_loop(listener, state))
        .ok()?;
    let local = format!("http://{addr}");
    guard.insert(normalized.to_string(), local.clone());
    Some(local)
}

fn accept_loop(listener: TcpListener, state: Arc<ProxyState>) {
    for incoming in listener.incoming() {
        let Ok(stream) = incoming else {
            break;
        };
        let state = Arc::clone(&state);
        let _ = thread::Builder::new()
            .name("anthropic-screen-conn".into())
            .spawn(move || handle_connection(stream, &state));
    }
}

fn handle_connection(stream: TcpStream, state: &ProxyState) {
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(HEADER_READ_TIMEOUT));
    let mut writer = match stream.try_clone() {
        Ok(w) => w,
        Err(_) => return,
    };
    let mut reader = BufReader::new(stream);

    let mut request_line = String::new();
    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
        return;
    }
    let parts: Vec<&str> = request_line
        .trim_end_matches(['\r', '\n'])
        .split_whitespace()
        .collect();
    if parts.len() < 2 {
        let _ = write_simple_error(&mut writer, 400, "Bad Request");
        return;
    }
    let method = parts[0].to_string();
    let target = parts[1].to_string();

    let mut headers: Vec<(String, String)> = Vec::new();
    let mut content_length: Option<usize> = None;
    let mut is_chunked = false;
    let mut expect_continue = false;
    let mut content_type = String::new();
    let mut has_content_encoding = false;

    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        let Some((name, value)) = trimmed.split_once(':') else {
            continue;
        };
        let name = name.trim().to_string();
        let value = value.trim().to_string();
        let lower = name.to_ascii_lowercase();
        match lower.as_str() {
            "content-length" => content_length = value.parse::<usize>().ok(),
            "transfer-encoding" if value.to_ascii_lowercase().contains("chunked") => {
                is_chunked = true;
            }
            "expect" if value.eq_ignore_ascii_case("100-continue") => expect_continue = true,
            "content-type" => content_type = value.clone(),
            "content-encoding" if !value.eq_ignore_ascii_case("identity") => {
                has_content_encoding = true;
            }
            _ => {}
        }
        headers.push((name, value));
    }

    if expect_continue {
        let _ = writer.write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
        let _ = writer.flush();
    }

    let body = if is_chunked {
        match read_chunked_body(&mut reader) {
            Ok(b) => b,
            Err(_) => {
                let _ = write_simple_error(&mut writer, 400, "Invalid chunked body");
                return;
            }
        }
    } else if let Some(len) = content_length {
        let mut buf = vec![0u8; len];
        if reader.read_exact(&mut buf).is_err() {
            return;
        }
        buf
    } else {
        Vec::new()
    };

    let path_only = target.split('?').next().unwrap_or(&target);
    let is_messages_post = method.eq_ignore_ascii_case("POST")
        && path_only.ends_with("/messages")
        && content_type
            .to_ascii_lowercase()
            .contains("application/json")
        && !has_content_encoding
        && body.len() <= MAX_PRUNE_BODY_BYTES;

    let mut request_model: Option<String> = None;
    let out_body = if is_messages_post {
        maybe_prune_request_body(&body, state, &mut request_model).unwrap_or(body)
    } else {
        body
    };

    let req_method = match reqwest::Method::from_bytes(method.as_bytes()) {
        Ok(m) => m,
        Err(_) => {
            let _ = write_simple_error(&mut writer, 400, "Bad Method");
            return;
        }
    };
    let upstream_url = if target.starts_with('/') {
        format!("{}{}", state.upstream, target)
    } else {
        format!("{}/{}", state.upstream, target)
    };

    let mut req = state.client.request(req_method, &upstream_url);
    for (name, value) in &headers {
        let lower = name.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "host"
                | "content-length"
                | "transfer-encoding"
                | "connection"
                | "keep-alive"
                | "proxy-connection"
                | "expect"
                | "accept-encoding"
        ) {
            continue;
        }
        if let (Ok(hn), Ok(hv)) = (
            HeaderName::from_bytes(name.as_bytes()),
            HeaderValue::from_str(value),
        ) {
            req = req.header(hn, hv);
        }
    }
    if !out_body.is_empty() {
        req = req.body(out_body);
    }

    let mut resp = match req.send() {
        Ok(r) => r,
        Err(err) => {
            let _ = write_simple_error(&mut writer, 502, &format!("Upstream error: {err}"));
            return;
        }
    };

    let status = resp.status();
    let reason = status.canonical_reason().unwrap_or("");
    let mut head = format!("HTTP/1.1 {} {}\r\n", status.as_u16(), reason);
    for (name, value) in resp.headers() {
        let lower = name.as_str().to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "transfer-encoding" | "content-length" | "connection" | "keep-alive"
        ) {
            continue;
        }
        if let Ok(v) = value.to_str() {
            head.push_str(&format!("{}: {}\r\n", name.as_str(), v));
        }
    }
    let has_body = !status.is_informational() && status.as_u16() != 204 && status.as_u16() != 304;
    if !has_body {
        head.push_str("connection: close\r\n\r\n");
        let _ = writer.write_all(head.as_bytes());
        let _ = writer.flush();
        return;
    }
    head.push_str("transfer-encoding: chunked\r\nconnection: close\r\n\r\n");
    if writer.write_all(head.as_bytes()).is_err() {
        return;
    }
    let _ = writer.flush();

    let mut buf = [0u8; 8192];
    let mut cache_checked = request_model.is_none();
    let mut probe_tail = String::new();
    loop {
        match resp.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if !cache_checked {
                    if let Some(model) = request_model.as_deref() {
                        if let Ok(text) = std::str::from_utf8(&buf[..n]) {
                            probe_tail.push_str(text);
                            if response_reports_cache_activity(&probe_tail) {
                                state
                                    .cached_models
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .insert(model.to_string());
                                cache_checked = true;
                            } else if probe_tail.len() > 256 {
                                let keep_from = probe_tail.len() - 128;
                                let cut = probe_tail
                                    .char_indices()
                                    .find(|(i, _)| *i >= keep_from)
                                    .map(|(i, _)| i)
                                    .unwrap_or(0);
                                probe_tail.drain(..cut);
                            }
                        }
                    }
                }
                let chunk_head = format!("{n:x}\r\n");
                if writer.write_all(chunk_head.as_bytes()).is_err()
                    || writer.write_all(&buf[..n]).is_err()
                    || writer.write_all(b"\r\n").is_err()
                    || writer.flush().is_err()
                {
                    return;
                }
            }
            Err(_) => return,
        }
    }
    let _ = writer.write_all(b"0\r\n\r\n");
    let _ = writer.flush();
}

fn read_chunked_body<R: BufRead>(reader: &mut R) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let mut size_line = String::new();
        if reader.read_line(&mut size_line)? == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "truncated chunk header",
            ));
        }
        let hex = size_line.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(hex, 16).map_err(|_| {
            std::io::Error::new(std::io::ErrorKind::InvalidData, "bad chunk length")
        })?;
        if size == 0 {
            let mut trailer = String::new();
            loop {
                trailer.clear();
                if reader.read_line(&mut trailer)? == 0 {
                    break;
                }
                if trailer.trim_end_matches(['\r', '\n']).is_empty() {
                    break;
                }
            }
            break;
        }
        let mut chunk = vec![0u8; size];
        reader.read_exact(&mut chunk)?;
        out.extend_from_slice(&chunk);
        let mut crlf = [0u8; 2];
        reader.read_exact(&mut crlf)?;
    }
    Ok(out)
}

fn write_simple_error(writer: &mut TcpStream, status: u16, msg: &str) -> std::io::Result<()> {
    let body = json!({ "error": { "type": "proxy_error", "message": msg } }).to_string();
    let resp = format!(
        "HTTP/1.1 {status} Error\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    writer.write_all(resp.as_bytes())?;
    writer.flush()
}

fn maybe_prune_request_body(
    raw: &[u8],
    state: &ProxyState,
    request_model: &mut Option<String>,
) -> Option<Vec<u8>> {
    let mut parsed: Value = serde_json::from_slice(raw).ok()?;
    let model = parsed
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_string);
    let is_cached = model.as_deref().is_some_and(|m| {
        state
            .cached_models
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(m)
    });
    *request_model = model;
    let trigger_over = if is_cached {
        TRIGGER_OVER_CACHED
    } else {
        TRIGGER_OVER_DEFAULT
    };
    let pruned = prune_anthropic_screen_images(&mut parsed, KEEP_RECENT_SCREENSHOTS, trigger_over);
    if pruned == 0 {
        return None;
    }
    serde_json::to_vec(&parsed).ok()
}

/// Screen tools that change a window. Their results carry a fresh picture.
pub fn is_screen_action_tool(name: &str) -> bool {
    matches!(
        name,
        "screen_open"
            | "screen_click"
            | "screen_type"
            | "screen_press"
            | "screen_scroll"
            | "screen_drag"
            | "screen_set"
            | "screen_menu"
            | "screen_batch"
    )
}

/// The `look` argument those tools share.
pub fn screen_look_option() -> Value {
    json!({
        "type": "boolean",
        "description": "Default true: the result includes the window as it looks after this step, with fresh @eN refs. Pass false when the next step does not depend on it."
    })
}

/// Clients prefix MCP tools, as in `mcp__computer__screen_click`.
fn returns_screen_image(name: &str) -> bool {
    let bare = name.rsplit("__").next().unwrap_or(name);
    bare == "screen_snapshot" || bare == "screen_zoom" || is_screen_action_tool(bare)
}

/// Replace older `screen_snapshot` `image` blocks in an Anthropic Messages
/// payload with a short text placeholder. Returns the number of replaced blocks.
pub fn prune_anthropic_screen_images(
    body: &mut Value,
    keep_recent: usize,
    trigger_over: usize,
) -> usize {
    let Some(messages) = body.get_mut("messages").and_then(Value::as_array_mut) else {
        return 0;
    };

    let mut snapshot_tool_ids: HashSet<String> = HashSet::new();
    for msg in messages.iter() {
        if msg.get("role").and_then(Value::as_str) != Some("assistant") {
            continue;
        }
        let Some(parts) = msg.get("content").and_then(Value::as_array) else {
            continue;
        };
        for part in parts {
            if part.get("type").and_then(Value::as_str) != Some("tool_use") {
                continue;
            }
            let Some(name) = part.get("name").and_then(Value::as_str) else {
                continue;
            };
            if returns_screen_image(name) {
                if let Some(id) = part.get("id").and_then(Value::as_str) {
                    snapshot_tool_ids.insert(id.to_string());
                }
            }
        }
    }

    if snapshot_tool_ids.is_empty() {
        return 0;
    }

    let mut slots: Vec<(usize, usize, usize)> = Vec::new();
    for (mi, msg) in messages.iter().enumerate() {
        if msg.get("role").and_then(Value::as_str) != Some("user") {
            continue;
        }
        let Some(parts) = msg.get("content").and_then(Value::as_array) else {
            continue;
        };
        for (pi, part) in parts.iter().enumerate() {
            if part.get("type").and_then(Value::as_str) != Some("tool_result") {
                continue;
            }
            let Some(id) = part.get("tool_use_id").and_then(Value::as_str) else {
                continue;
            };
            if !snapshot_tool_ids.contains(id) {
                continue;
            }
            let Some(items) = part.get("content").and_then(Value::as_array) else {
                continue;
            };
            for (ci, item) in items.iter().enumerate() {
                if item.get("type").and_then(Value::as_str) == Some("image") {
                    slots.push((mi, pi, ci));
                }
            }
        }
    }

    let threshold = trigger_over.max(keep_recent);
    if slots.len() <= threshold {
        return 0;
    }
    let drop_count = slots.len().saturating_sub(keep_recent);
    for &(mi, pi, ci) in &slots[..drop_count] {
        if let Some(slot) = messages
            .get_mut(mi)
            .and_then(|m| m.get_mut("content"))
            .and_then(Value::as_array_mut)
            .and_then(|p| p.get_mut(pi))
            .and_then(|r| r.get_mut("content"))
            .and_then(Value::as_array_mut)
            .and_then(|items| items.get_mut(ci))
        {
            *slot = json!({
                "type": "text",
                "text": OMITTED_PLACEHOLDER,
            });
        }
    }
    drop_count
}

fn response_reports_cache_activity(chunk: &str) -> bool {
    for key in [
        "\"cache_read_input_tokens\"",
        "\"cache_creation_input_tokens\"",
    ] {
        let mut rest = chunk;
        while let Some(idx) = rest.find(key) {
            let after = rest[idx + key.len()..].trim_start();
            if let Some(after_colon) = after.strip_prefix(':') {
                let digits: String = after_colon
                    .trim_start()
                    .chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect();
                if digits.parse::<u64>().is_ok_and(|n| n > 0) {
                    return true;
                }
            }
            rest = &rest[idx + key.len()..];
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot_turn(id: &str, tool: &str, label: &str) -> Vec<Value> {
        vec![
            json!({
                "role": "assistant",
                "content": [{ "type": "tool_use", "id": id, "name": tool, "input": {} }]
            }),
            json!({
                "role": "user",
                "content": [{
                    "type": "tool_result",
                    "tool_use_id": id,
                    "content": [
                        { "type": "text", "text": label },
                        { "type": "image", "source": { "type": "base64", "media_type": "image/jpeg", "data": "AAAA" } }
                    ]
                }]
            }),
        ]
    }

    #[test]
    fn keeps_two_most_recent_snapshots_and_preserves_text_and_other_images() {
        let mut msgs = vec![json!({
            "role": "user",
            "content": [
                { "type": "text", "text": "uploaded by user" },
                { "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": "USER" } }
            ]
        })];
        msgs.extend(snapshot_turn(
            "s1",
            "mcp__computer__screen_snapshot",
            "snap1",
        ));
        msgs.push(json!({
            "role": "assistant",
            "content": [{ "type": "tool_use", "id": "r1", "name": "Read", "input": { "path": "a.png" } }]
        }));
        msgs.push(json!({
            "role": "user",
            "content": [{
                "type": "tool_result",
                "tool_use_id": "r1",
                "content": [
                    { "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": "READ" } }
                ]
            }]
        }));
        msgs.extend(snapshot_turn("s2", "mcp__computer__screen_click", "snap2"));
        msgs.extend(snapshot_turn("s3", "computer__screen_snapshot", "snap3"));
        msgs.extend(snapshot_turn(
            "s4",
            "mcp__computer__screen_snapshot",
            "snap4",
        ));

        let mut body = json!({ "model": "hy4std", "messages": msgs });
        let pruned = prune_anthropic_screen_images(&mut body, 2, 2);
        assert_eq!(pruned, 2);

        let arr = body["messages"].as_array().unwrap();
        // User-uploaded image untouched.
        assert_eq!(arr[0]["content"][1]["type"], "image");
        // s1 pruned, text kept.
        assert_eq!(arr[2]["content"][0]["content"][0]["text"], "snap1");
        assert_eq!(arr[2]["content"][0]["content"][1]["type"], "text");
        assert_eq!(
            arr[2]["content"][0]["content"][1]["text"],
            OMITTED_PLACEHOLDER
        );
        // Read image untouched.
        assert_eq!(arr[4]["content"][0]["content"][0]["type"], "image");
        // s2 pruned, text kept.
        assert_eq!(arr[6]["content"][0]["content"][0]["text"], "snap2");
        assert_eq!(arr[6]["content"][0]["content"][1]["type"], "text");
        // s3 & s4 kept as images.
        assert_eq!(arr[8]["content"][0]["content"][1]["type"], "image");
        assert_eq!(arr[10]["content"][0]["content"][1]["type"], "image");
    }

    #[test]
    fn skips_pruning_at_or_below_threshold() {
        let mut msgs = Vec::new();
        msgs.extend(snapshot_turn("s1", "screen_snapshot", "snap1"));
        msgs.extend(snapshot_turn("s2", "screen_snapshot", "snap2"));
        msgs.extend(snapshot_turn("s3", "screen_snapshot", "snap3"));
        let mut body = json!({ "model": "claude-sonnet", "messages": msgs });

        assert_eq!(prune_anthropic_screen_images(&mut body, 2, 4), 0);
        assert_eq!(prune_anthropic_screen_images(&mut body, 2, 2), 1);
    }

    #[test]
    fn detects_cache_activity_in_usage_json() {
        assert!(!response_reports_cache_activity(
            r#"{"usage":{"input_tokens":10,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}"#
        ));
        assert!(response_reports_cache_activity(
            r#"{"usage":{"input_tokens":10,"cache_read_input_tokens": 1200}}"#
        ));
        assert!(response_reports_cache_activity(
            r#"{"usage":{"cache_creation_input_tokens":450}}"#
        ));
    }

    #[test]
    fn proxy_forwards_and_prunes_messages_streaming() {
        let upstream = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let up_addr = upstream.local_addr().unwrap();
        let received = Arc::new(Mutex::new(String::new()));
        let received_c = Arc::clone(&received);
        thread::spawn(move || {
            let (mut s, _) = upstream.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut len = 0usize;
            loop {
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                if line.trim().is_empty() {
                    break;
                }
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0u8; len];
            r.read_exact(&mut body).unwrap();
            *received_c.lock().unwrap() = String::from_utf8(body).unwrap();
            let sse =
                "event: message_start\ndata: {\"usage\":{\"cache_read_input_tokens\":500}}\n\n";
            let resp = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{sse}",
                sse.len()
            );
            s.write_all(resp.as_bytes()).unwrap();
        });

        let local = ensure_anthropic_screen_proxy(&format!("http://{up_addr}")).unwrap();
        let local_again = ensure_anthropic_screen_proxy(&format!("http://{up_addr}/")).unwrap();
        assert_eq!(local, local_again);

        let mut msgs = Vec::new();
        msgs.extend(snapshot_turn("s1", "screen_snapshot", "snap1"));
        msgs.extend(snapshot_turn("s2", "screen_snapshot", "snap2"));
        msgs.extend(snapshot_turn("s3", "screen_snapshot", "snap3"));
        let client = Client::builder().no_proxy().build().unwrap();
        let resp = client
            .post(format!("{local}/v1/messages"))
            .header("x-api-key", "test-key")
            .json(&json!({ "model": "hy4std", "messages": msgs }))
            .send()
            .unwrap();
        assert_eq!(resp.status().as_u16(), 200);
        let text = resp.text().unwrap();
        assert!(text.contains("cache_read_input_tokens"));

        let got: Value = serde_json::from_str(&received.lock().unwrap()).unwrap();
        assert_eq!(
            got["messages"][1]["content"][0]["content"][1]["text"],
            OMITTED_PLACEHOLDER
        );
        assert_eq!(
            got["messages"][5]["content"][0]["content"][1]["type"],
            "image"
        );
    }
}
