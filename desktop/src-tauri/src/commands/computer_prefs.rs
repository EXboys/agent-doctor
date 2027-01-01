//! Tauri IPC commands for desktop computer-use mode (`drive` / `background` /
//! `guide` / `dry-run`), privacy app exclusions, per-app prompt notes,
//! strict loopback `whisper-local` settings, readiness diagnostics, and
//! six-clock latency records.

use std::fs;

use serde::Serialize;

use agent_doctor_core::computer_clock::{recent_clocks, ClockRecord};
use agent_doctor_core::computer_prefs::{
    effective_computer_mode, load_app_notes, load_computer_companion, load_computer_privacy,
    load_whisper_local, save_app_notes, set_computer_companion, set_computer_mode,
    set_computer_privacy, set_whisper_local, AppNotesConfig, ComputerCompanion, ComputerMode,
    ComputerPrefs, ComputerPrivacy, WhisperLocalConfig,
};
use agent_doctor_core::store::agent_doctor_config_dir;

#[tauri::command]
pub fn computer_get_mode() -> String {
    effective_computer_mode().as_str().to_string()
}

#[derive(Serialize)]
pub struct SetComputerModeResult {
    #[serde(flatten)]
    pub prefs: ComputerPrefs,
    pub effective_mode: ComputerMode,
    pub env_override: bool,
}

#[tauri::command]
pub fn computer_set_mode(
    app: tauri::AppHandle,
    mode: String,
) -> Result<SetComputerModeResult, String> {
    use tauri::Emitter;

    let parsed = ComputerMode::parse(&mode).ok_or_else(|| {
        format!("不支持的操作模式：{mode}（可选：drive / background / guide / dry-run）")
    })?;
    let prefs = set_computer_mode(parsed).map_err(|err| err.to_string())?;
    let effective_mode = effective_computer_mode();
    crate::computer_esc_stop::refresh_mode_overlay();
    let _ = app.emit(
        "computer-mode-changed",
        serde_json::json!({ "mode": effective_mode.as_str() }),
    );
    Ok(SetComputerModeResult {
        prefs,
        effective_mode,
        env_override: effective_mode != parsed,
    })
}

#[tauri::command]
pub fn computer_live_state() -> serde_json::Value {
    crate::computer_esc_stop::current_live_state()
}

#[tauri::command]
pub fn computer_stop_runs() -> usize {
    crate::computer_esc_stop::stop_computer_runs()
}

#[tauri::command]
pub fn voice_ptt_toggle() {
    crate::voice_ptt::toggle();
}

#[tauri::command]
pub fn voice_ptt_cancel() {
    crate::voice_ptt::cancel();
}

#[tauri::command]
pub fn voice_ptt_set_route(route: String) {
    crate::voice_ptt::set_route(&route);
}

#[tauri::command]
pub fn voice_ptt_state() -> serde_json::Value {
    crate::voice_ptt::current_state()
}

#[tauri::command]
pub fn live_duplex_get_prefs() -> agent_doctor_live::LivePrefs {
    crate::live_duplex::get_prefs()
}

#[tauri::command]
pub fn live_duplex_set_prefs(
    app: tauri::AppHandle,
    prefs: agent_doctor_live::LivePrefs,
) -> Result<agent_doctor_live::LivePrefs, String> {
    crate::live_duplex::set_prefs(&app, prefs)
}

#[tauri::command]
pub fn live_duplex_state() -> agent_doctor_live::LiveSnapshot {
    crate::live_duplex::current_state()
}

// Connecting can take seconds. Off the main thread, so the window keeps painting.
#[tauri::command(async)]
pub fn live_duplex_start(
    app: tauri::AppHandle,
    region: Option<String>,
    direct_to_agent: Option<bool>,
) -> Result<agent_doctor_live::LiveSnapshot, String> {
    crate::live_duplex::start(&app, region, direct_to_agent.unwrap_or(false))
}

#[tauri::command(async)]
pub fn live_duplex_stop(app: tauri::AppHandle) -> agent_doctor_live::LiveSnapshot {
    crate::live_duplex::stop(&app)
}

/// The Ask window's answer to one request from the call.
#[tauri::command]
pub fn live_task_reply(id: String, output: serde_json::Value, is_error: bool) -> bool {
    crate::live_tasks::deliver(&id, output.to_string(), is_error)
}

#[tauri::command]
pub fn live_task_report(
    state: agent_doctor_live::LiveTaskState,
    text: String,
    speech: Option<String>,
) {
    crate::live_duplex::report_task(state, text, speech.unwrap_or_default());
}

#[tauri::command]
pub fn live_duplex_set_muted(muted: bool) -> agent_doctor_live::LiveSnapshot {
    crate::live_duplex::set_muted(muted)
}

#[tauri::command]
pub fn live_duplex_test_aec() -> Result<agent_doctor_live::LiveSnapshot, String> {
    crate::live_duplex::test_aec()
}

#[tauri::command]
pub async fn live_duplex_key_status() -> Result<crate::live_duplex::LiveDuplexAccess, String> {
    // Official permission is read with a blocking HTTP client. Keep that off the async runtime.
    tauri::async_runtime::spawn_blocking(crate::live_duplex::key_status)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn live_duplex_save_key(
    app: tauri::AppHandle,
    vendor: String,
    api_key: String,
) -> Result<crate::live_duplex::LiveDuplexAccess, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::live_duplex::save_key(&app, &vendor, &api_key)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub fn computer_get_companion() -> ComputerCompanion {
    load_computer_companion()
}

#[tauri::command]
pub fn computer_set_companion(
    app: tauri::AppHandle,
    companion: ComputerCompanion,
) -> Result<ComputerPrefs, String> {
    use tauri::Emitter;

    let prefs = set_computer_companion(companion).map_err(|err| err.to_string())?;
    crate::computer_esc_stop::refresh_companion_overlay();
    let _ = app.emit(
        "computer-companion-changed",
        serde_json::json!({
            "enabled": prefs.companion.enabled,
            "mouseTakeover": prefs.companion.mouse_takeover,
        }),
    );
    Ok(prefs)
}

#[tauri::command]
pub fn computer_get_privacy() -> ComputerPrivacy {
    load_computer_privacy()
}

#[tauri::command]
pub fn computer_set_privacy(privacy: ComputerPrivacy) -> Result<ComputerPrefs, String> {
    set_computer_privacy(privacy).map_err(|err| err.to_string())
}

#[tauri::command]
pub fn computer_get_app_notes() -> AppNotesConfig {
    load_app_notes()
}

#[tauri::command]
pub fn computer_add_app_note(app: String, note: String) -> Result<AppNotesConfig, String> {
    let mut cfg = load_app_notes();
    cfg.add_note(&app, &note).map_err(|err| err.to_string())?;
    save_app_notes(&cfg).map_err(|err| err.to_string())?;
    Ok(cfg)
}

#[tauri::command]
pub fn computer_remove_app_note(app: String, index: usize) -> Result<AppNotesConfig, String> {
    let mut cfg = load_app_notes();
    cfg.remove_note(&app, index);
    save_app_notes(&cfg).map_err(|err| err.to_string())?;
    Ok(cfg)
}

#[tauri::command]
pub fn computer_clear_app_notes(app: Option<String>) -> Result<AppNotesConfig, String> {
    let mut cfg = load_app_notes();
    match app.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(name) => {
            cfg.clear_app(name);
        }
        None => cfg.apps.clear(),
    }
    save_app_notes(&cfg).map_err(|err| err.to_string())?;
    Ok(cfg)
}

#[tauri::command]
pub fn computer_clear_app_hints() {
    agent_doctor_computer::clear_app_hints();
}

#[derive(serde::Serialize)]
pub struct ComputerSkillDraftItem {
    pub app: String,
    pub slug: String,
    pub preview: String,
}

fn skill_slug_for_app(app: &str) -> String {
    let raw: String = app
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .trim_matches('-')
        .to_string();
    if raw.is_empty() {
        "computer-workflow".to_string()
    } else {
        format!("computer-{raw}")
    }
}

#[tauri::command]
pub fn computer_list_skill_drafts() -> Vec<ComputerSkillDraftItem> {
    agent_doctor_computer::list_suggested_skill_drafts()
        .into_iter()
        .map(|(app, md)| {
            let preview = md
                .lines()
                .find(|line| line.starts_with("- `"))
                .map(|line| line.trim_start_matches("- ").trim_matches('`').to_string())
                .unwrap_or_else(|| app.clone());
            ComputerSkillDraftItem {
                slug: skill_slug_for_app(&app),
                app,
                preview,
            }
        })
        .collect()
}

fn workspace_skills_base_dir() -> Result<std::path::PathBuf, String> {
    agent_doctor_core::workspace::load_workspaces()
        .ok()
        .and_then(|doc| {
            let active_name = doc.active.as_deref()?;
            let entry = doc.workspaces.get(active_name)?;
            Some(
                std::path::PathBuf::from(&entry.path)
                    .join(".claude")
                    .join("skills"),
            )
        })
        .or_else(|| dirs::home_dir().map(|home| home.join(".claude").join("skills")))
        .ok_or_else(|| "找不到可保存技能的目录。".to_string())
}

#[derive(serde::Serialize)]
pub struct SavedComputerSkillItem {
    pub slug: String,
    pub title: String,
    pub preview: String,
    pub steps: Vec<String>,
    pub shortcuts: Vec<String>,
    pub surfaces: Vec<String>,
    pub params: Vec<String>,
    pub content: String,
}

fn is_self_evolving_skill_markdown(slug: &str, content: &str) -> bool {
    if !slug.starts_with("computer-") || slug == "computer-use" {
        return false;
    }
    content.contains("source: computer-self-evolution") || content.contains("## 已验证的高频步骤")
}

struct ParsedSkillSections {
    steps: Vec<String>,
    shortcuts: Vec<String>,
    surfaces: Vec<String>,
    params: Vec<String>,
}

fn parse_skill_sections(content: &str) -> ParsedSkillSections {
    let mut steps = Vec::new();
    let mut shortcuts = Vec::new();
    let mut surfaces = Vec::new();
    let mut params = Vec::new();
    let mut section = "";
    for raw in content.lines() {
        let line = raw.trim();
        if line.starts_with("## ") {
            section = line;
            continue;
        }
        if let Some(rest) = line.strip_prefix("- ") {
            let cleaned = rest.trim().trim_matches('`').trim();
            if cleaned.is_empty() {
                continue;
            }
            if section.contains("已验证的高频步骤") {
                steps.push(cleaned.to_string());
            } else if section.contains("常用快捷键") {
                for key in cleaned.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    shortcuts.push(key.to_string());
                }
            } else if section.contains("涉及执行面") {
                let s = cleaned.to_ascii_lowercase();
                if !surfaces.contains(&s) {
                    surfaces.push(s);
                }
            } else if section.contains("可替换参数") {
                let p = cleaned.trim_matches(|c| c == '{' || c == '}').trim();
                if !p.is_empty() && !params.iter().any(|x| x == p) {
                    params.push(p.to_string());
                }
            }
        }
    }
    if surfaces.is_empty() {
        surfaces.push("computer".to_string());
    }
    ParsedSkillSections {
        steps,
        shortcuts,
        surfaces,
        params,
    }
}

#[tauri::command]
pub fn computer_list_saved_skills() -> Vec<SavedComputerSkillItem> {
    let Ok(base_dir) = workspace_skills_base_dir() else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(&base_dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let slug = entry.file_name().to_string_lossy().to_string();
        if !slug.starts_with("computer-") || slug == "computer-use" {
            continue;
        }
        let skill_file = entry.path().join("SKILL.md");
        let Ok(content) = std::fs::read_to_string(&skill_file) else {
            continue;
        };
        if !is_self_evolving_skill_markdown(&slug, &content) {
            continue;
        }
        let title = content
            .lines()
            .find_map(|line| line.strip_prefix("# ").map(str::trim))
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| slug.trim_start_matches("computer-").to_string());
        let parsed = parse_skill_sections(&content);
        let preview = parsed.steps.first().cloned().unwrap_or_default();
        out.push(SavedComputerSkillItem {
            slug,
            title,
            preview,
            steps: parsed.steps,
            shortcuts: parsed.shortcuts,
            surfaces: parsed.surfaces,
            params: parsed.params,
            content,
        });
    }
    out.sort_by(|a, b| a.slug.cmp(&b.slug));
    out
}

#[tauri::command]
pub fn computer_delete_saved_skill(slug: String) -> Result<(), String> {
    let slug = slug.trim();
    if !slug.starts_with("computer-")
        || slug == "computer-use"
        || !slug.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return Err("无效的技能名称。".into());
    }
    let base_dir = workspace_skills_base_dir()?;
    let target_dir = base_dir.join(slug);
    let skill_file = target_dir.join("SKILL.md");
    if let Ok(content) = std::fs::read_to_string(&skill_file) {
        if !is_self_evolving_skill_markdown(slug, &content) {
            return Err("只能删除自动学到的操作技能。".into());
        }
    }
    if target_dir.exists() {
        std::fs::remove_dir_all(&target_dir).map_err(|err| format!("删除技能失败：{err}"))?;
    }
    Ok(())
}

#[tauri::command]
pub fn computer_save_skill_draft(app: String) -> Result<String, String> {
    let app = app.trim();
    if app.is_empty() {
        return Err("请先选择要保存的软件。".into());
    }
    let Some(markdown) = agent_doctor_computer::suggested_skill_draft(app) else {
        return Err("这个软件还没有沉淀出可复用的多步流程。".into());
    };
    let slug = skill_slug_for_app(app);
    let base_dir = workspace_skills_base_dir()?;
    let target_dir = base_dir.join(&slug);
    std::fs::create_dir_all(&target_dir).map_err(|err| format!("创建技能目录失败：{err}"))?;
    let target_file = target_dir.join("SKILL.md");
    std::fs::write(&target_file, markdown).map_err(|err| format!("写入技能文件失败：{err}"))?;
    Ok(target_file.to_string_lossy().to_string())
}

#[tauri::command]
pub fn computer_set_app_notes_enabled(enabled: bool) -> Result<AppNotesConfig, String> {
    let mut cfg = load_app_notes();
    cfg.enabled = enabled;
    save_app_notes(&cfg).map_err(|err| err.to_string())?;
    Ok(cfg)
}

#[tauri::command]
pub fn computer_get_whisper_local() -> WhisperLocalConfig {
    load_whisper_local()
}

#[tauri::command]
pub fn computer_set_whisper_local(config: WhisperLocalConfig) -> Result<ComputerPrefs, String> {
    set_whisper_local(config).map_err(|err| err.to_string())
}

#[tauri::command]
pub fn computer_probe_whisper_local() -> Result<String, String> {
    crate::speech::whisper_local::probe_server().map_err(|err| err.to_string())
}

#[tauri::command]
pub fn computer_recent_clocks(limit: Option<usize>) -> Vec<ClockRecord> {
    recent_clocks(limit.unwrap_or(50))
}

#[derive(Debug, Clone, Serialize)]
pub struct ReadinessProblem {
    pub id: &'static str,
    pub label: &'static str,
    pub summary: &'static str,
    pub settings_url: Option<&'static str>,
    pub requires_restart: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ComputerReadiness {
    pub platform: &'static str,
    pub checked_at_ms: u64,
    pub mode: String,
    pub accessibility: bool,
    pub screen_recording: bool,
    pub input_monitoring: bool,
    pub ready: bool,
    pub problems: Vec<ReadinessProblem>,
}

/// Probe the desktop app's own permissions (never keys or user text) and write
/// `agent_doctor_config_dir()/readiness.json`.
pub fn refresh_readiness_file() -> ComputerReadiness {
    let readiness = probe_readiness();
    if let Some(dir) = agent_doctor_config_dir() {
        let _ = fs::create_dir_all(&dir);
        if let Ok(json) = serde_json::to_string_pretty(&readiness) {
            let _ = fs::write(dir.join("readiness.json"), json);
        }
    }
    readiness
}

#[tauri::command]
pub fn computer_get_readiness() -> ComputerReadiness {
    refresh_readiness_file()
}

fn probe_readiness() -> ComputerReadiness {
    let checked_at_ms = ClockRecord::now_ms();
    let mode = effective_computer_mode().as_str().to_string();

    #[cfg(target_os = "macos")]
    {
        const MAC_ACC: &str = "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_Accessibility";
        const MAC_SCR: &str = "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_ScreenCapture";
        const MAC_INP: &str = "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_ListenEvent";

        #[link(name = "ApplicationServices", kind = "framework")]
        extern "C" {
            fn AXIsProcessTrusted() -> u8;
        }
        #[link(name = "CoreGraphics", kind = "framework")]
        extern "C" {
            fn CGPreflightScreenCaptureAccess() -> bool;
        }
        #[link(name = "IOKit", kind = "framework")]
        extern "C" {
            // kIOHIDRequestTypeListenEvent = 1; kIOHIDAccessTypeGranted = 0
            fn IOHIDCheckAccess(request_type: u32) -> u32;
        }

        let accessibility = unsafe { AXIsProcessTrusted() != 0 };
        let screen_recording = unsafe { CGPreflightScreenCaptureAccess() };
        let input_monitoring = unsafe { IOHIDCheckAccess(1) == 0 };

        let mut problems = Vec::new();
        if !accessibility {
            problems.push(ReadinessProblem {
                id: "accessibility",
                label: "辅助功能",
                summary: "还没打开本应用的「辅助功能」开关，所以无法点击或输入。",
                settings_url: Some(MAC_ACC),
                requires_restart: false,
            });
        }
        if !screen_recording {
            problems.push(ReadinessProblem {
                id: "screen_recording",
                label: "录屏与系统录音",
                summary:
                    "还没打开本应用的「录屏与系统录音」开关；勾完后需要完全退出再重新打开应用。",
                settings_url: Some(MAC_SCR),
                requires_restart: true,
            });
        }
        if !input_monitoring {
            problems.push(ReadinessProblem {
                id: "input_monitoring",
                label: "输入监控（可选）",
                summary: "未开启「输入监控」时，部分键盘接管检测可能不生效。",
                settings_url: Some(MAC_INP),
                requires_restart: true,
            });
        }
        let ready = accessibility && screen_recording;
        ComputerReadiness {
            platform: "macos",
            checked_at_ms,
            mode,
            accessibility,
            screen_recording,
            input_monitoring,
            ready,
            problems,
        }
    }

    #[cfg(not(target_os = "macos"))]
    {
        let platform = if cfg!(windows) { "windows" } else { "linux" };
        ComputerReadiness {
            platform,
            checked_at_ms,
            mode,
            accessibility: true,
            screen_recording: true,
            input_monitoring: true,
            ready: true,
            problems: Vec::new(),
        }
    }
}
