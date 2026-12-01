use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result};

use super::download_route::apply_china_download_env;

#[derive(Debug, Clone)]
pub struct ShellCapture {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
    pub exit_code: Option<i32>,
}

impl ShellCapture {
    pub fn combined_output(&self) -> String {
        if self.stderr.trim().is_empty() {
            self.stdout.clone()
        } else if self.stdout.trim().is_empty() {
            self.stderr.clone()
        } else {
            format!("{}\n{}", self.stdout.trim(), self.stderr.trim())
        }
    }
}

struct InstallStdinGuard;

impl Drop for InstallStdinGuard {
    fn drop(&mut self) {
        clear_install_stdin();
    }
}

pub(crate) fn run_shell_command(command_line: &str) -> Result<()> {
    run_shell_command_in(command_line, None)
}

/// The install tree runs console children (npm, powershell, git) that must all
/// inherit one hidden console. Never `DETACHED_PROCESS` here: a detached cmd
/// cannot pass a console down, so every child paints its own visible window —
/// a678e8b made exactly that swap and installs grew a powershell window for
/// three weeks. The flag fence in `raw_spawn_guard` pins each flag to its one
/// legal file; the table lives in docs/zh-CN/windows-spawn-and-runtime-env.md.
#[cfg(windows)]
pub(crate) fn install_creation_flags() -> u32 {
    CREATE_NO_WINDOW
}

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x08000000;

/// `cwd` is the directory this command should run in. Callers pass the install
/// directory they just discovered, never a fixed path.
pub(crate) fn run_shell_command_in(command_line: &str, cwd: Option<&Path>) -> Result<()> {
    match run_shell_command_streaming_in(command_line, cwd, |_| {}) {
        Ok(capture) if capture.success => Ok(()),
        Ok(capture) => Err(finish_lifecycle_error(&capture)),
        Err(error) => Err(error),
    }
}

fn install_stdin_slot() -> &'static Mutex<Option<ChildStdin>> {
    static SLOT: OnceLock<Mutex<Option<ChildStdin>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

/// Write one line to the install process that is waiting for input.
pub fn submit_install_line(line: &str) -> Result<()> {
    let line = line.trim();
    if line.is_empty() {
        anyhow::bail!("reply text is required");
    }
    let mut guard = install_stdin_slot()
        .lock()
        .map_err(|_| anyhow::anyhow!("install input lock poisoned"))?;
    let stdin = guard.as_mut().context("nothing is waiting for input")?;
    writeln!(stdin, "{line}").context("write install reply")?;
    stdin.flush().context("flush install reply")?;
    Ok(())
}

fn clear_install_stdin() {
    if let Ok(mut guard) = install_stdin_slot().lock() {
        *guard = None;
    }
}

/// `secret` = one hidden line, `line` = yes/continue, `session` = back-and-forth typing.
pub fn waiting_input_kind(line: &str) -> Option<&'static str> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('$') {
        return None;
    }
    if is_installer_log_line(trimmed) {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if [
        "password",
        "passphrase",
        "token",
        "api key",
        "apikey",
        "secret",
        "密钥",
        "口令",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
        && looks_like_prompt(trimmed)
    {
        return Some("secret");
    }
    if ["(y/n)", "[y/n]", "yes/no", "是否继续", "[y/N]", "[Y/n]"]
        .iter()
        .any(|needle| lower.contains(needle))
    {
        return Some("line");
    }
    if ["press enter", "press any key", "按回车"]
        .iter()
        .any(|needle| lower.contains(needle))
    {
        return Some("session");
    }
    None
}

/// Installer noise that merely *mentions* a secret-looking word: npm/yarn/pnpm
/// progress lines, registry URLs, and package names such as
/// `@deepseek-ai/dsh-token-meter`. Reading those as prompts stalled real
/// installs behind an API-key box nobody could fill in.
fn is_installer_log_line(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    const LOG_PREFIXES: &[&str] = &[
        "npm http",
        "npm verb",
        "npm sill",
        "npm timing",
        "npm warn",
        "npm notice",
        "npm info",
        "npm err",
        "npm fund",
        "npm exec",
        "added ",
        "changed ",
        "removed ",
        "downloaded ",
        "yarn ",
        "pnpm ",
    ];
    LOG_PREFIXES.iter().any(|prefix| lower.starts_with(prefix))
        || lower.contains("://")
        || lower.contains(" http fetch ")
}

/// A prompt ends where the answer goes — a colon, an angle bracket, a question
/// mark — or asks for a value in so many words. Log lines that only name a
/// token never look like this.
fn looks_like_prompt(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    matches!(
        line.chars().last(),
        Some(':') | Some('：') | Some('?') | Some('？') | Some('>')
    ) || [
        "please enter",
        "please paste",
        "enter your",
        "paste your",
        "input your",
        "provide your",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

pub fn run_shell_command_capturing(command_line: &str) -> Result<ShellCapture> {
    run_shell_command_streaming(command_line, |_| {})
}

/// Run a shell command, streaming each stdout/stderr line to `on_line`.
pub fn run_shell_command_streaming<F>(command_line: &str, on_line: F) -> Result<ShellCapture>
where
    F: FnMut(&str),
{
    run_shell_command_streaming_in(command_line, None, on_line)
}

fn run_shell_command_streaming_in<F>(
    command_line: &str,
    cwd: Option<&Path>,
    on_line: F,
) -> Result<ShellCapture>
where
    F: FnMut(&str),
{
    crate::adapters::util::ensure_managed_runtime_path();

    #[cfg(unix)]
    let mut command = Command::new("bash"); // raw-spawn-ok
    #[cfg(unix)]
    command.arg("-c").arg(command_line);

    #[cfg(windows)]
    let mut command = {
        use std::os::windows::process::CommandExt;
        let mut command = Command::new("cmd"); // raw-spawn-ok
                                               // `Command::args` escapes inner quotes with `\"` (MSVCRT convention),
                                               // which `cmd.exe` does not understand — breaking `set "PATH=…"` and
                                               // `powershell -Command "…"`. `/D` skips registry AutoRun hooks and
                                               // `/S /C "<raw>"` makes `cmd.exe` strip only the outer pair of quotes.
        if !command_line.contains(['\r', '\n']) {
            command
                .arg("/D")
                .arg("/S")
                .arg("/C")
                .raw_arg(format!("\"{command_line}\""));
        } else {
            command.args(["/D", "/C", command_line]);
        }
        command.creation_flags(install_creation_flags());
        command
    };

    if let Some(dir) = cwd {
        command.current_dir(dir);
    }
    apply_china_download_env(&mut command);
    prepare_npm_install_env(command_line, &mut command);
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("failed to start install shell")?;
    if let Some(stdin) = child.stdin.take() {
        if let Ok(mut slot) = install_stdin_slot().lock() {
            *slot = Some(stdin);
        }
    }
    let _clear_stdin = InstallStdinGuard;

    let stdout = child.stdout.take().context("missing stdout pipe")?;
    let stderr = child.stderr.take().context("missing stderr pipe")?;

    let queue: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let stdout_acc: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let stderr_acc: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));

    let queue_out = Arc::clone(&queue);
    let acc_out = Arc::clone(&stdout_acc);
    let stdout_handle = thread::spawn(move || {
        push_progress_lines(stdout, &queue_out, &acc_out);
    });

    let queue_err = Arc::clone(&queue);
    let acc_err = Arc::clone(&stderr_acc);
    let stderr_handle = thread::spawn(move || {
        push_progress_lines(stderr, &queue_err, &acc_err);
    });

    let mut on_line = on_line;
    let started = std::time::Instant::now();
    let mut last_output_at = started;
    let mut last_heartbeat_at = started;
    let status = loop {
        let drained = {
            let mut guard = queue.lock().unwrap_or_else(|error| error.into_inner());
            guard.drain(..).collect::<Vec<_>>()
        };
        if !drained.is_empty() {
            last_output_at = std::time::Instant::now();
            for line in drained {
                on_line(&line);
            }
        } else if looks_like_npm_install(command_line)
            && last_output_at.elapsed() >= Duration::from_secs(8)
            && last_heartbeat_at.elapsed() >= Duration::from_secs(8)
        {
            let waited = started.elapsed().as_secs();
            on_line(&format!(
                "仍在下载安装，请稍候…（依赖比较多，已等待 {waited} 秒）"
            ));
            last_heartbeat_at = std::time::Instant::now();
        }

        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => thread::sleep(Duration::from_millis(80)),
            Err(error) => return Err(error).context("failed waiting for install shell"),
        }
    };

    let _ = stdout_handle.join();
    let _ = stderr_handle.join();

    let drained = {
        let mut guard = queue.lock().unwrap_or_else(|error| error.into_inner());
        guard.drain(..).collect::<Vec<_>>()
    };
    for line in drained {
        on_line(&line);
    }

    let stdout = stdout_acc
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clone();
    let stderr = stderr_acc
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clone();

    Ok(ShellCapture {
        success: status.success(),
        stdout,
        stderr,
        exit_code: status.code(),
    })
}

fn looks_like_npm_install(command_line: &str) -> bool {
    let lower = command_line.to_ascii_lowercase();
    lower.contains("npm install")
        || lower.contains("npm uninstall")
        // OpenClaw's npm install hides inside the downloaded official script
        // (plain URL on Unix, `-EncodedCommand` payload on Windows), so match
        // both to give it the heartbeat and fetch tuning.
        || lower.contains("openclaw.ai/install")
        || command_line.contains(&super::openclaw::windows_install_shell_command())
}

/// Make long npm installs visible and ignore host-injected npm knobs (e.g. Cursor `devdir`).
fn prepare_npm_install_env(command_line: &str, command: &mut Command) {
    if !looks_like_npm_install(command_line) {
        return;
    }
    command.env_remove("npm_config_devdir");
    command.env_remove("NPM_CONFIG_DEVDIR");
    // An inherited absolute prefix is joined onto the launch folder on Windows.
    // `.` means "the directory this command was started in".
    if command_line.contains("--prefix .") {
        command.env("npm_config_prefix", ".");
        command.env("NPM_CONFIG_PREFIX", ".");
    }
    // Default npm loglevel hides hundreds of DeepSeek dependency fetches.
    command.env("npm_config_loglevel", "info");
    command.env("npm_config_progress", "true");
    command.env("npm_config_fetch_retries", "3");
    command.env("npm_config_fetch_timeout", "300000");
}

fn finish_lifecycle_error(capture: &ShellCapture) -> anyhow::Error {
    let raw = capture.combined_output();
    let detail = last_lines(&raw, 8);
    if detail.is_empty() {
        anyhow::anyhow!("installer exited with status {:?}", capture.exit_code)
    } else {
        anyhow::anyhow!("{detail}")
    }
}

fn push_progress_lines<R: Read>(mut reader: R, queue: &Mutex<Vec<String>>, acc: &Mutex<String>) {
    let mut pending = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(_) => break,
        };
        pending.extend_from_slice(&buf[..n]);
        drain_progress_chunks(&mut pending, queue, acc);
    }
    if !pending.is_empty() {
        emit_progress_chunk(&pending, queue, acc);
    }
}

/// Git and uv print progress with carriage returns. Split those into updates
/// so the install bar does not sit still until the next newline.
fn drain_progress_chunks(pending: &mut Vec<u8>, queue: &Mutex<Vec<String>>, acc: &Mutex<String>) {
    while let Some(pos) = pending
        .iter()
        .position(|byte| *byte == b'\n' || *byte == b'\r')
    {
        let chunk: Vec<u8> = pending.drain(..=pos).collect();
        let body = chunk
            .strip_suffix(b"\n")
            .or_else(|| chunk.strip_suffix(b"\r"))
            .unwrap_or(&chunk);
        if !body.is_empty() {
            emit_progress_chunk(body, queue, acc);
        }
    }
}

/// `cmd` and most Windows tools print in the console code page (GBK on Chinese
/// Windows), not UTF-8.
fn decode_console_line(body: &[u8]) -> String {
    if let Ok(text) = std::str::from_utf8(body) {
        return text.to_string();
    }
    #[cfg(windows)]
    {
        use windows::Win32::Globalization::{
            MultiByteToWideChar, CP_OEMCP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS,
        };
        let flags = MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0);
        let len = unsafe { MultiByteToWideChar(CP_OEMCP, flags, body, None) };
        if len > 0 {
            let mut wide = vec![0u16; len as usize];
            let written = unsafe { MultiByteToWideChar(CP_OEMCP, flags, body, Some(&mut wide)) };
            if written > 0 {
                return String::from_utf16_lossy(&wide[..written as usize]);
            }
        }
    }
    String::from_utf8_lossy(body).into_owned()
}

fn emit_progress_chunk(body: &[u8], queue: &Mutex<Vec<String>>, acc: &Mutex<String>) {
    let line = decode_console_line(body).trim().to_string();
    if line.is_empty() {
        return;
    }
    if let Ok(mut acc) = acc.lock() {
        acc.push_str(&line);
        acc.push('\n');
    }
    if let Ok(mut queue) = queue.lock() {
        queue.push(line);
    }
}

fn last_lines(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.len().saturating_sub(n);
    lines[start..].join("\n")
}

pub fn write_install_log(runtime_id: &str, capture: &ShellCapture) -> Result<PathBuf> {
    let root = dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("agent-doctor")
        .join("logs");
    std::fs::create_dir_all(&root).context("failed to create log directory")?;

    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let path = root.join(format!("install-{runtime_id}-{timestamp}.log"));

    let mut file = std::fs::File::create(&path).context("failed to create install log")?;
    writeln!(file, "exit_code={:?}", capture.exit_code)?;
    writeln!(file, "--- stdout ---")?;
    write!(file, "{}", capture.stdout)?;
    writeln!(file, "--- stderr ---")?;
    write!(file, "{}", capture.stderr)?;

    Ok(path)
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use super::submit_install_line;
    use super::{looks_like_npm_install, waiting_input_kind};
    use crate::lifecycle::openclaw::{
        openclaw_install_shell_command, openclaw_update_shell_command,
    };

    /// a678e8b swapped the runner to DETACHED_PROCESS "for consistency" and
    /// every install grew a visible console window. CI's rust-windows job
    /// holds this pin; the value itself is the contract, not an accident of
    /// the constant's name.
    #[cfg(windows)]
    #[test]
    fn install_children_share_one_hidden_console() {
        assert_eq!(super::install_creation_flags(), 0x08000000);
    }

    #[test]
    fn openclaw_script_commands_get_npm_install_tuning() {
        assert!(looks_like_npm_install(&openclaw_install_shell_command()));
        assert!(looks_like_npm_install(&openclaw_update_shell_command()));
        assert!(looks_like_npm_install("npm install -g @openai/codex"));
        assert!(!looks_like_npm_install("git clone https://github.com/x/y"));
    }

    #[test]
    fn classifies_prompts_that_need_a_reply() {
        assert_eq!(waiting_input_kind("Paste token:"), Some("secret"));
        assert_eq!(waiting_input_kind("API key:"), Some("secret"));
        assert_eq!(waiting_input_kind("Continue? (y/n)"), Some("line"));
        assert_eq!(
            waiting_input_kind("Press enter to continue"),
            Some("session")
        );
        assert_eq!(waiting_input_kind("$ npm install"), None);
        assert_eq!(waiting_input_kind("Downloading Node.js 1/2"), None);
    }

    /// Registry progress that merely names a token package is not a prompt —
    /// this exact line used to freeze the deepseek-harness install behind an
    /// API-key box.
    #[test]
    fn installer_logs_naming_secrets_are_not_prompts() {
        assert_eq!(
            waiting_input_kind(
                "npm http fetch GET 200 https://registry.npmmirror.com/@deepseek-ai%2fdsh-token-meter 1358ms (cache miss)"
            ),
            None
        );
        assert_eq!(
            waiting_input_kind("npm http fetch GET 200 https://registry.npmmirror.com/js-tokens"),
            None
        );
        assert_eq!(
            waiting_input_kind("npm warn deprecated token-stream@1.0.0: use something else"),
            None
        );
        assert_eq!(waiting_input_kind("added 214 packages in 6m"), None);
    }

    /// The prompt shape still has to be recognised once the noise is filtered.
    #[test]
    fn prompt_shapes_still_ask_for_a_secret() {
        assert_eq!(waiting_input_kind("Enter your API key:"), Some("secret"));
        assert_eq!(waiting_input_kind("Token (hidden):"), Some("secret"));
        assert_eq!(waiting_input_kind("请粘贴密钥："), Some("secret"));
        assert_eq!(
            waiting_input_kind("Please paste your DeepSeek secret"),
            Some("secret")
        );
        assert_eq!(waiting_input_kind("Using token cache at ~/.dsh"), None);
    }

    #[cfg(unix)]
    #[test]
    fn typed_line_reaches_the_waiting_process_only() {
        let capture = super::run_shell_command_streaming(
            "printf 'Paste token:\\n'; IFS= read -r -t 3 line; printf 'got:%s\\n' \"$line\"",
            |line| {
                if waiting_input_kind(line) == Some("secret") {
                    submit_install_line("s3cret-value").expect("stdin open");
                }
            },
        )
        .expect("script");
        assert!(capture.success, "{}", capture.combined_output());
        assert!(
            capture.stdout.contains("got:s3cret-value"),
            "{}",
            capture.stdout
        );
        assert!(
            submit_install_line("late").is_err(),
            "stdin must close when the process ends"
        );
    }
}
