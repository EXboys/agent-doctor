//! Carries jobs from the live call to the Ask window, which runs the agent.
//!
//! The Ask window owns chats, queues and permission cards. The call only asks
//! it to start, change, stop or check a job, and gets a short answer back.

use std::collections::HashMap;
use std::sync::mpsc::{self, SyncSender};
use std::sync::Mutex;
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager};

/// A voice model starts making things up when a tool stays silent for long.
const REPLY_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Debug, Clone)]
pub struct TaskReply {
    /// JSON text for the voice model.
    pub output: String,
    pub is_error: bool,
}

impl TaskReply {
    fn failed(status: &str, note: &str) -> Self {
        Self {
            output: serde_json::json!({ "status": status, "note": note }).to_string(),
            is_error: true,
        }
    }
}

static WAITING: Mutex<Option<HashMap<String, SyncSender<TaskReply>>>> = Mutex::new(None);

fn wait_for(id: &str) -> mpsc::Receiver<TaskReply> {
    let (tx, rx) = mpsc::sync_channel(1);
    if let Ok(mut guard) = WAITING.lock() {
        guard
            .get_or_insert_with(HashMap::new)
            .insert(id.to_string(), tx);
    }
    rx
}

fn take_waiting(id: &str) -> Option<SyncSender<TaskReply>> {
    WAITING.lock().ok()?.as_mut()?.remove(id)
}

/// Blocks until the Ask window answers. Call it off the main thread.
pub fn ask_window_with_continuation(
    app: &AppHandle,
    action: &str,
    request: &str,
    continue_current: bool,
) -> TaskReply {
    if app.get_webview_window("ask").is_none() {
        return TaskReply::failed(
            "chat_window_closed",
            "Ask the user to open the chat window on the computer, then try again.",
        );
    }
    let id = uuid::Uuid::new_v4().to_string();
    let rx = wait_for(&id);
    let payload = task_payload(&id, action, request, continue_current);
    // `emit` runs script in the page, which has to happen on the main thread.
    let handle = app.clone();
    let sent = app.run_on_main_thread(move || {
        if let Some(window) = handle.get_webview_window("ask") {
            let _ = window.emit("live-task-request", &payload);
        }
    });
    let reply = sent.ok().and_then(|()| rx.recv_timeout(REPLY_TIMEOUT).ok());
    take_waiting(&id);
    reply.unwrap_or_else(|| {
        TaskReply::failed(
            "no_answer",
            "It is unclear whether this went through. Use check_task before trying again.",
        )
    })
}

fn task_payload(
    id: &str,
    action: &str,
    request: &str,
    continue_current: bool,
) -> serde_json::Value {
    let mut payload = serde_json::json!({ "id": id, "action": action, "request": request });
    if continue_current && action == agent_doctor_live::tasks::TOOL_START {
        payload["continueCurrent"] = serde_json::Value::Bool(true);
    }
    payload
}

/// `false` when nobody waits for this answer any more.
pub fn deliver(id: &str, output: String, is_error: bool) -> bool {
    take_waiting(id).is_some_and(|tx| tx.send(TaskReply { output, is_error }).is_ok())
}

#[cfg(target_os = "macos")]
const SPEECH_RATE: u32 = 24_000;

/// Turn one sentence into 16-bit mono sound with this computer's own voice.
/// It has to go through the call's audio engine, so echo cancellation knows it.
#[cfg(target_os = "macos")]
pub fn synthesize(text: &str) -> Result<(Vec<u8>, u32), String> {
    let chinese = text
        .chars()
        .any(|ch| ('\u{4e00}'..='\u{9fff}').contains(&ch));
    // The system voice may not know Chinese, so name one that does.
    if chinese {
        if let Ok(pcm) = run_say(text, Some("Tingting")) {
            return Ok((pcm, SPEECH_RATE));
        }
    }
    run_say(text, None).map(|pcm| (pcm, SPEECH_RATE))
}

#[cfg(target_os = "macos")]
fn run_say(text: &str, voice: Option<&str>) -> Result<Vec<u8>, String> {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let path = std::env::temp_dir().join(format!("ad-live-{}.wav", uuid::Uuid::new_v4()));
    // raw-spawn-ok: macOS speech, output goes to a file
    let mut command = Command::new("/usr/bin/say");
    if let Some(voice) = voice {
        command.args(["-v", voice]);
    }
    let result = command
        .arg("--file-format=WAVE")
        .arg(format!("--data-format=LEI16@{SPEECH_RATE}"))
        .arg("-o")
        .arg(&path)
        // The sentence goes through stdin, so it can never be read as an option.
        .args(["-f", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .and_then(|mut child| {
            if let Some(mut stdin) = child.stdin.take() {
                stdin.write_all(text.as_bytes())?;
            }
            child.wait()
        });
    let wav = std::fs::read(&path);
    let _ = std::fs::remove_file(&path);
    match result {
        Ok(status) if status.success() => {}
        Ok(status) => return Err(format!("speech ended with {status}")),
        Err(err) => return Err(err.to_string()),
    }
    wav_samples(&wav.map_err(|err| err.to_string())?)
        .filter(|pcm| !pcm.is_empty())
        .ok_or_else(|| "speech has no sound".to_string())
}

#[cfg(not(target_os = "macos"))]
pub fn synthesize(_text: &str) -> Result<(Vec<u8>, u32), String> {
    Err("not available on this system".to_string())
}

/// The `data` chunk of a WAV file. Its place varies, so walk the chunks.
#[cfg(target_os = "macos")]
fn wav_samples(wav: &[u8]) -> Option<Vec<u8>> {
    if wav.get(..4)? != b"RIFF" || wav.get(8..12)? != b"WAVE" {
        return None;
    }
    let mut at = 12;
    loop {
        let size = u32::from_le_bytes(wav.get(at + 4..at + 8)?.try_into().ok()?) as usize;
        let start = at + 8;
        if wav.get(at..at + 4)? == b"data" {
            let end = start.saturating_add(size).min(wav.len());
            return Some(wav[start..end].to_vec());
        }
        at = start.checked_add(size)?.checked_add(size % 2)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_explicit_start_continuation_is_forwarded() {
        assert_eq!(
            task_payload("1", "start_task", "继续", true),
            serde_json::json!({"id":"1","action":"start_task","request":"继续","continueCurrent":true})
        );
        assert_eq!(
            task_payload("1", "start_task", "打开计算器", false),
            serde_json::json!({"id":"1","action":"start_task","request":"打开计算器"})
        );
        assert_eq!(
            task_payload("1", "speak_task", "继续", true),
            serde_json::json!({"id":"1","action":"speak_task","request":"继续"})
        );
    }

    #[test]
    fn an_answer_reaches_its_own_call_once() {
        let rx = wait_for("a");
        let _other = wait_for("b");
        assert!(deliver("a", "{}".into(), false));
        assert!(!rx.recv().unwrap().is_error);
        assert!(!deliver("a", "{}".into(), false), "already answered");
        take_waiting("b");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn wav_sound_is_found_behind_other_chunks() {
        let mut wav = b"RIFF\0\0\0\0WAVE".to_vec();
        wav.extend(b"JUNK\x03\0\0\0abc\0");
        wav.extend(b"data\x04\0\0\0\x01\x02\x03\x04");
        assert_eq!(wav_samples(&wav), Some(vec![1, 2, 3, 4]));
        assert_eq!(wav_samples(b"RIFF"), None);
    }

    /// Uses this Mac's voice. Run by hand.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "needs a system voice"]
    fn this_mac_can_say_it() {
        let (pcm, rate) = synthesize("-做好了，一共三张发票。").unwrap();
        let seconds = pcm.len() as f32 / 2.0 / rate as f32;
        assert!((1.0..10.0).contains(&seconds), "{seconds}");
    }
}
