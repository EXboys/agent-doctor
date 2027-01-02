//! Out-of-process prompt execution host with durable cursor-based turn streaming.

pub mod client;
pub mod discovery;
pub mod protocol;
pub mod server;
pub mod spawn;
pub mod store;

pub use client::ExecHostClient;
pub use discovery::{
    config_root, cursors_path, discovery_path, now_ms, read_discovery, resolve_live_discovery,
    turn_db_path, CursorFile, ExecHostDiscovery,
};
pub use protocol::{ActiveTurnRow, TurnStreamEvent};
pub use spawn::{ensure_exec_host, resolve_host_binary};
pub use store::TurnEventStore;

#[cfg(test)]
#[path = "integration_tests.rs"]
mod integration_tests;
