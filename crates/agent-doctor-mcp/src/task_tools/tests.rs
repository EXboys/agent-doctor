use std::path::Path;
#[cfg(unix)]
use std::path::PathBuf;

use anyhow::{bail, Result};
use rusqlite::{params, Connection};
use serde_json::{json, Value};

use super::*;

use std::sync::Mutex;

#[cfg(unix)]
static ENV_LOCK: Mutex<()> = Mutex::new(());

#[derive(Default)]
struct RecordingLauncher {
    launched: Mutex<Vec<String>>,
    fail: bool,
}

impl TaskLauncher for RecordingLauncher {
    fn launch(&self, task_id: &str, _db: &Path) -> Result<()> {
        if self.fail {
            bail!("no worker");
        }
        self.launched.lock().unwrap().push(task_id.to_string());
        Ok(())
    }
}

fn desktop_schema(db: &Path) {
    let conn = Connection::open(db).unwrap();
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS task_runs (
            id TEXT PRIMARY KEY,
            status TEXT NOT NULL,
            updated_at_ms INTEGER NOT NULL,
            payload_json TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_task_runs_updated
            ON task_runs (updated_at_ms DESC);",
    )
    .unwrap();
}

fn start(db: &Path, args: Value, launcher: &RecordingLauncher) -> Value {
    call_task_tool_with("task_start", &args, db, launcher).unwrap()
}

#[test]
fn tool_definitions_have_clear_schemas() {
    let tools = task_tool_definitions();
    let names: Vec<_> = tools.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["task_list", "task_start", "task_get"]);
    assert_eq!(tools[1].input_schema["required"], json!(["prompt"]));
    assert_eq!(tools[2].input_schema["required"], json!(["id"]));
    assert!(tools[1].input_schema["properties"]["idempotency_key"].is_object());
}

#[test]
fn both_servers_list_task_tools() {
    let browser = crate::session::SharedBrowser::new(crate::session::LazyBrowser::new(0, true));
    let request = crate::mcp::McpRequest {
        id: Some(json!(1)),
        method: "tools/list".into(),
        params: None,
    };
    let listed = match crate::mcp::handle_request(&request, &browser).unwrap() {
        crate::mcp::HandleResult::Respond(r) => r.result.unwrap(),
        _ => panic!("no response"),
    };
    let browser_tools = listed["tools"].as_array().unwrap().clone();
    let computer_listed = match crate::task_tools::dispatch_computer(
        &request,
        crate::tools::computer::handle,
        crate::tools::computer::tool_definitions,
    )
    .unwrap()
    {
        crate::mcp::HandleResult::Respond(r) => r.result.unwrap(),
        _ => panic!("no response"),
    };
    let computer: Vec<crate::mcp::ToolDefinition> =
        serde_json::from_value(computer_listed["tools"].clone()).unwrap();
    for name in ["task_list", "task_start", "task_get"] {
        assert!(
            browser_tools.iter().any(|t| t["name"] == name),
            "browser {name}"
        );
        assert!(computer.iter().any(|t| t.name == name), "computer {name}");
    }
}

#[test]
fn missing_db_lists_empty_and_get_is_not_found() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("task-runs.db");
    let launcher = RecordingLauncher::default();
    let listed = call_task_tool_with("task_list", &json!({}), &db, &launcher).unwrap();
    assert_eq!(listed, json!({ "tasks": [] }));
    assert!(!db.exists(), "listing must not create the database");
    let err = call_task_tool_with("task_get", &json!({ "id": "nope" }), &db, &launcher)
        .unwrap_err()
        .to_string();
    assert!(err.contains("task not found"), "{err}");
}

#[test]
fn start_returns_running_then_worker_result_is_visible() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("data").join("task-runs.db");
    let launcher = RecordingLauncher::default();
    let cwd = dir.path().to_string_lossy().to_string();
    let started = start(
        &db,
        json!({ "prompt": "  summarize   the repo ", "cwd": cwd }),
        &launcher,
    );
    assert_eq!(started["status"], "running");
    assert_eq!(started["deduplicated"], false);
    let id = started["task_id"].as_str().unwrap().to_string();
    assert!(id.starts_with("mcp-"));
    assert_eq!(launcher.launched.lock().unwrap().as_slice(), [id.as_str()]);

    let got = call_task_tool_with("task_get", &json!({ "id": id }), &db, &launcher).unwrap();
    assert_eq!(got["status"], "running");
    assert_eq!(got["active"], true);
    assert_eq!(got["prompt_preview"], "summarize the repo");
    assert_eq!(got["runtime"], "doctor");

    let job = load_task_job(&db, &id).unwrap().unwrap();
    assert_eq!(job.prompt, "summarize   the repo");
    assert_eq!(job.runtime, "doctor");

    finish_task(&db, &id, "succeeded", "all good", "").unwrap();
    let got = call_task_tool_with("task_get", &json!({ "id": id }), &db, &launcher).unwrap();
    assert_eq!(got["status"], "succeeded");
    assert_eq!(got["summary"], "all good");
    assert_eq!(got["error"], Value::Null);
    assert_eq!(got["active"], false);
    assert!(load_task_job(&db, &id).unwrap().is_none());

    let listed = call_task_tool_with(
        "task_list",
        &json!({ "status": "succeeded" }),
        &db,
        &launcher,
    )
    .unwrap();
    assert_eq!(listed["tasks"][0]["id"], id.as_str());
    assert_eq!(listed["tasks"][0]["steps_count"], 0);
    assert_eq!(listed["tasks"][0]["artifacts_count"], 0);
    let none =
        call_task_tool_with("task_list", &json!({ "status": "failed" }), &db, &launcher).unwrap();
    assert_eq!(none["tasks"], json!([]));
}

#[test]
fn failed_task_reports_error() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("task-runs.db");
    let launcher = RecordingLauncher::default();
    let cwd = dir.path().to_string_lossy().to_string();
    let started = start(
        &db,
        json!({ "prompt": "x", "cwd": cwd, "runtime": "codex" }),
        &launcher,
    );
    let id = started["task_id"].as_str().unwrap().to_string();
    finish_task(&db, &id, "failed", "", "boom").unwrap();
    let got = call_task_tool_with("task_get", &json!({ "id": id }), &db, &launcher).unwrap();
    assert_eq!(got["status"], "failed");
    assert_eq!(got["error"], "boom");
    assert_eq!(got["runtime"], "codex");
}

#[test]
fn idempotency_key_does_not_start_twice() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("task-runs.db");
    let launcher = RecordingLauncher::default();
    let cwd = dir.path().to_string_lossy().to_string();
    let args = json!({ "prompt": "do it", "cwd": cwd, "idempotency_key": "k-1" });
    let first = start(&db, args.clone(), &launcher);
    finish_task(
        &db,
        first["task_id"].as_str().unwrap(),
        "succeeded",
        "ok",
        "",
    )
    .unwrap();
    let second = start(&db, args, &launcher);
    assert_eq!(second["deduplicated"], true);
    assert_eq!(second["task_id"], first["task_id"]);
    assert_eq!(second["status"], "succeeded");
    assert_eq!(launcher.launched.lock().unwrap().len(), 1);
}

#[test]
fn launch_failure_marks_task_failed() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("task-runs.db");
    let launcher = RecordingLauncher {
        fail: true,
        ..Default::default()
    };
    let cwd = dir.path().to_string_lossy().to_string();
    let err = call_task_tool_with(
        "task_start",
        &json!({ "prompt": "x", "cwd": cwd }),
        &db,
        &launcher,
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("failed to start task worker"), "{err}");
    let listed = call_task_tool_with("task_list", &json!({}), &db, &launcher).unwrap();
    assert_eq!(listed["tasks"][0]["status"], "failed");
}

#[test]
fn payload_matches_desktop_task_run_shape() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("task-runs.db");
    desktop_schema(&db);
    let launcher = RecordingLauncher::default();
    let cwd = dir.path().to_string_lossy().to_string();
    let started = start(&db, json!({ "prompt": "hello", "cwd": cwd }), &launcher);
    let id = started["task_id"].as_str().unwrap().to_string();
    let conn = Connection::open(&db).unwrap();
    let (status, payload): (String, String) = conn
        .query_row(
            "SELECT status, payload_json FROM task_runs WHERE id = ?1",
            params![id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(status, "running");
    let value: Value = serde_json::from_str(&payload).unwrap();
    let mut keys: Vec<_> = value.as_object().unwrap().keys().cloned().collect();
    keys.sort();
    let mut expected = vec![
        "id",
        "backend_session_id",
        "owner",
        "kind",
        "runtime",
        "cwd",
        "workspace_name",
        "source",
        "status",
        "phase",
        "detail",
        "plan",
        "steps",
        "artifacts",
        "pending",
        "summary",
        "prompt_preview",
        "started_at_ms",
        "updated_at_ms",
        "finished_at_ms",
    ];
    expected.sort();
    assert_eq!(keys, expected);
    assert_eq!(value["kind"], "chat");
    assert_eq!(value["source"], "unknown");
    let listed =
        call_task_tool_with("task_list", &json!({ "limit": 500 }), &db, &launcher).unwrap();
    assert_eq!(listed["tasks"].as_array().unwrap().len(), 1);
}

#[cfg(unix)]
fn write_exec(path: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, body).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// Fake `agent-doctor`: `mcp task-worker` re-enters this test binary as the
/// worker helper; `ask` prints a JSON report. No model or user data.
#[cfg(unix)]
fn fake_cli(dir: &Path) -> PathBuf {
    let fake = dir.join("fake-cli");
    let exe = std::env::current_exe().unwrap();
    write_exec(
        &fake,
        &format!(
            "#!/bin/sh\ncase \"$1\" in\n  mcp)\n    AGENT_DOCTOR_TEST_WORKER_ID=\"$4\" exec \"{exe}\" --exact task_tools::tests::worker_helper --nocapture >/dev/null 2>&1;;\n  ask)\n    if [ \"$3\" = \"--\" ]; then shift; fi\n    if [ \"$FAKE_ASK_FAIL\" = 1 ]; then echo 'model unavailable' >&2; exit 1; fi\n    printf '{{\"status\":\"succeeded\",\"summary\":\"done: %s\"}}\\n' \"$3\";;\n  *) exit 2;;\nesac\n",
            exe = exe.display()
        ),
    );
    fake
}

/// Not a real test: subprocess entry that acts as `agent-doctor mcp task-worker`.
#[test]
fn worker_helper() {
    let Ok(id) = std::env::var("AGENT_DOCTOR_TEST_WORKER_ID") else {
        return;
    };
    run_task_worker(&id).unwrap();
}

#[cfg(unix)]
fn wait_final(db: &Path, id: &str) -> Value {
    let launcher = RecordingLauncher::default();
    for _ in 0..150 {
        let got = call_task_tool_with("task_get", &json!({ "id": id }), db, &launcher).unwrap();
        if got["status"] != "running" {
            return got;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("task {id} still running");
}

#[cfg(unix)]
#[test]
fn detached_worker_writes_succeeded_and_failed() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let fake = fake_cli(dir.path());
    let cwd = dir.path().to_string_lossy().to_string();
    std::env::set_var(TASK_CLI_ENV, &fake);

    let db = dir.path().join("ok").join("task-runs.db");
    let started = call_task_tool_with(
        "task_start",
        &json!({ "prompt": "hello worker", "cwd": cwd }),
        &db,
        &DetachedCliLauncher,
    )
    .unwrap();
    assert_eq!(started["status"], "running");
    let id = started["task_id"].as_str().unwrap().to_string();
    let got = wait_final(&db, &id);
    assert_eq!(got["status"], "succeeded");
    assert_eq!(got["summary"], "done: hello worker");

    let db = dir.path().join("fail").join("task-runs.db");
    std::env::set_var("FAKE_ASK_FAIL", "1");
    let started = call_task_tool_with(
        "task_start",
        &json!({ "prompt": "will fail", "cwd": cwd }),
        &db,
        &DetachedCliLauncher,
    )
    .unwrap();
    let id = started["task_id"].as_str().unwrap().to_string();
    let got = wait_final(&db, &id);
    std::env::remove_var("FAKE_ASK_FAIL");
    std::env::remove_var(TASK_CLI_ENV);
    assert_eq!(got["status"], "failed");
    assert!(got["error"]
        .as_str()
        .unwrap_or("")
        .contains("model unavailable"));
}
