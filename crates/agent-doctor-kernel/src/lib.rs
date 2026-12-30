//! Generic multi-surface agent execution kernel on top of [`agent_doctor_core`]
//! and [`agent_doctor_mcp`].
//!
//! Owns the built-in agent loop (`official_agent`), streaming and non-streaming
//! LLM client + tool definitions (`llm`), local/browser/computer tool executor
//! and path/command policies (`tools`), and the per-thread `browser_tools_gate`.
//! Domain workflows such as `agent-doctor-repair` and `agent-doctor-prompt`
//! depend on this crate rather than embedding the kernel inside repair logic.

pub mod browser_tools_gate;
pub mod llm;
pub mod official_agent;
pub mod tools;

pub use browser_tools_gate::{browser_tools_allowed, HoldBrowserToolsOff};
pub use llm::{
    complete_plain_text, default_llm_config_for, official_llm_config, official_llm_config_for,
    OFFICIAL_GIFT_MODEL,
};
pub use tools::{
    allowed_paths_for_official_agent, allowed_paths_for_runtime, bash_command_allowed,
    parse_tool_call, path_is_allowed, RepairToolCall, RepairToolExecutor, RepairToolKind,
    RepairToolResult, OFFICIAL_AGENT_RUNTIME_ID,
};
