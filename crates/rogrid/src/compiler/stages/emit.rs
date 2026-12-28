use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Write};
use std::path::{Component, Path};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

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
        write_atomic(&manifest_path, &initial_json)?;
    }

    let mut summary = EmitSummary::default();

    for (relative_path, contents) in plan.write_order() {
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

        write_atomic(&dest, contents)?;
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
        write_atomic(&manifest_path, &manifest_json)?;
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

/// Keep the old file readable until its complete replacement is ready, including
/// when a language server reloads a sourcemap during a dev build.
fn write_atomic(dest: &Path, contents: &str) -> io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let (temp, mut file) = loop {
        let temp = dest.with_file_name(format!(
            "{}.{}.{}",
            constants::EMIT_TEMP_PREFIX,
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        match fs::File::create_new(&temp) {
            Ok(file) => break (temp, file),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    };
    let result = (|| {
        file.write_all(contents.as_bytes())?;
        #[cfg(unix)]
        if let Ok(meta) = fs::symlink_metadata(dest)
            && meta.is_file()
        {
            file.set_permissions(meta.permissions())?;
        }
        drop(file);
        retry_rename(|| fs::rename(&temp, dest))
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

fn retry_rename(mut rename: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    for _ in 0..constants::EMIT_RENAME_RETRIES {
        match rename() {
            Err(err) if transient_rename_error(&err) => {
                std::thread::sleep(Duration::from_millis(constants::EMIT_RENAME_RETRY_DELAY_MS));
            }
            result => return result,
        }
    }
    rename()
}

fn transient_rename_error(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::PermissionDenied
        || (cfg!(windows)
            && matches!(
                error.raw_os_error(),
                Some(
                    constants::WINDOWS_ERROR_ACCESS_DENIED
                        | constants::WINDOWS_ERROR_SHARING_VIOLATION
                )
            ))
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
        write_atomic(stale_path, &serialized)?;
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

    let has_foreign_entry = !manifest_path.is_file()
        && fs::read_dir(managed_root)?.any(|entry| {
            let Ok(entry) = entry else { return true };
            let name = entry.file_name();
            name != constants::COMPANION_LOCKFILE_NAME
                && !(is_temp(&entry) && entry.file_type().is_ok_and(|kind| kind.is_file()))
        });
    // Another first build may have published the manifest during read_dir.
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

fn is_temp(entry: &fs::DirEntry) -> bool {
    entry
        .file_name()
        .to_string_lossy()
        .starts_with(constants::EMIT_TEMP_PREFIX)
}

fn active_temp(entry: &fs::DirEntry) -> bool {
    is_temp(entry)
        && entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|mtime| mtime.elapsed().ok())
            .is_none_or(|age| age <= Duration::from_secs(constants::EMIT_STALE_TEMP_AGE_SECS))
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
        let file_type = match entry.file_type() {
            Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
            result => result?,
        };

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
                match fs::remove_dir(&path) {
                    // A concurrent writer may already have pruned the directory
                    // or created a new file since we finished scanning it.
                    Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
                    Err(err) if err.kind() == io::ErrorKind::DirectoryNotEmpty => {
                        has_remaining = true
                    }
                    result => result?,
                }
            }
        } else {
            let rel = path
                .strip_prefix(out_dir)
                .expect("managed entry must reside under out_dir");
            if rel == manifest_rel || rel == companion_lock_rel || active_temp(&entry) {
                has_remaining = true;
            } else if !plan.files().contains_key(rel) {
                match fs::remove_file(&path) {
                    Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
                    result => result?,
                }
                summary.removed += 1;
            } else {
                has_remaining = true;
            }
        }
    }

    Ok(has_remaining)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_only_transient_rename_failures_and_stops_at_the_limit() {
        for code in [
            constants::WINDOWS_ERROR_ACCESS_DENIED,
            constants::WINDOWS_ERROR_SHARING_VIOLATION,
        ] {
            let err = io::Error::from_raw_os_error(code);
            assert_eq!(
                transient_rename_error(&err),
                cfg!(windows) || err.kind() == io::ErrorKind::PermissionDenied
            );
        }
        let mut attempts = 0;
        retry_rename(|| {
            attempts += 1;
            if attempts == 1 {
                Err(io::ErrorKind::PermissionDenied.into())
            } else {
                Ok(())
            }
        })
        .unwrap();
        assert_eq!(attempts, 2);
        for (kind, expected) in [
            (
                io::ErrorKind::PermissionDenied,
                constants::EMIT_RENAME_RETRIES + 1,
            ),
            (io::ErrorKind::InvalidInput, 1),
        ] {
            let mut attempts = 0;
            let error = retry_rename(|| {
                attempts += 1;
                Err(kind.into())
            })
            .unwrap_err();
            assert_eq!(error.kind(), kind);
            assert_eq!(attempts, expected);
        }
    }
}
