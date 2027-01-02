//! `agent-doctor-exec-host` — persistent local prompt runner.

use anyhow::Result;
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "agent-doctor-exec-host", about = "Agent Doctor execution host")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Bind loopback and run until exit.
    Run,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Commands::Run => agent_doctor_exec_host::server::serve_foreground()?,
    }
    Ok(())
}
