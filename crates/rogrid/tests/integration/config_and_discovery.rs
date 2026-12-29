use std::path::PathBuf;

use crate::common::{TempDir, write_file};
use rogrid::compiler::diagnostics;
use rogrid::compiler::ir::{Realm, Scope};
use rogrid::compiler::{CompileError, CompileOptions, compile};
use rogrid::config;
use rogrid::constants;

#[test]
fn parses_single_and_multi_place_configs() {
    let single = config::parse_str("[project]\nname = \"my-game\"\n").unwrap();
    assert_eq!(single.project.name, "my-game");
    assert_eq!(single.out_dir_name(), constants::DEFAULT_OUT_DIR);
    assert!(!single.is_multi_place());

    let multi = config::parse_str(
        r#"
[project]
name = "my-game"
out = "dist"

[places.lobby]

[places.arena]
groups = ["gameplay"]

[places.dungeon]
groups = ["gameplay"]
"#,
    )
    .unwrap();
    assert_eq!(multi.out_dir_name(), "dist");
    assert!(multi.is_multi_place());
    assert_eq!(multi.places.len(), 3);
    assert_eq!(
        multi.referenced_groups().into_iter().collect::<Vec<_>>(),
        vec!["gameplay".to_string()]
    );
}

#[test]
fn rejects_invalid_configs() {
    // Empty project name
    assert!(config::parse_str("[project]\nname = \"   \"\n").is_err());

    // Unknown field
    assert!(config::parse_str("[project]\nname = \"ok\"\nunknown = true\n").is_err());

    // Escaping out path
    assert!(config::parse_str("[project]\nname = \"ok\"\nout = \"../outside\"\n").is_err());
    assert!(config::parse_str("[project]\nname = \"ok\"\nout = \"/abs\"\n").is_err());

    // Reserved place or group name
    assert!(config::parse_str("[project]\nname = \"ok\"\n[places.server]\n").is_err());
    assert!(
        config::parse_str("[project]\nname = \"ok\"\n[places.lobby]\ngroups = [\"preload\"]\n")
            .is_err()
    );

    // Place and group name collision
    assert!(
        config::parse_str(
            "[project]\nname = \"ok\"\n[places.lobby]\n[places.arena]\ngroups = [\"lobby\"]\n"
        )
        .is_err()
    );

    // Duplicate group in place
    assert!(
        config::parse_str("[project]\nname = \"ok\"\n[places.arena]\ngroups = [\"gp\", \"gp\"]\n")
            .is_err()
    );
}

#[test]
fn discovers_mixed_optional_src_across_scopes_and_realms() {
    let dir = TempDir::new("mixed-scopes");
    write_file(
        &dir.path().join("rogrid.toml"),
        r#"
[project]
name = "multi-game"

[places.lobby]

[places.arena]
groups = ["gameplay"]
"#,
    );

    // Root uses `src/`
    write_file(
        &dir.path().join("src/shared/Types.luau"),
        "export type Id = string\n",
    );
    write_file(&dir.path().join("src/preload/Splash.luau"), "return true\n");

    // `groups/gameplay` skips `src/` (direct realm folders)
    write_file(
        &dir.path().join("groups/gameplay/server/Combat.luau"),
        "return { damage = 10 }\n",
    );

    // `places/lobby` uses `src/` alongside a non-code file
    write_file(
        &dir.path().join("places/lobby/scratch.luau"),
        "this is not compiled\n",
    );
    write_file(
        &dir.path().join("places/lobby/src/client/QueueUI.luau"),
        "return nil\n",
    );

    // `places/arena` skips `src/`
    write_file(
        &dir.path().join("places/arena/server/Match.luau"),
        "return nil\n",
    );

    // Stray unconfigured place should NOT be discovered
    write_file(
        &dir.path().join("places/wip/server/Ignored.luau"),
        "return nil\n",
    );

    let output = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: None,
        ..Default::default()
    })
    .unwrap();

    assert!(!output.diagnostics.has_errors(), "{:?}", output.diagnostics);

    // Verify resolved code roots per scope
    assert_eq!(
        output.project.scope_roots.get(&Scope::Root),
        Some(&PathBuf::from("src"))
    );
    assert_eq!(
        output
            .project
            .scope_roots
            .get(&Scope::Group("gameplay".into())),
        Some(&PathBuf::from("groups/gameplay"))
    );
    assert_eq!(
        output
            .project
            .scope_roots
            .get(&Scope::Place("lobby".into())),
        Some(&PathBuf::from("places/lobby/src"))
    );
    assert_eq!(
        output
            .project
            .scope_roots
            .get(&Scope::Place("arena".into())),
        Some(&PathBuf::from("places/arena"))
    );

    // Verify discovered modules and their exact (Scope, Realm, module_path)
    let found: Vec<(Scope, Realm, PathBuf)> = output
        .project
        .modules
        .iter()
        .map(|m| (m.scope.clone(), m.realm, m.module_path.clone()))
        .collect();

    assert_eq!(
        found,
        vec![
            (Scope::Root, Realm::Shared, PathBuf::from("Types.luau")),
            (Scope::Root, Realm::Preload, PathBuf::from("Splash.luau")),
            (
                Scope::Group("gameplay".into()),
                Realm::Server,
                PathBuf::from("Combat.luau")
            ),
            (
                Scope::Place("arena".into()),
                Realm::Server,
                PathBuf::from("Match.luau")
            ),
            (
                Scope::Place("lobby".into()),
                Realm::Client,
                PathBuf::from("QueueUI.luau")
            ),
        ]
    );
}

#[test]
fn reports_ambiguous_src_and_missing_scope_dirs() {
    // Case 1: ambiguous `src/` + direct realm in root
    let ambiguous = TempDir::new("ambiguous-src");
    write_file(
        &ambiguous.path().join("rogrid.toml"),
        "[project]\nname = \"x\"\n",
    );
    write_file(&ambiguous.path().join("src/server/A.luau"), "return nil\n");
    write_file(&ambiguous.path().join("server/B.luau"), "return nil\n");

    let out = compile(&CompileOptions {
        root_dir: ambiguous.path().to_path_buf(),
        out_dir: None,
        ..Default::default()
    })
    .unwrap();
    assert!(out.diagnostics.has_errors());
    assert_eq!(
        out.diagnostics.items()[0].code,
        diagnostics::DIAG_LAYOUT_AMBIGUOUS_SRC
    );

    // Case 2: missing place & missing group dirs
    let missing = TempDir::new("missing-dirs");
    write_file(
        &missing.path().join("rogrid.toml"),
        "[project]\nname = \"x\"\n[places.lobby]\ngroups = [\"gameplay\"]\n",
    );

    let out = compile(&CompileOptions {
        root_dir: missing.path().to_path_buf(),
        out_dir: None,
        ..Default::default()
    })
    .unwrap();
    let codes: Vec<&str> = out
        .diagnostics
        .items()
        .iter()
        .map(|d| d.code.as_str())
        .collect();
    assert!(codes.contains(&diagnostics::DIAG_LAYOUT_MISSING_GROUP));
    assert!(codes.contains(&diagnostics::DIAG_LAYOUT_MISSING_PLACE));

    // Case 3: missing rogrid.toml returns CompileError::Config
    let empty = TempDir::new("no-config");
    let err = compile(&CompileOptions {
        root_dir: empty.path().to_path_buf(),
        out_dir: None,
        ..Default::default()
    })
    .err()
    .expect("expected missing config error");
    assert!(matches!(err, CompileError::Config(_)));
}

#[test]
fn rejects_reserved_alias_and_internal_scope_names() {
    for reserved in [
        "rogrid", "net", "self", "core", "Shared", "SHARED", "Core", "_Net", "_Runtime", "_priv",
    ] {
        let toml = format!("[project]\nname = \"x\"\n[places.{reserved}]\n");
        assert!(
            config::parse_str(&toml).is_err(),
            "expected place `{reserved}` to be rejected"
        );

        let group_toml =
            format!("[project]\nname = \"x\"\n[places.lobby]\ngroups = [\"{reserved}\"]\n");
        assert!(
            config::parse_str(&group_toml).is_err(),
            "expected group `{reserved}` to be rejected"
        );
    }

    // Case-insensitive collisions between places and groups must be rejected.
    for colliding in [
        "[project]\nname = \"x\"\n[places.Lobby]\n[places.lobby]\n",
        "[project]\nname = \"x\"\n[places.Lobby]\ngroups = [\"hud\", \"Hud\"]\n",
        "[project]\nname = \"x\"\n[places.Lobby]\ngroups = [\"arena\"]\n[places.Arena]\n",
        "[project]\nname = \"x\"\n[places.lobby]\ngroups = [\"Hud\"]\n[places.arena]\ngroups = [\"hud\"]\n",
    ] {
        assert!(
            config::parse_str(colliding).is_err(),
            "expected case-insensitive collision to be rejected:\n{colliding}"
        );
    }

    let cfg =
        config::parse_str("[project]\nname = \"x\"\nout = \"./dist\"\nplace_ids = [123, 456]\n")
            .unwrap();
    assert_eq!(cfg.out_dir_path(), std::path::Path::new("dist"));
    assert_eq!(cfg.place_ids_for(None), &[123, 456]);

    // `project.out` must never overlap source, package, or `.git` directories (including nested or case variants).
    for forbidden_out in [
        "src",
        "SRC",
        "./src/nested",
        "server",
        "Server",
        "client",
        "shared",
        "preload",
        "places",
        "places/lobby",
        "groups",
        "Packages",
        "packages/sub",
        "ServerPackages",
        "roblox_packages",
        "roblox_server_packages",
        ".git",
        ".git/hooks",
    ] {
        let toml = format!("[project]\nname = \"x\"\nout = \"{forbidden_out}\"\n");
        assert!(
            config::parse_str(&toml).is_err(),
            "expected `project.out = \"{forbidden_out}\"` to be rejected"
        );
    }

    // Multi-place `place_ids` per place are valid and distinct.
    let multi = config::parse_str(
        "[project]\nname = \"x\"\n[places.lobby]\nplace_ids = [101, 102]\n[places.arena]\nplace_ids = [201]\n",
    )
    .unwrap();
    assert_eq!(multi.place_ids_for(Some("lobby")), &[101, 102]);
    assert_eq!(multi.place_ids_for(Some("arena")), &[201]);

    // Invalid `place_ids` configurations must be rejected.
    for bad_toml in [
        "[project]\nname = \"x\"\nplace_ids = [0]\n",
        "[project]\nname = \"x\"\nplace_ids = [100, 100]\n",
        "[project]\nname = \"x\"\nplace_ids = [100]\n[places.lobby]\n",
        "[project]\nname = \"x\"\n[places.lobby]\nplace_ids = [100]\n[places.arena]\nplace_ids = [100]\n",
    ] {
        assert!(
            config::parse_str(bad_toml).is_err(),
            "expected config to be rejected:\n{bad_toml}"
        );
    }
}

#[test]
fn sync_config_keeps_toml_order_without_changing_build_order() {
    let dir = TempDir::new("place-order");
    let file = dir.path().join(constants::CONFIG_FILE_NAME);
    let initial =
        "[project]\nname='Game'\n[dev]\nsync='argon'\n[places.zoo]\nsync_port=8123\n[places.lobby]";
    write_file(&file, initial);
    let cfg = config::load(dir.path()).unwrap();
    assert_eq!(cfg.dev.sync, config::SyncTool::Argon);
    assert_eq!(cfg.places["zoo"].sync_port, Some(8123));
    assert_eq!(cfg.place_order, ["zoo", "lobby"]);
    assert_eq!(cfg.place_targets()[0].place_name, Some("lobby"));
    write_file(&file, &format!("{initial}\n[places.arena]"));
    assert_eq!(
        config::load(dir.path()).unwrap().place_order,
        ["zoo", "lobby", "arena"]
    );
    write_file(&file, &format!("{initial}\nsync_port=8123"));
    let err = config::load(dir.path()).unwrap_err().to_string();
    assert!(err.contains("lobby") && err.contains("zoo") && err.contains("8123"));
}
