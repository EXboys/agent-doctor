//! Re-export of the shared computer-use safety gate from `agent-doctor-core`.
//!
//! Both the built-in Ask loop and external MCP (`agent-doctor mcp computer`)
//! run through the same risk classifier.

pub use agent_doctor_core::computer_safety::{
    assess_screen_action, assess_terminal_text, RiskCategory, RiskFinding,
};
