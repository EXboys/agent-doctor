mod antigravity;
mod claude_code;
mod codex;
mod cursor;
mod deepseek_harness;
mod deepseek_harness_patch;
pub(crate) mod deepseek_harness_run_patch;
mod hermes;
mod openclaw;
mod pi;
mod qoder;
pub mod util;
mod workbuddy;
mod zcode;

pub use antigravity::{
    agy_cli_path, antigravity_desktop_path, antigravity_missing_install_part,
    antigravity_settings_path, disable_gemini_key_provider, enable_gemini_key_provider,
    AntigravityAdapter, ANTIGRAVITY_RUNTIME_ID,
};
pub use claude_code::{ClaudeCodeAdapter, CLAUDE_CODE_NPM_PACKAGE};
pub use codex::{CodexAdapter, CODEX_NPM_PACKAGE};
pub(crate) use cursor::cursor_desktop_installs;
pub use cursor::{
    cursor_cli_path, cursor_desktop_path, cursor_missing_install_part, CursorAdapter,
};
pub use deepseek_harness::{
    DeepSeekHarnessAdapter, DEEPSEEK_API_KEY_ENV, DEEPSEEK_BASE_URL_ENV, DEEPSEEK_HARNESS_CLI,
    DEEPSEEK_HARNESS_NODE_MIN, DEEPSEEK_HARNESS_NPM_PACKAGE, DEEPSEEK_HARNESS_RUNTIME_ID,
    DEEPSEEK_HARNESS_VERSION, DEEPSEEK_OFFICIAL_BASE_URL, DEEPSEEK_OFFICIAL_PROVIDER_ROUTE,
};
pub use deepseek_harness_run_patch::{hash_deepseek_harness_launch_arg, DeepSeekHarnessRunPatch};
pub use hermes::{HermesAdapter, HermesSettings};
pub use openclaw::{configured_base_url, OpenClawAdapter};
pub use pi::{pi_agent_dir, PiAdapter, PI_NODE_MIN, PI_NPM_PACKAGE, PI_RUNTIME_ID};
pub(crate) use qoder::{locate_qoder, qoder_desktop_installs, QoderInstall};
pub use qoder::{
    qoder_cli_path, qoder_cn_cli_path, qoder_config_dir, qoder_desktop_path,
    qoder_missing_install_part, QoderAdapter,
};
pub use util::{hermes_root, refresh_managed_runtime_path};
pub(crate) use workbuddy::workbuddy_desktop_installs;
pub use workbuddy::{
    repair_workbuddy_cli_permissions, workbuddy_cli_path, workbuddy_desktop_path,
    workbuddy_missing_install_part, workbuddy_non_executable_cli_paths, WorkbuddyAdapter,
};
pub use zcode::ZcodeAdapter;
pub use zcode::{
    ensure_zcode_keyring_hook, locate_zcode, locate_zcode_headless, zcode_bundled_provider_config,
    zcode_desktop_path, zcode_fallback_builtin_provider_config, zcode_headless_command,
    ZcodeHeadless, ZcodeInstall,
};
