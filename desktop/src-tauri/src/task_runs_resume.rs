//! Pick up runs that kept going in the execution host while the UI was away.

use super::*;

/// What the execution host knows about one turn left active by the last UI.
pub struct HostTurn {
    pub client_run_id: String,
    pub turn_id: String,
    pub runtime: String,
    pub started_at_ms: u64,
    /// Final status when the turn ended while the UI was closed.
    pub finished: Option<TaskStatus>,
    pub events: Vec<(PromptSessionEvent, u64)>,
    pub updated_at_ms: u64,
}

/// Looks up `(client_run_id, turn_id)`; `None` means the host lost the turn.
pub type HostLookup<'a> = &'a dyn Fn(&str, &str) -> Option<HostTurn>;

impl TaskRunRegistry {
    /// Like `with_store`, but runs the host still knows are rebuilt from its
    /// event log instead of being marked interrupted. `orphans` are live host
    /// turns this store may never have saved.
    pub fn with_store_resuming(
        store: Arc<dyn TaskRunStore>,
        lookup: HostLookup<'_>,
        orphans: Vec<HostTurn>,
    ) -> Self {
        let mut kept = Vec::new();
        for run in store.load_recent(MAX_FINISHED_RUNS) {
            if !run.status.is_active() {
                continue;
            }
            let Some(turn) = run.turn_id.as_deref().and_then(|t| lookup(&run.id, t)) else {
                continue;
            };
            kept.push((run, turn));
        }
        store.mark_interrupted_on_boot(now_ms());
        let registry = Self {
            inner: Mutex::new(RegistryInner::default()),
            persistence: Mutex::new(()),
            store,
        };
        for (run, turn) in kept {
            registry.rebuild(run, turn);
        }
        for turn in orphans {
            let known = registry
                .inner
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .runs
                .contains_key(&turn.client_run_id);
            if known {
                continue;
            }
            let start = TaskRunStart {
                id: turn.client_run_id.clone(),
                owner: "ask".into(),
                runtime: turn.runtime.clone(),
                cwd: String::new(),
                workspace_name: None,
                source: TaskSource::Unknown,
                turn_id: Some(turn.turn_id.clone()),
            };
            let snap = registry.begin_run(start, turn.started_at_ms);
            if let Some(run) = snap.runs.into_iter().find(|r| r.id == turn.client_run_id) {
                registry.rebuild(run, turn);
            }
        }
        registry.restore_recent();
        registry
    }

    fn rebuild(&self, mut run: TaskRun, turn: HostTurn) {
        run.status = TaskStatus::Running;
        run.phase = "requesting".into();
        run.pending.clear();
        run.finished_at_ms = None;
        if !turn.events.is_empty() {
            // Usage adds up per event, so count it again from zero.
            run.usage = None;
            run.usage_context_events = 0;
        }
        let id = run.id.clone();
        {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(backend) = run.backend_session_id.clone() {
                guard.by_backend.insert(backend, id.clone());
            }
            guard.runs.insert(id.clone(), run.clone());
            guard.version = guard.version.saturating_add(1);
        }
        self.persist(&run, false);
        for (event, at) in &turn.events {
            self.apply_event(Some(&id), event, *at);
        }
        if let Some(status) = turn.finished {
            self.finish_run(&id, status, None, turn.updated_at_ms);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct MemStore(Mutex<Vec<TaskRun>>);

    impl TaskRunStore for MemStore {
        fn record_finished(&self, run: &TaskRun) {
            self.upsert(run);
        }
        fn upsert(&self, run: &TaskRun) {
            let mut rows = self.0.lock().unwrap();
            rows.retain(|r| r.id != run.id);
            rows.push(run.clone());
        }
        fn load_recent(&self, _limit: usize) -> Vec<TaskRun> {
            self.0.lock().unwrap().clone()
        }
        fn mark_interrupted_on_boot(&self, _now: u64) -> usize {
            let mut rows = self.0.lock().unwrap();
            for run in rows.iter_mut().filter(|r| r.status.is_active()) {
                run.status = TaskStatus::Interrupted;
            }
            0
        }
    }

    fn begin(reg: &TaskRunRegistry, id: &str) {
        reg.begin_run(
            TaskRunStart {
                id: id.into(),
                owner: "ask".into(),
                runtime: "acp".into(),
                cwd: "/tmp".into(),
                workspace_name: Some("demo".into()),
                source: TaskSource::Chat,
                turn_id: Some("t1".into()),
            },
            10,
        );
    }

    fn ask(id: &str) -> PromptSessionEvent {
        PromptSessionEvent::PermissionRequest {
            session_id: "ps-1".into(),
            request_id: id.into(),
            tool_name: "Bash".into(),
            detail: "ls".into(),
            input_json: String::new(),
            input_mode: "choice".into(),
            suggestions_json: None,
        }
    }

    fn turn(id: &str, finished: Option<TaskStatus>) -> HostTurn {
        HostTurn {
            client_run_id: id.into(),
            turn_id: "t1".into(),
            runtime: "acp".into(),
            started_at_ms: 10,
            finished,
            events: vec![
                (
                    PromptSessionEvent::Started {
                        session_id: "ps-1".into(),
                        runtime: "acp".into(),
                        cwd: "/tmp".into(),
                        command: String::new(),
                        client_run_id: id.into(),
                    },
                    11,
                ),
                (ask("r1"), 12),
                (
                    PromptSessionEvent::PermissionResolved {
                        session_id: "ps-1".into(),
                        request_id: "r1".into(),
                        allowed: true,
                    },
                    13,
                ),
                (ask("r2"), 14),
            ],
            updated_at_ms: 20,
        }
    }

    #[test]
    fn host_turns_survive_a_restart_and_lost_ones_are_interrupted() {
        let store = Arc::new(MemStore::default());
        let before = TaskRunRegistry::with_store(store.clone());
        for id in ["live", "done", "lost"] {
            begin(&before, id);
        }
        let lookup = |id: &str, _: &str| match id {
            "live" => Some(turn(id, None)),
            "done" => Some(turn(id, Some(TaskStatus::Succeeded))),
            _ => None,
        };
        let after =
            TaskRunRegistry::with_store_resuming(store.clone(), &lookup, vec![turn("new", None)]);
        let snap = after.snapshot();
        let get = |id: &str| snap.runs.iter().find(|r| r.id == id).unwrap().clone();
        let live = get("live");
        assert_eq!(live.status, TaskStatus::WaitingApproval);
        assert_eq!(live.workspace_name.as_deref(), Some("demo"));
        assert_eq!(live.pending.len(), 1);
        assert_eq!(live.pending[0].request_id, "r2");
        assert_eq!(get("done").status, TaskStatus::Succeeded);
        assert_eq!(get("lost").status, TaskStatus::Interrupted);
        assert_eq!(get("new").status, TaskStatus::WaitingApproval);

        // Answering after the restart finds the run by its backend session.
        let resolved = PromptSessionEvent::PermissionResolved {
            session_id: "ps-1".into(),
            request_id: "r2".into(),
            allowed: true,
        };
        assert!(after.apply_event(None, &resolved, 30).is_some());
        let saved = store.load_recent(10);
        assert!(saved.iter().any(|r| r.status == TaskStatus::Running));
    }
}
