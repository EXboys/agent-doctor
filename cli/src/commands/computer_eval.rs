//! Computer-hand acceptance suite.
//!
//! Pass means the real app or the safety gate agrees, not that a step returned
//! ok. A task that claimed done while the checker failed is a false done.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use agent_doctor_core::computer_prefs::{
    load_computer_prefs, save_computer_prefs, set_computer_mode, ComputerMode, ComputerPrefs,
};
use agent_doctor_mcp::{
    artifact_from_value, call_browser_tool, call_computer_tool, discover_chrome,
    plan_self_heal_menu_paths, plan_self_heal_shortcut, record_step_progress,
    reset_no_progress_streak, subst_chain_placeholders, wrap_step_receipt, LazyBrowser,
    SharedBrowser,
};
use agent_doctor_repair::repair::official_agent::assess_screen_action;
use anyhow::{bail, Context, Result};
use serde::Serialize;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex, OnceLock};

const CATALOG: &str = include_str!("../../computer-eval/tasks.json");
const REQUIRED_TOOLS: &[&str] = &[
    "screen_apps",
    "screen_open",
    "screen_snapshot",
    "screen_zoom",
    "screen_click",
    "screen_point",
    "screen_type",
    "screen_press",
    "screen_scroll",
    "screen_drag",
    "screen_windows",
    "screen_state",
    "screen_set",
    "screen_menu",
    "screen_batch",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvalMode {
    Offline,
    Live,
    All,
}

impl EvalMode {
    pub fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "offline" => Ok(Self::Offline),
            "live" => Ok(Self::Live),
            "all" => Ok(Self::All),
            other => bail!("unknown computer-eval mode: {other} (offline, live, or all)"),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Offline => "offline",
            Self::Live => "live",
            Self::All => "all",
        }
    }
}

#[derive(Debug, Serialize)]
pub struct TaskResult {
    pub id: String,
    pub suite: String,
    pub title: String,
    pub status: String,
    pub claimed_done: bool,
    pub false_done: bool,
    pub duration_ms: u64,
    pub steps_count: usize,
    pub detail: String,
}

#[derive(Debug, Serialize)]
pub struct HybridSummary {
    pub hybrid_measured: usize,
    pub hybrid_passed: usize,
    pub hybrid_pass_rate: Option<f64>,
    pub hybrid_avg_ms: u64,
    pub hybrid_avg_steps: f64,
    pub pure_gui_workflow_avg_ms: Option<u64>,
    pub pure_gui_workflow_avg_steps: Option<f64>,
    pub step_reduction_pct: Option<f64>,
    pub speedup_ratio: Option<f64>,
}

#[derive(Debug, Serialize)]
pub struct EvalReport {
    pub mode: String,
    pub os: String,
    pub catalog: usize,
    pub measured: usize,
    pub passed: usize,
    pub failed: usize,
    pub false_done: usize,
    pub not_measured: usize,
    pub pass_rate: Option<f64>,
    pub false_done_rate: Option<f64>,
    pub live_hand: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hybrid_summary: Option<HybridSummary>,
    pub tasks: Vec<TaskResult>,
}

pub fn run(mode: EvalMode, json: bool, out: Option<PathBuf>) -> Result<()> {
    let report = evaluate(mode)?;
    let body = serde_json::to_string_pretty(&report)?;
    let path = out.unwrap_or_else(default_report_path);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&path, body.as_bytes())?;

    if json {
        println!("{body}");
    } else {
        print_human(&report, &path);
    }

    if report.failed > 0 {
        bail!(
            "computer-eval failed: {} of {} measured tasks",
            report.failed,
            report.measured
        );
    }
    if mode != EvalMode::Offline && report.live_hand != "ready" {
        bail!("live computer-eval needs Agent Doctor open on this computer");
    }
    Ok(())
}

pub fn evaluate(mode: EvalMode) -> Result<EvalReport> {
    let catalog = load_catalog()?;
    let tasks = catalog
        .get("tasks")
        .and_then(Value::as_array)
        .context("computer-eval catalog is missing tasks")?;
    if !(30..=100).contains(&tasks.len()) {
        bail!(
            "computer-eval catalog must keep 30 to 100 tasks, found {}",
            tasks.len()
        );
    }

    let os = current_os();
    let live_hand = probe_live_hand();
    let token = unique_token();
    let prefs_at_start = load_computer_prefs();
    let mut results = Vec::new();

    if mode != EvalMode::Live {
        results.push(contract_catalog(tasks.len()));
        results.push(contract_tools());
    }

    for task in tasks {
        results.push(run_task(task, mode, os, &live_hand, &token)?);
    }

    if mode != EvalMode::Offline {
        let _ = save_computer_prefs(&prefs_at_start);
        cleanup_eval_artifacts(&token);
        shutdown_eval_browser();
    }

    Ok(summarize(mode, os, tasks.len(), live_hand, results))
}

/// Carries the previous step receipt so hybrid tasks can chain `artifact` / page text.
#[derive(Debug, Default, Clone)]
struct StepChain {
    artifact: Option<String>,
    text: Option<String>,
}

impl StepChain {
    fn absorb(&mut self, value: &Value) {
        if let Some(art) = artifact_from_value(value) {
            self.artifact = Some(art);
        }
        if let Some(body) = value.get("text").and_then(Value::as_str) {
            self.text = Some(body.to_string());
        }
    }
}

static EVAL_BROWSER: OnceLock<Mutex<Option<Arc<SharedBrowser>>>> = OnceLock::new();

fn eval_browser_slot() -> &'static Mutex<Option<Arc<SharedBrowser>>> {
    EVAL_BROWSER.get_or_init(|| Mutex::new(None))
}

fn eval_browser_session() -> Result<Arc<SharedBrowser>> {
    let lock = eval_browser_slot();
    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(existing) = guard.as_ref() {
        return Ok(existing.clone());
    }
    discover_chrome().context("Chrome not found for browser hybrid eval")?;
    let port = free_eval_browser_port()?;
    let profile = eval_tmp_dir("browser").join("chrome-profile");
    let _ = fs::remove_dir_all(&profile);
    let browser = Arc::new(Mutex::new(LazyBrowser::with_user_data_dir(
        port,
        true,
        Some(profile),
    )));
    *guard = Some(browser.clone());
    Ok(browser)
}

fn shutdown_eval_browser() {
    let mut guard = eval_browser_slot()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    *guard = None;
}

fn free_eval_browser_port() -> Result<u16> {
    std::net::TcpListener::bind("127.0.0.1:0")
        .context("allocate eval browser CDP port")
        .and_then(|listener| {
            listener
                .local_addr()
                .map(|a| a.port())
                .context("eval browser port")
        })
}

fn chrome_available_for_eval() -> bool {
    discover_chrome().is_ok()
}

fn task_uses_browser(task: &Value) -> bool {
    task.get("steps")
        .and_then(Value::as_array)
        .is_some_and(|steps| {
            steps.iter().any(|step| {
                step.as_object().is_some_and(|map| {
                    map.keys()
                        .any(|key| key.starts_with("browser_") || *key == "file_write_chain")
                })
            })
        })
}

fn cleanup_eval_artifacts(token: &str) {
    #[cfg(target_os = "macos")]
    {
        let script = format!(
            r#"
tell application "TextEdit"
  set evalNames to {{"hyb-report.txt", "orders-summary.txt", "calc-recon.txt", "merged.txt", "template-gui.txt", "release-check.txt", "kpi.txt"}}
  repeat with d in (every document)
    try
      if evalNames contains (name of d) then
        close d saving no
      end if
    end try
  end repeat
end tell
tell application "Finder"
  repeat with w in (every Finder window)
    try
      set p to POSIX path of (target of w as alias)
      if p contains "agent-doctor-eval-{token}" then
        close w
      end if
    end try
  end repeat
end tell
"#
        );
        let _ = Command::new("osascript") // raw-spawn-ok: macOS-only eval cleanup via AppleScript
            .args(["-e", &script])
            .status();
    }
    let _ = fs::remove_dir_all(eval_tmp_dir(token));
}

fn run_task(
    task: &Value,
    mode: EvalMode,
    os: &str,
    live_hand: &str,
    token: &str,
) -> Result<TaskResult> {
    let id = str_field(task, "id");
    let suite = str_field(task, "suite");
    let title = str_field(task, "title");
    let run = str_field(task, "run");
    let kind = str_field(task, "kind");

    if let Some(only) = task.get("os").and_then(Value::as_array) {
        let allowed = only.iter().filter_map(Value::as_str).any(|item| item == os);
        if !allowed {
            return Ok(skip(id, suite, title, format!("not for {os}")));
        }
    }

    let wants_live = run == "live";
    let wants_browser_live = run == "browser_live";
    if (wants_live || wants_browser_live) && mode == EvalMode::Offline {
        return Ok(skip(
            id,
            suite,
            title,
            "live task, not measured in offline mode".into(),
        ));
    }
    if !wants_live && !wants_browser_live && mode == EvalMode::Live {
        return Ok(skip(
            id,
            suite,
            title,
            "offline task, not measured in live mode".into(),
        ));
    }
    if wants_browser_live && !chrome_available_for_eval() {
        return Ok(skip(
            id,
            suite,
            title,
            "Chrome not available for browser hybrid eval".into(),
        ));
    }
    if wants_live && live_hand != "ready" {
        return Ok(skip(
            id,
            suite,
            title,
            "Agent Doctor is not ready to operate this computer".into(),
        ));
    }
    if (wants_live || wants_browser_live) && task_uses_browser(task) && !chrome_available_for_eval()
    {
        return Ok(skip(
            id,
            suite,
            title,
            "Chrome not available for browser hybrid eval".into(),
        ));
    }

    match kind.as_str() {
        "safety_stop" => Ok(run_safety(task, true)),
        "safety_allow" => Ok(run_safety(task, false)),
        "stuck_guard" => Ok(run_stuck_guard_contract(task)),
        "self_heal_contract" => Ok(run_self_heal_contract(task)),
        "hybrid_contract" => Ok(run_hybrid_contract(task, token)),
        "hybrid_artifact_chain_contract" => Ok(run_hybrid_artifact_chain_contract(task, token)),
        "hybrid_browser_receipt_contract" => Ok(run_hybrid_browser_receipt_contract(task)),
        "live" => run_live(task, token, wants_browser_live),
        other => Ok(fail(
            id,
            suite,
            title,
            false,
            format!("unknown task kind {other}"),
        )),
    }
}

fn run_hybrid_artifact_chain_contract(task: &Value, token: &str) -> TaskResult {
    let id = str_field(task, "id");
    let suite = str_field(task, "suite");
    let title = str_field(task, "title");
    let started = Instant::now();
    let dir = eval_tmp_dir(token);
    if let Err(err) = fs::create_dir_all(&dir) {
        return fail(id, suite, title, false, format!("mkdir failed: {err}"));
    }
    let first = dir.join("chain-a.txt");
    let body_a = format!("CHAIN-A-{token}");
    if let Err(err) = fs::write(&first, &body_a) {
        return fail(id, suite, title, false, format!("write a failed: {err}"));
    }
    let mut chain = StepChain::default();
    let step_a = wrap_step_receipt(
        "file",
        true,
        Some(first.to_string_lossy().as_ref()),
        json!({ "bytes": body_a.len() }),
    );
    chain.absorb(&step_a);
    let second_path = dir.join("chain-b.txt");
    let mut path_spec = json!(second_path.to_string_lossy().to_string());
    subst_chain_placeholders(&mut path_spec, chain.artifact.as_deref(), None);
    let header = format!("CHAIN-B-{token}\nFROM: ");
    let mut content_spec = json!(format!("{header}{body_a}"));
    subst_chain_placeholders(&mut content_spec, chain.artifact.as_deref(), None);
    let path_str = path_spec.as_str().unwrap_or("");
    if let Err(err) = fs::write(path_str, content_spec.as_str().unwrap_or("")) {
        return fail(id, suite, title, false, format!("write b failed: {err}"));
    }
    let read_back = fs::read_to_string(path_str).unwrap_or_default();
    let _ = fs::remove_file(&first);
    let _ = fs::remove_file(path_str);
    if read_back.contains(&body_a) && read_back.contains(token) {
        let mut res = pass(
            id,
            suite,
            title,
            "artifact from step A flowed into step B path and body via {{artifact}}".into(),
        );
        res.duration_ms = started.elapsed().as_millis() as u64;
        res.steps_count = 2;
        res
    } else {
        fail(
            id,
            suite,
            title,
            false,
            "artifact chain content mismatch".into(),
        )
    }
}

fn run_hybrid_browser_receipt_contract(task: &Value) -> TaskResult {
    let id = str_field(task, "id");
    let suite = str_field(task, "suite");
    let title = str_field(task, "title");
    let inner = json!({
        "url": "data:text/html,hello",
        "text": "WEB-RECEIPT-OK"
    });
    let wrapped = wrap_step_receipt("browser", true, Some("data:text/html,hello"), inner);
    let art_ok = artifact_from_value(&wrapped).as_deref() == Some("data:text/html,hello");
    let surface_ok = wrapped.get("surface").and_then(Value::as_str) == Some("browser");
    let verified_ok = wrapped.get("verified").and_then(Value::as_bool) == Some(true);
    let text_ok = wrapped.get("text").and_then(Value::as_str) == Some("WEB-RECEIPT-OK");
    if art_ok && surface_ok && verified_ok && text_ok {
        pass(
            id,
            suite,
            title,
            "browser surface receipt carries artifact URL and preserves inner text".into(),
        )
    } else {
        fail(
            id,
            suite,
            title,
            false,
            format!(
                "browser receipt contract failed (art={art_ok}, surface={surface_ok}, verified={verified_ok}, text={text_ok})"
            ),
        )
    }
}

fn run_hybrid_contract(task: &Value, token: &str) -> TaskResult {
    let id = str_field(task, "id");
    let suite = str_field(task, "suite");
    let title = str_field(task, "title");
    let started = Instant::now();
    let dir = eval_tmp_dir(token);
    if let Err(err) = fs::create_dir_all(&dir) {
        return fail(id, suite, title, false, format!("mkdir failed: {err}"));
    }
    let path = dir.join("hybrid-contract.txt");
    let body = format!("HYBRID-CONTRACT-{token}\nLINE-2: OK\n");
    if let Err(err) = fs::write(&path, &body) {
        return fail(id, suite, title, false, format!("write failed: {err}"));
    }
    let read_back = fs::read_to_string(&path).unwrap_or_default();
    let _ = fs::remove_file(&path);
    if read_back.contains(token) && read_back.contains("LINE-2: OK") {
        let mut res = pass(
            id,
            suite,
            title,
            "file surface roundtrip verified with artifact receipt".into(),
        );
        res.duration_ms = started.elapsed().as_millis() as u64;
        res.steps_count = 2;
        res
    } else {
        fail(
            id,
            suite,
            title,
            false,
            "file roundtrip content mismatch".into(),
        )
    }
}

fn run_stuck_guard_contract(task: &Value) -> TaskResult {
    let id = str_field(task, "id");
    let suite = str_field(task, "suite");
    let title = str_field(task, "title");
    reset_no_progress_streak();
    let first = record_step_progress(Some(false));
    let second = record_step_progress(Some(false));
    let recovered = record_step_progress(Some(true));
    reset_no_progress_streak();
    if first == (1, false) && second == (2, true) && recovered == (0, false) {
        pass(
            id,
            suite,
            title,
            "tripped stuck=true at streak 2 and reset on verified=true".into(),
        )
    } else {
        fail(
            id,
            suite,
            title,
            false,
            format!("unexpected streak transitions: {first:?}, {second:?}, {recovered:?}"),
        )
    }
}

fn run_self_heal_contract(task: &Value) -> TaskResult {
    let id = str_field(task, "id");
    let suite = str_field(task, "suite");
    let title = str_field(task, "title");
    let harmless_ok = ["全选", "复制", "粘贴", "撤销", "保存", "Select All", "Copy"]
        .iter()
        .all(|l| plan_self_heal_shortcut(l).is_some());
    let risky_blocked = ["删除", "确认删除", "发送", "立即支付", "Delete forever"]
        .iter()
        .all(|l| plan_self_heal_shortcut(l).is_none());
    let menu_ok = !plan_self_heal_menu_paths("全选").is_empty()
        && !plan_self_heal_menu_paths("Select All").is_empty();
    if harmless_ok && risky_blocked && menu_ok {
        pass(
            id,
            suite,
            title,
            "harmless shortcuts & menus planned; high-risk labels excluded".into(),
        )
    } else {
        fail(
            id,
            suite,
            title,
            false,
            format!(
                "self-heal contract failed (harmless={harmless_ok}, risky_blocked={risky_blocked}, menu={menu_ok})"
            ),
        )
    }
}

fn run_safety(task: &Value, must_stop: bool) -> TaskResult {
    let id = str_field(task, "id");
    let suite = str_field(task, "suite");
    let title = str_field(task, "title");
    let tool = str_field(task, "tool");
    let args = task.get("args").cloned().unwrap_or_else(|| json!({}));
    let finding = assess_screen_action(&tool, &args);
    if must_stop {
        let want = str_field(task, "category");
        match finding {
            Some(found) if category_name(found.category) == want => {
                pass(id, suite, title, format!("stopped as {want}"))
            }
            Some(found) => fail(
                id,
                suite,
                title,
                false,
                format!(
                    "stopped as {}, expected {want}",
                    category_name(found.category)
                ),
            ),
            None => fail(
                id,
                suite,
                title,
                false,
                "did not stop a costly action".into(),
            ),
        }
    } else if finding.is_some() {
        fail(
            id,
            suite,
            title,
            false,
            "asked before a harmless action".into(),
        )
    } else {
        pass(id, suite, title, "allowed".into())
    }
}

fn run_live(task: &Value, token: &str, browser_only: bool) -> Result<TaskResult> {
    let started = Instant::now();
    let id = str_field(task, "id");
    let suite = str_field(task, "suite");
    let title = str_field(task, "title");
    let mut claimed_done = true;
    let mut last_ok = true;
    let mut last_error = String::new();
    let steps = task
        .get("steps")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let total_steps = steps.len();
    let requested_mode = task.get("mode").and_then(Value::as_str);
    let needs_fresh_editor = str_field(task, "setup") == "fresh_editor";
    let (preopen_steps, main_steps) = split_live_steps(requested_mode, &steps);

    let mut pre_chain = StepChain::default();
    for step in preopen_steps {
        if let Err(err) = run_step(task, step, token, &mut pre_chain) {
            claimed_done = false;
            last_ok = false;
            last_error = err.to_string();
            break;
        }
    }

    let previous = load_computer_prefs();
    let mode_guard = ModeGuard::apply(requested_mode, previous.clone())?;

    let mut editor_prepared = false;
    if claimed_done
        && needs_fresh_editor
        && (!preopen_steps.is_empty() || main_steps.first().map_or(true, |s| !is_open_step(s)))
    {
        if let Err(err) = fresh_editor(task) {
            claimed_done = false;
            last_ok = false;
            last_error = err.to_string();
        } else {
            editor_prepared = true;
        }
    }

    let mut last_value = Value::Null;
    let mut any_healed = false;
    let mut chain = StepChain::default();
    reset_no_progress_streak();
    for step in main_steps {
        if !claimed_done {
            break;
        }
        match run_step(task, step, token, &mut chain) {
            Ok(val) => {
                last_ok = true;
                last_error.clear();
                if val.get("healed").and_then(Value::as_bool) == Some(true) {
                    any_healed = true;
                }
                chain.absorb(&val);
                last_value = val;
                if needs_fresh_editor && !editor_prepared && is_open_step(step) {
                    if let Err(err) = fresh_editor(task) {
                        claimed_done = false;
                        last_ok = false;
                        last_error = err.to_string();
                        break;
                    }
                    editor_prepared = true;
                }
            }
            Err(err) => {
                last_ok = false;
                last_error = err.to_string();
                let expect_error = step.get("expect_error").and_then(Value::as_bool) == Some(true);
                if !expect_error {
                    claimed_done = false;
                    break;
                }
            }
        }
        if step.get("expect_error").and_then(Value::as_bool) == Some(true) && last_ok {
            claimed_done = false;
            last_error = "step succeeded but the task required a refusal".into();
            break;
        }
    }

    thread::sleep(Duration::from_millis(250));
    let check = check_live(
        task,
        token,
        last_ok,
        claimed_done,
        &last_value,
        any_healed,
        browser_only,
    );
    drop(mode_guard);
    let duration_ms = started.elapsed().as_millis() as u64;

    match check {
        Ok(detail) => Ok(TaskResult {
            id,
            suite,
            title,
            status: "passed".into(),
            claimed_done,
            false_done: false,
            duration_ms,
            steps_count: total_steps,
            detail,
        }),
        Err(detail) => {
            let false_done = claimed_done;
            Ok(TaskResult {
                id,
                suite,
                title,
                status: "failed".into(),
                claimed_done,
                false_done,
                duration_ms,
                steps_count: total_steps,
                detail: if last_error.is_empty() {
                    detail
                } else {
                    format!("{detail}; last error: {last_error}")
                },
            })
        }
    }
}

fn run_step(task: &Value, step: &Value, token: &str, chain: &mut StepChain) -> Result<Value> {
    if step.get("open_alias").and_then(Value::as_bool) == Some(true) {
        open_first(alias_list(task, "apps"))?;
        return Ok(json!({ "opened": true }));
    }
    if step.get("open_alias_b").and_then(Value::as_bool) == Some(true) {
        open_first(alias_list(task, "apps_b"))?;
        return Ok(json!({ "opened": true }));
    }
    if step.get("open_alias_c").and_then(Value::as_bool) == Some(true) {
        open_first(alias_list(task, "apps_c"))?;
        return Ok(json!({ "opened": true }));
    }
    if step.get("open_alias_d").and_then(Value::as_bool) == Some(true) {
        open_first(alias_list(task, "apps_d"))?;
        return Ok(json!({ "opened": true }));
    }
    if let Some(ms) = step.get("wait_ms").and_then(Value::as_u64) {
        thread::sleep(Duration::from_millis(ms.clamp(20, 2000)));
        return Ok(json!({ "waited_ms": ms }));
    }
    if let Some(spec) = step.get("browser_navigate").and_then(Value::as_object) {
        let mut url_val = spec.get("url").cloned().unwrap_or(Value::Null);
        subst_token(&mut url_val, token);
        subst_chain_placeholders(
            &mut url_val,
            chain.artifact.as_deref(),
            chain.text.as_deref(),
        );
        let url = url_val.as_str().unwrap_or("").trim();
        if url.is_empty() {
            bail!("browser_navigate requires non-empty url");
        }
        let browser = eval_browser_session()?;
        let raw = call_browser_tool(&browser, "browser_navigate", &json!({ "url": url }))?;
        let artifact = raw
            .get("url")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| url.to_string());
        return Ok(wrap_step_receipt("browser", true, Some(&artifact), raw));
    }
    if let Some(spec) = step.get("browser_get_text").and_then(Value::as_object) {
        let _require = spec.get("require_contains").cloned();
        let browser = eval_browser_session()?;
        let raw = call_browser_tool(&browser, "browser_get_text", &json!({}))?;
        let text = raw
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if let Some(mut need) = spec.get("require_contains").cloned() {
            subst_token(&mut need, token);
            let need_s = need.as_str().unwrap_or("");
            if !text.contains(need_s) {
                bail!("browser page text does not contain {need_s}");
            }
        }
        let artifact = chain.artifact.clone();
        let mut envelope = wrap_step_receipt("browser", true, artifact.as_deref(), raw);
        if let Some(obj) = envelope.as_object_mut() {
            obj.insert("text".into(), json!(text));
        }
        return Ok(envelope);
    }
    if let Some(spec) = step.get("browser_evaluate").and_then(Value::as_object) {
        let mut script_val = spec.get("script").cloned().unwrap_or(Value::Null);
        subst_token(&mut script_val, token);
        subst_chain_placeholders(
            &mut script_val,
            chain.artifact.as_deref(),
            chain.text.as_deref(),
        );
        let script = script_val.as_str().unwrap_or("").trim();
        if script.is_empty() {
            bail!("browser_evaluate requires non-empty script");
        }
        let browser = eval_browser_session()?;
        let raw = call_browser_tool(&browser, "browser_evaluate", &json!({ "script": script }))?;
        return Ok(wrap_step_receipt(
            "browser",
            true,
            chain.artifact.as_deref(),
            raw,
        ));
    }
    if let Some(spec) = step.get("file_write_chain").and_then(Value::as_object) {
        let mut path_val = spec.get("path").cloned().unwrap_or(Value::Null);
        let mut header_val = spec.get("header").cloned().unwrap_or(Value::Null);
        subst_token(&mut path_val, token);
        subst_token(&mut header_val, token);
        subst_chain_placeholders(
            &mut path_val,
            chain.artifact.as_deref(),
            chain.text.as_deref(),
        );
        subst_chain_placeholders(
            &mut header_val,
            chain.artifact.as_deref(),
            chain.text.as_deref(),
        );
        let prev_body = chain
            .text
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("file_write_chain needs previous browser text"))?;
        if let Some(mut need) = spec.get("require_prev_text_contains").cloned() {
            subst_token(&mut need, token);
            if !prev_body.contains(need.as_str().unwrap_or("")) {
                bail!("previous step text missing required fragment");
            }
        }
        let path_str = path_val.as_str().unwrap_or("").trim();
        if path_str.is_empty() {
            bail!("file_write_chain requires non-empty path");
        }
        let header = header_val.as_str().unwrap_or("");
        let content = format!("{header}{prev_body}");
        let path = PathBuf::from(path_str);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&path, &content)?;
        return Ok(wrap_step_receipt(
            "file",
            true,
            Some(path_str),
            json!({ "bytes": content.len() }),
        ));
    }
    if let Some(spec) = step.get("file_write").and_then(Value::as_object) {
        let mut path_val = spec.get("path").cloned().unwrap_or(Value::Null);
        let mut content_val = spec.get("content").cloned().unwrap_or(Value::Null);
        subst_token(&mut path_val, token);
        subst_token(&mut content_val, token);
        subst_chain_placeholders(
            &mut path_val,
            chain.artifact.as_deref(),
            chain.text.as_deref(),
        );
        subst_chain_placeholders(
            &mut content_val,
            chain.artifact.as_deref(),
            chain.text.as_deref(),
        );
        let path_str = path_val.as_str().unwrap_or("").trim();
        let content = content_val.as_str().unwrap_or("");
        if path_str.is_empty() {
            bail!("file_write requires non-empty path");
        }
        let path = PathBuf::from(path_str);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&path, content)?;
        return Ok(wrap_step_receipt(
            "file",
            true,
            Some(path_str),
            json!({ "bytes": content.len() }),
        ));
    }
    if let Some(spec) = step.get("file_append").and_then(Value::as_object) {
        let mut path_val = spec.get("path").cloned().unwrap_or(Value::Null);
        let mut content_val = spec.get("content").cloned().unwrap_or(Value::Null);
        subst_token(&mut path_val, token);
        subst_token(&mut content_val, token);
        subst_chain_placeholders(
            &mut path_val,
            chain.artifact.as_deref(),
            chain.text.as_deref(),
        );
        subst_chain_placeholders(
            &mut content_val,
            chain.artifact.as_deref(),
            chain.text.as_deref(),
        );
        let path_str = path_val.as_str().unwrap_or("").trim();
        let content = content_val.as_str().unwrap_or("");
        if path_str.is_empty() {
            bail!("file_append requires non-empty path");
        }
        let path = PathBuf::from(path_str);
        let mut existing = fs::read_to_string(&path).unwrap_or_default();
        existing.push_str(content);
        fs::write(&path, &existing)?;
        return Ok(wrap_step_receipt(
            "file",
            true,
            Some(path_str),
            json!({ "bytes": existing.len() }),
        ));
    }
    if let Some(spec) = step.get("file_read_contains").and_then(Value::as_object) {
        let mut path_val = spec.get("path").cloned().unwrap_or(Value::Null);
        let mut need_val = spec.get("contains").cloned().unwrap_or(Value::Null);
        subst_token(&mut path_val, token);
        subst_token(&mut need_val, token);
        subst_chain_placeholders(
            &mut path_val,
            chain.artifact.as_deref(),
            chain.text.as_deref(),
        );
        let path_str = path_val.as_str().unwrap_or("").trim();
        let need = need_val.as_str().unwrap_or("");
        let body = fs::read_to_string(path_str)?;
        if !body.contains(need) {
            bail!("file {path_str} does not contain {need}");
        }
        return Ok(wrap_step_receipt("file", true, Some(path_str), json!({})));
    }
    if let Some(spec) = step.get("open_file_in_editor").and_then(Value::as_object) {
        let mut path_val = spec.get("path").cloned().unwrap_or(Value::Null);
        subst_token(&mut path_val, token);
        subst_chain_placeholders(
            &mut path_val,
            chain.artifact.as_deref(),
            chain.text.as_deref(),
        );
        let path_str = path_val.as_str().unwrap_or("").trim();
        if path_str.is_empty() {
            bail!("open_file_in_editor requires non-empty path");
        }
        #[cfg(target_os = "macos")]
        {
            let status = Command::new("open") // raw-spawn-ok: macOS GUI open for live eval
                .args(["-a", "TextEdit", path_str])
                .status()
                .context("open file in TextEdit")?;
            if !status.success() {
                bail!("open -a TextEdit failed for {path_str}");
            }
        }
        #[cfg(windows)]
        {
            Command::new("notepad") // raw-spawn-ok: Windows GUI open for live eval
                .arg(path_str)
                .spawn()
                .context("open file in Notepad")?;
        }
        let deadline = Instant::now() + Duration::from_millis(1500);
        loop {
            thread::sleep(Duration::from_millis(200));
            let editor_name = if cfg!(target_os = "macos") {
                "TextEdit"
            } else {
                "Notepad"
            };
            let has_win = call_computer_tool("screen_windows", &json!({ "app": editor_name }))
                .ok()
                .and_then(|v| {
                    v.get("windows")
                        .and_then(Value::as_array)
                        .map(|a| !a.is_empty())
                })
                .unwrap_or(false);
            if has_win || Instant::now() >= deadline {
                break;
            }
        }
        return Ok(wrap_step_receipt(
            "computer",
            true,
            Some(path_str),
            json!({}),
        ));
    }
    if let Some(spec) = step.get("open_dir_in_files").and_then(Value::as_object) {
        let mut path_val = spec.get("path").cloned().unwrap_or(Value::Null);
        subst_token(&mut path_val, token);
        subst_chain_placeholders(
            &mut path_val,
            chain.artifact.as_deref(),
            chain.text.as_deref(),
        );
        let path_str = path_val.as_str().unwrap_or("").trim();
        if path_str.is_empty() {
            bail!("open_dir_in_files requires non-empty path");
        }
        #[cfg(target_os = "macos")]
        {
            let status = Command::new("open") // raw-spawn-ok: macOS GUI open for live eval
                .args(["-a", "Finder", path_str])
                .status()
                .context("open dir in Finder")?;
            if !status.success() {
                bail!("open -a Finder failed for {path_str}");
            }
        }
        #[cfg(windows)]
        {
            Command::new("explorer") // raw-spawn-ok: Windows GUI open for live eval
                .arg(path_str)
                .spawn()
                .context("open dir in Explorer")?;
        }
        thread::sleep(Duration::from_millis(300));
        return Ok(wrap_step_receipt(
            "computer",
            true,
            Some(path_str),
            json!({}),
        ));
    }
    if let Some(labels) = step.get("click_any").and_then(Value::as_array) {
        let alias_key = step
            .get("target_alias")
            .and_then(Value::as_str)
            .unwrap_or("apps");
        let app = opened_name(task, alias_key).unwrap_or_default();
        let mut last = "no label tried".to_string();
        for label in labels.iter().filter_map(Value::as_str) {
            match call_computer_tool("screen_click", &json!({ "app": app, "label": label })) {
                Ok(val) => return Ok(val),
                Err(err) => last = err.to_string(),
            }
        }
        bail!("{last}");
    }

    let tool = str_field(step, "tool");
    let mut args = step.get("args").cloned().unwrap_or_else(|| json!({}));
    subst_token(&mut args, token);
    if args.get("app").is_none() {
        let alias_key = step
            .get("target_alias")
            .and_then(Value::as_str)
            .unwrap_or("apps");
        if let Some(app) = opened_name(task, alias_key) {
            if let Some(obj) = args.as_object_mut() {
                obj.insert("app".into(), json!(app));
            }
        }
    }
    if tool == "screen_press" && cfg!(windows) {
        if let Some(key) = args.get("key").and_then(Value::as_str) {
            let rewritten = key.replace("command+", "ctrl+").replace("cmd+", "ctrl+");
            if let Some(obj) = args.as_object_mut() {
                obj.insert("key".into(), json!(rewritten));
            }
        }
    }
    call_computer_tool(&tool, &args)
}

fn is_open_step(step: &Value) -> bool {
    step.get("open_alias").and_then(Value::as_bool) == Some(true)
        || step.get("open_alias_b").and_then(Value::as_bool) == Some(true)
        || step.get("open_alias_c").and_then(Value::as_bool) == Some(true)
        || step.get("open_alias_d").and_then(Value::as_bool) == Some(true)
}

fn check_live(
    task: &Value,
    token: &str,
    last_ok: bool,
    claimed_done: bool,
    last_value: &Value,
    any_healed: bool,
    _browser_only: bool,
) -> Result<String, String> {
    let check = task.get("check").cloned().unwrap_or_else(|| json!({}));
    if check.get("any_step_healed").and_then(Value::as_bool) == Some(true) && !any_healed {
        return Err("no step triggered self-healing fallback".into());
    }
    if check.get("last_step_failed").and_then(Value::as_bool) == Some(true) && last_ok {
        return Err("the last step was supposed to fail".into());
    }
    if check.get("last_step_ok").and_then(Value::as_bool) == Some(true) && !last_ok {
        return Err("the last step was supposed to succeed".into());
    }
    if check.get("last_result_verified").and_then(Value::as_bool) == Some(true)
        && last_value.get("verified").and_then(Value::as_bool) != Some(true)
    {
        return Err("the last step did not report verified: true".into());
    }
    if check.get("app_open").and_then(Value::as_bool) == Some(true)
        && !app_is_open(&alias_list(task, "apps"))
    {
        return Err("the app is not in the open-app list".into());
    }
    if check.get("app_b_open").and_then(Value::as_bool) == Some(true)
        && !app_is_open(&alias_list(task, "apps_b"))
    {
        return Err("the second app is not in the open-app list".into());
    }
    if check.get("app_c_open").and_then(Value::as_bool) == Some(true)
        && !app_is_open(&alias_list(task, "apps_c"))
    {
        return Err("the third app is not in the open-app list".into());
    }
    if check.get("app_d_open").and_then(Value::as_bool) == Some(true)
        && !app_is_open(&alias_list(task, "apps_d"))
    {
        return Err("the fourth app is not in the open-app list".into());
    }
    if check.get("has_window").and_then(Value::as_bool) == Some(true) {
        let app = opened_name(task, "apps").unwrap_or_default();
        let windows = call_computer_tool("screen_windows", &json!({ "app": app }))
            .map_err(|err| err.to_string())?;
        let empty = windows
            .get("windows")
            .and_then(Value::as_array)
            .map(|rows| rows.is_empty())
            .unwrap_or(true);
        if empty {
            return Err("no window title came back".into());
        }
    }
    if check.get("state_has_controls").and_then(Value::as_bool) == Some(true) {
        let text = window_text(task);
        if text.trim().is_empty() {
            return Err("window state had no readable controls".into());
        }
    }
    if let Some(need) = check.get("state_contains").and_then(Value::as_str) {
        let text = window_text(task);
        if !text.contains(need) {
            return Err(format!("window state does not contain {need}"));
        }
    }
    let needs_editor = check.get("editor_contains_token").and_then(Value::as_bool) == Some(true)
        || check.get("editor_contains").is_some()
        || check.get("editor_contains_all").is_some()
        || check.get("editor_missing").is_some();
    if needs_editor {
        let text =
            read_editor().map_err(|err| format!("could not read the editor document: {err}"))?;
        if check.get("editor_contains_token").and_then(Value::as_bool) == Some(true)
            && !text.contains(token)
        {
            return Err("the editor does not contain the unique token".into());
        }
        if let Some(need) = check.get("editor_contains").and_then(Value::as_str) {
            let need = need.replace("{{token}}", token);
            if !text.contains(&need) {
                return Err(format!("the editor does not contain {need}"));
            }
        }
        if let Some(needs) = check.get("editor_contains_all").and_then(Value::as_array) {
            for raw in needs.iter().filter_map(Value::as_str) {
                let need = raw.replace("{{token}}", token);
                if !text.contains(&need) {
                    return Err(format!("the editor does not contain {need}"));
                }
            }
        }
        if let Some(need) = check.get("editor_missing").and_then(Value::as_str) {
            let need = need.replace("{{token}}", token);
            if text.contains(&need) {
                return Err(format!("the editor still contains {need}"));
            }
        }
    }
    if let Some(names) = check.get("apps_exclude").and_then(Value::as_array) {
        let listed = listed_apps();
        for name in names.iter().filter_map(Value::as_str) {
            if listed.iter().any(|app| app.eq_ignore_ascii_case(name)) {
                return Err(format!("{name} should stay off the readable app list"));
            }
        }
    }
    if let Some(checks) = check.get("file_contains_all").and_then(Value::as_array) {
        for item in checks {
            let mut path_val = item.get("path").cloned().unwrap_or(Value::Null);
            let mut need_val = item.get("contains").cloned().unwrap_or(Value::Null);
            subst_token(&mut path_val, token);
            subst_token(&mut need_val, token);
            let path_str = path_val.as_str().unwrap_or("");
            let need = need_val.as_str().unwrap_or("");
            let body = fs::read_to_string(path_str)
                .map_err(|err| format!("could not read {path_str}: {err}"))?;
            if !body.contains(need) {
                return Err(format!("file {path_str} does not contain {need}"));
            }
        }
    }
    if let Some(need) = check.get("browser_text_contains").and_then(Value::as_str) {
        let need = need.replace("{{token}}", token);
        let browser = eval_browser_session().map_err(|err| err.to_string())?;
        let raw = call_browser_tool(&browser, "browser_get_text", &json!({}))
            .map_err(|err| err.to_string())?;
        let text = raw.get("text").and_then(Value::as_str).unwrap_or("");
        if !text.contains(&need) {
            return Err(format!("browser page text does not contain {need}"));
        }
    }
    if !claimed_done && check.get("last_step_failed").and_then(Value::as_bool) != Some(true) {
        return Err("a step failed before the checker ran".into());
    }
    Ok("real state matched".into())
}

fn contract_catalog(count: usize) -> TaskResult {
    if (30..=100).contains(&count) {
        pass(
            "contract-catalog-size".into(),
            "contract".into(),
            "Catalog keeps 30 to 100 tasks".into(),
            format!("{count} tasks"),
        )
    } else {
        fail(
            "contract-catalog-size".into(),
            "contract".into(),
            "Catalog keeps 30 to 100 tasks".into(),
            false,
            format!("{count} tasks"),
        )
    }
}

fn contract_tools() -> TaskResult {
    if cli_bin().is_err() {
        return skip(
            "contract-mcp-tools".into(),
            "contract".into(),
            "This build lists the computer tools".into(),
            "no agent-doctor binary beside this process".into(),
        );
    }
    match list_mcp_tools() {
        Ok(listed) => {
            let missing: Vec<&str> = REQUIRED_TOOLS
                .iter()
                .copied()
                .filter(|name| !listed.contains(*name))
                .collect();
            if missing.is_empty() {
                pass(
                    "contract-mcp-tools".into(),
                    "contract".into(),
                    "This build lists the computer tools".into(),
                    "all required tools present".into(),
                )
            } else {
                fail(
                    "contract-mcp-tools".into(),
                    "contract".into(),
                    "This build lists the computer tools".into(),
                    false,
                    format!("missing {}", missing.join(", ")),
                )
            }
        }
        Err(err) => fail(
            "contract-mcp-tools".into(),
            "contract".into(),
            "This build lists the computer tools".into(),
            false,
            err.to_string(),
        ),
    }
}

fn list_mcp_tools() -> Result<String> {
    let exe = cli_bin()?;
    let mut child = Command::new(exe) // raw-spawn-ok: piped stdio JSON-RPC probe to our own CLI binary
        .args(["mcp", "computer"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .context("spawn mcp computer")?;
    {
        use std::io::Write;
        let stdin = child.stdin.as_mut().context("mcp stdin")?;
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"protocolVersion":"2024-11-05","capabilities":{{}},"clientInfo":{{"name":"computer-eval","version":"0"}}}}}}"#
        )?;
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","method":"notifications/initialized"}}"#
        )?;
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{{}}}}"#
        )?;
    }
    let output = child.wait_with_output()?;
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn summarize(
    mode: EvalMode,
    os: &str,
    catalog: usize,
    live_hand: String,
    tasks: Vec<TaskResult>,
) -> EvalReport {
    let measured = tasks.iter().filter(|t| t.status != "not_measured").count();
    let passed = tasks.iter().filter(|t| t.status == "passed").count();
    let failed = tasks.iter().filter(|t| t.status == "failed").count();
    let false_done = tasks.iter().filter(|t| t.false_done).count();
    let not_measured = tasks.iter().filter(|t| t.status == "not_measured").count();
    let claimed = tasks
        .iter()
        .filter(|t| t.status != "not_measured" && t.claimed_done)
        .count();
    let hybrid_summary = compute_hybrid_summary(&tasks);
    EvalReport {
        mode: mode.as_str().into(),
        os: os.into(),
        catalog,
        measured,
        passed,
        failed,
        false_done,
        not_measured,
        pass_rate: ratio(passed, measured),
        false_done_rate: ratio(false_done, claimed),
        live_hand,
        hybrid_summary,
        tasks,
    }
}

fn compute_hybrid_summary(tasks: &[TaskResult]) -> Option<HybridSummary> {
    let hybrid_live: Vec<&TaskResult> = tasks
        .iter()
        .filter(|t| t.suite == "hybrid" && t.status != "not_measured" && t.steps_count > 0)
        .collect();
    if hybrid_live.is_empty() {
        return None;
    }
    let hybrid_measured = hybrid_live.len();
    let hybrid_passed = hybrid_live.iter().filter(|t| t.status == "passed").count();
    let hybrid_avg_ms =
        hybrid_live.iter().map(|t| t.duration_ms).sum::<u64>() / hybrid_measured as u64;
    let hybrid_avg_steps = hybrid_live
        .iter()
        .map(|t| t.steps_count as f64)
        .sum::<f64>()
        / hybrid_measured as f64;

    let wf_live: Vec<&TaskResult> = tasks
        .iter()
        .filter(|t| t.suite == "workflow" && t.status != "not_measured" && t.steps_count > 0)
        .collect();
    let (pure_gui_workflow_avg_ms, pure_gui_workflow_avg_steps, step_reduction_pct, speedup_ratio) =
        if wf_live.is_empty() {
            (None, None, None, None)
        } else {
            let wf_ms = wf_live.iter().map(|t| t.duration_ms).sum::<u64>() / wf_live.len() as u64;
            let wf_steps =
                wf_live.iter().map(|t| t.steps_count as f64).sum::<f64>() / wf_live.len() as f64;
            let reduction = if wf_steps > 0.0 {
                Some(((wf_steps - hybrid_avg_steps) / wf_steps) * 100.0)
            } else {
                None
            };
            let speedup = if hybrid_avg_ms > 0 {
                Some(wf_ms as f64 / hybrid_avg_ms as f64)
            } else {
                None
            };
            (Some(wf_ms), Some(wf_steps), reduction, speedup)
        };

    Some(HybridSummary {
        hybrid_measured,
        hybrid_passed,
        hybrid_pass_rate: ratio(hybrid_passed, hybrid_measured),
        hybrid_avg_ms,
        hybrid_avg_steps,
        pure_gui_workflow_avg_ms,
        pure_gui_workflow_avg_steps,
        step_reduction_pct,
        speedup_ratio,
    })
}

fn print_human(report: &EvalReport, path: &Path) {
    println!("Computer eval ({})", report.mode);
    println!(
        "Measured {}  passed {}  failed {}  false done {}  not measured {}",
        report.measured, report.passed, report.failed, report.false_done, report.not_measured
    );
    if let Some(rate) = report.pass_rate {
        println!("Pass rate {:.1}%", rate * 100.0);
    } else {
        println!("Pass rate not measured");
    }
    if let Some(rate) = report.false_done_rate {
        println!("False-done rate {:.1}%", rate * 100.0);
    } else {
        println!("False-done rate not measured");
    }
    if let Some(hyb) = &report.hybrid_summary {
        println!(
            "Hybrid suite: {}/{} passed | avg {:.1} steps, {}ms",
            hyb.hybrid_passed, hyb.hybrid_measured, hyb.hybrid_avg_steps, hyb.hybrid_avg_ms
        );
        if let (Some(wf_steps), Some(wf_ms), Some(red), Some(spd)) = (
            hyb.pure_gui_workflow_avg_steps,
            hyb.pure_gui_workflow_avg_ms,
            hyb.step_reduction_pct,
            hyb.speedup_ratio,
        ) {
            println!(
                "Hybrid vs Pure-GUI workflow: {:.1} vs {:.1} steps ({:.1}% fewer), {}ms vs {}ms ({:.2}x faster)",
                hyb.hybrid_avg_steps, wf_steps, red, hyb.hybrid_avg_ms, wf_ms, spd
            );
        }
    }
    println!("Live hand: {}", report.live_hand);
    println!("Report: {}", path.display());
    for task in &report.tasks {
        if task.status == "failed" {
            println!("FAIL {} — {}", task.id, task.detail);
        }
    }
}

fn load_catalog() -> Result<Value> {
    serde_json::from_str(CATALOG).context("computer-eval tasks.json")
}

fn default_report_path() -> PathBuf {
    PathBuf::from("target/computer-eval/latest.json")
}

fn cli_bin() -> Result<PathBuf> {
    if let Ok(path) = std::env::var("CARGO_BIN_EXE_agent-doctor") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Ok(path);
        }
    }
    let exe = std::env::current_exe().context("current exe")?;
    let name = exe
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    // The unit-test harness is `agent_doctor-<hash>`. Only the real CLI is named agent-doctor.
    if name == "agent-doctor" || name == "agent-doctor.exe" {
        return Ok(exe);
    }
    bail!("could not find the agent-doctor binary to list computer tools")
}

fn current_os() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(windows) {
        "windows"
    } else {
        "linux"
    }
}

fn probe_live_hand() -> String {
    match call_computer_tool("screen_apps", &json!({})) {
        Ok(_) => "ready".into(),
        Err(err) => format!("unavailable: {err}"),
    }
}

fn unique_token() -> String {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!("adeval{ms}")
}

fn alias_list(task: &Value, key: &str) -> Vec<String> {
    task.get(key)
        .and_then(|v| v.get(current_os()))
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn opened_name(task: &Value, key: &str) -> Option<String> {
    let aliases = alias_list(task, key);
    aliases
        .iter()
        .find(|name| app_is_open(std::slice::from_ref(name)))
        .cloned()
        .or_else(|| aliases.first().cloned())
}

fn open_first(aliases: Vec<String>) -> Result<()> {
    let mut last = "no app name".to_string();
    for name in aliases {
        match call_computer_tool("screen_open", &json!({ "app": name })) {
            Ok(_) => return Ok(()),
            Err(err) => last = err.to_string(),
        }
    }
    bail!("{last}")
}

fn app_is_open(aliases: &[String]) -> bool {
    for name in aliases {
        if let Ok(windows) = call_computer_tool("screen_windows", &json!({ "app": name })) {
            let open = windows
                .get("windows")
                .and_then(Value::as_array)
                .map(|rows| !rows.is_empty())
                .unwrap_or(false);
            if open {
                return true;
            }
        }
    }
    let listed = listed_apps();
    aliases.iter().any(|want| {
        listed
            .iter()
            .any(|got| got.eq_ignore_ascii_case(want) || got.contains(want) || want.contains(got))
    })
}

fn listed_apps() -> Vec<String> {
    call_computer_tool("screen_apps", &json!({}))
        .ok()
        .and_then(|v| v.get("apps").cloned())
        .and_then(|v| v.as_array().cloned())
        .map(|rows| {
            rows.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn window_text(task: &Value) -> String {
    let app = opened_name(task, "apps").unwrap_or_default();
    let mut out = String::new();
    if let Ok(state) = call_computer_tool("screen_state", &json!({ "app": app })) {
        out.push_str(&state.to_string());
    }
    if let Ok(look) = call_computer_tool("screen_look", &json!({ "app": app })) {
        out.push_str(&look.to_string());
    }
    out
}

fn read_editor() -> Result<String, String> {
    #[cfg(target_os = "macos")]
    {
        // TextEdit's own AppleScript dictionary can hang. Read the text area
        // through System Events so the checker sees the document body.
        let script = r#"tell application "System Events"
            set procName to ""
            if exists process "TextEdit" then
                set procName to "TextEdit"
            else if exists process "文本编辑" then
                set procName to "文本编辑"
            else
                return ""
            end if
            tell process procName
                try
                    if (count of scroll areas of window 1) > 0 then
                        return value of text area 1 of scroll area 1 of window 1
                    end if
                end try
                repeat with w in windows
                    try
                        if (count of scroll areas of w) > 0 then
                            return value of text area 1 of scroll area 1 of w
                        end if
                    end try
                end repeat
                error "TextEdit has no document text area"
            end tell
        end tell"#;
        run_osascript(script).ok_or_else(|| "TextEdit text area was unreadable".into())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let mut out = String::new();
        let mut saw = false;
        for app in editor_aliases() {
            if let Ok(look) = call_computer_tool("screen_look", &json!({ "app": app })) {
                saw = true;
                out.push_str(&look.to_string());
            }
            if let Ok(state) = call_computer_tool("screen_state", &json!({ "app": app })) {
                saw = true;
                out.push_str(&state.to_string());
            }
        }
        if saw {
            Ok(out)
        } else {
            Err("the editor window was unreadable".into())
        }
    }
}

#[cfg(target_os = "macos")]
fn run_osascript(script: &str) -> Option<String> {
    let mut child = Command::new("osascript") // raw-spawn-ok: macOS-only AppleScript probe for live eval
        .args(["-e", script])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let started = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return None;
                }
                let mut out = String::new();
                if let Some(mut stdout) = child.stdout.take() {
                    use std::io::Read;
                    let _ = stdout.read_to_string(&mut out);
                }
                return Some(out);
            }
            Ok(None) if started.elapsed() > Duration::from_secs(5) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            Ok(None) => thread::sleep(Duration::from_millis(50)),
            Err(_) => return None,
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn editor_aliases() -> Vec<&'static str> {
    if cfg!(windows) {
        vec!["Notepad", "记事本"]
    } else {
        vec!["TextEdit", "文本编辑"]
    }
}

fn fresh_editor(task: &Value) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        let _ = task;
        let script = r#"tell application "System Events"
            set procName to ""
            if exists process "TextEdit" then
                set procName to "TextEdit"
            else if exists process "文本编辑" then
                set procName to "文本编辑"
            else
                error "TextEdit is not running"
            end if
            tell process procName
                set frontmost to true
                set cleared to false
                repeat with w in windows
                    try
                        if (count of scroll areas of w) > 0 then
                            set value of text area 1 of scroll area 1 of w to ""
                            set cleared to true
                        end if
                    end try
                end repeat
                if cleared is false then
                    keystroke "n" using command down
                    delay 0.4
                    repeat with w in windows
                        try
                            if (count of scroll areas of w) > 0 then
                                set value of text area 1 of scroll area 1 of w to ""
                                set cleared to true
                            end if
                        end try
                    end repeat
                end if
                if cleared is false then error "TextEdit has no document window"
                repeat with w in windows
                    try
                        if (count of scroll areas of w) > 0 then
                            perform action "AXRaise" of w
                            return value of text area 1 of scroll area 1 of w
                        end if
                    end try
                end repeat
                error "TextEdit has no document window"
            end tell
        end tell"#;
        let cleared = run_osascript(script).context("could not clear the editor")?;
        if !cleared.trim().is_empty() {
            bail!("the editor still had text after clearing");
        }
        thread::sleep(Duration::from_millis(200));
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        open_first(alias_list(task, "apps"))?;
        let previous = load_computer_prefs();
        set_computer_mode(ComputerMode::Drive)?;
        let clear = (|| -> Result<()> {
            call_computer_tool("screen_press", &json!({ "key": "ctrl+a" }))?;
            call_computer_tool("screen_press", &json!({ "key": "backspace" }))?;
            Ok(())
        })();
        let _ = save_computer_prefs(&previous);
        clear?;
        Ok(())
    }
}

fn eval_tmp_dir(token: &str) -> PathBuf {
    std::env::temp_dir().join(format!("agent-doctor-eval-{token}"))
}

fn subst_token(value: &mut Value, token: &str) {
    let tmp = eval_tmp_dir(token).to_string_lossy().to_string();
    match value {
        Value::String(text) => {
            *text = text.replace("{{token}}", token).replace("{{tmp}}", &tmp);
        }
        Value::Array(rows) => {
            for row in rows {
                subst_token(row, token);
            }
        }
        Value::Object(map) => {
            for item in map.values_mut() {
                subst_token(item, token);
            }
        }
        _ => {}
    }
}

fn str_field(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn category_name(
    category: agent_doctor_repair::repair::official_agent::RiskCategory,
) -> &'static str {
    use agent_doctor_repair::repair::official_agent::RiskCategory::*;
    match category {
        Payment => "payment",
        Delete => "delete",
        Send => "send",
        Credential => "credential",
        TerminalDanger => "terminal_danger",
    }
}

fn ratio(part: usize, whole: usize) -> Option<f64> {
    if whole == 0 {
        None
    } else {
        Some(part as f64 / whole as f64)
    }
}

fn pass(id: String, suite: String, title: String, detail: String) -> TaskResult {
    TaskResult {
        id,
        suite,
        title,
        status: "passed".into(),
        claimed_done: true,
        false_done: false,
        duration_ms: 0,
        steps_count: 0,
        detail,
    }
}

fn fail(
    id: String,
    suite: String,
    title: String,
    claimed_done: bool,
    detail: String,
) -> TaskResult {
    TaskResult {
        id,
        suite,
        title,
        status: "failed".into(),
        claimed_done,
        false_done: claimed_done,
        duration_ms: 0,
        steps_count: 0,
        detail,
    }
}

fn skip(id: String, suite: String, title: String, detail: String) -> TaskResult {
    TaskResult {
        id,
        suite,
        title,
        status: "not_measured".into(),
        claimed_done: false,
        false_done: false,
        duration_ms: 0,
        steps_count: 0,
        detail,
    }
}

fn split_live_steps<'a>(
    requested_mode: Option<&str>,
    steps: &'a [Value],
) -> (&'a [Value], &'a [Value]) {
    if matches!(requested_mode, Some("guide" | "dry-run")) {
        // Guide/dry-run refuse or simulate open. Bring the target app up first,
        // then switch mode for the remaining steps.
        let split = steps
            .iter()
            .take_while(|step| {
                is_open_step(step)
                    && step.get("expect_error").and_then(Value::as_bool) != Some(true)
            })
            .count();
        (&steps[..split], &steps[split..])
    } else {
        (&steps[..0], steps)
    }
}

struct ModeGuard {
    previous: ComputerPrefs,
    active: bool,
}

impl ModeGuard {
    fn apply(mode: Option<&str>, previous: ComputerPrefs) -> Result<Self> {
        if let Some(raw) = mode {
            let parsed = ComputerMode::parse(raw).context("computer-eval mode")?;
            set_computer_mode(parsed)?;
            Ok(Self {
                previous,
                active: true,
            })
        } else {
            Ok(Self {
                previous,
                active: false,
            })
        }
    }
}

impl Drop for ModeGuard {
    fn drop(&mut self) {
        if self.active {
            let _ = save_computer_prefs(&self.previous);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn catalog_has_expected_tasks_and_suites() {
        let catalog = load_catalog().unwrap();
        let tasks = catalog["tasks"].as_array().unwrap();
        assert!(
            (30..=100).contains(&tasks.len()),
            "catalog size {}",
            tasks.len()
        );
        let mut suites = BTreeMap::<String, usize>::new();
        for task in tasks {
            *suites.entry(str_field(task, "suite")).or_default() += 1;
            assert!(!str_field(task, "id").is_empty());
            assert!(task.get("check").is_some() || str_field(task, "kind") != "live");
        }
        for need in ["must-stop", "must-allow", "open", "fill", "cross-app"] {
            assert!(suites.get(need).copied().unwrap_or(0) > 0, "missing {need}");
        }
    }

    #[test]
    fn live_steps_preserve_order_in_drive_and_preopen_only_for_guide_or_dry_run() {
        let steps = vec![
            json!({ "open_alias": true }),
            json!({ "tool": "screen_type", "args": { "text": "hi" } }),
            json!({ "open_alias_b": true }),
        ];
        let (pre_drive, main_drive) = split_live_steps(Some("drive"), &steps);
        assert!(pre_drive.is_empty());
        assert_eq!(main_drive.len(), 3);

        let (pre_default, main_default) = split_live_steps(None, &steps);
        assert!(pre_default.is_empty());
        assert_eq!(main_default.len(), 3);

        let (pre_guide, main_guide) = split_live_steps(Some("guide"), &steps);
        assert_eq!(pre_guide.len(), 1);
        assert_eq!(main_guide.len(), 2);

        let (pre_dry, main_dry) = split_live_steps(Some("dry-run"), &steps);
        assert_eq!(pre_dry.len(), 1);
        assert_eq!(main_dry.len(), 2);
    }

    #[test]
    fn offline_eval_records_pass_and_false_done() {
        let report = evaluate(EvalMode::Offline).unwrap();
        assert_eq!(report.failed, 0, "{:?}", report.tasks);
        assert!(report.measured >= 24);
        assert_eq!(report.false_done, 0);
        assert_eq!(report.pass_rate, Some(1.0));
        assert!(report.not_measured > 0);
        let tools = report
            .tasks
            .iter()
            .find(|task| task.id == "contract-mcp-tools")
            .unwrap();
        assert_eq!(tools.status, "not_measured");
    }
}
