pub mod bundle;
pub mod paths;

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

use crate::constants;

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginStatus {
    NotInstalled {
        path: PathBuf,
    },
    UpToDate {
        path: PathBuf,
        hash: String,
    },
    Outdated {
        path: PathBuf,
        installed_hash: String,
    },
    Foreign {
        path: PathBuf,
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UninstallOutcome {
    Removed(PathBuf),
    NotInstalled(PathBuf),
}

#[derive(Debug)]
pub struct PluginError {
    pub message: String,
    pub hint: Option<String>,
}

impl PluginError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            hint: None,
        }
    }

    fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    fn from_io(action: &str, path: &Path, err: io::Error) -> Self {
        let mut out = Self::new(format!("failed to {action} `{}`: {err}", path.display()));
        if err.kind() == io::ErrorKind::PermissionDenied {
            #[cfg(target_os = "macos")]
            {
                out = out.with_hint(
                    "macOS may have blocked access to ~/Documents — grant Terminal Files & Folders access in System Settings, or run `rogrid plugin export RoGrid.rbxmx`",
                );
            }
            #[cfg(not(target_os = "macos"))]
            {
                out = out.with_hint(
                    "check folder permissions or pass `--path <dir>` / `ROGRID_PLUGINS_DIR`",
                );
            }
        }
        out
    }
}

impl fmt::Display for PluginError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)?;
        if let Some(hint) = &self.hint {
            write!(f, "\nhint: {hint}")?;
        }
        Ok(())
    }
}

impl std::error::Error for PluginError {}

pub fn resolve_target_dirs(custom_dir: Option<&Path>) -> Result<Vec<PathBuf>, PluginError> {
    if let Some(dir) = custom_dir {
        return Ok(vec![dir.to_path_buf()]);
    }

    let dirs = paths::default_studio_plugins_dirs();
    if dirs.is_empty() {
        return Err(PluginError::new(
            "could not detect a Roblox Studio Plugins folder on this machine",
        )
        .with_hint(format!(
            "pass `--path <dir>`, set `{}=<dir>`, or run `rogrid plugin export {}`",
            constants::PLUGIN_DIR_ENV,
            constants::PLUGIN_FILENAME
        )));
    }
    Ok(dirs)
}

pub fn install(custom_dir: Option<&Path>) -> Result<Vec<PathBuf>, PluginError> {
    let dirs = resolve_target_dirs(custom_dir)?;
    let xml = bundle::build_plugin_rbxmx().map_err(PluginError::new)?;
    let mut installed = Vec::with_capacity(dirs.len());

    for dir in dirs {
        installed.push(install_xml_to_dir(&dir, xml.as_bytes())?);
    }
    Ok(installed)
}

pub fn uninstall(custom_dir: Option<&Path>) -> Result<Vec<UninstallOutcome>, PluginError> {
    let dirs = resolve_target_dirs(custom_dir)?;
    let mut outcomes = Vec::with_capacity(dirs.len());
    for dir in dirs {
        outcomes.push(uninstall_from_dir(&dir)?);
    }
    Ok(outcomes)
}

pub fn status(custom_dir: Option<&Path>) -> Result<Vec<PluginStatus>, PluginError> {
    let dirs = resolve_target_dirs(custom_dir)?;
    let expected_hash = bundle::plugin_content_hash();
    let mut statuses = Vec::with_capacity(dirs.len());
    for dir in dirs {
        statuses.push(status_in_dir(&dir, &expected_hash)?);
    }
    Ok(statuses)
}

pub fn export(dest_file: &Path) -> Result<PathBuf, PluginError> {
    let xml = bundle::build_plugin_rbxmx().map_err(PluginError::new)?;
    if let Some(parent) = dest_file.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)
            .map_err(|e| PluginError::from_io("create directory", parent, e))?;
    }
    reject_if_symlink(dest_file)?;
    atomic_write_file(dest_file, xml.as_bytes())?;
    Ok(dest_file.to_path_buf())
}

/// Refreshes any already-installed outdated copies of `RoGrid.rbxmx` in detected Studio folders.
/// Never creates new installs and never touches foreign/symlinked files.
pub fn sync_installed_if_outdated() -> Vec<Result<PathBuf, PluginError>> {
    let dirs = paths::default_studio_plugins_dirs();
    let expected_hash = bundle::plugin_content_hash();
    let mut cached_xml: Option<String> = None;
    let mut updated = Vec::new();

    for dir in dirs {
        match status_in_dir(&dir, &expected_hash) {
            Ok(PluginStatus::Outdated { .. }) => {
                let xml = match cached_xml.as_deref() {
                    Some(s) => s,
                    None => match bundle::build_plugin_rbxmx() {
                        Ok(built) => cached_xml.insert(built).as_str(),
                        Err(err) => {
                            updated.push(Err(PluginError::new(err)));
                            continue;
                        }
                    },
                };
                updated.push(install_xml_to_dir(&dir, xml.as_bytes()));
            }
            Ok(
                PluginStatus::UpToDate { .. }
                | PluginStatus::NotInstalled { .. }
                | PluginStatus::Foreign { .. },
            ) => {}
            Err(err) => updated.push(Err(err)),
        }
    }

    updated
}

pub fn status_in_dir(dir: &Path, expected_hash: &str) -> Result<PluginStatus, PluginError> {
    let path = dir.join(constants::PLUGIN_FILENAME);
    let meta = match fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Ok(PluginStatus::NotInstalled { path });
        }
        Err(err) => return Err(PluginError::from_io("inspect", &path, err)),
    };

    if meta.file_type().is_symlink() {
        return Ok(PluginStatus::Foreign {
            path,
            reason: "file is a symlink (refusing to manage symlinked plugin)".to_string(),
        });
    }
    if !meta.is_file() {
        return Ok(PluginStatus::Foreign {
            path,
            reason: "path exists and is not a regular file".to_string(),
        });
    }

    let contents = fs::read_to_string(&path).map_err(|e| PluginError::from_io("read", &path, e))?;
    match bundle::parse_installed_hash(&contents) {
        Some(installed_hash) if installed_hash == expected_hash => Ok(PluginStatus::UpToDate {
            path,
            hash: installed_hash,
        }),
        Some(installed_hash) => Ok(PluginStatus::Outdated {
            path,
            installed_hash,
        }),
        None => Ok(PluginStatus::Foreign {
            path,
            reason: "file was not created by RoGrid".to_string(),
        }),
    }
}

fn install_xml_to_dir(dir: &Path, bytes: &[u8]) -> Result<PathBuf, PluginError> {
    if let Ok(meta) = fs::symlink_metadata(dir)
        && meta.file_type().is_symlink()
    {
        return Err(PluginError::new(format!(
            "refusing to install into symlinked Plugins directory `{}`",
            dir.display()
        )));
    }

    fs::create_dir_all(dir).map_err(|e| PluginError::from_io("create directory", dir, e))?;
    let dest = dir.join(constants::PLUGIN_FILENAME);

    match status_in_dir(dir, &bundle::plugin_content_hash())? {
        PluginStatus::Foreign { reason, .. } => {
            return Err(PluginError::new(format!(
                "refusing to overwrite `{}`: {reason}",
                dest.display()
            )));
        }
        PluginStatus::NotInstalled { .. }
        | PluginStatus::UpToDate { .. }
        | PluginStatus::Outdated { .. } => {}
    }

    atomic_write_file(&dest, bytes)?;
    Ok(dest)
}

fn uninstall_from_dir(dir: &Path) -> Result<UninstallOutcome, PluginError> {
    let dest = dir.join(constants::PLUGIN_FILENAME);
    match status_in_dir(dir, &bundle::plugin_content_hash())? {
        PluginStatus::NotInstalled { path } => Ok(UninstallOutcome::NotInstalled(path)),
        PluginStatus::Foreign { reason, .. } => Err(PluginError::new(format!(
            "refusing to delete `{}`: {reason}",
            dest.display()
        ))),
        PluginStatus::UpToDate { .. } | PluginStatus::Outdated { .. } => {
            fs::remove_file(&dest).map_err(|e| PluginError::from_io("remove", &dest, e))?;
            Ok(UninstallOutcome::Removed(dest))
        }
    }
}

fn reject_if_symlink(path: &Path) -> Result<(), PluginError> {
    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            return Err(PluginError::new(format!(
                "refusing to write through symlink `{}`",
                path.display()
            )));
        }
        if !meta.is_file() {
            return Err(PluginError::new(format!(
                "refusing to overwrite non-file `{}`",
                path.display()
            )));
        }
    }
    Ok(())
}

/// Writes `bytes` to a sibling temp file in the destination folder and replaces `dest` safely
/// across Unix and Windows (with brief retries for transient Studio file locks on reload).
fn atomic_write_file(dest: &Path, bytes: &[u8]) -> Result<(), PluginError> {
    let parent = dest.parent().unwrap_or_else(|| Path::new("."));
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let file_name = dest
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(constants::PLUGIN_FILENAME);
    let tmp_path = parent.join(format!(".{file_name}.tmp-{}-{seq}", std::process::id()));

    {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)
            .map_err(|e| PluginError::from_io("create temp file", &tmp_path, e))?;
        if let Err(err) = file.write_all(bytes).and_then(|()| file.sync_all()) {
            let _ = fs::remove_file(&tmp_path);
            return Err(PluginError::from_io("write temp file", &tmp_path, err));
        }
    }

    let mut last_err = None;
    for attempt in 0..constants::PLUGIN_INSTALL_RETRY_ATTEMPTS {
        match replace_file(&tmp_path, dest) {
            Ok(()) => return Ok(()),
            Err(err) => {
                let retryable = matches!(
                    err.kind(),
                    io::ErrorKind::PermissionDenied
                        | io::ErrorKind::WouldBlock
                        | io::ErrorKind::AlreadyExists
                );
                last_err = Some(err);
                if !retryable || attempt + 1 >= constants::PLUGIN_INSTALL_RETRY_ATTEMPTS {
                    break;
                }
                thread::sleep(Duration::from_millis(
                    constants::PLUGIN_INSTALL_RETRY_DELAY_MS,
                ));
            }
        }
    }

    let _ = fs::remove_file(&tmp_path);
    Err(PluginError::from_io(
        "install",
        dest,
        last_err.unwrap_or_else(|| io::Error::other("unknown replace error")),
    ))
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
            // Windows `MoveFile` fails when destination exists; swap safely via backup so
            // failure never leaves the user without their previous plugin file.
            let backup = dest.with_extension("rbxmx.bak");
            let _ = fs::remove_file(&backup);
            fs::rename(dest, &backup)?;
            match fs::rename(tmp_path, dest) {
                Ok(()) => {
                    let _ = fs::remove_file(&backup);
                    Ok(())
                }
                Err(swap_err) => {
                    let _ = fs::rename(&backup, dest);
                    Err(swap_err)
                }
            }
        }
        Err(err) => Err(err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "rogrid-plugin-mod-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn install_status_and_uninstall_roundtrip() {
        let dir = unique_temp_dir("roundtrip");

        let before = status(Some(&dir)).unwrap();
        assert!(matches!(
            before.as_slice(),
            [PluginStatus::NotInstalled { .. }]
        ));

        let installed = install(Some(&dir)).unwrap();
        assert_eq!(installed, vec![dir.join(constants::PLUGIN_FILENAME)]);

        let after = status(Some(&dir)).unwrap();
        assert!(matches!(after.as_slice(), [PluginStatus::UpToDate { .. }]));

        let removed = uninstall(Some(&dir)).unwrap();
        assert_eq!(
            removed,
            vec![UninstallOutcome::Removed(
                dir.join(constants::PLUGIN_FILENAME)
            )]
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn refuses_to_overwrite_or_delete_foreign_file() {
        let dir = unique_temp_dir("foreign");
        let dest = dir.join(constants::PLUGIN_FILENAME);
        fs::write(
            &dest,
            "<roblox version=\"4\"><!-- someone else --></roblox>",
        )
        .unwrap();

        let st = status(Some(&dir)).unwrap();
        assert!(matches!(st.as_slice(), [PluginStatus::Foreign { .. }]));
        assert!(install(Some(&dir)).is_err());
        assert!(uninstall(Some(&dir)).is_err());
        assert!(dest.is_file());

        let _ = fs::remove_dir_all(&dir);
    }
}
