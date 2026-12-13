//! Proactive assistant core modules (Layer 2: zero-token local Gate).

pub mod gate;

pub use gate::{check_and_record_gate, evaluate_gate, ChangeSignal, GateKind};
