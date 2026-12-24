use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Component, Path};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::compiler::ir::EmitPlan;
use crate::compiler::layout::display_forward_slashes;
use crate::constants;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct EmitSummary {
    pub written: usize,
    pub unchanged: usize,
    pub removed: usize,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct OutManifest {
    #[serde(default)]
    external_files: BTreeSet<String>,
}

/// Writes `EmitPlan` entries under `out_dir`, skipping unchanged files, and prunes
/// stale generated files under `out_dir.join(managed_out_dir)` plus stale external
/// files (such as `.luaurc` files) previously created by RoGrid.
pub fn emit(plan: &EmitPlan, out_dir: &Path, managed_out_dir: &Path) -> io::Result<EmitSummary> {
    let managed_root = out_dir.join(managed_out_dir);
    let manifest_rel = managed_out_dir.join(constants::OUT_MANIFEST_FILE_NAME);
    let companion_lock_rel = managed_out_dir.join(constants::COMPANION_LOCKFILE_NAME);
    let manifest_path = out_dir.join(&manifest_rel);

    // Reject symlinks on the managed output root, manifest, and every planned destination
    // before touching the filesystem so RoGrid can never write or delete outside `out_dir`.
    reject_symlinks_under(out_dir, managed_out_dir)?;
    reject_symlinks_under(out_dir, &manifest_rel)?;
    for relative_path in plan.files().keys() {
        reject_symlinks_under(out_dir, relative_path)?;
    }

    let prev_manifest = verify_and_load_manifest(&managed_root, &manifest_path, managed_out_dir)?;

    // Claim ownership of `managed_root` before writing any files so an interrupted
    // first build can never leave an unmanaged non-empty output directory behind.
    if !manifest_path.is_file() {
        fs::create_dir_all(&managed_root)?;
        let initial_json = serde_json::to_string_pretty(&OutManifest::default())
            .map_err(|err| io::Error::other(format!("serialize manifest: {err}")))?
            + "\n";
        fs::write(&manifest_path, initial_json)?;
    }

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

    let current_external: BTreeSet<String> = plan
        .files()
        .keys()
        .filter(|rel| !rel.starts_with(managed_out_dir))
        .map(|rel| display_forward_slashes(rel))
        .collect();

    fs::create_dir_all(&managed_root)?;
    let manifest = OutManifest {
        external_files: current_external.clone(),
    };
    let manifest_json = serde_json::to_string_pretty(&manifest)
        .map_err(|err| io::Error::other(format!("serialize manifest: {err}")))?
        + "\n";
    if fs::read_to_string(&manifest_path).ok().as_deref() != Some(manifest_json.as_str()) {
        fs::write(&manifest_path, manifest_json)?;
    }

    if managed_root.is_dir() {
        prune_stale_entries(
            &managed_root,
            out_dir,
            &manifest_rel,
            &companion_lock_rel,
            plan,
            &mut summary,
        )?;
    }

    for stale_rel in prev_manifest.external_files.difference(&current_external) {
        let rel_path = Path::new(stale_rel);
        if !is_safe_relative_path(rel_path) {
            continue;
        }
        reject_symlinks_under(out_dir, rel_path)?;
        let stale_path = out_dir.join(rel_path);
        if stale_path.is_file() {
            prune_stale_external_file(&stale_path, &mut summary)?;
        }
    }

    Ok(summary)
}

fn prune_stale_external_file(stale_path: &Path, summary: &mut EmitSummary) -> io::Result<()> {
    // Only `.luaurc` is an external artifact managed by RoGrid outside `managed_out_dir`.
    // Never delete arbitrary paths even if a stale or tampered manifest references them.
    if stale_path.file_name().and_then(|n| n.to_str()) != Some(constants::LUAURC_FILE_NAME) {
        return Ok(());
    }

    let raw = fs::read_to_string(stale_path)?;
    let Ok(Value::Object(mut obj)) = serde_json::from_str::<Value>(&raw) else {
        // Never delete a malformed or non-object `.luaurc` we cannot safely inspect.
        return Ok(());
    };
    if obj.remove("aliases").is_none() {
        return Ok(());
    }
    if obj.is_empty() {
        fs::remove_file(stale_path)?;
        summary.removed += 1;
    } else {
        let serialized = serde_json::to_string_pretty(&Value::Object(obj))
            .map_err(|err| io::Error::other(format!("serialize .luaurc: {err}")))?
            + "\n";
        fs::write(stale_path, serialized)?;
        summary.written += 1;
    }
    Ok(())
}

fn verify_and_load_manifest(
    managed_root: &Path,
    manifest_path: &Path,
    managed_out_dir: &Path,
) -> io::Result<OutManifest> {
    if !managed_root.exists() {
        return Ok(OutManifest::default());
    }

    if !managed_root.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "refusing to write to `{}`: path exists and is not a directory",
                display_forward_slashes(managed_out_dir)
            ),
        ));
    }

    if manifest_path.is_file() {
        let raw = fs::read_to_string(manifest_path)?;
        return serde_json::from_str(&raw).map_err(|err| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "failed to parse RoGrid manifest `{}`: {err}",
                    display_forward_slashes(
                        &managed_out_dir.join(constants::OUT_MANIFEST_FILE_NAME)
                    )
                ),
            )
        });
    }

    let has_foreign_entry = fs::read_dir(managed_root)?.any(|entry| {
        entry
            .ok()
            .and_then(|e| e.file_name().into_string().ok())
            .is_none_or(|name| name != constants::COMPANION_LOCKFILE_NAME)
    });
    if has_foreign_entry {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "refusing to write to `{}`: directory is not empty and was not created by RoGrid",
                display_forward_slashes(managed_out_dir)
            ),
        ));
    }

    Ok(OutManifest::default())
}

fn is_safe_relative_path(path: &Path) -> bool {
    let mut has_normal = false;
    for component in path.components() {
        match component {
            Component::Normal(_) => has_normal = true,
            _ => return false,
        }
    }
    has_normal
}

fn reject_symlinks_under(base_dir: &Path, relative_path: &Path) -> io::Result<()> {
    if !is_safe_relative_path(relative_path) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "refusing to write unsafe path `{}` outside the output directory",
                display_forward_slashes(relative_path)
            ),
        ));
    }

    let mut cur = base_dir.to_path_buf();
    for component in relative_path.components() {
        cur.push(component);
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        format!(
                            "refusing to follow symlink at `{}`",
                            display_forward_slashes(
                                cur.strip_prefix(base_dir).unwrap_or(relative_path)
                            )
                        ),
                    ));
                }
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => break,
            Err(err) => return Err(err),
        }
    }

    Ok(())
}

fn prune_stale_entries(
    dir: &Path,
    out_dir: &Path,
    manifest_rel: &Path,
    companion_lock_rel: &Path,
    plan: &EmitPlan,
    summary: &mut EmitSummary,
) -> io::Result<bool> {
    let mut has_remaining = false;

    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let file_type = entry.file_type()?;

        if file_type.is_symlink() {
            let rel = path.strip_prefix(out_dir).unwrap_or(&path);
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "refusing to follow symlink at `{}`",
                    display_forward_slashes(rel)
                ),
            ));
        }

        if file_type.is_dir() {
            if prune_stale_entries(
                &path,
                out_dir,
                manifest_rel,
                companion_lock_rel,
                plan,
                summary,
            )? {
                has_remaining = true;
            } else {
                fs::remove_dir(&path)?;
            }
        } else {
            let rel = path
                .strip_prefix(out_dir)
                .expect("managed entry must reside under out_dir");
            if rel == manifest_rel || rel == companion_lock_rel {
                has_remaining = true;
            } else if !plan.files().contains_key(rel) {
                fs::remove_file(&path)?;
                summary.removed += 1;
            } else {
                has_remaining = true;
            }
        }
    }

    Ok(has_remaining)
}
