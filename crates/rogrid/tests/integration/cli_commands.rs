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
    assert_eq!(
        std::fs::read_to_string(game_dir.join(".vscode/settings.json")).unwrap(),
        r#"{
  "luau-lsp.fflags.enableNewSolver": true,
  "luau-lsp.sourcemap.enabled": true,
  "luau-lsp.sourcemap.autogenerate": false,
  "luau-lsp.sourcemap.sourcemapFile": ".rogrid/packages.sourcemap.json",
  "luau-lsp.completion.imports.stringRequires.enabled": true,
  "luau-lsp.ignoreGlobs": [
    ".rogrid/out/**",
    ".rogrid/places/**",
    "Packages/**",
    "ServerPackages/**",
    "roblox_packages/**",
    "roblox_server_packages/**"
  ]
}
"#
    );
    assert!(game_dir.join(".rogrid/packages.sourcemap.json").is_file());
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
    let settings = multi_dir.join(".vscode/settings.json");
    let existing = "// personal editor preferences\n{ \"editor.tabSize\": 3 }\n";
    write_file(&settings, existing);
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

    assert_eq!(std::fs::read_to_string(settings).unwrap(), existing);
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

#[test]
fn init_records_only_enabled_sync_tools_and_comments_place_ids() {
    let dir = TempDir::new("init-sync");
    for tool in ["rojo", "argon", "none", "omitted"] {
        let mut cmd = Command::new(rogrid_bin());
        cmd.current_dir(dir.path())
            .args(["init", tool, "--places", "zoo,arena", "--no-git", "-y"]);
        if tool != "omitted" {
            cmd.args(["--sync", tool]);
        }
        let output = cmd.output().unwrap();
        assert!(output.status.success(), "{output:?}");
        let project = dir.path().join(tool);
        let raw = std::fs::read_to_string(project.join("rogrid.toml")).unwrap();
        let cfg = rogrid::config::load(&project).unwrap();
        assert_eq!(cfg.place_order, ["zoo", "arena"]);
        assert_eq!(raw.matches("# place_ids = []").count(), 2);
        if matches!(tool, "none" | "omitted") {
            assert!(!raw.contains("[dev]"));
            assert_eq!(cfg.dev.sync, rogrid::config::SyncTool::None);
        } else {
            assert!(raw.contains(&format!("[dev]\nsync = \"{tool}\"")));
            assert_eq!(cfg.dev.sync.as_str(), tool);
        }
    }
}

#[test]
fn dev_rejects_bad_sync_arguments_before_starting_the_watcher() {
    let dir = TempDir::new("dev-sync-options");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname='Game'\n[places.zoo]\n[places.arena]",
    );
    for (args, message) in [
        (&["--sync", "rojo", "--no-sync"][..], "--no-sync"),
        (&["--sync", "other"], "invalid value"),
        (&["--sync-port", "0"], "invalid value"),
        (&["--sync-port", "9000"], "single --place"),
        (&["--place", ""], "at least one place name"),
        (&["--place", " , "], "at least one place name"),
        (
            &["--place", "arena, zoo,", "--sync-port", "9000"],
            "single --place",
        ),
        (&["--place", "zoo,missing"], "unknown place `missing`"),
    ] {
        let out = Command::new(rogrid_bin())
            .current_dir(dir.path())
            .arg("dev")
            .args(args)
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(message),
            "{out:?}"
        );
        assert!(!String::from_utf8_lossy(&out.stdout).contains("watching"));
    }
    write_file(&dir.path().join("rogrid.toml"), "[project]\nname='Game'");
    let out = Command::new(rogrid_bin())
        .current_dir(dir.path())
        .args(["dev", "--place", "zoo"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("--place requires a multi-place project")
    );
    assert!(!String::from_utf8_lossy(&out.stdout).contains("watching"));
}

#[cfg(unix)]
const DEV_TEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

#[cfg(unix)]
fn unused_port() -> u16 {
    std::net::TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

#[cfg(unix)]
#[test]
fn dev_waits_for_a_good_build_and_reports_one_child_exit_without_stopping() {
    use std::io::{BufRead, BufReader};
    use std::os::unix::fs::PermissionsExt;
    use std::process::Stdio;
    use std::sync::mpsc;

    let dir = TempDir::new("dev-sync-on-save");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname='Game'\n[dev]\nsync='rojo'\n[places.zoo]\n[places.arena]",
    );
    let source = dir.path().join("places/zoo/server/main.luau");
    write_file(&source, "local = broken");
    write_file(&dir.path().join("places/arena/server/main.luau"), "");
    let tool = dir.path().join("argon");
    write_file(
        &tool,
        r#"#!/bin/sh
echo "private banner"
[ -f "$2" ] || exit 1
printf '%s\n' "$@" >> invocation
echo "mock failure" >&2
exit 9
"#,
    );
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    let port = unused_port().to_string();
    let mut child = Command::new(rogrid_bin())
        .args([
            "dev",
            "--no-companion",
            "--sync",
            "argon",
            "--place",
            " zoo,",
            "--sync-port",
            &port,
        ])
        .env("PATH", dir.path())
        .current_dir(dir.path())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let (tx, rx) = mpsc::channel();
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let readers = [
        Box::new(stdout) as Box<dyn std::io::Read + Send>,
        Box::new(stderr),
    ]
    .map(|stream| {
        let tx = tx.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stream).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        })
    });
    drop(tx);
    let mut lines = Vec::new();
    let mut wait_for = |needle: &str| {
        while let Ok(line) = rx.recv_timeout(DEV_TEST_TIMEOUT) {
            let found = line.contains(needle);
            lines.push(line);
            if found {
                return true;
            }
        }
        false
    };
    let ready = wait_for("watching");
    let launched_early = dir.path().join("invocation").exists();
    write_file(&source, "print('fixed')");
    let exited = wait_for("mock failure");
    let watching = child.try_wait().unwrap().is_none();
    let _ = child.kill();
    child.wait().unwrap();
    for reader in readers {
        reader.join().unwrap();
    }
    lines.extend(rx);
    assert!(ready && !launched_early && exited && watching, "{lines:?}");
    let joined = lines.join("\n");
    assert!(
        joined.contains(&format!("localhost:{port}")) && joined.contains("exited unexpectedly"),
        "{joined}"
    );
    assert_eq!(joined.matches("warn:").count(), 1);
    let invocation = std::fs::read_to_string(dir.path().join("invocation")).unwrap();
    let args: Vec<_> = invocation.lines().collect();
    assert_eq!(args[0], "serve");
    assert!(args[1].ends_with(".rogrid/places/zoo/default.project.json"));
    assert_eq!(args[2..], ["--port", &port]);
}

#[cfg(unix)]
#[test]
fn dev_termination_stops_sync_and_releases_port() {
    use process_wrap::std::{CommandWrap, KillOnDrop};
    use rogrid::constants;
    use std::net::TcpListener;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    const POLL: Duration = Duration::from_millis(10);
    // Run this test binary as a real listening server behind a tool shim.
    if let Ok(port) = std::env::var("ROGRID_TEST_SYNC_PORT") {
        let _listener = TcpListener::bind(("127.0.0.1", port.parse::<u16>().unwrap())).unwrap();
        std::fs::write("sync-ready", "").unwrap();
        std::thread::sleep(DEV_TEST_TIMEOUT);
        return;
    }

    for signal in ["-TERM", "-HUP", "-INT"] {
        let dir = TempDir::new("dev-shutdown");
        write_file(
            &dir.path().join("rogrid.toml"),
            "[project]\nname='Game'\n[dev]\nsync='rojo'",
        );
        write_file(&dir.path().join("src/server/main.luau"), "");
        let tool = dir.path().join("rojo");
        write_file(
            &tool,
            r#"#!/bin/sh
ROGRID_TEST_SYNC_PORT="$4" "$ROGRID_TEST_BINARY" --exact cli_commands::dev_termination_stops_sync_and_releases_port
"#,
        );
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        let reservation = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = reservation.local_addr().unwrap().port();
        let companion_port = unused_port();
        drop(reservation);
        let mut command = Command::new(rogrid_bin());
        command
            .args([
                "dev",
                "--port",
                &companion_port.to_string(),
                "--sync-port",
                &port.to_string(),
            ])
            .current_dir(dir.path())
            .env("PATH", dir.path())
            .env(constants::PLUGIN_DIR_ENV, dir.path().join("plugins"))
            .env("ROGRID_TEST_BINARY", std::env::current_exe().unwrap())
            .stdout(Stdio::null());
        let mut child = CommandWrap::from(command).wrap(KillOnDrop).spawn().unwrap();
        let deadline = Instant::now() + DEV_TEST_TIMEOUT;
        while !dir.path().join("sync-ready").exists() {
            assert!(
                child.try_wait().unwrap().is_none() && Instant::now() < deadline,
                "sync did not start"
            );
            std::thread::sleep(POLL);
        }
        let lockfile = dir
            .path()
            .join(constants::DEFAULT_OUT_DIR)
            .join(constants::COMPANION_LOCKFILE_NAME);
        assert!(lockfile.is_file());
        assert_eq!(
            TcpListener::bind(("127.0.0.1", port)).unwrap_err().kind(),
            std::io::ErrorKind::AddrInUse
        );
        assert!(
            Command::new("kill")
                .args([signal, &child.id().to_string()])
                .status()
                .unwrap()
                .success()
        );
        while child.try_wait().unwrap().is_none() {
            assert!(
                Instant::now() < deadline,
                "dev did not shut down after {signal}"
            );
            std::thread::sleep(POLL);
        }
        assert!(
            child.wait().unwrap().success(),
            "unclean shutdown after {signal}"
        );
        assert!(!lockfile.exists());
        TcpListener::bind(("127.0.0.1", port)).expect("sync port must be released on shutdown");
        TcpListener::bind(("127.0.0.1", companion_port))
            .expect("Companion port must be released on shutdown");
    }
}

#[test]
fn init_rejects_invalid_editor_paths_before_creating_the_project() {
    for name in [".vscode", ".vscode/settings.json"] {
        let dir = TempDir::new("init-editor");
        let path = dir.path().join(name);
        if name == ".vscode" {
            write_file(&path, "file");
        } else {
            std::fs::create_dir_all(&path).unwrap();
        }
        let out = Command::new(rogrid_bin())
            .args(["init", "--yes", "--no-git"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains(".vscode"));
        assert!(!dir.path().join("rogrid.toml").exists());
    }
}

#[cfg(unix)]
#[test]
fn init_never_follows_editor_symlinks() {
    for (name, existing) in [
        (".vscode", false),
        (".vscode/settings.json", false),
        (".vscode/settings.json", true),
    ] {
        let dir = TempDir::new("init-editor-link");
        let path = dir.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let target = dir.path().join("settings-target");
        if existing {
            std::fs::write(&target, "keep").unwrap();
        }
        std::os::unix::fs::symlink(&target, &path).unwrap();
        let out = Command::new(rogrid_bin())
            .args(["init", "--yes", "--no-git"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("symlink"));
        if existing {
            assert_eq!(std::fs::read_to_string(target).unwrap(), "keep");
        }
        assert!(!dir.path().join("rogrid.toml").exists());
    }
}

#[test]
fn live_mcp_stdio_discovery_legacy_fallback_and_recovery() {
    use rogrid::constants::*;
    use serde_json::{Value, json};
    use std::{io::Write, process::Stdio};
    let dir = TempDir::new("live-stdio");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname='sky-arena'\n",
    );
    let mut child = Command::new(rogrid_bin())
        .args(["mcp", "--path"])
        .arg(dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    writeln!(input, "\n \t\r\n   ").unwrap();
    writeln!(input, "{}", "x".repeat(MCP_INPUT_BYTES + 1)).unwrap();
    writeln!(input, "{{").unwrap();
    writeln!(
        input,
        "{}",
        json!({"jsonrpc":"2.0","method":"notifications/initialized"})
    )
    .unwrap();
    for native in [true, false] {
        let meta = if native {
            json!({"io.modelcontextprotocol/protocolVersion":MCP_NATIVE,"io.modelcontextprotocol/clientCapabilities":{}})
        } else {
            json!({})
        };
        for (method, params) in [
            (
                if native {
                    "server/discover"
                } else {
                    "initialize"
                },
                if native {
                    json!({"_meta":meta})
                } else {
                    json!({"protocolVersion":"2025-03-26"})
                },
            ),
            ("tools/list", json!({"_meta":meta})),
            ("tools/call", json!({"name":"rogrid_status","_meta":meta})),
            ("tools/call", json!({"name":"rogrid_schema","_meta":meta})),
            ("tools/call", json!({"name":"rogrid_activity","_meta":meta})),
            ("tools/call", json!({"name":"rogrid_state","_meta":meta})),
            ("ping", json!({"_meta":meta})),
        ] {
            writeln!(
                input,
                "{}",
                json!({"jsonrpc":"2.0","id":method,"method":method,"params":params})
            )
            .unwrap();
        }
    }
    drop(input);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let replies = std::str::from_utf8(&output.stdout)
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(replies.len(), 16);
    assert_eq!(replies[0]["error"]["code"], -32600);
    assert!(replies[0]["id"].is_null());
    assert_eq!(replies[1]["error"]["code"], -32700);
    for (i, group) in replies[2..].as_chunks::<7>().0.iter().enumerate() {
        let init = &group[0]["result"];
        assert_eq!(init["instructions"], MCP_INSTRUCTIONS);
        assert!(MCP_INSTRUCTIONS.chars().count() <= MCP_INSTRUCTIONS_MAX_CHARS);
        if i == 0 {
            assert_eq!(init["supportedVersions"], json!([MCP_NATIVE]));
            assert_eq!(
                init["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
                "rogrid"
            );
        } else {
            assert_eq!(init["protocolVersion"], "2025-03-26");
        }
        for msg in &group[..2] {
            let result = &msg["result"];
            if i == 0 {
                assert_eq!(result["ttlMs"], 0);
                assert_eq!(result["cacheScope"], "private");
            } else {
                assert!(result.get("ttlMs").is_none() && result.get("cacheScope").is_none());
            }
        }
        for msg in &group[..6] {
            let result = &msg["result"];
            if i == 0 {
                assert_eq!(result["resultType"], "complete");
            } else {
                assert!(result.get("resultType").is_none());
            }
            assert!(result.get("structuredContent").is_none());
        }
        let tools = group[1]["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 4);
        for tool in tools {
            assert_eq!(
                tool["annotations"],
                json!({"readOnlyHint":true,"openWorldHint":false})
            );
            assert!(tool.get("outputSchema").is_none());
        }
        for msg in &group[2..6] {
            assert_eq!(msg["result"]["isError"], false, "{msg}");
            assert_eq!(msg["result"]["content"].as_array().unwrap().len(), 1);
            assert!(
                msg["result"]["content"][0]["text"]
                    .as_str()
                    .unwrap()
                    .contains("sky-arena")
            );
        }
        assert_eq!(group[6]["result"], json!({}));
    }
    assert!(!dir.path().join(".rogrid").exists());
}
