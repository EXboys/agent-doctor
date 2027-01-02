//! Agent Doctor desktop launcher: starts the active generation, supervises
//! ready handshake + stability, and rolls back to LKG on failure.

use std::io;
use std::path::Path;
use std::process::Child;
use std::time::Duration;

use agent_doctor_launcher::child::{
    spawn_generation, supervise_until_stable, wait_child, LaunchOutcome,
};
use agent_doctor_launcher::cutover::{clear_cutover_request, read_cutover_request};
use agent_doctor_launcher::state_flow::{
    apply_promotion, apply_rollback, lkg_or_active, resolve_launch_gen,
};
use agent_doctor_release::{effective_release_root, read_current, CurrentState};

fn main() {
    if let Err(err) = run() {
        eprintln!("agent-doctor-launcher: {err}");
        std::process::exit(1);
    }
}

fn run() -> io::Result<()> {
    let root = effective_release_root()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "could not resolve release root"))?;
    std::fs::create_dir_all(&root)?;

    loop {
        let state = read_current(&root)?;
        let gen = match resolve_launch_gen(&state) {
            Some(g) => g,
            None => {
                eprintln!(
                    "No active release in {}. Run agent-doctor-publish first.",
                    root.display()
                );
                std::process::exit(2);
            }
        };

        let mut child = match spawn_generation(&root, &gen, false) {
            Ok(c) => c,
            Err(err) => {
                eprintln!("spawn {gen}: {err}");
                let outcome = LaunchOutcome {
                    promoted_to_lkg: false,
                    exit_code: None,
                    failure_reason: Some(format!("spawn failed: {err}")),
                };
                if handle_failed_launch(&root, &state, &gen, &outcome)?.is_break() {
                    std::process::exit(3);
                }
                continue;
            }
        };

        let outcome = supervise_until_stable(&root, &gen, &mut child);
        if !outcome.promoted_to_lkg {
            if handle_failed_launch(&root, &state, &gen, &outcome)?.is_break() {
                std::process::exit(3);
            }
            continue;
        }

        apply_promotion(&root, &gen)?;
        supervised_run(&root, &mut child)?;
    }
}

enum LoopAction {
    Continue,
    Break,
}

impl LoopAction {
    fn is_break(&self) -> bool {
        matches!(self, LoopAction::Break)
    }
}

fn handle_failed_launch(
    root: &Path,
    state: &CurrentState,
    failed_gen: &str,
    outcome: &LaunchOutcome,
) -> io::Result<LoopAction> {
    let Some(lkg) = lkg_or_active(state) else {
        return Ok(LoopAction::Break);
    };
    if lkg == failed_gen {
        return Ok(LoopAction::Break);
    }
    apply_rollback(root, failed_gen, &lkg, outcome)?;
    Ok(LoopAction::Continue)
}

fn supervised_run(root: &Path, child: &mut Child) -> io::Result<()> {
    loop {
        if let Some(_req) = read_cutover_request(root)? {
            clear_cutover_request(root)?;
            let _ = child.kill();
            let _ = wait_child(child);
            return Ok(());
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                eprintln!("desktop exited: {status}");
                return Ok(());
            }
            Ok(None) => {}
            Err(err) => return Err(err),
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}
