//! 排期任务的桌面端管理：和手机共用站点上的同一批排期行。
//! 电脑只做 CRUD；到点派发仍是 channel-hub 的职责（服务器单点调度）。
//! `client_id` 把排期绑到某台电脑；空 = 跟账号默认电脑走。

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use super::teamups_auth::{error_body, http_client, mall_base_url};
use crate::store::open_settings_store;

static SERVER_CLOCK_KNOWN: AtomicBool = AtomicBool::new(false);
static SERVER_CLOCK_OFFSET_MS: AtomicI64 = AtomicI64::new(0);

/// 最近一次 TeamUps HTTP 响应中测得的 `服务器时间 - 本机时间`（毫秒）。
/// 尚未收到过带 `Date` 头的响应时返回 `None`。
pub fn teamups_server_clock_offset_ms() -> Option<i64> {
    if SERVER_CLOCK_KNOWN.load(Ordering::Relaxed) {
        Some(SERVER_CLOCK_OFFSET_MS.load(Ordering::Relaxed))
    } else {
        None
    }
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = y - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(m);
    let d = i64::from(d);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// 解析 HTTP `Date` 响应头（IMF-fixdate，如 `Sun, 13 Dec 2026 09:42:49 GMT`）为 Unix 毫秒。
fn parse_http_date_ms(raw: &str) -> Option<i64> {
    let parts: Vec<&str> = raw.split_whitespace().collect();
    if parts.len() < 5 {
        return None;
    }
    let day: u32 = parts[1].parse().ok()?;
    let month: u32 = match parts[2] {
        "Jan" => 1,
        "Feb" => 2,
        "Mar" => 3,
        "Apr" => 4,
        "May" => 5,
        "Jun" => 6,
        "Jul" => 7,
        "Aug" => 8,
        "Sep" => 9,
        "Oct" => 10,
        "Nov" => 11,
        "Dec" => 12,
        _ => return None,
    };
    let year: i64 = parts[3].parse().ok()?;
    let mut hms = parts[4].split(':');
    let hour: i64 = hms.next()?.parse().ok()?;
    let minute: i64 = hms.next()?.parse().ok()?;
    let second: i64 = hms.next()?.parse().ok()?;
    if !(1..=31).contains(&day)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&minute)
        || !(0..=60).contains(&second)
    {
        return None;
    }
    let days = days_from_civil(year, month, day);
    let secs = days * 86_400 + hour * 3600 + minute * 60 + second;
    Some(secs * 1000)
}

fn record_server_clock_from_header(date_header: Option<&str>) {
    let Some(raw) = date_header else { return };
    let Some(server_ms) = parse_http_date_ms(raw) else {
        return;
    };
    let Ok(local_dur) = SystemTime::now().duration_since(UNIX_EPOCH) else {
        return;
    };
    let local_ms = local_dur.as_millis() as i64;
    SERVER_CLOCK_OFFSET_MS.store(server_ms - local_ms, Ordering::Relaxed);
    SERVER_CLOCK_KNOWN.store(true, Ordering::Relaxed);
}

#[derive(Debug, Clone, Serialize)]
pub struct TeamupsSchedule {
    pub id: String,
    pub chat: String,
    pub title: String,
    pub prompt: String,
    pub freq: String,
    pub hhmm: String,
    pub weekdays: String,
    pub tz: String,
    /// 哪台电脑跑。空 = 账号默认电脑。
    pub client_id: String,
    /// 绑定电脑的名字（离线也能展示具体哪台）。
    pub client_name: String,
    /// 绑定的项目名称（跨端同步；空 = 跟随默认项目）。
    #[serde(default)]
    pub project_name: String,
    /// 绑定的执行助手（跨端同步；空 = 跟随默认助手）。
    #[serde(default)]
    pub runtime: String,
    /// `advanced` 派到节点池；空或 `normal` 走正常模式。
    #[serde(default)]
    pub mode: String,
    pub next_run_at: u64,
    pub enabled: bool,
    pub last_status: String,
    pub last_run_at: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct TeamupsComputer {
    pub id: String,
    pub name: String,
    pub os: String,
    pub default: bool,
    /// Address on that computer's own LAN. Empty when the site did not send one.
    #[serde(default, rename = "localIp", skip_serializing_if = "String::is_empty")]
    pub local_ip: String,
    /// That computer turned on 分享到外网.
    #[serde(default, rename = "wan", skip_serializing_if = "std::ops::Not::not")]
    pub wan: bool,
    /// Public address, only when `wan` is on and the address is reachable from another network.
    #[serde(default, rename = "publicIp", skip_serializing_if = "String::is_empty")]
    pub public_ip: String,
    /// SSH user on that computer. Present only while it is shared to the internet.
    #[serde(default, rename = "sshUser", skip_serializing_if = "String::is_empty")]
    pub ssh_user: String,
    /// SSH public key. Present whenever that computer has published one.
    #[serde(default, rename = "sshPub", skip_serializing_if = "String::is_empty")]
    pub ssh_pub: String,
    /// That computer turned on 作为节点 and can take advanced jobs.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub node: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TeamupsScheduleInput {
    pub prompt: String,
    pub freq: String,
    pub hhmm: String,
    pub weekdays: String,
    pub tz: String,
    #[serde(default)]
    pub client_id: String,
    #[serde(default)]
    pub client_name: String,
    #[serde(default)]
    pub project_name: String,
    #[serde(default)]
    pub runtime: String,
    #[serde(default)]
    pub mode: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct TeamupsRunOutcome {
    pub sent: bool,
    pub job_id: String,
}

fn auth() -> Result<(String, String)> {
    let store = open_settings_store()?;
    let base = mall_base_url()?;
    let license = store
        .get_teamups_license()?
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    match license {
        Some(license) => Ok((base, license)),
        None => bail!("还没登录 TeamUps，登录后才能管理排期。"),
    }
}

/// Same account line the computer list uses, as a websocket URL.
/// Dispatching to the node pool does not require this computer to be a node.
pub fn teamups_pool_channel_auth() -> Result<(String, String)> {
    let (base, license) = auth()?;
    Ok((
        super::teamups_channel::teamups_channel_ws_url(&base),
        license,
    ))
}

fn clip(value: &str, max: usize) -> String {
    value.trim().chars().take(max).collect()
}

fn parse_schedule(value: &Value) -> Option<TeamupsSchedule> {
    let id = value.get("id").and_then(Value::as_str)?.trim();
    if id.is_empty() {
        return None;
    }
    let chat = value
        .get("chat")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(|text| text.trim_start_matches("phone:").to_string())
        .unwrap_or_else(|| format!("sched-{id}"));
    Some(TeamupsSchedule {
        id: id.to_string(),
        chat,
        title: value
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        prompt: value
            .get("prompt")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        freq: value
            .get("freq")
            .and_then(Value::as_str)
            .unwrap_or("daily")
            .to_string(),
        hhmm: value
            .get("hhmm")
            .and_then(Value::as_str)
            .unwrap_or("08:00")
            .to_string(),
        weekdays: value
            .get("weekdays")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        tz: value
            .get("tz")
            .and_then(Value::as_str)
            .unwrap_or("Asia/Shanghai")
            .to_string(),
        client_id: clip(
            value.get("clientId").and_then(Value::as_str).unwrap_or(""),
            64,
        ),
        client_name: clip(
            value
                .get("clientName")
                .and_then(Value::as_str)
                .unwrap_or(""),
            80,
        ),
        project_name: clip(
            value
                .get("projectName")
                .and_then(Value::as_str)
                .unwrap_or(""),
            120,
        ),
        runtime: clip(
            value.get("runtime").and_then(Value::as_str).unwrap_or(""),
            64,
        ),
        mode: if value.get("mode").and_then(Value::as_str) == Some("advanced") {
            "advanced".to_string()
        } else {
            "normal".to_string()
        },
        next_run_at: value.get("nextRunAt").and_then(Value::as_u64).unwrap_or(0),
        enabled: value
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        last_status: value
            .get("lastStatus")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        last_run_at: value.get("lastRunAt").and_then(Value::as_u64).unwrap_or(0),
    })
}

/// 带登录态的站点请求；401/403 统一提示重登。
fn request_json(method: reqwest::Method, path: &str, body: Option<Value>) -> Result<Value> {
    let (base, license) = auth()?;
    let url = format!("{base}{path}");
    let mut request = http_client()?
        .request(method.clone(), &url)
        .header("Authorization", format!("Bearer {license}"))
        .header("Accept", "application/json");
    if let Some(body) = body {
        request = request
            .header("Content-Type", "application/json")
            .json(&body);
    }
    let resp = request.send().with_context(|| format!("{method} {url}"))?;
    record_server_clock_from_header(
        resp.headers()
            .get(reqwest::header::DATE)
            .and_then(|v| v.to_str().ok()),
    );
    let status = resp.status();
    let text = resp.text().unwrap_or_default();
    if status.as_u16() == 401 || status.as_u16() == 403 {
        bail!("登录已过期，请重新登录 TeamUps。");
    }
    if !status.is_success() {
        bail!("TeamUps 请求失败（{status}）：{}", error_body(&text));
    }
    if text.trim().is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_str(&text).with_context(|| format!("invalid JSON from {path}"))
}

/// 当前账号的全部排期（手机和本机建的都在）。
pub fn teamups_schedules() -> Result<Vec<TeamupsSchedule>> {
    let body = request_json(reqwest::Method::GET, "/api/v1/doctor/schedules", None)?;
    let rows = body
        .get("schedules")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    Ok(rows.iter().filter_map(parse_schedule).collect())
}

/// 新建排期。`client_id` 绑到某台电脑；给空串就跟默认电脑。
pub fn teamups_create_schedule(input: &TeamupsScheduleInput) -> Result<TeamupsSchedule> {
    let prompt = clip(&input.prompt, 4000);
    if prompt.is_empty() {
        bail!("请填写要让电脑做的事。");
    }
    let client_id = clip(&input.client_id, 64);
    let mut client_name = clip(&input.client_name, 80);
    if !client_id.is_empty()
        && client_name.is_empty()
        && client_id == super::teamups_channel::channel_client_id()
    {
        client_name = clip(&super::teamups_channel::computer_name(), 80);
    }
    let body = request_json(
        reqwest::Method::POST,
        "/api/v1/doctor/schedules",
        Some(json!({
            "prompt": prompt,
            "freq": clip(&input.freq, 8),
            "hhmm": clip(&input.hhmm, 5),
            "weekdays": clip(&input.weekdays, 16),
            "tz": clip(&input.tz, 64),
            "clientId": client_id,
            "clientName": client_name,
            "projectName": clip(&input.project_name, 120),
            "runtime": clip(&input.runtime, 64),
            "mode": if input.mode.trim() == "advanced" { "advanced" } else { "normal" },
        })),
    )?;
    parse_schedule(body.get("schedule").unwrap_or(&Value::Null))
        .ok_or_else(|| anyhow::anyhow!("排期保存了，但返回格式不对。"))
}

/// 改排期。`patch` 直接透传站点认识的字段（prompt/freq/hhmm/weekdays/tz/clientId/enabled）。
pub fn teamups_update_schedule(id: &str, patch: &Value) -> Result<TeamupsSchedule> {
    let id = clip(id, 80);
    if id.is_empty() {
        bail!("缺排期 id。");
    }
    let Some(map) = patch.as_object() else {
        bail!("排期修改内容不对。");
    };
    let mut payload = map.clone();
    if let Some(cid) = payload.get("clientId").and_then(Value::as_str) {
        let cid = clip(cid, 64);
        let has_name = payload
            .get("clientName")
            .and_then(Value::as_str)
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);
        if !cid.is_empty() && !has_name && cid == super::teamups_channel::channel_client_id() {
            payload.insert(
                "clientName".to_string(),
                Value::String(clip(&super::teamups_channel::computer_name(), 80)),
            );
        }
    }
    let body = request_json(
        reqwest::Method::PATCH,
        &format!("/api/v1/doctor/schedules/{id}"),
        Some(Value::Object(payload)),
    )?;
    parse_schedule(body.get("schedule").unwrap_or(&Value::Null))
        .ok_or_else(|| anyhow::anyhow!("排期改了，但返回格式不对。"))
}

/// 删排期；会话历史保留在站点上。
pub fn teamups_delete_schedule(id: &str) -> Result<bool> {
    let id = clip(id, 80);
    if id.is_empty() {
        bail!("缺排期 id。");
    }
    let body = request_json(
        reqwest::Method::DELETE,
        &format!("/api/v1/doctor/schedules/{id}"),
        None,
    )?;
    Ok(body.get("deleted").and_then(Value::as_bool).unwrap_or(true))
}

/// 立即跑一次（不打乱排期节奏）。返回是否当场派到了电脑。
pub fn teamups_run_schedule(id: &str) -> Result<TeamupsRunOutcome> {
    let id = clip(id, 80);
    if id.is_empty() {
        bail!("缺排期 id。");
    }
    let body = request_json(
        reqwest::Method::POST,
        &format!("/api/v1/doctor/schedules/{id}/run"),
        Some(json!({})),
    )?;
    Ok(TeamupsRunOutcome {
        sent: body.get("sent").and_then(Value::as_bool).unwrap_or(false),
        job_id: body
            .get("jobId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
    })
}

fn text_field(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string()
}

/// 账号的电脑列表，用来把 client_id 翻译成名字。
pub fn teamups_computers() -> Result<Vec<TeamupsComputer>> {
    let body = request_json(reqwest::Method::GET, "/api/v1/account/computers", None)?;
    let rows = body
        .get("computers")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    Ok(rows
        .iter()
        .filter_map(|value| {
            let id = value.get("id").and_then(Value::as_str)?.trim();
            if id.is_empty() {
                return None;
            }
            Some(TeamupsComputer {
                id: id.to_string(),
                name: value
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                os: value
                    .get("os")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                default: value
                    .get("default")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                local_ip: text_field(value, "localIp"),
                wan: value.get("wan").and_then(Value::as_bool).unwrap_or(false),
                public_ip: text_field(value, "publicIp"),
                ssh_user: text_field(value, "sshUser"),
                ssh_pub: text_field(value, "sshPub"),
                node: value.get("node").and_then(Value::as_bool).unwrap_or(false),
            })
        })
        .collect())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TeamupsProactiveProposal {
    #[serde(rename = "proposalId")]
    pub proposal_id: String,
    pub title: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub permission: String,
    pub prompt: String,
    #[serde(
        default,
        rename = "expectedValue",
        skip_serializing_if = "String::is_empty"
    )]
    pub expected_value: String,
    #[serde(
        default,
        rename = "riskLevel",
        skip_serializing_if = "String::is_empty"
    )]
    pub risk_level: String,
    #[serde(default, rename = "riskNote", skip_serializing_if = "String::is_empty")]
    pub risk_note: String,
    #[serde(
        default,
        rename = "draftSummary",
        skip_serializing_if = "String::is_empty"
    )]
    pub draft_summary: String,
    #[serde(
        default,
        rename = "draftContent",
        skip_serializing_if = "String::is_empty"
    )]
    pub draft_content: String,
    #[serde(
        default,
        rename = "draftCheck",
        skip_serializing_if = "String::is_empty"
    )]
    pub draft_check: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub category: String,
    #[serde(
        default,
        rename = "targetPath",
        skip_serializing_if = "String::is_empty"
    )]
    pub target_path: String,
    #[serde(default)]
    pub status: String,
    #[serde(default, rename = "decidedAt")]
    pub decided_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TeamupsProactivePlan {
    pub id: String,
    #[serde(default)]
    pub chat: String,
    #[serde(default)]
    pub date: String,
    #[serde(default, rename = "projectName")]
    pub project_name: String,
    #[serde(default)]
    pub runtime: String,
    #[serde(default, rename = "clientId")]
    pub client_id: String,
    #[serde(default, rename = "clientName")]
    pub client_name: String,
    #[serde(default)]
    pub proposals: Vec<TeamupsProactiveProposal>,
    #[serde(default, rename = "createdAt")]
    pub created_at: u64,
    #[serde(default, rename = "updatedAt")]
    pub updated_at: u64,
}

/// 拉取当前账号云端「待你确认」的主动建议列表（含手机/网页已批准待执行的条目）。
pub fn teamups_proactive_plans() -> Result<Vec<TeamupsProactivePlan>> {
    let body = request_json(reqwest::Method::GET, "/api/v1/doctor/proactive-plans", None)?;
    let raw = body
        .get("plans")
        .cloned()
        .unwrap_or_else(|| Value::Array(vec![]));
    Ok(serde_json::from_value(raw).unwrap_or_default())
}

/// 桌面巡检出「待你确认」建议后同步上传到云端，供手机和网页查看审批。
pub fn teamups_upsert_proactive_plan(plan: &TeamupsProactivePlan) -> Result<TeamupsProactivePlan> {
    let mut payload = plan.clone();
    if payload.client_id.trim().is_empty() {
        payload.client_id = super::teamups_channel::channel_client_id();
    }
    if payload.client_name.trim().is_empty() {
        payload.client_name = super::teamups_channel::computer_name();
    }
    let body = request_json(
        reqwest::Method::POST,
        "/api/v1/doctor/proactive-plans",
        Some(serde_json::to_value(&payload)?),
    )?;
    let saved = body.get("plan").cloned().unwrap_or(Value::Null);
    serde_json::from_value(saved).context("invalid proactive plan response")
}

/// 同步某条建议的审批/派发状态（approve | reject | dispatched）。
pub fn teamups_decide_proactive_plan(
    plan_id: &str,
    proposal_id: &str,
    action: &str,
) -> Result<TeamupsProactivePlan> {
    let plan_id = clip(plan_id, 120);
    let proposal_id = clip(proposal_id, 80);
    let action = clip(action, 24);
    if plan_id.is_empty() || proposal_id.is_empty() || action.is_empty() {
        bail!("缺少待确认建议的参数。");
    }
    let body = request_json(
        reqwest::Method::POST,
        &format!("/api/v1/doctor/proactive-plans/{plan_id}/decide"),
        Some(json!({
            "proposalId": proposal_id,
            "action": action,
        })),
    )?;
    let saved = body.get("plan").cloned().unwrap_or(Value::Null);
    serde_json::from_value(saved).context("invalid proactive plan decide response")
}

#[cfg(test)]
mod tests {
    use super::parse_http_date_ms;

    #[test]
    fn parse_http_date_ms_parses_imf_fixdate() {
        assert_eq!(parse_http_date_ms("Thu, 01 Jan 1970 00:00:00 GMT"), Some(0));
        // 2026-12-13T09:42:49Z
        assert_eq!(
            parse_http_date_ms("Sun, 13 Dec 2026 09:42:49 GMT"),
            Some(1_797_154_969_000)
        );
        assert_eq!(parse_http_date_ms("not a date"), None);
    }
}
