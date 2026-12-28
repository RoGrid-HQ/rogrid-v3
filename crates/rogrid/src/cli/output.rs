use std::collections::BTreeMap;
use std::env;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use crate::cli::style::Styler;
use crate::compiler::diagnostics::{Diagnostic, Severity};
use crate::compiler::layout::display_forward_slashes;
use crate::compiler::{CompileError, CompileOptions, CompileOutput, EmitMode, compile};
use crate::sync::Target;

const KV_LABEL_WIDTH: usize = 11;
const STATUS_LABEL_WIDTH: usize = 12;

pub fn current_project_dir() -> Result<PathBuf, ExitCode> {
    env::current_dir().map_err(|err| {
        print_error(&format!("failed to read current directory: {err}"), None);
        ExitCode::FAILURE
    })
}

pub fn print_error(message: &str, hint: Option<&str>) {
    let s = Styler::stderr();
    eprintln!("{} {}", s.red_bold("error:"), message);
    if let Some(hint) = hint {
        eprintln!("  {} {}", s.dim("hint:"), s.dim(hint));
    }
}

pub fn print_warning(message: &str, hint: Option<&str>) {
    let s = Styler::stderr();
    eprintln!("{} {}", s.yellow_bold("warn:"), message);
    if let Some(hint) = hint {
        eprintln!("  {} {}", s.dim("hint:"), s.dim(hint));
    }
}

pub fn print_success(label: &str, detail: &str) {
    let s = Styler::stdout();
    let padded = format!("{label:<STATUS_LABEL_WIDTH$}");
    println!("{} {} {}", s.green_bold("✓"), s.bold(&padded), detail);
}

pub fn print_notice(symbol: &str, label: &str, detail: &str, hint: Option<&str>) {
    let s = Styler::stdout();
    let padded = format!("{label:<STATUS_LABEL_WIDTH$}");
    let styled_sym = if symbol == "!" {
        s.yellow_bold(symbol)
    } else {
        s.dim(symbol)
    };
    println!("{styled_sym} {} {}", s.bold(&padded), detail);
    if let Some(hint) = hint {
        println!("  {} {}", s.dim("hint:"), s.dim(hint));
    }
}

pub fn print_dev_header() {
    let s = Styler::stdout();
    println!(
        "{} {}",
        s.blue_bold("rogrid"),
        s.dim(format!("v{}", env!("CARGO_PKG_VERSION")))
    );
    println!();
}

pub fn print_kv(label: &str, value: &str) {
    let s = Styler::stdout();
    let padded = format!("{label:<KV_LABEL_WIDTH$}");
    println!("  {} {}", s.dim(&padded), value);
}

pub(crate) fn print_sync<'a>(place_order: &[String], targets: impl Iterator<Item = &'a Target>) {
    let targets: BTreeMap<_, _> = targets.map(|t| (t.place.as_deref(), t)).collect();
    let Some(first) = targets.values().next() else {
        print_kv("sync", "stopped");
        return;
    };
    let tool = first.tool.as_str();
    let ids = |target: &Target| {
        if target.place_ids.is_empty() {
            String::new()
        } else {
            format!("  place_ids {:?}", target.place_ids)
        }
    };
    if first.place.is_none() {
        print_kv(
            "sync",
            &format!("{tool} (localhost:{}){}", first.port, ids(first)),
        );
        return;
    }

    print_kv("sync", tool);
    let width = targets
        .keys()
        .filter_map(|name| name.map(str::len))
        .max()
        .unwrap_or_default();
    for name in place_order {
        if let Some(target) = targets.get(&Some(name.as_str())) {
            print_kv(
                "",
                &format!("{name:<width$}  localhost:{}{}", target.port, ids(target)),
            );
        }
    }
}

pub fn print_compile_error(err: &CompileError) {
    let hint = match err {
        CompileError::Config(cfg_err) => cfg_err.hint(),
        CompileError::Io(_) => None,
    };
    print_error(&err.to_string(), hint);
}

pub fn run_compile(
    root_dir: &Path,
    emit: bool,
    emit_mode: EmitMode,
) -> Result<CompileOutput, ExitCode> {
    let started = Instant::now();
    let options = CompileOptions {
        root_dir: root_dir.to_path_buf(),
        out_dir: emit.then(|| root_dir.to_path_buf()),
        emit_mode,
    };

    let output = match compile(&options) {
        Ok(output) => output,
        Err(err) => {
            print_compile_error(&err);
            return Err(ExitCode::FAILURE);
        }
    };

    print_compile_outcome(&output, started.elapsed().as_millis(), false);
    if output.diagnostics.has_errors() {
        return Err(ExitCode::FAILURE);
    }
    Ok(output)
}

/// Runs compilation for `rogrid dev` without aborting on diagnostics so live errors
/// can be published to the Companion Hub while keeping the watcher running.
pub fn run_dev_compile(
    root_dir: &Path,
    kv_format: bool,
) -> Result<(CompileOutput, u128), CompileError> {
    let started = Instant::now();
    let options = CompileOptions {
        root_dir: root_dir.to_path_buf(),
        out_dir: Some(root_dir.to_path_buf()),
        emit_mode: EmitMode::Dev,
    };

    let output = compile(&options)?;
    let elapsed_ms = started.elapsed().as_millis();
    print_compile_outcome(&output, elapsed_ms, kv_format);
    Ok((output, elapsed_ms))
}

fn print_compile_outcome(output: &CompileOutput, elapsed_ms: u128, kv_format: bool) {
    let err_styler = Styler::stderr();
    for diag in output.diagnostics.items() {
        eprintln!("{}", format_diagnostic_styled(diag, err_styler));
    }

    if output.diagnostics.has_errors() {
        let error_count = output
            .diagnostics
            .items()
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .count();
        eprintln!(
            "\n{} failed with {error_count} error{}",
            err_styler.red_bold("✗"),
            if error_count == 1 { "" } else { "s" }
        );
        return;
    }

    let s = Styler::stdout();
    let module_count = output.project.modules.len();
    let modules_str = format!(
        "{module_count} module{}",
        if module_count == 1 { "" } else { "s" }
    );
    let time_str = s.dim(format!("in {elapsed_ms}ms"));

    if kv_format {
        print_kv("build", &format!("{modules_str} {time_str}"));
        return;
    }

    if let Some(summary) = output.emit_summary {
        let counts = if summary.removed > 0 {
            format!(
                "({} written, {} unchanged, {} removed)",
                summary.written, summary.unchanged, summary.removed
            )
        } else {
            format!(
                "({} written, {} unchanged)",
                summary.written, summary.unchanged
            )
        };
        println!(
            "{} built {} {} {}",
            s.green_bold("✓"),
            s.bold(&modules_str),
            s.dim(&counts),
            time_str
        );
    } else {
        println!(
            "{} checked {} {} {}",
            s.green_bold("✓"),
            s.bold(&modules_str),
            s.dim("with 0 errors"),
            time_str
        );
    }
}

pub fn format_diagnostic(diag: &Diagnostic) -> String {
    format_diagnostic_styled(diag, Styler::plain())
}

fn format_diagnostic_styled(diag: &Diagnostic, s: Styler) -> String {
    let header = match diag.severity {
        Severity::Error => s.red_bold(format!("error[{}]:", diag.code)),
        Severity::Warning => s.yellow_bold(format!("warn[{}]:", diag.code)),
    };

    let location = match (&diag.file, diag.span) {
        (Some(file), Some(span)) => Some(format!(
            "{}:{}:{}",
            display_forward_slashes(file),
            span.begin.line + 1,
            span.begin.column + 1
        )),
        (Some(file), None) => Some(display_forward_slashes(file)),
        (None, _) => None,
    };

    match location {
        Some(loc) => format!(
            "{header} {}\n  {} {}",
            diag.message,
            s.dim("-->"),
            s.cyan(loc)
        ),
        None => format!("{header} {}", diag.message),
    }
}
