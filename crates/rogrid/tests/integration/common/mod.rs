#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

pub struct TempDir {
    path: PathBuf,
}

impl TempDir {
    pub fn new(label: &str) -> Self {
        let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("rogrid-test-{label}-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp test dir");
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

pub fn write_file(path: &Path, contents: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, contents).unwrap();
}

/// Fixtures using strict source modules must produce strict Luau throughout.
pub fn assert_strict_luau(output: &rogrid::compiler::CompileOutput) {
    for (path, text) in output.emit_plan.files() {
        if path
            .extension()
            .is_some_and(|ext| ext == rogrid::constants::LUAU_EXTENSION)
        {
            assert!(text.starts_with("--!strict\n"), "{}", path.display());
            for tail in text.split(':').skip(1) {
                let bare_any = tail.trim_start().strip_prefix("any").is_some_and(|rest| {
                    !rest.starts_with(|c: char| c.is_alphanumeric() || c == '_')
                });
                assert!(!bare_any, "{}\n{text}", path.display());
            }
        }
    }
}
