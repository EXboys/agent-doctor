//! Stamp `client_run_id` and `turn_id` onto prompt-session events at the desktop
//! emission boundary without changing `PromptSessionEvent` in the prompt crate.

use agent_doctor_prompt::PromptSessionEvent;
use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Emitter};

/// Resolve the active turn id for a new prompt session turn.
pub fn resolve_turn_id(turn_id: Option<String>) -> String {
    turn_id
        .map(|id| id.trim().to_string())
        .filter(|id| !id.is_empty())
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string())
}

pub fn event_session_id(event: &PromptSessionEvent) -> Option<&str> {
    Some(match event {
        PromptSessionEvent::Started { session_id, .. }
        | PromptSessionEvent::Status { session_id, .. }
        | PromptSessionEvent::Delta { session_id, .. }
        | PromptSessionEvent::Thinking { session_id, .. }
        | PromptSessionEvent::StdoutLine { session_id, .. }
        | PromptSessionEvent::StderrLine { session_id, .. }
        | PromptSessionEvent::TurnError { session_id, .. }
        | PromptSessionEvent::PermissionRequest { session_id, .. }
        | PromptSessionEvent::PermissionResolved { session_id, .. }
        | PromptSessionEvent::Plan { session_id, .. }
        | PromptSessionEvent::Tool { session_id, .. }
        | PromptSessionEvent::Usage { session_id, .. }
        | PromptSessionEvent::Completed { session_id, .. }
        | PromptSessionEvent::ProviderSwitched { session_id, .. }
        | PromptSessionEvent::WorkingMemory { session_id, .. } => session_id.as_str(),
    })
}

/// Event plus session- and turn-scoped routing fields for frontend listeners.
pub struct TurnStamped<'a> {
    event: &'a PromptSessionEvent,
    client_run_id: &'a str,
    turn_id: &'a str,
}

impl<'a> TurnStamped<'a> {
    pub fn new(event: &'a PromptSessionEvent, client_run_id: &'a str, turn_id: &'a str) -> Self {
        Self {
            event,
            client_run_id,
            turn_id,
        }
    }
}

impl Serialize for TurnStamped<'_> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let mut value = serde_json::to_value(self.event).map_err(serde::ser::Error::custom)?;
        if let Value::Object(ref mut map) = value {
            map.insert(
                "client_run_id".into(),
                Value::String(self.client_run_id.to_string()),
            );
            map.insert("turn_id".into(), Value::String(self.turn_id.to_string()));
        }
        value.serialize(serializer)
    }
}

pub fn prompt_session_finished_payload(
    client_run_id: &str,
    turn_id: &str,
    status: &impl Serialize,
    runtime_thread_id: Option<&str>,
) -> serde_json::Value {
    serde_json::json!({
        "client_run_id": client_run_id,
        "turn_id": turn_id,
        "status": status,
        "runtime_thread_id": runtime_thread_id,
    })
}

pub fn emit_prompt_session_event(
    app: &AppHandle,
    target: &str,
    event: &PromptSessionEvent,
    client_run_id: &str,
    turn_id: &str,
) {
    let stamped = TurnStamped::new(event, client_run_id, turn_id);
    let _ = app.emit_to(target, "prompt-session-event", &stamped);
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_doctor_prompt::PromptSessionStatus;
    use serde_json::json;

    fn to_json(stamped: TurnStamped<'_>) -> Value {
        serde_json::to_value(stamped).expect("serialize")
    }

    #[test]
    fn started_stamps_without_duplicate_client_run_id() {
        let event = PromptSessionEvent::Started {
            session_id: "ps-1".into(),
            runtime: "claude-code".into(),
            cwd: "/tmp".into(),
            command: "claude".into(),
            client_run_id: "inner-should-lose".into(),
        };
        let value = to_json(TurnStamped::new(&event, "chat-1", "turn-a"));
        assert_eq!(value["type"], json!("started"));
        assert_eq!(value["session_id"], json!("ps-1"));
        assert_eq!(value["client_run_id"], json!("chat-1"));
        assert_eq!(value["turn_id"], json!("turn-a"));
        let keys: Vec<_> = value
            .as_object()
            .unwrap()
            .keys()
            .filter(|k| k.as_str() == "client_run_id")
            .collect();
        assert_eq!(keys.len(), 1);
    }

    #[test]
    fn delta_and_completed_carry_turn_stamp() {
        let delta = PromptSessionEvent::Delta {
            session_id: "ps-1".into(),
            text: "hi".into(),
        };
        let delta_json = to_json(TurnStamped::new(&delta, "chat-1", "turn-b"));
        assert_eq!(delta_json["type"], json!("delta"));
        assert_eq!(delta_json["client_run_id"], json!("chat-1"));
        assert_eq!(delta_json["turn_id"], json!("turn-b"));

        let completed = PromptSessionEvent::Completed {
            session_id: "ps-1".into(),
            status: PromptSessionStatus::Succeeded,
            exit_code: Some(0),
            summary: "ok".into(),
            timeout: None,
        };
        let done_json = to_json(TurnStamped::new(&completed, "chat-1", "turn-b"));
        assert_eq!(done_json["type"], json!("completed"));
        assert_eq!(done_json["client_run_id"], json!("chat-1"));
        assert_eq!(done_json["turn_id"], json!("turn-b"));
    }

    #[test]
    fn resolve_turn_id_generates_when_blank() {
        let explicit = resolve_turn_id(Some("  turn-x ".into()));
        assert_eq!(explicit, "turn-x");

        let blank = resolve_turn_id(Some("   ".into()));
        assert!(!blank.is_empty());
        assert_ne!(blank, "   ");

        let generated = resolve_turn_id(None);
        assert!(!generated.is_empty());
        uuid::Uuid::parse_str(&generated).expect("uuid");
    }

    #[test]
    fn prompt_session_finished_includes_turn_id() {
        let payload = prompt_session_finished_payload(
            "chat-1",
            "turn-z",
            &PromptSessionStatus::Succeeded,
            Some("thread-1"),
        );
        assert_eq!(payload["client_run_id"], json!("chat-1"));
        assert_eq!(payload["turn_id"], json!("turn-z"));
        assert_eq!(payload["runtime_thread_id"], json!("thread-1"));
    }

    #[test]
    fn task_run_begin_run_sets_and_overwrites_turn_id() {
        use crate::task_runs::{TaskRun, TaskRunRegistry, TaskRunStart, TaskSource};

        let reg = TaskRunRegistry::default();
        let first = reg.begin_run(
            TaskRunStart {
                id: "chat-turn".into(),
                owner: "ask".into(),
                runtime: "doctor".into(),
                cwd: String::new(),
                workspace_name: None,
                source: TaskSource::Chat,
                turn_id: Some("turn-1".into()),
            },
            10,
        );
        assert_eq!(first.runs[0].turn_id.as_deref(), Some("turn-1"));

        let second = reg.begin_run(
            TaskRunStart {
                id: "chat-turn".into(),
                owner: "ask".into(),
                runtime: "doctor".into(),
                cwd: String::new(),
                workspace_name: None,
                source: TaskSource::Chat,
                turn_id: Some("turn-2".into()),
            },
            20,
        );
        assert_eq!(second.runs[0].turn_id.as_deref(), Some("turn-2"));

        let run = reg.snapshot().runs[0].clone();
        let json = serde_json::to_string(&run).unwrap();
        assert!(json.contains("turn-2"));
        let restored: TaskRun = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.turn_id.as_deref(), Some("turn-2"));

        let legacy = r#"{"id":"old","backend_session_id":null,"owner":"ask","kind":"chat","runtime":"doctor","cwd":"","workspace_name":null,"source":"chat","status":"running","phase":"","detail":"","plan":[],"steps":[],"artifacts":[],"pending":[],"summary":"","started_at_ms":1,"updated_at_ms":1,"finished_at_ms":null}"#;
        let decoded: TaskRun = serde_json::from_str(legacy).unwrap();
        assert_eq!(decoded.turn_id, None);
    }

    #[test]
    fn pool_dispatch_style_started_matches_stamp_shape() {
        let session_id = "pool-abc";
        let client_run_id = "chat-pool";
        let turn_id = resolve_turn_id(None);
        let event = PromptSessionEvent::Started {
            session_id: session_id.into(),
            runtime: "node-pool".into(),
            cwd: String::new(),
            command: "node-pool".into(),
            client_run_id: client_run_id.into(),
        };
        let value = to_json(TurnStamped::new(&event, client_run_id, &turn_id));
        assert_eq!(value["type"], json!("started"));
        assert_eq!(value["turn_id"], json!(turn_id));
        assert_eq!(value["client_run_id"], json!(client_run_id));
    }
}
