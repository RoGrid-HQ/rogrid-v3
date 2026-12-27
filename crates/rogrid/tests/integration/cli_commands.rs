use std::process::Command;

use crate::common::{TempDir, write_file};

fn rogrid_bin() -> &'static str {
    env!("CARGO_BIN_EXE_rogrid")
}

#[test]
fn cli_version_prints_package_version() {
    let out = Command::new(rogrid_bin())
        .arg("--version")
        .output()
        .expect("run rogrid --version");
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        stdout.trim(),
        format!("rogrid {}", env!("CARGO_PKG_VERSION"))
    );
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
        "return { pi = 3.14 }\n",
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

#[test]
fn cli_init_scaffolds_single_and_multi_place_projects_noninteractively_and_refuses_overwrite() {
    let dir = TempDir::new("cli-init");

    // 1. Single-place project (non-TTY auto-accepts defaults without hanging).
    let single = Command::new(rogrid_bin())
        .args(["init", "my-game", "--no-git"])
        .current_dir(dir.path())
        .output()
        .expect("run rogrid init single");
    assert!(
        single.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&single.stderr)
    );
    let game_dir = dir.path().join("my-game");
    assert!(game_dir.join("rogrid.toml").is_file());
    assert!(
        std::fs::read_to_string(game_dir.join("rogrid.toml"))
            .unwrap()
            .contains("name = \"my-game\"")
    );
    assert!(game_dir.join(".gitignore").is_file());
    assert!(game_dir.join("src/server/main.luau").is_file());
    assert!(game_dir.join("src/client/main.luau").is_file());
    assert!(game_dir.join("src/shared").is_dir());
    assert!(game_dir.join(".luaurc").is_file());
    assert!(game_dir.join(".rogrid/default.project.json").is_file());
    assert!(game_dir.join(".rogrid/stubs/rogrid/net.luau").is_file());
    assert!(game_dir.join(".rogrid/stubs/rogrid/state.luau").is_file());

    // Refuses to overwrite existing `rogrid.toml`.
    let rerun = Command::new(rogrid_bin())
        .args(["init", "--yes", "--no-git"])
        .current_dir(&game_dir)
        .output()
        .expect("rerun rogrid init");
    assert!(!rerun.status.success());
    assert!(String::from_utf8_lossy(&rerun.stderr).contains("already exists"));

    // 2. Multi-place with `--no-src` and `--places lobby,arena` + existing `.gitignore` preserved.
    let multi_dir = dir.path().join("multi-game");
    write_file(&multi_dir.join(".gitignore"), "node_modules/\n");
    let multi = Command::new(rogrid_bin())
        .args([
            "init",
            "multi-game",
            "--name",
            "sky-arena",
            "--places",
            "lobby,arena",
            "--no-src",
            "--no-git",
            "--yes",
        ])
        .current_dir(dir.path())
        .output()
        .expect("run rogrid init multi");
    assert!(
        multi.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&multi.stderr)
    );
    assert!(multi_dir.join("server/main.luau").is_file());
    assert!(multi_dir.join("client/main.luau").is_file());
    assert!(multi_dir.join("places/lobby/server/main.luau").is_file());
    assert!(multi_dir.join("places/arena/server/main.luau").is_file());
    assert!(
        multi_dir
            .join(".rogrid/places/lobby/default.project.json")
            .is_file()
    );
    assert!(
        multi_dir
            .join(".rogrid/places/arena/default.project.json")
            .is_file()
    );
    let gitignore = std::fs::read_to_string(multi_dir.join(".gitignore")).unwrap();
    assert!(gitignore.contains("node_modules/"));
    assert!(gitignore.contains(".rogrid/"));

    // `rogrid check` succeeds immediately on the freshly initialized project.
    let check_out = Command::new(rogrid_bin())
        .arg("check")
        .current_dir(&multi_dir)
        .output()
        .expect("check multi-game");
    assert!(
        check_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&check_out.stderr)
    );

    // 3. Rejects reserved place names before touching disk.
    let bad = Command::new(rogrid_bin())
        .args([
            "init", "bad-game", "--places", "Shared", "--no-git", "--yes",
        ])
        .current_dir(dir.path())
        .output()
        .expect("run bad rogrid init");
    assert!(!bad.status.success());
    assert!(!dir.path().join("bad-game").exists());

    // 4. Rejects path-traversal and TOML-injection payloads in `--places`.
    for evil_places in ["../escaped", "lobby] \n [places.\"../escaped\""] {
        let evil = Command::new(rogrid_bin())
            .args([
                "init",
                "evil-game",
                "--places",
                evil_places,
                "--no-git",
                "--yes",
            ])
            .current_dir(dir.path())
            .output()
            .expect("run evil places init");
        assert!(
            !evil.status.success(),
            "expected `--places {evil_places}` to fail"
        );
        assert!(!dir.path().join("evil-game").exists());
        assert!(!dir.path().join("escaped").exists());
    }
}

#[cfg(unix)]
#[test]
fn cli_init_refuses_dangling_and_gitignore_symlinks() {
    use std::os::unix::fs::symlink;

    let dir = TempDir::new("init-symlinks");
    let victim = dir.path().join("outside-victim.txt");
    write_file(&victim, "keep-me");

    // 1. Dangling symlink at `rogrid.toml` must be refused without creating the target.
    let proj1 = dir.path().join("proj-dangling");
    let dangling_target = dir.path().join("should-not-exist.toml");
    std::fs::create_dir_all(&proj1).unwrap();
    symlink(&dangling_target, proj1.join("rogrid.toml")).unwrap();

    let out1 = Command::new(rogrid_bin())
        .args(["init", "--yes", "--no-git"])
        .current_dir(&proj1)
        .output()
        .expect("run init with dangling symlink");
    assert!(!out1.status.success());
    assert!(!dangling_target.exists());

    // 2. Symlinked `.gitignore` must be refused without overwriting the victim file.
    let proj2 = dir.path().join("proj-gitignore");
    std::fs::create_dir_all(&proj2).unwrap();
    symlink(&victim, proj2.join(".gitignore")).unwrap();

    let out2 = Command::new(rogrid_bin())
        .args(["init", "--yes", "--no-git"])
        .current_dir(&proj2)
        .output()
        .expect("run init with symlinked gitignore");
    assert!(!out2.status.success());
    assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep-me");
}
