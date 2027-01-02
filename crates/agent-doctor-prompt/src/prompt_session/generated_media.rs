//! Media an agent generated or returned (image / video), saved where the chat may show it.
//!
//! Every runtime hands its raw content blocks here. Base64 blobs and local
//! file URIs / absolute media paths are copied into one app-managed folder and
//! turned into Markdown, which the chat renders inline. Nothing here knows
//! which model produced the media.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use base64::Engine;
use serde_json::Value;

use super::PromptSessionEvent;

/// Largest single media payload kept (decoded bytes).
pub(crate) const MAX_MEDIA_BYTES: u64 = 100 * 1024 * 1024;
const MEDIA_DIR_ENV: &str = "AGENT_DOCTOR_GENERATED_MEDIA_DIR";
const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "webp", "gif", "bmp"];
const VIDEO_EXTS: &[&str] = &["mp4", "webm", "mov", "m4v"];

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Folder that holds media saved from agent replies.
///
/// AGENT_DOCTOR_GENERATED_MEDIA_DIR overrides it (tests point it at a temp dir).
pub fn generated_media_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os(MEDIA_DIR_ENV).filter(|dir| !dir.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    agent_doctor_core::adapters::util::config_dir()
        .map(|dir| dir.join("agent-doctor").join("generated-media"))
}

fn ext_of(path: &str) -> String {
    let name = path.split(['?', '#']).next().unwrap_or(path);
    Path::new(name)
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn is_video_ext(ext: &str) -> bool {
    VIDEO_EXTS.contains(&ext)
}

fn is_media_ext(ext: &str) -> bool {
    IMAGE_EXTS.contains(&ext) || is_video_ext(ext)
}

fn sniff(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some("png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("jpg")
    } else if bytes.starts_with(b"GIF8") {
        Some("gif")
    } else if bytes.len() > 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else if bytes.starts_with(b"BM") {
        Some("bmp")
    } else if bytes.len() > 12 && &bytes[4..8] == b"ftyp" {
        Some(if &bytes[8..12] == b"qt  " {
            "mov"
        } else {
            "mp4"
        })
    } else if bytes.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
        Some("webm")
    } else {
        None
    }
}

/// File extension for a MIME type, or from the bytes when the type is missing.
fn ext_for(mime: &str, bytes: &[u8]) -> Option<&'static str> {
    let mime = mime
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let known = match mime.as_str() {
        "image/png" => Some("png"),
        "image/jpeg" | "image/jpg" => Some("jpg"),
        "image/webp" => Some("webp"),
        "image/gif" => Some("gif"),
        "image/bmp" | "image/x-ms-bmp" => Some("bmp"),
        "video/mp4" => Some("mp4"),
        "video/webm" => Some("webm"),
        "video/quicktime" => Some("mov"),
        "video/x-m4v" => Some("m4v"),
        _ => None,
    };
    known.or_else(|| sniff(bytes))
}

fn decode_base64(data: &str) -> Option<Vec<u8>> {
    let clean: String = data.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    if clean.is_empty() || (clean.len() as u64) > MAX_MEDIA_BYTES / 3 * 4 + 4 {
        return None;
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&clean)
        .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(&clean))
        .ok()?;
    (bytes.len() as u64 <= MAX_MEDIA_BYTES).then_some(bytes)
}

/// Save bytes under a unique name with an atomic rename. Returns the final path.
pub(crate) fn save_media_bytes(bytes: &[u8], ext: &str) -> Option<PathBuf> {
    if bytes.is_empty() || bytes.len() as u64 > MAX_MEDIA_BYTES || !is_media_ext(ext) {
        return None;
    }
    let dir = generated_media_dir()?;
    std::fs::create_dir_all(&dir).ok()?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let name = format!("media-{stamp}-{n}.{ext}");
    let tmp = dir.join(format!(".{name}.part"));
    std::fs::write(&tmp, bytes).ok()?;
    let final_path = dir.join(&name);
    if std::fs::rename(&tmp, &final_path).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return None;
    }
    Some(final_path)
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(byte) = u8::from_str_radix(&text[i + 1..i + 3], 16) {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Local path from a file URI or an absolute path. Remote URLs give None.
fn local_path(uri: &str) -> Option<PathBuf> {
    let uri = uri.trim();
    let bytes = uri.as_bytes();
    let path = if let Some(rest) = uri.strip_prefix("file://") {
        let rest = rest.strip_prefix("localhost").unwrap_or(rest);
        let decoded = percent_decode(rest);
        let d = decoded.as_bytes();
        // file:///C:/x becomes C:/x
        if d.len() > 2 && d[0] == b'/' && d[2] == b':' {
            decoded[1..].to_string()
        } else {
            decoded
        }
    } else if uri.starts_with('/') || (bytes.len() > 2 && bytes[1] == b':') {
        uri.to_string()
    } else {
        return None;
    };
    Some(PathBuf::from(path))
}

/// Copy a local media file into the managed folder so the chat may show it
/// even when the agent kept it in its own cache or a temp folder.
fn adopt_local_file(uri: &str) -> Option<PathBuf> {
    let path = local_path(uri)?;
    let ext = ext_of(&path.to_string_lossy());
    if !is_media_ext(&ext) {
        return None;
    }
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_MEDIA_BYTES {
        return None;
    }
    if generated_media_dir().is_some_and(|dir| path.starts_with(&dir)) {
        return Some(path);
    }
    let bytes = std::fs::read(&path).ok()?;
    save_media_bytes(&bytes, &ext)
}

/// Markdown the chat understands: images and videos both use the image syntax;
/// the frontend picks a video player by the file extension.
pub(crate) fn markdown_for(path: &Path) -> String {
    let shown = path
        .to_string_lossy()
        .replace(std::path::MAIN_SEPARATOR, "/");
    let label = if is_video_ext(&ext_of(&shown)) {
        "视频"
    } else {
        "图片"
    };
    let nl = char::from(10);
    format!("{nl}{nl}![{label}]({shown}){nl}{nl}")
}

fn str_field<'a>(value: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|key| value.get(*key).and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn save_blob(data: &str, mime: &str, kind: &str) -> Option<PathBuf> {
    if let Some(rest) = data.strip_prefix("data:") {
        return save_data_uri(rest);
    }
    let bytes = decode_base64(data)?;
    let ext = ext_for(mime, &bytes).or(match kind {
        "image" => Some("png"),
        "video" => Some("mp4"),
        _ => None,
    })?;
    save_media_bytes(&bytes, ext)
}

fn save_data_uri(rest: &str) -> Option<PathBuf> {
    let (mime, data) = rest.split_once(";base64,")?;
    let bytes = decode_base64(data)?;
    let ext = ext_for(mime, &bytes)?;
    save_media_bytes(&bytes, ext)
}

/// One content block to a saved media path, when the block carries image/video.
fn media_from_block(block: &Value) -> Option<PathBuf> {
    let kind = block.get("type").and_then(Value::as_str).unwrap_or("");
    match kind {
        "image" | "video" => {
            let mime = str_field(block, &["mimeType", "mime_type", "mediaType"]).unwrap_or("");
            // Claude / Anthropic: source: {type:"base64", media_type, data}.
            if let Some(source) = block.get("source").filter(|s| s.is_object()) {
                let mime = str_field(source, &["media_type", "mediaType"]).unwrap_or(mime);
                if let Some(data) = str_field(source, &["data"]) {
                    return save_blob(data, mime, kind);
                }
                return str_field(source, &["url"]).and_then(adopt_local_file);
            }
            if let Some(data) = str_field(block, &["data", "blob", "base64"]) {
                return save_blob(data, mime, kind);
            }
            str_field(block, &["uri", "url", "path", "filePath"]).and_then(adopt_local_file)
        }
        "resource" => {
            let resource = block.get("resource")?;
            let mime = str_field(resource, &["mimeType", "mime_type"]).unwrap_or("");
            if let Some(blob) = str_field(resource, &["blob"]) {
                return save_blob(blob, mime, "");
            }
            str_field(resource, &["uri"]).and_then(adopt_local_file)
        }
        "resource_link" => {
            let mime = str_field(block, &["mimeType", "mime_type"]).unwrap_or("");
            let uri = str_field(block, &["uri"])?;
            if mime.is_empty() || mime.starts_with("image/") || mime.starts_with("video/") {
                adopt_local_file(uri)
            } else {
                None
            }
        }
        // ACP wraps tool output blocks as {type:"content", content:{...}}.
        "content" => block.get("content").and_then(media_from_block),
        _ => None,
    }
}

/// Walk a JSON value and collect every image/video block it holds.
fn collect_media(value: &Value, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 6 || out.len() >= 12 {
        return;
    }
    match value {
        Value::Array(items) => {
            for item in items {
                collect_media(item, depth + 1, out);
            }
        }
        Value::Object(map) => {
            if let Some(path) = media_from_block(value) {
                out.push(path);
                return;
            }
            for (key, child) in map {
                // Tool inputs are the agent's request, not its output.
                if matches!(key.as_str(), "input" | "rawInput" | "arguments" | "args") {
                    continue;
                }
                if child.is_object() || child.is_array() {
                    collect_media(child, depth + 1, out);
                }
            }
        }
        _ => {}
    }
}

/// Markdown for all media found inside a value (content blocks, tool results).
pub(crate) fn media_markdown(value: Option<&Value>) -> String {
    let Some(value) = value else {
        return String::new();
    };
    let mut paths = Vec::new();
    collect_media(value, 0, &mut paths);
    paths.iter().map(|path| markdown_for(path)).collect()
}

/// Codex app-server imageGeneration item: savedPath file or base64 result.
fn codex_generated_image(item: &Value) -> Option<PathBuf> {
    if let Some(saved) = str_field(item, &["savedPath", "saved_path"]) {
        if let Some(path) = adopt_local_file(saved) {
            return Some(path);
        }
    }
    let result = str_field(item, &["result"])?;
    if let Some(path) = local_path(result).filter(|p| p.is_file()) {
        return adopt_local_file(&path.to_string_lossy());
    }
    save_blob(result, "", "image")
}

/// Media a completed Codex item produced, as Markdown (empty when none).
pub(crate) fn codex_item_media_markdown(item: &Value) -> String {
    let kind: String = item
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect();
    if kind == "imagegeneration" {
        let status = item.get("status").and_then(Value::as_str).unwrap_or("");
        if matches!(status, "failed" | "inProgress" | "in_progress") {
            return String::new();
        }
        return codex_generated_image(item)
            .map(|path| markdown_for(&path))
            .unwrap_or_default();
    }
    if matches!(
        kind.as_str(),
        "mcptoolcall" | "dynamictoolcall" | "collabtoolcall"
    ) {
        let mut text = media_markdown(item.get("result"));
        if text.is_empty() {
            text = media_markdown(item.get("contentItems"));
        }
        return text;
    }
    String::new()
}

/// Show media of a completed Codex app-server item as a reply delta.
pub(crate) fn emit_codex_item_media<F: FnMut(PromptSessionEvent)>(
    method: &str,
    item: &Value,
    session_id: &str,
    on_event: &mut F,
) {
    if method != "item/completed" {
        return;
    }
    let text = codex_item_media_markdown(item);
    if !text.is_empty() {
        on_event(PromptSessionEvent::Delta {
            session_id: session_id.to_string(),
            text,
        });
    }
}

/// Pi assistant text plus Markdown for any image/video blocks in the message.
pub(crate) fn pi_assistant_text(message: &Value) -> String {
    let mut text = match message.get("content") {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(blocks)) => blocks
            .iter()
            .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|block| block.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join(""),
        _ => String::new(),
    };
    text.push_str(&media_markdown(message.get("content")));
    text
}

/// Deltas that show the media inside a Claude stream-json line
/// (assistant image blocks, tool_result image blocks, sub-agent lines).
pub(crate) fn media_deltas(session_id: &str, value: &Value) -> Vec<PromptSessionEvent> {
    let kind = value.get("type").and_then(Value::as_str).unwrap_or("");
    if !matches!(kind, "assistant" | "user") {
        return Vec::new();
    }
    let text = media_markdown(value.pointer("/message/content"));
    if text.is_empty() {
        return Vec::new();
    }
    vec![PromptSessionEvent::Delta {
        session_id: session_id.to_string(),
        text,
    }]
}

/// Emit reply Markdown for media inside `value`, if any.
pub(crate) fn emit_media_delta<F: FnMut(PromptSessionEvent)>(
    session_id: &str,
    value: Option<&Value>,
    on_event: &mut F,
) {
    let text = media_markdown(value);
    if !text.is_empty() {
        on_event(PromptSessionEvent::Delta {
            session_id: session_id.to_string(),
            text,
        });
    }
}

/// Media in an ACP tool call's `content` / `rawOutput`, shown once per call.
pub(crate) fn emit_acp_tool_media<F: FnMut(PromptSessionEvent)>(
    session_id: &str,
    update: &Value,
    seen: &mut Vec<String>,
    on_event: &mut F,
) {
    let mut fresh = String::new();
    for source in [update.get("content"), update.get("rawOutput")] {
        let key = source.map(Value::to_string).unwrap_or_default();
        if seen.contains(&key) {
            continue;
        }
        let text = media_markdown(source);
        if !text.is_empty() {
            seen.push(key);
            fresh.push_str(&text);
        }
    }
    if !fresh.is_empty() {
        on_event(PromptSessionEvent::Delta {
            session_id: session_id.to_string(),
            text: fresh,
        });
    }
}

#[cfg(test)]
#[path = "generated_media_tests.rs"]
mod tests;
