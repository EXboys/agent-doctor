use super::*;
use agent_doctor_prompt::PlanStepState;

#[derive(Default)]
struct RecordingStore {
    finished: Mutex<Vec<String>>,
}

impl TaskRunStore for RecordingStore {
    fn record_finished(&self, run: &TaskRun) {
        self.finished.lock().unwrap().push(run.id.clone());
    }
}

fn make_step(id: &str, kind: &str, status: &str, path: &str, add: u64, del: u64) -> ToolStep {
    ToolStep {
        id: id.into(),
        kind: kind.into(),
        name: "Edit".into(),
        status: status.into(),
        title: String::new(),
        path: path.into(),
        command: String::new(),
        query: String::new(),
        line_start: None,
        line_end: None,
        additions: add,
        deletions: del,
        added_lines: Vec::new(),
        deleted_lines: Vec::new(),
        output: String::new(),
        exit_code: None,
    }
}

#[test]
fn lifecycle_reduction_tracks_plan_steps_artifacts_approvals_and_version() {
    let store = Arc::new(RecordingStore::default());
    let reg = TaskRunRegistry::with_store(store.clone());

    let s1 = reg.begin_run(
        TaskRunStart {
            id: "chat-1".into(),
            owner: "ask".into(),
            runtime: "claude-code".into(),
            cwd: "/tmp/demo".into(),
            workspace_name: Some("demo".into()),
            source: TaskSource::Chat,
            turn_id: None,
        },
        100,
    );
    assert_eq!(s1.version, 1);
    assert_eq!(s1.runs.len(), 1);
    assert_eq!(s1.runs[0].status, TaskStatus::Running);

    let s2 = reg
        .apply_event(
            Some("chat-1"),
            &PromptSessionEvent::Started {
                session_id: "ps-1".into(),
                runtime: "claude-code".into(),
                cwd: "/tmp/demo".into(),
                command: "claude".into(),
                client_run_id: "chat-1".into(),
            },
            110,
        )
        .unwrap();
    assert_eq!(s2.version, 2);
    assert_eq!(s2.runs[0].backend_session_id.as_deref(), Some("ps-1"));

    // Delta and Thinking must not bump version or emit snapshots.
    assert!(reg
        .apply_event(
            Some("chat-1"),
            &PromptSessionEvent::Delta {
                session_id: "ps-1".into(),
                text: "hi".into(),
            },
            115,
        )
        .is_none());
    assert!(reg
        .apply_event(
            Some("chat-1"),
            &PromptSessionEvent::Thinking {
                session_id: "ps-1".into(),
                text: "hmm".into(),
            },
            116,
        )
        .is_none());
    assert_eq!(reg.snapshot().version, 2);

    // Plan
    let s3 = reg
        .apply_event(
            Some("chat-1"),
            &PromptSessionEvent::Plan {
                session_id: "ps-1".into(),
                items: vec![
                    PlanStep {
                        text: "Inspect".into(),
                        state: PlanStepState::Done,
                    },
                    PlanStep {
                        text: "Patch".into(),
                        state: PlanStepState::Doing,
                    },
                ],
            },
            120,
        )
        .unwrap();
    assert_eq!(s3.version, 3);
    assert_eq!(s3.runs[0].plan.len(), 2);

    // Tool start + done merge into one step and aggregate artifacts.
    let s4 = reg
        .apply_event(
            Some("chat-1"),
            &PromptSessionEvent::Tool {
                session_id: "ps-1".into(),
                step: Box::new(make_step("t1", "edit", "running", "src/a.rs", 0, 0)),
            },
            130,
        )
        .unwrap();
    assert_eq!(s4.version, 4);
    assert_eq!(s4.runs[0].steps.len(), 1);
    assert_eq!(s4.runs[0].steps[0].status, "running");

    let s5 = reg
        .apply_event(
            Some("chat-1"),
            &PromptSessionEvent::Tool {
                session_id: "ps-1".into(),
                step: Box::new(make_step("t1", "", "done", "", 12, 3)),
            },
            140,
        )
        .unwrap();
    assert_eq!(s5.version, 5);
    assert_eq!(s5.runs[0].steps.len(), 1);
    assert_eq!(s5.runs[0].steps[0].status, "done");
    assert_eq!(s5.runs[0].steps[0].path, "src/a.rs");
    assert_eq!(s5.runs[0].artifacts.len(), 1);
    assert_eq!(s5.runs[0].artifacts[0].additions, 12);
    assert_eq!(s5.runs[0].artifacts[0].deletions, 3);

    // PermissionRequest -> WaitingApproval -> PermissionResolved -> Running
    let s6 = reg
        .apply_event(
            Some("chat-1"),
            &PromptSessionEvent::PermissionRequest {
                session_id: "ps-1".into(),
                request_id: "req-1".into(),
                tool_name: "Bash".into(),
                detail: "cargo test".into(),
                input_json: "{}".into(),
                input_mode: "choice".into(),
                suggestions_json: None,
            },
            150,
        )
        .unwrap();
    assert_eq!(s6.version, 6);
    assert_eq!(s6.runs[0].status, TaskStatus::WaitingApproval);
    assert_eq!(s6.runs[0].pending.len(), 1);

    // Resolving via backend session_id alone (no explicit client_run_id) works.
    let s7 = reg
        .apply_event(
            None,
            &PromptSessionEvent::PermissionResolved {
                session_id: "ps-1".into(),
                request_id: "req-1".into(),
                allowed: true,
            },
            160,
        )
        .unwrap();
    assert_eq!(s7.version, 7);
    assert_eq!(s7.runs[0].status, TaskStatus::Running);
    assert!(s7.runs[0].pending.is_empty());

    // Completed
    let s8 = reg
        .apply_event(
            Some("chat-1"),
            &PromptSessionEvent::Completed {
                session_id: "ps-1".into(),
                status: PromptSessionStatus::Succeeded,
                exit_code: Some(0),
                summary: "All tests passed".into(),
                timeout: None,
            },
            170,
        )
        .unwrap();
    assert_eq!(s8.version, 8);
    assert_eq!(s8.runs[0].status, TaskStatus::Succeeded);
    assert_eq!(s8.runs[0].summary, "All tests passed");
    assert_eq!(s8.runs[0].finished_at_ms, Some(170));
    assert_eq!(*store.finished.lock().unwrap(), vec!["chat-1".to_string()]);

    // Idempotent finish_run after Completed returns None.
    assert!(reg
        .finish_run("chat-1", TaskStatus::Failed, None, 180)
        .is_none());
}

#[test]
fn retention_keeps_all_active_and_at_most_twenty_finished() {
    let store = Arc::new(RecordingStore::default());
    let reg = TaskRunRegistry::with_store(store.clone());

    for i in 0..25u64 {
        let id = format!("done-{i:02}");
        reg.begin_run(
            TaskRunStart {
                id: id.clone(),
                owner: "ask".into(),
                runtime: "codex".into(),
                cwd: String::new(),
                workspace_name: None,
                source: TaskSource::Chat,
                turn_id: None,
            },
            1000 + i * 10,
        );
        reg.finish_run(&id, TaskStatus::Succeeded, None, 2000 + i * 10);
    }

    for active_id in ["active-1", "knowledge:wiki:1"] {
        reg.begin_run(
            TaskRunStart {
                id: active_id.into(),
                owner: "ask".into(),
                runtime: "doctor".into(),
                cwd: String::new(),
                workspace_name: None,
                source: TaskSource::Schedule,
                turn_id: None,
            },
            5000,
        );
    }

    let snap = reg.snapshot();
    let active: Vec<&TaskRun> = snap.runs.iter().filter(|r| r.status.is_active()).collect();
    let finished: Vec<&TaskRun> = snap.runs.iter().filter(|r| !r.status.is_active()).collect();
    assert_eq!(active.len(), 2);
    assert_eq!(finished.len(), MAX_FINISHED_RUNS);
    assert_eq!(snap.runs.len(), 22);
    assert!(snap.runs.iter().any(|r| r.id == "done-24"));
    assert!(!snap.runs.iter().any(|r| r.id == "done-00"));
    assert_eq!(
        snap.runs
            .iter()
            .find(|r| r.id == "knowledge:wiki:1")
            .unwrap()
            .kind,
        TaskRunKind::Knowledge
    );
    assert_eq!(store.finished.lock().unwrap().len(), 25);
}

#[test]
fn emits_deduplicated_task_events_in_snapshots() {
    let reg = TaskRunRegistry::default();
    reg.begin_run(
        TaskRunStart {
            id: "chat-ev".into(),
            owner: "ask".into(),
            runtime: "claude-code".into(),
            cwd: "/tmp/demo".into(),
            workspace_name: Some("agent-doctor".into()),
            source: TaskSource::Chat,
            turn_id: None,
        },
        100,
    );
    let snap_wait = reg
        .apply_event(
            Some("chat-ev"),
            &PromptSessionEvent::PermissionRequest {
                session_id: "backend-ev".to_string(),
                request_id: "req-ev".to_string(),
                tool_name: "Bash".to_string(),
                detail: "Run tests".to_string(),
                input_json: "{}".to_string(),
                input_mode: "choice".to_string(),
                suggestions_json: None,
            },
            120,
        )
        .unwrap();
    assert_eq!(snap_wait.events.len(), 1);
    assert_eq!(snap_wait.events[0].id, "waiting_approval:chat-ev:req-ev");

    let snap_done = reg
        .apply_event(
            Some("chat-ev"),
            &PromptSessionEvent::Completed {
                session_id: "backend-ev".to_string(),
                status: PromptSessionStatus::Succeeded,
                exit_code: Some(0),
                summary: "All tests green".to_string(),
                timeout: None,
            },
            180,
        )
        .unwrap();
    assert_eq!(snap_done.events.len(), 2);
    assert_eq!(snap_done.events[0].id, "completed:chat-ev:180");
    assert_eq!(snap_done.events[0].summary, "All tests green");
}

mod usage_tests {
    use super::*;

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

    fn event(
        input: u64,
        output: u64,
        cache_read: u64,
        cache_write: u64,
        model: Option<&str>,
    ) -> PromptSessionEvent {
        PromptSessionEvent::Usage {
            session_id: "ps-usage".into(),
            usage: agent_doctor_prompt::prompt_session::TokenUsage {
                input,
                output,
                cache_read,
                cache_write,
            },
            model: model.map(str::to_string),
            scope: agent_doctor_prompt::prompt_session::UsageScope::TurnTotal,
            context_window: None,
        }
    }

    #[test]
    fn usage_accumulates_tokens_replaces_context_and_defers_persistence() {
        let store = Arc::new(Store::default());
        let reg = TaskRunRegistry::with_store(store.clone());
        start(&reg);
        let initial = reg.snapshot().version;
        let first = reg
            .apply_event(
                Some("chat-usage"),
                &event(100, 20, 600, 100, Some("claude-sonnet")),
                110,
            )
            .unwrap();
        assert_eq!(first.version, initial + 1);
        assert_eq!(
            first.runs[0].usage,
            Some(TaskRunUsage {
                input_tokens: 100,
                output_tokens: 20,
                cache_read_tokens: 600,
                cache_write_tokens: 100,
                context_used: None,
                context_limit: None,
            })
        );
        let second = reg
            .apply_event(Some("chat-usage"), &event(50, 10, 300, 0, None), 120)
            .unwrap();
        let expected = TaskRunUsage {
            input_tokens: 150,
            output_tokens: 30,
            cache_read_tokens: 900,
            cache_write_tokens: 100,
            context_used: None,
            context_limit: None,
        };
        assert_eq!(second.version, initial + 2);
        assert_eq!(second.runs[0].usage.as_ref(), Some(&expected));
        assert!(reg
            .apply_event(Some("chat-usage"), &event(0, 0, 0, 0, None), 130)
            .is_none());
        assert!(reg
            .apply_event(Some("unknown"), &event(1, 1, 0, 0, None), 130)
            .is_none());
        assert_eq!(store.writes.lock().unwrap().len(), 1);

        reg.apply_event(
            Some("chat-usage"),
            &PromptSessionEvent::Plan {
                session_id: "ps-usage".into(),
                items: Vec::new(),
            },
            140,
        )
        .unwrap();
        assert_eq!(
            store.writes.lock().unwrap().last().unwrap().usage.as_ref(),
            Some(&expected)
        );

        reg.apply_event(Some("chat-usage"), &event(10, 0, 0, 0, Some("gemini")), 150)
            .unwrap();
        reg.mark_active_interrupted_for_shutdown();
        let saved = store.writes.lock().unwrap().last().unwrap().clone();
        assert_eq!(saved.status, TaskStatus::Interrupted);
        let saved_usage = saved.usage.unwrap();
        assert_eq!(saved_usage.input_tokens, 160);
        assert_eq!(saved_usage.context_used, None);
        assert_eq!(saved_usage.context_limit, None);
        assert!(reg
            .apply_event(Some("chat-usage"), &event(1, 1, 0, 0, None), 160)
            .is_none());

        let reg = TaskRunRegistry::with_store(store.clone());
        start(&reg);
        reg.apply_event(Some("chat-usage"), &event(0, 12, 0, 0, None), 110)
            .unwrap();
        let usage = reg.snapshot().runs.remove(0).usage.unwrap();
        assert_eq!(usage.output_tokens, 12);
        assert_eq!(usage.context_used, None);
        assert_eq!(usage.context_limit, None);
        reg.finish_run("chat-usage", TaskStatus::Succeeded, None, 120)
            .unwrap();
        assert_eq!(
            store.writes.lock().unwrap().last().unwrap().usage,
            Some(usage)
        );
        assert!(reg
            .apply_event(Some("chat-usage"), &event(1, 1, 0, 0, None), 130)
            .is_none());
        start(&reg);
        assert!(reg.snapshot().runs[0].usage.is_none());
    }

    #[test]
    fn usage_serialization_supports_legacy_runs() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(
            crate::task_runs_store::SqliteTaskRunStore::open(&dir.path().join("task-runs.db"))
                .unwrap(),
        );
        let reg = TaskRunRegistry::with_store(store.clone());
        start(&reg);
        let legacy = serde_json::to_value(&reg.snapshot().runs[0]).unwrap();
        assert!(legacy.get("usage").is_none());
        let decoded: TaskRun = serde_json::from_value(legacy.clone()).unwrap();
        assert_eq!(decoded.usage, None);
        store.upsert(&decoded);
        assert_eq!(store.load_recent(10)[0].usage, None);
        let mut null = legacy;
        null["usage"] = serde_json::Value::Null;
        assert_eq!(serde_json::from_value::<TaskRun>(null).unwrap().usage, None);

        reg.apply_event(
            Some("chat-usage"),
            &event(10, 5, 20, 3, Some("deepseek-chat")),
            110,
        )
        .unwrap();
        let run = reg.snapshot().runs.remove(0);
        let json = serde_json::to_string(&run).unwrap();
        let restored: TaskRun = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.usage, run.usage);
        assert_eq!(restored.usage.unwrap().context_limit, None);
    }
}
