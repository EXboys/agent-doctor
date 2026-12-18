use super::*;

pub(super) fn spawn_official_login(runtime_id: &str) -> Result<()> {
    let Some(binary) = discover_binary(binary_name(runtime_id)).binary_path else {
        bail!("tool is not installed");
    };
    let args: &[&str] = if runtime_id == CODEX_ID {
        &["login"]
    } else {
        &["auth", "login"]
    };
    let mut cmd = crate::exec::command_for_path(&binary);
    cmd.args(args)
        // Sign-in must land in ~/.codex. A project CODEX_HOME would keep the new
        // account away from the file the next chat copies in.
        .env_remove("CODEX_HOME")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let open_shim = install_macos_login_open_shim(&mut cmd);
    let mut child = cmd.spawn()?;
    let opened = Arc::new(AtomicBool::new(false));
    // Codex and Claude each open the authorize page themselves. Opening that
    // same address again shows the account that is already signed in, and that
    // page never comes back to this computer.
    // On Windows the login process has no window, so the browser Codex starts
    // stays invisible. The printed line is the full address, not a failure.
    // Open that address once from this app (the shell keeps `redirect_uri`),
    // and close the browser Codex already started.
    let open_printed_url = official_login_opens_printed_url(runtime_id);
    if let Some(pipe) = child.stdout.take() {
        watch_login_output_mode(pipe, Arc::clone(&opened), open_printed_url);
    }
    if let Some(pipe) = child.stderr.take() {
        watch_login_output_mode(pipe, Arc::clone(&opened), open_printed_url);
    }
    // Codex opens its browser before it prints the address. Close that window
    // as it appears, so only the page this app opens is left on screen.
    let _stop_browsers = open_printed_url.then(|| hide_codex_spawned_browsers(child.id()));
    let started = Instant::now();
    loop {
        drain_macos_login_open_shim(open_shim.as_ref(), &opened);
        if logged_in(runtime_id) {
            // The tool writes the account, then tells the browser where to go.
            // Killing it in that gap leaves the signed-in page with nowhere to jump.
            wait_for_login_exit(&mut child);
            return Ok(());
        }
        if started.elapsed() > LOGIN_WAIT {
            let _ = child.kill();
            let _ = child.wait();
            bail!("login timed out");
        }
        match child.try_wait() {
            Ok(Some(_)) => {
                drain_macos_login_open_shim(open_shim.as_ref(), &opened);
                return Ok(());
            }
            Ok(None) => thread::sleep(Duration::from_millis(200)),
            Err(_) => return Ok(()),
        }
    }
}

/// Intercepts `open <https://...>` from login CLIs on macOS so we route the
/// authorization link to the user's everyday browser session instead of Agent
/// Doctor's isolated `chrome-cdp` process.
#[cfg(target_os = "macos")]
pub(super) fn install_macos_login_open_shim(
    cmd: &mut std::process::Command,
) -> Option<tempfile::TempDir> {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().ok()?;
    let shim_path = dir.path().join("open");
    let url_file = dir.path().join("opened-url.txt");
    let script = format!(
        "#!/bin/sh\nfor arg in \"$@\"; do\n  case \"$arg\" in\n    http://*|https://*)\n      printf '%s\\n' \"$arg\" > '{}'\n      exit 0\n      ;;\n  esac\ndone\nexec /usr/bin/open \"$@\"\n",
        url_file.display().to_string().replace('\'', "'\\''")
    );
    fs::write(&shim_path, script).ok()?;
    fs::set_permissions(&shim_path, fs::Permissions::from_mode(0o755)).ok()?;

    let existing_path = cmd
        .get_envs()
        .find_map(|(k, v)| {
            (k == "PATH")
                .then_some(v)
                .flatten()
                .map(|v| v.to_os_string())
        })
        .or_else(|| std::env::var_os("PATH"))
        .unwrap_or_default();
    let joined = std::env::join_paths(
        std::iter::once(dir.path().to_path_buf()).chain(std::env::split_paths(&existing_path)),
    )
    .ok()?;
    cmd.env("PATH", joined);
    Some(dir)
}

#[cfg(not(target_os = "macos"))]
pub(super) fn install_macos_login_open_shim(
    _cmd: &mut std::process::Command,
) -> Option<tempfile::TempDir> {
    None
}

pub(super) fn drain_macos_login_open_shim(shim: Option<&tempfile::TempDir>, opened: &AtomicBool) {
    let Some(dir) = shim else {
        return;
    };
    let url_file = dir.path().join("opened-url.txt");
    let Ok(raw) = fs::read_to_string(&url_file) else {
        return;
    };
    let _ = fs::remove_file(&url_file);
    let url = raw.lines().next().unwrap_or("").trim();
    if (url.starts_with("http://") || url.starts_with("https://"))
        && !opened.swap(true, Ordering::SeqCst)
    {
        let _ = crate::session_launch::open_url(url);
    }
}

pub(super) fn watch_login_output_mode<R>(pipe: R, opened: Arc<AtomicBool>, always_open_url: bool)
where
    R: Read + Send + 'static,
{
    thread::spawn(move || {
        let mut reader = BufReader::new(pipe);
        let mut pending = String::new();
        let mut chunk = [0_u8; 512];
        while let Ok(n) = reader.read(&mut chunk) {
            if n == 0 {
                break;
            }
            pending.push_str(&String::from_utf8_lossy(&chunk[..n]));
            maybe_open_login_url_mode(&pending, &opened, false, always_open_url);
        }
        maybe_open_login_url_mode(&pending, &opened, true, always_open_url);
    });
}

pub(super) fn maybe_open_login_url_mode(
    text: &str,
    opened: &AtomicBool,
    at_end: bool,
    always_open_url: bool,
) {
    if !always_open_url && !login_url_should_open(text) {
        return;
    }
    let url = if at_end {
        login_url_at_end(text)
    } else {
        first_login_url(text)
    };
    let Some(url) = url else {
        return;
    };
    if !opened.swap(true, Ordering::SeqCst) {
        let _ = crate::session_launch::open_url(&url);
    }
}

/// Windows Codex login is started with a hidden console. The browser it
/// launches inherits that and never appears, while the "if your browser did
/// not open" line is only a hint. Open the printed page from this app there.
/// Everywhere else the tool still owns the page.
pub(super) fn official_login_opens_printed_url(runtime_id: &str) -> bool {
    printed_login_url_is_ours(runtime_id, cfg!(windows))
}

pub(super) fn printed_login_url_is_ours(runtime_id: &str, windows: bool) -> bool {
    windows && runtime_id == CODEX_ID
}

/// A browser process Codex itself started. The page this app opens is not a
/// child of that login process, so it stays. WebView is the app window.
#[cfg(any(windows, test))]
pub(super) fn login_spawned_browser(exe: &str) -> bool {
    let name = exe.rsplit(['\\', '/']).next().unwrap_or(exe);
    matches!(
        name.to_ascii_lowercase().as_str(),
        "chrome.exe"
            | "msedge.exe"
            | "firefox.exe"
            | "brave.exe"
            | "opera.exe"
            | "vivaldi.exe"
            | "chromium.exe"
            | "iexplore.exe"
    )
}

#[cfg(any(windows, test))]
pub(super) struct ProcessRow {
    pub(super) pid: u32,
    pub(super) parent: u32,
    pub(super) exe: String,
}

#[cfg(any(windows, test))]
pub(super) fn spawned_browser_pids(root: u32, processes: &[ProcessRow]) -> Vec<u32> {
    let mut family = vec![root];
    let mut index = 0;
    while index < family.len() {
        let parent = family[index];
        for process in processes {
            if process.parent == parent && !family.contains(&process.pid) {
                family.push(process.pid);
            }
        }
        index += 1;
    }
    processes
        .iter()
        .filter(|process| {
            process.pid != root
                && family.contains(&process.pid)
                && login_spawned_browser(&process.exe)
        })
        .map(|process| process.pid)
        .collect()
}

pub(super) struct StopBrowsers(Arc<AtomicBool>);

impl Drop for StopBrowsers {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Close browsers the Codex login process starts, until this value is dropped.
/// On Windows that browser inherits the hidden console and never appears.
/// The page this app opens is not a child of the login process, so it stays.
pub(crate) fn hide_codex_spawned_browsers(root: u32) -> HiddenLoginBrowsers {
    HiddenLoginBrowsers {
        _stop: cfg!(windows).then(|| watch_spawned_browsers(root)),
    }
}

pub(crate) struct HiddenLoginBrowsers {
    _stop: Option<StopBrowsers>,
}

pub(super) fn watch_spawned_browsers(root: u32) -> StopBrowsers {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    thread::spawn(move || {
        while !flag.load(Ordering::Relaxed) {
            close_browsers_spawned_by(root);
            thread::sleep(Duration::from_millis(40));
        }
        close_browsers_spawned_by(root);
    });
    StopBrowsers(stop)
}

pub(super) fn close_browsers_spawned_by(root: u32) {
    #[cfg(windows)]
    {
        for pid in spawned_browser_pids(root, &windows_process_snapshot()) {
            terminate_pid(pid);
        }
    }
    #[cfg(not(windows))]
    {
        let _ = root;
    }
}

#[cfg(windows)]
pub(super) fn windows_process_snapshot() -> Vec<ProcessRow> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return Vec::new();
    };
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..PROCESSENTRY32W::default()
    };
    let mut rows = Vec::new();
    // The snapshot handle is owned here and closed before return.
    let started = unsafe { Process32FirstW(snapshot, &mut entry) };
    if started.is_ok() {
        loop {
            let len = entry
                .szExeFile
                .iter()
                .position(|unit| *unit == 0)
                .unwrap_or(entry.szExeFile.len());
            rows.push(ProcessRow {
                pid: entry.th32ProcessID,
                parent: entry.th32ParentProcessID,
                exe: String::from_utf16_lossy(&entry.szExeFile[..len]),
            });
            if unsafe { Process32NextW(snapshot, &mut entry) }.is_err() {
                break;
            }
        }
    }
    let _ = unsafe { CloseHandle(snapshot) };
    rows
}

#[cfg(windows)]
pub(super) fn terminate_pid(pid: u32) {
    use windows::Win32::Foundation::{CloseHandle, BOOL};
    use windows::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};

    let Ok(handle) = (unsafe { OpenProcess(PROCESS_TERMINATE, BOOL(0), pid) }) else {
        return;
    };
    let _ = unsafe { TerminateProcess(handle, 1) };
    let _ = unsafe { CloseHandle(handle) };
}

/// Both tools open the page, then print a hint in case that open failed.
/// The hint is not a failure. Open the address only after the tool says so.
pub(super) fn login_url_should_open(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("failed to open browser") || lower.contains("couldn't open your browser")
}

pub(super) fn wait_for_login_exit(child: &mut std::process::Child) {
    let grace = Instant::now();
    while grace.elapsed() < Duration::from_secs(5) {
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => return,
            Ok(None) => thread::sleep(Duration::from_millis(100)),
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// A login link is only ready once a space or quote follows it. The address is
/// long, and the first read often stops in the middle.
pub(super) fn first_login_url(text: &str) -> Option<String> {
    let start = text.find("https://")?;
    let rest = &text[start..];
    let end = rest.find(|ch: char| ch.is_whitespace() || ch == '"' || ch == '\'')?;
    trimmed_login_url(&rest[..end])
}

pub(super) fn login_url_at_end(text: &str) -> Option<String> {
    let start = text.find("https://")?;
    let rest = &text[start..];
    let end = rest
        .find(|ch: char| ch.is_whitespace() || ch == '"' || ch == '\'')
        .unwrap_or(rest.len());
    trimmed_login_url(&rest[..end])
}

pub(super) fn trimmed_login_url(raw: &str) -> Option<String> {
    let url = raw.trim_end_matches(['.', ',', ')']);
    if url.len() > "https://".len() {
        Some(url.to_string())
    } else {
        None
    }
}

pub(super) fn host_reachable(url: &str) -> bool {
    let Ok(client) = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(3))
        .connect_timeout(Duration::from_secs(2))
        .build()
    else {
        return false;
    };
    client.head(url).send().is_ok() || client.get(url).send().is_ok()
}
