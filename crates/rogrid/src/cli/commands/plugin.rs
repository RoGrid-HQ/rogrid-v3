use std::path::PathBuf;
use std::process::ExitCode;

use clap::Subcommand;

use crate::plugin::{self, PluginStatus, UninstallOutcome};

#[derive(Debug, Subcommand)]
pub enum PluginCommand {
    /// Install or update RoGrid.rbxmx in Roblox Studio's Plugins folder.
    Install {
        /// Install into a specific Plugins directory instead of auto-detecting.
        #[arg(long)]
        path: Option<PathBuf>,
    },
    /// Remove RoGrid.rbxmx from Roblox Studio's Plugins folder.
    Uninstall {
        /// Uninstall from a specific Plugins directory instead of auto-detecting.
        #[arg(long)]
        path: Option<PathBuf>,
    },
    /// Check whether RoGrid.rbxmx is installed and up to date.
    Status {
        /// Check a specific Plugins directory instead of auto-detecting.
        #[arg(long)]
        path: Option<PathBuf>,
    },
    /// Export RoGrid.rbxmx to a custom file path.
    Export {
        /// Destination file path (e.g. `dist/RoGrid.rbxmx`).
        file: PathBuf,
    },
}

pub fn run(command: PluginCommand) -> ExitCode {
    match command {
        PluginCommand::Install { path } => match plugin::install(path.as_deref()) {
            Ok(installed) => {
                for p in installed {
                    println!("rogrid: installed Studio plugin -> {}", p.display());
                }
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("error: {err}");
                ExitCode::FAILURE
            }
        },
        PluginCommand::Uninstall { path } => match plugin::uninstall(path.as_deref()) {
            Ok(outcomes) => {
                for outcome in outcomes {
                    match outcome {
                        UninstallOutcome::Removed(p) => {
                            println!("rogrid: removed Studio plugin -> {}", p.display());
                        }
                        UninstallOutcome::NotInstalled(p) => {
                            println!("rogrid: Studio plugin not installed at {}", p.display());
                        }
                    }
                }
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("error: {err}");
                ExitCode::FAILURE
            }
        },
        PluginCommand::Status { path } => match plugin::status(path.as_deref()) {
            Ok(statuses) => {
                for st in statuses {
                    match st {
                        PluginStatus::UpToDate { path, .. } => {
                            println!("rogrid: up to date -> {}", path.display());
                        }
                        PluginStatus::Outdated { path, .. } => {
                            println!(
                                "rogrid: outdated -> {} (run `rogrid plugin install` to update)",
                                path.display()
                            );
                        }
                        PluginStatus::NotInstalled { path } => {
                            println!(
                                "rogrid: not installed -> {} (run `rogrid plugin install`)",
                                path.display()
                            );
                        }
                        PluginStatus::Foreign { path, reason } => {
                            println!("rogrid: unmanaged -> {} ({reason})", path.display());
                        }
                    }
                }
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("error: {err}");
                ExitCode::FAILURE
            }
        },
        PluginCommand::Export { file } => match plugin::export(&file) {
            Ok(dest) => {
                println!("rogrid: exported Studio plugin -> {}", dest.display());
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("error: {err}");
                ExitCode::FAILURE
            }
        },
    }
}
