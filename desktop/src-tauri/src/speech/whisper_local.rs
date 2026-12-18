//! Strict loopback-only `whisper.cpp` HTTP client ("voice stays on this Mac").
//!
//! Security guarantees:
//! - Connects directly to a literal `127.0.0.1` or `[::1]` socket address via
//!   `std::net::TcpStream` (ignores HTTP_PROXY / HTTPS_PROXY, never resolves DNS).
//! - Refuses all HTTP `3xx` redirects.
//! - Sends no `Authorization` header or API key.
//! - Rejects any non-loopback or HTTPS URL before opening a socket.

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::time::Duration;

use anyhow::{bail, Context, Result};

use agent_doctor_core::computer_prefs::{load_whisper_local, validate_loopback_url};

const CONNECT_TIMEOUT: Duration = Duration::from_millis(1500);
const IO_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
struct LoopbackTarget {
    addr: SocketAddr,
    host_header: String,
    base_path: String,
}

fn parse_loopback_target(raw_url: &str) -> Result<LoopbackTarget> {
    let valid = validate_loopback_url(raw_url)?;
    let rest = valid
        .strip_prefix("http://")
        .context("local whisper URL must start with http://")?;
    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };
    let (ip, port) = if let Some(after) = authority.strip_prefix("127.0.0.1") {
        let port = if let Some(p) = after.strip_prefix(':') {
            p.parse::<u16>().context("invalid port")?
        } else {
            80
        };
        (IpAddr::V4(Ipv4Addr::LOCALHOST), port)
    } else if let Some(after) = authority.strip_prefix("[::1]") {
        let port = if let Some(p) = after.strip_prefix(':') {
            p.parse::<u16>().context("invalid port")?
        } else {
            80
        };
        (IpAddr::V6(Ipv6Addr::LOCALHOST), port)
    } else {
        bail!("只允许连接本机 127.0.0.1 或 [::1]。");
    };
    Ok(LoopbackTarget {
        addr: SocketAddr::new(ip, port),
        host_header: authority.to_string(),
        base_path: path.trim_end_matches('/').to_string(),
    })
}

fn read_http_response(stream: &mut TcpStream) -> Result<(u16, Vec<u8>)> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let n = stream
            .read(&mut chunk)
            .context("读取本地语音服务响应失败")?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.len() > MAX_RESPONSE_BYTES {
            bail!("本地语音服务返回内容过大。");
        }
    }
    let header_end = buf
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .context("本地语音服务返回了无法解析的 HTTP 响应。")?;
    let header_text = String::from_utf8_lossy(&buf[..header_end]);
    let status_line = header_text.lines().next().unwrap_or("");
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .context("无法读取 HTTP 状态码。")?;
    if (300..400).contains(&status) {
        bail!("为保护隐私，已拒绝本地语音服务的重定向（HTTP {status}）。");
    }
    let body = buf[header_end + 4..].to_vec();
    Ok((status, body))
}

/// Probe whether the configured local `whisper-server` is reachable.
pub fn probe_server() -> Result<String> {
    let cfg = load_whisper_local();
    let target = parse_loopback_target(&cfg.base_url)?;
    let mut stream =
        TcpStream::connect_timeout(&target.addr, CONNECT_TIMEOUT).with_context(|| {
            format!(
                "连接不到本机语音服务（{}），请确认已启动 whisper-server。",
                cfg.base_url
            )
        })?;
    let _ = stream.set_read_timeout(Some(CONNECT_TIMEOUT));
    let _ = stream.set_write_timeout(Some(CONNECT_TIMEOUT));
    let req = format!(
        "GET /health HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
        target.host_header
    );
    stream
        .write_all(req.as_bytes())
        .context("发送探测请求失败")?;
    let (status, _) = read_http_response(&mut stream)?;
    if status >= 500 {
        bail!("本机语音服务返回错误（HTTP {status}）。");
    }
    Ok(format!("已连上本机语音服务（{}）。", cfg.base_url))
}

/// Transcribe raw WAV audio bytes through the configured local `whisper-server`
/// (`/audio/transcriptions`).
#[allow(dead_code)]
pub fn transcribe_wav_bytes(wav: &[u8], language: Option<&str>) -> Result<String> {
    let cfg = load_whisper_local();
    let target = parse_loopback_target(&cfg.base_url)?;
    let lang = language
        .or(cfg.language.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"));

    let boundary = "----AgentDoctorWhisperLocal7f3a9c";
    let mut body = Vec::with_capacity(wav.len() + 512);
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"audio.wav\"\r\nContent-Type: audio/wav\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(wav);
    body.extend_from_slice(b"\r\n");
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"response_format\"\r\n\r\njson\r\n"
        )
        .as_bytes(),
    );
    if let Some(code) = lang {
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"language\"\r\n\r\n{code}\r\n"
            )
            .as_bytes(),
        );
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());

    let path = format!("{}/audio/transcriptions", target.base_path);
    let headers = format!(
        "POST {path} HTTP/1.1\r\nHost: {}\r\nContent-Type: multipart/form-data; boundary={boundary}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        target.host_header,
        body.len()
    );

    let mut stream = TcpStream::connect_timeout(&target.addr, CONNECT_TIMEOUT)
        .with_context(|| format!("连接不到本机语音服务（{}）。", cfg.base_url))?;
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    stream.write_all(headers.as_bytes())?;
    stream.write_all(&body)?;

    let (status, resp_body) = read_http_response(&mut stream)?;
    if !(200..300).contains(&status) {
        bail!("本机语音识别失败（HTTP {status}）。");
    }
    let parsed: serde_json::Value =
        serde_json::from_slice(&resp_body).context("本机语音服务返回的不是有效 JSON。")?;
    let text = parsed
        .get("text")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_v4_and_v6_loopback_and_rejects_others() {
        let t4 = parse_loopback_target("http://127.0.0.1:8178/v1").unwrap();
        assert_eq!(
            t4.addr,
            SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8178)
        );
        assert_eq!(t4.base_path, "/v1");

        let t6 = parse_loopback_target("http://[::1]:9000/v1/").unwrap();
        assert_eq!(
            t6.addr,
            SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), 9000)
        );
        assert_eq!(t6.base_path, "/v1");

        assert!(parse_loopback_target("http://localhost:8178/v1").is_err());
        assert!(parse_loopback_target("http://10.0.0.5:8178/v1").is_err());
    }
}
