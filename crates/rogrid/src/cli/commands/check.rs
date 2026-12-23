use std::process::ExitCode;

use crate::cli::output;
use crate::compiler::EmitMode;

pub fn run() -> ExitCode {
    let Ok(root_dir) = output::current_project_dir() else {
        return ExitCode::FAILURE;
    };

    match output::run_compile(&root_dir, false, EmitMode::Release) {
        Ok(_) => ExitCode::SUCCESS,
        Err(code) => code,
    }
}
