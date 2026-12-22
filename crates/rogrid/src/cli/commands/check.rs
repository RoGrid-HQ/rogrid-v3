use std::process::ExitCode;

use crate::cli::output;

pub fn run() -> ExitCode {
    let Ok(root_dir) = output::current_project_dir() else {
        return ExitCode::FAILURE;
    };

    match output::run_compile(&root_dir, false) {
        Ok(_) => ExitCode::SUCCESS,
        Err(code) => code,
    }
}
