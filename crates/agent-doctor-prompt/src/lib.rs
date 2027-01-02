//! Ask/prompt sessions on top of the agent runtimes discovered by
//! [`agent_doctor_core`]: one-shot `ask`, streaming events, warm sessions,
//! specialist dispatch, and the per-runtime `AskBackend` implementations.

pub mod dispatch;
pub mod prompt_session;

pub use prompt_session::generated_media::generated_media_dir;

pub use dispatch::{execute_dispatch, execute_dispatch_with_cancel, execute_dispatch_with_runner};
pub use prompt_session::{
    ask_image_support, ask_image_support_for_session, ask_runtime_ids, ask_steer_capability,
    ask_think_levels, enable_warm_sessions, enter_standby_chat, installed_ask_agents,
    prewarm_prompt_session, retire_app_provider_sessions, retire_warm_runtime,
    retire_warm_sessions, run_prompt_session, run_prompt_session_with_cancel, send_error_class,
    shutdown_warm_sessions, turn_wants_computer_use, AskImageSupport, PlanStep, PlanStepState,
    PromptSessionCancel, PromptSessionControl, PromptSessionEvent, PromptSessionOptions,
    PromptSessionReport, PromptSessionStatus, StandbyChat, SteerCapability, SteerReceipt,
    SteerStatus, ThinkLevel, UsageScope,
};
