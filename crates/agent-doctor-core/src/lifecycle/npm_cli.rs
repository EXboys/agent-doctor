//! Install and update CLIs that publish an official npm package.
//!
//! One command manages them: `npm install -g`. A vendor without an npm package
//! keeps its own installer.

use anyhow::{Context, Result};

use super::npm_target::resolve_active_npm_prefix;

pub(crate) const CLAUDE_NPM_PACKAGE: &str = "@anthropic-ai/claude-code";
pub(crate) const CODEX_NPM_PACKAGE: &str = "@openai/codex";

pub fn pi_install_shell_command() -> String {
    // Pi's installer can fail on optional native pieces. Skipping scripts still
    // installs the `pi` command.
    format!(
        "npm install -g --ignore-scripts {}",
        crate::adapters::PI_NPM_PACKAGE
    )
}

pub fn pi_update_shell_command() -> String {
    format!(
        "npm install -g --ignore-scripts {}@latest",
        crate::adapters::PI_NPM_PACKAGE
    )
}

pub fn run_pi_lifecycle(action: NpmCliLifecycleAction) -> Result<()> {
    let floor = format!(">={}", crate::adapters::PI_NODE_MIN);
    let ensured = crate::lifecycle::nodejs::ensure_package_node_with_progress(
        crate::adapters::PI_NPM_PACKAGE,
        Some(&floor),
        false,
        |_, _| {},
    )
    .context("Pi 需要较新的 Node.js，这次没能准备好。")?;
    let command = match action {
        NpmCliLifecycleAction::Install => pi_install_shell_command(),
        NpmCliLifecycleAction::Update => pi_update_shell_command(),
    };
    let command =
        crate::lifecycle::nodejs::command_with_prepared_node(command, Some(&ensured.range), false);
    super::runner::run_shell_command(&command)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NpmCliLifecycleAction {
    Install,
    Update,
}

pub fn claude_code_install_shell_command() -> String {
    npm_global_install_command(CLAUDE_NPM_PACKAGE)
}

pub fn claude_code_update_shell_command() -> String {
    npm_global_install_command(&format!("{CLAUDE_NPM_PACKAGE}@latest"))
}

pub fn codex_install_shell_command() -> String {
    npm_global_install_command(CODEX_NPM_PACKAGE)
}

pub fn codex_update_shell_command() -> String {
    npm_global_install_command(&format!("{CODEX_NPM_PACKAGE}@latest"))
}

pub(crate) fn npm_global_install_command(package: &str) -> String {
    format!("npm install -g {package}")
}

pub(crate) fn run_npm_cli_lifecycle(
    binary_name: &str,
    package: &str,
    package_update: &str,
    action: NpmCliLifecycleAction,
    label: &str,
) -> Result<()> {
    crate::lifecycle::nodejs::ensure_package_node_with_progress(package, None, false, |_, _| {})
        .with_context(|| format!("Node.js / npm is required to install {label}"))?;
    let active = resolve_active_npm_prefix(binary_name)?;
    let package_spec = match action {
        NpmCliLifecycleAction::Install => package,
        NpmCliLifecycleAction::Update => package_update,
    };
    let prefix = if active.prefix.as_os_str().is_empty() {
        super::npm_target::default_npm_global_prefix().context("无法确定 npm 安装目录。")?
    } else {
        active.prefix
    };
    super::npm_target::run_npm_global("install", package_spec, &prefix).with_context(|| {
        format!(
            "{label} {} failed",
            match action {
                NpmCliLifecycleAction::Install => "install",
                NpmCliLifecycleAction::Update => "update",
            }
        )
    })
}

pub fn run_claude_code_lifecycle(action: NpmCliLifecycleAction) -> Result<()> {
    run_npm_cli_lifecycle(
        "claude",
        CLAUDE_NPM_PACKAGE,
        &format!("{CLAUDE_NPM_PACKAGE}@latest"),
        action,
        "Claude Code",
    )
}

pub fn run_codex_lifecycle(action: NpmCliLifecycleAction) -> Result<()> {
    run_npm_cli_lifecycle(
        "codex",
        CODEX_NPM_PACKAGE,
        &format!("{CODEX_NPM_PACKAGE}@latest"),
        action,
        "Codex",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_uses_the_official_npm_package() {
        assert_eq!(
            claude_code_install_shell_command(),
            "npm install -g @anthropic-ai/claude-code"
        );
        assert_eq!(
            codex_install_shell_command(),
            "npm install -g @openai/codex"
        );
        assert_eq!(
            pi_install_shell_command(),
            "npm install -g --ignore-scripts @earendil-works/pi-coding-agent"
        );
    }

    #[test]
    fn update_pins_latest_tag() {
        assert!(codex_update_shell_command().ends_with("@latest"));
        assert!(claude_code_update_shell_command().ends_with("@latest"));
    }
}
