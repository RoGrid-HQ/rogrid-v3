mod common;

use std::fs;

use common::{TempDir, write_file};
use rogrid::compiler::{CompileOptions, compile};
use rogrid::constants;
use serde_json::Value;

#[test]
fn single_place_emits_luaurc_rojo_project_and_rewritten_sources() {
    let dir = TempDir::new("single-place");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname = \"solo-game\"\n",
    );
    write_file(
        &dir.path().join("src/shared/Math.luau"),
        "--!strict\nexport function add(a: number, b: number): number\n    return a + b\nend\n",
    );
    write_file(
        &dir.path().join("src/server/Helper.luau"),
        "--!strict\nexport local multiplier = 2\n",
    );
    write_file(
        &dir.path().join("src/server/Shop.luau"),
        "--!strict\nlocal Math = require(\"@shared/Math\")\nlocal Helper = require(\"./Helper\")\n\nexport function calc(x: number): number\n    return Math.add(x, Helper.multiplier)\nend\n",
    );
    write_file(
        &dir.path().join("src/client/UI.luau"),
        "--!strict\nlocal Math = require(\"@shared/Math\")\nprint(Math.add(1, 2))\n",
    );

    let output = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();

    assert!(!output.diagnostics.has_errors(), "{:?}", output.diagnostics);

    // Check .luaurc
    let luaurc_raw = fs::read_to_string(dir.path().join(".luaurc")).unwrap();
    let luaurc: Value = serde_json::from_str(&luaurc_raw).unwrap();
    assert_eq!(luaurc["languageMode"], "strict");
    assert_eq!(luaurc["aliases"]["server"], "./src/server");
    assert_eq!(luaurc["aliases"]["shared"], "./src/shared");
    assert_eq!(luaurc["aliases"]["client"], "./src/client");
    assert_eq!(luaurc["aliases"]["preload"], "./src/preload");

    // Check default.project.json mounts only RoGrid with $ignoreUnknownInstances
    let proj_raw = fs::read_to_string(dir.path().join(".rogrid/default.project.json")).unwrap();
    let proj: Value = serde_json::from_str(&proj_raw).unwrap();
    assert_eq!(proj["name"], "solo-game");
    assert_eq!(
        proj["tree"]["ServerScriptService"]["$ignoreUnknownInstances"],
        true
    );
    assert_eq!(
        proj["tree"]["ServerScriptService"]["RoGrid"]["$path"],
        "out/ServerScriptService/RoGrid"
    );
    assert_eq!(
        proj["tree"]["ReplicatedStorage"]["RoGrid"]["$path"],
        "out/ReplicatedStorage/RoGrid"
    );
    assert_eq!(
        proj["tree"]["StarterPlayer"]["StarterPlayerScripts"]["RoGrid"]["$path"],
        "out/StarterPlayer/StarterPlayerScripts/RoGrid"
    );
    assert!(proj["tree"].get("ReplicatedFirst").is_none());

    // Check rewritten Luau preserves formatting and line count 1:1
    let shop_out = fs::read_to_string(
        dir.path()
            .join(".rogrid/out/ServerScriptService/RoGrid/Shop.luau"),
    )
    .unwrap();
    assert!(
        shop_out
            .contains("local Math = require(game:GetService(\"ReplicatedStorage\").RoGrid.Math)")
    );
    assert!(shop_out.contains("local Helper = require(\"./Helper\")"));
    assert_eq!(shop_out.lines().count(), 7);
}

#[test]
fn multi_place_isolates_places_and_rewrites_scoped_imports() {
    let dir = TempDir::new("multi-place");
    write_file(
        &dir.path().join("rogrid.toml"),
        r#"
[project]
name = "rpg"
out = "dist"

[places.lobby]

[places.arena]
groups = ["gameplay"]
"#,
    );

    write_file(
        &dir.path().join("src/shared/Types.luau"),
        "export type PlayerId = number\n",
    );
    write_file(
        &dir.path().join("src/server/Core.luau"),
        "export local version = 1\n",
    );
    write_file(
        &dir.path().join("groups/gameplay/shared/Weapons.luau"),
        "export local swordDamage = 25\n",
    );
    write_file(
        &dir.path().join("places/lobby/src/server/Queue.luau"),
        "local Core = require(\"@server/Core\")\nlocal Types = require(\"@shared/Types\")\nreturn { Core = Core, Types = Types }\n",
    );
    write_file(
        &dir.path().join("places/arena/server/Match.luau"),
        "local Core = require(\"@server/Core\")\nlocal Weapons = require(\"@gameplay/shared/Weapons\")\nreturn { Core = Core, Weapons = Weapons }\n",
    );

    let output = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();

    assert!(!output.diagnostics.has_errors(), "{:?}", output.diagnostics);

    // Check root .luaurc reflects per-scope optional `src/`
    let luaurc: Value =
        serde_json::from_str(&fs::read_to_string(dir.path().join(".luaurc")).unwrap()).unwrap();
    assert_eq!(luaurc["aliases"]["gameplay"], "./groups/gameplay");
    assert_eq!(luaurc["aliases"]["lobby"], "./places/lobby/src");
    assert_eq!(luaurc["aliases"]["arena"], "./places/arena");

    // Lobby output has core + lobby ONLY (zero arena / gameplay files!)
    let lobby_root = dir.path().join("dist/places/lobby");
    assert!(lobby_root.join("default.project.json").is_file());
    assert!(
        lobby_root
            .join("out/ServerScriptService/RoGrid/core/Core.luau")
            .is_file()
    );
    assert!(
        lobby_root
            .join("out/ServerScriptService/RoGrid/lobby/Queue.luau")
            .is_file()
    );
    assert!(
        !lobby_root
            .join("out/ServerScriptService/RoGrid/arena")
            .exists()
    );
    assert!(
        !lobby_root
            .join("out/ReplicatedStorage/RoGrid/groups")
            .exists()
    );

    let queue_out =
        fs::read_to_string(lobby_root.join("out/ServerScriptService/RoGrid/lobby/Queue.luau"))
            .unwrap();
    assert!(queue_out.contains("local Core = require(\"../core/Core\")"));
    assert!(queue_out.contains(
        "local Types = require(game:GetService(\"ReplicatedStorage\").RoGrid.core.Types)"
    ));

    // Arena output has core + gameplay + arena ONLY (zero lobby files!)
    let arena_root = dir.path().join("dist/places/arena");
    assert!(arena_root.join("default.project.json").is_file());
    assert!(
        arena_root
            .join("out/ServerScriptService/RoGrid/core/Core.luau")
            .is_file()
    );
    assert!(
        arena_root
            .join("out/ReplicatedStorage/RoGrid/groups/gameplay/Weapons.luau")
            .is_file()
    );
    assert!(
        arena_root
            .join("out/ServerScriptService/RoGrid/arena/Match.luau")
            .is_file()
    );
    assert!(
        !arena_root
            .join("out/ServerScriptService/RoGrid/lobby")
            .exists()
    );

    let match_out =
        fs::read_to_string(arena_root.join("out/ServerScriptService/RoGrid/arena/Match.luau"))
            .unwrap();
    assert!(match_out.contains("local Core = require(\"../core/Core\")"));
    assert!(match_out.contains(
        "local Weapons = require(game:GetService(\"ReplicatedStorage\").RoGrid.groups.gameplay.Weapons)"
    ));
}

#[test]
fn enforces_realm_place_alias_and_existence_rules() {
    let dir = TempDir::new("import-errors");
    write_file(
        &dir.path().join("rogrid.toml"),
        r#"
[project]
name = "strict-checks"

[places.lobby]

[places.arena]
groups = ["gameplay"]
"#,
    );

    write_file(&dir.path().join("src/server/Secret.luau"), "return 1\n");
    write_file(&dir.path().join("src/shared/Common.luau"), "return 1\n");
    write_file(
        &dir.path().join("groups/gameplay/shared/Weapons.luau"),
        "local _ = require(\"@arena/server/Match\")\nreturn 1\n",
    );
    write_file(
        &dir.path().join("places/arena/server/Match.luau"),
        "return 1\n",
    );

    // Client importing server (alias + relative escape) + unknown alias + not found
    write_file(
        &dir.path().join("src/client/Bad.luau"),
        r#"
local _a = require("@server/Secret")
local _b = require("../server/Secret")
local _c = require("@ghost/Foo")
local _d = require("@shared/Missing")
"#,
    );

    // Shared importing server
    write_file(
        &dir.path().join("src/shared/BadShared.luau"),
        "local _ = require(\"@server/Secret\")\n",
    );

    // Preload importing shared
    write_file(
        &dir.path().join("src/preload/BadPreload.luau"),
        "local _ = require(\"@shared/Common\")\n",
    );

    // Root importing place
    write_file(
        &dir.path().join("src/server/BadRoot.luau"),
        "local _ = require(\"@lobby/server/Queue\")\n",
    );

    // Lobby importing arena + unconfigured group gameplay
    write_file(
        &dir.path().join("places/lobby/server/Queue.luau"),
        "local _a = require(\"@arena/server/Match\")\nlocal _b = require(\"@gameplay/shared/Weapons\")\n",
    );

    let output = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();

    assert!(output.diagnostics.has_errors());
    assert!(output.emit_plan.is_empty());
    assert!(output.emit_summary.is_none());

    let mut counts = std::collections::HashMap::new();
    for diag in output.diagnostics.items() {
        *counts.entry(diag.code.as_str()).or_insert(0usize) += 1;
        assert!(diag.file.is_some());
        assert!(diag.span.is_some());
    }

    assert_eq!(counts.get(constants::DIAG_IMPORT_UNKNOWN_ALIAS), Some(&1));
    assert_eq!(counts.get(constants::DIAG_IMPORT_NOT_FOUND), Some(&1));
    // client->server (2) + shared->server (1) + preload->shared (1) = 4
    assert_eq!(counts.get(constants::DIAG_IMPORT_CROSS_REALM), Some(&4));
    // gameplay->arena (1) + root->lobby (1) + lobby->arena (1) + lobby->gameplay (1) = 4
    assert_eq!(counts.get(constants::DIAG_IMPORT_CROSS_PLACE), Some(&4));
}

#[test]
fn reports_duplicate_logical_module_key_collision() {
    let dir = TempDir::new("dup-logical-key");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname = \"dup-key\"\n",
    );
    write_file(&dir.path().join("src/shared/Foo.luau"), "return {}\n");
    write_file(&dir.path().join("src/shared/Foo/init.luau"), "return {}\n");

    let out = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: None,
        ..Default::default()
    })
    .unwrap();
    assert!(out.diagnostics.has_errors());
    assert!(
        out.diagnostics
            .items()
            .iter()
            .any(|d| d.code == constants::DIAG_IMPORT_DUPLICATE_MODULE)
    );
}

#[test]
fn luaurc_preserves_user_settings_and_replaces_managed_aliases() {
    let dir = TempDir::new("luaurc-preserve-settings");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname = \"luaurc-merge\"\n",
    );
    write_file(
        &dir.path().join(".luaurc"),
        r#"{
  "languageMode": "nonstrict",
  "lint": { "*": true, "LocalUnused": false },
  "globals": ["CUSTOM_GLOBAL"],
  "aliases": {
    "stale": "./old"
  }
}
"#,
    );
    write_file(
        &dir.path().join("src/server/.luaurc"),
        r#"{
  "lint": { "GlobalUsedAsLocal": false }
}
"#,
    );
    write_file(
        &dir.path().join("src/server/Shop.luau"),
        "--!strict\nreturn {}\n",
    );

    let first = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();
    assert!(!first.diagnostics.has_errors(), "{:?}", first.diagnostics);

    // Root `.luaurc` preserves user settings & explicit `languageMode`, replaces `aliases`.
    let root_luaurc: Value =
        serde_json::from_str(&fs::read_to_string(dir.path().join(".luaurc")).unwrap()).unwrap();
    assert_eq!(root_luaurc["languageMode"], "nonstrict");
    assert_eq!(root_luaurc["lint"]["*"], true);
    assert_eq!(root_luaurc["lint"]["LocalUnused"], false);
    assert_eq!(root_luaurc["globals"][0], "CUSTOM_GLOBAL");
    assert_eq!(root_luaurc["aliases"]["server"], "./src/server");
    assert!(root_luaurc["aliases"].get("stale").is_none());

    // Realm `.luaurc` preserves user lint settings alongside managed `@rogrid` alias.
    let server_luaurc_path = dir.path().join("src/server/.luaurc");
    let server_luaurc: Value =
        serde_json::from_str(&fs::read_to_string(&server_luaurc_path).unwrap()).unwrap();
    assert_eq!(server_luaurc["lint"]["GlobalUsedAsLocal"], false);
    assert!(server_luaurc["aliases"]["rogrid"].is_string());

    // Removing the last server module strips `aliases` from `src/server/.luaurc`
    // without deleting the user's lint settings.
    fs::remove_file(dir.path().join("src/server/Shop.luau")).unwrap();
    let second = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();
    assert!(!second.diagnostics.has_errors(), "{:?}", second.diagnostics);
    assert!(server_luaurc_path.is_file());
    let cleaned_server_luaurc: Value =
        serde_json::from_str(&fs::read_to_string(&server_luaurc_path).unwrap()).unwrap();
    assert_eq!(cleaned_server_luaurc["lint"]["GlobalUsedAsLocal"], false);
    assert!(cleaned_server_luaurc.get("aliases").is_none());
}

#[test]
fn invalid_luaurc_reports_diagnostic_and_does_not_overwrite_file() {
    let dir = TempDir::new("luaurc-invalid");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname = \"bad-luaurc\"\n",
    );
    let broken_root = "{ \"lint\": ";
    write_file(&dir.path().join(".luaurc"), broken_root);

    let out = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();

    assert!(out.diagnostics.has_errors());
    assert!(
        out.diagnostics
            .items()
            .iter()
            .any(|d| d.code == constants::DIAG_LAYOUT_INVALID_LUAURC)
    );
    assert!(out.emit_summary.is_none());
    assert_eq!(
        fs::read_to_string(dir.path().join(".luaurc")).unwrap(),
        broken_root
    );

    // Non-object JSON (e.g. an array) is also rejected cleanly.
    let array_root = "[]\n";
    write_file(&dir.path().join(".luaurc"), array_root);
    let out_array = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();
    assert!(out_array.diagnostics.has_errors());
    assert!(
        out_array
            .diagnostics
            .items()
            .iter()
            .any(|d| d.code == constants::DIAG_LAYOUT_INVALID_LUAURC)
    );
    assert_eq!(
        fs::read_to_string(dir.path().join(".luaurc")).unwrap(),
        array_root
    );
}

#[test]
fn link_stage_reports_generated_output_and_module_folder_collisions() {
    // 1. User module colliding with RoGrid-generated `_Boot.server.luau` / `_Runtime.luau`.
    let out_col = TempDir::new("link-output-collision");
    write_file(
        &out_col.path().join("rogrid.toml"),
        "[project]\nname = \"out-collision\"\n",
    );
    write_file(
        &out_col.path().join("src/server/_Boot.server.luau"),
        "--!strict\nprint(\"user boot\")\n",
    );
    write_file(
        &out_col.path().join("src/shared/_Runtime.luau"),
        "--!strict\nreturn {}\n",
    );
    write_file(
        &out_col.path().join("src/server/Shop.luau"),
        r#"--!strict
local Net = require("@rogrid/net")
return {
	buy = Net.remote(function(_player: Player) end),
}
"#,
    );

    let out = compile(&CompileOptions {
        root_dir: out_col.path().to_path_buf(),
        out_dir: Some(out_col.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();
    assert!(out.diagnostics.has_errors());
    let collision_count = out
        .diagnostics
        .items()
        .iter()
        .filter(|d| d.code == constants::DIAG_LAYOUT_OUTPUT_COLLISION)
        .count();
    assert_eq!(collision_count, 2, "{:?}", out.diagnostics);
    assert!(out.emit_summary.is_none());

    // 2. Module file alongside a folder of the same name (`Shop.luau` + `Shop/Stock.luau`).
    let folder_col = TempDir::new("link-folder-collision");
    write_file(
        &folder_col.path().join("rogrid.toml"),
        "[project]\nname = \"folder-collision\"\n",
    );
    write_file(
        &folder_col.path().join("src/server/Shop.luau"),
        "--!strict\nreturn {}\n",
    );
    write_file(
        &folder_col.path().join("src/server/Shop/Stock.luau"),
        "--!strict\nreturn {}\n",
    );

    let folder_out = compile(&CompileOptions {
        root_dir: folder_col.path().to_path_buf(),
        out_dir: Some(folder_col.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();
    assert!(folder_out.diagnostics.has_errors());
    let diag = folder_out
        .diagnostics
        .items()
        .iter()
        .find(|d| d.code == constants::DIAG_LAYOUT_MODULE_FOLDER_COLLISION)
        .expect("expected module-folder-collision diagnostic");
    assert!(
        diag.message.contains("src/server/Shop/init.luau"),
        "expected init.luau suggestion in: {}",
        diag.message
    );
    assert!(folder_out.emit_summary.is_none());
}
