pub mod commands;
pub mod output;

use std::process::ExitCode;

use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(name = "rogrid")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Compile the project and emit Roblox output files.
    Build,
    /// Validate syntax, layout, realms, and imports without emitting files.
    Check,
    /// Build and watch for changes, rebuilding on save.
    Dev,
}

pub fn run() -> ExitCode {
    let cli = Cli::parse();

    match cli.command {
        Command::Build => commands::build::run(),
        Command::Check => commands::check::run(),
        Command::Dev => commands::dev::run(),
    }
}
