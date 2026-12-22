use std::fs;
use std::io;
use std::path::Path;

use crate::compiler::ir::EmitPlan;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct EmitSummary {
    pub written: usize,
    pub unchanged: usize,
}

/// Writes `EmitPlan` entries under `out_dir`, skipping files whose contents are unchanged.
pub fn emit(plan: &EmitPlan, out_dir: &Path) -> io::Result<EmitSummary> {
    let mut summary = EmitSummary::default();

    for (relative_path, contents) in plan.files() {
        let dest = out_dir.join(relative_path);

        if let Ok(existing) = fs::read_to_string(&dest)
            && existing == *contents
        {
            summary.unchanged += 1;
            continue;
        }

        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }

        fs::write(&dest, contents)?;
        summary.written += 1;
    }

    Ok(summary)
}
