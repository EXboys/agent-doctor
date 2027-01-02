//! Immutable release generations under a per-user Agent Doctor data root.
//!
//! The desktop launcher reads and atomically updates `current.json`; publish
//! stages new generations without touching the running binary.

mod paths;
mod prune;
mod quit_request;
mod state;

pub use paths::{
    agent_doctor_release_root, control_request_path, current_json_path, desktop_quit_request_path,
    effective_release_root, generation_dir, launcher_pid_path, ready_signal_path, releases_dir,
};
pub use prune::{prune_generations, PruneReport};
pub use quit_request::{
    clear_desktop_quit_request, clear_stale_desktop_quit_request, read_desktop_quit_request_ms,
    should_desktop_honor_quit, write_desktop_quit_request,
};
pub use state::{
    read_current, write_current_atomic, CurrentState, FailureRecord, GenerationRef,
    DEFAULT_RETAIN_EXTRA,
};
