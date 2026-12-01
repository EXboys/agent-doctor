//! OpenClaw install/update via official installers (https://openclaw.ai/install.sh).
//!
//! Uses `--no-onboard --no-prompt` so repair can install the CLI without launching
//! the interactive onboarding wizard.

use anyhow::{Context, Result};

use super::runner::run_shell_command;

pub const OPENCLAW_INSTALL_SCRIPT_URL: &str = "https://openclaw.ai/install.sh";
pub const OPENCLAW_INSTALL_PS1_URL: &str = "https://openclaw.ai/install.ps1";

/// Unix install: curl to temp file, then bash (not `curl | bash` — safer under WSL/sub-shells).
#[cfg(not(target_os = "windows"))]
const OPENCLAW_INSTALL_UNIX: &str =
    "bash -c 'tmp=$(mktemp) && curl -fsSL --proto \"=https\" --tlsv1.2 \
    https://openclaw.ai/install.sh -o $tmp && bash $tmp --no-onboard --no-prompt; \
    status=$?; rm -f $tmp; exit $status'";

#[cfg(not(target_os = "windows"))]
const OPENCLAW_UPDATE_UNIX: &str =
    "openclaw update || bash -c 'tmp=$(mktemp) && curl -fsSL --proto \"=https\" --tlsv1.2 \
    https://openclaw.ai/install.sh -o $tmp && bash $tmp --no-onboard --no-prompt; \
    status=$?; rm -f $tmp; exit $status'";

/// Save the official `install.ps1` to a temp file and run it with `-NoOnboard`.
///
/// Upstream `install.ps1` uses `[CmdletBinding(PositionalBinding = $false)]` and
/// accepts `-NoOnboard` only (`--no-prompt` is Unix `install.sh` only — passing
/// `-NoPrompt` to PowerShell fails immediately with a parameter binding error).
/// Encoding the wrapper via `powershell_encoded` keeps quotes and pipes out of
/// `cmd.exe`, and `$ProgressPreference = 'SilentlyContinue'` avoids PowerShell
/// 5.1's slow console progress bar during script download.
const OPENCLAW_WINDOWS_INSTALL_PS1: &str = r#"
$ProgressPreference = 'SilentlyContinue'
$script = Join-Path $env:TEMP ('openclaw-install-' + [guid]::NewGuid().ToString('N') + '.ps1')
try {
    Invoke-WebRequest -Uri 'https://openclaw.ai/install.ps1' -OutFile $script -UseBasicParsing -TimeoutSec 60 -ErrorAction Stop
} catch {
    Write-Error "下载 OpenClaw 安装脚本失败：$($_.Exception.Message)"
    exit 4
}
& powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $script -NoOnboard
$code = if ($null -ne $LASTEXITCODE) { $LASTEXITCODE } else { 0 }
Remove-Item -LiteralPath $script -Force -ErrorAction SilentlyContinue
exit $code
"#;

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn windows_install_shell_command() -> String {
    super::powershell_encoded(OPENCLAW_WINDOWS_INSTALL_PS1)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenClawLifecycleAction {
    Install,
    Update,
}

pub fn openclaw_shell_command(action: OpenClawLifecycleAction) -> String {
    match action {
        OpenClawLifecycleAction::Install => openclaw_install_shell_command(),
        OpenClawLifecycleAction::Update => openclaw_update_shell_command(),
    }
}

/// Keep the Node we just prepared in front of nvm and Homebrew for this one command.
/// The user's login shell and default Node are not changed.
pub fn pin_openclaw_node_path(command: String, range: &str) -> String {
    super::nodejs::command_with_prepared_node(command, Some(range), true)
}

#[cfg(all(test, not(target_os = "windows")))]
fn prefix_command_with_bindir(bin: &std::path::Path, command: &str) -> String {
    let raw = bin.display().to_string();
    if raw.contains(['"', '$', '\n', '\r']) {
        return command.to_string();
    }
    format!("export PATH=\"{raw}:$PATH\"; {command}")
}

pub fn openclaw_install_shell_command() -> String {
    #[cfg(target_os = "windows")]
    {
        windows_install_shell_command()
    }
    #[cfg(not(target_os = "windows"))]
    {
        OPENCLAW_INSTALL_UNIX.to_string()
    }
}

pub fn openclaw_update_shell_command() -> String {
    #[cfg(target_os = "windows")]
    {
        format!("openclaw update || {}", windows_install_shell_command())
    }
    #[cfg(not(target_os = "windows"))]
    {
        OPENCLAW_UPDATE_UNIX.to_string()
    }
}

pub fn openclaw_doctor_fix_shell_command() -> &'static str {
    "openclaw doctor --fix --yes --non-interactive"
}

pub fn run_openclaw_doctor_fix() -> Result<()> {
    run_shell_command(openclaw_doctor_fix_shell_command()).context("OpenClaw config repair failed")
}

pub fn run_openclaw_lifecycle(action: OpenClawLifecycleAction) -> Result<()> {
    // The user's Node stays put. A private build is prepended only when theirs
    // is outside the range the official installer accepts.
    let ensured =
        super::nodejs::ensure_openclaw_node().context("OpenClaw Node.js runtime was not ready")?;
    let command_line = pin_openclaw_node_path(openclaw_shell_command(action), &ensured.range);
    run_shell_command(&command_line).with_context(|| {
        format!(
            "OpenClaw {} failed",
            match action {
                OpenClawLifecycleAction::Install => "install",
                OpenClawLifecycleAction::Update => "update",
            }
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(not(target_os = "windows"))]
    fn unix_install_uses_temp_file_and_no_onboard() {
        let cmd = openclaw_install_shell_command();
        assert!(cmd.contains("mktemp"));
        assert!(cmd.contains("openclaw.ai/install.sh"));
        assert!(cmd.contains("--no-onboard"));
        assert!(cmd.contains("--no-prompt"));
    }

    #[test]
    #[cfg(not(target_os = "windows"))]
    fn node_bindir_is_prepended_without_rewriting_the_installer() {
        let cmd =
            prefix_command_with_bindir(std::path::Path::new("/opt/node/bin"), "bash -c 'true'");
        assert!(cmd.starts_with("export PATH=\"/opt/node/bin:$PATH\"; "));
        assert!(cmd.contains("bash -c 'true'"));
    }

    #[test]
    fn unix_update_tries_cli_first() {
        let cmd = openclaw_update_shell_command();
        assert!(cmd.starts_with("openclaw update"));
        assert!(cmd.contains("||"));
    }

    fn decoded_windows_script(command: &str) -> String {
        use base64::Engine as _;
        let encoded = command.rsplit(' ').next().unwrap();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .unwrap();
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .collect();
        String::from_utf16(&units).unwrap()
    }

    #[test]
    fn windows_install_uses_encoded_temp_script_without_unsupported_no_prompt() {
        let cmd = windows_install_shell_command();
        assert!(cmd.contains("-NonInteractive"));
        assert!(cmd.contains("-EncodedCommand "));
        assert!(
            !cmd.contains('"'),
            "encoded command must not embed quotes that cmd.exe could mangle"
        );
        let script = decoded_windows_script(&cmd);
        assert!(script.contains(OPENCLAW_INSTALL_PS1_URL));
        assert!(script.contains("-File $script -NoOnboard"));
        assert!(
            !script.to_ascii_lowercase().contains("-noprompt"),
            "upstream install.ps1 rejects -NoPrompt under PositionalBinding=false"
        );
        assert!(
            !script.contains("| iex"),
            "a piped script cannot report failure"
        );
    }
}
