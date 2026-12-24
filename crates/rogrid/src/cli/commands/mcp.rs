use std::path::PathBuf;
use std::process::ExitCode;

use crate::cli::output;
use crate::mcp;

pub fn run(path: Option<PathBuf>) -> ExitCode {
    let root_dir = match path {
        Some(dir) => {
            if !dir.is_dir() {
                output::print_error(
                    &format!("project directory `{}` does not exist", dir.display()),
                    None,
                );
                return ExitCode::FAILURE;
            }
            dir
        }
        None => match output::current_project_dir() {
            Ok(dir) => dir,
            Err(code) => return code,
        },
    };

    if let Err(err) = mcp::run_stdio(&root_dir) {
        output::print_error(&format!("MCP server failed: {err}"), None);
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}
