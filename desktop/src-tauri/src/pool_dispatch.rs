//! Bidirectional phone-role socket: send an advanced job to the account node pool
//! and stream progress + final reply back to the Ask window in real time.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use agent_doctor_core::teamups_pool_channel_auth;
use agent_doctor_prompt::{PromptSessionEvent, PromptSessionStatus};
use futures_util::{SinkExt, StreamExt};
use serde::Serialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::oneshot;
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, http::HeaderValue, Message},
};

const CONNECT_WAIT: Duration = Duration::from_secs(10);
const READY_WAIT: Duration = Duration::from_secs(15);
const PING_EVERY: Duration = Duration::from_secs(25);

fn active_runs() -> &'static Mutex<HashMap<String, oneshot::Sender<()>>> {
    static RUNS: OnceLock<Mutex<HashMap<String, oneshot::Sender<()>>>> = OnceLock::new();
    RUNS.get_or_init(|| Mutex::new(HashMap::new()))
}

struct RunGuard {
    key: String,
}

impl Drop for RunGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = active_runs().lock() {
            guard.remove(&self.key);
        }
    }
}

/// Stop an in-flight node-pool turn for this chat, if one is active.
pub fn cancel_pool_run(client_run_id: &str) -> bool {
    let key = client_run_id.trim();
    if key.is_empty() {
        return false;
    }
    let tx = active_runs()
        .lock()
        .ok()
        .and_then(|mut map| map.remove(key));
    if let Some(tx) = tx {
        let _ = tx.send(());
        true
    } else {
        false
    }
}

fn emit(app: &AppHandle, target: &str, event: &PromptSessionEvent) {
    if let Some(registry) = app.try_state::<crate::task_runs::TaskRunRegistry>() {
        if let Some(snap) = registry.apply_event(None, event, crate::task_runs::now_ms()) {
            crate::task_runs::emit_changed(app, &snap);
        }
    }
    let _ = app.emit_to(target, "prompt-session-event", event);
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PoolDispatchResult {
    pub job_id: String,
    pub computer_id: Option<String>,
}

fn fail_turn(
    app: &AppHandle,
    target: &str,
    session_id: &str,
    msg: &str,
) -> Result<PoolDispatchResult, String> {
    emit(
        app,
        target,
        &PromptSessionEvent::TurnError {
            session_id: session_id.to_string(),
            message: msg.to_string(),
            plain: true,
        },
    );
    emit(
        app,
        target,
        &PromptSessionEvent::Completed {
            session_id: session_id.to_string(),
            status: PromptSessionStatus::Failed,
            exit_code: None,
            summary: msg.to_string(),
            timeout: None,
        },
    );
    Err(msg.to_string())
}

fn stable_chat_slug(client_run_id: &str, fallback_session_id: &str) -> String {
    let cleaned: String = client_run_id
        .trim()
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '-' || *ch == '_')
        .take(48)
        .collect();
    if cleaned.is_empty() {
        fallback_session_id.to_string()
    } else {
        format!("pool-{cleaned}")
    }
}

fn build_say_frame(chat_slug: &str, text: &str, computer_id: &str) -> String {
    let mut say = json!({
        "type": "say",
        "chat": chat_slug,
        "text": text.chars().take(4000).collect::<String>(),
        "mode": "advanced",
    });
    let pinned = computer_id.trim();
    if !pinned.is_empty() {
        say["computerId"] = json!(pinned);
    }
    say.to_string()
}

fn frame_computer_id(value: &Value) -> Option<String> {
    for key in ["computerId", "computer_id", "nodeId", "node_id"] {
        if let Some(id) = value
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(id.to_string());
        }
    }
    None
}

pub async fn dispatch_advanced_job(
    app: AppHandle,
    window_label: String,
    client_run_id: String,
    text: &str,
    computer_id: &str,
    fallback_text: Option<&str>,
) -> Result<PoolDispatchResult, String> {
    let prompt = text.trim();
    if prompt.is_empty() {
        return Err("先写要让节点做的事。".to_string());
    }

    let session_id = format!("pool-{}", uuid::Uuid::new_v4());
    let run_key = if client_run_id.trim().is_empty() {
        session_id.clone()
    } else {
        client_run_id.trim().to_string()
    };
    let chat_slug = stable_chat_slug(&run_key, &session_id);
    let expected_chat = format!("phone:{chat_slug}");

    let (cancel_tx, mut cancel_rx) = oneshot::channel::<()>();
    {
        let mut guard = active_runs().lock().expect("pool runs");
        if let Some(prev) = guard.insert(run_key.clone(), cancel_tx) {
            let _ = prev.send(());
        }
    }
    let _guard = RunGuard {
        key: run_key.clone(),
    };

    if let Some(registry) = app.try_state::<crate::task_runs::TaskRunRegistry>() {
        let snap = registry.begin_run(
            crate::task_runs::TaskRunStart {
                id: run_key.clone(),
                owner: window_label.clone(),
                runtime: "node-pool".to_string(),
                cwd: String::new(),
                workspace_name: None,
                source: crate::task_runs::TaskSource::Chat,
            },
            crate::task_runs::now_ms(),
        );
        crate::task_runs::emit_changed(&app, &snap);
        registry.set_prompt_preview(&run_key, prompt);
    }
    emit(
        &app,
        &window_label,
        &PromptSessionEvent::Started {
            session_id: session_id.clone(),
            runtime: "node-pool".to_string(),
            cwd: String::new(),
            command: "node-pool".to_string(),
            client_run_id: run_key,
        },
    );
    emit(
        &app,
        &window_label,
        &PromptSessionEvent::Status {
            session_id: session_id.clone(),
            phase: "requesting".to_string(),
            message: "正在连接节点池…".to_string(),
        },
    );

    let (url, license) = match teamups_pool_channel_auth() {
        Ok(pair) => pair,
        Err(err) => return fail_turn(&app, &window_label, &session_id, &err.to_string()),
    };
    let mut request = match url.into_client_request() {
        Ok(req) => req,
        Err(err) => return fail_turn(&app, &window_label, &session_id, &err.to_string()),
    };
    let header = format!("Bearer {license}");
    let header_value = match HeaderValue::from_str(&header) {
        Ok(val) => val,
        Err(err) => return fail_turn(&app, &window_label, &session_id, &err.to_string()),
    };
    request.headers_mut().insert("Authorization", header_value);

    let connected = match tokio::time::timeout(CONNECT_WAIT, connect_async(request)).await {
        Ok(Ok(pair)) => pair,
        _ => {
            return fail_turn(
                &app,
                &window_label,
                &session_id,
                "连不上节点池，请稍后重试。",
            )
        }
    };
    let (socket, _) = connected;
    let (mut write, mut read) = socket.split();

    if write
        .send(Message::Text(
            json!({ "type": "hello", "role": "phone" })
                .to_string()
                .into(),
        ))
        .await
        .is_err()
    {
        return fail_turn(
            &app,
            &window_label,
            &session_id,
            "节点池没有接上，请稍后重试。",
        );
    }

    if let Err(err) = wait_ready(&mut read).await {
        return fail_turn(&app, &window_label, &session_id, &err);
    }

    let mut pinned_target = computer_id.trim().to_string();
    let fallback_prompt = fallback_text
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(prompt);
    let initial_text = if pinned_target.is_empty() {
        fallback_prompt
    } else {
        prompt
    };
    let say_payload = build_say_frame(&chat_slug, initial_text, &pinned_target);
    if write.send(Message::Text(say_payload.into())).await.is_err() {
        return fail_turn(
            &app,
            &window_label,
            &session_id,
            "任务没有发出去，请稍后重试。",
        );
    }

    emit(
        &app,
        &window_label,
        &PromptSessionEvent::Status {
            session_id: session_id.clone(),
            phase: "thinking".to_string(),
            message: "已派到节点池，等待节点回应…".to_string(),
        },
    );

    let mut job_id = String::new();
    let mut assigned_computer_id: Option<String> = None;
    let mut retried_pool_fallback = false;
    let mut streamed = String::new();
    let mut beat = tokio::time::interval(PING_EVERY);
    beat.tick().await;

    loop {
        tokio::select! {
            _ = &mut cancel_rx => {
                if !job_id.is_empty() {
                    let _ = write
                        .send(Message::Text(
                            json!({ "type": "stop", "id": job_id }).to_string().into(),
                        ))
                        .await;
                }
                emit(
                    &app,
                    &window_label,
                    &PromptSessionEvent::Completed {
                        session_id: session_id.clone(),
                        status: PromptSessionStatus::Cancelled,
                        exit_code: None,
                        summary: String::new(),
                        timeout: None,
                    },
                );
                return Ok(PoolDispatchResult {
                    job_id,
                    computer_id: assigned_computer_id,
                });
            }
            _ = beat.tick() => {
                if write.send(Message::Ping(Vec::new().into())).await.is_err() {
                    return fail_turn(
                        &app,
                        &window_label,
                        &session_id,
                        "和节点池的连接断开了，请稍后重试。",
                    );
                }
            }
            frame = read.next() => {
                let Some(Ok(frame)) = frame else {
                    return fail_turn(
                        &app,
                        &window_label,
                        &session_id,
                        "和节点池的连接断开了，请稍后重试。",
                    );
                };
                if let Message::Ping(data) = frame {
                    let _ = write.send(Message::Pong(data)).await;
                    continue;
                }
                let Some(value) = text_json(&frame) else {
                    continue;
                };
                let kind = value.get("type").and_then(Value::as_str).unwrap_or("");
                match kind {
                    "accepted" => {
                        let chat = value.get("chat").and_then(Value::as_str).unwrap_or("");
                        if job_id.is_empty()
                            && chat == expected_chat
                            && value.get("replay").and_then(Value::as_bool) != Some(true)
                        {
                            if let Some(id) = value.get("id").and_then(Value::as_str) {
                                job_id = id.to_string();
                            }
                            assigned_computer_id = frame_computer_id(&value).or_else(|| {
                                (!pinned_target.is_empty()).then(|| pinned_target.clone())
                            });
                            emit(
                                &app,
                                &window_label,
                                &PromptSessionEvent::Status {
                                    session_id: session_id.clone(),
                                    phase: "thinking".to_string(),
                                    message: "节点已接单，正在执行…".to_string(),
                                },
                            );
                        }
                    }
                    "status" => {
                        let text = value
                            .get("text")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .trim();
                        if text.is_empty() {
                            continue;
                        }
                        if job_id.is_empty() {
                            if text.contains("等着") || text.contains("正在做事") {
                                emit(
                                    &app,
                                    &window_label,
                                    &PromptSessionEvent::Status {
                                        session_id: session_id.clone(),
                                        phase: "thinking".to_string(),
                                        message: text.to_string(),
                                    },
                                );
                            } else if !pinned_target.is_empty() && !retried_pool_fallback {
                                // Sticky node went offline or is unavailable:
                                // automatically fall back to any free node with history context.
                                retried_pool_fallback = true;
                                pinned_target.clear();
                                emit(
                                    &app,
                                    &window_label,
                                    &PromptSessionEvent::Status {
                                        session_id: session_id.clone(),
                                        phase: "thinking".to_string(),
                                        message: "原节点暂不可用，已自动切到其他空闲节点…".to_string(),
                                    },
                                );
                                let retry_payload =
                                    build_say_frame(&chat_slug, fallback_prompt, "");
                                if write
                                    .send(Message::Text(retry_payload.into()))
                                    .await
                                    .is_err()
                                {
                                    return fail_turn(
                                        &app,
                                        &window_label,
                                        &session_id,
                                        "任务没有发出去，请稍后重试。",
                                    );
                                }
                            } else {
                                let msg = plain_pool_error(text);
                                return fail_turn(&app, &window_label, &session_id, &msg);
                            }
                        }
                    }
                    "ask" => {
                        if !matches_our_job(&value, &job_id, &expected_chat) {
                            continue;
                        }
                        let ask_text = value
                            .get("text")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .trim();
                        emit(
                            &app,
                            &window_label,
                            &PromptSessionEvent::Status {
                                session_id: session_id.clone(),
                                phase: "waiting".to_string(),
                                message: "节点正在等待确认…".to_string(),
                            },
                        );
                        if !ask_text.is_empty() {
                            let piece = if streamed.is_empty() {
                                ask_text.to_string()
                            } else {
                                format!("\n\n{ask_text}")
                            };
                            streamed.push_str(&piece);
                            emit(
                                &app,
                                &window_label,
                                &PromptSessionEvent::Delta {
                                    session_id: session_id.clone(),
                                    text: piece,
                                },
                            );
                        }
                    }
                    "reply" => {
                        if !matches_our_job(&value, &job_id, &expected_chat) {
                            continue;
                        }
                        if job_id.is_empty() {
                            if let Some(id) = value.get("id").and_then(Value::as_str) {
                                job_id = id.to_string();
                            }
                        }
                        let trace = value.get("trace");
                        if trace
                            .and_then(|t| t.get("delta"))
                            .and_then(Value::as_bool)
                            .unwrap_or(false)
                        {
                            if trace
                                .and_then(|t| t.get("resetText"))
                                .and_then(Value::as_bool)
                                .unwrap_or(false)
                            {
                                streamed.clear();
                            }
                            if let Some(delta_text) = trace
                                .and_then(|t| t.get("text"))
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                            {
                                streamed.push_str(delta_text);
                                emit(
                                    &app,
                                    &window_label,
                                    &PromptSessionEvent::Delta {
                                        session_id: session_id.clone(),
                                        text: delta_text.to_string(),
                                    },
                                );
                            } else if let Some(step) = latest_trace_step(trace) {
                                emit(
                                    &app,
                                    &window_label,
                                    &PromptSessionEvent::Status {
                                        session_id: session_id.clone(),
                                        phase: "tool".to_string(),
                                        message: step,
                                    },
                                );
                            }
                            continue;
                        }

                        let done = value.get("done").and_then(Value::as_bool).unwrap_or(true);
                        let ok = value.get("ok").and_then(Value::as_bool).unwrap_or(true);
                        let reply_text = value
                            .get("text")
                            .and_then(Value::as_str)
                            .unwrap_or("");

                        if !done {
                            if let Some(step) = latest_trace_step(trace) {
                                emit(
                                    &app,
                                    &window_label,
                                    &PromptSessionEvent::Status {
                                        session_id: session_id.clone(),
                                        phase: "tool".to_string(),
                                        message: step,
                                    },
                                );
                            } else if !reply_text.is_empty() {
                                emit(
                                    &app,
                                    &window_label,
                                    &PromptSessionEvent::Status {
                                        session_id: session_id.clone(),
                                        phase: "thinking".to_string(),
                                        message: reply_text.to_string(),
                                    },
                                );
                            }
                            continue;
                        }

                        // Final reply arrived!
                        if !reply_text.is_empty() {
                            if streamed.is_empty() {
                                emit(
                                    &app,
                                    &window_label,
                                    &PromptSessionEvent::Delta {
                                        session_id: session_id.clone(),
                                        text: reply_text.to_string(),
                                    },
                                );
                            } else if let Some(rest) = reply_text.strip_prefix(&streamed) {
                                if !rest.is_empty() {
                                    emit(
                                        &app,
                                        &window_label,
                                        &PromptSessionEvent::Delta {
                                            session_id: session_id.clone(),
                                            text: rest.to_string(),
                                        },
                                    );
                                }
                            } else if reply_text.trim() != streamed.trim() {
                                emit(
                                    &app,
                                    &window_label,
                                    &PromptSessionEvent::Delta {
                                        session_id: session_id.clone(),
                                        text: format!("\n\n{reply_text}"),
                                    },
                                );
                            }
                        }

                        emit(
                            &app,
                            &window_label,
                            &PromptSessionEvent::Completed {
                                session_id: session_id.clone(),
                                status: if ok {
                                    PromptSessionStatus::Succeeded
                                } else {
                                    PromptSessionStatus::Failed
                                },
                                exit_code: None,
                                summary: reply_text.to_string(),
                                timeout: None,
                            },
                        );
                        return Ok(PoolDispatchResult {
                            job_id,
                            computer_id: assigned_computer_id,
                        });
                    }
                    _ => {}
                }
            }
        }
    }
}

fn matches_our_job(value: &Value, job_id: &str, expected_chat: &str) -> bool {
    // Ignore replayed replies from prior turns before our own `say` is accepted.
    if job_id.is_empty() {
        return false;
    }
    if value.get("replay").and_then(Value::as_bool) == Some(true) {
        return false;
    }
    if let Some(frame_id) = value
        .get("id")
        .or_else(|| value.get("jobId"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return frame_id == job_id;
    }
    let chat = value.get("chat").and_then(Value::as_str).unwrap_or("");
    chat == expected_chat
}

fn latest_trace_step(trace: Option<&Value>) -> Option<String> {
    let steps = trace?.get("steps")?.as_array()?;
    let last = steps.last()?;
    let label = last
        .get("label")
        .or_else(|| last.get("text"))
        .or_else(|| last.get("name"))
        .and_then(Value::as_str)?
        .trim();
    if label.is_empty() {
        None
    } else {
        Some(label.to_string())
    }
}

async fn wait_ready<S>(read: &mut S) -> Result<(), String>
where
    S: StreamExt<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    let deadline = tokio::time::Instant::now() + READY_WAIT;
    loop {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        if left.is_zero() {
            return Err("节点池没有准备好，请稍后重试。".to_string());
        }
        let frame = tokio::time::timeout(left, read.next())
            .await
            .map_err(|_| "节点池没有准备好，请稍后重试。".to_string())?
            .ok_or_else(|| "节点池断开了，请稍后重试。".to_string())?
            .map_err(|_| "节点池断开了，请稍后重试。".to_string())?;
        if let Some(value) = text_json(&frame) {
            if value.get("type").and_then(Value::as_str) == Some("ready") {
                return Ok(());
            }
        }
    }
}

fn text_json(frame: &Message) -> Option<Value> {
    let Message::Text(text) = frame else {
        return None;
    };
    serde_json::from_str(text).ok()
}

fn plain_pool_error(text: &str) -> String {
    if text.contains("没有可用节点") {
        return "现在没有在线的节点。先在那台电脑上打开「作为节点」。".to_string();
    }
    if text.contains("不是节点") || text.contains("未挂载") || text.contains("还没有作为节点")
    {
        return "这台电脑现在不是节点。换一台已打开「作为节点」的电脑。".to_string();
    }
    text.to_string()
}
