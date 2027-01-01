use futures_util::StreamExt;
use serde_json::Value;
use tokio_tungstenite::tungstenite::Message;

use super::READY_WAIT;

pub fn matches_our_job(value: &Value, job_id: &str, expected_chat: &str) -> bool {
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

pub fn latest_trace_step(trace: Option<&Value>) -> Option<String> {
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

pub async fn wait_ready<S>(read: &mut S) -> Result<(), String>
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

pub fn text_json(frame: &Message) -> Option<Value> {
    let Message::Text(text) = frame else {
        return None;
    };
    serde_json::from_str(text).ok()
}

pub fn plain_pool_error(text: &str) -> String {
    if text.contains("没有可用节点") {
        return "现在没有在线的节点。先在那台电脑上打开「作为节点」。".to_string();
    }
    if text.contains("不是节点") || text.contains("未挂载") || text.contains("还没有作为节点")
    {
        return "这台电脑现在不是节点。换一台已打开「作为节点」的电脑。".to_string();
    }
    text.to_string()
}
