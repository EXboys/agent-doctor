//! Environment defaults for agent runtime processes on Windows.
//! Probes and other auxiliary commands deliberately keep their own environment.

use std::ffi::OsStr;
use std::process::{Child, Command};

const AGENT_ENV_DEFAULTS: [(&str, &str); 6] = [
    ("PYTHONUTF8", "1"),
    ("PYTHONIOENCODING", "utf-8"),
    ("LANG", "C.UTF-8"),
    ("LC_ALL", "C.UTF-8"),
    ("LESSCHARSET", "utf-8"),
    ("GIT_PAGER", "cat"),
];

/// Spawn a configured agent runtime process after applying Windows defaults.
/// Call only after the caller has applied all of its environment settings.
pub fn spawn_agent(cmd: &mut Command) -> std::io::Result<Child> {
    if cfg!(windows) {
        apply_defaults(cmd, std::env::vars_os().map(|(key, _)| key));
    }
    cmd.spawn()
}

fn apply_defaults<I, K>(cmd: &mut Command, parent_keys: I)
where
    I: IntoIterator<Item = K>,
    K: AsRef<OsStr>,
{
    let mut explicit: Vec<std::ffi::OsString> = parent_keys
        .into_iter()
        .map(|key| key.as_ref().to_os_string())
        .collect();
    // An explicit removal is also a caller decision and must be preserved.
    explicit.extend(cmd.get_envs().map(|(key, _)| key.to_os_string()));
    let defaults: Vec<_> = AGENT_ENV_DEFAULTS
        .iter()
        .filter(|(key, _)| {
            !explicit
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(OsStr::new(key)))
        })
        .copied()
        .collect();
    for (key, value) in defaults {
        cmd.env(key, value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn command() -> Command {
        Command::new("agent") // raw-spawn-ok
    }

    fn envs(cmd: &Command) -> BTreeMap<String, Option<String>> {
        cmd.get_envs()
            .map(|(key, value)| {
                (
                    key.to_string_lossy().into_owned(),
                    value.map(|v| v.to_string_lossy().into_owned()),
                )
            })
            .collect()
    }

    #[test]
    fn injects_all_utf8_and_pager_defaults() {
        let mut cmd = command();
        apply_defaults(&mut cmd, ["PATH"]);
        let actual = envs(&cmd);
        assert_eq!(actual.len(), 6);
        for (key, value) in [
            ("PYTHONUTF8", "1"),
            ("PYTHONIOENCODING", "utf-8"),
            ("LANG", "C.UTF-8"),
            ("LC_ALL", "C.UTF-8"),
            ("LESSCHARSET", "utf-8"),
            ("GIT_PAGER", "cat"),
        ] {
            assert_eq!(actual.get(key), Some(&Some(value.to_string())));
        }
    }

    #[test]
    fn preserves_parent_settings_ignoring_case() {
        let mut cmd = command();
        apply_defaults(&mut cmd, ["pythonutf8", "Lang", "GIT_PAGER"]);
        let actual = envs(&cmd);
        for key in ["PYTHONUTF8", "LANG", "GIT_PAGER"] {
            assert!(!actual.contains_key(key));
        }
        assert_eq!(actual.len(), 3);
    }

    #[test]
    fn preserves_caller_settings_and_removals_ignoring_case() {
        let mut cmd = command();
        cmd.env("pythonioencoding", "gbk")
            .env("Lc_All", "zh_CN.GBK")
            .env("LESSCHARSET", "")
            .env_remove("git_pager");
        let before = envs(&cmd);
        apply_defaults(&mut cmd, std::iter::empty::<&str>());
        let actual = envs(&cmd);
        for (key, value) in &before {
            assert_eq!(actual.get(key), Some(value), "{key}");
        }
        assert_eq!(actual.len(), 6);
        assert_eq!(actual.get("PYTHONUTF8"), Some(&Some("1".to_string())));
        assert_eq!(actual.get("LANG"), Some(&Some("C.UTF-8".to_string())));
    }
}
