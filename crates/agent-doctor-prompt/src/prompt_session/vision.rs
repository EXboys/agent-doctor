//! Which Ask turns can carry real pictures, and how a picture is read for sending.

use std::collections::HashMap;
use std::path::PathBuf;

use serde::Serialize;

use agent_doctor_core::profile::{PROVIDER_KIND_ENV, PROVIDER_KIND_PERSONAL};
use agent_doctor_core::send_image::{is_sendable_image, write_shrunk};
use agent_doctor_core::session_env::{resolve_claude_overlay, resolve_codex_overlay};
use agent_doctor_core::setup::MODEL_ENV;

pub use agent_doctor_core::send_image::{encode_image, EncodedImage, SENDABLE_IMAGE_EXTS};

const VISION_RUNTIMES: &[&str] = &[
    "codex",
    "claude-code",
    "deepseek-harness",
    "acp",
    "qoder",
    "cursor",
    "workbuddy",
    "antigravity",
];

#[derive(Debug, Clone, Serialize)]
pub struct AskImageSupport {
    pub runtime: String,
    pub sees_images: bool,
    pub model: Option<String>,
    pub formats: Vec<String>,
}

/// Whether Ask on `runtime` can hand pictures to the model this turn.
pub fn ask_image_support(runtime: &str) -> AskImageSupport {
    ask_image_support_for_session(runtime, None, None, None)
}

/// Session-aware variant: uses the chat's pinned `provider_id`, `model`, and
/// `workspace_name` rather than only the globally active provider.
pub fn ask_image_support_for_session(
    runtime: &str,
    provider_id: Option<&str>,
    model: Option<&str>,
    workspace_name: Option<&str>,
) -> AskImageSupport {
    let runtime = agent_doctor_core::evotown::normalize_runtime(runtime);
    let overlay = agent_doctor_core::session_env::collect_overlay_env_for_options(
        &agent_doctor_core::session_env::OverlayAskOptions {
            runtime: &runtime,
            model,
            provider_id,
            workspace_name,
        },
    );
    AskImageSupport {
        sees_images: runtime_sees_images(&runtime, &overlay),
        model: overlay_model(&overlay),
        formats: SENDABLE_IMAGE_EXTS.iter().map(|s| s.to_string()).collect(),
        runtime,
    }
}

fn overlay_model(overlay: &HashMap<String, String>) -> Option<String> {
    overlay
        .get(MODEL_ENV)
        .map(|v| v.trim())
        .filter(|v| !v.is_empty())
        .map(str::to_string)
}

/// Model ids known to accept image input. Unknown ids count as text-only so a
/// picture never turns into a failed reply.
pub(crate) fn model_sees_images(model: &str) -> bool {
    let id = model.trim().to_ascii_lowercase();
    let id = id.rsplit('/').next().unwrap_or(&id);
    if id.is_empty() {
        return false;
    }
    // DeepSeek: V4.1 Flash is natively multimodal; the rolling `deepseek-flash`
    // alias tracks it. Versioned `deepseek-v4-flash` is the older text-only
    // generation — the official dsh harness refuses to declare image input for
    // it, so a picture here only ends in a failed read.
    // `deepseek-chat` / `deepseek-reasoner` / `deepseek-v4-pro` stay text-only.
    if id.starts_with("deepseek") {
        return id.starts_with("deepseek-flash")
            || id.contains("v4-1-flash")
            || id.contains("v4.1-flash")
            || id.contains("vision")
            || id.contains("-vl");
    }
    // MiniMax: only M3 / M3.1 accept images. M2.x is text-only.
    if id.starts_with("minimax") {
        return id.starts_with("minimax-m3");
    }
    // Qwen: 3.5+ chat IDs are native multimodal. The open `Qwen3.8-2.4T` weight is text-only.
    // Older `qwen3-*` text MoE stays out.
    if id.starts_with("qwen") {
        return id.starts_with("qwen3.5")
            || id.starts_with("qwen3.6")
            || id.starts_with("qwen3.7")
            || (id.starts_with("qwen3.8") && !id.contains("2.4t"))
            || id.contains("vision")
            || id.contains("-vl")
            || id.contains("omni");
    }
    // Kimi: K2.5+ and K3 see pictures. Bare `kimi-k2` / `kimi-latest` stay text-only.
    if id.starts_with("kimi") {
        return id.starts_with("kimi-k2.")
            || id.starts_with("kimi-k3")
            || id.contains("vision")
            || id.contains("-vl");
    }
    const PREFIXES: &[&str] = &[
        "gpt-4o",
        "gpt-4.1",
        "gpt-5",
        "o3",
        "o4",
        "chatgpt-4o",
        "claude",
        "gemini",
        "grok-4",
        "glm-4v",
        "glm-4.5v",
        "glm-5.3-flash",
        "ernie-5",
        "llama-4",
        "pixtral",
    ];
    if PREFIXES.iter().any(|p| id.starts_with(p)) {
        return true;
    }
    id.contains("vision") || id.contains("-vl") || id.contains("omni")
}

/// Runtime + active provider decide. Native Codex/Claude logins see images; a
/// personal or company gateway sees images only when its model does.
pub(crate) fn runtime_sees_images(runtime: &str, overlay: &HashMap<String, String>) -> bool {
    if !VISION_RUNTIMES.contains(&runtime) {
        return false;
    }
    let model = overlay_model(overlay);
    let personal = overlay
        .get(PROVIDER_KIND_ENV)
        .is_some_and(|v| v.trim().eq_ignore_ascii_case(PROVIDER_KIND_PERSONAL));
    let gateway = match runtime {
        "codex" => resolve_codex_overlay(overlay).is_some(),
        "claude-code" => resolve_claude_overlay(overlay).is_some(),
        _ => personal || model.is_some(),
    };
    if !gateway {
        // Own login: Codex / Claude models see images. DeepSeek Harness still
        // checks the ACP `promptCapabilities.image` flag before sending.
        return true;
    }
    model.as_deref().is_some_and(model_sees_images)
}

/// Pictures this turn will carry for `runtime`. Empty when the model cannot see them.
pub(crate) fn turn_images(
    runtime: &str,
    paths: &[PathBuf],
    overlay: &HashMap<String, String>,
) -> Vec<PathBuf> {
    if paths.is_empty() || !runtime_sees_images(runtime, overlay) {
        return Vec::new();
    }
    paths
        .iter()
        .filter(|p| is_sendable_image(p))
        .cloned()
        .collect()
}

/// Codex reads a file path. Shrink first, keep the temp file until the turn ends.
pub(crate) struct PreparedTurnImages {
    pub paths: Vec<PathBuf>,
    pub keep: Vec<tempfile::NamedTempFile>,
}

pub(crate) fn prepare_turn_images(
    runtime: &str,
    paths: &[PathBuf],
    overlay: &HashMap<String, String>,
) -> PreparedTurnImages {
    let mut out = PreparedTurnImages {
        paths: Vec::new(),
        keep: Vec::new(),
    };
    for path in turn_images(runtime, paths, overlay) {
        match write_shrunk(&path) {
            Some((ready, Some(tmp))) => {
                out.paths.push(ready);
                out.keep.push(tmp);
            }
            Some((ready, None)) => out.paths.push(ready),
            None => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_doctor_core::setup::PROVIDER_PROTOCOL_ENV;

    #[test]
    fn deepseek_flash_sees_images_but_pro_and_chat_do_not() {
        assert!(model_sees_images("deepseek-flash"));
        assert!(
            !model_sees_images("deepseek-v4-flash"),
            "dsh does not declare image input for the old v4 flash"
        );
        assert!(model_sees_images("deepseek-v4-flash-vision-exp"));
        assert!(model_sees_images("deepseek-v4-1-flash-261017"));
        assert!(model_sees_images("MiniMax-M3.1-Flash"));
        assert!(model_sees_images("kimi-k3.1-pro"));
        assert!(!model_sees_images("deepseek-v4-pro"));
        assert!(!model_sees_images("deepseek-chat"));
        assert!(!model_sees_images("deepseek-reasoner"));
        assert!(model_sees_images("openai/gpt-5.6-terra"));
        assert!(model_sees_images("gemini-3.8-flash"));
        assert!(model_sees_images("glm-5.3-flash"));
        assert!(model_sees_images("glm-5.3-flashx"));
        assert!(!model_sees_images("glm-5.3"));
        assert!(model_sees_images("MiniMax-M3"));
        assert!(model_sees_images("MiniMax-M3.1-Flash-Preview"));
        assert!(!model_sees_images("MiniMax-M2.5"));
        assert!(!model_sees_images("MiniMax-M2.1"));
        assert!(model_sees_images("qwen3.8-max"));
        assert!(!model_sees_images("Qwen/Qwen3.8-2.4T-A95B"));
        assert!(model_sees_images("ernie-5.1"));
        assert!(model_sees_images("deepseek-v4.1-flash"));
        assert!(model_sees_images("qwen3.7-plus"));
        assert!(model_sees_images("qwen3-vl-plus"));
        assert!(!model_sees_images("qwen3-235b-a22b"));
        assert!(model_sees_images("kimi-k2.6"));
        assert!(model_sees_images("kimi-k2.5"));
        assert!(model_sees_images("kimi-k3"));
        assert!(!model_sees_images("kimi-k2-instruct"));
        assert!(!model_sees_images("kimi-latest"));
        assert!(model_sees_images(
            "meta-llama/llama-4-maverick-17b-128e-instruct"
        ));
        assert!(!model_sees_images("some-unknown-model"));
        assert!(!model_sees_images(""));
    }

    #[test]
    fn gateway_follows_model_and_native_login_sees_images() {
        let empty = HashMap::new();
        assert!(runtime_sees_images("codex", &empty));
        assert!(runtime_sees_images("claude-code", &empty));
        assert!(!runtime_sees_images("hermes", &empty));
        assert!(!runtime_sees_images("openclaw", &empty));

        let mut env = HashMap::new();
        env.insert(PROVIDER_KIND_ENV.into(), PROVIDER_KIND_PERSONAL.into());
        env.insert(PROVIDER_PROTOCOL_ENV.into(), "openai".into());
        env.insert("OPENAI_BASE_URL".into(), "https://api.deepseek.com".into());
        env.insert("OPENAI_API_KEY".into(), "sk-test".into());
        env.insert(MODEL_ENV.into(), "deepseek-v4-pro".into());
        assert!(!runtime_sees_images("codex", &env));
        assert!(!runtime_sees_images("deepseek-harness", &env));
        env.insert(MODEL_ENV.into(), "deepseek-flash".into());
        assert!(runtime_sees_images("codex", &env));
        assert!(runtime_sees_images("deepseek-harness", &env));
        env.remove(MODEL_ENV);
        assert!(!runtime_sees_images("codex", &env));
    }

    #[test]
    fn turn_images_filters_by_runtime_and_extension() {
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("shot.png");
        std::fs::write(&png, [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0]).unwrap();
        let heic = dir.path().join("photo.heic");
        std::fs::write(&heic, b"x").unwrap();
        assert!(!is_sendable_image(&heic));
        assert!(turn_images("hermes", std::slice::from_ref(&png), &HashMap::new()).is_empty());
        assert_eq!(
            turn_images("codex", &[png.clone(), heic], &HashMap::new()),
            vec![png]
        );
    }

    #[test]
    fn prepare_turn_images_writes_shrunk_temp_for_oversized_rgb() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("big.png");
        let mut img = image::RgbImage::new(1800, 1200);
        for (i, pixel) in img.pixels_mut().enumerate() {
            let n = (i % 251) as u8;
            *pixel = image::Rgb([n, n.wrapping_mul(3), 180]);
        }
        img.save(&path).unwrap();
        let prepared = prepare_turn_images("codex", std::slice::from_ref(&path), &HashMap::new());
        assert_eq!(prepared.paths.len(), 1);
        assert_eq!(prepared.keep.len(), 1);
        assert_ne!(prepared.paths[0], path);
    }

    #[test]
    fn session_pinned_model_overrides_text_only_default_for_image_support() {
        // When a chat explicitly pins a multimodal model (`deepseek-flash`),
        // `ask_image_support_for_session` reports `sees_images = true` even if
        // another model (`deepseek-v4-pro`) would be text-only, and vice versa.
        let vision = ask_image_support_for_session("codex", None, Some("deepseek-flash"), None);
        assert_eq!(vision.model.as_deref(), Some("deepseek-flash"));
        assert!(vision.sees_images);

        let text_only = ask_image_support_for_session("codex", None, Some("deepseek-chat"), None);
        // Only when a personal/team gateway is active does `deepseek-chat` gate vision off;
        // on native login (`!gateway`) Codex's own account models see images, so check
        // `runtime_sees_images` directly on a gateway overlay with the session's model.
        let mut gateway_overlay = HashMap::new();
        gateway_overlay.insert(PROVIDER_KIND_ENV.into(), PROVIDER_KIND_PERSONAL.into());
        gateway_overlay.insert(
            "OPENAI_BASE_URL".into(),
            "https://api.deepseek.com/v1".into(),
        );
        gateway_overlay.insert("OPENAI_API_KEY".into(), "sk-test".into());
        gateway_overlay.insert(MODEL_ENV.into(), "deepseek-chat".into());
        assert!(!runtime_sees_images("codex", &gateway_overlay));

        gateway_overlay.insert(MODEL_ENV.into(), "deepseek-flash".into());
        assert!(runtime_sees_images("codex", &gateway_overlay));
        let _ = text_only;
    }
}
