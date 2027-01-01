//! Browser and computer-use MCP server & tool client.
//!
//! Exposes `browser_*` (via Chrome CDP) and `screen_*` (proxied over the local
//! `computer.sock` / Windows named pipe to the running desktop hand) with `@eN`
//! target refs and optional `window_id` window locking.

pub mod backend;
pub mod browser;
pub mod config;
pub mod desktop_context;
pub mod hybrid_receipt;
pub mod mcp;
pub mod session;
pub mod smoke;
pub mod state;
pub mod status;
pub mod task_tools;
pub mod tools;
pub mod wire;

pub use backend::register_browser_mcp_wire_backend;
pub use browser::{
    cdp_automation_markers, cdp_port_is_headless, cdp_user_data_dir, connect_chrome,
    discover_browser, discover_chrome, isolated_chrome_user_data_dir, kill_chrome_on_port,
    launch_chrome, profile_locked_by_other_chrome, resolve_profile_directory,
    resolve_user_data_dir, stop_chrome, system_chrome_user_data_dir, BrowserDiscovery,
    BrowserFamily, ChromeInstance,
};
pub use config::{
    browser_mcp_args, configure_for, configure_stdio_mcp, generate_config_snippet,
    mcp_servers_path, mcp_servers_path_with_openclaw, McpConfigureOptions, McpServerEntry,
};
pub use hybrid_receipt::{artifact_from_value, subst_chain_placeholders, wrap_step_receipt};
pub use mcp::{
    call_browser_tool, run_mcp_server, HandleResult, McpRequest, McpResponse, ToolDefinition,
};
pub use session::{LazyBrowser, SharedBrowser};
pub use smoke::{parse_browser_family, smoke_browser_navigate, SmokeOptions, SmokeReport};
pub use status::{
    browser_mcp_status, browser_mcp_status_with_probe, BrowserMcpStatus, DEFAULT_BROWSER_MCP_PORT,
};
pub use task_tools::run_task_worker;
pub use tools::computer::{
    call_computer_tool, call_computer_tool_with_view, computer_tool_definitions,
    is_computer_action, last_computer_app, lookup_computer_target_label, plan_self_heal_menu_paths,
    plan_self_heal_shortcut, preview_computer_confirm_target, record_step_progress,
    reset_no_progress_streak, run_computer_mcp_server,
};
pub use tools::BrowserContext;
pub use wire::{
    wire_browser_mcp, wire_browser_mcp_defaults, wiring_next_steps_for_runtime,
    BrowserMcpWireReport, BrowserMcpWireResult, WireBrowserMcpOptions, BROWSER_MCP_WIRE_RUNTIMES,
};

pub use desktop_context::{
    call_desktop_context_tool, desktop_context_tool_definitions, is_desktop_context_tool,
};
