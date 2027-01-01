use super::*;
use agent_doctor_prompt::prompt_session::{PromptSessionEvent, TokenUsage, UsageScope};

#[derive(Default)]
struct Store {
    writes: Mutex<Vec<TaskRun>>,
}

impl TaskRunStore for Store {
    fn record_finished(&self, run: &TaskRun) {
        self.writes.lock().unwrap().push(run.clone());
    }
    fn upsert(&self, run: &TaskRun) {
        self.writes.lock().unwrap().push(run.clone());
    }
}

fn start(reg: &TaskRunRegistry) {
    reg.begin_run(
        TaskRunStart {
            id: "chat-usage".into(),
            owner: "ask".into(),
            runtime: "codex".into(),
            cwd: "/tmp/demo".into(),
            workspace_name: None,
            source: TaskSource::Chat,
            turn_id: None,
        },
        100,
    );
}

fn turn_total_event(
    input: u64,
    output: u64,
    cache_read: u64,
    cache_write: u64,
) -> PromptSessionEvent {
    PromptSessionEvent::Usage {
        session_id: "ps-usage".into(),
        usage: TokenUsage {
            input,
            output,
            cache_read,
            cache_write,
        },
        model: Some("claude-sonnet".into()),
        scope: UsageScope::TurnTotal,
        context_window: None,
    }
}

fn context_event(input: u64, cache_read: u64, context_window: Option<u64>) -> PromptSessionEvent {
    PromptSessionEvent::Usage {
        session_id: "ps-usage".into(),
        usage: TokenUsage {
            input,
            output: 0,
            cache_read,
            cache_write: 0,
        },
        model: Some("claude-sonnet".into()),
        scope: UsageScope::Context,
        context_window,
    }
}

#[test]
fn context_scope_updates_meter_fields_turn_total_replaces_billing() {
    let reg = TaskRunRegistry::with_store(Arc::new(Store::default()));
    start(&reg);
    reg.apply_event(Some("chat-usage"), &context_event(50, 10, None), 110)
        .unwrap();
    reg.apply_event(Some("chat-usage"), &turn_total_event(500, 40, 200, 5), 120)
        .unwrap();
    let usage = reg.snapshot().runs[0].usage.clone().unwrap();
    assert_eq!(usage.context_used, Some(60));
    assert_eq!(usage.input_tokens, 500);
    assert_eq!(usage.output_tokens, 40);
}

#[test]
fn legacy_usage_json_defaults_to_turn_total() {
    let legacy = r#"{"type":"usage","session_id":"s","usage":{"input":3,"output":1}}"#;
    let event: PromptSessionEvent = serde_json::from_str(legacy).unwrap();
    assert!(matches!(
        event,
        PromptSessionEvent::Usage {
            scope: UsageScope::TurnTotal,
            ..
        }
    ));
}

#[test]
fn reported_context_window_sets_limit_without_model_table() {
    let reg = TaskRunRegistry::with_store(Arc::new(Store::default()));
    start(&reg);
    reg.apply_event(
        Some("chat-usage"),
        &context_event(10, 0, Some(272_000)),
        100,
    )
    .unwrap();
    let snapshot = reg.snapshot();
    let usage = snapshot.runs[0].usage.as_ref().unwrap();
    assert_eq!(usage.context_limit, Some(272_000));
    assert_eq!(usage.context_used, Some(10));
}
