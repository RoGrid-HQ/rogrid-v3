use std::path::PathBuf;
use std::process::ExitCode;

use clap::Subcommand;

use crate::cli::output;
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
                    output::print_success("installed", &p.display().to_string());
                }
                ExitCode::SUCCESS
            }
            Err(err) => {
                output::print_error(&err.message, err.hint.as_deref());
                ExitCode::FAILURE
            }
        },
        PluginCommand::Uninstall { path } => match plugin::uninstall(path.as_deref()) {
            Ok(outcomes) => {
                for outcome in outcomes {
                    match outcome {
                        UninstallOutcome::Removed(p) => {
                            output::print_success("removed", &p.display().to_string());
                        }
                        UninstallOutcome::NotInstalled(p) => {
                            output::print_notice(
                                "-",
                                "not installed",
                                &p.display().to_string(),
                                None,
                            );
                        }
                    }
                }
                ExitCode::SUCCESS
            }
            Err(err) => {
                output::print_error(&err.message, err.hint.as_deref());
                ExitCode::FAILURE
            }
        },
        PluginCommand::Status { path } => match plugin::status(path.as_deref()) {
            Ok(statuses) => {
                for st in statuses {
                    match st {
                        PluginStatus::UpToDate { path, .. } => {
                            output::print_success("up to date", &path.display().to_string());
                        }
                        PluginStatus::Outdated { path, .. } => {
                            output::print_notice(
                                "!",
                                "outdated",
                                &path.display().to_string(),
                                Some("run `rogrid plugin install` to update"),
                            );
                        }
                        PluginStatus::NotInstalled { path } => {
                            output::print_notice(
                                "-",
                                "not installed",
                                &path.display().to_string(),
                                Some("run `rogrid plugin install`"),
                            );
                        }
                        PluginStatus::Foreign { path, reason } => {
                            output::print_notice(
                                "!",
                                "unmanaged",
                                &format!("{} ({reason})", path.display()),
                                None,
                            );
                        }
                    }
                }
                ExitCode::SUCCESS
            }
            Err(err) => {
                output::print_error(&err.message, err.hint.as_deref());
                ExitCode::FAILURE
            }
        },
        PluginCommand::Export { file } => match plugin::export(&file) {
            Ok(dest) => {
                output::print_success("exported", &dest.display().to_string());
                ExitCode::SUCCESS
            }
            Err(err) => {
                output::print_error(&err.message, err.hint.as_deref());
                ExitCode::FAILURE
            }
        },
    }
}
