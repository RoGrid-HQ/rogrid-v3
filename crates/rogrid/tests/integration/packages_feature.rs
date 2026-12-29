use std::fs;

use crate::common::{TempDir, write_file};
use rogrid::compiler::diagnostics;
use rogrid::compiler::features::packages::constants;
use rogrid::compiler::{CompileOptions, compile};
use rogrid::constants as common;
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
    assert_eq!(luaurc["aliases"]["pkg"], "./.rogrid/stubs/pkg");
    assert_eq!(
        luaurc["aliases"]["server-pkg"],
        "./.rogrid/stubs/server-pkg"
    );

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
    assert_eq!(luaurc["aliases"]["pkg"], "./.rogrid/stubs/pkg");
    assert_eq!(
        luaurc["aliases"]["server-pkg"],
        "./.rogrid/stubs/server-pkg"
    );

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
        .filter(|d| d.code == diagnostics::DIAG_IMPORT_CROSS_REALM)
        .count();
    let not_found = out
        .diagnostics
        .items()
        .iter()
        .filter(|d| d.code == diagnostics::DIAG_IMPORT_NOT_FOUND)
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

/// Shared by the sourcemap assertions and the real Solver V2 consumer checks.
pub(super) fn write_packages(root: &std::path::Path, pesde: bool) {
    fs::create_dir_all(root.join("places/game/server")).unwrap();
    write_file(
        &root.join("rogrid.toml"),
        "[project]\nname = \"packages\"\n[places.game]\n",
    );
    let (shared, server, index) = if pesde {
        ("roblox_packages", "roblox_server_packages", ".pesde")
    } else {
        ("Packages", "ServerPackages", "_Index")
    };
    let pkg = root.join(shared);
    let internal = pkg.join(index);
    let backend = root.join(server);
    let link = |folder: &std::path::Path, name: &str, target: &str| {
        let src = if pesde {
            format!("local module = require(\"./{index}/{target}\")\nreturn module")
        } else {
            let (version, lib) = target.split_once('/').unwrap();
            format!(
                "local Packages = script.Parent\nreturn require(Packages._Index[\"{version}\"][\"{lib}\"])"
            )
        };
        write_file(&folder.join(format!("{name}.lua")), &src);
    };
    link(&pkg, "React", "org+react@1.2.3/react");
    link(&pkg, "Fusion", "org_fusion@3/fusion");
    link(&backend, "Store", "org_store@1/store");
    write_file(
        &internal.join("org+react@1.2.3/Shared.lua"),
        if pesde {
            "local M = require(\"../org_shared@1/shared\")\nexport type Renamed = M.Key\nreturn M"
        } else {
            "local P = script.Parent.Parent\nlocal M = require(P[\"org_shared@1\"]:WaitForChild(\"shared\"))\nexport type Renamed = M.Key\nreturn M"
        },
    );
    write_file(
        &pkg.join("Shared.lua"),
        &format!(
            "local M = require(script.Parent:FindFirstChild(\"{index}\")[\"org+react@1.2.3\"].Shared)\nexport type Second = M.Renamed\nreturn M"
        ),
    );
    write_file(
        &internal.join("org_shared@1/shared.lua"),
        r#"--!strict
export type Key = string
local upstreamError: number = "broken upstream"
print(upstreamError)
return {count = 42}
"#,
    );
    let react = internal.join("org+react@1.2.3/react");
    write_file(
        &react.join("default.project.json"),
        r#"{"tree":{"$path":"src","Extra":{"$path":"extra.lua"},"Config":{"$className":"Configuration"}}}"#,
    );
    write_file(&react.join("extra.lua"), "return {}");
    write_file(
        &react.join("src/init.luau"),
        r#"--!strict
local Shared = require(script.Parent.Shared)
local Helper = require(script.Helper)
export type Key = Shared.Key
export type Token = Shared.Renamed
return {label = Helper.label, count = Shared.count}
"#,
    );
    write_file(&react.join("src/Helper.lua"), "return {label = \"text\"}");
    write_file(&react.join("src/Config/item.json"), "{}");
    write_file(&react.join("src/Config/settings.toml"), "key = 1");
    write_file(&react.join("src/Config/Notes.txt"), "hello");
    write_file(
        &react.join("src/Config/Notes.meta.json"),
        r#"{"className":"ObjectValue"}"#,
    );
    write_file(
        &react.join("src/Config/Empty/init.meta.json"),
        r#"{"className":"Model"}"#,
    );
    write_file(&react.join("src/Engine/init.server.lua"), "");
    write_file(&react.join("src/Run.client.luau"), "");
    write_file(
        &pkg.join("FolderLink/init.lua"),
        "return require(\"@self/Child\")",
    );
    write_file(
        &pkg.join("FolderLink/Child.luau"),
        "export type Name = string\nreturn { name = \"child\" }",
    );
    let fusion = internal.join("org_fusion@3/fusion");
    write_file(
        &fusion.join("Types.luau"),
        "export type Default = number\nreturn { count = 1 }",
    );
    write_file(
        &fusion.join("init.luau"),
        r#"--!strict
local Types = require(script.Types)
local Fusion = { value = 42 }
local secret = {}
type Fusion = typeof(Fusion)
type D = Types.Default
type Fn<T...> = (T...) -> T...
export type Mapper<T = Fn<(D, string)>> = T
export type Library<T = typeof(Types)> = T
export type Scope<C = Fusion> = { constructors: C }
export type Default = string
export type Box<T = Default> = { value: T }
export type Nested<T = Box<Default>> = { inner: T }
export type Other<T = D, U = Types.Default> = { first: T, second: U }
export type Hidden<T = typeof(secret)> = { private: T }
export type Signal<A... = (string, number)> = (A...) -> boolean
export type Callback<T... = ...unknown> = (T...) -> ()
export type function Identity(t) return t end
export type function Zero() return types.number end
export type function First(first, ...) return first end
return Fusion
"#,
    );
    write_file(
        &backend.join(index).join("org_store@1/Dep.lua"),
        &format!(
            "local RS = game:GetService(\"ReplicatedStorage\")\nreturn require(RS.Packages[\"{index}\"][\"org_shared@1\"].shared)"
        ),
    );
    write_file(
        &backend.join(index).join("org_store@1/store.lua"),
        "local D = require(script.Parent.Dep)\nexport type Key = D.Key\nreturn {count = D.count}",
    );
    write_file(
        &pkg.join("Direct.lua"),
        "export type Id = string\nreturn { value = true }",
    );
    write_file(
        &pkg.join("MyLib/init.luau"),
        "local Util = require(script.Util)\nexport type Id = Util.Id\nreturn { value = Util.value }",
    );
    write_file(
        &pkg.join("MyLib/Util.luau"),
        "export type Id = number\nreturn { value = 1 }",
    );
}

fn build(root: &std::path::Path) -> rogrid::compiler::CompileOutput {
    let output = compile(&CompileOptions {
        root_dir: root.to_path_buf(),
        out_dir: Some(root.to_path_buf()),
        ..Default::default()
    })
    .unwrap();
    assert!(!output.diagnostics.has_errors(), "{:?}", output.diagnostics);
    crate::common::assert_strict_luau(&output);
    output
}

fn child<'a>(tree: &'a Value, path: &str) -> &'a Value {
    path.split('/').fold(tree, |node, name| {
        let children = node["children"].as_array().unwrap();
        assert!(
            children
                .windows(2)
                .all(|pair| pair[0]["name"].as_str() < pair[1]["name"].as_str())
        );
        children
            .iter()
            .find(|c| c["name"] == name)
            .unwrap_or_else(|| panic!("missing {name} in {node}"))
    })
}

#[test]
fn emits_complete_package_map_rewrites_only_linkers_and_prunes_removed_packages() {
    for pesde in [true, false] {
        let dir = TempDir::new("pkg-map");
        let root = dir.path();
        write_packages(root, pesde);
        let (shared, server, index) = if pesde {
            ("roblox_packages", "roblox_server_packages", ".pesde")
        } else {
            ("Packages", "ServerPackages", "_Index")
        };
        let read = |file: &str| fs::read_to_string(root.join(file)).unwrap();
        let original = read(&format!("{shared}/React.lua"));
        let out = build(root);
        let map: Value = serde_json::from_str(&read(".rogrid/packages.sourcemap.json")).unwrap();
        let config: Value = serde_json::from_str(&read(".luaurc")).unwrap();
        assert_eq!(config["aliases"]["game"], "./places/game");
        let packages = child(&map, "ReplicatedStorage/Packages");
        assert_eq!(
            child(packages, "React")["filePaths"][0],
            ".rogrid/stubs/pkg/React.luau"
        );
        assert_eq!(
            child(packages, "MyLib")["filePaths"][0],
            format!("{shared}/MyLib/init.luau")
        );
        assert_eq!(
            child(packages, "MyLib/Util")["filePaths"][0],
            format!("{shared}/MyLib/Util.luau")
        );
        assert_eq!(
            child(packages, "Direct")["filePaths"][0],
            format!("{shared}/Direct.lua")
        );
        assert!(
            read(".rogrid/stubs/pkg/MyLib/init.luau")
                .contains(&format!("require(\"../../../{shared}/MyLib\")"))
        );
        assert!(
            read(".rogrid/stubs/pkg/MyLib/Util.luau")
                .contains(&format!("require(\"../../../../{shared}/MyLib/Util\")"))
        );
        assert!(
            read(".rogrid/stubs/pkg/Direct.luau")
                .contains(&format!("require(\"../../../{shared}/Direct\")"))
        );
        let react = child(packages, &format!("{index}/org+react@1.2.3/react"));
        assert_eq!(
            react["filePaths"][0],
            format!("{shared}/{index}/org+react@1.2.3/react/src/init.luau")
        );
        for (path, class) in [
            ("Helper", "ModuleScript"),
            ("Config", "Configuration"),
            ("Config/item", "ModuleScript"),
            ("Config/settings", "ModuleScript"),
            ("Config/Notes", "ObjectValue"),
            ("Config/Empty", "Model"),
            ("Engine", "Script"),
            ("Run", "LocalScript"),
            ("Extra", "ModuleScript"),
        ] {
            assert_eq!(child(react, path)["className"], class);
        }
        let transitive = child(packages, &format!("{index}/org+react@1.2.3/Shared"))["filePaths"]
            [0]
        .as_str()
        .unwrap();
        assert!(transitive.starts_with(".rogrid/stubs/pkg-linkers/shared/"));
        let link = read(transitive);
        assert!(link.contains("require(\"../org_shared@1/shared\")"));
        assert!(link.contains("export type Key = _M.Key"));
        assert!(link.contains("export type Renamed = _M.Key"));
        let dep = child(
            &map,
            &format!("ServerScriptService/Packages/{index}/org_store@1/Dep"),
        )["filePaths"][0]
            .as_str()
            .unwrap();
        assert!(dep.starts_with(".rogrid/stubs/pkg-linkers/server/"));
        assert!(read(dep).contains(&format!(
            "require(\"../../../../ReplicatedStorage/Packages/{index}/org_shared@1/shared\")"
        )));
        let fusion = read(".rogrid/stubs/pkg/Fusion.luau");
        for expected in [
            "Scope<C = typeof(_M)>",
            "Box<T = _M.Default>",
            "Nested<T = _M.Box<_M.Default>>",
            "Other<T = _D1.Default, U = _D1.Default>",
            "Hidden<T = unknown>",
            "Signal<A... = (string, number)> = _M.Signal<A...>",
            "Callback<T... = ...unknown>",
            "Identity<t> = _M.Identity<t>",
            "Zero = _M.Zero<>",
        ] {
            assert!(
                fusion.contains(expected),
                "{expected} missing from {fusion}"
            );
        }
        assert_eq!(fusion.matches("local _D").count(), 1);
        assert!(
            out.emit_plan
                .files()
                .values()
                .all(|s| !s.contains("@game/"))
        );
        assert_eq!(original, read(&format!("{shared}/React.lua")));
        assert_eq!(out.emit_plan.files(), build(root).emit_plan.files());
        fs::remove_dir_all(root.join(shared)).unwrap();
        fs::remove_dir_all(root.join(server)).unwrap();
        build(root);
        for stale in [
            dep,
            transitive,
            ".rogrid/stubs/pkg",
            ".rogrid/stubs/server-pkg",
        ] {
            assert!(!root.join(stale).exists(), "{stale}");
        }
        let empty: Value = serde_json::from_str(&read(".rogrid/packages.sourcemap.json")).unwrap();
        assert_eq!(
            empty,
            serde_json::json!({"name":"Game","className":"DataModel","children":[]})
        );
    }
}

#[test]
fn custom_out_dir_handles_cycles_parse_failures_and_private_defaults() {
    let dir = TempDir::new("pkg-custom");
    let root = dir.path();
    write_file(
        &root.join("rogrid.toml"),
        "[project]\nname = \"custom\"\nout = \"build/types\"\n",
    );
    build(root);
    assert!(root.join("build/types/packages.sourcemap.json").is_file());
    for (name, src) in [
        ("A", "return require(script.Parent.B)"),
        ("B", "return require(script.Parent.A)"),
        ("Broken", "return require(script.Parent._Index.Broken)"),
        ("_Index/Broken", "export type Broken = ."),
        (
            "Real",
            "local m = require(script.Parent.Defaults)\nprint(m)\nreturn m",
        ),
        (
            "Typed",
            "local m = require(\"./Defaults\")\nexport type Alias = m.Exported\nreturn m",
        ),
        (
            "Defaults",
            r#"local private = {}
local _M = {}
type Recursive = Recursive
type Pair<T> = { read value: T, other: T? }
export type Exported = string
export type _M<_rogrid_m = any> = _rogrid_m
export type F<A = Pair<Exported>, B = (x: Exported) -> Exported?, C = typeof(_M), D = Recursive, E = {read value: any}, T... = ...typeof(private)> = A
return _M"#,
        ),
    ] {
        write_file(&root.join(format!("Packages/{name}.luau")), src);
    }
    write_file(&root.join("ServerPackages/Server.lua"), "return {}");
    build(root);
    let config: Value =
        serde_json::from_str(&fs::read_to_string(root.join(".luaurc")).unwrap()).unwrap();
    assert_eq!(config["aliases"]["pkg"], "./build/types/stubs/pkg");
    assert_eq!(
        config["aliases"]["server-pkg"],
        "./build/types/stubs/server-pkg"
    );
    let read = |name: &str| {
        fs::read_to_string(root.join(format!("build/types/stubs/pkg/{name}.luau"))).unwrap()
    };
    assert!(read("A").contains("require(\"./B\")"));
    assert!(read("B").contains("require(\"./A\")"));
    assert!(read("Broken").contains("require(\"./_Index/Broken\")"));
    assert!(!read("Broken").contains("export type"));
    assert!(read("Real").contains("require(\"../../../../Packages/Real\")"));
    let typed = read("Typed");
    for expected in [
        "local _rogrid_m1 =",
        "Alias = _rogrid_m1.Exported",
        "A = { read value: _rogrid_m1.Exported, other: _rogrid_m1.Exported? }",
        "B = (x: _rogrid_m1.Exported) -> _rogrid_m1.Exported?",
        "C = typeof(_rogrid_m1)",
        "D = unknown",
        "E = {read value: (any)}",
        "T... = ...unknown",
        "_M<_rogrid_m = any>",
    ] {
        assert!(typed.contains(expected), "{expected} missing from {typed}");
    }
    assert!(rogrid_luau::parse(&typed).errors.is_empty(), "{typed}");
    assert!(!root.join(".rogrid").exists());
}

#[cfg(unix)]
#[test]
fn symlinked_mounts_work_but_internal_links_and_escaping_projects_are_ignored() {
    use std::os::unix::fs::symlink;
    for (shared, server) in [
        ("Packages", "ServerPackages"),
        ("roblox_packages", "roblox_server_packages"),
    ] {
        let dir = TempDir::new("pkg-boundaries");
        let root = dir.path();
        write_file(&root.join("rogrid.toml"), "[project]\nname = \"safe\"\n");
        write_file(&root.join("outside/Secret.luau"), "return {}");
        write_file(&root.join("install/outside/Secret.luau"), "return {}");
        write_file(&root.join("install/server/Private.luau"), "return {}");
        write_file(
            &root.join("install/shared/Lib/default.project.json"),
            r#"{"tree":{"$path":".","Escape":{"$path":"../../outside"},"Symlink":{"$path":"linked/Secret.luau"},"Loop":{"$path":".."},"../bad":{"$path":"Valid.luau"}}}"#,
        );
        write_file(&root.join("install/shared/Lib/Valid.luau"), "return {}");
        symlink(root.join("install/shared"), root.join(shared)).unwrap();
        symlink(root.join("install/server"), root.join(server)).unwrap();
        symlink(root.join("outside"), root.join(shared).join("Lib/linked")).unwrap();
        symlink(
            root.join("outside/Secret.luau"),
            root.join(server).join("Secret.luau"),
        )
        .unwrap();
        let out = build(root);
        let map = fs::read_to_string(root.join(".rogrid/packages.sourcemap.json")).unwrap();
        assert!(
            !map.contains("Secret") && !map.contains("outside") && !map.contains("install/"),
            "{map}"
        );
        assert!(
            map.contains(&format!("{shared}/Lib/Valid.luau"))
                && map.contains(&format!("{server}/Private.luau"))
        );
        assert!(
            out.emit_plan
                .files()
                .keys()
                .all(|p| !p.to_string_lossy().contains(".."))
        );
        assert!(root.join(".rogrid/stubs/pkg/Lib/Valid.luau").exists());
        assert!(root.join(".rogrid/stubs/server-pkg/Private.luau").exists());
    }
}

#[test]
fn unchanged_maps_are_skipped_and_failed_replacements_clean_up() {
    let dir = TempDir::new("pkg-atomic");
    let root = dir.path();
    write_file(&root.join("rogrid.toml"), "[project]\nname = \"atomic\"\n");
    build(root);
    let managed = root.join(".rogrid");
    let map = managed.join("packages.sourcemap.json");
    let snapshot = root.join("old.json");
    fs::hard_link(&map, &snapshot).unwrap();
    let old = fs::read(&snapshot).unwrap();
    assert_eq!(build(root).emit_summary.unwrap().written, 0);
    write_file(&root.join("Packages/Test.lua"), "return {}");
    build(root);
    assert_eq!(fs::read(&snapshot).unwrap(), old);
    assert_ne!(fs::read(&map).unwrap(), old);
    fs::remove_file(&map).unwrap();
    fs::create_dir(&map).unwrap();
    let failed = compile(&CompileOptions {
        root_dir: root.to_path_buf(),
        out_dir: Some(root.to_path_buf()),
        ..Default::default()
    });
    assert!(failed.is_err());
    assert!(fs::read_dir(managed).unwrap().all(|e| {
        !e.unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(common::EMIT_TEMP_PREFIX)
    }));
}

#[test]
fn failed_stub_writes_leave_the_previous_package_map_in_place() {
    let dir = TempDir::new("pkg-publish");
    let root = dir.path();
    write_file(&root.join("rogrid.toml"), "[project]\nname = \"publish\"\n");
    build(root);
    let map = root.join(".rogrid/packages.sourcemap.json");
    let before = fs::read(&map).unwrap();
    write_file(
        &root.join("Packages/Test.lua"),
        "return require(script.Parent._Impl)",
    );
    write_file(&root.join("Packages/_Impl.lua"), "return {}");
    fs::create_dir_all(root.join(".rogrid/stubs/pkg/Test.luau")).unwrap();
    assert!(
        compile(&CompileOptions {
            root_dir: root.to_path_buf(),
            out_dir: Some(root.to_path_buf()),
            ..Default::default()
        })
        .is_err()
    );
    assert_eq!(fs::read(&map).unwrap(), before);
}

#[test]
fn interrupted_build_recovers_without_pruning_another_writers_temps() {
    use std::time::{Duration, SystemTime};
    let dir = TempDir::new("pkg-temp");
    let root = dir.path();
    write_file(&root.join("rogrid.toml"), "[project]\nname = \"temp\"\n");
    let managed = root.join(".rogrid");
    let temp = |id| managed.join(format!("{}.1.{id}", common::EMIT_TEMP_PREFIX));
    let active = temp(1);
    let stale = temp(2);
    write_file(&active, "in progress");
    let file = fs::File::create(&stale).unwrap();
    file.set_modified(
        SystemTime::now() - Duration::from_secs(common::EMIT_STALE_TEMP_AGE_SECS + 1),
    )
    .unwrap();
    drop(file);
    build(root);
    assert!(!stale.exists());
    assert_eq!(fs::read_to_string(&active).unwrap(), "in progress");
    let nested = managed.join("stubs").join(active.file_name().unwrap());
    write_file(&nested, "nested");
    build(root);
    assert!(nested.is_file() && active.is_file());
}

fn package_project(files: &[(&str, &str)]) -> TempDir {
    let dir = TempDir::new("package-types");
    let root = dir.path();
    write_file(
        &root.join("rogrid.toml"),
        "[project]\nname = \"packages\"\n",
    );
    for &(path, text) in files {
        write_file(&root.join("Packages").join(path), text);
    }
    dir
}

fn package_map(root: &std::path::Path) -> Value {
    let map = fs::read_to_string(root.join(".rogrid/packages.sourcemap.json")).unwrap();
    let map: Value = serde_json::from_str(&map).unwrap();
    child(&map, "ReplicatedStorage/Packages").clone()
}

fn package_stub(root: &std::path::Path, name: &str) -> String {
    let text = fs::read_to_string(root.join(format!(".rogrid/stubs/pkg/{name}.luau"))).unwrap();
    let parsed = rogrid_luau::parse(&text);
    assert!(!parsed.has_errors(), "{text}\n{:?}", parsed.errors);
    text
}

#[test]
fn projects_merge_children_and_parse_jsonc_names_paths_metadata_and_assets() {
    let dir = package_project(&[
        (
            "nested/default.project.json",
            r#"{
            // The folder and the instance have different names.
            "name": "Library",
            "unused": ["https://example.test/\"/*,}*/", /* trivia */ ],
            "tree": {
                "$path": {"optional": "src",},
                "Named": {"$path": "child.project.json"},
                "Loop": {"$path": "default.project.json"},
            }, // trailing
        }"#,
        ),
        (
            "nested/child.project.json",
            r#"{"name":"Ignored","tree":{"$path":"entry.lua","Cycle":{"$path":"default.project.json"}}}"#,
        ),
        ("nested/entry.lua", "return {}"),
        ("nested/src/init.luau", "return {}"),
        ("nested/src/Text.txt", "text"),
        (
            "nested/src/Text.meta.json",
            r#"{/* metadata */"className":"ObjectValue",}"#,
        ),
        (
            "Empty/default.project.json",
            r#"{"name":"","tree":{"$path":"."}}"#,
        ),
        ("Empty/init.lua", "return {}"),
        ("Dual.luau", "return {}"),
        ("Dual/Sub.luau", "return {}"),
        ("Studio.plugin.lua", "return {}"),
        ("Other.plugin.luau", "return {}"),
        ("Tree.model.json", "{}"),
        ("Settings.jsonc", "{}"),
        ("Config.yaml", "a: 1"),
        ("Languages.csv", "Key,Source"),
    ]);
    let root = dir.path();
    build(root);
    let packages = package_map(root);
    for (name, file) in [
        ("Library", "nested/src/init.luau"),
        ("Library/Named", "nested/entry.lua"),
        ("Empty", "Empty/init.lua"),
        ("Dual", "Dual.luau"),
        ("Dual/Sub", "Dual/Sub.luau"),
    ] {
        assert_eq!(
            child(&packages, name)["filePaths"][0],
            format!("Packages/{file}")
        );
    }
    for (name, class) in [
        ("Library/Text", "ObjectValue"),
        ("Library/Loop", "Folder"),
        ("Library/Named/Cycle", "Folder"),
        ("Settings", "ModuleScript"),
        ("Config", "ModuleScript"),
        ("Languages", "LocalizationTable"),
    ] {
        assert_eq!(child(&packages, name)["className"], class);
    }
    for absent in ["Studio", "Other", "Tree.model", "child.project"] {
        assert!(!packages.to_string().contains(absent));
    }
    package_stub(root, "Dual/init");
    package_stub(root, "Dual/Sub");
}

#[test]
fn unrepresentable_public_paths_remain_in_the_map_without_output_collisions() {
    let dir = package_project(&[("Impl.luau", "return {}")]);
    let root = dir.path();
    let mut tree = serde_json::json!({});
    let long = "x".repeat(constants::MAX_PACKAGE_STUB_SEGMENT_BYTES + 1);
    let valid = "y".repeat(constants::MAX_PACKAGE_STUB_SEGMENT_BYTES);
    let rejected = [
        "init",
        "INIT",
        "run.server",
        "run.client",
        "run.plugin",
        "RUN.SERVER",
        "bad<",
        "bad>",
        "bad:",
        "bad\"",
        "bad/",
        "bad\\",
        "bad|",
        "bad?",
        "bad*",
        "bad\x01",
        "bad\x7f",
        "end.",
        "end ",
        "con",
        "PRN",
        "Aux.txt",
        "NuL",
        "com1",
        "COM9.log",
        "lpt1",
        "LPT9",
        &long,
        "foo",
    ];
    for name in rejected.into_iter().chain(["Foo", "com10", "lpt0", &valid]) {
        tree[name] = serde_json::json!({"$path":"Impl.luau"});
    }
    tree["Lib"] = serde_json::json!({"$path":"Impl.luau","init":{"$path":"Impl.luau"},"Sub":{"$path":"Impl.luau"}});
    tree["Foo.luau"] = serde_json::json!({"Child":{"$path":"Impl.luau"}});
    write_file(
        &root.join("Packages/default.project.json"),
        &serde_json::json!({"tree":tree}).to_string(),
    );
    let first = build(root);
    let packages = package_map(root);
    for name in rejected {
        assert!(
            packages["children"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["name"] == name),
            "{name:?}"
        );
    }
    let stubs: Vec<_> = first
        .emit_plan
        .files()
        .keys()
        .filter_map(|path| path.strip_prefix(".rogrid/stubs/pkg").ok())
        .collect();
    assert_eq!(stubs.len(), 6, "{stubs:?}");
    for name in ["Foo", "com10", "lpt0", &valid, "Lib/init", "Lib/Sub"] {
        package_stub(root, name);
    }
    assert_eq!(first.emit_plan.files(), build(root).emit_plan.files());
}

#[test]
fn require_arguments_resolve_through_groups_casts_timeouts_and_parent_paths() {
    let dir = package_project(&[
        ("Lib/init.luau", "export type Name = string\nreturn {}"),
        ("Lib/Child.luau", "return require(\".\")"),
        ("Lib/Sub/Grandchild.luau", "return require(\"..\")"),
        (
            "Cast/init.lua",
            "return require(script.Sub :: ModuleScript)",
        ),
        ("Cast/Sub.lua", "export type Name = string\nreturn {}"),
        (
            "Timed.lua",
            "return require(script.Parent:WaitForChild((\"Lib\"), 2))",
        ),
        (
            "Grouped.lua",
            "return require(script.Parent:WaitForChild((\"Lib\")))",
        ),
        (
            "Annotated.lua",
            "type API = {small: number}\nlocal M: API = require(script.Parent.Lib)\nreturn M",
        ),
        (
            "Asserted.lua",
            "type API = {small: number}\nreturn require(script.Parent.Lib) :: API",
        ),
        (
            "Outer.lua",
            "type API = {small: number}\nlocal M = require(script.Parent.Lib) :: API\nreturn M",
        ),
    ]);
    let root = dir.path();
    build(root);
    let packages = package_map(root);
    for name in [
        "Lib/Child",
        "Lib/Sub/Grandchild",
        "Cast/init",
        "Timed",
        "Grouped",
    ] {
        let text = package_stub(root, name);
        assert!(text.contains("export type Name = _M.Name"), "{name} {text}");
    }
    for name in ["Annotated", "Asserted", "Outer"] {
        assert_eq!(
            child(&packages, name)["filePaths"][0],
            format!("Packages/{name}.lua")
        );
        assert!(!package_stub(root, name).contains("export type Name"));
    }
}

pub(super) fn type_edge_cases() -> TempDir {
    package_project(&[
        (
            "_Index/Impl.lua",
            r#"export type Id = string
export type Key = boolean
export type Shadowed = number
export type Box<T = string> = {value: T}
export type Signal<A... = (number)> = (A...) -> ()
return {value = 1}"#,
        ),
        (
            "Typed.luau",
            r#"local M = require(script.Parent._Index.Impl)
type Recursive = Recursive
export type Id = M.Box<number>
export type Own = M.Key
export type Wrap = M.Box<Own>
export type Box<T> = M.Box<T>
export type Signal<A...> = M.Signal<A...>
export type Wrapped = M.Box<Recursive>
export type Shadowed = M.Box<Recursive>
export type Missing = M.DoesNotExist
export type ViaMissing = M.Box<Missing>
return M"#,
        ),
        ("_Index/Broken.luau", "export type Name = ."),
        ("_Index/Other.luau", "export type Name = number\nreturn {}"),
        (
            "Returned.luau",
            r#"local M = require(script.Parent._Index.Impl)
export type Box<T = M.Id, U = typeof(M)> = {first: T, second: U}
return M"#,
        ),
        (
            "Defaults.luau",
            r#"local Dep = require(script.Parent._Index.Other)
local Broken = require(script.Parent._Index.Broken)
local Typed = require(script.Parent.Typed)
export type Uses<A = Dep.Name, B = Dep.Missing, C = Broken.Name, D = Typed.Own, E = Typed.Missing, F = Typed.Wrapped> = {a: A, b: B, c: C, d: D, e: E, f: F}
return {}"#,
        ),
        ("data.json", "{}"),
        ("info.toml", "key = 1"),
        (
            "DataTypes.luau",
            r#"local Data = require(script.Parent.data)
local Info = require(script.Parent.info)
export type Record<A = typeof(Data), B = typeof(Info), C = number> = {a: A, b: B, c: C}
return {}"#,
        ),
        (
            "Generic.luau",
            r#"type Pair<T, T...> = (T, T...) -> ()
type Private<X> = {value: X}
type Poly<X> = <T>(X, T) -> T
type Apply<F, U> = <U>(u: U) -> F
type Tail<A...> = (string, -- a comma, in a comment
    A...) -> (boolean, --[[ another, comma ]] A...)
type Alone<A...> = (A...) -> (A...)
type Any = any
type Props<X> = {first:X, second: X, third:    X}
export type Args<A = Pair<string, (number, boolean)>, B = Private<(number)>> = {a: A, b: B}
export type Nested<T, U, A = Poly<T>, B = Apply<U, number>> = {a: A, b: B}
export type Scoped<A = <T>(Poly<T>) -> T> = A
export type NoCapture<A = Poly<number>> = A
export type Tails<A = Tail<()>, B = Alone<()>> = {a: A, b: B}
export type Suffixes<A = () -> (number) | string, B = () -> (number)?> = {a: A, b: B}
export type Fields<A = {first:any, second: any}, B = {v: Any}, C = Props<any>, D = Props<Any>> = {a: A, b: B, c: C, d: D}
export type function Duplicates(_, _, x, x, T1) return x end
export type function VarOnly(...) return types.number end
export type Unsafe<T = VarOnly<>> = T
export type function Fixed(first, ...) return first end
export type function Zero() return types.number end
return {}"#,
        ),
    ])
}

#[test]
fn typed_linkers_keep_specializations_and_omit_unresolvable_aliases() {
    let dir = type_edge_cases();
    let root = dir.path();
    build(root);
    let text = package_stub(root, "Typed");
    for expected in [
        "export type Id = _M.Box<number>",
        "export type Own = _M.Key",
        "export type Wrap = _M.Box<Own>",
        "export type Box<T = string> = _M.Box<T>",
        "export type Signal<A... = (number)> = _M.Signal<A...>",
    ] {
        assert!(text.contains(expected), "{expected} missing from {text}");
    }
    for absent in ["_M.Id", "_M.Own", "Wrapped", "Missing", "Shadowed"] {
        assert!(!text.contains(absent), "{absent} in {text}");
    }
}

#[test]
fn defaults_validate_each_dependency_and_separate_returned_values_from_type_bindings() {
    let dir = type_edge_cases();
    let root = dir.path();
    build(root);
    let returned = package_stub(root, "Returned");
    assert!(
        returned.contains("Box<T = _D1.Id, U = typeof(_M)>"),
        "{returned}"
    );
    let defaults = package_stub(root, "Defaults");
    assert!(
        defaults.contains(
            "Uses<A = _D1.Name, B = unknown, C = unknown, D = _D2.Own, E = unknown, F = unknown>"
        ),
        "{defaults}"
    );
    assert!(!defaults.contains("Broken"));
    let data = package_stub(root, "DataTypes");
    assert!(
        data.contains("Record<A = unknown, B = unknown, C = number>"),
        "{data}"
    );
    assert_eq!(data.matches("require(").count(), 1);
}

#[test]
fn private_aliases_expand_without_capturing_types_packs_or_comment_commas() {
    let dir = type_edge_cases();
    let root = dir.path();
    build(root);
    let text = package_stub(root, "Generic");
    for expected in [
        "Args<A = ((string, number, boolean) -> ()), B = {value: number}>",
        "Nested<T, U, A = unknown, B = unknown>",
        "Scoped<A = unknown>",
        "NoCapture<A = (<T>(number, T) -> T)>",
        "Tails<A = ((string) -> (boolean)), B = (() -> ())>",
        "Suffixes<A = () -> (number) | string, B = () -> (number)?>",
        "A = {first:(any), second: (any)}, B = {v: (any)}",
        "C = {first:(any), second: (any), third:    (any)}",
        "D = {first:(any), second: (any), third:    (any)}",
        "Duplicates<T2, T3, x, T4, T1> = _M.Duplicates<T2, T3, x, T4, T1>",
        "Unsafe<T = unknown> = _M.Unsafe<T>",
        "Fixed<first> = _M.Fixed<first>",
        "Zero = _M.Zero<>",
    ] {
        assert!(text.contains(expected), "{expected} missing from {text}");
    }
    assert!(!text.contains("VarOnly"), "{text}");
}

#[test]
fn large_package_batches_resolve_lazy_targets_and_emit_in_stable_order() {
    let dir = package_project(&[]);
    let root = dir.path();
    let count = constants::PACKAGE_PARALLEL_PARSE_THRESHOLD + 1;
    for i in 0..count {
        write_file(
            &root.join(format!("Packages/Link{i}.lua")),
            &format!("return require(script.Parent._Index.Impl{i})"),
        );
        write_file(
            &root.join(format!("Packages/_Index/Impl{i}.luau")),
            &format!("export type Id{i} = number\nreturn {{}}"),
        );
        write_file(
            &root.join(format!("Packages/_Index/Unused{i}.luau")),
            "return {}",
        );
    }
    let first = build(root);
    assert_eq!(first.emit_plan.files(), build(root).emit_plan.files());
    for i in 0..count {
        let text = package_stub(root, &format!("Link{i}"));
        assert!(
            text.contains(&format!("export type Id{i} = _M.Id{i}")),
            "{text}"
        );
    }
}
