//! Keep a finished Claude, Codex, DeepSeek, or WorkBuddy process for that
//! conversation, the way Paseo keeps one runtime per agent.
//!
//! Opening one of those chats starts its process before the first sentence.
//! Off unless the host calls [`enable_warm_sessions`]. A parked process is only
//! reused for the same conversation, launched the same way. It stays while it
//! still owes background work. Once it is quiet, it stays one hour and is then
//! released; the saved session is resumed on the next sentence. Quit closes
//! every process. Changing the app's key closes only processes that were
//! started with that key. Signing out of one assistant closes only that
//! assistant. Qoder and the other per-turn agents are not parked: each of
//! their tasks keeps its own process.
//! Stopped, timed-out, and failed turns are never parked. A process that has
//! already exited is collected.

use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};

use super::control::PromptSessionControl;
use super::util::{force_stop_child, join_reader, push_capped, read_lossy_lines};

/// Quiet time after which a process with nothing owed is released.
/// Paseo uses the same hour, then resumes the saved session on the next prompt.
const IDLE_LIMIT: Duration = Duration::from_secs(60 * 60);
const REAP_EVERY: Duration = Duration::from_secs(30);
/// Time to leave on its own after stdin closes before it is stopped.
const EXIT_GRACE: Duration = Duration::from_secs(2);

static ENABLED: AtomicBool = AtomicBool::new(false);
static POOL: Mutex<Vec<WarmProcess>> = Mutex::new(Vec::new());
static STANDBY: Mutex<Vec<StandbyProcess>> = Mutex::new(Vec::new());
static REAPER: OnceLock<()> = OnceLock::new();
thread_local! {
    static STANDBY_KEY: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Reader threads for one child's stdout and stderr. They live as long as the
/// child, across every turn it serves.
pub(crate) struct LivePipes {
    queue: Arc<Mutex<Vec<(bool, String)>>>,
    stdout_acc: Arc<Mutex<String>>,
    stderr_acc: Arc<Mutex<String>>,
    handles: Vec<thread::JoinHandle<()>>,
    /// How much of `queue` a parked work probe has already seen.
    scanned: Arc<AtomicUsize>,
}

impl LivePipes {
    pub(crate) fn attach(child: &mut Child) -> Result<Self> {
        let queue = Arc::new(Mutex::new(Vec::<(bool, String)>::new()));
        let stdout_acc = Arc::new(Mutex::new(String::new()));
        let stderr_acc = Arc::new(Mutex::new(String::new()));
        let stdout = child.stdout.take().context("missing stdout pipe")?;
        let stderr = child.stderr.take().context("missing stderr pipe")?;
        let handles = vec![
            spawn_reader(stdout, true, Arc::clone(&queue), Arc::clone(&stdout_acc)),
            spawn_reader(stderr, false, Arc::clone(&queue), Arc::clone(&stderr_acc)),
        ];
        Ok(Self {
            queue,
            stdout_acc,
            stderr_acc,
            handles,
            scanned: Arc::new(AtomicUsize::new(0)),
        })
    }

    /// Lines read since the last call, in arrival order. `true` = stdout.
    pub(crate) fn drain(&self) -> Vec<(bool, String)> {
        let mut guard = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        guard.drain(..).collect()
    }

    /// Everything this turn printed (capped), then start the next turn empty.
    pub(crate) fn take_output(&self) -> (String, String) {
        let take = |acc: &Arc<Mutex<String>>| {
            acc.lock()
                .map(|mut guard| std::mem::take(&mut *guard))
                .unwrap_or_default()
        };
        (take(&self.stdout_acc), take(&self.stderr_acc))
    }

    pub(crate) fn join(&mut self, budget: Duration) {
        for handle in self.handles.drain(..) {
            join_reader(handle, budget);
        }
    }

    /// `true` once the stdout reader reached EOF. On Windows an outer `cmd` /
    /// `node` wrapper can briefly outlive the inner `codex.exe` that closed
    /// stdout; a dead stdout pipe can never serve another JSON-RPC turn.
    pub(crate) fn stdout_closed(&self) -> bool {
        self.handles
            .first()
            .is_some_and(|handle| handle.is_finished())
    }

    /// Drop what the previous turn left behind before a new turn reads.
    fn reset(&self) {
        self.scanned.store(0, Ordering::Relaxed);
        let _ = self.drain();
        let _ = self.take_output();
    }

    /// The work probe starts from lines that arrive after the turn that parked.
    fn mark_scanned(&self) {
        let len = self
            .queue
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .len();
        self.scanned.store(len, Ordering::Relaxed);
    }

    /// Stdout lines the work probe has not seen yet. Leaves them in the queue
    /// so the next turn can still read them.
    fn scan_new_stdout(&self) -> Vec<String> {
        let guard = self.queue.lock().unwrap_or_else(|err| err.into_inner());
        let start = self.scanned.load(Ordering::Relaxed).min(guard.len());
        let lines = guard
            .iter()
            .skip(start)
            .filter(|(is_stdout, _)| *is_stdout)
            .map(|(_, line)| line.clone())
            .collect();
        self.scanned.store(guard.len(), Ordering::Relaxed);
        lines
    }
}

fn spawn_reader<R: std::io::Read + Send + 'static>(
    pipe: R,
    is_stdout: bool,
    queue: Arc<Mutex<Vec<(bool, String)>>>,
    acc: Arc<Mutex<String>>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        read_lossy_lines(pipe, |line| {
            // Capturing is best-effort: a failure here must not take the
            // reader thread down, or the turn loses its output and its EOF.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                push_capped(&acc, &line);
            }));
            if let Ok(mut guard) = queue.lock() {
                guard.push((is_stdout, line));
            }
        });
    })
}

/// `true` while background work is still owed after one new stdout line.
type WorkProbe = Box<dyn FnMut(&str) -> bool + Send>;

pub(crate) struct WarmProcess {
    pub(crate) child: Child,
    pub(crate) stdin: ChildStdin,
    pub(crate) pipes: LivePipes,
    runtime: &'static str,
    thread_id: String,
    fingerprint: u64,
    parked_at: Instant,
    /// Started with the app's key, not the assistant's own login.
    bound_to_app_provider: bool,
    /// Background work still owes a completion. Idle release waits.
    holds_work: bool,
    work_probe: Option<WorkProbe>,
}

/// What to remember when a turn parks its process.
#[derive(Default)]
pub(crate) struct ParkPolicy {
    pub bound_to_app_provider: bool,
    pub work_probe: Option<WorkProbe>,
}

/// A process opened when the chat was shown, before any sentence was sent.
struct StandbyProcess {
    child: Child,
    stdin: ChildStdin,
    pipes: LivePipes,
    runtime: &'static str,
    key: String,
    fingerprint: u64,
    parked_at: Instant,
    bound_to_app_provider: bool,
}

/// Bind the open chat for this thread. Dropping the guard clears it.
pub(crate) struct StandbyScope;

impl StandbyScope {
    pub(crate) fn enter(key: impl Into<String>) -> Self {
        let key = key.into();
        STANDBY_KEY.with(|slot| {
            *slot.borrow_mut() = if key.trim().is_empty() {
                None
            } else {
                Some(key)
            };
        });
        Self
    }
}

impl Drop for StandbyScope {
    fn drop(&mut self) {
        STANDBY_KEY.with(|slot| *slot.borrow_mut() = None);
    }
}

/// Keeps the open chat id on this thread so a send can find the process
/// that was started when the chat was shown.
pub struct StandbyChat {
    _scope: StandbyScope,
}

pub fn enter_standby_chat(chat_id: &str) -> StandbyChat {
    StandbyChat {
        _scope: StandbyScope::enter(chat_id),
    }
}

pub(crate) fn standby_key() -> Option<String> {
    STANDBY_KEY.with(|slot| slot.borrow().clone())
}

/// Close unused processes for chats that are no longer on screen.
pub(crate) fn focus_standby() {
    let Some(key) = standby_key() else {
        return;
    };
    retire_standbys(|process| process.key != key);
}

/// This chat already has a matching process waiting for the first sentence.
pub(crate) fn standby_matches(runtime: &str, fingerprint: u64) -> bool {
    let Some(key) = standby_key() else {
        return false;
    };
    let mut pool = STANDBY.lock().unwrap_or_else(|err| err.into_inner());
    pool.iter_mut().any(|process| {
        process.runtime == runtime
            && process.key == key
            && process.fingerprint == fingerprint
            && matches!(process.child.try_wait(), Ok(None))
            && !process.pipes.stdout_closed()
    })
}

/// The open chat already has a live process for this conversation.
pub(crate) fn has_live_thread(runtime: &str, thread_id: &str) -> bool {
    if !enabled() || thread_id.is_empty() {
        return false;
    }
    let mut pool = POOL.lock().unwrap_or_else(|err| err.into_inner());
    pool.iter_mut()
        .find(|process| process.runtime == runtime && process.thread_id == thread_id)
        .is_some_and(|process| {
            matches!(process.child.try_wait(), Ok(None)) && !process.pipes.stdout_closed()
        })
}

/// Let finished processes stay up for the conversation's next message.
pub fn enable_warm_sessions() {
    ENABLED.store(true, Ordering::SeqCst);
    REAPER.get_or_init(|| {
        let _ = thread::Builder::new()
            .name("ad-warm-reaper".into())
            .spawn(|| loop {
                thread::sleep(REAP_EVERY);
                let expired = {
                    let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
                    let mut keep = Vec::new();
                    let mut old = Vec::new();
                    for mut process in pool.drain(..) {
                        refresh_owed_work(&mut process);
                        if daemon_expired(&mut process) {
                            old.push(process);
                        } else {
                            keep.push(process);
                        }
                    }
                    *pool = keep;
                    old
                };
                for process in expired {
                    retire(process.child, process.stdin, process.pipes);
                }
                reap_standbys();
            });
    });
}

/// A dead process is always collected. A live one is released after an hour
/// only when it no longer owes background work.
fn daemon_expired(process: &mut WarmProcess) -> bool {
    if process.pipes.stdout_closed() || !matches!(process.child.try_wait(), Ok(None)) {
        return true;
    }
    release_for_idle(process.holds_work, process.parked_at.elapsed())
}

fn refresh_owed_work(process: &mut WarmProcess) {
    if !process.holds_work {
        return;
    }
    let Some(probe) = process.work_probe.as_mut() else {
        return;
    };
    let mut still = true;
    for line in process.pipes.scan_new_stdout() {
        still = probe(&line);
    }
    if !still {
        process.holds_work = false;
        process.work_probe = None;
        process.parked_at = Instant::now();
    }
}

/// `true` once the quiet hour has passed and nothing is owed.
fn release_for_idle(holds_work: bool, parked_for: Duration) -> bool {
    !holds_work && parked_for >= IDLE_LIMIT
}

/// Close every parked process but keep parking on.
pub fn retire_warm_sessions() {
    let all = {
        let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *pool)
    };
    for process in all {
        retire(process.child, process.stdin, process.pipes);
    }
    retire_standbys(|_process| true);
}

/// Close parked processes of one assistant. Its own login changed.
pub fn retire_warm_runtime(runtime: &str) {
    let runtime = runtime.to_string();
    let for_standby = runtime.clone();
    retire_many(take_matching(move |process| process.runtime == runtime));
    retire_standbys(move |process| process.runtime == for_standby);
}

/// Close one conversation. A failover or a fresh start of this chat only.
pub fn retire_warm_thread(runtime: &str, thread_id: &str) {
    let runtime = runtime.to_string();
    let thread_id = thread_id.to_string();
    retire_many(take_matching(move |process| {
        process.runtime == runtime && process.thread_id == thread_id
    }));
}

/// Close processes that were started with the app's key.
pub(crate) fn retire_app_bound() {
    retire_many(take_matching(|process| process.bound_to_app_provider));
    retire_standbys(|process| process.bound_to_app_provider);
}

fn take_matching(mut pred: impl FnMut(&WarmProcess) -> bool) -> Vec<WarmProcess> {
    let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
    let mut keep = Vec::new();
    let mut matched = Vec::new();
    for process in pool.drain(..) {
        if pred(&process) {
            matched.push(process);
        } else {
            keep.push(process);
        }
    }
    *pool = keep;
    matched
}

fn retire_many(matched: Vec<WarmProcess>) {
    for process in matched {
        retire(process.child, process.stdin, process.pipes);
    }
}

/// The launched command carries the app's key, so a later key change must
/// close this process. An assistant's own login does not set these.
pub(crate) fn command_uses_app_provider(cmd: &Command) -> bool {
    const KEYS: &[&str] = &[
        "ANTHROPIC_API_KEY",
        "OPENAI_API_KEY",
        "CODEBUDDY_API_KEY",
        "DEEPSEEK_API_KEY",
        "EVOTOWN_API_KEY",
        "AGENT_DOCTOR_COMPANY_API_KEY",
    ];
    cmd.get_envs().any(|(key, value)| {
        value.is_some() && KEYS.iter().any(|name| key == std::ffi::OsStr::new(name))
    })
}

/// Keep a just-started process for the chat that is on screen.
/// Any other chat's unused process is closed. A conversation that already
/// answered stays in the warm pool.
pub(crate) fn park_standby(
    runtime: &'static str,
    fingerprint: u64,
    child: Child,
    stdin: ChildStdin,
    pipes: LivePipes,
    bound_to_app_provider: bool,
) {
    let Some(key) = standby_key() else {
        retire(child, stdin, pipes);
        return;
    };
    if !enabled() {
        retire(child, stdin, pipes);
        return;
    }
    let dropped = {
        let mut pool = STANDBY.lock().unwrap_or_else(|err| err.into_inner());
        let dropped = std::mem::take(&mut *pool);
        pool.push(StandbyProcess {
            child,
            stdin,
            pipes,
            runtime,
            key,
            fingerprint,
            parked_at: Instant::now(),
            bound_to_app_provider,
        });
        dropped
    };
    for process in dropped {
        retire(process.child, process.stdin, process.pipes);
    }
}

/// The process opened for this chat, if it was launched the same way.
pub(crate) fn take_standby(runtime: &'static str, fingerprint: u64) -> Option<WarmProcess> {
    let key = standby_key()?;
    if !enabled() {
        return None;
    }
    let found = {
        let mut pool = STANDBY.lock().unwrap_or_else(|err| err.into_inner());
        let index = pool
            .iter()
            .position(|process| process.runtime == runtime && process.key == key)?;
        pool.remove(index)
    };
    let mut found = found;
    let alive = matches!(found.child.try_wait(), Ok(None)) && !found.pipes.stdout_closed();
    if !alive || found.fingerprint != fingerprint {
        retire(found.child, found.stdin, found.pipes);
        return None;
    }
    Some(WarmProcess {
        child: found.child,
        stdin: found.stdin,
        pipes: found.pipes,
        runtime: found.runtime,
        thread_id: found.key,
        fingerprint: found.fingerprint,
        parked_at: found.parked_at,
        bound_to_app_provider: found.bound_to_app_provider,
        holds_work: false,
        work_probe: None,
    })
}

fn reap_standbys() {
    let expired = {
        let mut pool = STANDBY.lock().unwrap_or_else(|err| err.into_inner());
        let mut keep = Vec::new();
        let mut old = Vec::new();
        for mut process in pool.drain(..) {
            let dead =
                process.pipes.stdout_closed() || !matches!(process.child.try_wait(), Ok(None));
            if dead || process.parked_at.elapsed() >= IDLE_LIMIT {
                old.push(process);
            } else {
                keep.push(process);
            }
        }
        *pool = keep;
        old
    };
    for process in expired {
        retire(process.child, process.stdin, process.pipes);
    }
}

fn retire_standbys(mut pred: impl FnMut(&StandbyProcess) -> bool) {
    let matched = {
        let mut pool = STANDBY.lock().unwrap_or_else(|err| err.into_inner());
        let mut keep = Vec::new();
        let mut matched = Vec::new();
        for process in pool.drain(..) {
            if pred(&process) {
                matched.push(process);
            } else {
                keep.push(process);
            }
        }
        *pool = keep;
        matched
    };
    for process in matched {
        retire(process.child, process.stdin, process.pipes);
    }
}

/// Close every parked process. Call when the app quits.
pub fn shutdown_warm_sessions() {
    ENABLED.store(false, Ordering::SeqCst);
    let standbys = {
        let mut pool = STANDBY.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *pool)
    };
    for process in standbys {
        let _ = thread::Builder::new()
            .name("ad-warm-retire".into())
            .spawn(move || stop_now(process.child, process.stdin, process.pipes));
    }
    let all = {
        let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *pool)
    };
    let waiters: Vec<_> = all
        .into_iter()
        .map(|p| thread::spawn(move || stop_now(p.child, p.stdin, p.pipes)))
        .collect();
    for waiter in waiters {
        let _ = waiter.join();
    }
}

pub(crate) fn enabled() -> bool {
    ENABLED.load(Ordering::SeqCst)
}

/// Same launch = same program, arguments, environment, folder, and config files.
pub(crate) fn fingerprint(cmd: &Command, files: &[PathBuf]) -> u64 {
    let mut hasher = DefaultHasher::new();
    cmd.get_program().hash(&mut hasher);
    for arg in cmd.get_args() {
        agent_doctor_core::adapters::hash_deepseek_harness_launch_arg(arg, &mut hasher);
    }
    let mut envs: Vec<_> = cmd.get_envs().collect();
    envs.sort();
    envs.hash(&mut hasher);
    cmd.get_current_dir().hash(&mut hasher);
    for file in files {
        file.hash(&mut hasher);
        std::fs::read(file).ok().hash(&mut hasher);
    }
    hasher.finish()
}

/// The parked process for this thread, if it was launched the same way and is still running.
pub(crate) fn take(
    runtime: &'static str,
    thread_id: &str,
    fingerprint: u64,
) -> Option<WarmProcess> {
    if !enabled() {
        return None;
    }
    let found = {
        let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
        let index = pool
            .iter()
            .position(|p| p.runtime == runtime && p.thread_id == thread_id)?;
        pool.remove(index)
    };
    let mut process = found;
    let alive = matches!(process.child.try_wait(), Ok(None)) && !process.pipes.stdout_closed();
    if !alive || process.fingerprint != fingerprint {
        retire(process.child, process.stdin, process.pipes);
        return None;
    }
    process.pipes.reset();
    Some(process)
}

/// Keep this process for the thread's next message.
pub(crate) fn park(
    runtime: &'static str,
    thread_id: String,
    fingerprint: u64,
    child: Child,
    stdin: ChildStdin,
    pipes: LivePipes,
    policy: ParkPolicy,
) {
    if !enabled() {
        retire(child, stdin, pipes);
        return;
    }
    let replaced = {
        let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
        let replaced = pool
            .iter()
            .position(|p| p.runtime == runtime && p.thread_id == thread_id)
            .map(|index| pool.remove(index));
        pool.push(WarmProcess {
            child,
            stdin,
            pipes,
            runtime,
            thread_id,
            fingerprint,
            parked_at: Instant::now(),
            bound_to_app_provider: policy.bound_to_app_provider,
            holds_work: policy.work_probe.is_some(),
            work_probe: policy.work_probe,
        });
        replaced
    };
    if let Some(process) = replaced {
        retire(process.child, process.stdin, process.pipes);
    }
}

/// End of a turn: park the process for `park_as` (thread id, fingerprint) if it
/// is still running, otherwise close it.
pub(crate) fn keep_or_close(
    runtime: &'static str,
    park_as: Option<(String, u64)>,
    mut child: Child,
    pipes: LivePipes,
    control: &PromptSessionControl,
    policy: ParkPolicy,
) {
    let alive = matches!(child.try_wait(), Ok(None));
    let stdin = park_as
        .as_ref()
        .filter(|_| alive)
        .and_then(|_| control.detach_stdin());
    match (park_as, stdin) {
        (Some((thread_id, fp)), Some(stdin)) => {
            pipes.mark_scanned();
            park(runtime, thread_id, fp, child, stdin, pipes, policy);
        }
        _ => {
            control.close();
            retire_without_stdin(child, pipes);
        }
    }
}

/// Close a process in the background: stdin first so it can leave cleanly.
pub(crate) fn retire(child: Child, stdin: ChildStdin, pipes: LivePipes) {
    let _ = thread::Builder::new()
        .name("ad-warm-retire".into())
        .spawn(move || stop_now(child, stdin, pipes));
}

/// Close a process whose stdin is already gone.
pub(crate) fn retire_without_stdin(mut child: Child, mut pipes: LivePipes) {
    let _ = thread::Builder::new()
        .name("ad-warm-retire".into())
        .spawn(move || {
            wait_or_stop(&mut child);
            pipes.join(Duration::from_millis(500));
        });
}

fn stop_now(mut child: Child, stdin: ChildStdin, mut pipes: LivePipes) {
    drop(stdin);
    wait_or_stop(&mut child);
    pipes.join(Duration::from_millis(500));
}

fn wait_or_stop(child: &mut Child) {
    let started = Instant::now();
    while started.elapsed() < EXIT_GRACE {
        if !matches!(child.try_wait(), Ok(None)) {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    let pid = child.id();
    force_stop_child(child, pid);
}

#[cfg(all(test, unix))]
pub(crate) fn parked_count() -> usize {
    POOL.lock().map(|pool| pool.len()).unwrap_or(0)
}

#[cfg(all(test, unix))]
pub(crate) fn disable_for_test() {
    ENABLED.store(false, Ordering::SeqCst);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quiet_hour_releases_only_when_nothing_is_owed() {
        let hour = IDLE_LIMIT;
        assert!(!release_for_idle(true, hour + Duration::from_secs(1)));
        assert!(!release_for_idle(false, hour - Duration::from_secs(1)));
        assert!(release_for_idle(false, hour));
    }

    #[cfg(unix)]
    use crate::prompt_session::backend::AskBackend;
    #[cfg(unix)]
    use crate::prompt_session::util::TEST_ENV_LOCK;
    #[cfg(unix)]
    use crate::prompt_session::{
        ClaudeAskBackend, CodexAskBackend, PromptSessionCancel, PromptSessionEvent,
        PromptSessionOptions, PromptSessionReport, PromptSessionStatus,
    };

    #[cfg(unix)]
    fn write_fake_bin(dir: &std::path::Path, name: &str, script: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        std::fs::write(&path, script).unwrap();
        let mut perms = std::fs::metadata(&path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&path, perms).unwrap();
        path
    }

    #[cfg(unix)]
    fn ask(
        backend: &dyn AskBackend,
        runtime: &str,
        cwd: &std::path::Path,
        resume: Option<String>,
        cancel: PromptSessionCancel,
    ) -> (PromptSessionReport, String) {
        let mut reply = String::new();
        let report = backend
            .run(
                &PromptSessionOptions {
                    runtime: runtime.into(),
                    prompt: "hi".into(),
                    cwd: Some(cwd.to_path_buf()),
                    timeout_sec: 20,
                    dangerously_skip_permissions: true,
                    full_auto: true,
                    resume_thread_id: resume,
                    selected_mcps: Vec::new(),
                    image_paths: Vec::new(),
                    workspace_name: None,
                    provider_id: None,
                    model: None,
                    browser_tools_enabled: None,
                    computer_use_enabled: None,
                    resume_fallback: None,
                    think_level: None,
                },
                cancel,
                None,
                &mut |event| {
                    if let PromptSessionEvent::Delta { text, .. } = event {
                        reply.push_str(&text);
                    }
                },
            )
            .expect("session");
        (report, reply)
    }

    /// Replies `pid=<pid> turn=<n>` on each message and stays up until stdin closes.
    #[cfg(unix)]
    const FAKE_CODEX: &str = r##"#!/usr/bin/env python3
import json, os, sys
turns = 0
for line in sys.stdin:
    msg = json.loads(line)
    method = msg.get("method")
    if method == "initialize":
        print(json.dumps({"id": msg["id"], "result": {}}), flush=True)
    elif method in ("thread/start", "thread/resume"):
        print(json.dumps({"id": msg["id"], "result": {"thread": {"id": "thr_warm"}}}), flush=True)
    elif method == "turn/start":
        turns += 1
        print(json.dumps({"id": msg["id"], "result": {"turn": {"id": "t%d" % turns}}}), flush=True)
        text = "pid=%d turn=%d" % (os.getpid(), turns)
        print(json.dumps({"method": "turn/completed", "params": {"turn": {"id": "t%d" % turns, "items": [{"type": "agentMessage", "text": text}]}}}), flush=True)
"##;

    #[cfg(unix)]
    const FAKE_CLAUDE_PID: &str = r##"#!/usr/bin/env python3
import json, os, sys
path = os.environ.get("AD_PID_FILE", "")
if path:
    with open(path, "w") as handle:
        handle.write(str(os.getpid()))
turns = 0
for line in sys.stdin:
    msg = json.loads(line)
    if msg.get("type") != "user":
        continue
    turns += 1
    text = "pid=%d turn=%d" % (os.getpid(), turns)
    print(json.dumps({"type": "stream_event", "session_id": "sid_warm", "event": {"type": "content_block_delta", "delta": {"type": "text_delta", "text": text}}}), flush=True)
    print(json.dumps({"type": "result", "session_id": "sid_warm", "is_error": False, "result": text}), flush=True)
"##;

    #[cfg(unix)]
    const FAKE_CLAUDE: &str = r##"#!/usr/bin/env python3
import json, os, sys
turns = 0
for line in sys.stdin:
    msg = json.loads(line)
    if msg.get("type") != "user":
        continue
    turns += 1
    text = "pid=%d turn=%d" % (os.getpid(), turns)
    print(json.dumps({"type": "stream_event", "session_id": "sid_warm", "event": {"type": "content_block_delta", "delta": {"type": "text_delta", "text": text}}}), flush=True)
    print(json.dumps({"type": "result", "session_id": "sid_warm", "is_error": False, "result": text}), flush=True)
"##;

    #[cfg(unix)]
    fn pid_of(reply: &str) -> String {
        reply
            .split_whitespace()
            .find_map(|part| part.strip_prefix("pid="))
            .unwrap_or_default()
            .to_string()
    }

    #[cfg(unix)]
    #[test]
    fn codex_next_message_reuses_the_running_server() {
        let _guard = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let bin = write_fake_bin(dir.path(), "fake-codex", FAKE_CODEX);
        std::env::set_var("AGENT_DOCTOR_CODEX_BIN", &bin);
        enable_warm_sessions();

        let (first, first_reply) = ask(
            &CodexAskBackend,
            "codex",
            dir.path(),
            None,
            PromptSessionCancel::new(),
        );
        assert_eq!(
            first.status,
            PromptSessionStatus::Succeeded,
            "{}",
            first.summary
        );
        assert_eq!(first.runtime_thread_id.as_deref(), Some("thr_warm"));
        assert!(first_reply.contains("turn=1"), "{first_reply}");

        let (second, second_reply) = ask(
            &CodexAskBackend,
            "codex",
            dir.path(),
            first.runtime_thread_id.clone(),
            PromptSessionCancel::new(),
        );
        assert_eq!(
            second.status,
            PromptSessionStatus::Succeeded,
            "{}",
            second.summary
        );
        assert!(second_reply.contains("turn=2"), "{second_reply}");
        assert_eq!(pid_of(&first_reply), pid_of(&second_reply));

        // A stopped turn is not kept: the next message starts a new server.
        let cancel = PromptSessionCancel::new();
        cancel.request();
        let (stopped, _) = ask(
            &CodexAskBackend,
            "codex",
            dir.path(),
            second.runtime_thread_id.clone(),
            cancel,
        );
        assert_eq!(stopped.status, PromptSessionStatus::Cancelled);
        let (fresh, fresh_reply) = ask(
            &CodexAskBackend,
            "codex",
            dir.path(),
            second.runtime_thread_id.clone(),
            PromptSessionCancel::new(),
        );
        assert_eq!(
            fresh.status,
            PromptSessionStatus::Succeeded,
            "{}",
            fresh.summary
        );
        assert!(fresh_reply.contains("turn=1"), "{fresh_reply}");
        assert_ne!(pid_of(&first_reply), pid_of(&fresh_reply));

        shutdown_warm_sessions();
        disable_for_test();
        assert_eq!(parked_count(), 0);
        std::env::remove_var("AGENT_DOCTOR_CODEX_BIN");
    }

    #[cfg(unix)]
    #[test]
    fn claude_next_message_reuses_the_process_until_config_changes() {
        let _guard = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let bin = write_fake_bin(dir.path(), "fake-claude", FAKE_CLAUDE);
        std::env::set_var("AGENT_DOCTOR_CLAUDE_BIN", &bin);
        enable_warm_sessions();

        let (first, first_reply) = ask(
            &ClaudeAskBackend,
            "claude-code",
            dir.path(),
            None,
            PromptSessionCancel::new(),
        );
        assert_eq!(
            first.status,
            PromptSessionStatus::Succeeded,
            "{}",
            first.summary
        );
        assert_eq!(first.runtime_thread_id.as_deref(), Some("sid_warm"));

        let (second, second_reply) = ask(
            &ClaudeAskBackend,
            "claude-code",
            dir.path(),
            first.runtime_thread_id.clone(),
            PromptSessionCancel::new(),
        );
        assert_eq!(
            second.status,
            PromptSessionStatus::Succeeded,
            "{}",
            second.summary
        );
        assert!(second_reply.contains("turn=2"), "{second_reply}");
        assert_eq!(pid_of(&first_reply), pid_of(&second_reply));

        // New project tools mean a new process, like reopening the window.
        std::fs::write(dir.path().join(".mcp.json"), r#"{"mcpServers":{}}"#).unwrap();
        let (third, third_reply) = ask(
            &ClaudeAskBackend,
            "claude-code",
            dir.path(),
            second.runtime_thread_id.clone(),
            PromptSessionCancel::new(),
        );
        assert_eq!(
            third.status,
            PromptSessionStatus::Succeeded,
            "{}",
            third.summary
        );
        assert!(third_reply.contains("turn=1"), "{third_reply}");
        assert_ne!(pid_of(&first_reply), pid_of(&third_reply));

        shutdown_warm_sessions();
        disable_for_test();
        std::env::remove_var("AGENT_DOCTOR_CLAUDE_BIN");
    }

    #[cfg(unix)]
    #[test]
    fn opening_the_chat_starts_claude_before_the_first_sentence() {
        let _guard = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let bin = write_fake_bin(dir.path(), "fake-claude-prewarm", FAKE_CLAUDE_PID);
        let pid_file = dir.path().join("pid");
        std::env::set_var("AGENT_DOCTOR_CLAUDE_BIN", &bin);
        std::env::set_var("AD_PID_FILE", &pid_file);
        enable_warm_sessions();
        let _scope = StandbyScope::enter("chat-1");
        ClaudeAskBackend
            .prewarm(&PromptSessionOptions {
                runtime: "claude-code".into(),
                prompt: String::new(),
                cwd: Some(dir.path().to_path_buf()),
                timeout_sec: 20,
                dangerously_skip_permissions: true,
                full_auto: true,
                resume_thread_id: None,
                selected_mcps: Vec::new(),
                image_paths: Vec::new(),
                workspace_name: None,
                provider_id: None,
                model: None,
                browser_tools_enabled: None,
                computer_use_enabled: None,
                resume_fallback: None,
                think_level: None,
            })
            .expect("prewarm");
        let started = Instant::now();
        let early = loop {
            if let Ok(text) = std::fs::read_to_string(&pid_file) {
                let text = text.trim().to_string();
                if !text.is_empty() {
                    break text;
                }
            }
            assert!(
                started.elapsed() < Duration::from_secs(3),
                "process did not start before the message"
            );
            std::thread::sleep(Duration::from_millis(20));
        };

        let (first, first_reply) = ask(
            &ClaudeAskBackend,
            "claude-code",
            dir.path(),
            None,
            PromptSessionCancel::new(),
        );
        assert_eq!(
            first.status,
            PromptSessionStatus::Succeeded,
            "{}",
            first.summary
        );
        assert_eq!(pid_of(&first_reply), early);
        assert!(first_reply.contains("turn=1"), "{first_reply}");

        let (second, second_reply) = ask(
            &ClaudeAskBackend,
            "claude-code",
            dir.path(),
            first.runtime_thread_id.clone(),
            PromptSessionCancel::new(),
        );
        assert_eq!(
            second.status,
            PromptSessionStatus::Succeeded,
            "{}",
            second.summary
        );
        assert!(second_reply.contains("turn=2"), "{second_reply}");
        assert_eq!(pid_of(&second_reply), early);

        shutdown_warm_sessions();
        disable_for_test();
        std::env::remove_var("AGENT_DOCTOR_CLAUDE_BIN");
        std::env::remove_var("AD_PID_FILE");
    }

    #[test]
    fn fingerprint_changes_with_launch_and_config() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.toml");
        std::fs::write(&config, "model = \"a\"").unwrap();
        let mut cmd = Command::new("codex");
        cmd.arg("app-server").env("OPENAI_BASE_URL", "https://a");
        let base = fingerprint(&cmd, std::slice::from_ref(&config));
        assert_eq!(base, fingerprint(&cmd, std::slice::from_ref(&config)));

        std::fs::write(&config, "model = \"b\"").unwrap();
        assert_ne!(base, fingerprint(&cmd, std::slice::from_ref(&config)));

        std::fs::write(&config, "model = \"a\"").unwrap();
        cmd.env("OPENAI_BASE_URL", "https://b");
        assert_ne!(base, fingerprint(&cmd, std::slice::from_ref(&config)));
    }

    #[cfg(unix)]
    #[test]
    fn codex_dead_warm_server_transparently_resumes_on_a_fresh_process() {
        let _guard = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let script = r#"#!/usr/bin/env python3
import json, os, sys

turns = 0
for raw in sys.stdin:
    msg = json.loads(raw)
    method = msg.get("method")
    if method == "initialize":
        print(json.dumps({"id": msg["id"], "result": {"userAgent": "fake"}}), flush=True)
    elif method in ("thread/start", "thread/resume"):
        tid = msg["params"].get("threadId") or "thr_recover"
        print(json.dumps({"id": msg["id"], "result": {"thread": {"id": tid}}}), flush=True)
    elif method == "turn/start":
        turns += 1
        if turns == 2:
            # Simulate a parked server dying right when the next turn arrives.
            sys.exit(1)
        print(json.dumps({"id": msg["id"], "result": {"turn": {"id": f"t{turns}"}}}), flush=True)
        text = f"pid={os.getpid()} turn={turns}"
        print(json.dumps({
            "method": "item/completed",
            "params": {"item": {"id": f"i{turns}", "type": "agentMessage", "text": text}}
        }), flush=True)
        print(json.dumps({"method": "turn/completed", "params": {"turn": {"id": f"t{turns}"}}}), flush=True)
"#;
        let bin = write_fake_bin(dir.path(), "fake-codex-crash", script);
        std::env::set_var("AGENT_DOCTOR_CODEX_BIN", &bin);
        enable_warm_sessions();

        let (first, first_reply) = ask(
            &CodexAskBackend,
            "codex",
            dir.path(),
            None,
            PromptSessionCancel::new(),
        );
        assert_eq!(first.status, PromptSessionStatus::Succeeded);
        assert_eq!(first.runtime_thread_id.as_deref(), Some("thr_recover"));

        let (second, second_reply) = ask(
            &CodexAskBackend,
            "codex",
            dir.path(),
            first.runtime_thread_id.clone(),
            PromptSessionCancel::new(),
        );
        assert_eq!(
            second.status,
            PromptSessionStatus::Succeeded,
            "{}",
            second.summary
        );
        assert_eq!(second.runtime_thread_id.as_deref(), Some("thr_recover"));
        assert_ne!(pid_of(&first_reply), pid_of(&second_reply));

        shutdown_warm_sessions();
        disable_for_test();
        std::env::remove_var("AGENT_DOCTOR_CODEX_BIN");
    }
}
