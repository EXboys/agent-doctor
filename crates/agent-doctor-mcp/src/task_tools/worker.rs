//! Launch and run detached task workers.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{anyhow, bail, Context, Result};
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};

use super::store::{
    clip, load_payload, now_ms, open_existing, open_writable, task_db_path, write_payload,
    DEFAULT_RUNTIME, SUMMARY_CHARS, TASK_DB_ENV,
};

pub const TASK_CLI_ENV: &str = "AGENT_DOCTOR_TASK_CLI";

/// Same default as `agent-doctor ask`.
pub(super) const TASK_TIMEOUT_SEC: u64 = 600;

/// Starts execution of a recorded task. Production detaches a CLI worker.
pub trait TaskLauncher: Send + Sync {
    fn launch(&self, task_id: &str, db: &Path) -> Result<()>;
}

pub(super) struct DetachedCliLauncher;

impl TaskLauncher for DetachedCliLauncher {
    fn launch(&self, task_id: &str, db: &Path) -> Result<()> {
        let cli = worker_cli()?;
        // raw-spawn-ok: detached background worker; stdio is null, no console needed
        let mut command = Command::new(&cli);
        command
            .args(["mcp", "task-worker", "--task-id", task_id])
            .env(TASK_DB_ENV, db)
            .env(TASK_CLI_ENV, &cli)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
            command.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
        }
        let mut child = command
            .spawn()
            .with_context(|| format!("spawn {}", cli.display()))?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }
}

pub(super) fn worker_cli() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os(TASK_CLI_ENV).filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(path));
    }
    if let Ok(exe) = std::env::current_exe() {
        let stem = exe
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if matches!(
            stem.as_str(),
            "agent-doctor" | "agent-doctor-cli" | "agent-doctor-mcp"
        ) {
            return Ok(exe);
        }
    }
    agent_doctor_core::resolve_agent_doctor_binary()
}

/// Job the worker needs: runtime, cwd and the full prompt.
pub struct TaskJob {
    pub runtime: String,
    pub cwd: String,
    pub prompt: String,
}

/// Load a recorded MCP task's job. `None` when the task or its prompt is gone.
pub fn load_task_job(db: &Path, task_id: &str) -> Result<Option<TaskJob>> {
    let Some(conn) = open_existing(db)? else {
        return Ok(None);
    };
    let Some(run) = load_payload(&conn, task_id)? else {
        return Ok(None);
    };
    let prompt: Option<String> = conn
        .query_row(
            "SELECT prompt FROM mcp_task_jobs WHERE task_id = ?1",
            params![task_id],
            |row| row.get(0),
        )
        .optional()
        .unwrap_or(None);
    let Some(prompt) = prompt else {
        return Ok(None);
    };
    Ok(Some(TaskJob {
        runtime: run
            .get("runtime")
            .and_then(Value::as_str)
            .unwrap_or(DEFAULT_RUNTIME)
            .to_string(),
        cwd: run
            .get("cwd")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        prompt,
    }))
}

/// Write the final status (`succeeded` / `failed` / `cancelled` / `timed_out`).
pub fn finish_task(
    db: &Path,
    task_id: &str,
    status: &str,
    summary: &str,
    detail: &str,
) -> Result<()> {
    let conn = open_writable(db)?;
    let Some(mut run) = load_payload(&conn, task_id)? else {
        bail!("task not found: {task_id}");
    };
    let now = now_ms();
    if let Some(map) = run.as_object_mut() {
        map.insert("status".into(), json!(status));
        map.insert(
            "phase".into(),
            json!(if status == "succeeded" {
                "completed"
            } else {
                status
            }),
        );
        map.insert("summary".into(), json!(clip(summary, SUMMARY_CHARS)));
        map.insert("detail".into(), json!(clip(detail, SUMMARY_CHARS)));
        map.insert("pending".into(), json!([]));
        map.insert("updated_at_ms".into(), json!(now));
        map.insert("finished_at_ms".into(), json!(now));
    }
    write_payload(&conn, &run)?;
    let _ = conn.execute(
        "DELETE FROM mcp_task_jobs WHERE task_id = ?1",
        params![task_id],
    );
    Ok(())
}

pub(super) fn tail_chars(text: &str, max: usize) -> String {
    let text = text.trim();
    let count = text.chars().count();
    text.chars().skip(count.saturating_sub(max)).collect()
}

/// Entry for the hidden `agent-doctor mcp task-worker --task-id <id>` command.
/// Runs the recorded task through `agent-doctor ask <runtime> --json` and
/// stores the outcome. Failures land in the task record.
pub fn run_task_worker(task_id: &str) -> Result<()> {
    let db =
        task_db_path().ok_or_else(|| anyhow!("cannot resolve the Agent Doctor data directory"))?;
    let Some(job) = load_task_job(&db, task_id)? else {
        bail!("task job not found: {task_id}");
    };
    let cli = worker_cli()?;
    // raw-spawn-ok: worker runs headless in its own process group
    let mut command = Command::new(&cli);
    command
        .arg("ask")
        .arg(&job.runtime)
        .arg("--")
        .arg(&job.prompt)
        .args(["--timeout", &TASK_TIMEOUT_SEC.to_string(), "--json"])
        .stdin(Stdio::null());
    if !job.cwd.is_empty() {
        command.arg("--cwd").arg(&job.cwd);
    }
    let output = match command.output() {
        Ok(output) => output,
        Err(err) => {
            finish_task(
                &db,
                task_id,
                "failed",
                "",
                &format!("cannot run {}: {err}", cli.display()),
            )?;
            return Ok(());
        }
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let report = serde_json::from_str::<Value>(stdout.trim()).ok();
    let code = output.status.code();
    let status = match report
        .as_ref()
        .and_then(|r| r.get("status"))
        .and_then(Value::as_str)
    {
        Some("succeeded") => "succeeded",
        Some("failed") => "failed",
        Some("cancelled") => "cancelled",
        Some("timed_out") => "timed_out",
        _ if output.status.success() => "succeeded",
        _ if code == Some(130) => "cancelled",
        _ => "failed",
    };
    let summary = report
        .as_ref()
        .and_then(|r| r.get("summary"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| stdout.trim().to_string());
    let detail = if status == "succeeded" {
        String::new()
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let tail = stderr.trim();
        if tail.is_empty() {
            format!(
                "exit code {}",
                code.map_or("signal".to_string(), |c| c.to_string())
            )
        } else {
            tail_chars(tail, SUMMARY_CHARS)
        }
    };
    finish_task(&db, task_id, status, &summary, &detail)
}
