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

/// Normalize a BCP-47 locale (e.g. `"zh-CN"`, `"en_US"`) to the ISO-639-1
/// primary subtag expected by `whisper-server` (`"zh"`, `"en"`).
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn normalize_whisper_language(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        return None;
    }
    let primary = trimmed
        .split(['-', '_'])
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if primary.is_empty() || primary == "auto" {
        None
    } else {
        Some(primary)
    }
}

/// Transcribe raw WAV audio bytes through the configured local `whisper-server`
/// (`/audio/transcriptions`).
#[allow(dead_code)]
pub fn transcribe_wav_bytes(wav: &[u8], language: Option<&str>) -> Result<String> {
    let cfg = load_whisper_local();
    let target = parse_loopback_target(&cfg.base_url)?;
    let lang = normalize_whisper_language(language.or(cfg.language.as_deref()));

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

/// Wrap raw 16 kHz mono signed-16-bit little-endian PCM into a standard WAV container.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub fn encode_pcm16_mono_wav(pcm: &[u8], sample_rate: u32) -> Vec<u8> {
    let data_len = pcm.len() as u32;
    let riff_len = 36u32.saturating_add(data_len);
    let byte_rate = sample_rate.saturating_mul(2);
    let mut wav = Vec::with_capacity(44 + pcm.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&riff_len.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&byte_rate.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes()); // block align
    wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    wav.extend_from_slice(pcm);
    wav
}

/// Capture one utterance via `agent-doctor-voice`'s 16 kHz mono PCM stream and
/// transcribe it through the local loopback `whisper-server`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn dictate_once(
    language: Option<&str>,
    should_cancel: &dyn Fn() -> bool,
    should_abort: &dyn Fn() -> bool,
) -> std::result::Result<agent_doctor_voice::SpeechResult, agent_doctor_voice::SpeechError> {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Instant;

    use agent_doctor_voice::{SpeechError, SpeechErrorCode, SpeechResult};

    const SAMPLE_RATE: u32 = 16_000;
    const MAX_PCM_BYTES: usize = (SAMPLE_RATE as usize) * 2 * 30;
    const MIN_PCM_BYTES: usize = (SAMPLE_RATE as usize) * 2 / 10; // 100ms
    const SPEECH_RMS_THRESHOLD: f32 = 0.015;
    const INITIAL_SILENCE_MS: u128 = 7000;
    const TRAILING_SILENCE_MS: u128 = 1800;

    agent_doctor_voice::with_recognizer_lock(|| {
        let started_at = Instant::now();
        let buf = Arc::new(Mutex::new(Vec::<u8>::with_capacity(64 * 1024)));
        let heard = Arc::new(AtomicBool::new(false));
        let last_voice = Arc::new(Mutex::new(started_at));
        let auto_stop = Arc::new(AtomicBool::new(false));

        let buf_cb = Arc::clone(&buf);
        let heard_cb = Arc::clone(&heard);
        let last_cb = Arc::clone(&last_voice);
        let stop_cb = Arc::clone(&auto_stop);

        let capture_res = agent_doctor_voice::capture_pcm16_mono(
            &move |pcm, rms| {
                let now = Instant::now();
                if rms >= SPEECH_RMS_THRESHOLD {
                    heard_cb.store(true, Ordering::Relaxed);
                    if let Ok(mut ts) = last_cb.lock() {
                        *ts = now;
                    }
                } else if heard_cb.load(Ordering::Relaxed) {
                    if let Ok(ts) = last_cb.lock() {
                        if now.duration_since(*ts).as_millis() >= TRAILING_SILENCE_MS {
                            stop_cb.store(true, Ordering::Relaxed);
                        }
                    }
                } else if now.duration_since(started_at).as_millis() >= INITIAL_SILENCE_MS {
                    stop_cb.store(true, Ordering::Relaxed);
                }
                if let Ok(mut guard) = buf_cb.lock() {
                    let remaining = MAX_PCM_BYTES.saturating_sub(guard.len());
                    if remaining > 0 {
                        let take = pcm.len().min(remaining);
                        guard.extend_from_slice(&pcm[..take]);
                    }
                    if guard.len() >= MAX_PCM_BYTES {
                        stop_cb.store(true, Ordering::Relaxed);
                    }
                }
            },
            &|| should_abort() || should_cancel() || auto_stop.load(Ordering::Relaxed),
        );

        if should_abort() {
            return Err(SpeechError::new(SpeechErrorCode::Cancelled, "cancelled"));
        }
        if let Err(err) = capture_res {
            if err.code != SpeechErrorCode::Cancelled {
                return Err(err);
            }
        }

        if !heard.load(Ordering::Relaxed) {
            return Err(SpeechError::new(
                SpeechErrorCode::NoSpeech,
                "no speech detected",
            ));
        }
        let pcm = buf.lock().map(|g| g.clone()).unwrap_or_default();
        if pcm.len() < MIN_PCM_BYTES {
            return Err(SpeechError::new(
                SpeechErrorCode::NoSpeech,
                "no speech captured",
            ));
        }
        let wav = encode_pcm16_mono_wav(&pcm, SAMPLE_RATE);
        match transcribe_wav_bytes(&wav, language) {
            Ok(text) if !text.trim().is_empty() => Ok(SpeechResult {
                text,
                confidence: 1.0,
                is_final: true,
            }),
            Ok(_) => Err(SpeechError::new(
                SpeechErrorCode::NoSpeech,
                "empty transcript",
            )),
            Err(err) => Err(SpeechError::new(
                SpeechErrorCode::Unavailable,
                err.to_string(),
            )),
        }
    })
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

    #[test]
    fn encodes_valid_pcm16_mono_wav_header() {
        let pcm = [0u8, 1, 2, 3, 4, 5];
        let wav = encode_pcm16_mono_wav(&pcm, 16_000);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(wav[4..8].try_into().unwrap()), 36 + 6);
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[12..16], b"fmt ");
        assert_eq!(u16::from_le_bytes(wav[22..24].try_into().unwrap()), 1);
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 16_000);
        assert_eq!(u32::from_le_bytes(wav[28..32].try_into().unwrap()), 32_000);
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(u32::from_le_bytes(wav[40..44].try_into().unwrap()), 6);
        assert_eq!(&wav[44..], &pcm);
    }

    #[test]
    fn normalizes_whisper_language_codes() {
        assert_eq!(
            normalize_whisper_language(Some("zh-CN")).as_deref(),
            Some("zh")
        );
        assert_eq!(
            normalize_whisper_language(Some("en_US")).as_deref(),
            Some("en")
        );
        assert_eq!(
            normalize_whisper_language(Some("JA")).as_deref(),
            Some("ja")
        );
        assert_eq!(normalize_whisper_language(Some("auto")), None);
        assert_eq!(normalize_whisper_language(Some("  ")), None);
        assert_eq!(normalize_whisper_language(None), None);
    }
}
