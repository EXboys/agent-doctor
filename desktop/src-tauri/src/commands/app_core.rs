use agent_doctor_core::{
    apply_profile_model, execute_skills_sync, load_profiles, run_doctor, runtime_catalog,
    set_runtime_model, use_profile, ApplyReport, DoctorReport, HermesAdapter, HermesProfilePreset,
    HermesSettings, ProfilesDocument, RuntimeModelPreset, SkillsSyncOptions, SyncReport,
    UseProfileReport,
};
use tauri::{Emitter, Manager};
use tauri_plugin_opener::OpenerExt;

#[tauri::command]
pub async fn run_sync_command() -> Result<SyncReport, String> {
    tauri::async_runtime::spawn_blocking(|| {
        execute_skills_sync(&SkillsSyncOptions {
            dry_run: false,
            only_skills: Vec::new(),
            runtime_target: None,
            pack_or_bundle_id: None,
            source_override: None,
        })
        .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn list_installed_ask_agents_command() -> Vec<agent_doctor_core::InstalledAgent> {
    // Resolves every runtime binary across PATH (hundreds of stats, plus a
    // one-shot `npm prefix -g`). A sync command runs on the UI thread and
    // stalls the window on every focus.
    tauri::async_runtime::spawn_blocking(agent_doctor_prompt::installed_ask_agents)
        .await
        .unwrap_or_default()
}

#[tauri::command]
pub async fn run_doctor_command(app: tauri::AppHandle) -> Result<DoctorReport, String> {
    let report = tauri::async_runtime::spawn_blocking(run_doctor)
        .await
        .map_err(|error| error.to_string())?;
    crate::tray::remember_tray_health(&app, &report);
    crate::tray::update_tray_tooltip(&app);
    remember_doctor_report(&report);
    // The resources window scans on its own. Push that result to the home so a
    // newly installed agent shows up without another click on 扫描.
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.emit("doctor-report", &report);
    }
    Ok(report)
}

#[tauri::command]
pub fn list_profiles_command() -> ProfilesDocument {
    load_profiles().unwrap_or(ProfilesDocument {
        active: None,
        profiles: Default::default(),
    })
}

#[tauri::command]
pub fn use_profile_command(name: String) -> Result<UseProfileReport, String> {
    use_profile(&name).map_err(|error| error.to_string())
}

#[tauri::command]
pub fn get_hermes_model_command() -> Result<HermesSettings, String> {
    HermesAdapter
        .read_settings()
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn set_hermes_model_command(
    provider: String,
    model: String,
    base_url: String,
    api_key: Option<String>,
) -> Result<ApplyReport, String> {
    set_runtime_model(
        "hermes",
        RuntimeModelPreset {
            provider,
            model,
            base_url,
        },
        api_key.as_deref(),
    )
    .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn apply_profile_model_command(
    profile: String,
    provider: String,
    model: String,
    base_url: String,
) -> Result<ApplyReport, String> {
    apply_profile_model(
        &profile,
        HermesProfilePreset {
            provider,
            model,
            base_url,
        },
    )
    .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn open_browser_url_command(url: String, app: tauri::AppHandle) -> Result<(), String> {
    let trimmed = url.trim().to_string();
    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        return Err("仅支持打开 http/https 链接".to_string());
    }
    tauri::async_runtime::spawn_blocking(move || {
        if agent_doctor_core::open_url(&trimmed).is_ok() {
            return Ok(());
        }
        app.opener()
            .open_url(&trimmed, None::<&str>)
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn open_path_command(path: String, app: tauri::AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let candidate = std::path::Path::new(&path);
        // The webview can only ask for paths this app printed itself, but an
        // injected page would ride the same invoke. Only folders and plain
        // documents open, so "reveal this file" can never turn into launching
        // an executable container.
        let meta = std::fs::metadata(candidate).map_err(|err| format!("{path} 不存在（{err}）"))?;
        if !meta.is_dir() && !is_document_path(candidate) {
            return Err(format!("出于安全考虑，不打开 {path}"));
        }
        app.opener()
            .open_path(path, None::<&str>)
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

pub(crate) fn is_document_path(path: &std::path::Path) -> bool {
    if path.file_name().and_then(|name| name.to_str()) == Some(".env") {
        return true;
    }
    matches!(
        path.extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| ext.to_ascii_lowercase())
            .as_deref(),
        Some(
            "png"
                | "jpg"
                | "jpeg"
                | "gif"
                | "webp"
                | "svg"
                | "txt"
                | "md"
                | "json"
                | "yaml"
                | "yml"
                | "toml"
                | "log"
                | "env"
                | "pdf"
        )
    )
}

/// Catalog entry as the UI expects it: core's catalog plus the ask flag,
/// which only `agent-doctor-prompt` knows (the core registry is ask-agnostic).
#[derive(Clone, Debug, serde::Serialize)]
pub struct RuntimeCatalogEntryDto {
    id: &'static str,
    label: &'static str,
    ask: bool,
    opens_app: bool,
    browser_mcp: bool,
    skill_mount: bool,
}

#[tauri::command]
pub fn runtime_catalog_command() -> Vec<RuntimeCatalogEntryDto> {
    let ask_ids = agent_doctor_prompt::ask_runtime_ids();
    runtime_catalog()
        .into_iter()
        .map(|entry| RuntimeCatalogEntryDto {
            id: entry.id,
            label: entry.label,
            ask: ask_ids.contains(&entry.id),
            opens_app: entry.opens_app,
            browser_mcp: entry.browser_mcp,
            skill_mount: entry.skill_mount,
        })
        .collect()
}

/// The user pressed "上报日志" on a missed-allow card. The click is the
/// consent — nothing reports automatically — and the payload is anonymous:
/// ids, tool names, error classes, timings; never chat content.
#[tauri::command]
pub async fn report_prompt_log_command() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(|| {
        let log = crate::prompt_log::read_log()
            .filter(|text| !text.trim().is_empty())
            .ok_or_else(|| "no prompt log yet".to_string())?;
        let store =
            agent_doctor_core::store::open_settings_store().map_err(|e| format!("{e:#}"))?;
        let install_id =
            agent_doctor_core::install_ping::install_id(&store).map_err(|e| format!("{e:#}"))?;
        let report = agent_doctor_core::client_log::ClientLogReport {
            install_id,
            version: env!("CARGO_PKG_VERSION"),
            os: std::env::consts::OS,
            arch: std::env::consts::ARCH,
            client: "desktop",
            reason: agent_doctor_core::client_log::REASON_ALLOW_MISSED.into(),
            log,
            note: None,
            runtime: None,
            turn_status: None,
        };
        agent_doctor_core::client_log::send_client_log(&report).map_err(|e| format!("{e:#}"))
    })
    .await
    .map_err(|error| error.to_string())?
}

/// A rating click or a feedback-form submit. Same anonymous payload as the
/// missed-allow report; the empty log simply travels empty instead of
/// failing the report, because a fresh install has nothing to attach.
#[tauri::command]
pub async fn report_feedback_command(
    reason: String,
    note: Option<String>,
    runtime: Option<String>,
    turn_status: Option<String>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let log = crate::prompt_log::read_log().unwrap_or_default();
        let store =
            agent_doctor_core::store::open_settings_store().map_err(|e| format!("{e:#}"))?;
        let install_id =
            agent_doctor_core::install_ping::install_id(&store).map_err(|e| format!("{e:#}"))?;
        let report = agent_doctor_core::client_log::ClientLogReport {
            install_id,
            version: env!("CARGO_PKG_VERSION"),
            os: std::env::consts::OS,
            arch: std::env::consts::ARCH,
            client: "desktop",
            reason,
            log,
            note: agent_doctor_core::client_log::clean_note(&note.unwrap_or_default()),
            runtime: runtime
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty()),
            turn_status: turn_status
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty()),
        };
        agent_doctor_core::client_log::send_client_log(&report).map_err(|e| format!("{e:#}"))
    })
    .await
    .map_err(|error| error.to_string())?
}

static LAST_DOCTOR_REPORT: std::sync::Mutex<Option<DoctorReport>> = std::sync::Mutex::new(None);

pub(crate) fn remember_doctor_report(report: &DoctorReport) {
    if let Ok(mut slot) = LAST_DOCTOR_REPORT.lock() {
        *slot = Some(report.clone());
    }
}

/// Last finished doctor scan, so the toolbox can paint agents immediately.
#[tauri::command]
pub fn cached_doctor_report_command() -> Option<DoctorReport> {
    LAST_DOCTOR_REPORT.lock().ok().and_then(|slot| slot.clone())
}
