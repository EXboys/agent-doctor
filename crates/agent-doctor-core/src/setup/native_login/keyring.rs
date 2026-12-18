use super::*;

#[cfg(all(any(target_os = "macos", target_os = "windows"), not(test)))]
pub(super) fn keychain_cache(
) -> &'static std::sync::Mutex<std::collections::HashMap<String, (Instant, bool)>> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<String, (Instant, bool)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

#[cfg(all(any(target_os = "macos", target_os = "windows"), not(test)))]
pub(super) fn clear_macos_keychain_cache() {
    if let Ok(mut guard) = keychain_cache().lock() {
        guard.clear();
    }
}

#[cfg(not(all(any(target_os = "macos", target_os = "windows"), not(test))))]
pub(super) fn clear_macos_keychain_cache() {}

#[cfg(all(target_os = "macos", not(test)))]
pub(super) fn macos_keychain_item_exists(service: &str, account: Option<&str>) -> bool {
    let key = format!("{service}\0{}", account.unwrap_or(""));
    let cache = keychain_cache();
    if let Ok(guard) = cache.lock() {
        if let Some((at, present)) = guard.get(&key) {
            if at.elapsed() < Duration::from_secs(5) {
                return *present;
            }
        }
    }
    let mut cmd = std::process::Command::new("security"); // raw-spawn-ok
    cmd.arg("find-generic-password").arg("-s").arg(service);
    if let Some(acc) = account {
        cmd.arg("-a").arg(acc);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let present = cmd.status().is_ok_and(|s| s.success());
    if let Ok(mut guard) = cache.lock() {
        guard.insert(key, (Instant::now(), present));
    }
    present
}

#[cfg(not(all(target_os = "macos", not(test))))]
pub(super) fn macos_keychain_item_exists(_service: &str, _account: Option<&str>) -> bool {
    false
}

pub(super) fn macos_keychain_has_claude_oauth() -> bool {
    !using_test_home() && macos_keychain_item_exists("Claude Code-credentials", None)
}

pub(super) fn macos_keychain_has_cursor_auth() -> bool {
    !using_test_home()
        && (macos_keychain_item_exists("cursor-access-token", Some("cursor-user"))
            || macos_keychain_item_exists("cursor-api-key", Some("cursor-user")))
}

/// The CLI stores the Google login in the OS keyring under this service and account.
/// Presence is enough. The secret itself is never read.
pub(super) const AGY_KEYRING_SERVICE: &str = "gemini";
pub(super) const AGY_KEYRING_ACCOUNT: &str = "antigravity";

pub(super) fn agy_test_login_marker() -> PathBuf {
    home_join(".gemini/antigravity-cli/auth-present")
}

pub(super) fn agy_logged_in() -> bool {
    if using_test_home() {
        return agy_test_login_marker().is_file();
    }
    agy_keyring_present()
}

#[cfg(all(target_os = "macos", not(test)))]
pub(super) fn agy_keyring_present() -> bool {
    macos_keychain_item_exists(AGY_KEYRING_SERVICE, Some(AGY_KEYRING_ACCOUNT))
}

#[cfg(any(not(target_os = "macos"), test))]
pub(super) fn agy_keyring_present() -> bool {
    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("secret-tool") // raw-spawn-ok
            .args([
                "lookup",
                "service",
                AGY_KEYRING_SERVICE,
                "username",
                AGY_KEYRING_ACCOUNT,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }
    #[cfg(target_os = "windows")]
    {
        #[cfg(not(test))]
        {
            let key = format!("{AGY_KEYRING_SERVICE}:{AGY_KEYRING_ACCOUNT}");
            let cache = keychain_cache();
            if let Ok(guard) = cache.lock() {
                if let Some((at, present)) = guard.get(&key) {
                    if at.elapsed() < Duration::from_secs(5) {
                        return *present;
                    }
                }
            }
            let present = windows_cmdkey_has_agy();
            if let Ok(mut guard) = cache.lock() {
                guard.insert(key, (Instant::now(), present));
            }
            present
        }
        #[cfg(test)]
        {
            windows_cmdkey_has_agy()
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    false
}

#[cfg(target_os = "windows")]
pub(super) fn windows_cmdkey_has_agy() -> bool {
    let Ok(output) =
        crate::exec::run_output("cmdkey", &["/list"], crate::exec::SHORT_PROBE_TIMEOUT)
    else {
        return false;
    };
    let text = String::from_utf8_lossy(&output.stdout).to_ascii_lowercase();
    text.contains(AGY_KEYRING_SERVICE) && text.contains(AGY_KEYRING_ACCOUNT)
}

pub(super) fn forget_agy_keyring() {
    clear_macos_keychain_cache();
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("security") // raw-spawn-ok
            .args([
                "delete-generic-password",
                "-s",
                AGY_KEYRING_SERVICE,
                "-a",
                AGY_KEYRING_ACCOUNT,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(target_os = "linux")]
    {
        let _ = std::process::Command::new("secret-tool") // raw-spawn-ok
            .args([
                "clear",
                "service",
                AGY_KEYRING_SERVICE,
                "username",
                AGY_KEYRING_ACCOUNT,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(target_os = "windows")]
    {
        let _ = crate::exec::run_output(
            "cmdkey",
            &["/delete:gemini:antigravity"],
            crate::exec::SHORT_PROBE_TIMEOUT,
        );
    }
}
