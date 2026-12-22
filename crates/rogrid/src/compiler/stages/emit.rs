use std::fs;
use std::io;
use std::path::Path;

use crate::compiler::ir::EmitPlan;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct EmitSummary {
    pub written: usize,
    pub unchanged: usize,
    pub removed: usize,
}

/// Writes `EmitPlan` entries under `out_dir`, skipping unchanged files, and prunes
/// stale generated files under `out_dir.join(managed_out_dir)` no longer in `plan`.
pub fn emit(plan: &EmitPlan, out_dir: &Path, managed_out_dir: &Path) -> io::Result<EmitSummary> {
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

    let managed_root = out_dir.join(managed_out_dir);
    if managed_root.is_dir() {
        prune_stale_entries(&managed_root, out_dir, plan, &mut summary)?;
    }

    Ok(summary)
}

fn prune_stale_entries(
    dir: &Path,
    out_dir: &Path,
    plan: &EmitPlan,
    summary: &mut EmitSummary,
) -> io::Result<bool> {
    let mut has_remaining = false;

    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let file_type = entry.file_type()?;

        if file_type.is_dir() {
            if prune_stale_entries(&path, out_dir, plan, summary)? {
                has_remaining = true;
            } else {
                fs::remove_dir(&path)?;
            }
        } else {
            let rel = path
                .strip_prefix(out_dir)
                .expect("managed entry must reside under out_dir");
            if !plan.files().contains_key(rel) {
                fs::remove_file(&path)?;
                summary.removed += 1;
            } else {
                has_remaining = true;
            }
        }
    }

    Ok(has_remaining)
}
