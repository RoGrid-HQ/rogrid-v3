use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::config;
use crate::constants;

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

pub fn canonical_project_root(project_root: &Path) -> String {
    let canonical = fs::canonicalize(project_root).unwrap_or_else(|_| project_root.to_path_buf());
    canonical.to_string_lossy().into_owned()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompanionLockfile {
    pub protocol_version: u32,
    pub port: u16,
    pub pid: u32,
    pub project: String,
    pub project_root: String,
    pub places: Vec<String>,
}

impl CompanionLockfile {
    pub fn path_for_project(project_root: &Path) -> PathBuf {
        let out_dir = config::load(project_root)
            .map(|cfg| cfg.out_dir_path())
            .unwrap_or_else(|_| PathBuf::from(constants::DEFAULT_OUT_DIR));
        project_root
            .join(out_dir)
            .join(constants::COMPANION_LOCKFILE_NAME)
    }

    pub fn write_to(&self, project_root: &Path, path: &Path) -> io::Result<()> {
        reject_symlinks_under(project_root, path)?;

        let parent = path.parent().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "companion lockfile path has no parent directory",
            )
        })?;
        if parent.exists() {
            if !parent.is_dir() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!(
                        "refusing to write lockfile into non-directory `{}`",
                        parent.display()
                    ),
                ));
            }
            verify_owned_parent_dir(parent)?;
        }

        fs::create_dir_all(parent)?;
        reject_symlinks_under(project_root, path)?;

        if let Ok(meta) = fs::symlink_metadata(path) {
            if !meta.is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!(
                        "refusing to overwrite non-file lockfile `{}`",
                        path.display()
                    ),
                ));
            }
            if Self::read_from(path).is_none() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("refusing to overwrite unmanaged file `{}`", path.display()),
                ));
            }
        }

        let json = serde_json::to_string_pretty(self)
            .map_err(|err| io::Error::other(format!("serialize companion lockfile: {err}")))?
            + "\n";

        atomic_write_file(parent, path, json.as_bytes())
    }

    pub fn read_from(path: &Path) -> Option<Self> {
        let meta = fs::symlink_metadata(path).ok()?;
        if meta.file_type().is_symlink() || !meta.is_file() {
            return None;
        }
        let raw = fs::read_to_string(path).ok()?;
        serde_json::from_str(&raw).ok()
    }

    /// Removes `path` only if it is a regular file (not a symlink) whose contents still
    /// belong to this exact `(pid, port)` server.
    pub fn remove_if_owned(&self, path: &Path) {
        if let Some(existing) = Self::read_from(path)
            && existing.pid == self.pid
            && existing.port == self.port
        {
            let _ = fs::remove_file(path);
        }
    }
}

fn reject_symlinks_under(base_dir: &Path, target: &Path) -> io::Result<()> {
    let rel = target.strip_prefix(base_dir).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "refusing to write lockfile `{}` outside project root `{}`",
                target.display(),
                base_dir.display()
            ),
        )
    })?;

    let mut cur = base_dir.to_path_buf();
    let mut has_normal = false;
    for component in rel.components() {
        match component {
            Component::Normal(part) => {
                has_normal = true;
                cur.push(part);
                match fs::symlink_metadata(&cur) {
                    Ok(meta) => {
                        if meta.file_type().is_symlink() {
                            return Err(io::Error::new(
                                io::ErrorKind::PermissionDenied,
                                format!("refusing to follow symlink at `{}`", cur.display()),
                            ));
                        }
                    }
                    Err(err) if err.kind() == io::ErrorKind::NotFound => break,
                    Err(err) => return Err(err),
                }
            }
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("refusing to write unsafe lockfile path `{}`", rel.display()),
                ));
            }
        }
    }

    if !has_normal {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "lockfile path must be inside the project directory",
        ));
    }

    Ok(())
}

fn verify_owned_parent_dir(parent: &Path) -> io::Result<()> {
    if parent.join(constants::OUT_MANIFEST_FILE_NAME).is_file() {
        return Ok(());
    }
    let has_foreign = fs::read_dir(parent)?.any(|entry| {
        let Ok(entry) = entry else { return true };
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            return true;
        }
        let name = entry.file_name();
        if name == constants::COMPANION_LOCKFILE_NAME {
            return CompanionLockfile::read_from(&entry.path()).is_none();
        }
        !is_emit_temp_file(&name)
    });
    if has_foreign {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "refusing to write lockfile into unmanaged non-empty directory `{}`",
                parent.display()
            ),
        ));
    }
    Ok(())
}

fn is_emit_temp_file(name: &std::ffi::OsStr) -> bool {
    let Some(name) = name.to_str() else {
        return false;
    };
    let Some(rest) = name
        .strip_prefix(constants::EMIT_TEMP_PREFIX)
        .and_then(|s| s.strip_prefix('.'))
    else {
        return false;
    };
    let Some((pid, seq)) = rest.split_once('.') else {
        return false;
    };
    !pid.is_empty()
        && pid.bytes().all(|b| b.is_ascii_digit())
        && !seq.is_empty()
        && seq.bytes().all(|b| b.is_ascii_digit())
}

fn atomic_write_file(parent: &Path, dest: &Path, bytes: &[u8]) -> io::Result<()> {
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let file_name = dest
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(constants::COMPANION_LOCKFILE_NAME);
    let tmp_path = parent.join(format!(".{file_name}.tmp-{}-{seq}", std::process::id()));

    {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        if let Err(err) = file.write_all(bytes).and_then(|()| file.sync_all()) {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }
    }

    let rename_res = replace_file(&tmp_path, dest);
    if rename_res.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    rename_res
}

#[cfg(not(windows))]
fn replace_file(tmp_path: &Path, dest: &Path) -> io::Result<()> {
    fs::rename(tmp_path, dest)
}

#[cfg(windows)]
fn replace_file(tmp_path: &Path, dest: &Path) -> io::Result<()> {
    match fs::rename(tmp_path, dest) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists || dest.exists() => {
            let _ = fs::remove_file(dest);
            fs::rename(tmp_path, dest)
        }
        Err(err) => Err(err),
    }
}
