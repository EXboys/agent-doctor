//! Outbound socket to the TeamUps site. Feishu messages arrive as jobs.

use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;

use agent_doctor_core::{
    clean_reply_images, parse_channel_auto_allow, parse_channel_choices, parse_channel_stop,
    parse_teamups_channel_job, parse_teamups_channel_sync, read_reply_image_in,
    set_teamups_channel_enabled, set_teamups_channel_node_enabled,
    set_teamups_channel_node_relax_enabled, set_teamups_channel_since,
    set_teamups_transcript_clear_pending, set_teamups_transcript_sync_enabled, settings_db_path,
    teamups_channel_auth, teamups_channel_client_id, teamups_channel_computer_name,
    teamups_channel_enabled, teamups_channel_heard, teamups_channel_hello,
    teamups_channel_node_enabled, teamups_channel_node_relax_enabled, teamups_channel_reply,
    teamups_channel_signed_in, teamups_channel_transcript_clear_frame,
    teamups_channel_transcript_frame, teamups_transcript_clear_pending,
    teamups_transcript_sync_enabled, TeamupsChannelFile,
};
use futures_util::{Sink, SinkExt, StreamExt};
use serde::Serialize;
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::{mpsc, Notify};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, http::HeaderValue, Message},
};

static CONNECTED: AtomicBool = AtomicBool::new(false);
static LOG_LOCK: Mutex<()> = Mutex::new(());

/// Ask the site every so often. A line that answers nothing for `SILENT_LIMIT`
/// is gone, even when the operating system still calls it open.
const BEAT_EVERY: Duration = Duration::from_secs(25);
const SILENT_LIMIT: Duration = Duration::from_secs(70);
/// A dead socket must not sit inside `send` forever. That stalls the read loop,
/// so a phone stop never arrives and this computer never redials.
const WRITE_LIMIT: Duration = Duration::from_secs(8);
const LOG_MAX_BYTES: u64 = 1_000_000;

/// One line per step a Feishu message takes on this computer.
/// `<config>/logs/channel.log`. Starts over past `LOG_MAX_BYTES`.
pub fn note(line: &str) {
    let Some(dir) = settings_db_path().and_then(|p| p.parent().map(|d| d.join("logs"))) else {
        return;
    };
    let _guard = LOG_LOCK.lock();
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let path = dir.join("channel.log");
    let reset = std::fs::metadata(&path)
        .map(|meta| meta.len() > LOG_MAX_BYTES)
        .unwrap_or(false);
    let file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(!reset)
        .truncate(reset)
        .open(&path);
    if let Ok(mut file) = file {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = writeln!(file, "{stamp} {line}");
    }
}

fn clip(text: &str) -> String {
    let flat: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    flat.chars().take(40).collect()
}

struct Outbound(Mutex<Option<mpsc::UnboundedSender<String>>>);
struct Wake(Arc<Notify>);

#[derive(Clone, Serialize)]
pub struct ChannelPref {
    enabled: bool,
    signed_in: bool,
    /// 本机的 channel id：排期绑电脑时用。
    client_id: String,
    /// 本机的电脑名称：即使未连上远端也能立即显示名字。
    computer_name: String,
    /// 会话内容上传（手机看电脑会话）的开关，默认关。
    transcript_enabled: bool,
    node_enabled: bool,
    node_relax: bool,
}

#[derive(Clone, Serialize)]
struct JobFilePayload {
    name: String,
    path: String,
    kind: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct JobPayload {
    id: String,
    text: String,
    chat: String,
    project: String,
    runtime: String,
    model: String,
    provider: String,
    auto_allow: Option<bool>,
    mode: String,
    files: Vec<JobFilePayload>,
}

#[derive(Clone, Serialize)]
struct AnswerPayload {
    #[serde(rename = "requestId")]
    request_id: String,
    text: String,
}

pub fn spawn(app: &AppHandle) {
    app.manage(Outbound(Mutex::new(None)));
    app.manage(Wake(Arc::new(Notify::new())));
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let wake = app.state::<Wake>().0.clone();
        loop {
            // No license, or the person turned the line off: do not dial the site.
            match teamups_channel_auth() {
                Ok(Some((url, license))) => {
                    if let Err(err) = connect(&app, &url, &license).await {
                        if err != "stopped" {
                            eprintln!("[channel] {err}");
                        }
                        note(&format!("line down: {err}"));
                        set_connected(&app, false);
                        tokio::select! {
                            _ = wake.notified() => {}
                            _ = tokio::time::sleep(Duration::from_secs(5)) => {}
                        }
                    }
                }
                _ => {
                    set_connected(&app, false);
                    wake.notified().await;
                }
            }
        }
    });
}

/// Tell the site this computer's internet-share switch changed, without
/// replaying conversations. If the line is down, the next hello carries it.
pub fn refresh_share(app: &AppHandle) {
    let frame = agent_doctor_core::teamups_channel_presence();
    if let Some(outbound) = app.try_state::<Outbound>() {
        let guard = outbound.0.lock().expect("channel");
        if let Some(tx) = guard.as_ref() {
            if tx.send(frame).is_ok() {
                return;
            }
        }
    }
    poke(app);
}

/// Login, logout, or the on/off switch changed. Wakes the loop without opening a socket.
pub fn poke(app: &AppHandle) {
    if let Some(wake) = app.try_state::<Wake>() {
        wake.0.notify_one();
    }
}

fn set_connected(app: &AppHandle, connected: bool) {
    CONNECTED.store(connected, Ordering::SeqCst);
    let _ = app.emit("teamups-channel-status", connected);
}

async fn send_within<S>(write: &mut S, frame: Message) -> Result<bool, String>
where
    S: Sink<Message> + Unpin,
    <S as Sink<Message>>::Error: std::fmt::Display,
{
    match tokio::time::timeout(WRITE_LIMIT, write.send(frame)).await {
        Ok(Ok(())) => Ok(true),
        Ok(Err(err)) => Err(err.to_string()),
        Err(_) => Ok(false),
    }
}

async fn connect(app: &AppHandle, url: &str, license: &str) -> Result<(), String> {
    let mut request = url.into_client_request().map_err(|err| err.to_string())?;
    let header = format!("Bearer {license}");
    request.headers_mut().insert(
        "Authorization",
        HeaderValue::from_str(&header).map_err(|err| err.to_string())?,
    );
    let connected = tokio::time::timeout(Duration::from_secs(10), connect_async(request))
        .await
        .map_err(|_| "连接超时".to_string())?
        .map_err(|err| err.to_string())?;
    let (socket, _) = connected;
    let (mut write, mut read) = socket.split();
    if !send_within(&mut write, Message::Text(teamups_channel_hello().into())).await? {
        return Err("write stalled".to_string());
    }
    // 上次关同步开关时线没连上，清除云端副本的请求攒到现在补发。
    if teamups_transcript_clear_pending().unwrap_or(false)
        && send_within(
            &mut write,
            Message::Text(teamups_channel_transcript_clear_frame().into()),
        )
        .await
        .unwrap_or(false)
    {
        let _ = set_teamups_transcript_clear_pending(false);
        note("transcript clear flushed after connect");
    }
    let (tx, mut rx) = mpsc::unbounded_channel();
    if let Some(outbound) = app.try_state::<Outbound>() {
        *outbound.0.lock().expect("channel") = Some(tx);
    }
    set_connected(app, true);
    note("line up");
    let wake = app.state::<Wake>().0.clone();
    let mut open = true;
    let mut heard = Instant::now();
    let mut beat = tokio::time::interval(BEAT_EVERY);
    beat.tick().await;
    while open {
        tokio::select! {
            _ = beat.tick() => {
                if heard.elapsed() > SILENT_LIMIT {
                    note("line silent, reconnecting");
                    open = false;
                    continue;
                }
                if !send_within(&mut write, Message::Ping(Vec::new().into()))
                    .await
                    .unwrap_or(false)
                {
                    note("line write stalled, reconnecting");
                    open = false;
                }
            }
            outgoing = rx.recv() => {
                let Some(frame) = outgoing else {
                    open = false;
                    continue;
                };
                if !send_within(&mut write, Message::Text(frame.into()))
                    .await
                    .unwrap_or(false)
                {
                    note("line write stalled, reconnecting");
                    open = false;
                }
            }
            _ = wake.notified() => {
                // A login poke can arrive while the socket is already up.
                // Close only when the line should actually stop.
                if !matches!(teamups_channel_auth(), Ok(Some(_))) {
                    open = false;
                }
            }
            incoming = read.next() => {
                if matches!(incoming, Some(Ok(_))) {
                    heard = Instant::now();
                }
                match incoming {
                    Some(Ok(Message::Text(text))) => {
                        if let Some(job) = parse_teamups_channel_job(&text) {
                            let files = write_phone_files(&job.id, &job.files);
                            note(&format!(
                                "job {} in chat={} files={} text={}",
                                job.id,
                                if job.chat.is_empty() { "-" } else { job.chat.as_str() },
                                files.len(),
                                clip(&job.text)
                            ));
                            if !send_within(
                                &mut write,
                                Message::Text(teamups_channel_heard(&job.id).into()),
                            )
                            .await
                            .unwrap_or(false)
                            {
                                note("line write stalled, reconnecting");
                                open = false;
                            }
                            let advanced = job.mode == "advanced";
                            if advanced && !teamups_channel_node_enabled().unwrap_or(false) {
                                let reply = teamups_channel_reply(
                                    &job.id,
                                    "这台电脑还没有作为节点。",
                                    false,
                                    true,
                                    &job.chat,
                                );
                                let _ = send_within(&mut write, Message::Text(reply.into())).await;
                            } else {
                                let relax = teamups_channel_node_relax_enabled().unwrap_or(false);
                                let auto_allow = if advanced && !relax {
                                    Some(false)
                                } else {
                                    job.auto_allow
                                };
                                let _ = app.emit(
                                    "teamups-channel-job",
                                    JobPayload {
                                        id: job.id,
                                        text: job.text,
                                        chat: job.chat,
                                        project: job.project,
                                        runtime: job.runtime,
                                        model: job.model,
                                        provider: job.provider,
                                        auto_allow,
                                        mode: job.mode,
                                        files,
                                    },
                                );
                            }
                        } else if parse_channel_choices(&text) {
                            // The site wants to fill the phone's picker.
                            let _ = app.emit("teamups-channel-choices", ());
                        } else if let Some((chat, on)) = parse_channel_auto_allow(&text) {
                            note(&format!(
                                "auto-allow chat={chat} {}",
                                match on {
                                    Some(true) => "on",
                                    Some(false) => "off",
                                    None => "follow-computer",
                                }
                            ));
                            let _ = app.emit(
                                "teamups-channel-auto-allow",
                                serde_json::json!({ "chat": chat, "on": on }),
                            );
                        } else if let Some(answer) = parse_channel_answer(&text) {
                            let _ = app.emit("teamups-channel-answer", answer);
                        } else if let Some(id) = parse_channel_stop(&text) {
                            note(&format!("stop {id}"));
                            let _ = app.emit("teamups-channel-stop", serde_json::json!({ "id": id }));
                        } else if let Some(conversation) = parse_teamups_channel_sync(&text) {
                            let chat = conversation
                                .get("chat")
                                .and_then(|item| item.as_str())
                                .unwrap_or("-");
                            let rows = conversation
                                .get("rows")
                                .and_then(|item| item.as_array())
                                .map(|rows| rows.len())
                                .unwrap_or(0);
                            note(&format!("sync {chat} rows={rows}"));
                            let _ = app.emit("teamups-channel-sync", conversation);
                        }
                    }
                    Some(Ok(Message::Ping(data))) => {
                        if !send_within(&mut write, Message::Pong(data))
                            .await
                            .unwrap_or(false)
                        {
                            note("line write stalled, reconnecting");
                            open = false;
                        }
                    }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => open = false,
                    _ => {}
                }
            }
        }
    }
    if let Some(outbound) = app.try_state::<Outbound>() {
        *outbound.0.lock().expect("channel") = None;
    }
    set_connected(app, false);
    Err("stopped".to_string())
}

/// Save phone uploads beside the settings database and return paths the chat can read.
fn write_phone_files(job_id: &str, files: &[TeamupsChannelFile]) -> Vec<JobFilePayload> {
    if files.is_empty() {
        return Vec::new();
    }
    let Some(root) = settings_db_path().and_then(|path| path.parent().map(PathBuf::from)) else {
        return Vec::new();
    };
    let dir = root.join("phone-inbox").join(safe_job_id(job_id));
    if std::fs::create_dir_all(&dir).is_err() {
        return Vec::new();
    }
    let mut saved = Vec::new();
    for (index, file) in files.iter().enumerate() {
        let Ok(bytes) = STANDARD.decode(file.data.trim()) else {
            continue;
        };
        if bytes.is_empty() || bytes.len() > 1_200_000 {
            continue;
        }
        let name = safe_upload_name(&file.name, index);
        let path = dir.join(&name);
        if std::fs::write(&path, &bytes).is_err() {
            continue;
        }
        saved.push(JobFilePayload {
            name,
            path: path.to_string_lossy().into_owned(),
            kind: if file.kind == "image" {
                "image"
            } else {
                "file"
            }
            .to_string(),
        });
    }
    saved
}

fn safe_job_id(id: &str) -> String {
    let cleaned: String = id
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '-')
        .take(80)
        .collect();
    if cleaned.is_empty() {
        "job".to_string()
    } else {
        cleaned
    }
}

fn safe_upload_name(raw: &str, index: usize) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or(raw).trim();
    let mut name = String::new();
    for ch in base.chars().take(80) {
        if ch.is_alphanumeric() || ch == '.' || ch == '-' || ch == '_' {
            name.push(ch);
        }
    }
    let name = name.trim_matches('.').to_string();
    if name.is_empty() {
        format!("file-{index}")
    } else if index == 0 {
        name
    } else {
        format!("{index}-{name}")
    }
}

#[tauri::command]
pub async fn teamups_channel_pref_command() -> Result<ChannelPref, String> {
    tauri::async_runtime::spawn_blocking(|| {
        Ok(ChannelPref {
            enabled: teamups_channel_enabled().map_err(|err| err.to_string())?,
            signed_in: teamups_channel_signed_in().map_err(|err| err.to_string())?,
            client_id: teamups_channel_client_id().unwrap_or_default(),
            computer_name: teamups_channel_computer_name(),
            transcript_enabled: teamups_transcript_sync_enabled().map_err(|err| err.to_string())?,
            node_enabled: teamups_channel_node_enabled().map_err(|err| err.to_string())?,
            node_relax: teamups_channel_node_relax_enabled().map_err(|err| err.to_string())?,
        })
    })
    .await
    .map_err(|err| err.to_string())?
}

#[tauri::command]
pub async fn teamups_channel_set_enabled_command(
    app: AppHandle,
    enabled: bool,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        set_teamups_channel_enabled(enabled).map_err(|err| err.to_string())
    })
    .await
    .map_err(|err| err.to_string())??;
    poke(&app);
    Ok(())
}

#[tauri::command]
pub async fn teamups_channel_set_node_enabled_command(
    app: AppHandle,
    enabled: bool,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        set_teamups_channel_node_enabled(enabled).map_err(|err| err.to_string())
    })
    .await
    .map_err(|err| err.to_string())??;
    refresh_share(&app);
    Ok(())
}

#[tauri::command]
pub async fn teamups_channel_set_node_relax_command(enabled: bool) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        set_teamups_channel_node_relax_enabled(enabled).map_err(|err| err.to_string())
    })
    .await
    .map_err(|err| err.to_string())?
}

/// The transcript sync switch. Turning it off also asks the site to wipe this
/// account's archived desktop chats: right away when the line is up, otherwise
/// on the next connect (the pending flag in settings survives restarts).
#[tauri::command]
pub async fn teamups_channel_set_transcript_enabled_command(
    app: AppHandle,
    enabled: bool,
) -> Result<(), String> {
    let task_app = app.clone();
    tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
        set_teamups_transcript_sync_enabled(enabled).map_err(|err| err.to_string())?;
        if enabled {
            set_teamups_transcript_clear_pending(false).map_err(|err| err.to_string())?;
            return Ok(());
        }
        // 关掉就要清云端副本。此刻线不在线决定立即清还是攒到下次连接补清。
        set_teamups_transcript_clear_pending(true).map_err(|err| err.to_string())?;
        if send_transcript_frame(&task_app, teamups_channel_transcript_clear_frame()).is_ok() {
            set_teamups_transcript_clear_pending(false).ok();
        }
        Ok(())
    })
    .await
    .map_err(|err| err.to_string())??;
    poke(&app);
    Ok(())
}

/// Push one incremental transcript chunk. Errors when the line is down so the
/// caller keeps the chunk queued and retries after the next turn.
#[tauri::command]
pub fn teamups_channel_transcript_command(
    app: AppHandle,
    chat: String,
    title: String,
    updated_at: u64,
    rows: serde_json::Value,
) -> Result<(), String> {
    if !teamups_transcript_sync_enabled().map_err(|err| err.to_string())? {
        return Ok(());
    }
    if !rows.is_array() {
        return Err("rows 必须是数组。".to_string());
    }
    let frame = teamups_channel_transcript_frame(&chat, &title, updated_at, &rows);
    send_transcript_frame(&app, frame).map(|_| ())
}

/// Fire-and-forget send over the live line. `Err` means the line is down.
fn send_transcript_frame(app: &AppHandle, frame: String) -> Result<(), String> {
    let outbound = app
        .try_state::<Outbound>()
        .ok_or_else(|| "这条线还没启动。".to_string())?;
    let guard = outbound.0.lock().expect("channel");
    let tx = guard
        .as_ref()
        .ok_or_else(|| "飞书这条线还没连上。".to_string())?;
    tx.send(frame).map_err(|_| "没送出去。".to_string())
}

/// The chat window pushes its per-conversation archive cursors; the next
/// hello carries them, so the site replays only the conversations that moved.
#[tauri::command]
pub async fn teamups_channel_since_command(since: serde_json::Value) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        set_teamups_channel_since(since).map_err(|err| err.to_string())
    })
    .await
    .map_err(|err| err.to_string())?
}

#[tauri::command]
pub fn teamups_channel_connected_command() -> bool {
    CONNECTED.load(Ordering::SeqCst)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn teamups_channel_reply_command(
    app: AppHandle,
    id: String,
    text: String,
    ok: bool,
    done: Option<bool>,
    trace: Option<serde_json::Value>,
    chat: Option<String>,
    images: Option<serde_json::Value>,
) -> Result<(), String> {
    let done = done.unwrap_or(true);
    note(&format!(
        "job {id} reply ok={ok} done={done} text={}",
        clip(&text)
    ));
    let mut frame_value: serde_json::Value = serde_json::from_str(&teamups_channel_reply(
        &id,
        &text,
        ok,
        done,
        chat.as_deref().unwrap_or(""),
    ))
    .map_err(|err| err.to_string())?;
    if let Some(trace) = trace {
        let keep = match &trace {
            serde_json::Value::Object(map) => !map.is_empty(),
            serde_json::Value::Null => false,
            _ => false,
        };
        if keep {
            frame_value["trace"] = trace;
        }
    }
    // Pictures the answer wants on the phone. Oversized ones are dropped here,
    // before they ever reach the line.
    let images = clean_reply_images(images.as_ref());
    if !images.is_empty() {
        note(&format!(
            "job {id} reply carries {} picture(s)",
            images.len()
        ));
        frame_value["images"] = serde_json::json!(images);
    }
    let frame = frame_value.to_string();
    let outbound = app
        .try_state::<Outbound>()
        .ok_or_else(|| "飞书这条线还没连上。".to_string())?;
    let guard = outbound.0.lock().expect("channel");
    let tx = guard.as_ref().ok_or_else(|| {
        note(&format!("job {id} reply dropped: line down"));
        "飞书这条线还没连上。".to_string()
    })?;
    tx.send(frame).map_err(|_| "回复没送回官网。".to_string())
}

/// Read a picture off this computer so an answer can carry it to the phone.
#[tauri::command]
pub async fn teamups_channel_image_command(
    path: String,
    cwd: Option<String>,
) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || read_reply_image_in(&path, cwd.as_deref()))
        .await
        .map_err(|err| err.to_string())?
}

/// The phone's conversation list. Each item is one chat on this computer.
#[tauri::command]
pub fn teamups_channel_chats_command(
    app: AppHandle,
    chats: serde_json::Value,
) -> Result<(), String> {
    let (list, projects) = if let Some(items) = chats.as_array() {
        (items.clone(), serde_json::Value::Array(Vec::new()))
    } else {
        (
            chats
                .get("chats")
                .and_then(|value| value.as_array())
                .cloned()
                .unwrap_or_default(),
            chats
                .get("projects")
                .cloned()
                .unwrap_or_else(|| serde_json::Value::Array(Vec::new())),
        )
    };
    // 手机据此区分「电脑没开同步」和「电脑太旧」：开关状态跟着快照走，
    // 开关切换时会重发快照，手机上的提示能即时跟上。
    let transcript = teamups_transcript_sync_enabled().unwrap_or(false);
    let frame =
        json!({ "type": "chats", "chats": list, "projects": projects, "transcript": transcript })
            .to_string();
    let Some(outbound) = app.try_state::<Outbound>() else {
        return Ok(());
    };
    let guard = outbound.0.lock().expect("channel");
    let Some(tx) = guard.as_ref() else {
        return Ok(());
    };
    let _ = tx.send(frame);
    Ok(())
}

/// Steps the chat window takes for one Feishu message, for `channel.log`.
#[tauri::command]
pub fn teamups_channel_note_command(id: String, step: String) {
    note(&format!("job {} {}", clip(&id), clip(&step)));
}

#[tauri::command]
pub fn teamups_channel_ask_command(
    app: AppHandle,
    id: String,
    request_id: String,
    text: String,
    wait: Option<bool>,
    questions: Option<serde_json::Value>,
    chat: Option<String>,
) -> Result<(), String> {
    let mut frame_value = json!({
        "type": "ask",
        "id": id,
        "requestId": request_id,
        "text": text,
        "wait": wait.unwrap_or(true),
        "questions": questions,
    });
    if let Some(chat) = chat
        .as_deref()
        .map(str::trim)
        .filter(|chat| !chat.is_empty())
    {
        frame_value["chat"] = json!(chat);
    }
    let frame = frame_value.to_string();
    let outbound = app
        .try_state::<Outbound>()
        .ok_or_else(|| "飞书这条线还没连上。".to_string())?;
    let guard = outbound.0.lock().expect("channel");
    let tx = guard
        .as_ref()
        .ok_or_else(|| "飞书这条线还没连上。".to_string())?;
    tx.send(frame).map_err(|_| "确认没送到飞书。".to_string())
}

/// What this computer can run, so the phone's picker shows real options.
/// `agents` and `models` are already shaped by the chat window; this only
/// wraps them in the frame the site understands and puts it on the line.
#[tauri::command]
pub fn teamups_channel_inventory_command(
    app: AppHandle,
    agents: serde_json::Value,
    models: serde_json::Value,
    current: serde_json::Value,
) -> Result<(), String> {
    let frame = json!({
        "type": "inventory",
        "agents": agents,
        "models": models,
        "current": current,
    })
    .to_string();
    let outbound = app
        .try_state::<Outbound>()
        .ok_or_else(|| "这条线还没连上。".to_string())?;
    let guard = outbound.0.lock().expect("channel");
    let tx = guard
        .as_ref()
        .ok_or_else(|| "这条线还没连上。".to_string())?;
    if tx.send(frame).is_err() {
        return Err("清单没送出去。".to_string());
    }
    note("sent agent list to the site");
    Ok(())
}

fn parse_channel_answer(frame: &str) -> Option<AnswerPayload> {
    let value: serde_json::Value = serde_json::from_str(frame).ok()?;
    if value.get("type").and_then(|item| item.as_str()) != Some("answer") {
        return None;
    }
    let request_id = value
        .get("requestId")
        .and_then(|item| item.as_str())?
        .trim();
    let text = value.get("text").and_then(|item| item.as_str())?.trim();
    if request_id.is_empty() || text.is_empty() {
        return None;
    }
    Some(AnswerPayload {
        request_id: request_id.to_string(),
        text: text.to_string(),
    })
}
