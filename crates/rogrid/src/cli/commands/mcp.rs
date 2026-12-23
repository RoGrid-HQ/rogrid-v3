use std::path::PathBuf;
use std::process::ExitCode;

use crate::cli::output;
use crate::mcp;

pub fn run(path: Option<PathBuf>) -> ExitCode {
    let root_dir = match path {
        Some(dir) => dir,
        None => match output::current_project_dir() {
            Ok(dir) => dir,
            Err(code) => return code,
        },
    };

    if let Err(err) = mcp::run_stdio(&root_dir) {
        eprintln!("error: MCP server failed: {err}");
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}
