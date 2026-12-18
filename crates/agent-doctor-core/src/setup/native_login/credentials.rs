use super::*;

pub(super) fn read_json(path: &Path) -> Option<Value> {
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

pub(crate) fn codex_auth_is_chatgpt(value: &Value) -> bool {
    let mode = value.get("auth_mode").and_then(Value::as_str).unwrap_or("");
    if mode.eq_ignore_ascii_case("chatgpt") {
        return true;
    }
    value.get("tokens").is_some()
        || value.get("refresh_token").is_some()
        || value.get("access_token").is_some()
}

pub(crate) fn claude_credentials_are_oauth(value: &Value) -> bool {
    value.get("claudeAiOauth").is_some()
        || value.get("accessToken").is_some()
        || value.get("access_token").is_some()
}

pub(crate) fn account_row_visible(
    using_subscription: bool,
    _reachable: bool,
    installed: bool,
) -> bool {
    using_subscription || installed
}

pub(super) fn release_provider_override(
    runtime_id: &str,
    models: Option<&crate::setup::AccountModelList>,
) -> Result<()> {
    let allowed = models.map(|list| list.models.as_slice()).unwrap_or(&[]);
    if runtime_id == CODEX_ID {
        let paths = known_codex_subscription_config_paths();
        for path in &paths {
            if path.exists() {
                let _ = backup_file(path)?;
                let _ = strip_codex_project_denied_provider_keys(path);
            }
        }
        // A model the account listed stays. Anything else is removed.
        align_codex_subscription_configs(&paths, None, allowed)?;
        return Ok(());
    }
    for dir in known_claude_subscription_dirs() {
        for path in crate::setup::merge::claude_subscription_settings_paths(&dir) {
            if path.exists() {
                let _ = backup_file(&path)?;
            }
        }
        // A settings file that cannot be read is left as it is. Sending later
        // stops instead of replacing it with an empty file.
        repair_claude_subscription_configs(&dir, None, allowed)?;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn strip_claude_provider_keys(root: &mut Value) {
    let Some(object) = root.as_object_mut() else {
        return;
    };
    object.remove("anthropicBaseUrl");
    let Some(env) = object.get_mut("env").and_then(Value::as_object_mut) else {
        return;
    };
    for key in [
        "ANTHROPIC_BASE_URL",
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_AUTH_TOKEN",
    ] {
        env.remove(key);
    }
}

pub(crate) fn codex_chatgpt_stash_path() -> Option<PathBuf> {
    stash_path()
}

pub(super) fn stash_path() -> Option<PathBuf> {
    if using_test_home() {
        return Some(home_join(".agent-doctor/codex-chatgpt-auth.json"));
    }
    crate::store::agent_doctor_config_dir().map(|dir| dir.join("codex-chatgpt-auth.json"))
}

pub(super) fn stash_codex_auth() {
    let Some(dest) = stash_path() else {
        return;
    };
    let src = home_join(".codex/auth.json");
    let Ok(raw) = fs::read_to_string(&src) else {
        return;
    };
    let Ok(value) = serde_json::from_str::<Value>(&raw) else {
        return;
    };
    if !codex_auth_is_chatgpt(&value) {
        return;
    }
    if let Some(parent) = dest.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Err(error) = fs::write(&dest, raw) {
        eprintln!(
            "! could not stash the Codex login into {}: {error}",
            dest.display()
        );
    }
}

pub(super) fn forget_saved_login(runtime_id: &str) {
    if !using_test_home() {
        if let Ok(store) = open_settings_store() {
            let _ = store.set_meta(&format!("native_models:{runtime_id}"), "{}");
        }
    }
    match runtime_id {
        CODEX_ID => {
            let _ = fs::remove_file(home_join(".codex/auth.json"));
            if let Some(path) = stash_path() {
                let _ = fs::remove_file(path);
            }
            if !using_test_home() {
                let _ = clear_codex_chatgpt_auth_for_gateway();
            }
        }
        CLAUDE_ID => {
            let _ = fs::remove_file(home_join(".claude/.credentials.json"));
            if !using_test_home() {
                if let Some(bin) = discover_binary("claude").binary_path {
                    let _ = crate::exec::command_for_path(&bin)
                        .args(["auth", "logout"])
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status();
                }
                clear_macos_keychain_cache();
            }
        }
        QODER_ID => {
            for folder in [".qoder", ".qoder-cn"] {
                let dir = home_join(folder);
                let _ = fs::remove_file(dir.join("auth.json"));
                clear_qoder_auth_dir(&dir.join(".auth"));
            }
        }
        CURSOR_ID => {
            for path in cursor_auth_file_candidates() {
                let _ = fs::remove_file(path);
            }
            if !using_test_home() {
                if let Some(bin) = crate::adapters::cursor_cli_path() {
                    let _ = crate::exec::command_for_path(&bin)
                        .arg("logout")
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status();
                }
                clear_macos_keychain_cache();
            }
        }
        WORKBUDDY_ID => {
            let dir = home_join(".codebuddy");
            let _ = fs::remove_file(dir.join("auth.json"));
            let _ = fs::remove_file(dir.join("credentials.json"));
            let _ = fs::remove_file(dir.join(WORKBUDDY_AUTH_MARKER));
            clear_workbuddy_local_storage(&dir.join("local_storage"));
            let _ = fs::create_dir_all(&dir);
            let _ = fs::write(dir.join(WORKBUDDY_SIGNOUT_MARKER), "signed-out");
        }
        ANTIGRAVITY_ID => {
            let _ = fs::remove_file(agy_test_login_marker());
            if !using_test_home() {
                forget_agy_keyring();
                clear_macos_keychain_cache();
            }
        }
        ZCODE_ID => {
            if !using_test_home() {
                if let Some(launch) = crate::adapters::locate_zcode_headless() {
                    let mut cmd = crate::adapters::zcode_headless_command(&launch);
                    let _ = cmd
                        .arg("logout")
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status();
                }
            }
            scrub_zcode_credentials_file(&home_join(".zcode/v2/credentials.json"));
        }
        _ => {}
    }
}

pub(super) fn clear_workbuddy_local_storage(storage_dir: &Path) {
    let Ok(entries) = fs::read_dir(storage_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            let _ = fs::remove_file(path);
        }
    }
}

pub(crate) fn scrub_zcode_credentials_file(path: &Path) {
    let Ok(raw) = fs::read_to_string(path) else {
        return;
    };
    let Ok(mut value) = serde_json::from_str::<Value>(&raw) else {
        return;
    };
    let Some(map) = value.as_object_mut() else {
        return;
    };
    map.retain(|key, _| {
        key != "zcodejwttoken"
            && !key.starts_with("oauth:")
            && !key.starts_with("account-provider:")
    });
    if let Ok(serialized) = serde_json::to_string_pretty(&value) {
        let _ = fs::write(path, serialized);
    }
}

pub(crate) fn clear_qoder_auth_dir(auth_dir: &Path) {
    let Ok(entries) = fs::read_dir(auth_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name == "user" || name.starts_with("user.") {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Replace a project Codex home's account file with the signed-in ChatGPT auth
/// from `~/.codex/auth.json` (or the stashed copy when a personal gateway is active).
pub(crate) fn publish_codex_subscription_auth(codex_home: Option<&Path>) {
    let global_auth = home_join(".codex/auth.json");
    let global_has_chatgpt =
        read_json(&global_auth).is_some_and(|value| codex_auth_is_chatgpt(&value));
    let src = if global_has_chatgpt {
        global_auth.clone()
    } else if let Some(stash) =
        stash_path().filter(|p| read_json(p).is_some_and(|value| codex_auth_is_chatgpt(&value)))
    {
        stash
    } else {
        global_auth.clone()
    };
    if let Some(home) = codex_home {
        copy_chatgpt_auth_file(&src, home);
    } else if !global_has_chatgpt {
        restore_codex_auth();
    }
    let Ok(doc) = crate::workspace::load_workspaces() else {
        return;
    };
    for entry in doc.workspaces.values() {
        copy_chatgpt_auth_file(&src, &entry.codex_home);
    }
}

pub(crate) fn copy_chatgpt_auth_file(src: &Path, dest_home: &Path) -> bool {
    let Some(src_home) = src.parent() else {
        return false;
    };
    if crate::workspace::path::paths_equal(src_home, dest_home) {
        return false;
    }
    let Ok(raw) = fs::read_to_string(src) else {
        return false;
    };
    let Ok(value) = serde_json::from_str::<Value>(&raw) else {
        return false;
    };
    if !codex_auth_is_chatgpt(&value) {
        return false;
    }
    if fs::create_dir_all(dest_home).is_err() {
        return false;
    }
    fs::write(dest_home.join("auth.json"), raw).is_ok()
}

pub(super) fn restore_codex_auth() {
    let Some(src) = stash_path() else {
        return;
    };
    if !src.exists() {
        return;
    }
    let dest = home_join(".codex/auth.json");
    if read_json(&dest)
        .map(|value| codex_auth_is_chatgpt(&value))
        .unwrap_or(false)
    {
        return;
    }
    if let Some(parent) = dest.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Err(error) = fs::copy(&src, &dest) {
        eprintln!(
            "! could not restore the Codex login into {}: {error}",
            dest.display()
        );
    }
}
