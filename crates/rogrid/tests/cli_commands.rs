mod common;

use std::process::Command;

use common::{TempDir, write_file};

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
        &dir.path().join("src/server/main.luau"),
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
            .join(".rogrid/out/ServerScriptService/RoGrid/main.luau")
            .is_file()
    );
    assert!(
        dir.path()
            .join(".rogrid/out/ServerScriptService/RoGrid/_Boot.server.luau")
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
        stderr.contains("error[import/cross-realm]:")
            && stderr.contains("--> src/client/Leak.luau:2:19"),
        "unexpected stderr:\n{stderr}"
    );
}

#[test]
fn cli_dev_fails_fast_when_rogrid_toml_is_missing() {
    let dir = TempDir::new("dev-missing-config");

    let out = Command::new(rogrid_bin())
        .arg("dev")
        .current_dir(dir.path())
        .output()
        .expect("run rogrid dev");

    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stderr.contains("no `rogrid.toml` found"),
        "unexpected stderr:\n{stderr}"
    );
    assert!(
        stderr.contains("hint:"),
        "expected hint in stderr:\n{stderr}"
    );
    assert!(
        !stderr.contains("companion server not started"),
        "should not print duplicate companion warning:\n{stderr}"
    );
    assert!(
        !stdout.contains("watching"),
        "should not start watching when rogrid.toml is missing:\n{stdout}"
    );
}

#[test]
fn cli_mcp_fails_fast_on_nonexistent_path() {
    let dir = TempDir::new("mcp-bad-path");
    let missing = dir.path().join("does-not-exist");

    let out = Command::new(rogrid_bin())
        .args(["mcp", "--path"])
        .arg(&missing)
        .output()
        .expect("run rogrid mcp");

    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("does not exist"),
        "unexpected stderr:\n{stderr}"
    );
}
