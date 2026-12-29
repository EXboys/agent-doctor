//! Proactive assistant core modules:
//! - Layer 2 (`gate`): zero-token local change detection.
//! - Dispatch (`dispatch`): resident brain config, specialist roster, routing,
//!   prompt assembly, and memory write-back.

pub mod dispatch;
pub mod gate;

pub use dispatch::{
    assemble_dispatch_prompt, load_brain_config, proactive_log_path, record_dispatch_outcome,
    resolve_dispatch, save_brain_config, BrainConfig, DispatchDecision, DispatchOutcome,
    DispatchPermission, DispatchRequest, SpecialistSlot, TaskKind, BRAIN_CONFIG_META_KEY,
    DEFAULT_BRAIN_RUNTIME,
};
pub use gate::{check_and_record_gate, evaluate_gate, ChangeSignal, GateKind};
