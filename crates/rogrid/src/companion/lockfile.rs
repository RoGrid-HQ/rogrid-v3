use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config;
use crate::constants;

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
    #[serde(default)]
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

    pub fn write_to(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|err| io::Error::other(format!("serialize companion lockfile: {err}")))?
            + "\n";
        fs::write(path, json)
    }

    pub fn read_from(path: &Path) -> Option<Self> {
        let raw = fs::read_to_string(path).ok()?;
        serde_json::from_str(&raw).ok()
    }

    /// Removes `path` only if its contents still belong to this exact `(pid, port)` server.
    pub fn remove_if_owned(&self, path: &Path) {
        if let Some(existing) = Self::read_from(path)
            && existing.pid == self.pid
            && existing.port == self.port
        {
            let _ = fs::remove_file(path);
        }
    }
}
