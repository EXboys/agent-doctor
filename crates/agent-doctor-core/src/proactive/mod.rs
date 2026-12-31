//! Proactive assistant core modules:
//! - Layer 2 (`gate`): zero-token local change detection.
//! - Dispatch (`dispatch`): resident brain config, specialist roster, routing,
//!   prompt assembly, and memory write-back.

pub mod dispatch;
pub mod gate;
pub mod state;

pub use dispatch::{
    assemble_dispatch_prompt, load_brain_config, proactive_log_path, record_dispatch_outcome,
    resolve_dispatch, save_brain_config, BrainConfig, DispatchDecision, DispatchOutcome,
    DispatchPermission, DispatchRequest, SpecialistSlot, TaskKind, BRAIN_CONFIG_META_KEY,
    DEFAULT_BRAIN_RUNTIME,
};
pub use gate::{
    check_and_record_gate, evaluate_gate, evaluate_paths_fingerprint, ChangeSignal, GateKind,
};
pub use state::{
    load_dispatch_ledger, load_proactive_local_state, load_schedule_bindings, save_dispatch_ledger,
    save_schedule_bindings, DispatchLedgerEntry, ProactiveLocalState, ScheduleBindingRecord,
    DISPATCH_LEDGER_MAX_ENTRIES, DISPATCH_LEDGER_META_KEY, SCHEDULE_BINDINGS_META_KEY,
};
