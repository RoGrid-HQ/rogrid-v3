use std::env;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use crate::compiler::diagnostics::{Diagnostic, Severity};
use crate::compiler::layout::display_forward_slashes;
use crate::compiler::{CompileOptions, CompileOutput, compile};

pub fn current_project_dir() -> Result<PathBuf, ExitCode> {
    env::current_dir().map_err(|err| {
        eprintln!("error: failed to read current directory: {err}");
        ExitCode::FAILURE
    })
}

pub fn run_compile(root_dir: &Path, emit: bool) -> Result<CompileOutput, ExitCode> {
    let started = Instant::now();
    let options = CompileOptions {
        root_dir: root_dir.to_path_buf(),
        out_dir: emit.then(|| root_dir.to_path_buf()),
    };

    let output = match compile(&options) {
        Ok(output) => output,
        Err(err) => {
            eprintln!("error: {err}");
            return Err(ExitCode::FAILURE);
        }
    };

    for diag in output.diagnostics.items() {
        eprintln!("{}", format_diagnostic(diag));
    }

    if output.diagnostics.has_errors() {
        let error_count = output
            .diagnostics
            .items()
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .count();
        eprintln!(
            "rogrid: failed with {error_count} error{}",
            if error_count == 1 { "" } else { "s" }
        );
        return Err(ExitCode::FAILURE);
    }

    let elapsed_ms = started.elapsed().as_millis();
    let module_count = output.project.modules.len();

    if let Some(summary) = output.emit_summary {
        if summary.removed > 0 {
            println!(
                "rogrid: built {module_count} module{} ({} written, {} unchanged, {} removed) in {elapsed_ms}ms",
                if module_count == 1 { "" } else { "s" },
                summary.written,
                summary.unchanged,
                summary.removed
            );
        } else {
            println!(
                "rogrid: built {module_count} module{} ({} written, {} unchanged) in {elapsed_ms}ms",
                if module_count == 1 { "" } else { "s" },
                summary.written,
                summary.unchanged
            );
        }
    } else {
        println!(
            "rogrid: checked {module_count} module{} with 0 errors in {elapsed_ms}ms",
            if module_count == 1 { "" } else { "s" }
        );
    }

    Ok(output)
}

pub fn format_diagnostic(diag: &Diagnostic) -> String {
    let severity = match diag.severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
    };

    let location = match (&diag.file, diag.span) {
        (Some(file), Some(span)) => format!(
            "{}:{}:{}",
            display_forward_slashes(file),
            span.begin.line + 1,
            span.begin.column + 1
        ),
        (Some(file), None) => display_forward_slashes(file),
        (None, _) => String::new(),
    };

    if location.is_empty() {
        format!("{severity} [{}]: {}", diag.code, diag.message)
    } else {
        format!("{location} {severity} [{}]: {}", diag.code, diag.message)
    }
}
