use std::io;
use std::path::Path;
use std::time::SystemTime;

use agent_doctor_release::{read_current, write_current_atomic, CurrentState, FailureRecord};

use crate::child::LaunchOutcome;

pub fn apply_promotion(root: &Path, gen_id: &str) -> io::Result<()> {
    let mut state = read_current(root)?;
    state.active = Some(gen_id.to_string());
    state.lkg = Some(gen_id.to_string());
    state.pending = None;
    state.last_failure = None;
    write_current_atomic(root, &state)
}

pub fn apply_rollback(
    root: &Path,
    failed_gen: &str,
    lkg: &str,
    outcome: &LaunchOutcome,
) -> io::Result<()> {
    let mut state = read_current(root)?;
    state.active = Some(lkg.to_string());
    state.pending = None;
    state.last_failure = Some(FailureRecord {
        generation: failed_gen.to_string(),
        reason: outcome
            .failure_reason
            .clone()
            .unwrap_or_else(|| "launch failed".into()),
        detail: outcome.exit_code.map(|c| format!("exit code {c}")),
        at: format_system_time(SystemTime::now()),
    });
    write_current_atomic(root, &state)
}

pub fn set_pending(root: &Path, gen_id: &str) -> io::Result<()> {
    let mut state = read_current(root)?;
    state.pending = Some(gen_id.to_string());
    write_current_atomic(root, &state)
}

pub fn resolve_launch_gen(state: &CurrentState) -> Option<String> {
    state
        .pending
        .clone()
        .or_else(|| state.active.clone())
        .or_else(|| state.lkg.clone())
}

pub fn lkg_or_active(state: &CurrentState) -> Option<String> {
    state.lkg.clone().or_else(|| state.active.clone())
}

fn format_system_time(t: SystemTime) -> String {
    use std::time::UNIX_EPOCH;
    let dur = t.duration_since(UNIX_EPOCH).unwrap_or_default();
    format!("{}", dur.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_doctor_release::{read_current, write_current_atomic};

    #[test]
    fn rollback_records_failure_and_restores_lkg() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write_current_atomic(
            root,
            &CurrentState {
                active: Some("bad".into()),
                lkg: Some("good".into()),
                pending: Some("bad".into()),
                last_failure: None,
            },
        )
        .unwrap();
        let outcome = crate::child::LaunchOutcome {
            launch_kind: crate::child::LaunchKind::Failed,
            exit_code: Some(1),
            failure_reason: Some("crashed".into()),
        };
        apply_rollback(root, "bad", "good", &outcome).unwrap();
        let state = read_current(root).unwrap();
        assert_eq!(state.active.as_deref(), Some("good"));
        assert!(state.pending.is_none());
        assert_eq!(
            state.last_failure.as_ref().map(|f| f.generation.as_str()),
            Some("bad")
        );
    }

    #[test]
    fn pending_wins_for_launch_target() {
        let state = CurrentState {
            active: Some("a".into()),
            lkg: Some("l".into()),
            pending: Some("p".into()),
            last_failure: None,
        };
        assert_eq!(resolve_launch_gen(&state), Some("p".into()));
    }
}
