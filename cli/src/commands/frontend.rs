use std::path::PathBuf;

use agent_doctor_core::frontend_release::{
    clear_staged_frontend, effective_agent_doctor_home, publish_frontend_dist,
    read_frontend_current, rollback_frontend_to_lkg,
};
use anyhow::{Context, Result};

#[derive(clap::Subcommand)]
pub enum FrontendAction {
    /// Copy a built `desktop/dist` into a new generation and activate it.
    Publish {
        #[arg(long)]
        dist: PathBuf,
    },
    /// Set active frontend to last-known-good generation.
    RollbackLkg,
    /// Clear staged frontend so the embedded UI is used.
    UseBundled,
    /// Show active / lkg generation ids.
    Status,
}

pub fn run(action: FrontendAction) -> Result<()> {
    match action {
        FrontendAction::Publish { dist } => {
            let home = effective_agent_doctor_home();
            let result = publish_frontend_dist(&home, &dist)
                .with_context(|| format!("publish frontend from {}", dist.display()))?;
            println!("published generation {}", result.generation_id);
            if !result.pruned.removed.is_empty() {
                println!("pruned: {}", result.pruned.removed.join(", "));
            }
        }
        FrontendAction::RollbackLkg => {
            let home = effective_agent_doctor_home();
            let state = rollback_frontend_to_lkg(&home)?;
            println!("active={:?} lkg={:?}", state.active, state.lkg);
        }
        FrontendAction::UseBundled => {
            let home = effective_agent_doctor_home();
            let state = clear_staged_frontend(&home)?;
            println!("cleared staged frontend; active={:?}", state.active);
        }
        FrontendAction::Status => {
            let home = effective_agent_doctor_home();
            let state = read_frontend_current(&home)?;
            println!("active={:?} lkg={:?}", state.active, state.lkg);
        }
    }
    Ok(())
}
