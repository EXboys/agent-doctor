//! Agent Doctor desktop launcher: starts the active generation, supervises
//! ready handshake + stability, and rolls back to LKG on failure.

use std::io;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::time::Duration;

use agent_doctor_launcher::app_bundle::ensure_app_bundle_bootstrap;
use agent_doctor_launcher::bootstrap::run_bootstrap;
use agent_doctor_launcher::child::{
    refuse_if_misconfigured_desktop_payload, spawn_generation, supervise_until_stable, LaunchKind,
    LaunchOutcome,
};
use agent_doctor_launcher::cutover::{
    clear_cutover_request, graceful_stop_child, read_cutover_request,
    supervised_exit_after_child_gone, SupervisedRunExit,
};
use agent_doctor_launcher::pid::{clear_launcher_pid, record_launcher_pid};
use agent_doctor_launcher::state_flow::{
    apply_promotion, apply_rollback, lkg_or_active, resolve_launch_gen,
};
use agent_doctor_release::clear_desktop_quit_request;
use agent_doctor_release::{effective_release_root, read_current, CurrentState};

fn main() {
    if let Err(err) = dispatch() {
        eprintln!("agent-doctor-launcher: {err}");
        std::process::exit(1);
    }
}

fn dispatch() -> io::Result<()> {
    let mut args = std::env::args().skip(1).peekable();
    match args.peek().map(String::as_str) {
        Some("bootstrap") => {
            args.next();
            let install_dir = args.next().ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "bootstrap needs path")
            })?;
            let install_dir = PathBuf::from(install_dir);
            run_bootstrap(&install_dir)?;
            Ok(())
        }
        _ => run_supervisor(),
    }
}

fn run_supervisor() -> io::Result<()> {
    refuse_if_misconfigured_desktop_payload()?;
    agent_doctor_launcher::shutdown::install_handlers();
    ensure_app_bundle_bootstrap()?;
    let root = effective_release_root()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "could not resolve release root"))?;
    std::fs::create_dir_all(&root)?;
    record_launcher_pid(&root)?;

    let result = supervisor_loop(&root);
    clear_launcher_pid(&root);
    result
}

fn supervisor_loop(root: &Path) -> io::Result<()> {
    loop {
        if agent_doctor_launcher::shutdown::requested() {
            return Ok(());
        }
        let state = read_current(root)?;
        let gen = match resolve_launch_gen(&state) {
            Some(g) => g,
            None => {
                eprintln!(
                    "No active release in {}. Run agent-doctor-publish or reinstall.",
                    root.display()
                );
                std::process::exit(2);
            }
        };

        let _ = clear_desktop_quit_request(root);
        let mut child = match spawn_generation(root, &gen, false) {
            Ok(c) => c,
            Err(err) => {
                eprintln!("spawn {gen}: {err}");
                let outcome = LaunchOutcome {
                    launch_kind: LaunchKind::Failed,
                    exit_code: None,
                    failure_reason: Some(format!("spawn failed: {err}")),
                };
                if handle_failed_launch(root, &state, &gen, &outcome)?.is_break() {
                    std::process::exit(3);
                }
                continue;
            }
        };

        let outcome = supervise_until_stable(root, &gen, &mut child);
        if agent_doctor_launcher::shutdown::requested() {
            return Ok(());
        }
        match outcome.launch_kind {
            LaunchKind::Failed => {
                if handle_failed_launch(root, &state, &gen, &outcome)?.is_break() {
                    std::process::exit(3);
                }
                continue;
            }
            LaunchKind::UserQuitDuringHandshake => {
                let quit_fail = LaunchOutcome {
                    launch_kind: LaunchKind::Failed,
                    exit_code: outcome.exit_code,
                    failure_reason: Some("exited before ready signal".into()),
                };
                if state.pending.as_deref() == Some(gen.as_str()) {
                    if handle_failed_launch(root, &state, &gen, &quit_fail)?.is_break() {
                        std::process::exit(3);
                    }
                    continue;
                }
                return Ok(());
            }
            LaunchKind::ReadyStable | LaunchKind::UserQuitAfterReady => {
                apply_promotion(root, &gen)?;
            }
        }
        if matches!(outcome.launch_kind, LaunchKind::UserQuitAfterReady) {
            return Ok(());
        }
        match supervised_run(root, &mut child)? {
            SupervisedRunExit::Cutover => continue,
            SupervisedRunExit::UserQuit => return Ok(()),
        }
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

fn supervised_run(root: &Path, child: &mut Child) -> io::Result<SupervisedRunExit> {
    loop {
        if agent_doctor_launcher::shutdown::requested() {
            graceful_stop_child(root, child, Duration::from_secs(45))?;
            return Ok(SupervisedRunExit::UserQuit);
        }
        if let Some(_req) = read_cutover_request(root)? {
            clear_cutover_request(root)?;
            graceful_stop_child(root, child, Duration::from_secs(45))?;
            let _ = clear_desktop_quit_request(root);
            return Ok(SupervisedRunExit::Cutover);
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                eprintln!("desktop exited: {status}");
                return supervised_exit_after_child_gone(root);
            }
            Ok(None) => {}
            Err(err) => return Err(err),
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}
