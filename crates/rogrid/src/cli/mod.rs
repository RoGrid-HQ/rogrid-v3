pub mod commands;
pub mod output;
pub mod style;

use std::collections::BTreeSet;
use std::num::NonZeroU16;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

use crate::config::SyncTool;
use crate::sync;
use commands::init::InitArgs;
use commands::plugin::PluginCommand;

#[derive(Debug, Parser)]
#[command(name = "rogrid", version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Create a new RoGrid project (interactive in a terminal, or flag-driven for agents).
    Init(InitArgs),
    /// Compile the project and emit Roblox output files.
    Build,
    /// Validate syntax, layout, realms, and imports without emitting files.
    Check,
    /// Build and watch for changes, rebuilding on save with the Studio Companion Hub.
    Dev {
        /// Port for the local Studio Companion server (127.0.0.1).
        #[arg(long)]
        port: Option<u16>,
        /// Run file watching without starting the Studio Companion server.
        #[arg(long)]
        no_companion: bool,
        /// Override the Studio sync tool for this session.
        #[arg(long, value_enum)]
        sync: Option<SyncTool>,
        /// Disable Studio sync for this session.
        #[arg(long, conflicts_with = "sync")]
        no_sync: bool,
        /// Override the sync port for a single project or one selected place.
        #[arg(long, value_name = "PORT")]
        sync_port: Option<NonZeroU16>,
        /// Sync only these comma-separated place names in a multi-place project.
        #[arg(long, value_name = "PLACES", value_delimiter = ',')]
        place: Vec<String>,
    },
    /// Install, update, inspect, or export the RoGrid Roblox Studio plugin.
    Plugin {
        #[command(subcommand)]
        command: PluginCommand,
    },
    /// Start the stdio MCP server for AI coding agents.
    Mcp {
        /// Project directory containing `rogrid.toml` (defaults to current directory).
        #[arg(long)]
        path: Option<PathBuf>,
    },
}

pub fn run() -> ExitCode {
    let cli = Cli::parse();

    match cli.command {
        Command::Init(args) => commands::init::run(args),
        Command::Build => commands::build::run(),
        Command::Check => commands::check::run(),
        Command::Dev {
            port,
            no_companion,
            sync,
            no_sync,
            sync_port,
            place,
        } => {
            let places: BTreeSet<_> = place
                .iter()
                .map(|name| name.trim())
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .collect();
            if !place.is_empty() && places.is_empty() {
                output::print_error("--place requires at least one place name", None);
                return ExitCode::FAILURE;
            }
            commands::dev::run(
                port,
                no_companion,
                sync::Options {
                    tool: if no_sync { Some(SyncTool::None) } else { sync },
                    port: sync_port.map(NonZeroU16::get),
                    places,
                },
            )
        }
        Command::Plugin { command } => commands::plugin::run(command),
        Command::Mcp { path } => commands::mcp::run(path),
    }
}
