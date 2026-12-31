//! Thinking efforts that only the assistant itself can tell.
//!
//! ACP agents list them as a `thought_level` option on the session. What was
//! learned is kept, so the menu can show it before the next turn starts.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use agent_doctor_core::setup::ModelEfforts;

use super::control::PromptSessionControl;
use super::think_level::{effort_rank, listed_plan, ThinkLevel};
use super::util::{command_from_cli, force_stop_child};
use super::warm::LivePipes;

const PROBE_WAIT: Duration = Duration::from_secs(30);
const KEEP_SECS: u64 = 24 * 60 * 60;

/// How one ACP turn sets its effort.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AcpThink {
    /// The efforts are known before the session opens.
    Fixed { effort: String },
    /// Read from the session once it is open.
    Listed {
        runtime: &'static str,
        wanted: ThinkLevel,
    },
    /// Cursor saves the effort for later sessions, so `known` holds the
    /// model's own default to come back to.
    Cursor {
        wanted: ThinkLevel,
        known: Option<ModelEfforts>,
    },
}

/// Effort each open session runs at, for turns on a session kept open.
static KEPT: Mutex<Option<HashMap<String, EffortOption>>> = Mutex::new(None);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EffortOption {
    pub id: String,
    pub efforts: ModelEfforts,
}

fn option_values(options: &Value) -> Vec<String> {
    let mut values = Vec::new();
    for option in options.as_array().into_iter().flatten() {
        if let Some(group) = option.get("options") {
            values.extend(option_values(group));
        } else if let Some(value) = option.get("value").and_then(Value::as_str) {
            values.push(value.to_string());
        }
    }
    values
}

/// The graded effort option in `configOptions`. On/off switches share the
/// category and are skipped.
pub(crate) fn effort_option(result: &Value) -> Option<EffortOption> {
    result
        .get("configOptions")?
        .as_array()?
        .iter()
        .filter(|option| option.get("category").and_then(Value::as_str) == Some("thought_level"))
        .find_map(|option| {
            let supported = option_values(option.get("options")?);
            if !supported.iter().any(|v| effort_rank(v).is_some()) {
                return None;
            }
            Some(EffortOption {
                id: option.get("id")?.as_str()?.to_string(),
                efforts: ModelEfforts {
                    default: option.get("currentValue")?.as_str()?.to_string(),
                    supported,
                },
            })
        })
}

fn session_model(result: &Value) -> Option<&str> {
    result
        .get("configOptions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|option| option.get("category").and_then(Value::as_str) == Some("model"))
        .and_then(|option| option.get("currentValue"))
        .or_else(|| result.pointer("/models/currentModelId"))
        .and_then(Value::as_str)
}

impl AcpThink {
    pub(crate) fn client_capabilities(&self) -> Option<Value> {
        matches!(self, Self::Cursor { .. }).then(cursor_capabilities)
    }

    /// `(configId, value)` to set before the prompt. `opened` is the answer
    /// that opened the session, absent on a session kept open.
    pub(crate) fn choice(&self, sid: &str, opened: Option<&Value>) -> Option<(String, String)> {
        let pick = |option: EffortOption, efforts: &ModelEfforts, wanted| {
            let effort = listed_plan(efforts, true).effort(wanted)?.to_string();
            (effort != option.efforts.default).then_some((option.id, effort))
        };
        match self {
            Self::Fixed { effort } => {
                let mut kept = KEPT.lock().unwrap_or_else(|err| err.into_inner());
                let kept = kept.get_or_insert_with(HashMap::new);
                if let Some(opened) = opened {
                    kept.remove(sid);
                    if kept.len() > 64 {
                        kept.clear();
                    }
                    kept.insert(sid.to_string(), effort_option(opened)?);
                }
                let option = kept.get_mut(sid)?;
                if option.efforts.default == *effort {
                    return None;
                }
                option.efforts.default = effort.clone();
                Some((option.id.clone(), effort.clone()))
            }
            Self::Listed { runtime, wanted } => {
                let option = effort_option(opened?);
                let efforts = remember_seen(runtime, option.as_ref());
                pick(option?, &efforts?, *wanted)
            }
            Self::Cursor { wanted, known } => {
                let opened = opened?;
                let option = effort_option(opened)?;
                let mut efforts = session_model(opened)
                    .and_then(|model| load::<CursorCatalog>(CURSOR_KEY)?.models.remove(model))
                    .or_else(|| known.clone())?;
                efforts.supported = option.efforts.supported.clone();
                pick(option, &efforts, *wanted)
            }
        }
    }
}

fn load<T: for<'de> Deserialize<'de>>(key: &str) -> Option<T> {
    if cfg!(test) {
        return None;
    }
    let raw = agent_doctor_core::store::open_settings_store()
        .ok()?
        .get_meta(&format!("think_efforts:{key}"))
        .ok()??;
    serde_json::from_str(&raw).ok()
}

fn save<T: Serialize>(key: &str, value: &T) {
    if cfg!(test) {
        return;
    }
    if let (Ok(store), Ok(raw)) = (
        agent_doctor_core::store::open_settings_store(),
        serde_json::to_string(value),
    ) {
        let _ = store.set_meta(&format!("think_efforts:{key}"), &raw);
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// One probe per key and app run, so a silent assistant is not asked again
/// and again.
fn first_try(key: &str) -> bool {
    static TRIED: Mutex<Vec<String>> = Mutex::new(Vec::new());
    if cfg!(test) {
        return false;
    }
    let mut tried = TRIED.lock().unwrap_or_else(|err| err.into_inner());
    if tried.iter().any(|seen| seen == key) {
        return false;
    }
    tried.push(key.to_string());
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Seen {
    efforts: Option<ModelEfforts>,
}

fn seen_key(runtime: &str) -> String {
    if runtime == "acp" {
        format!(
            "acp:{} {}",
            std::env::var("AGENT_DOCTOR_ACP_BIN").unwrap_or_default(),
            std::env::var("AGENT_DOCTOR_ACP_ARGS").unwrap_or_default()
        )
    } else {
        runtime.to_string()
    }
}

/// `None` when no session has been seen yet.
pub(crate) fn seen_efforts(runtime: &str) -> Option<Option<ModelEfforts>> {
    load::<Seen>(&seen_key(runtime)).map(|seen| seen.efforts)
}

/// A resumed session may still carry the effort of an earlier turn, so the
/// first default seen for the same list stays the default.
fn keep_default(before: Option<ModelEfforts>, now: &ModelEfforts) -> ModelEfforts {
    match before {
        Some(before) if before.supported == now.supported => before,
        _ => now.clone(),
    }
}

fn remember_seen(runtime: &str, option: Option<&EffortOption>) -> Option<ModelEfforts> {
    let before = seen_efforts(runtime);
    let efforts = option.map(|o| keep_default(before.clone().flatten(), &o.efforts));
    if before.as_ref() != Some(&efforts) {
        save(
            &seen_key(runtime),
            &Seen {
                efforts: efforts.clone(),
            },
        );
    }
    efforts
}

const CURSOR_KEY: &str = "cursor";

#[derive(Debug, Default, Serialize, Deserialize)]
struct CursorCatalog {
    at: u64,
    models: BTreeMap<String, ModelEfforts>,
}

fn cursor_capabilities() -> Value {
    json!({ "_meta": { "parameterizedModelPicker": true } })
}

fn parse_cursor_catalog(result: &Value) -> BTreeMap<String, ModelEfforts> {
    result
        .get("models")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|model| {
            let id = model.get("value")?.as_str()?.to_string();
            Some((id, effort_option(model)?.efforts))
        })
        .collect()
}

/// `cursor-grok-4.6-high-fast` names the model `grok-4.6`.
fn find_cursor_model<'a>(
    models: &'a BTreeMap<String, ModelEfforts>,
    wanted: &str,
) -> Option<&'a ModelEfforts> {
    let mut wanted = wanted.to_ascii_lowercase();
    // `claude-4.6-sonnet-medium` names the model `claude-sonnet-4-6`.
    let parts: Vec<&str> = wanted.splitn(4, '-').collect();
    if let ["claude", version, family, rest @ ..] = parts.as_slice() {
        if version.starts_with(|c: char| c.is_ascii_digit()) {
            let version = version.replace('.', "-");
            wanted = ["claude", family, &version]
                .iter()
                .chain(rest)
                .copied()
                .collect::<Vec<_>>()
                .join("-");
        }
    }
    let bare = wanted.strip_prefix("cursor-").unwrap_or(&wanted);
    models
        .iter()
        .filter(|(id, _)| {
            let id = id.to_ascii_lowercase();
            [wanted.as_str(), bare].iter().any(|name| {
                name.strip_prefix(id.as_str())
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
            })
        })
        .max_by_key(|(id, _)| id.len())
        .map(|(_, efforts)| efforts)
}

fn read_json(path: PathBuf) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

fn cursor_last_model() -> Option<String> {
    let dir = std::env::var_os("CURSOR_CONFIG_DIR")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|home| home.join(".cursor")))?;
    let config = read_json(dir.join("cli-config.json"))?;
    config
        .pointer("/selectedModel/modelId")
        .or_else(|| config.pointer("/model/modelId"))?
        .as_str()
        .map(str::to_string)
}

fn binary(var: &str, find: fn() -> Option<PathBuf>) -> Option<String> {
    std::env::var(var)
        .ok()
        .map(|bin| bin.trim().to_string())
        .filter(|bin| !bin.is_empty())
        .or_else(|| find().map(|path| path.display().to_string()))
}

pub(crate) fn cursor_efforts(model: Option<&str>, may_ask: bool) -> Option<ModelEfforts> {
    static ASKING: Mutex<()> = Mutex::new(());
    let mut catalog = load::<CursorCatalog>(CURSOR_KEY).unwrap_or_default();
    if may_ask && now().saturating_sub(catalog.at) > KEEP_SECS {
        let _one = ASKING.lock().unwrap_or_else(|err| err.into_inner());
        catalog = load::<CursorCatalog>(CURSOR_KEY).unwrap_or_default();
        if now().saturating_sub(catalog.at) > KEEP_SECS && first_try(CURSOR_KEY) {
            if let Some(models) = ask_cursor().filter(|models| !models.is_empty()) {
                catalog = CursorCatalog { at: now(), models };
                save(CURSOR_KEY, &catalog);
            }
        }
    }
    if catalog.models.is_empty() {
        return None;
    }
    let model = model.map(str::to_string).or_else(cursor_last_model)?;
    find_cursor_model(&catalog.models, &model).cloned()
}

fn ask_cursor() -> Option<BTreeMap<String, ModelEfforts>> {
    let bin = binary(
        "AGENT_DOCTOR_CURSOR_BIN",
        agent_doctor_core::adapters::cursor_cli_path,
    )?;
    let mut cmd = command_from_cli(&bin);
    cmd.arg("acp");
    agent_doctor_core::session_env::apply_cursor_env(&mut cmd, &HashMap::new());
    let mut probe = Probe::start(cmd, Some(cursor_capabilities()))?;
    Some(parse_cursor_catalog(
        &probe.call("cursor/list_available_models", json!({}))?,
    ))
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct QoderCatalog {
    at: u64,
    default_model: String,
    models: Vec<QoderModel>,
}

#[derive(Debug, Serialize, Deserialize)]
struct QoderModel {
    id: String,
    name: String,
    efforts: Option<ModelEfforts>,
}

/// Qoder lists every model's efforts at once. `Standard` is the effort the
/// person saved in Qoder itself, else the model's own.
pub(crate) fn qoder_efforts(model: Option<&str>, may_ask: bool) -> Option<ModelEfforts> {
    static ASKING: Mutex<()> = Mutex::new(());
    let dir = agent_doctor_core::adapters::qoder_config_dir();
    let key = format!("qoder:{}", dir.display());
    let stale = |catalog: &QoderCatalog| now().saturating_sub(catalog.at) > KEEP_SECS;
    let mut catalog = load::<QoderCatalog>(&key).unwrap_or_default();
    if may_ask && stale(&catalog) {
        let _one = ASKING.lock().unwrap_or_else(|err| err.into_inner());
        catalog = load::<QoderCatalog>(&key).unwrap_or_default();
        if stale(&catalog) && first_try(&key) {
            if let Some(fresh) = ask_qoder().filter(|fresh| !fresh.models.is_empty()) {
                catalog = fresh;
                save(&key, &catalog);
            }
        }
    }
    let settings = read_json(dir.join("settings.json")).unwrap_or(Value::Null);
    qoder_model_efforts(&catalog, &settings, model)
}

fn qoder_model_efforts(
    catalog: &QoderCatalog,
    settings: &Value,
    model: Option<&str>,
) -> Option<ModelEfforts> {
    let wanted = model
        .or_else(|| settings.pointer("/model/name").and_then(Value::as_str))
        .filter(|name| !name.trim().is_empty())
        .unwrap_or(&catalog.default_model);
    let found = catalog.models.iter().find(|known| {
        known.id.eq_ignore_ascii_case(wanted) || known.name.eq_ignore_ascii_case(wanted)
    })?;
    let mut efforts = found.efforts.clone()?;
    let saved = settings
        .get("model")
        .and_then(|model| model.get("preferences"))
        .and_then(|prefs| prefs.get(&found.id))
        .and_then(|pref| pref.pointer("/reasoning/effort"))
        .and_then(Value::as_str);
    if let Some(saved) = saved {
        if saved == "none" {
            // Thinking is switched off for this model in Qoder.
            return None;
        }
        if efforts.supported.iter().any(|known| known == saved) {
            efforts.default = saved.to_string();
        }
    }
    Some(efforts)
}

fn parse_qoder_catalog(result: &Value) -> QoderCatalog {
    let mut catalog = QoderCatalog {
        at: now(),
        default_model: "auto".into(),
        models: Vec::new(),
    };
    for model in result
        .get("models")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let text = |name: &str| model.get(name).and_then(Value::as_str);
        let Some(id) = text("modelId").or_else(|| text("value")) else {
            continue;
        };
        if model.get("isDefault").and_then(Value::as_bool) == Some(true) {
            catalog.default_model = id.to_string();
        }
        let supported: Vec<String> = model
            .get("efforts")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        let efforts = text("defaultEffort")
            .filter(|effort| supported.iter().any(|known| known == effort))
            .map(|effort| ModelEfforts {
                default: effort.to_string(),
                supported: supported.clone(),
            });
        catalog.models.push(QoderModel {
            id: id.to_string(),
            name: text("displayName").unwrap_or(id).to_string(),
            efforts,
        });
    }
    catalog
}

fn ask_qoder() -> Option<QoderCatalog> {
    if !agent_doctor_core::is_runtime_logged_in("qoder") {
        return None;
    }
    let bin = binary(
        "AGENT_DOCTOR_QODER_BIN",
        agent_doctor_core::adapters::qoder_cli_path,
    )?;
    let mut cmd = command_from_cli(&bin);
    cmd.arg("--sdk")
        .arg("--settings")
        .arg(r#"{"providers":{},"security":{"auth":{"useExternal":false}}}"#);
    agent_doctor_core::session_env::scrub_subscription_gateway_env(&mut cmd);
    cmd.env_remove("QODER_MODEL");
    let dir = tempfile::tempdir().ok()?;
    cmd.current_dir(dir.path());
    let mut probe = Probe::spawn(cmd)?;
    // `qodercli` auth only reads the login already on this computer.
    probe.control(json!({
        "type": "daemon.initialize",
        "daemon_protocol_version": 2,
        "sdk_version": env!("CARGO_PKG_VERSION"),
        "capabilities": ["multi_session_v2"],
        "auth": { "type": "qodercli" },
    }))?;
    Some(parse_qoder_catalog(&probe.control(
        json!({ "type": "daemon.get_models", "fetchStrategy": "live" }),
    )?))
}

pub(crate) fn pi_configured_effort() -> Option<String> {
    let settings = read_json(agent_doctor_core::adapters::pi_agent_dir().join("settings.json"))?;
    settings
        .get("defaultThinkingLevel")?
        .as_str()
        .map(str::to_string)
}

/// Older Hermes versions refuse `--reasoning` and with it the whole turn.
pub(crate) fn hermes_takes_effort() -> bool {
    if cfg!(test) {
        return false;
    }
    let bin = std::env::var("AGENT_DOCTOR_HERMES_BIN")
        .ok()
        .map(PathBuf::from)
        .or_else(|| agent_doctor_core::adapters::util::find_binary("hermes"));
    let Some(bin) = bin else { return false };
    agent_doctor_core::exec::run_probe_cached(&bin, &["chat", "--help"], PROBE_WAIT)
        .is_ok_and(|out| String::from_utf8_lossy(&out.stdout).contains("--reasoning"))
}

/// A short conversation with an assistant, only to read its options.
struct Probe {
    child: Child,
    pipes: LivePipes,
    writer: PromptSessionControl,
    next_id: i64,
    deadline: Instant,
}

impl Probe {
    fn start(cmd: Command, capabilities: Option<Value>) -> Option<Self> {
        let mut probe = Self::spawn(cmd)?;
        let mut params = json!({
            "protocolVersion": 1,
            "clientInfo": { "name": "agent_doctor", "version": env!("CARGO_PKG_VERSION") },
        });
        if let Some(capabilities) = capabilities {
            params["clientCapabilities"] = capabilities;
        }
        probe.call("initialize", params)?;
        Some(probe)
    }

    fn spawn(mut cmd: Command) -> Option<Self> {
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd.spawn().ok()?;
        let Ok(pipes) = LivePipes::attach(&mut child) else {
            let pid = child.id();
            force_stop_child(&mut child, pid);
            return None;
        };
        let writer = PromptSessionControl::default();
        if let Some(stdin) = child.stdin.take() {
            writer.attach_stdin(stdin);
        }
        Some(Self {
            child,
            pipes,
            writer,
            next_id: 1,
            deadline: Instant::now() + PROBE_WAIT,
        })
    }

    fn call(&mut self, method: &str, params: Value) -> Option<Value> {
        let id = self.next_id;
        self.next_id += 1;
        let mut answer = self.ask(
            &json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }),
            |message| {
                message.get("method").is_none()
                    && message.get("id").and_then(Value::as_i64) == Some(id)
            },
        )?;
        answer.get_mut("result").map(Value::take)
    }

    /// The same exchange in the form `qodercli --sdk` speaks.
    fn control(&mut self, request: Value) -> Option<Value> {
        let id = self.next_id.to_string();
        self.next_id += 1;
        let mut answer = self.ask(
            &json!({ "type": "control_request", "request_id": id, "request": request }),
            |message| {
                message.get("type").and_then(Value::as_str) == Some("control_response")
                    && message
                        .pointer("/response/request_id")
                        .and_then(Value::as_str)
                        == Some(id.as_str())
            },
        )?;
        if answer.pointer("/response/subtype").and_then(Value::as_str) != Some("success") {
            return None;
        }
        Some(
            answer
                .pointer_mut("/response/response")
                .map_or(Value::Null, Value::take),
        )
    }

    fn ask(&mut self, request: &Value, answers: impl Fn(&Value) -> bool) -> Option<Value> {
        self.writer.write_line(&request.to_string()).ok()?;
        while Instant::now() < self.deadline {
            let exited = !matches!(self.child.try_wait(), Ok(None));
            for (is_stdout, line) in self.pipes.drain() {
                let Ok(message) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if is_stdout && answers(&message) {
                    return Some(message);
                }
            }
            if exited {
                return None;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        None
    }
}

impl Drop for Probe {
    fn drop(&mut self) {
        self.writer.close();
        let pid = self.child.id();
        force_stop_child(&mut self.child, pid);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(current: &str) -> Value {
        json!({ "configOptions": [
            { "id": "model", "category": "model", "currentValue": "m1", "options": [] },
            { "id": "thinking", "category": "thought_level", "currentValue": "true",
              "options": [{ "value": "false" }, { "value": "true" }] },
            { "id": "effort", "category": "thought_level", "currentValue": current,
              "options": [{ "group": "g", "options": [
                  { "value": "low" }, { "value": "high" }, { "value": "extra-high" }] }] },
        ] })
    }

    fn pair(id: &str, value: &str) -> Option<(String, String)> {
        Some((id.into(), value.into()))
    }

    #[cfg(unix)]
    #[test]
    fn probe_reads_an_answer() {
        let mut cmd = Command::new("/bin/sh"); // raw-spawn-ok
        cmd.args([
            "-c",
            r#"read a; echo '{"id":1,"result":{}}'; read b; echo '{"id":2,"result":{"ok":true}}'; read c"#,
        ]);
        let mut probe = Probe::start(cmd, None).unwrap();
        assert_eq!(probe.call("x", json!({})), Some(json!({ "ok": true })));
    }

    #[test]
    fn qoder_models_answer_to_their_shown_name() {
        let catalog = parse_qoder_catalog(&json!({ "models": [
            { "modelId": "auto", "displayName": "Auto" },
            { "modelId": "gmodel", "displayName": "GLM-5.3",
              "efforts": ["high", "low", "max"], "defaultEffort": "high" },
        ] }));
        let efforts = |settings: Value, model| qoder_model_efforts(&catalog, &settings, model);
        assert_eq!(efforts(Value::Null, None), None);
        assert_eq!(
            efforts(Value::Null, Some("glm-5.3")).unwrap().default,
            "high"
        );
        let saved = |effort: &str| {
            json!({ "model": { "name": "gmodel",
                "preferences": { "gmodel": { "reasoning": { "effort": effort } } } } })
        };
        assert_eq!(efforts(saved("max"), None).unwrap().default, "max");
        assert_eq!(efforts(saved("none"), None), None);
    }

    #[test]
    fn graded_option_wins_over_the_switch() {
        let option = effort_option(&options("high")).unwrap();
        assert_eq!(option.id, "effort");
        assert_eq!(option.efforts.supported, ["low", "high", "extra-high"]);
        assert_eq!(session_model(&options("high")), Some("m1"));
        assert!(effort_option(&json!({})).is_none());
    }

    #[test]
    fn fixed_effort_reaches_a_kept_session() {
        let think = |effort: &str| AcpThink::Fixed {
            effort: effort.into(),
        };
        assert_eq!(think("high").choice("k1", Some(&options("high"))), None);
        assert_eq!(think("low").choice("k1", None), pair("effort", "low"));
        assert_eq!(think("low").choice("k1", None), None);
        assert_eq!(think("high").choice("k1", None), pair("effort", "high"));
        assert_eq!(think("high").choice("k2", Some(&json!({}))), None);
        assert_eq!(think("high").choice("k2", None), None);
    }

    #[test]
    fn cursor_standard_restores_the_model_default() {
        let known = effort_option(&options("high")).map(|o| o.efforts);
        let think = |wanted| AcpThink::Cursor {
            wanted,
            known: known.clone(),
        };
        assert_eq!(
            think(ThinkLevel::Standard).choice("s", Some(&options("low"))),
            pair("effort", "high")
        );
        assert_eq!(
            think(ThinkLevel::Max).choice("s", Some(&options("high"))),
            pair("effort", "extra-high")
        );
        let unknown = AcpThink::Cursor {
            wanted: ThinkLevel::Quick,
            known: None,
        };
        assert_eq!(unknown.choice("s", Some(&options("high"))), None);
    }

    #[test]
    fn cursor_slugs_find_their_model() {
        let mut entry = options("high");
        entry["value"] = json!("grok-4.6");
        let mut models =
            parse_cursor_catalog(&json!({ "models": [entry, { "value": "default" }] }));
        assert_eq!(models.len(), 1);
        assert!(find_cursor_model(&models, "cursor-grok-4.6-high-fast").is_some());
        assert!(find_cursor_model(&models, "grok-4.61").is_none());
        let known = models["grok-4.6"].clone();
        models.insert("claude-sonnet-4-6".into(), known);
        assert!(find_cursor_model(&models, "claude-4.6-sonnet-medium").is_some());
    }

    #[test]
    fn first_default_stays() {
        let first = effort_option(&options("high")).unwrap().efforts;
        let later = effort_option(&options("low")).unwrap().efforts;
        assert_eq!(keep_default(Some(first.clone()), &later), first);
        let think = AcpThink::Listed {
            runtime: "acp",
            wanted: ThinkLevel::Quick,
        };
        assert_eq!(
            think.choice("s", Some(&options("high"))),
            pair("effort", "low")
        );
    }
}
