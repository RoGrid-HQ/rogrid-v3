use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rogrid-cli-test-{label}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp test dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn write_file(path: &Path, contents: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, contents).unwrap();
}

fn rogrid_bin() -> &'static str {
    env!("CARGO_BIN_EXE_rogrid")
}

#[test]
fn cli_check_validates_without_writing_and_build_emits() {
    let dir = TempDir::new("check-and-build");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname = \"cli-demo\"\n",
    );
    write_file(
        &dir.path().join("src/shared/Math.luau"),
        "export local pi = 3.14\n",
    );
    write_file(
        &dir.path().join("src/server/Main.luau"),
        "local Math = require(\"@shared/Math\")\nprint(Math.pi)\n",
    );

    // `rogrid check` passes without creating .luaurc or .rogrid/
    let check_out = Command::new(rogrid_bin())
        .arg("check")
        .current_dir(dir.path())
        .output()
        .expect("run rogrid check");
    assert!(
        check_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&check_out.stderr)
    );
    assert!(!dir.path().join(".luaurc").exists());
    assert!(!dir.path().join(".rogrid").exists());

    // `rogrid build` emits .luaurc, default.project.json, and compiled modules
    let build_out = Command::new(rogrid_bin())
        .arg("build")
        .current_dir(dir.path())
        .output()
        .expect("run rogrid build");
    assert!(
        build_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&build_out.stderr)
    );
    assert!(dir.path().join(".luaurc").is_file());
    assert!(dir.path().join(".rogrid/default.project.json").is_file());
    assert!(
        dir.path()
            .join(".rogrid/out/ServerScriptService/RoGrid/Main.luau")
            .is_file()
    );
}

#[test]
fn cli_reports_formatted_diagnostic_and_exits_nonzero_on_error() {
    let dir = TempDir::new("error-exit");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname = \"cli-err\"\n",
    );
    write_file(&dir.path().join("src/server/Secret.luau"), "return 1\n");
    write_file(
        &dir.path().join("src/client/Leak.luau"),
        "--!strict\nlocal _ = require(\"@server/Secret\")\n",
    );

    let out = Command::new(rogrid_bin())
        .arg("check")
        .current_dir(dir.path())
        .output()
        .expect("run rogrid check");

    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("src/client/Leak.luau:2:19 error [import/cross-realm]:"),
        "unexpected stderr:\n{stderr}"
    );
}
