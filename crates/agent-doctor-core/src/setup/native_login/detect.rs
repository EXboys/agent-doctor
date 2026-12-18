use super::*;

pub(super) fn qoder_dir_logged_in(dir: &Path) -> bool {
    qoder_auth_dir_has_user(&dir.join(".auth"))
        || read_json(&dir.join("auth.json")).is_some_and(|value| tokenish(&value))
}

/// `(desktop_logged_in, desktop_needs_sync)` for runtimes that have a companion desktop IDE.
pub(super) fn desktop_login_state(runtime_id: &str) -> (bool, bool) {
    match runtime_id {
        QODER_ID => match qoder_desktop_login_kind() {
            Some(QoderDesktopKind::Cn) => {
                let cn_cli_ready = crate::adapters::qoder_cn_cli_path().is_some()
                    && qoder_dir_logged_in(&home_join(".qoder-cn"));
                (true, !cn_cli_ready)
            }
            Some(QoderDesktopKind::Global) => {
                let global_cli_ready = qoder_dir_logged_in(&home_join(".qoder"));
                (true, !global_cli_ready)
            }
            None => (false, false),
        },
        CURSOR_ID => {
            let desktop = cursor_desktop_logged_in();
            (desktop, desktop && !cursor_logged_in())
        }
        WORKBUDDY_ID => {
            let desktop = workbuddy_desktop_logged_in();
            (desktop, desktop && !workbuddy_logged_in())
        }
        ZCODE_ID => {
            let desktop = zcode_desktop_logged_in();
            let cli_ready = zcode_logged_in() && !zcode_needs_family_sync(zcode_preferred_family());
            (desktop, desktop && !cli_ready)
        }
        _ => (false, false),
    }
}

pub(crate) fn qoder_desktop_login_kind() -> Option<QoderDesktopKind> {
    let mut bases = Vec::new();
    if using_test_home() {
        bases.push(home_join("Library/Application Support"));
        bases.push(home_join(".config"));
    } else {
        if let Some(cfg) = dirs::config_dir() {
            bases.push(cfg);
        }
        if let Some(local) = dirs::data_local_dir() {
            if !bases.contains(&local) {
                bases.push(local);
            }
        }
    }
    for base in &bases {
        for folder in ["QoderCN", "Qoder CN"] {
            let status_path = base
                .join(folder)
                .join("SharedClientCache")
                .join("cache")
                .join("status.json");
            if qoder_desktop_status_is_signed_in(&status_path) {
                return Some(QoderDesktopKind::Cn);
            }
        }
    }
    for base in &bases {
        for folder in ["Qoder", "Qoder IDE"] {
            let status_path = base
                .join(folder)
                .join("SharedClientCache")
                .join("cache")
                .join("status.json");
            if qoder_desktop_status_is_signed_in(&status_path) {
                return Some(QoderDesktopKind::Global);
            }
        }
    }
    None
}

pub(crate) fn qoder_desktop_status_is_signed_in(path: &Path) -> bool {
    read_json(path)
        .and_then(|value| value.get("logged_in").and_then(Value::as_bool))
        .unwrap_or(false)
}

pub(super) fn cursor_desktop_logged_in() -> bool {
    let mut dbs = Vec::new();
    if using_test_home() {
        dbs.push(home_join(
            "Library/Application Support/Cursor/User/globalStorage/state.vscdb",
        ));
    } else if let Some(cfg) = dirs::config_dir() {
        dbs.push(
            cfg.join("Cursor")
                .join("User")
                .join("globalStorage")
                .join("state.vscdb"),
        );
    }
    dbs.into_iter().any(|path| cursor_state_db_has_token(&path))
}

pub(crate) fn cursor_state_db_has_token(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let flags =
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let Ok(conn) = rusqlite::Connection::open_with_flags(path, flags) else {
        return false;
    };
    let _ = conn.busy_timeout(Duration::from_millis(200));
    conn.query_row(
        "SELECT 1 FROM ItemTable WHERE key = 'cursorAuth/accessToken' AND length(trim(value)) > 0 LIMIT 1",
        [],
        |_| Ok(true),
    )
    .unwrap_or(false)
}

pub(super) fn cli_logged_in(runtime_id: &str) -> bool {
    match runtime_id {
        QODER_ID => {
            let dir = if using_test_home() {
                home_join(".qoder")
            } else {
                crate::adapters::qoder_config_dir()
            };
            qoder_auth_dir_has_user(&dir.join(".auth"))
                || read_json(&dir.join("auth.json")).is_some_and(|value| tokenish(&value))
        }
        CURSOR_ID => cursor_logged_in(),
        WORKBUDDY_ID => workbuddy_logged_in(),
        ZCODE_ID => zcode_logged_in(),
        ANTIGRAVITY_ID => agy_logged_in(),
        DEEPSEEK_HARNESS_ID => dsh_logged_in(),
        _ => false,
    }
}

pub(super) fn cursor_logged_in() -> bool {
    if read_json(&home_join(".cursor/cli-config.json"))
        .is_some_and(|value| cursor_cli_config_is_signed_in(&value))
    {
        return true;
    }
    for path in cursor_auth_file_candidates() {
        if read_json(&path).is_some_and(|value| cursor_auth_file_is_signed_in(&value)) {
            return true;
        }
    }
    for env_key in ["CURSOR_API_KEY", "CURSOR_AUTH_TOKEN"] {
        if std::env::var(env_key).is_ok_and(|value| !value.trim().is_empty()) {
            return true;
        }
    }
    macos_keychain_has_cursor_auth()
}

pub(super) fn cursor_auth_file_candidates() -> Vec<PathBuf> {
    let mut paths = vec![
        home_join(".cursor/auth.json"),
        home_join(".config/cursor/auth.json"),
    ];
    if !using_test_home() {
        if let Some(cfg) = dirs::config_dir() {
            paths.push(cfg.join("Cursor").join("auth.json"));
            paths.push(cfg.join("cursor").join("auth.json"));
        }
    }
    paths
}

pub(crate) fn cursor_auth_file_is_signed_in(value: &Value) -> bool {
    tokenish(value) || nonempty_str(value.get("apiKey"))
}

pub(super) const WORKBUDDY_AUTH_MARKER: &str = ".agent-doctor-auth.json";
pub(super) const WORKBUDDY_SIGNOUT_MARKER: &str = ".agent-doctor-signed-out";

pub(super) fn workbuddy_desktop_logged_in() -> bool {
    let mut bases = Vec::new();
    if using_test_home() {
        bases.push(home_join("Library/Application Support"));
        bases.push(home_join(".config"));
    } else {
        if let Some(cfg) = dirs::config_dir() {
            bases.push(cfg);
        }
        if let Some(local) = dirs::data_local_dir() {
            if !bases.contains(&local) {
                bases.push(local);
            }
        }
    }
    for base in &bases {
        for folder in ["WorkBuddy", "WorkBuddy CN", "CodeBuddy"] {
            let status_path = base
                .join(folder)
                .join("SharedClientCache")
                .join("cache")
                .join("status.json");
            if qoder_desktop_status_is_signed_in(&status_path) {
                return true;
            }
            let vscdb = base
                .join(folder)
                .join("User")
                .join("globalStorage")
                .join("state.vscdb");
            if workbuddy_state_db_has_token(&vscdb) {
                return true;
            }
        }
    }
    false
}

pub(crate) fn workbuddy_state_db_has_token(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let flags =
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let Ok(conn) = rusqlite::Connection::open_with_flags(path, flags) else {
        return false;
    };
    let _ = conn.busy_timeout(Duration::from_millis(200));
    conn.query_row(
        "SELECT 1 FROM ItemTable WHERE (lower(key) LIKE '%codebuddy%auth%' OR lower(key) LIKE '%workbuddy%auth%' OR lower(key) LIKE '%tencent%auth%' OR key = 'cursorAuth/accessToken') AND length(trim(value)) > 2 AND trim(value) != '{}' AND trim(value) != '[]' LIMIT 1",
        [],
        |_| Ok(true),
    )
    .unwrap_or(false)
}

pub(super) fn record_workbuddy_login_marker(codebuddy_dir: &Path) {
    let _ = fs::create_dir_all(codebuddy_dir);
    let _ = fs::remove_file(codebuddy_dir.join(WORKBUDDY_SIGNOUT_MARKER));
    let _ = fs::write(
        codebuddy_dir.join(WORKBUDDY_AUTH_MARKER),
        r#"{"logged_in":true}"#,
    );
}

pub(super) fn workbuddy_logged_in() -> bool {
    let dir = home_join(".codebuddy");
    if read_json(&dir.join("auth.json")).is_some_and(|value| tokenish(&value))
        || read_json(&dir.join("credentials.json")).is_some_and(|value| tokenish(&value))
        || read_json(&dir.join(WORKBUDDY_AUTH_MARKER)).is_some_and(|value| {
            value
                .get("logged_in")
                .and_then(Value::as_bool)
                .unwrap_or(false)
        })
    {
        return true;
    }
    let signed_out_at = fs::metadata(dir.join(WORKBUDDY_SIGNOUT_MARKER))
        .and_then(|m| m.modified())
        .ok();
    workbuddy_logs_show_signed_in_since(&dir.join("logs"), signed_out_at)
}

/// CodeBuddy encrypts its `local_storage` entries and also creates an
/// `anonymous_*` session whenever `CODEBUDDY_API_KEY` runs. Scan recent startup
/// logs newest-first: skip pure `anonymous_*` API-key runs, stop false on an
/// explicit user sign-out, and return true when a real Tencent / WeChat user
/// (`uid=<id>`, not `<none>` and not `anonymous_*`) signed in after `since`.
pub(super) fn workbuddy_logs_show_signed_in_since(
    logs_dir: &Path,
    since: Option<SystemTime>,
) -> bool {
    let mut files = sorted_workbuddy_logs_newest_first(logs_dir);
    for (modified, path) in files.drain(..).take(24) {
        if since.is_some_and(|cutoff| modified <= cutoff) {
            break;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        match classify_workbuddy_log_text(&raw) {
            Some(true) => return true,
            Some(false) => return false,
            None => continue,
        }
    }
    false
}

pub(super) fn sorted_workbuddy_logs_newest_first(logs_dir: &Path) -> Vec<(SystemTime, PathBuf)> {
    let Ok(entries) = fs::read_dir(logs_dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let Ok(files) = fs::read_dir(&path) else {
                continue;
            };
            for file_entry in files.flatten() {
                let fpath = file_entry.path();
                if fpath.extension().and_then(|ext| ext.to_str()) == Some("log") {
                    if let Ok(modified) = file_entry.metadata().and_then(|m| m.modified()) {
                        out.push((modified, fpath));
                    }
                }
            }
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("log") {
            if let Ok(modified) = entry.metadata().and_then(|m| m.modified()) {
                out.push((modified, path));
            }
        }
    }
    out.sort_by_key(|entry| std::cmp::Reverse(entry.0));
    out
}

/// `Some(true)` = real user signed in; `Some(false)` = explicit sign-out;
/// `None` = neutral/anonymous API-key session only.
pub(super) fn classify_workbuddy_log_text(raw: &str) -> Option<bool> {
    let mut state: Option<bool> = None;
    for line in raw.lines() {
        if !line.contains("[AuthenticationManager]")
            && !line.contains("[AuthenticationSessionListener]")
        {
            continue;
        }
        if let Some(idx) = line.find("[auth_success:") {
            let rest = line[idx + "[auth_success:".len()..].trim_start();
            let uid = rest.split(']').next().unwrap_or("").trim();
            if is_real_workbuddy_uid(uid) {
                state = Some(true);
            }
            continue;
        }
        if let Some(idx) = line.find("uid=") {
            let rest = &line[idx + "uid=".len()..];
            let uid = rest.split_whitespace().next().unwrap_or("").trim();
            if line.contains("hasAccessToken=true") && is_real_workbuddy_uid(uid) {
                state = Some(true);
            }
            continue;
        }
        if line.contains("userId changed:")
            && line.ends_with("-> <empty>")
            && !line.contains("<init> -> <empty>")
        {
            state = Some(false);
        }
    }
    state
}

#[cfg(test)]
pub(crate) fn workbuddy_log_text_is_signed_in(raw: &str) -> bool {
    classify_workbuddy_log_text(raw) == Some(true)
}

pub(super) fn is_real_workbuddy_uid(uid: &str) -> bool {
    let trimmed = uid.trim();
    !trimmed.is_empty()
        && trimmed != "<none>"
        && trimmed != "<empty>"
        && !trimmed.starts_with("anonymous_")
}

pub(super) fn zcode_preferred_family() -> &'static str {
    if let Some(setting) = read_json(&home_join(".zcode/v2/setting.json")) {
        if let Some(domain) = setting.get("providerFamilyDomain").and_then(Value::as_str) {
            if domain.trim().eq_ignore_ascii_case("zai") {
                return "zai";
            }
            if domain.trim().eq_ignore_ascii_case("bigmodel") {
                return "bigmodel";
            }
        }
    }
    if let Some(creds) = read_json(&home_join(".zcode/v2/credentials.json")) {
        let has_cn = nonempty_str(creds.get("oauth:bigmodel:access_token"))
            || nonempty_str(creds.get("oauth:zaicn:access_token"))
            || nonempty_str(creds.get("oauth:zaicn:accesstoken"));
        if nonempty_str(creds.get("oauth:zai:access_token")) && !has_cn {
            return "zai";
        }
    }
    "bigmodel"
}

pub(super) fn zcode_needs_family_sync(preferred_family: &str) -> bool {
    let Some(creds) = read_json(&home_join(".zcode/v2/credentials.json")) else {
        return true;
    };
    let Some(map) = creds.as_object() else {
        return true;
    };
    // `zcode login <family>` saves the identity as `account-provider:<family>`,
    // while the desktop registry saves `account-provider:account:<family>-<plan>`.
    let cli_key = format!("account-provider:{preferred_family}:identity");
    let desktop_prefix = format!("account-provider:account:{preferred_family}-");
    let has_family_identity = map.iter().any(|(k, v)| {
        if !nonempty_str(Some(v)) {
            return false;
        }
        k == &cli_key
            || (k.starts_with(&desktop_prefix)
                && k.ends_with(":identity")
                && !k.ends_with("-start-plan:identity"))
    });
    !has_family_identity
}

pub(super) fn zcode_logged_in() -> bool {
    read_json(&home_join(".zcode/v2/credentials.json"))
        .is_some_and(|value| zcode_cli_credentials_are_signed_in(&value))
}

pub(super) fn zcode_desktop_logged_in() -> bool {
    read_json(&home_join(".zcode/v2/credentials.json"))
        .is_some_and(|value| zcode_credentials_are_signed_in(&value))
}

pub(crate) fn zcode_cli_credentials_are_signed_in(value: &Value) -> bool {
    let Some(map) = value.as_object() else {
        return false;
    };
    map.iter().any(|(key, val)| {
        key.starts_with("account-provider:")
            && key.ends_with(":identity")
            && !key.ends_with("-start-plan:identity")
            && nonempty_str(Some(val))
    })
}

pub(crate) fn zcode_credentials_are_signed_in(value: &Value) -> bool {
    let Some(map) = value.as_object() else {
        return false;
    };
    if nonempty_str(map.get("zcodejwttoken")) {
        return true;
    }
    if map.iter().any(|(key, val)| {
        key.starts_with("oauth:")
            && (key.ends_with(":access_token") || key.ends_with(":accesstoken"))
            && nonempty_str(Some(val))
    }) {
        return true;
    }
    zcode_cli_credentials_are_signed_in(value)
}

pub(super) fn dsh_logged_in() -> bool {
    let path = if using_test_home() {
        home_join(".dsh/.credentials.yaml")
    } else {
        crate::adapters::DeepSeekHarnessAdapter::credentials_path()
    };
    let Ok(raw) = fs::read_to_string(path) else {
        return false;
    };
    dsh_credentials_are_signed_in(&raw)
}

pub(crate) fn dsh_credentials_are_signed_in(raw: &str) -> bool {
    let Ok(value) = serde_yaml::from_str::<serde_yaml::Value>(raw) else {
        return false;
    };
    yaml_has_auth_token(&value)
}

pub(super) fn yaml_has_auth_token(value: &serde_yaml::Value) -> bool {
    match value {
        serde_yaml::Value::Mapping(map) => map.iter().any(|(k, v)| {
            let key = k.as_str().unwrap_or("");
            if matches!(
                key,
                "access_token"
                    | "accessToken"
                    | "token"
                    | "refresh_token"
                    | "refreshToken"
                    | "apiKey"
                    | "api_key"
                    | "DEEPSEEK_API_KEY"
            ) {
                v.as_str().is_some_and(|s| !s.trim().is_empty())
            } else {
                yaml_has_auth_token(v)
            }
        }),
        serde_yaml::Value::Sequence(items) => items.iter().any(yaml_has_auth_token),
        _ => false,
    }
}

pub(super) fn using_test_home() -> bool {
    dirs::home_dir().as_deref() != Some(crate::adapters::util::home_dir().as_path())
}

pub(crate) fn qoder_auth_dir_has_user(auth_dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(auth_dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let is_user_record = name == "user" || name.starts_with("user.");
        is_user_record
            && entry
                .metadata()
                .is_ok_and(|meta| meta.is_file() && meta.len() > 0)
    })
}

pub(super) fn tokenish(value: &Value) -> bool {
    nonempty_str(value.get("access_token"))
        || nonempty_str(value.get("accessToken"))
        || nonempty_str(value.get("token"))
        || nonempty_str(value.get("refresh_token"))
        || value.get("tokens").is_some()
}

pub(super) fn nonempty_str(value: Option<&Value>) -> bool {
    value
        .and_then(Value::as_str)
        .is_some_and(|text| !text.trim().is_empty())
}

pub(crate) fn cursor_cli_config_is_signed_in(value: &Value) -> bool {
    nonempty_str(value.get("accessToken"))
        || nonempty_str(value.get("authToken"))
        || value.get("auth").is_some_and(|auth| {
            nonempty_str(auth.get("accessToken")) || nonempty_str(auth.get("token"))
        })
}
