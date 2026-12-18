use super::*;

pub(super) fn spawn_workbuddy_acp_login(binary: &Path, codebuddy_dir: &Path) -> Result<bool> {
    let started_sys = SystemTime::now()
        .checked_sub(Duration::from_secs(1))
        .unwrap_or_else(SystemTime::now);
    let mut cmd = crate::exec::command_for_path(binary);
    cmd.arg("--acp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for key in [
        "CODEBUDDY_API_KEY",
        "CODEBUDDY_BASE_URL",
        "CODEBUDDY_MODEL",
        "OPENAI_BASE_URL",
        "OPENAI_API_KEY",
        "ANTHROPIC_BASE_URL",
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_AUTH_TOKEN",
    ] {
        cmd.env_remove(key);
    }
    let open_shim = install_macos_login_open_shim(&mut cmd);
    let mut child = cmd.spawn()?;
    let mut stdin = child.stdin.take();
    let opened = Arc::new(AtomicBool::new(false));
    if let Some(pipe) = child.stderr.take() {
        watch_login_output_mode(pipe, Arc::clone(&opened), false);
    }
    let (tx, rx) = mpsc::channel::<String>();
    if let Some(stdout) = child.stdout.take() {
        thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        if tx.send(line.trim().to_string()).is_err() {
                            break;
                        }
                    }
                }
            }
        });
    }
    if let Some(ref mut pipe) = stdin {
        for payload in [
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1,"clientInfo":{"name":"agent_doctor","version":"0"}}}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"authenticate","params":{"methodId":"internal"}}"#,
        ] {
            let _ = writeln!(pipe, "{payload}");
        }
        let _ = pipe.flush();
    }

    let logs_dir = codebuddy_dir.join("logs");
    let started = Instant::now();
    let mut authed = false;
    loop {
        drain_macos_login_open_shim(open_shim.as_ref(), &opened);
        if !opened.load(Ordering::SeqCst) {
            if let Some(url) = find_workbuddy_log_auth_url(&logs_dir, started_sys) {
                if !opened.swap(true, Ordering::SeqCst) {
                    let _ = crate::session_launch::open_url(&url);
                }
            }
        }
        while let Ok(line) = rx.try_recv() {
            let Ok(msg) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if msg.get("id").and_then(Value::as_u64) == Some(2) {
                if msg.get("error").is_none() {
                    authed = true;
                } else {
                    drop(stdin);
                    wait_for_login_exit(&mut child);
                    return Ok(false);
                }
            }
        }
        if authed || workbuddy_logs_show_signed_in_since(&logs_dir, Some(started_sys)) {
            drop(stdin);
            wait_for_login_exit(&mut child);
            return Ok(true);
        }
        if started.elapsed() > LOGIN_WAIT {
            drop(stdin);
            let _ = child.kill();
            let _ = child.wait();
            bail!("login timed out");
        }
        match child.try_wait() {
            Ok(Some(_)) => {
                drain_macos_login_open_shim(open_shim.as_ref(), &opened);
                return Ok(
                    authed || workbuddy_logs_show_signed_in_since(&logs_dir, Some(started_sys))
                );
            }
            Ok(None) => thread::sleep(Duration::from_millis(200)),
            Err(_) => return Ok(false),
        }
    }
}

pub(super) fn find_workbuddy_log_auth_url(logs_dir: &Path, since: SystemTime) -> Option<String> {
    for (modified, path) in sorted_workbuddy_logs_newest_first(logs_dir)
        .into_iter()
        .take(4)
    {
        if modified < since {
            break;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        for line in raw.lines().rev() {
            if let Some(idx) = line.find("Opening auth URL: ") {
                let tail = line[idx + "Opening auth URL: ".len()..].trim();
                if let Some(url) = login_url_at_end(tail) {
                    return Some(url);
                }
            }
        }
    }
    None
}

/// Combined stdout/stderr kept from one login child, for the failure message.
pub(super) type LoginOutputTail = Arc<std::sync::Mutex<String>>;

pub(super) fn spawn_zcode_login(
    launch: &crate::adapters::ZcodeHeadless,
    family: &str,
) -> Result<()> {
    let mut cmd = crate::adapters::zcode_headless_command(launch);
    crate::session_env::scrub_subscription_gateway_env(&mut cmd);
    cmd.current_dir(std::env::temp_dir())
        .arg("login")
        .arg(family)
        .arg("--no-browser")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let open_shim = install_macos_login_open_shim(&mut cmd);
    let mut child = cmd
        .spawn()
        .map_err(|error| anyhow::anyhow!("无法启动 ZCode 登录进程：{error}"))?;
    let output: LoginOutputTail = Arc::new(std::sync::Mutex::new(String::new()));
    let opened = Arc::new(AtomicBool::new(false));
    if let Some(pipe) = child.stdout.take() {
        watch_login_output_collected(pipe, Arc::clone(&opened), Arc::clone(&output));
    }
    if let Some(pipe) = child.stderr.take() {
        watch_login_output_collected(pipe, opened.clone(), Arc::clone(&output));
    }
    let started = Instant::now();
    loop {
        drain_macos_login_open_shim(open_shim.as_ref(), &opened);
        if zcode_logged_in() && !zcode_needs_family_sync(family) {
            wait_for_login_exit(&mut child);
            return Ok(());
        }
        if started.elapsed() > LOGIN_WAIT {
            let _ = child.kill();
            let _ = child.wait();
            bail!(
                "等了 {} 秒还没有完成网页确认。{}",
                LOGIN_WAIT.as_secs(),
                zcode_login_output_reason(&output)
            )
        }
        match child.try_wait() {
            Ok(Some(_)) => {
                drain_macos_login_open_shim(open_shim.as_ref(), &opened);
                if !zcode_logged_in() {
                    // Let the reader threads reach EOF so the tail is complete.
                    thread::sleep(Duration::from_millis(250));
                    bail!(
                        "ZCode 登录进程退出了，但没有登录成功。{}",
                        zcode_login_output_reason(&output)
                    )
                }
                return Ok(());
            }
            Ok(None) => thread::sleep(Duration::from_millis(200)),
            Err(_) => return Ok(()),
        }
    }
}

/// One short line the ZCode login tool printed, shown when a login stopped.
/// The printed authorize URL itself is never the reason, and an empty stream
/// (the process died before printing anything) stays empty so the UI can say so.
pub(super) fn zcode_login_output_reason(tail: &LoginOutputTail) -> String {
    let Ok(kept) = tail.lock() else {
        return String::new();
    };
    let text = kept.trim();
    if text.is_empty() {
        return "它没有留下任何输出。".to_string();
    }
    let without_urls: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.contains("https://"))
        .collect();
    let reason = if without_urls.is_empty() {
        text
    } else {
        &without_urls.join(" ")
    };
    let chars: Vec<char> = reason.chars().collect();
    if chars.len() > 200 {
        format!(
            "它最后输出：…{}",
            chars[chars.len() - 200..].iter().collect::<String>()
        )
    } else {
        format!("它最后输出：{reason}")
    }
}

/// Like [`watch_login_output_mode`] with `always_open_url`, and the whole
/// stream is also kept (tail only) for the failure message.
pub(super) fn watch_login_output_collected<R>(
    pipe: R,
    opened: Arc<AtomicBool>,
    tail: LoginOutputTail,
) where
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
            maybe_open_login_url_mode(&pending, &opened, false, true);
        }
        maybe_open_login_url_mode(&pending, &opened, true, true);
        if let Ok(mut kept) = tail.lock() {
            kept.push_str(&pending);
            let excess = kept.chars().count().saturating_sub(600);
            if excess > 0 {
                *kept = kept.chars().skip(excess).collect();
            }
        }
    });
}

pub(super) fn spawn_cli_login(binary: &Path) -> Result<()> {
    let bin_lower = binary
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let is_qoder = bin_lower.contains("qoder");
    let is_cursor = bin_lower == "agent" || bin_lower.contains("cursor");
    let qoder_dir = if bin_lower.contains("qoderclicn") {
        Some(home_join(".qoder-cn"))
    } else if is_qoder {
        Some(home_join(".qoder"))
    } else {
        None
    };

    let mut cmd = crate::exec::command_for_path(binary);
    cmd.arg("login")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if is_qoder {
        // Tell Qoder CLI to skip its silent `.catch(() => {})` opener so we open
        // the printed authorization URL deterministically once via `open_url`.
        cmd.env("BROWSER", "www-browser");
    }
    if is_cursor {
        // Cursor `agent login` honors `NO_OPEN_BROWSER` so `open_url` can route
        // directly to the user's everyday browser session instead of `chrome-cdp`.
        cmd.env("NO_OPEN_BROWSER", "1");
    }
    let open_shim = install_macos_login_open_shim(&mut cmd);
    let mut child = cmd.spawn()?;
    let opened = Arc::new(AtomicBool::new(false));
    let intercept_url = is_qoder || is_cursor;
    if let Some(pipe) = child.stdout.take() {
        watch_login_output_mode(pipe, Arc::clone(&opened), intercept_url);
    }
    if let Some(pipe) = child.stderr.take() {
        watch_login_output_mode(pipe, Arc::clone(&opened), intercept_url);
    }
    let started = Instant::now();
    loop {
        drain_macos_login_open_shim(open_shim.as_ref(), &opened);
        if let Some(ref dir) = qoder_dir {
            if qoder_dir_logged_in(dir) {
                wait_for_login_exit(&mut child);
                return Ok(());
            }
        }
        if is_cursor && cursor_logged_in() {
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
