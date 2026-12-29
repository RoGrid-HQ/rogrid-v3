use std::fs;
use std::path::PathBuf;

use crate::common::{TempDir, write_file};
use rogrid::compiler::diagnostics;
use rogrid::compiler::features::entrypoints;
use rogrid::compiler::features::net::constants::DIAG_NET_ENTRYPOINT_FORBIDDEN;
use rogrid::compiler::features::state::constants::DIAG_STATE_ENTRYPOINT_FORBIDDEN;
use rogrid::compiler::{CompileOptions, compile};
use serde_json::Value;

#[test]
fn entrypoints_wrap_with_preserved_line_numbers_and_boot_in_config_order() {
    let dir = TempDir::new("entrypoints-multiplace-order");
    write_file(
        &dir.path().join("rogrid.toml"),
        r#"
[project]
name = "boot-order"

[places.arena]
groups = ["zeta", "alpha"]

[places.lobby]
"#,
    );

    // Root server `main.luau`: starts with leading directives/comments, then a `require`
    // at col 0 on line 4 (verifies `apply_edits` puts `return function(): () ` BEFORE
    // rewritten `require(...)`), plus a helper function returning a value and a bare early `return`.
    write_file(
        &dir.path().join("src/shared/Log.luau"),
        r#"--!strict
local entries: { string } = {}
return {
	push = function(msg: string)
		table.insert(entries, msg)
	end,
}
"#,
    );
    write_file(
        &dir.path().join("src/server/main.luau"),
        r#"--!strict
-- Root server entrypoint

require("@shared/Log").push("root")

local function helper(n: number): number
	return n + 1
end

if helper(1) < 0 then
	return
end
"#,
    );

    // Group `alpha` and group `zeta` (listed as `["zeta", "alpha"]` in config).
    // `zeta` uses `main/init.luau` + `@self/Step` to verify folder entrypoints too.
    write_file(
        &dir.path().join("groups/zeta/server/main/Step.luau"),
        "--!strict\nreturn \"zeta\"\n",
    );
    write_file(
        &dir.path().join("groups/zeta/server/main/init.luau"),
        "--!strict\nlocal Log = require(\"@shared/Log\")\nlocal Step = require(\"@self/Step\")\nLog.push(Step)\n",
    );
    write_file(
        &dir.path().join("groups/alpha/server/main.luau"),
        "--!strict\n-- comment-only entrypoint\n",
    );
    write_file(
        &dir.path().join("places/arena/server/main.luau"),
        "--!strict\nlocal Log = require(\"@shared/Log\")\nLog.push(\"arena\")",
    );

    // Root preload helper (no root preload `main.luau`), plus `arena` preload `main.luau`.
    // `lobby` has NO preload entrypoint so it must NOT mount `ReplicatedFirst`.
    write_file(
        &dir.path().join("src/preload/Theme.luau"),
        "--!strict\nreturn { bg = Color3.new(0, 0, 0) }\n",
    );
    write_file(
        &dir.path().join("places/arena/preload/main.luau"),
        "--!strict\nlocal Theme = require(\"@preload/Theme\")\nlocal _ = Theme.bg\n",
    );
    write_file(
        &dir.path().join("places/lobby/server/Info.luau"),
        "--!strict\nreturn { name = \"lobby\" }\n",
    );

    let out = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();
    assert!(!out.diagnostics.has_errors(), "{:?}", out.diagnostics);

    // 1. Verify 1:1 line-number preservation & prefix ordering on root `server/main.luau`.
    let root_main = fs::read_to_string(
        dir.path()
            .join(".rogrid/places/arena/out/ServerScriptService/RoGrid/core/main.luau"),
    )
    .unwrap();
    let lines: Vec<&str> = root_main.lines().collect();
    assert_eq!(lines[0], "--!strict");
    assert_eq!(lines[1], "-- Root server entrypoint");
    assert_eq!(lines[2], "");
    assert!(
        lines[3].starts_with("return function(...: unknown): () require(game:GetService(\"ReplicatedStorage\").RoGrid.core.Log).push(\"root\")"),
        "expected thunk prefix before rewritten require on line 4:\n{root_main}"
    );
    assert_eq!(lines.last().copied(), Some("end end"));
    assert!(!rogrid_luau::parse(&root_main).has_errors());

    // Comment-only entrypoint wraps cleanly.
    let alpha_main = fs::read_to_string(
        dir.path()
            .join(".rogrid/places/arena/out/ServerScriptService/RoGrid/groups/alpha/main.luau"),
    )
    .unwrap();
    assert!(
        alpha_main.contains("return function(...: unknown): () end"),
        "{alpha_main}"
    );
    assert!(!rogrid_luau::parse(&alpha_main).has_errors());

    // No-trailing-newline entrypoint terminates cleanly before `end`.
    let arena_main = fs::read_to_string(
        dir.path()
            .join(".rogrid/places/arena/out/ServerScriptService/RoGrid/arena/main.luau"),
    )
    .unwrap();
    assert!(arena_main.ends_with(") end"), "{arena_main}");
    assert!(!rogrid_luau::parse(&arena_main).has_errors());

    // 2. Verify deterministic boot order: root -> zeta -> alpha -> arena (config order, NOT alpha first).
    let arena_boot = fs::read_to_string(
        dir.path()
            .join(".rogrid/places/arena/out/ServerScriptService/RoGrid/_Boot.server.luau"),
    )
    .unwrap();
    let idx_root = arena_boot
        .find("task.spawn(require(\"./core/main\"))")
        .unwrap();
    let idx_zeta = arena_boot
        .find("task.spawn(require(\"./groups/zeta/main\"))")
        .unwrap();
    let idx_alpha = arena_boot
        .find("task.spawn(require(\"./groups/alpha/main\"))")
        .unwrap();
    let idx_arena = arena_boot
        .find("task.spawn(require(\"./arena/main\"))")
        .unwrap();
    assert!(
        idx_root < idx_zeta && idx_zeta < idx_alpha && idx_alpha < idx_arena,
        "unexpected boot order:\n{arena_boot}"
    );

    // 3. Verify `arena` mounts `ReplicatedFirst` with WaitForChild barrier + `_Boot.client.luau`,
    //    while `lobby` (which only sees `src/preload/Theme.luau` with no entrypoint) does NOT.
    let arena_proj: Value = serde_json::from_str(
        &fs::read_to_string(dir.path().join(".rogrid/places/arena/default.project.json")).unwrap(),
    )
    .unwrap();
    assert!(arena_proj["tree"].get("ReplicatedFirst").is_some());

    let preload_boot = fs::read_to_string(
        dir.path()
            .join(".rogrid/places/arena/out/ReplicatedFirst/RoGrid/_Boot.client.luau"),
    )
    .unwrap();
    assert!(
        preload_boot.contains("WaitForChild(\"core\", _timeout)"),
        "{preload_boot}"
    );
    assert!(
        preload_boot.contains("WaitForChild(\"Theme\", _timeout)"),
        "{preload_boot}"
    );
    assert!(
        preload_boot.contains("WaitForChild(\"arena\", _timeout)"),
        "{preload_boot}"
    );
    assert!(
        preload_boot.contains("WaitForChild(\"main\", _timeout)"),
        "{preload_boot}"
    );
    assert!(
        preload_boot.contains("task.spawn(require(\"./arena/main\"))"),
        "{preload_boot}"
    );
    assert!(!rogrid_luau::parse(&preload_boot).has_errors());

    let lobby_proj: Value = serde_json::from_str(
        &fs::read_to_string(dir.path().join(".rogrid/places/lobby/default.project.json")).unwrap(),
    )
    .unwrap();
    assert!(
        lobby_proj["tree"].get("ReplicatedFirst").is_none(),
        "place without preload/main.luau must not mount ReplicatedFirst"
    );
    assert!(
        !dir.path()
            .join(".rogrid/places/lobby/out/ReplicatedFirst")
            .exists()
    );
}

#[test]
fn rejects_forbidden_script_suffixes_extensions_init_case_and_entrypoint_misuse() {
    let dir = TempDir::new("entrypoints-diagnostics");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname = \"diag-check\"\n",
    );

    // Forbidden script suffixes & `.lua`
    write_file(
        &dir.path().join("src/server/Door.server.luau"),
        "print(1)\n",
    );
    write_file(
        &dir.path().join("src/client/init.client.luau"),
        "print(1)\n",
    );
    write_file(
        &dir.path().join("src/shared/Tool.plugin.luau"),
        "print(1)\n",
    );
    write_file(&dir.path().join("src/server/Legacy.lua"), "return {}\n");

    // Realm-root `init.luau`, wrong-case `Main.luau`, `shared/main.luau`
    write_file(&dir.path().join("src/server/init.luau"), "return {}\n");
    write_file(&dir.path().join("src/client/Main.luau"), "print(1)\n");
    write_file(&dir.path().join("src/shared/main.luau"), "print(1)\n");

    // Valid nested `combat/main.luau` is a normal module (must NOT trigger any error)
    write_file(
        &dir.path().join("src/server/combat/main.luau"),
        "--!strict\nreturn { ok = true }\n",
    );

    // Entrypoint with illegal return value, export, Net.remote, and State.global
    write_file(
        &dir.path().join("src/server/main.luau"),
        r#"--!strict
local Net = require("@rogrid/net")
local State = require("@rogrid/state")
local Combat = require("./combat/main")
local _ = Combat.ok

export type Bad = number
local _r = Net.remote(function(_p: Player) end)
local _s = State.global({ round = 1 })

if true then
	return 42
end
"#,
    );

    // Normal module illegally trying to require `main.luau`
    write_file(
        &dir.path().join("src/server/Caller.luau"),
        "--!strict\nlocal _ = require(\"./main\")\nreturn {}\n",
    );

    let out = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: None,
        ..Default::default()
    })
    .unwrap();
    assert!(out.diagnostics.has_errors());

    let codes: Vec<&str> = out
        .diagnostics
        .items()
        .iter()
        .map(|d| d.code.as_str())
        .collect();
    let has_code_for = |code: &str, file: &str| {
        out.diagnostics
            .items()
            .iter()
            .any(|d| d.code == code && d.file.as_deref() == Some(PathBuf::from(file).as_path()))
    };

    assert!(
        has_code_for(
            diagnostics::DIAG_LAYOUT_FORBIDDEN_SCRIPT_SUFFIX,
            "src/server/Door.server.luau"
        ),
        "{codes:?}"
    );
    assert!(
        has_code_for(
            diagnostics::DIAG_LAYOUT_FORBIDDEN_SCRIPT_SUFFIX,
            "src/client/init.client.luau"
        ),
        "{codes:?}"
    );
    assert!(
        has_code_for(
            diagnostics::DIAG_LAYOUT_FORBIDDEN_SCRIPT_SUFFIX,
            "src/shared/Tool.plugin.luau"
        ),
        "{codes:?}"
    );
    assert!(
        has_code_for(
            diagnostics::DIAG_LAYOUT_LUA_EXTENSION,
            "src/server/Legacy.lua"
        ),
        "{codes:?}"
    );
    assert!(
        has_code_for(
            diagnostics::DIAG_LAYOUT_ROOT_INIT_FORBIDDEN,
            "src/server/init.luau"
        ),
        "{codes:?}"
    );
    assert!(
        has_code_for(
            diagnostics::DIAG_LAYOUT_ENTRYPOINT_CASE,
            "src/client/Main.luau"
        ),
        "{codes:?}"
    );
    assert!(
        has_code_for(
            diagnostics::DIAG_LAYOUT_SHARED_ENTRYPOINT,
            "src/shared/main.luau"
        ),
        "{codes:?}"
    );
    assert!(
        has_code_for(
            entrypoints::DIAG_ENTRYPOINT_EXPORT_FORBIDDEN,
            "src/server/main.luau"
        ),
        "{codes:?}"
    );
    assert!(
        has_code_for(
            entrypoints::DIAG_ENTRYPOINT_RETURN_VALUE,
            "src/server/main.luau"
        ),
        "{codes:?}"
    );
    assert!(
        has_code_for(DIAG_NET_ENTRYPOINT_FORBIDDEN, "src/server/main.luau"),
        "{codes:?}"
    );
    assert!(
        has_code_for(DIAG_STATE_ENTRYPOINT_FORBIDDEN, "src/server/main.luau"),
        "{codes:?}"
    );
    assert!(
        has_code_for(
            diagnostics::DIAG_IMPORT_ENTRYPOINT,
            "src/server/Caller.luau"
        ),
        "{codes:?}"
    );

    // Nested `combat/main.luau` must produce zero diagnostics.
    assert!(
        !out.diagnostics
            .items()
            .iter()
            .any(|d| d.file.as_deref()
                == Some(PathBuf::from("src/server/combat/main.luau").as_path())),
        "{:?}",
        out.diagnostics
    );
}

#[test]
fn dotted_filenames_preserve_full_stems_and_generated_folder_collisions_are_caught() {
    // 1. Dotted filenames (`Shop.v2.luau` + `Shop.v3.luau` + `Shop.spec.luau`) never overwrite each other.
    let dotted = TempDir::new("dotted-filenames");
    write_file(
        &dotted.path().join("rogrid.toml"),
        "[project]\nname = \"dotted-demo\"\n",
    );
    write_file(
        &dotted.path().join("src/server/Shop.v2.luau"),
        r#"--!strict
local Net = require("@rogrid/net")
local State = require("@rogrid/state")
return {
	buy = Net.remote(function(_p: Player, id: string): boolean
		return id ~= ""
	end),
	stock = State.global({ items = 2 }),
}
"#,
    );
    write_file(
        &dotted.path().join("src/server/Shop.v3.luau"),
        r#"--!strict
local Net = require("@rogrid/net")
local State = require("@rogrid/state")
return {
	buy = Net.remote(function(_p: Player, id: string): number
		return #id
	end),
	stock = State.global({ items = 3 }),
}
"#,
    );
    write_file(
        &dotted.path().join("src/shared/Shop.spec.luau"),
        "--!strict\nreturn { ok = true }\n",
    );
    write_file(
        &dotted.path().join("src/client/main.luau"),
        r#"--!strict
local V2 = require("@net/server/Shop.v2")
local V3 = require("@net/server/Shop.v3")
local S2 = require("@state/server/Shop.v2")
local S3 = require("@state/server/Shop.v3")
local Spec = require("@shared/Shop.spec")
if Spec.ok and S2.stock and S3.stock then
	local _a: boolean = V2.buy("sword")
	local _b: number = V3.buy("shield")
end
"#,
    );

    let out = compile(&CompileOptions {
        root_dir: dotted.path().to_path_buf(),
        out_dir: Some(dotted.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();
    assert!(!out.diagnostics.has_errors(), "{:?}", out.diagnostics);

    // Distinct proxies and stubs exist for both `Shop.v2` and `Shop.v3`.
    assert!(
        dotted
            .path()
            .join(".rogrid/out/ReplicatedStorage/RoGrid/_Net/server/Shop.v2.luau")
            .is_file()
    );
    assert!(
        dotted
            .path()
            .join(".rogrid/out/ReplicatedStorage/RoGrid/_Net/server/Shop.v3.luau")
            .is_file()
    );
    assert!(
        dotted
            .path()
            .join(".rogrid/out/ReplicatedStorage/RoGrid/_State/server/Shop.v2.luau")
            .is_file()
    );
    assert!(
        dotted
            .path()
            .join(".rogrid/out/ReplicatedStorage/RoGrid/_State/server/Shop.v3.luau")
            .is_file()
    );
    assert!(
        dotted
            .path()
            .join(".rogrid/stubs/net/server/Shop.v2.luau")
            .is_file()
    );
    assert!(
        dotted
            .path()
            .join(".rogrid/stubs/net/server/Shop.v3.luau")
            .is_file()
    );

    let client_main = fs::read_to_string(
        dotted
            .path()
            .join(".rogrid/out/StarterPlayer/StarterPlayerScripts/RoGrid/main.luau"),
    )
    .unwrap();
    assert!(client_main.contains("[\"Shop.v2\"]"), "{client_main}");
    assert!(client_main.contains("[\"Shop.v3\"]"), "{client_main}");
    assert!(!rogrid_luau::parse(&client_main).has_errors());

    // 2. User modules colliding with RoGrid-generated `_Net/` or `_State/` folders fail cleanly.
    let gen_col = TempDir::new("generated-folder-collision");
    write_file(
        &gen_col.path().join("rogrid.toml"),
        "[project]\nname = \"gen-col\"\n",
    );
    write_file(
        &gen_col.path().join("src/server/Shop.luau"),
        r#"--!strict
local Net = require("@rogrid/net")
local State = require("@rogrid/state")
return {
	buy = Net.remote(function(_p: Player) end),
	match = State.global({ round = 1 }),
}
"#,
    );
    write_file(&gen_col.path().join("src/shared/_Net.luau"), "return {}\n");
    write_file(
        &gen_col.path().join("src/shared/_State.luau"),
        "return {}\n",
    );

    let col_out = compile(&CompileOptions {
        root_dir: gen_col.path().to_path_buf(),
        out_dir: Some(gen_col.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();
    assert!(col_out.diagnostics.has_errors());
    let collision_count = col_out
        .diagnostics
        .items()
        .iter()
        .filter(|d| d.code == diagnostics::DIAG_LAYOUT_OUTPUT_COLLISION)
        .count();
    assert_eq!(collision_count, 2, "{:?}", col_out.diagnostics);
}
