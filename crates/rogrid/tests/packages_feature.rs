mod common;

use std::fs;

use common::{TempDir, write_file};
use rogrid::compiler::{CompileOptions, compile};
use rogrid::constants;
use serde_json::Value;

#[test]
fn wally_packages_wire_luaurc_rewrites_and_rojo_mounts_without_copying() {
    let dir = TempDir::new("wally-pkgs");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname = \"wally-game\"\n",
    );
    write_file(
        &dir.path().join("wally.toml"),
        r#"[package]
name = "acme/wally-game"
version = "0.1.0"
realm = "shared"

[place]
shared-packages = "game.ReplicatedStorage.Packages"
"#,
    );

    // Wally shared packages: .lua shims (including hyphenated name), folder package, and ignored `_Index`.
    write_file(
        &dir.path().join("Packages/React.lua"),
        "return { createElement = function() end }\n",
    );
    write_file(
        &dir.path().join("Packages/react-roblox.lua"),
        "return { createRoot = function() end }\n",
    );
    write_file(
        &dir.path().join("Packages/MyLib/init.luau"),
        "return { ok = true }\n",
    );
    write_file(
        &dir.path().join("Packages/MyLib/Util.luau"),
        "return { helper = true }\n",
    );
    write_file(
        &dir.path().join("Packages/_Index/internal/secret.lua"),
        "return {}\n",
    );

    // Wally server package.
    write_file(
        &dir.path().join("ServerPackages/ProfileStore.lua"),
        "return { New = function() end }\n",
    );

    write_file(
        &dir.path().join("src/client/App.luau"),
        r#"--!strict
local React = require("@pkg/React")
local ReactRoblox = require("@pkg/react-roblox")
local MyLib = require("@pkg/MyLib")
local Util = require("@pkg/MyLib/Util")
return { React = React, ReactRoblox = ReactRoblox, MyLib = MyLib, Util = Util }
"#,
    );
    write_file(
        &dir.path().join("src/server/Data.luau"),
        r#"--!strict
local ProfileStore = require("@server-pkg/ProfileStore")
local React = require("@pkg/React")
return { ProfileStore = ProfileStore, React = React }
"#,
    );

    let out = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();
    assert!(!out.diagnostics.has_errors(), "{:?}", out.diagnostics);

    // `.luaurc` gets `@pkg` and `@server-pkg` aliases.
    let luaurc: Value =
        serde_json::from_str(&fs::read_to_string(dir.path().join(".luaurc")).unwrap()).unwrap();
    assert_eq!(luaurc["aliases"]["pkg"], "./Packages");
    assert_eq!(luaurc["aliases"]["server-pkg"], "./ServerPackages");

    // Compiled Luau rewrites imports to Roblox service paths with bracket quoting for hyphens.
    let app_out = fs::read_to_string(
        dir.path()
            .join(".rogrid/out/StarterPlayer/StarterPlayerScripts/RoGrid/App.luau"),
    )
    .unwrap();
    assert!(app_out.contains("require(game:GetService(\"ReplicatedStorage\").Packages.React)"));
    assert!(
        app_out
            .contains("require(game:GetService(\"ReplicatedStorage\").Packages[\"react-roblox\"])")
    );
    assert!(app_out.contains("require(game:GetService(\"ReplicatedStorage\").Packages.MyLib)"));
    assert!(
        app_out.contains("require(game:GetService(\"ReplicatedStorage\").Packages.MyLib.Util)")
    );

    let data_out = fs::read_to_string(
        dir.path()
            .join(".rogrid/out/ServerScriptService/RoGrid/Data.luau"),
    )
    .unwrap();
    assert!(
        data_out
            .contains("require(game:GetService(\"ServerScriptService\").Packages.ProfileStore)")
    );

    // `default.project.json` mounts directly via relative `$path` without copying into `.rogrid/out/`.
    let proj: Value = serde_json::from_str(
        &fs::read_to_string(dir.path().join(".rogrid/default.project.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        proj["tree"]["ReplicatedStorage"]["Packages"]["$path"],
        "../Packages"
    );
    assert_eq!(
        proj["tree"]["ServerScriptService"]["Packages"]["$path"],
        "../ServerPackages"
    );
    assert!(
        !dir.path()
            .join(".rogrid/out/ReplicatedStorage/Packages")
            .exists()
    );
}

#[test]
fn pesde_packages_and_multi_place_per_place_mounting() {
    let dir = TempDir::new("pesde-multi-place");
    write_file(
        &dir.path().join("rogrid.toml"),
        r#"
[project]
name = "pesde-game"

[places.lobby]

[places.arena]
"#,
    );
    write_file(
        &dir.path().join("pesde.toml"),
        r#"name = "acme/pesde_game"
version = "0.1.0"

[place]
shared = "game.ReplicatedStorage.Packages"
server = "game.ServerScriptService.Packages"
"#,
    );

    write_file(
        &dir.path().join("roblox_packages/vide.luau"),
        "return { create = function() end }\n",
    );
    write_file(
        &dir.path().join("roblox_packages/.pesde/hidden.luau"),
        "return {}\n",
    );
    write_file(
        &dir.path().join("roblox_server_packages/profilestore.luau"),
        "return { New = function() end }\n",
    );

    // Lobby imports NO packages.
    write_file(
        &dir.path().join("places/lobby/server/Lobby.luau"),
        "return {}\n",
    );
    // Arena imports ONLY `@server-pkg/profilestore` -> must mount BOTH ServerPackages and
    // shared Packages (so server packages referencing shared packages work at runtime).
    write_file(
        &dir.path().join("places/arena/server/Match.luau"),
        "local Store = require(\"@server-pkg/profilestore\")\nreturn { Store = Store }\n",
    );

    let out = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();
    assert!(!out.diagnostics.has_errors(), "{:?}", out.diagnostics);

    // Root `.luaurc` always includes Pesde aliases for immediate autocomplete.
    let luaurc: Value =
        serde_json::from_str(&fs::read_to_string(dir.path().join(".luaurc")).unwrap()).unwrap();
    assert_eq!(luaurc["aliases"]["pkg"], "./roblox_packages");
    assert_eq!(luaurc["aliases"]["server-pkg"], "./roblox_server_packages");

    // Lobby does NOT mount unused packages.
    let lobby_proj: Value = serde_json::from_str(
        &fs::read_to_string(dir.path().join(".rogrid/places/lobby/default.project.json")).unwrap(),
    )
    .unwrap();
    assert!(lobby_proj["tree"].get("ReplicatedStorage").is_none());
    assert!(
        lobby_proj["tree"]["ServerScriptService"]
            .get("Packages")
            .is_none()
    );

    // Arena mounts both server + shared packages with exact multi-place relative paths.
    let arena_proj: Value = serde_json::from_str(
        &fs::read_to_string(dir.path().join(".rogrid/places/arena/default.project.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        arena_proj["tree"]["ServerScriptService"]["Packages"]["$path"],
        "../../../roblox_server_packages"
    );
    assert_eq!(
        arena_proj["tree"]["ReplicatedStorage"]["Packages"]["$path"],
        "../../../roblox_packages"
    );
}

#[test]
fn enforces_package_realms_missing_conflicts_and_mount_mismatches() {
    // 1. Realm enforcement + missing package error.
    let dir = TempDir::new("pkg-realm-errors");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname = \"pkg-errs\"\n",
    );
    write_file(&dir.path().join("Packages/Vide.luau"), "return {}\n");
    write_file(&dir.path().join("ServerPackages/Secret.lua"), "return {}\n");

    write_file(
        &dir.path().join("src/client/BadClient.luau"),
        "local _a = require(\"@server-pkg/Secret\")\nlocal _b = require(\"@pkg/Missing\")\n",
    );
    write_file(
        &dir.path().join("src/shared/BadShared.luau"),
        "local _ = require(\"@server-pkg/Secret\")\n",
    );
    write_file(
        &dir.path().join("src/preload/BadPreload.luau"),
        "local _ = require(\"@pkg/Vide\")\n",
    );

    let out = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: None,
        ..Default::default()
    })
    .unwrap();
    assert!(out.diagnostics.has_errors());
    let cross_realm = out
        .diagnostics
        .items()
        .iter()
        .filter(|d| d.code == constants::DIAG_IMPORT_CROSS_REALM)
        .count();
    let not_found = out
        .diagnostics
        .items()
        .iter()
        .filter(|d| d.code == constants::DIAG_IMPORT_NOT_FOUND)
        .count();
    assert_eq!(cross_realm, 3, "{:?}", out.diagnostics);
    assert_eq!(not_found, 1, "{:?}", out.diagnostics);

    // 2. Conflicting Wally + Pesde dirs + mismatched `wally.toml` `[place]` path.
    let conflict_dir = TempDir::new("pkg-conflicts");
    write_file(
        &conflict_dir.path().join("rogrid.toml"),
        "[project]\nname = \"pkg-conflict\"\n",
    );
    write_file(
        &conflict_dir.path().join("Packages/Vide.lua"),
        "return {}\n",
    );
    write_file(
        &conflict_dir.path().join("roblox_packages/vide.luau"),
        "return {}\n",
    );
    write_file(
        &conflict_dir.path().join("ServerPackages/Store.lua"),
        "return {}\n",
    );
    write_file(
        &conflict_dir.path().join("wally.toml"),
        r#"[package]
name = "acme/conflict"
version = "0.1.0"
realm = "shared"

[place]
server-packages = "game.ServerStorage.Packages"
"#,
    );

    let conflict_out = compile(&CompileOptions {
        root_dir: conflict_dir.path().to_path_buf(),
        out_dir: None,
        ..Default::default()
    })
    .unwrap();
    assert!(conflict_out.diagnostics.has_errors());
    let codes: Vec<&str> = conflict_out
        .diagnostics
        .items()
        .iter()
        .map(|d| d.code.as_str())
        .collect();
    assert!(
        codes.contains(&constants::DIAG_PKG_CONFLICTING_DIRS),
        "{codes:?}"
    );
    assert!(
        codes.contains(&constants::DIAG_PKG_MOUNT_MISMATCH),
        "{codes:?}"
    );
}
