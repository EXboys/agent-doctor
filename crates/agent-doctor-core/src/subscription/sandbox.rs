//! One Claude Code or Codex task inside the SkillLite sandbox.
//!
//! Team builds use the selected subscription pool account and require its exit
//! proxy. Personal builds use this computer's own Claude Code / Codex login
//! directory without a required proxy. Both open the current project folder
//! inside the sandbox and call `skilllite agent-sandbox` only.

#[cfg(unix)]
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::thread;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde::Serialize;

use super::login::account_dir;
use super::pool::{load_reported_subscriptions, team_pool_build, ReportedSubscription};
use crate::adapters::util::{discover_binary, home_join};
use crate::edition::ProductEdition;
use crate::store::open_settings_store;

const SANDBOX_META: &str = "team.sandbox";
const SANDBOX_CLAUDE_ACCOUNT_META: &str = "team.sandbox.account.claude-code";
const SANDBOX_CODEX_ACCOUNT_META: &str = "team.sandbox.account.codex";

const NO_PROXY: &str = "这个订阅号还没填出口代理。";
const MISSING_ACCOUNT: &str = "这台电脑上没有这个订阅号。";
const DISABLED: &str = "这个号已经停用。";
const NOT_LOGGED_IN: &str = "这个号还没在这台电脑登录。";
const NO_SKILLLITE: &str = "这台电脑还没装 SkillLite，先装好再开沙箱。";
const UNSUPPORTED_OS: &str = "这台电脑的系统还不能用沙箱，请换 macOS 或 Linux。";
const MISSING_WORK_DIR: &str = "先选一个存在的项目文件夹。";
const SANDBOX_TIMEOUT_SEC: u64 = 600;

/// Machine-readable readiness codes for the settings switch hint.
const BLOCKER_UNSUPPORTED_OS: &str = "unsupported_os";
const BLOCKER_NO_SKILLLITE: &str = "no_skilllite";
const BLOCKER_NO_ACCOUNT: &str = "no_account";
const BLOCKER_NO_PROXY: &str = "no_proxy";
const BLOCKER_NO_LOGIN: &str = "no_login";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SandboxDecision {
    /// Gemini and other runtimes stay on this computer's own launcher.
    Skip,
    Refuse(String),
    Run {
        runtime: &'static str,
        proxy: String,
    },
}

#[derive(Debug, Clone, Serialize)]
pub struct SandboxReport {
    pub ok: bool,
    pub summary: String,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct SandboxConfig {
    pub enabled: bool,
    /// Account name Claude Code will use in the sandbox (selected, or first ready).
    pub claude_account: Option<String>,
    /// Account name Codex will use in the sandbox (selected, or first ready).
    pub codex_account: Option<String>,
    /// Why the sandbox cannot run yet (`unsupported_os` / `no_skilllite` /
    /// `no_account` / `no_proxy` / `no_login`). `None` means ready.
    pub blocker: Option<String>,
}

fn account_meta_key(doctor_runtime: &str) -> &'static str {
    if doctor_runtime == "codex" {
        SANDBOX_CODEX_ACCOUNT_META
    } else {
        SANDBOX_CLAUDE_ACCOUNT_META
    }
}

fn doctor_runtime_of(runtime: &str) -> Option<&'static str> {
    match runtime.trim() {
        "codex" => Some("codex"),
        "claude" | "claude-code" | "" => Some("claude-code"),
        _ => None,
    }
}

fn saved_account(doctor_runtime: &str) -> Option<String> {
    if !team_pool_build() {
        return None;
    }
    open_settings_store()
        .and_then(|store| store.meta_get(account_meta_key(doctor_runtime)))
        .ok()
        .flatten()
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
}

pub fn sandbox_enabled() -> bool {
    open_settings_store()
        .and_then(|store| store.meta_get(SANDBOX_META))
        .ok()
        .flatten()
        .as_deref()
        == Some("1")
}

pub fn sandbox_config() -> SandboxConfig {
    let enabled = sandbox_enabled();
    let accounts = if team_pool_build() {
        load_reported_subscriptions().unwrap_or_default()
    } else {
        Vec::new()
    };
    let mut cfg = if team_pool_build() {
        build_sandbox_config(
            enabled,
            &accounts,
            saved_account("claude-code").as_deref(),
            saved_account("codex").as_deref(),
        )
    } else {
        SandboxConfig {
            enabled,
            claude_account: None,
            codex_account: None,
            blocker: None,
        }
    };
    cfg.blocker = sandbox_blocker(&accounts).map(str::to_string);
    cfg
}

fn build_sandbox_config(
    enabled: bool,
    accounts: &[ReportedSubscription],
    saved_claude: Option<&str>,
    saved_codex: Option<&str>,
) -> SandboxConfig {
    SandboxConfig {
        enabled,
        claude_account: effective_account_name(accounts, "claude-code", saved_claude),
        codex_account: effective_account_name(accounts, "codex", saved_codex),
        blocker: None,
    }
}

/// First hard stop that would make turning the switch on look useless.
fn sandbox_blocker(accounts: &[ReportedSubscription]) -> Option<&'static str> {
    if !cfg!(any(target_os = "macos", target_os = "linux")) {
        return Some(BLOCKER_UNSUPPORTED_OS);
    }
    if discover_binary("skilllite").binary_path.is_none() {
        return Some(BLOCKER_NO_SKILLLITE);
    }
    if team_pool_build() {
        team_sandbox_blocker(accounts)
    } else {
        personal_sandbox_blocker()
    }
}

fn team_sandbox_blocker(accounts: &[ReportedSubscription]) -> Option<&'static str> {
    let matched: Vec<_> = accounts
        .iter()
        .filter(|account| {
            !account.disabled
                && (runtime_matches(account, "claude-code") || runtime_matches(account, "codex"))
        })
        .collect();
    if matched.is_empty() {
        return Some(BLOCKER_NO_ACCOUNT);
    }
    let any_proxy = matched.iter().any(|account| has_proxy(account));
    if !any_proxy {
        return Some(BLOCKER_NO_PROXY);
    }
    None
}

fn personal_sandbox_blocker() -> Option<&'static str> {
    if personal_login_dir("claude-code").is_dir() || personal_login_dir("codex").is_dir() {
        None
    } else {
        Some(BLOCKER_NO_LOGIN)
    }
}

fn effective_account_name(
    accounts: &[ReportedSubscription],
    doctor_runtime: &str,
    preferred: Option<&str>,
) -> Option<String> {
    if let Some(name) = preferred.map(str::trim).filter(|name| !name.is_empty()) {
        if let Some(found) = accounts.iter().find(|account| {
            account.name == name && !account.disabled && runtime_matches(account, doctor_runtime)
        }) {
            return Some(found.name.clone());
        }
    }
    accounts
        .iter()
        .find(|account| {
            !account.disabled && runtime_matches(account, doctor_runtime) && has_proxy(account)
        })
        .map(|account| account.name.clone())
}

pub fn set_sandbox_enabled(on: bool) -> Result<SandboxConfig> {
    let store = open_settings_store()?;
    store.meta_set(SANDBOX_META, if on { "1" } else { "0" })?;
    Ok(sandbox_config())
}

pub fn set_sandbox_account(name: &str) -> Result<SandboxConfig> {
    if !team_pool_build() {
        bail!("订阅号沙箱只在团队版里");
    }
    let name = name.trim();
    if name.is_empty() {
        bail!("先选一个订阅号。");
    }
    let accounts = load_reported_subscriptions()?;
    let Some(account) = accounts.iter().find(|account| account.name == name) else {
        bail!(MISSING_ACCOUNT);
    };
    let Some(doctor_runtime) = doctor_runtime_of(&account.runtime) else {
        bail!("这个号不用沙箱。");
    };
    if account.disabled {
        bail!(DISABLED);
    }
    let store = open_settings_store()?;
    store.meta_set(account_meta_key(doctor_runtime), &account.name)?;
    Ok(sandbox_config())
}

/// When the sandbox is on, build the `skilllite agent-sandbox` command for
/// this Claude Code or Codex turn using the current project folder `work_dir`.
/// `Ok(None)` means the sandbox is off or does not apply to this runtime.
pub fn sandbox_launch(
    runtime: &str,
    prompt: &str,
    work_dir: &Path,
) -> Result<Option<std::process::Command>> {
    if !sandbox_enabled() {
        return Ok(None);
    }
    let prompt = prompt.trim();
    if prompt.is_empty() {
        bail!("先写一句要做的事。");
    }
    let doctor_runtime = match runtime.trim() {
        "codex" => "codex",
        "claude" | "claude-code" => "claude-code",
        _ => return Ok(None),
    };
    if !team_pool_build() {
        let sandbox_runtime = if doctor_runtime == "codex" {
            "codex"
        } else {
            "claude"
        };
        let native_dir = personal_login_dir(doctor_runtime);
        if !native_dir.is_dir() {
            let label = if doctor_runtime == "codex" {
                "Codex"
            } else {
                "Claude Code"
            };
            bail!("先在这台电脑登录 {label}。");
        }
        let view_base = home_join(&format!(".agent-doctor/sandbox/personal/{doctor_runtime}"));
        return Ok(Some(sandbox_command_for_dir(
            &native_dir,
            &view_base,
            &format!("sandbox-personal-{sandbox_runtime}"),
            work_dir,
            prompt,
            sandbox_runtime,
            None,
        )?));
    }
    let accounts = load_reported_subscriptions()?;
    let preferred = saved_account(doctor_runtime);
    let account = pick_account(&accounts, doctor_runtime, preferred.as_deref())?;
    match decide_sandbox(ProductEdition::Team, Some(&account.name), Some(account)) {
        SandboxDecision::Skip => bail!("这个号不用沙箱。"),
        SandboxDecision::Refuse(sentence) => bail!(sentence),
        SandboxDecision::Run {
            runtime: sandbox_runtime,
            proxy,
        } => {
            let subscription = account_dir(doctor_runtime, &account.name)?;
            if !subscription.is_dir() {
                bail!(NOT_LOGGED_IN);
            }
            Ok(Some(sandbox_command_for_dir(
                &subscription,
                &subscription,
                &format!("sandbox-{}", account.name),
                work_dir,
                prompt,
                sandbox_runtime,
                Some(&proxy),
            )?))
        }
    }
}

fn personal_login_dir(doctor_runtime: &str) -> PathBuf {
    let (env_key, default_rel) = if doctor_runtime == "codex" {
        ("CODEX_HOME", ".codex")
    } else {
        ("CLAUDE_CONFIG_DIR", ".claude")
    };
    if let Ok(val) = std::env::var(env_key) {
        let trimmed = val.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    home_join(default_rel)
}

fn has_proxy(account: &ReportedSubscription) -> bool {
    account
        .proxy
        .as_deref()
        .is_some_and(|proxy| !proxy.trim().is_empty())
}

fn pick_account<'a>(
    accounts: &'a [ReportedSubscription],
    doctor_runtime: &str,
    preferred: Option<&str>,
) -> Result<&'a ReportedSubscription> {
    if let Some(name) = preferred.map(str::trim).filter(|name| !name.is_empty()) {
        if let Some(chosen) = accounts
            .iter()
            .find(|account| account.name == name && runtime_matches(account, doctor_runtime))
        {
            if chosen.disabled {
                bail!("沙箱选中的号「{name}」已停用。");
            }
            if !has_proxy(chosen) {
                bail!("沙箱选中的号「{name}」还没填出口代理。");
            }
            return Ok(chosen);
        }
    }
    let matched: Vec<_> = accounts
        .iter()
        .filter(|account| !account.disabled && runtime_matches(account, doctor_runtime))
        .collect();
    if matched.is_empty() {
        let label = if doctor_runtime == "codex" {
            "Codex"
        } else {
            "Claude Code"
        };
        bail!("先登录一个 {label} 订阅号。");
    }
    matched
        .into_iter()
        .find(|account| has_proxy(account))
        .ok_or_else(|| anyhow::anyhow!(NO_PROXY))
}

fn runtime_matches(account: &ReportedSubscription, doctor_runtime: &str) -> bool {
    match doctor_runtime {
        "codex" => account.runtime == "codex",
        _ => account.runtime == "claude-code" || account.runtime.is_empty(),
    }
}

pub(crate) fn decide_sandbox(
    edition: ProductEdition,
    account_name: Option<&str>,
    account: Option<&ReportedSubscription>,
) -> SandboxDecision {
    let Some(name) = account_name.map(str::trim).filter(|name| !name.is_empty()) else {
        return SandboxDecision::Skip;
    };
    if edition != ProductEdition::Team {
        return SandboxDecision::Refuse("订阅号沙箱只在团队版里".into());
    }
    let Some(account) = account else {
        return SandboxDecision::Refuse(MISSING_ACCOUNT.into());
    };
    if account.name != name {
        return SandboxDecision::Refuse(MISSING_ACCOUNT.into());
    }
    if account.disabled {
        return SandboxDecision::Refuse(DISABLED.into());
    }
    let runtime = match account.runtime.as_str() {
        "claude-code" | "" => "claude",
        "codex" => "codex",
        _ => return SandboxDecision::Skip,
    };
    let Some(proxy) = account
        .proxy
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return SandboxDecision::Refuse(NO_PROXY.into());
    };
    SandboxDecision::Run {
        runtime,
        proxy: proxy_url(proxy),
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn sandbox_args(
    skilllite: &Path,
    account_view: &Path,
    work_dir: &Path,
    prompt: &str,
    runtime: &str,
    proxy: Option<&str>,
    run_id: &str,
) -> Vec<String> {
    let mut args = vec![
        skilllite.display().to_string(),
        "agent-sandbox".into(),
        "--account-dir".into(),
        account_view.display().to_string(),
        "--work-dir".into(),
        work_dir.display().to_string(),
        "--prompt".into(),
        prompt.to_string(),
        "--runtime".into(),
        runtime.to_string(),
    ];
    if let Some(proxy) = proxy {
        args.push("--https-proxy".into());
        args.push(proxy.to_string());
        args.push("--require-proxy".into());
        args.push("true".into());
    } else {
        args.push("--require-proxy".into());
        args.push("false".into());
    }
    args.push("--run-id".into());
    args.push(run_id.to_string());
    args
}

fn sandbox_command_for_dir(
    login_dir: &Path,
    view_base: &Path,
    run_id: &str,
    work_dir: &Path,
    prompt: &str,
    runtime: &str,
    proxy: Option<&str>,
) -> Result<std::process::Command> {
    if !cfg!(any(target_os = "macos", target_os = "linux")) {
        bail!(UNSUPPORTED_OS);
    }
    if !work_dir.is_dir() {
        bail!(MISSING_WORK_DIR);
    }
    let Some(skilllite) = discover_binary("skilllite").binary_path else {
        bail!(NO_SKILLLITE);
    };
    let view = prepare_account_view(login_dir, view_base, runtime)?;
    let args = sandbox_args(&skilllite, &view, work_dir, prompt, runtime, proxy, run_id);
    let mut cmd = crate::exec::command_for_path(&skilllite);
    cmd.args(&args[1..])
        .current_dir(work_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    Ok(cmd)
}

#[cfg(unix)]
fn prepare_account_view(login_dir: &Path, view_base: &Path, runtime: &str) -> Result<PathBuf> {
    let config_name = if runtime == "codex" {
        ".codex"
    } else {
        ".claude"
    };
    let view = view_base.with_file_name(format!(
        "{}.sandbox",
        view_base
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("account")
    ));
    fs::create_dir_all(&view)?;
    let link = view.join(config_name);
    if link.symlink_metadata().is_ok() {
        fs::remove_file(&link)?;
    }
    std::os::unix::fs::symlink(login_dir, &link)?;
    Ok(view)
}

#[cfg(not(unix))]
fn prepare_account_view(_login_dir: &Path, _view_base: &Path, _runtime: &str) -> Result<PathBuf> {
    bail!(UNSUPPORTED_OS);
}

fn proxy_url(proxy: &str) -> String {
    if proxy.starts_with("http://") || proxy.starts_with("https://") {
        proxy.to_string()
    } else {
        format!("http://{proxy}")
    }
}

pub fn run_enabled_sandbox(runtime: &str, prompt: &str, work_dir: &Path) -> Result<SandboxReport> {
    let Some(cmd) = sandbox_launch(runtime, prompt, work_dir)? else {
        bail!("沙箱没开");
    };
    let output = run_command_with_timeout(cmd, SANDBOX_TIMEOUT_SEC)?;
    Ok(report_from_output(&output))
}

fn report_from_output(output: &std::process::Output) -> SandboxReport {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let combined = if stderr.trim().is_empty() {
        stdout.to_string()
    } else {
        format!("{stdout}\n{stderr}")
    };
    let summary: String = combined
        .chars()
        .take(1500)
        .collect::<String>()
        .trim()
        .to_string();
    let ok = output.status.success();
    SandboxReport {
        ok,
        summary: if summary.is_empty() {
            if ok {
                "沙箱里的任务做完了".into()
            } else {
                "沙箱里的任务没有做完".into()
            }
        } else {
            summary
        },
    }
}

fn run_command_with_timeout(
    mut cmd: std::process::Command,
    timeout_sec: u64,
) -> Result<std::process::Output> {
    let child = cmd.spawn().context("没能打开沙箱")?;
    let pid = child.id();
    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    match rx.recv_timeout(Duration::from_secs(timeout_sec)) {
        Ok(result) => result.context("沙箱没有返回结果"),
        Err(_) => {
            crate::exec::kill_process_tree(pid);
            bail!("沙箱超过 {timeout_sec} 秒还没做完");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn account(
        name: &str,
        runtime: &str,
        proxy: Option<&str>,
        disabled: bool,
    ) -> ReportedSubscription {
        ReportedSubscription {
            name: name.into(),
            remaining: 10,
            expires_at: "未知".into(),
            disabled,
            cap: None,
            holder: None,
            proxy: proxy.map(str::to_string),
            runtime: runtime.into(),
            quota_known: true,
        }
    }

    #[test]
    fn personal_edition_refuses_a_named_subscription() {
        let row = account("work", "claude-code", Some("127.0.0.1:8080"), false);
        assert_eq!(
            decide_sandbox(ProductEdition::Personal, Some("work"), Some(&row)),
            SandboxDecision::Refuse("订阅号沙箱只在团队版里".into())
        );
    }

    #[test]
    fn a_job_without_a_subscription_stays_on_the_host_launcher() {
        assert_eq!(
            decide_sandbox(ProductEdition::Team, None, None),
            SandboxDecision::Skip
        );
    }

    #[test]
    fn gemini_stays_on_the_host_launcher() {
        let row = account("work", "gemini", Some("127.0.0.1:8080"), false);
        assert_eq!(
            decide_sandbox(ProductEdition::Team, Some("work"), Some(&row)),
            SandboxDecision::Skip
        );
    }

    #[test]
    fn claude_without_a_proxy_does_not_start() {
        let row = account("work", "claude-code", None, false);
        assert_eq!(
            decide_sandbox(ProductEdition::Team, Some("work"), Some(&row)),
            SandboxDecision::Refuse(NO_PROXY.into())
        );
    }

    #[test]
    fn disabled_account_does_not_start() {
        let row = account("work", "codex", Some("127.0.0.1:8080"), true);
        assert_eq!(
            decide_sandbox(ProductEdition::Team, Some("work"), Some(&row)),
            SandboxDecision::Refuse(DISABLED.into())
        );
    }

    #[test]
    fn pick_account_prefers_selected_over_first_ready() {
        let rows = vec![
            account("first", "claude-code", Some("127.0.0.1:8080"), false),
            account("second", "claude-code", Some("127.0.0.1:8081"), false),
        ];
        let picked = pick_account(&rows, "claude-code", Some("second")).unwrap();
        assert_eq!(picked.name, "second");
    }

    #[test]
    fn pick_account_refuses_disabled_selected_instead_of_silently_switching() {
        let rows = vec![
            account("first", "codex", Some("127.0.0.1:8080"), false),
            account("chosen", "codex", Some("127.0.0.1:8081"), true),
        ];
        let err = pick_account(&rows, "codex", Some("chosen")).unwrap_err();
        assert!(err.to_string().contains("chosen"));
    }

    #[test]
    fn pick_account_falls_back_when_selected_was_removed() {
        let rows = vec![account(
            "first",
            "claude-code",
            Some("127.0.0.1:8080"),
            false,
        )];
        let picked = pick_account(&rows, "claude-code", Some("gone")).unwrap();
        assert_eq!(picked.name, "first");
    }

    #[test]
    fn sandbox_config_reports_effective_accounts_per_runtime() {
        let rows = vec![
            account("c1", "claude-code", Some("127.0.0.1:8080"), false),
            account("c2", "claude-code", Some("127.0.0.1:8081"), false),
            account("x1", "codex", Some("127.0.0.1:8082"), false),
            account("g1", "gemini", Some("127.0.0.1:8083"), false),
        ];
        let cfg = build_sandbox_config(true, &rows, Some("c2"), None);
        assert_eq!(
            cfg,
            SandboxConfig {
                enabled: true,
                claude_account: Some("c2".into()),
                codex_account: Some("x1".into()),
                blocker: None,
            }
        );
    }

    #[test]
    fn team_blocker_names_the_missing_piece() {
        assert_eq!(team_sandbox_blocker(&[]), Some(BLOCKER_NO_ACCOUNT));
        assert_eq!(
            team_sandbox_blocker(&[account("work", "claude-code", None, false)]),
            Some(BLOCKER_NO_PROXY)
        );
        assert_eq!(
            team_sandbox_blocker(&[account(
                "work",
                "claude-code",
                Some("127.0.0.1:8080"),
                false
            )]),
            None
        );
        assert_eq!(
            team_sandbox_blocker(&[account("gone", "gemini", Some("127.0.0.1:8080"), false)]),
            Some(BLOCKER_NO_ACCOUNT)
        );
    }

    #[test]
    fn sandbox_command_uses_project_work_directory_and_requires_the_proxy() {
        let work = Path::new("/tmp/agent-doctor-sandbox-project");
        let view = Path::new("/tmp/agent-doctor-sandbox-account");
        let args = sandbox_args(
            Path::new("skilllite"),
            view,
            work,
            "用三句话写一段说明。",
            "claude",
            Some("http://127.0.0.1:8080"),
            "job-1",
        );
        assert!(args.contains(&"agent-sandbox".into()));
        assert!(args.contains(&"--require-proxy".into()));
        assert!(args.contains(&"true".into()));
        let dir_pos = args.iter().position(|arg| arg == "--work-dir").unwrap();
        assert_eq!(args[dir_pos + 1], work.display().to_string());
        let runtime = args.iter().position(|arg| arg == "--runtime").unwrap();
        assert_eq!(args[runtime + 1], "claude");
    }

    #[test]
    fn sandbox_args_without_proxy_allows_direct_network() {
        let work = Path::new("/tmp/agent-doctor-sandbox-project");
        let view = Path::new("/tmp/agent-doctor-sandbox-account");
        let args = sandbox_args(
            Path::new("skilllite"),
            view,
            work,
            "hi",
            "codex",
            None,
            "sandbox-personal-codex",
        );
        assert!(!args.contains(&"--https-proxy".into()));
        let req = args
            .iter()
            .position(|arg| arg == "--require-proxy")
            .unwrap();
        assert_eq!(args[req + 1], "false");
    }

    #[cfg(unix)]
    #[test]
    fn account_view_points_at_the_login_directory() {
        let root = tempfile::tempdir().unwrap();
        let subscription = root.path().join("work");
        fs::create_dir(&subscription).unwrap();
        fs::write(subscription.join(".credentials.json"), "{}").unwrap();
        let view = prepare_account_view(&subscription, &subscription, "claude").unwrap();
        let link = view.join(".claude");
        assert!(link.symlink_metadata().unwrap().file_type().is_symlink());
        assert_eq!(fs::read_link(&link).unwrap(), subscription);
    }
}
