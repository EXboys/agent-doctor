use super::*;

pub(super) fn extra_account_runtime_installed(runtime_id: &str) -> bool {
    match runtime_id {
        ZCODE_ID => crate::adapters::locate_zcode_headless().is_some(),
        DEEPSEEK_HARNESS_ID => discover_binary(crate::adapters::DEEPSEEK_HARNESS_CLI)
            .binary_path
            .is_some(),
        _ => false,
    }
}

pub(super) fn finish_subscription(runtime_id: &str) -> Result<()> {
    let models = crate::setup::refresh_account_models(runtime_id).ok();
    release_provider_override(runtime_id, models.as_ref())
}

pub(super) fn known_runtime(runtime_id: &str) -> Result<&'static str> {
    match runtime_id {
        CODEX_ID => Ok(CODEX_ID),
        CLAUDE_ID => Ok(CLAUDE_ID),
        QODER_ID => Ok(QODER_ID),
        CURSOR_ID => Ok(CURSOR_ID),
        WORKBUDDY_ID => Ok(WORKBUDDY_ID),
        ZCODE_ID => Ok(ZCODE_ID),
        ANTIGRAVITY_ID => Ok(ANTIGRAVITY_ID),
        other => bail!("subscription login is only for an official command line, not {other}"),
    }
}

pub(super) fn cli_binary(runtime_id: &str) -> Option<PathBuf> {
    match runtime_id {
        QODER_ID => crate::adapters::qoder_cli_path(),
        CURSOR_ID => crate::adapters::cursor_cli_path(),
        WORKBUDDY_ID => crate::adapters::workbuddy_cli_path(),
        ANTIGRAVITY_ID => crate::adapters::agy_cli_path(),
        _ => None,
    }
}

pub(super) fn use_cli_subscription(
    runtime_id: &str,
    provider_name: String,
) -> Result<NativeAccountSwitch> {
    match runtime_id {
        QODER_ID => return use_qoder_subscription(provider_name),
        WORKBUDDY_ID => return use_workbuddy_subscription(provider_name),
        ZCODE_ID => return use_zcode_subscription(provider_name),
        _ => {}
    }
    let Some(binary) = cli_binary(runtime_id) else {
        return Ok(switch(runtime_id, false, "missing_tool", provider_name));
    };
    if cli_logged_in(runtime_id) {
        let _ = crate::setup::refresh_account_models(runtime_id);
        write_mode(runtime_id, MODE_SUBSCRIPTION)?;
        return Ok(switch(runtime_id, true, "using", provider_name));
    }
    let _ = spawn_cli_login(&binary);
    if cli_logged_in(runtime_id) {
        let _ = crate::setup::refresh_account_models(runtime_id);
        write_mode(runtime_id, MODE_SUBSCRIPTION)?;
        return Ok(switch(runtime_id, true, "using", provider_name));
    }
    Ok(switch(runtime_id, false, "login_incomplete", provider_name))
}

pub(super) fn use_workbuddy_subscription(provider_name: String) -> Result<NativeAccountSwitch> {
    let Some(binary) = crate::adapters::workbuddy_cli_path() else {
        return Ok(switch(WORKBUDDY_ID, false, "missing_tool", provider_name));
    };
    let codebuddy_dir = home_join(".codebuddy");
    let _ = crate::setup::merge::clear_workbuddy_provider_override_in_dir(&codebuddy_dir);
    if workbuddy_logged_in() {
        let _ = crate::setup::refresh_account_models(WORKBUDDY_ID);
        write_mode(WORKBUDDY_ID, MODE_SUBSCRIPTION)?;
        return Ok(switch(WORKBUDDY_ID, true, "using", provider_name));
    }
    let ok = spawn_workbuddy_acp_login(&binary, &codebuddy_dir).unwrap_or(false);
    if ok || workbuddy_logged_in() {
        record_workbuddy_login_marker(&codebuddy_dir);
        let _ = crate::setup::refresh_account_models(WORKBUDDY_ID);
        write_mode(WORKBUDDY_ID, MODE_SUBSCRIPTION)?;
        return Ok(switch(WORKBUDDY_ID, true, "using", provider_name));
    }
    Ok(switch(
        WORKBUDDY_ID,
        false,
        "login_incomplete",
        provider_name,
    ))
}

pub(super) fn use_zcode_subscription(provider_name: String) -> Result<NativeAccountSwitch> {
    let Some(launch) = crate::adapters::locate_zcode_headless() else {
        return Ok(switch(ZCODE_ID, false, "missing_tool", provider_name));
    };
    let family = zcode_preferred_family();
    if zcode_logged_in() && !zcode_needs_family_sync(family) {
        let _ = crate::setup::refresh_account_models(ZCODE_ID);
        write_mode(ZCODE_ID, MODE_SUBSCRIPTION)?;
        return Ok(switch(ZCODE_ID, true, "using", provider_name));
    }
    let login = spawn_zcode_login(&launch, family);
    if zcode_logged_in() {
        let _ = crate::setup::refresh_account_models(ZCODE_ID);
        write_mode(ZCODE_ID, MODE_SUBSCRIPTION)?;
        return Ok(switch(ZCODE_ID, true, "using", provider_name));
    }
    let detail = login
        .err()
        .map(|error| error.to_string())
        .unwrap_or_default();
    Ok(switch_detail(
        ZCODE_ID,
        false,
        "login_incomplete",
        provider_name,
        detail,
    ))
}

pub(super) fn agy_url_is_gemini_api(url: &str) -> bool {
    url.to_ascii_lowercase()
        .contains("generativelanguage.googleapis.com")
}

pub(super) fn agy_url_is_vertex(url: &str) -> bool {
    url.to_ascii_lowercase()
        .contains("aiplatform.googleapis.com")
}

/// One Google login on this computer. The command is `agy acp --login`.
pub(super) fn use_agy_subscription(provider_name: String) -> Result<NativeAccountSwitch> {
    let Some(binary) = crate::adapters::agy_cli_path() else {
        return Ok(switch(ANTIGRAVITY_ID, false, "missing_tool", provider_name));
    };
    crate::adapters::disable_gemini_key_provider();
    if agy_logged_in() {
        write_mode(ANTIGRAVITY_ID, MODE_SUBSCRIPTION)?;
        return Ok(switch(ANTIGRAVITY_ID, true, "using", provider_name));
    }
    let _ = spawn_agy_login(&binary);
    if agy_logged_in() {
        write_mode(ANTIGRAVITY_ID, MODE_SUBSCRIPTION)?;
        return Ok(switch(ANTIGRAVITY_ID, true, "using", provider_name));
    }
    Ok(switch(
        ANTIGRAVITY_ID,
        false,
        "login_incomplete",
        provider_name,
    ))
}

pub(super) fn spawn_agy_login(binary: &Path) -> Result<()> {
    let mut cmd = crate::exec::command_for_path(binary);
    cmd.args(["acp", "--login"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let open_shim = install_macos_login_open_shim(&mut cmd);
    let mut child = cmd.spawn()?;
    let opened = Arc::new(AtomicBool::new(false));
    if let Some(pipe) = child.stdout.take() {
        watch_login_output_mode(pipe, Arc::clone(&opened), true);
    }
    if let Some(pipe) = child.stderr.take() {
        watch_login_output_mode(pipe, Arc::clone(&opened), true);
    }
    let started = Instant::now();
    loop {
        drain_macos_login_open_shim(open_shim.as_ref(), &opened);
        clear_macos_keychain_cache();
        if agy_logged_in() {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QoderDesktopKind {
    Cn,
    Global,
}

pub(super) fn use_qoder_subscription(provider_name: String) -> Result<NativeAccountSwitch> {
    let desktop_kind = qoder_desktop_login_kind();
    // When the user's Qoder CN desktop IDE is signed in, align the CLI to `qoderclicn`
    // (installing it automatically if only global `qodercli` was present) so browser
    // authorization reuses their signed-in `qoder.com.cn` session in one click. Never
    // fall back to global `qodercli` here — signing into `qoder.com` would leave the
    // CN account unsynced.
    let (binary, config_dir) = if desktop_kind == Some(QoderDesktopKind::Cn) {
        if crate::adapters::qoder_cn_cli_path().is_none() {
            let _ = install_qoder_cn_cli();
        }
        let Some(bin) = crate::adapters::qoder_cn_cli_path() else {
            return Ok(switch(QODER_ID, false, "missing_tool", provider_name));
        };
        (bin, home_join(".qoder-cn"))
    } else {
        let Some(bin) = crate::adapters::qoder_cli_path() else {
            return Ok(switch(QODER_ID, false, "missing_tool", provider_name));
        };
        (bin, crate::adapters::qoder_config_dir())
    };
    let _ = crate::setup::merge::clear_qoder_provider_override_in_dir(&config_dir);
    if qoder_dir_logged_in(&config_dir) {
        let _ = crate::setup::refresh_account_models(QODER_ID);
        write_mode(QODER_ID, MODE_SUBSCRIPTION)?;
        return Ok(switch(QODER_ID, true, "using", provider_name));
    }
    let _ = spawn_cli_login(&binary);
    if qoder_dir_logged_in(&config_dir) {
        let _ = crate::setup::refresh_account_models(QODER_ID);
        write_mode(QODER_ID, MODE_SUBSCRIPTION)?;
        return Ok(switch(QODER_ID, true, "using", provider_name));
    }
    Ok(switch(QODER_ID, false, "login_incomplete", provider_name))
}

pub(super) fn install_qoder_cn_cli() -> Result<()> {
    // Prefer the lightweight `@qodercn-ai/qoderclicn` npm bundle (~35 MB JS bundle vs
    // ~70 MB Bun archive on `static.qoder.com.cn`, which often crawls or times out when
    // TUN proxies are active). Try npmjs first, then npmmirror, then the official script.
    let npm_name = if cfg!(windows) { "npm.cmd" } else { "npm" };
    if let Some(npm) = crate::adapters::util::find_binary(npm_name) {
        for registry in [
            "https://registry.npmjs.org",
            "https://registry.npmmirror.com",
        ] {
            let _ = crate::exec::command_for_path(&npm)
                .args([
                    "install",
                    "-g",
                    "@qodercn-ai/qoderclicn@latest",
                    "--omit=optional",
                    "--no-audit",
                    "--no-fund",
                    &format!("--registry={registry}"),
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            crate::adapters::refresh_managed_runtime_path();
            if crate::adapters::qoder_cn_cli_path().is_some() {
                return Ok(());
            }
        }
    }

    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(60))
        .connect_timeout(Duration::from_secs(10))
        .build()?;
    #[cfg(windows)]
    {
        let script = client
            .get("https://static.qoder.com.cn/qoder-cli-cn/install.ps1")
            .send()?
            .error_for_status()?
            .text()?;
        let dir = tempfile::tempdir()?;
        let script_path = dir.path().join("install-qoderclicn.ps1");
        fs::write(&script_path, script)?;
        let mut cmd = crate::exec::command_for_path(Path::new("powershell"));
        for key in [
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "ALL_PROXY",
            "http_proxy",
            "https_proxy",
            "all_proxy",
        ] {
            cmd.env_remove(key);
        }
        let _ = cmd
            .env("NO_PROXY", "*")
            .args([
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
                &script_path.to_string_lossy(),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(not(windows))]
    {
        let script = client
            .get("https://static.qoder.com.cn/qoder-cli-cn/install.sh")
            .send()?
            .error_for_status()?
            .text()?;
        let dir = tempfile::tempdir()?;
        let script_path = dir.path().join("install-qoderclicn.sh");
        fs::write(&script_path, script)?;
        let mut cmd = crate::exec::command_for_path(Path::new("bash"));
        for key in [
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "ALL_PROXY",
            "http_proxy",
            "https_proxy",
            "all_proxy",
        ] {
            cmd.env_remove(key);
        }
        let _ = cmd
            .env("NO_PROXY", "*")
            .arg(&script_path)
            .arg("--skip-path")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    crate::adapters::refresh_managed_runtime_path();
    Ok(())
}
