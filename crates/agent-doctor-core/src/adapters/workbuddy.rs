use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::time::Duration;

use crate::adapter::{AdapterDiscovery, RuntimeAdapter, RuntimeProfile};
use crate::adapters::util::{
    desktop_app_candidates, desktop_app_path, discovery_from_cli, discovery_present, find_binary,
    home_join, profile_from_config_paths, DesktopAppSpec,
};

pub struct WorkbuddyAdapter;

const DESKTOP_APP: DesktopAppSpec = DesktopAppSpec {
    macos_apps: &["WorkBuddy.app"],
    windows_local: &[
        "Programs/WorkBuddy/WorkBuddy.exe",
        "Programs/workbuddy/WorkBuddy.exe",
    ],
    windows_machine: &["WorkBuddy/WorkBuddy.exe"],
    linux_paths: &[],
};

const DESKTOP_REQUIRED: bool = cfg!(any(target_os = "macos", target_os = "windows"));

/// The official WorkBuddy command line (`codebuddy`). The desktop app is not this binary.
pub fn workbuddy_cli_path() -> Option<PathBuf> {
    if let Some(path) = find_binary("codebuddy") {
        if is_executable_file(&path) {
            return Some(path);
        }
    }
    let unix_home = home_join(".codebuddy/bin/codebuddy");
    if is_executable_file(&unix_home) {
        return Some(unix_home);
    }
    let win_home = home_join("AppData/Local/codebuddy/bin/codebuddy.exe");
    if is_executable_file(&win_home) {
        return Some(win_home);
    }
    versioned_codebuddy_cli_path()
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn versioned_codebuddy_cli_path() -> Option<PathBuf> {
    let mut best: Option<((u64, u64, u64, String), PathBuf)> = None;
    for (versions_dir, bin_name) in [
        (home_join(".local/share/codebuddy/versions"), "codebuddy"),
        (
            home_join("AppData/Local/codebuddy/versions"),
            "codebuddy.exe",
        ),
    ] {
        let Ok(entries) = std::fs::read_dir(&versions_dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let dir = entry.path();
            if !dir.is_dir() {
                continue;
            }
            let candidate = dir.join(bin_name);
            if !is_executable_file(&candidate) {
                continue;
            }
            let ver = entry.file_name().to_string_lossy().into_owned();
            let key = parse_version_key(&ver);
            if best.as_ref().map_or(true, |(cur, _)| key > *cur) {
                best = Some((key, candidate));
            }
        }
    }
    best.map(|(_, path)| path)
}

/// Non-empty WorkBuddy CLI binaries on Unix that exist on disk but are missing
/// execute permission (e.g., left behind by an interrupted self-update).
pub fn workbuddy_non_executable_cli_paths() -> Vec<PathBuf> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let is_non_exec_file = |path: &Path| {
            std::fs::metadata(path).is_ok_and(|meta| {
                meta.is_file() && meta.len() > 0 && (meta.permissions().mode() & 0o111 == 0)
            })
        };

        let mut versioned: Vec<((u64, u64, u64, String), PathBuf)> = Vec::new();
        let versions_dir = home_join(".local/share/codebuddy/versions");
        if let Ok(entries) = std::fs::read_dir(&versions_dir) {
            for entry in entries.flatten() {
                let dir = entry.path();
                if !dir.is_dir() {
                    continue;
                }
                let candidate = dir.join("codebuddy");
                if is_non_exec_file(&candidate) {
                    let ver = entry.file_name().to_string_lossy().into_owned();
                    versioned.push((parse_version_key(&ver), candidate));
                }
            }
        }
        versioned.sort_by(|a, b| b.0.cmp(&a.0));

        let mut out: Vec<PathBuf> = versioned.into_iter().map(|(_, path)| path).collect();
        let unix_home = home_join(".codebuddy/bin/codebuddy");
        if is_non_exec_file(&unix_home) {
            out.push(unix_home);
        }
        out
    }
    #[cfg(not(unix))]
    {
        Vec::new()
    }
}

/// Grant execute permission to non-executable WorkBuddy CLI binaries and verify
/// each repaired binary responds to `--version`. If a binary cannot start (e.g.
/// truncated download), its original permissions are restored so it is not
/// picked over a working version.
pub fn repair_workbuddy_cli_permissions() -> anyhow::Result<Vec<PathBuf>> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let candidates = workbuddy_non_executable_cli_paths();
        if candidates.is_empty() {
            return Ok(Vec::new());
        }
        let mut repaired = Vec::new();
        for path in candidates {
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };
            let orig_mode = meta.permissions().mode();
            let mut next_mode = orig_mode | 0o100;
            if orig_mode & 0o040 != 0 {
                next_mode |= 0o010;
            }
            if orig_mode & 0o004 != 0 {
                next_mode |= 0o001;
            }
            if std::fs::set_permissions(&path, std::fs::Permissions::from_mode(next_mode)).is_err()
            {
                continue;
            }
            let verified = crate::exec::run_output(&path, &["--version"], Duration::from_secs(10))
                .is_ok_and(|out| out.status.success());
            if verified {
                repaired.push(path);
            } else {
                let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(orig_mode));
            }
        }
        if repaired.is_empty() {
            anyhow::bail!(
                "WorkBuddy 命令行文件无法启动（可能未下载完整或已损坏），请重新安装或更新 WorkBuddy。"
            );
        }
        Ok(repaired)
    }
    #[cfg(not(unix))]
    {
        Ok(Vec::new())
    }
}

fn parse_version_key(raw: &str) -> (u64, u64, u64, String) {
    let clean = raw.trim().trim_start_matches('v');
    let head = clean.split('-').next().unwrap_or(clean);
    let mut parts = head.split('.').map(|s| s.parse::<u64>().unwrap_or(0));
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        clean.to_string(),
    )
}

/// Official WorkBuddy desktop client (`WorkBuddy.app` / `WorkBuddy.exe`).
pub fn workbuddy_desktop_path() -> Option<PathBuf> {
    desktop_app_path(&DESKTOP_APP)
}

pub(crate) fn workbuddy_desktop_installs() -> Vec<PathBuf> {
    desktop_app_candidates(&DESKTOP_APP)
}

pub(crate) fn missing_workbuddy_bundle_reason(
    has_cli: bool,
    has_desktop: bool,
    desktop_required: bool,
) -> Option<&'static str> {
    if !desktop_required {
        return (!has_cli).then_some("WorkBuddy 命令行还没装。");
    }
    match (has_cli, has_desktop) {
        (true, true) => None,
        (false, false) => Some("WorkBuddy 命令行和桌面软件都还没装。"),
        (false, true) => Some("WorkBuddy 桌面软件已在本机，命令行还没装。"),
        (true, false) => Some("WorkBuddy 命令行已装好，桌面软件还没装。"),
    }
}

/// Non-empty when WorkBuddy is missing either its CLI or (on macOS/Windows) its desktop app.
pub fn workbuddy_missing_install_part() -> Option<&'static str> {
    missing_workbuddy_bundle_reason(
        workbuddy_cli_path().is_some(),
        workbuddy_desktop_path().is_some(),
        DESKTOP_REQUIRED,
    )
}

impl RuntimeAdapter for WorkbuddyAdapter {
    fn id(&self) -> &'static str {
        "workbuddy"
    }

    fn display_name(&self) -> &'static str {
        "WorkBuddy"
    }

    fn discover(&self) -> AdapterDiscovery {
        if let Some(cli) = workbuddy_cli_path() {
            return discovery_from_cli(cli);
        }
        if let Some(app) = workbuddy_desktop_path() {
            return discovery_present(app);
        }
        AdapterDiscovery {
            installed: false,
            version: None,
            binary_path: None,
        }
    }

    fn config_paths(&self) -> Vec<PathBuf> {
        vec![
            home_join(".codebuddy/settings.json"),
            home_join(".codebuddy/models.json"),
        ]
    }

    fn read_profile(&self) -> anyhow::Result<RuntimeProfile> {
        let mut profile = profile_from_config_paths(self.config_paths());
        let settings = home_join(".codebuddy/settings.json");
        if let Ok(raw) = std::fs::read_to_string(&settings) {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                if let Some(url) = val
                    .pointer("/env/CODEBUDDY_BASE_URL")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    profile.gateway_url = Some(url.to_string());
                }
            }
        }
        Ok(profile)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::util::with_test_home;
    use std::fs;

    #[test]
    fn desktop_platforms_require_both_cli_and_desktop_app() {
        assert!(missing_workbuddy_bundle_reason(false, false, true).is_some());
        assert_eq!(
            missing_workbuddy_bundle_reason(true, false, true),
            Some("WorkBuddy 命令行已装好，桌面软件还没装。")
        );
        assert_eq!(
            missing_workbuddy_bundle_reason(false, true, true),
            Some("WorkBuddy 桌面软件已在本机，命令行还没装。")
        );
        assert_eq!(missing_workbuddy_bundle_reason(true, true, true), None);
        assert_eq!(missing_workbuddy_bundle_reason(true, false, false), None);
    }

    #[test]
    fn finds_workbuddy_app_under_home_applications() {
        let temp = tempfile::tempdir().expect("tempdir");
        fs::create_dir_all(temp.path().join("Applications/WorkBuddy.app")).unwrap();
        with_test_home(temp.path(), || {
            assert_eq!(
                workbuddy_desktop_path(),
                Some(home_join("Applications/WorkBuddy.app"))
            );
        });
    }

    fn write_bin(path: &Path, executable: bool) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = if executable { 0o755 } else { 0o644 };
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        }
        #[cfg(not(unix))]
        let _ = executable;
    }

    #[test]
    fn finds_newest_versioned_codebuddy_binary_under_local_share() {
        let temp = tempfile::tempdir().expect("tempdir");
        let older = temp
            .path()
            .join(".local/share/codebuddy/versions/2.99.0/codebuddy");
        let newer = temp
            .path()
            .join(".local/share/codebuddy/versions/2.184.0/codebuddy");
        write_bin(&older, true);
        write_bin(&newer, true);
        with_test_home(temp.path(), || {
            assert_eq!(versioned_codebuddy_cli_path(), Some(newer));
        });
    }

    #[cfg(unix)]
    #[test]
    fn skips_newer_non_executable_versioned_codebuddy_binary() {
        let temp = tempfile::tempdir().expect("tempdir");
        let runnable = temp
            .path()
            .join(".local/share/codebuddy/versions/2.184.0/codebuddy");
        let staged = temp
            .path()
            .join(".local/share/codebuddy/versions/2.185.0/codebuddy");
        write_bin(&runnable, true);
        write_bin(&staged, false);
        with_test_home(temp.path(), || {
            assert_eq!(versioned_codebuddy_cli_path(), Some(runnable));
        });
    }

    #[cfg(unix)]
    #[test]
    fn repairs_non_executable_workbuddy_cli_and_reverts_broken_binary() {
        use std::os::unix::fs::PermissionsExt;

        let temp = tempfile::tempdir().expect("tempdir");
        let valid = temp
            .path()
            .join(".local/share/codebuddy/versions/2.185.0/codebuddy");
        let broken = temp
            .path()
            .join(".local/share/codebuddy/versions/2.186.0/codebuddy");
        fs::create_dir_all(valid.parent().unwrap()).unwrap();
        fs::create_dir_all(broken.parent().unwrap()).unwrap();
        fs::write(&valid, b"#!/bin/sh\necho 2.185.0\n").unwrap();
        fs::write(&broken, b"not-a-valid-executable").unwrap();
        fs::set_permissions(&valid, fs::Permissions::from_mode(0o644)).unwrap();
        fs::set_permissions(&broken, fs::Permissions::from_mode(0o644)).unwrap();

        with_test_home(temp.path(), || {
            assert_eq!(
                workbuddy_non_executable_cli_paths(),
                vec![broken.clone(), valid.clone()]
            );
            let repaired = repair_workbuddy_cli_permissions().expect("repair succeeds");
            assert_eq!(repaired, vec![valid.clone()]);
            assert_eq!(
                fs::metadata(&valid).unwrap().permissions().mode() & 0o777,
                0o755
            );
            // Broken binary had its permissions restored so it won't be selected.
            assert_eq!(
                fs::metadata(&broken).unwrap().permissions().mode() & 0o777,
                0o644
            );
            assert_eq!(versioned_codebuddy_cli_path(), Some(valid));
        });
    }
}
