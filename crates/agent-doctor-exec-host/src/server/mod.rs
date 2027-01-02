//! Loopback WebSocket server that owns prompt execution.

mod dispatch;
mod prompt;
mod socket;
mod subscribe;

use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result};
use prompt::PromptRuns;
use socket::open_socket;

use crate::discovery::{fresh_discovery, now_ms, write_discovery, ExecHostDiscovery};
use crate::store::TurnEventStore;

static RUNNING: AtomicBool = AtomicBool::new(false);

pub struct HostState {
    pub auth: String,
    pub store: Arc<TurnEventStore>,
    pub runs: PromptRuns,
}

pub fn run_server(port: u16, auth: &str, store_path: &Path) -> Result<()> {
    if RUNNING.swap(true, Ordering::SeqCst) {
        return Ok(());
    }
    let discovery = ExecHostDiscovery {
        pid: std::process::id(),
        port,
        token: auth.to_string(),
        started_at_ms: now_ms(),
    };
    write_discovery(&discovery)?;
    let store = Arc::new(TurnEventStore::open(store_path)?);
    store.recover_stale_active(now_ms(), &[])?;
    agent_doctor_prompt::enable_warm_sessions();
    let state = Arc::new(HostState {
        auth: auth.to_string(),
        store: store.clone(),
        runs: PromptRuns::default(),
    });
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let listener = TcpListener::bind(addr).with_context(|| format!("bind exec host {addr}"))?;
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                let state = state.clone();
                thread::spawn(move || {
                    if let Err(err) = serve_client(stream, state) {
                        eprintln!("[exec-host] client ended: {err:#}");
                    }
                });
            }
            Err(err) => {
                eprintln!("[exec-host] accept: {err}");
                thread::sleep(Duration::from_millis(100));
            }
        }
    }
    RUNNING.store(false, Ordering::SeqCst);
    Ok(())
}

pub fn serve_foreground() -> Result<()> {
    let port = crate::discovery::default_port();
    let disc = fresh_discovery(port);
    let path = crate::discovery::turn_db_path().context("turn db")?;
    write_discovery(&disc)?;
    run_server(port, &disc.token, &path)
}

fn serve_client(stream: TcpStream, state: Arc<HostState>) -> Result<()> {
    let socket = open_socket(stream)?;
    socket.serve(None, state);
    Ok(())
}
