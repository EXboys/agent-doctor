//! Directory selection and launching for interactive sessions.

use super::*;

#[derive(Debug, PartialEq, Eq)]
struct LaunchDirectory {
    cwd: Option<PathBuf>,
    unbound: bool,
}

/// Remote workspace keys use the host::project form and are never local directories.
fn is_remote(path: &Path) -> bool {
    path.to_string_lossy().contains("::")
}

fn user_home() -> Result<PathBuf> {
    let home = if crate::adapters::util::is_test_home_active() {
        Some(crate::adapters::util::home_dir())
    } else {
        dirs::home_dir()
    };
    match home.and_then(|home| existing_dir(&home)) {
        Some(home) => Ok(home),
        None => bail!("user home directory is unavailable for an unbound session"),
    }
}

/// Resolve the launch directory without consulting the workspace registry when
/// the caller disabled fallback. An unbound desktop app gets no directory; an
/// unbound terminal (or sandbox) gets only the user's home directory.
fn resolve_launch_directory(
    options: &OpenSessionOptions,
    desktop_app: bool,
) -> Result<LaunchDirectory> {
    if options.fallback_to_active_workspace {
        return Ok(LaunchDirectory {
            cwd: Some(resolve_session_cwd(options.cwd.as_deref(), None)),
            unbound: false,
        });
    }
    if let Some(dir) = options
        .cwd
        .as_deref()
        .filter(|path| !is_remote(path))
        .and_then(existing_dir)
    {
        return Ok(LaunchDirectory {
            cwd: Some(dir),
            unbound: false,
        });
    }
    Ok(LaunchDirectory {
        cwd: if desktop_app {
            None
        } else {
            Some(user_home()?)
        },
        unbound: true,
    })
}

impl OpenSessionReport {
    pub(crate) fn terminal(runtime: &str, cwd: &Path, command_line: String) -> Self {
        let detail = format!(
            "Opened system terminal in {} running `{command_line}`.",
            cwd.display()
        );
        Self {
            runtime: runtime.into(),
            method: OpenSessionMethod::Terminal,
            cwd: cwd.display().to_string(),
            target: command_line,
            detail,
            workspace_unbound: false,
        }
    }
}

fn finish(
    report: Result<OpenSessionReport>,
    options: &OpenSessionOptions,
    unbound: bool,
) -> Result<OpenSessionReport> {
    let mut report = report?;
    if !options.fallback_to_active_workspace {
        report.workspace_unbound =
            unbound || (report.method == OpenSessionMethod::App && report.cwd.trim().is_empty());
    }
    Ok(report)
}

fn required_cwd(directory: &LaunchDirectory) -> Result<&Path> {
    directory
        .cwd
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("session cwd is missing"))
}

pub fn open_interactive_session(options: &OpenSessionOptions) -> Result<OpenSessionReport> {
    let runtime = normalize_runtime(&options.runtime);
    if crate::subscription::sandbox_enabled() && matches!(runtime.as_str(), "claude-code" | "codex")
    {
        let prompt = options.prompt.as_deref().unwrap_or("").trim();
        if prompt.is_empty() {
            bail!("沙箱已开。在对话里说一句要做的事。");
        }
        let directory = resolve_launch_directory(options, false)?;
        let cwd = required_cwd(&directory)?;
        let report = crate::subscription::run_enabled_sandbox(&runtime, prompt, cwd)?;
        return finish(
            Ok(OpenSessionReport {
                runtime,
                method: OpenSessionMethod::Terminal,
                cwd: cwd.display().to_string(),
                target: "sandbox".into(),
                detail: report.summary,
                workspace_unbound: false,
            }),
            options,
            directory.unbound,
        );
    }
    if options.prefer_app {
        let directory = resolve_launch_directory(options, true)?;
        return finish(
            open_runtime_desktop_app(&runtime, directory.cwd.as_deref()),
            options,
            directory.unbound,
        );
    }
    let directory = resolve_launch_directory(options, false)?;
    let cwd = required_cwd(&directory)?;
    if !cwd.exists() {
        bail!("session cwd does not exist: {}", cwd.display());
    }

    let Some(open) = crate::runtime::open_session(&runtime) else {
        bail!("opening interactive sessions is not supported for runtime '{runtime}'");
    };
    finish(
        open(cwd, options.prompt.as_deref(), options.prefer_deep_link),
        options,
        directory.unbound,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::util::with_test_home;
    use crate::workspace::{
        registry::save_workspaces, workspaces_path, WorkspaceEntry, WorkspacesDocument,
    };
    use std::fs;

    struct Fixture {
        temp: tempfile::TempDir,
        active: PathBuf,
        bound: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let temp = tempfile::tempdir().unwrap();
            let active = temp.path().join("active-project");
            let bound = temp.path().join("bound-project");
            fs::create_dir_all(&active).unwrap();
            fs::create_dir_all(&bound).unwrap();
            Self {
                temp,
                active,
                bound,
            }
        }

        fn run(&self, f: impl FnOnce(&Self)) {
            with_test_home(self.temp.path(), || {
                let mut doc = WorkspacesDocument {
                    active: Some("active".into()),
                    ..Default::default()
                };
                doc.workspaces.insert("active".into(), entry(&self.active));
                doc.workspaces.insert("bound".into(), entry(&self.bound));
                save_workspaces(&doc).unwrap();
                f(self);
            });
        }
    }

    fn entry(path: &Path) -> WorkspaceEntry {
        WorkspaceEntry {
            path: path.to_path_buf(),
            hermes_profile: "default".into(),
            codex_home: path.join("codex"),
            openclaw_agent_id: "main".into(),
            openclaw_workspace: path.join("oc"),
            title: String::new(),
        }
    }

    fn options(cwd: Option<&Path>, fallback: bool, app: bool) -> OpenSessionOptions {
        OpenSessionOptions {
            runtime: "codex".into(),
            cwd: cwd.map(Path::to_path_buf),
            prompt: None,
            prefer_deep_link: false,
            prefer_app: app,
            fallback_to_active_workspace: fallback,
        }
    }

    fn report(method: OpenSessionMethod, cwd: &str) -> Result<OpenSessionReport> {
        Ok(OpenSessionReport {
            runtime: "codex".into(),
            method,
            cwd: cwd.into(),
            target: String::new(),
            detail: String::new(),
            workspace_unbound: false,
        })
    }

    #[test]
    fn explicit_local_directory_is_used_with_or_without_fallback() {
        Fixture::new().run(|fx| {
            for fallback in [true, false] {
                for app in [true, false] {
                    let opts = options(Some(&fx.bound), fallback, app);
                    let dir = resolve_launch_directory(&opts, app).unwrap();
                    assert_eq!(
                        dir,
                        LaunchDirectory {
                            cwd: Some(fx.bound.clone()),
                            unbound: false,
                        }
                    );
                    let result = finish(
                        report(OpenSessionMethod::Terminal, &fx.bound.to_string_lossy()),
                        &opts,
                        dir.unbound,
                    )
                    .unwrap();
                    assert!(!result.workspace_unbound);
                }
            }
        });
    }

    #[test]
    fn unbound_session_without_fallback_never_uses_active_workspace() {
        Fixture::new().run(|fx| {
            let missing = fx.temp.path().join("deleted-project");
            let file = fx.temp.path().join("not-a-directory");
            fs::write(&file, "x").unwrap();
            let path = workspaces_path().unwrap();
            let before = fs::read(&path).unwrap();

            for cwd in [
                None,
                Some(Path::new("")),
                Some(missing.as_path()),
                Some(file.as_path()),
            ] {
                let terminal = options(cwd, false, false);
                let dir = resolve_launch_directory(&terminal, false).unwrap();
                assert_eq!(dir.cwd.as_deref(), Some(fx.temp.path()));
                assert_ne!(dir.cwd.as_deref(), Some(fx.active.as_path()));
                assert!(dir.unbound);
                let result = finish(
                    report(
                        OpenSessionMethod::Terminal,
                        &fx.temp.path().to_string_lossy(),
                    ),
                    &terminal,
                    dir.unbound,
                )
                .unwrap();
                assert!(result.workspace_unbound);
                assert_eq!(
                    serde_json::to_value(&result).unwrap()["workspace_unbound"],
                    true
                );

                let app = options(cwd, false, true);
                let dir = resolve_launch_directory(&app, true).unwrap();
                assert_eq!(
                    dir,
                    LaunchDirectory {
                        cwd: None,
                        unbound: true,
                    }
                );
                assert!(
                    finish(report(OpenSessionMethod::App, ""), &app, dir.unbound)
                        .unwrap()
                        .workspace_unbound
                );
            }
            assert_eq!(fs::read(&path).unwrap(), before);

            // Without any registry, the strict path must not create a default workspace.
            fs::remove_file(&path).unwrap();
            let dir = resolve_launch_directory(&options(None, false, false), false).unwrap();
            assert_eq!(dir.cwd.as_deref(), Some(fx.temp.path()));
            assert!(!path.exists());
        });
    }

    #[test]
    fn remote_keys_are_never_local_directories_without_fallback() {
        Fixture::new().run(|fx| {
            // Even a same-named local directory must not make a remote key a local binding.
            let colliding = fx.active.join("lan-host::project");
            // Windows forbids colons in directory names; still verify that it rejects the key.
            #[cfg(not(windows))]
            fs::create_dir_all(&colliding).unwrap();
            for remote in [
                Path::new("lan-host::project"),
                Path::new("lan-host::/Users/other/project"),
                colliding.as_path(),
            ] {
                assert_eq!(
                    resolve_launch_directory(&options(Some(remote), false, false), false).unwrap(),
                    LaunchDirectory {
                        cwd: Some(fx.temp.path().to_path_buf()),
                        unbound: true,
                    }
                );
                assert_eq!(
                    resolve_launch_directory(&options(Some(remote), false, true), true).unwrap(),
                    LaunchDirectory {
                        cwd: None,
                        unbound: true,
                    }
                );
            }
        });
    }

    #[test]
    fn legacy_callers_keep_active_workspace_fallback() {
        Fixture::new().run(|fx| {
            let legacy: OpenSessionOptions = serde_json::from_value(serde_json::json!({
                "runtime": "codex",
                "cwd": null,
                "prompt": null
            }))
            .unwrap();
            assert!(legacy.fallback_to_active_workspace);
            for app in [true, false] {
                let dir = resolve_launch_directory(&legacy, app).unwrap();
                assert_eq!(
                    dir,
                    LaunchDirectory {
                        cwd: Some(fx.active.clone()),
                        unbound: false,
                    }
                );
            }
            let legacy_report = finish(
                report(OpenSessionMethod::Terminal, &fx.active.to_string_lossy()),
                &legacy,
                false,
            )
            .unwrap();
            let value = serde_json::to_value(legacy_report).unwrap();
            assert!(value.get("workspace_unbound").is_none());
        });
    }
}
