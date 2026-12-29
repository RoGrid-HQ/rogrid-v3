use std::collections::HashMap;
use std::fs;

use crate::common::{TempDir, write_file};
use rogrid::compiler::diagnostics;
use rogrid::compiler::features::net::constants;
use rogrid::compiler::features::state::constants::DIAG_STATE_UNSUPPORTED_TYPE;
use rogrid::compiler::{CompileOptions, compile};
use serde_json::Value;

#[test]
fn compiles_c2s_and_s2c_remotes_with_valid_strict_luau_output() {
    let dir = TempDir::new("c2s-s2c");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname = \"net-demo\"\n",
    );

    write_file(
        &dir.path().join("src/shared/ShopTypes.luau"),
        r#"--!strict
export type Purchase = {
    itemId: string,
    qty: number,
    tags: { string }?,
}
"#,
    );

    // Server exports remotes alongside a plain helper `getPrice`.
    write_file(
        &dir.path().join("src/server/Shop.luau"),
        r#"--!strict
local rg = require("@rogrid/net")
local ShopTypes = require("@shared/ShopTypes")
local Notifications = require("@net/client/Notifications")

local buy = rg.remote(function(player: Player, req: ShopTypes.Purchase): boolean
    Notifications.toast.fire(player, "Bought", req.itemId)
    Notifications.toast.fireAll("Sale", "Someone bought an item")
    Notifications.toast.fireExcept(player, "Other", req.itemId)
    return req.qty > 0
end)

local equip = rg.remote(function(player: Player, itemId: string)
    local _ = player
    local _ = itemId
end)

local aim = rg.remote({ unreliable = true }, function(player: Player, dir: Vector3)
    local _ = player
    local _ = dir
end)

local function getPrice(itemId: string): number
    local _ = itemId
    return 100
end

return {
    buy = buy,
    equip = equip,
    aim = aim,
    getPrice = getPrice,
}
"#,
    );

    // Client uses classic `return { ... }` style to confirm both styles work.
    write_file(
        &dir.path().join("src/client/Notifications.luau"),
        r#"--!strict
local rg = require("@rogrid/net")

return {
    toast = rg.remote(function(title: string, body: string)
        print(title, body)
    end),
    hitMarker = rg.remote({ unreliable = true }, function(pos: Vector3, crit: boolean)
        print(pos, crit)
    end),
}
"#,
    );

    write_file(
        &dir.path().join("src/client/ShopUI.luau"),
        r#"--!strict
local Shop = require("@net/server/Shop")

local bought: boolean = Shop.buy({ itemId = "potion", qty = 1, tags = { "heal" } })
Shop.equip("sword")
Shop.aim(Vector3.new(0, 0, -1))
print(bought)
"#,
    );

    let output = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();

    assert!(!output.diagnostics.has_errors(), "{:?}", output.diagnostics);

    // Every emitted `.luau` file (stubs, runtime, proxies, boot, compiled sources) must parse cleanly!
    let mut luau_count = 0;
    for (path, content) in output.emit_plan.files() {
        if path.extension().and_then(|e| e.to_str()) == Some("luau") {
            luau_count += 1;
            let parsed = rogrid_luau::parse(content);
            assert!(
                !parsed.has_errors(),
                "generated file `{}` had Luau syntax errors: {:?}\n---\n{content}",
                path.display(),
                parsed.errors
            );
            assert!(
                !content.contains(":: any"),
                "generated file `{}` must not use `:: any`",
                path.display()
            );
        }
    }
    assert!(
        luau_count >= 10,
        "expected >= 10 generated .luau files, got {luau_count}"
    );

    // Check .luaurc includes `@rogrid` and `@net` aliases
    let luaurc: Value =
        serde_json::from_str(&fs::read_to_string(dir.path().join(".luaurc")).unwrap()).unwrap();
    assert_eq!(luaurc["aliases"]["rogrid"], "./.rogrid/stubs/rogrid");
    assert_eq!(luaurc["aliases"]["net"], "./.rogrid/stubs/net");

    // Check C->S editor stub strips `player: Player` and excludes private `getPrice`
    let shop_stub =
        fs::read_to_string(dir.path().join(".rogrid/stubs/net/server/Shop.luau")).unwrap();
    assert!(shop_stub.contains(
        "function Net.buy(req: { itemId: string, qty: number, tags: { string }? }): boolean"
    ));
    assert!(shop_stub.contains("function Net.equip(itemId: string): ()"));
    assert!(shop_stub.contains("function Net.aim(dir: Vector3): ()"));
    assert!(!shop_stub.contains("getPrice"));

    // Check S->C editor stub exposes `.fire`, `.fireAll`, `.fireExcept`
    let notif_stub = fs::read_to_string(
        dir.path()
            .join(".rogrid/stubs/net/client/Notifications.luau"),
    )
    .unwrap();
    assert!(
        notif_stub
            .contains("fire = function(target: PlayerTarget, title: string, body: string): ()")
    );
    assert!(notif_stub.contains("fireAll = function(title: string, body: string): ()"));
    assert!(notif_stub.contains(
        "fireExcept = function(excluded: PlayerTarget, title: string, body: string): ()"
    ));

    // Check server boot pre-creates all remotes before requiring user modules and
    // registers validators (including `do ... end` scoped fields & finite number checks).
    let server_boot = fs::read_to_string(
        dir.path()
            .join(".rogrid/out/ServerScriptService/RoGrid/_Boot.server.luau"),
    )
    .unwrap();
    let ensure_buy_pos = server_boot
        .find("Runtime.ensureRequest(\"@net/server/Shop:buy\")")
        .expect("ensureRequest for buy");
    let ensure_toast_pos = server_boot
        .find("Runtime.ensureEvent(\"@net/client/Notifications:toast\", false)")
        .expect("ensureEvent for toast");
    let first_user_req_pos = server_boot
        .find("local _m = require(")
        .expect("user module require");
    assert!(ensure_buy_pos < first_user_req_pos);
    assert!(ensure_toast_pos < first_user_req_pos);
    assert!(server_boot.contains("Runtime.registerServerRequest(\"@net/server/Shop:buy\""));
    assert!(server_boot.contains("local function _isFinite(n: number): boolean"));
    assert!(server_boot.contains("local _v: { [number]: (unknown) -> boolean } = {}"));
    assert!(server_boot.contains("if select(\"#\", ...) ~= 0 then return false end"));
    assert!(server_boot.contains("expected -= 1"));
    assert!(server_boot.contains("f = t[\"itemId\"]"));
    assert!(server_boot.contains("_isFinite(x.X) and _isFinite(x.Y) and _isFinite(x.Z)"));
    assert!(server_boot.contains("Runtime.registerServerEvent(\"@net/server/Shop:aim\", true"));

    // Check `_Runtime.luau` lazily resolves and caches remotes instead of stalling require().
    let runtime_src = fs::read_to_string(
        dir.path()
            .join(".rogrid/out/ReplicatedStorage/RoGrid/_Runtime.luau"),
    )
    .unwrap();
    assert!(runtime_src.contains("local cached: BaseRemoteEvent? = nil"));
    assert!(runtime_src.contains("local cached: RemoteEvent? = nil"));
    assert!(runtime_src.contains("ensureRequest = ensureRequest,"));

    // Check client boot registers S->C handlers
    let client_boot = fs::read_to_string(
        dir.path()
            .join(".rogrid/out/StarterPlayer/StarterPlayerScripts/RoGrid/_Boot.client.luau"),
    )
    .unwrap();
    assert!(
        client_boot
            .contains("Runtime.registerClientEvent(\"@net/client/Notifications:toast\", false")
    );
    assert!(
        client_boot
            .contains("Runtime.registerClientEvent(\"@net/client/Notifications:hitMarker\", true")
    );

    // Check compiled client rewrote `@net/server/Shop` cleanly
    let shop_ui_out = fs::read_to_string(
        dir.path()
            .join(".rogrid/out/StarterPlayer/StarterPlayerScripts/RoGrid/ShopUI.luau"),
    )
    .unwrap();
    assert!(shop_ui_out.contains(
        "local Shop = require(game:GetService(\"ReplicatedStorage\").RoGrid._Net.server.Shop)"
    ));
}

#[test]
fn multi_place_net_respects_place_and_realm_isolation() {
    let dir = TempDir::new("net-multiplace");
    write_file(
        &dir.path().join("rogrid.toml"),
        r#"
[project]
name = "multi-net"

[places.lobby]
[places.arena]
"#,
    );

    write_file(
        &dir.path().join("places/lobby/server/Queue.luau"),
        r#"--!strict
local rg = require("@rogrid/net")
local join = rg.remote(function(player: Player): boolean
    return player ~= nil
end)
return { join = join }
"#,
    );

    write_file(
        &dir.path().join("places/lobby/client/LobbyUI.luau"),
        r#"--!strict
local Queue = require("@net/lobby/server/Queue")
local _ = Queue.join()
"#,
    );

    write_file(
        &dir.path().join("places/arena/server/Match.luau"),
        "return {}\n",
    );

    let ok = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();
    assert!(!ok.diagnostics.has_errors(), "{:?}", ok.diagnostics);

    // Lobby gets Queue proxy; Arena does NOT!
    assert!(
        dir.path()
            .join(".rogrid/places/lobby/out/ReplicatedStorage/RoGrid/_Net/lobby/server/Queue.luau")
            .is_file()
    );
    assert!(
        !dir.path()
            .join(".rogrid/places/arena/out/ReplicatedStorage/RoGrid/_Net/lobby")
            .exists()
    );

    // Now have Arena client illegally import Lobby's remote -> cross-place error!
    write_file(
        &dir.path().join("places/arena/client/BadArena.luau"),
        "local _ = require(\"@net/lobby/server/Queue\")\n",
    );
    // And Lobby server illegally import its own client-facing `@net/lobby/server/Queue` -> cross-realm error!
    write_file(
        &dir.path().join("places/lobby/server/BadServer.luau"),
        "local _ = require(\"@net/lobby/server/Queue\")\n",
    );

    let err = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: None,
        ..Default::default()
    })
    .unwrap();
    assert!(err.diagnostics.has_errors());
    let codes: Vec<&str> = err
        .diagnostics
        .items()
        .iter()
        .map(|d| d.code.as_str())
        .collect();
    assert!(codes.contains(&diagnostics::DIAG_IMPORT_CROSS_PLACE));
    assert!(codes.contains(&diagnostics::DIAG_IMPORT_CROSS_REALM));
}

#[test]
fn reports_net_validation_errors() {
    let dir = TempDir::new("net-errors");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname = \"net-err\"\n",
    );

    write_file(
        &dir.path().join("src/server/Bad.luau"),
        r#"--!strict
local rg = require("@rogrid/net")

local noPlayer = rg.remote(function(itemId: string)
    local _ = itemId
end)

local missingType = rg.remote(function(player: Player, x)
    local _ = player
    local _ = x
end)

local badUnreliable = rg.remote({ unreliable = true }, function(player: Player): boolean
    local _ = player
    return true
end)

local badOption = rg.remote({ bogus = true }, function(player: Player)
    local _ = player
end)

local badCheckLiteral = rg.remote({ check = true }, function(player: Player)
    local _ = player
end)

return {
    noPlayer = noPlayer,
    missingType = missingType,
    badUnreliable = badUnreliable,
    badOption = badOption,
    badCheckLiteral = badCheckLiteral,
}
"#,
    );

    write_file(
        &dir.path().join("src/client/BadClient.luau"),
        r#"--!strict
local rg = require("@rogrid/net")

local function always(_: Player): boolean
    return true
end

local forbiddenReturn = rg.remote(function(msg: string): boolean
    local _ = msg
    return true
end)

local forbiddenCheck = rg.remote({ check = always }, function(msg: string)
    local _ = msg
end)

return {
    forbiddenReturn = forbiddenReturn,
    forbiddenCheck = forbiddenCheck,
}
"#,
    );

    write_file(
        &dir.path().join("src/shared/BadShared.luau"),
        r#"--!strict
local rg = require("@rogrid/net")

local wrongRealm = rg.remote(function(x: number)
    local _ = x
end)

return { wrongRealm = wrongRealm }
"#,
    );

    let output = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: None,
        ..Default::default()
    })
    .unwrap();

    assert!(output.diagnostics.has_errors());
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for d in output.diagnostics.items() {
        *counts.entry(d.code.as_str()).or_insert(0) += 1;
    }

    assert_eq!(
        counts.get(constants::DIAG_NET_MISSING_PLAYER_PARAM),
        Some(&1)
    );
    assert_eq!(counts.get(constants::DIAG_NET_MISSING_TYPE), Some(&1));
    assert_eq!(counts.get(constants::DIAG_NET_UNRELIABLE_REQUEST), Some(&1));
    assert_eq!(counts.get(constants::DIAG_NET_INVALID_OPTION), Some(&2));
    assert_eq!(
        counts.get(constants::DIAG_NET_CLIENT_REQUEST_FORBIDDEN),
        Some(&1)
    );
    assert_eq!(
        counts.get(constants::DIAG_NET_CLIENT_CHECK_FORBIDDEN),
        Some(&1)
    );
    assert_eq!(counts.get(constants::DIAG_NET_INVALID_REALM), Some(&1));
}

#[test]
fn compiles_server_remotes_with_single_and_list_checks() {
    let dir = TempDir::new("net-checks");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname = \"net-checks\"\n",
    );

    write_file(
        &dir.path().join("src/server/Admin.luau"),
        r#"--!strict
local rg = require("@rogrid/net")

local function isAdmin(player: Player): boolean
    return player.UserId == 1
end

local function cooldown(seconds: number)
    local _ = seconds
    return function(player: Player): boolean
        local _ = player
        return true
    end
end

local function validAmount(_player: Player, amount: number): boolean
    return amount > 0
end

local kick = rg.remote({ check = isAdmin }, function(player: Player, target: Player)
    local _ = player
    local _ = target
end)

local grant = rg.remote(
    { check = { isAdmin, cooldown(0.5), validAmount } },
    function(player: Player, amount: number): boolean
        local _ = player
        return amount > 0
    end
)

local ping = rg.remote(
    { unreliable = true, check = cooldown(0.1) },
    function(player: Player, seq: number)
        local _ = player
        local _ = seq
    end
)

return {
    kick = kick,
    grant = grant,
    ping = ping,
}
"#,
    );

    let output = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();
    assert!(
        !output.diagnostics.has_errors(),
        "unexpected errors: {:?}",
        output.diagnostics.items()
    );

    let stub = fs::read_to_string(dir.path().join(".rogrid/stubs/rogrid/net.luau")).unwrap();
    assert!(stub.contains("export type Check<A...> = ((Player) -> boolean) | ((A...) -> boolean)"));
    assert!(stub.contains("check: (Check<A...> | { read [number]: Check<A...> })?"));
    assert!(!stub.contains(":: any"));
    let parsed_stub = rogrid_luau::parse(&stub);
    assert!(
        !parsed_stub.has_errors(),
        "stub parse errors: {:?}",
        parsed_stub.errors
    );

    let runtime = fs::read_to_string(
        dir.path()
            .join(".rogrid/out/ReplicatedStorage/RoGrid/_Runtime.luau"),
    )
    .unwrap();
    assert!(runtime.contains("runChecks(checks, player, ...)"));
    assert!(runtime.contains("RoGrid: check failed for "));
    assert!(!runtime.contains(":: any"));
    let parsed_runtime = rogrid_luau::parse(&runtime);
    assert!(
        !parsed_runtime.has_errors(),
        "runtime parse errors: {:?}",
        parsed_runtime.errors
    );
}

#[test]
fn covers_net_audit_edge_cases_and_invariants() {
    // 1. Importing `@rogrid/net` without declaring remotes still emits `_Runtime.luau` and mounts ReplicatedStorage.
    let rogrid_only = TempDir::new("rogrid-only");
    write_file(
        &rogrid_only.path().join("rogrid.toml"),
        "[project]\nname = \"rogrid-only\"\n",
    );
    write_file(
        &rogrid_only.path().join("src/server/OnlyImport.luau"),
        "--!strict\nlocal Net = require(\"@rogrid/net\")\nexport type MyCheck = Net.Check<(Player)>\nreturn {}\n",
    );
    let out = compile(&CompileOptions {
        root_dir: rogrid_only.path().to_path_buf(),
        out_dir: Some(rogrid_only.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();
    assert!(!out.diagnostics.has_errors(), "{:?}", out.diagnostics);
    assert!(
        rogrid_only
            .path()
            .join(".rogrid/out/ReplicatedStorage/RoGrid/_Runtime.luau")
            .exists()
    );
    let proj_json: Value = serde_json::from_str(
        &fs::read_to_string(rogrid_only.path().join(".rogrid/default.project.json")).unwrap(),
    )
    .unwrap();
    assert!(proj_json["tree"].get("ReplicatedStorage").is_some());

    // 2. Parent + child net modules emit `init.luau` cleanly without sibling collisions;
    //    dense array validator uses `_max` and rejects `math.huge`; boot uses `do local _m = ... end`.
    let nested = TempDir::new("net-nested");
    write_file(
        &nested.path().join("rogrid.toml"),
        "[project]\nname = \"nested\"\n[places.lobby]\n[places.arena]\n",
    );
    write_file(
        &nested.path().join("places/lobby/server/shop/init.luau"),
        r#"--!strict
local rg = require("@rogrid/net")
local list = rg.remote(function(player: Player, tags: { string }): boolean
    local _ = player
    return #tags >= 0
end)
return { list = list }
"#,
    );
    write_file(
        &nested.path().join("places/lobby/server/shop/Items.luau"),
        r#"--!strict
local rg = require("@rogrid/net")
local inspect = rg.remote(function(player: Player, id: string)
    local _ = player
    local _ = id
end)
return { inspect = inspect }
"#,
    );
    write_file(
        &nested.path().join("places/arena/shared/Pure.luau"),
        "--!strict\nreturn { x = 1 }\n",
    );

    let nested_out = compile(&CompileOptions {
        root_dir: nested.path().to_path_buf(),
        out_dir: Some(nested.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();
    assert!(
        !nested_out.diagnostics.has_errors(),
        "{:?}",
        nested_out.diagnostics
    );

    // Lobby gets parent `shop/init.luau` + child `shop/Items.luau`, NO `_Boot.client.luau` (0 S->C remotes).
    assert!(
        nested
            .path()
            .join(
                ".rogrid/places/lobby/out/ReplicatedStorage/RoGrid/_Net/lobby/server/shop/init.luau"
            )
            .exists()
    );
    assert!(
        nested
            .path()
            .join(".rogrid/places/lobby/out/ReplicatedStorage/RoGrid/_Net/lobby/server/shop/Items.luau")
            .exists()
    );
    assert!(
        !nested
            .path()
            .join(".rogrid/places/lobby/out/StarterPlayer/StarterPlayerScripts/RoGrid/_Boot.client.luau")
            .exists()
    );

    // Arena has NO remotes and NO `@rogrid` imports -> gets NO `_Runtime.luau` or `_Boot.*.luau`.
    assert!(
        !nested
            .path()
            .join(".rogrid/places/arena/out/ReplicatedStorage/RoGrid/_Runtime.luau")
            .exists()
    );
    assert!(
        !nested
            .path()
            .join(".rogrid/places/arena/out/ServerScriptService/RoGrid/_Boot.server.luau")
            .exists()
    );

    // Verify dense array validator (`maxIdx` + `_isFinite`) and `task.spawn` module isolation in server boot.
    let server_boot = fs::read_to_string(
        nested
            .path()
            .join(".rogrid/places/lobby/out/ServerScriptService/RoGrid/_Boot.server.luau"),
    )
    .unwrap();
    assert!(server_boot.contains("task.spawn(function()\n\t\tlocal _m = require("));
    assert!(server_boot.contains("local maxIdx = 0"));
    assert!(server_boot.contains("not _isFinite(k :: number)"));
    assert!(server_boot.contains("return count == maxIdx"));

    // 3. Edge-case diagnostics: duplicate endpoint, positional option, variadic return,
    //    conflicting record intersection, and `{ check = nil }` allowed on client.
    let errs = TempDir::new("net-edge-errs");
    write_file(
        &errs.path().join("rogrid.toml"),
        "[project]\nname = \"edge-errs\"\n",
    );
    write_file(
        &errs.path().join("src/server/Edge.luau"),
        r#"--!strict
local rg = require("@rogrid/net")

type Conflict = { x: string } & { x: number }

local M = {}
M.dup = rg.remote(function(player: Player) local _ = player end)
M.dup = rg.remote(function(player: Player) local _ = player end)
M.positional = rg.remote({ true }, function(player: Player) local _ = player end)
M.varRet = rg.remote(function(player: Player): ...number local _ = player return 1 end)
M.badInter = rg.remote(function(player: Player, c: Conflict) local _ = player local _ = c end)
return M
"#,
    );
    write_file(
        &errs.path().join("src/client/NilCheck.luau"),
        r#"--!strict
local rg = require("@rogrid/net")
local okNilCheck = rg.remote({ check = nil }, function(msg: string) local _ = msg end)
return { okNilCheck = okNilCheck }
"#,
    );

    let err_out = compile(&CompileOptions {
        root_dir: errs.path().to_path_buf(),
        out_dir: None,
        ..Default::default()
    })
    .unwrap();
    assert!(err_out.diagnostics.has_errors());
    let codes: Vec<&str> = err_out
        .diagnostics
        .items()
        .iter()
        .map(|d| d.code.as_str())
        .collect();
    assert!(codes.contains(&constants::DIAG_NET_DUPLICATE_ENDPOINT));
    assert!(codes.contains(&constants::DIAG_NET_INVALID_OPTION));
    assert!(
        codes
            .iter()
            .filter(|&&c| c == constants::DIAG_NET_UNSUPPORTED_TYPE)
            .count()
            >= 2
    );
    assert!(!codes.contains(&constants::DIAG_NET_CLIENT_CHECK_FORBIDDEN));

    // 4. Exact binding tracking: shadowed `local rg = ...` is ignored, while inline
    //    `require("@rogrid/net").remote(...)` is extracted cleanly.
    let shadow = TempDir::new("net-shadow-and-inline");
    write_file(
        &shadow.path().join("rogrid.toml"),
        "[project]\nname = \"shadow-net\"\n",
    );
    write_file(
        &shadow.path().join("src/server/Ping.luau"),
        r#"--!strict
local rg = require("@rogrid/net")
local _ = rg

local rg = {
    remote = function(fn: () -> ())
        return fn
    end,
}

local fake = rg.remote(function() end)
local realPing = require("@rogrid/net").remote(function(player: Player, seq: number): number
    local _ = player
    return seq
end)

return {
    fake = fake,
    realPing = realPing,
}
"#,
    );

    let shadow_out = compile(&CompileOptions {
        root_dir: shadow.path().to_path_buf(),
        out_dir: Some(shadow.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();
    assert!(
        !shadow_out.diagnostics.has_errors(),
        "{:?}",
        shadow_out.diagnostics
    );

    let ping_stub =
        fs::read_to_string(shadow.path().join(".rogrid/stubs/net/server/Ping.luau")).unwrap();
    assert!(ping_stub.contains("function Net.realPing(seq: number): number"));
    assert!(!ping_stub.contains("fake"));
}

#[test]
fn resolves_roblox_instance_subclasses_wire_datatypes_and_enums() {
    let ok_dir = TempDir::new("net-roblox-api-ok");
    write_file(
        &ok_dir.path().join("rogrid.toml"),
        "[project]\nname = \"roblox-api-ok\"\n",
    );
    write_file(
        &ok_dir.path().join("src/server/Combat.luau"),
        r#"--!strict
local Net = require("@rogrid/net")

local hit = Net.remote(function(
    player: Player,
    part: BasePart,
    target: Model?,
    color: BrickColor,
    ray: Ray,
    key: Enum.KeyCode
): Enum.Material
    local _ = player
    local _ = part
    local _ = target
    local _ = color
    local _ = ray
    local _ = key
    return Enum.Material.Plastic
end)

return { hit = hit }
"#,
    );

    let out = compile(&CompileOptions {
        root_dir: ok_dir.path().to_path_buf(),
        out_dir: Some(ok_dir.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();
    assert!(!out.diagnostics.has_errors(), "{:?}", out.diagnostics);

    let stub =
        fs::read_to_string(ok_dir.path().join(".rogrid/stubs/net/server/Combat.luau")).unwrap();
    assert!(stub.contains(
        "function Net.hit(part: BasePart, target: Model?, color: BrickColor, ray: Ray, key: Enum.KeyCode): Enum.Material"
    ));

    let server_boot = fs::read_to_string(
        ok_dir
            .path()
            .join(".rogrid/out/ServerScriptService/RoGrid/_Boot.server.luau"),
    )
    .unwrap();
    assert!(server_boot.contains(":IsA(\"BasePart\")"));
    assert!(server_boot.contains(":IsA(\"Model\")"));
    assert!(server_boot.contains("typeof(a2) == \"BrickColor\""));
    assert!(server_boot.contains("x.Origin.X"));
    assert!(server_boot.contains(".EnumType == Enum.KeyCode"));

    for (path, content) in out.emit_plan.files() {
        if path.extension().and_then(|e| e.to_str()) == Some("luau") {
            let parsed = rogrid_luau::parse(content);
            assert!(
                !parsed.has_errors(),
                "generated `{}` failed to parse: {:?}",
                path.display(),
                parsed.errors
            );
        }
    }

    // Invalid class typo, invalid enum name, and non-wire engine types must be rejected.
    let bad_dir = TempDir::new("net-roblox-api-bad");
    write_file(
        &bad_dir.path().join("rogrid.toml"),
        "[project]\nname = \"roblox-api-bad\"\n",
    );
    write_file(
        &bad_dir.path().join("src/server/Bad.luau"),
        r#"--!strict
local Net = require("@rogrid/net")

local typoClass = Net.remote(function(player: Player, p: BasePrat)
    local _ = player
    local _ = p
end)

local typoEnum = Net.remote(function(player: Player, e: Enum.NotARealEnum)
    local _ = player
    local _ = e
end)

local nonWire = Net.remote(function(player: Player, sig: RBXScriptSignal)
    local _ = player
    local _ = sig
end)

return {
    typoClass = typoClass,
    typoEnum = typoEnum,
    nonWire = nonWire,
}
"#,
    );

    let bad_out = compile(&CompileOptions {
        root_dir: bad_dir.path().to_path_buf(),
        out_dir: None,
        ..Default::default()
    })
    .unwrap();
    assert!(bad_out.diagnostics.has_errors());
    assert_eq!(bad_out.diagnostics.len(), 3, "{:?}", bad_out.diagnostics);
    assert!(
        bad_out
            .diagnostics
            .items()
            .iter()
            .all(|d| d.code == constants::DIAG_NET_UNSUPPORTED_TYPE)
    );
}

#[test]
fn supports_local_remote_bindings_and_rejects_unexported_or_nested_remotes() {
    // Valid local variable binding patterns: `return { buy = buy }`, `M.sell = sell`,
    // and `local M = { ping = ping }; return M`.
    let ok_dir = TempDir::new("net-local-binding-ok");
    write_file(
        &ok_dir.path().join("rogrid.toml"),
        "[project]\nname = \"local-remotes\"\n",
    );
    write_file(
        &ok_dir.path().join("src/server/Shop.luau"),
        r#"--!strict
local Net = require("@rogrid/net")

local buy = Net.remote(function(player: Player, item: string): boolean
    local _ = player
    local _ = item
    return true
end)

return {
    buy = buy,
}
"#,
    );
    write_file(
        &ok_dir.path().join("src/server/Trade.luau"),
        r#"--!strict
local Net = require("@rogrid/net")

local sell = Net.remote(function(player: Player, count: number)
    local _ = player
    local _ = count
end)

local Trade = {}
Trade.sell = sell
return Trade
"#,
    );
    write_file(
        &ok_dir.path().join("src/client/Hud.luau"),
        r#"--!strict
local Net = require("@rogrid/net")
local Shop = require("@net/server/Shop")
local Trade = require("@net/server/Trade")

local notify = Net.remote(function(msg: string)
    local _ = msg
    local _ok = Shop.buy("sword")
    Trade.sell(1)
end)

local Hud = {
    notify = notify,
}
return Hud
"#,
    );

    let ok_out = compile(&CompileOptions {
        root_dir: ok_dir.path().to_path_buf(),
        out_dir: Some(ok_dir.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();
    assert!(!ok_out.diagnostics.has_errors(), "{:?}", ok_out.diagnostics);

    let shop_stub =
        fs::read_to_string(ok_dir.path().join(".rogrid/stubs/net/server/Shop.luau")).unwrap();
    assert!(shop_stub.contains("function Net.buy(item: string): boolean"));

    let trade_stub =
        fs::read_to_string(ok_dir.path().join(".rogrid/stubs/net/server/Trade.luau")).unwrap();
    assert!(trade_stub.contains("function Net.sell(count: number): ()"));

    let hud_stub =
        fs::read_to_string(ok_dir.path().join(".rogrid/stubs/net/client/Hud.luau")).unwrap();
    assert!(hud_stub.contains("Net.notify = {"));

    let server_boot = fs::read_to_string(
        ok_dir
            .path()
            .join(".rogrid/out/ServerScriptService/RoGrid/_Boot.server.luau"),
    )
    .unwrap();
    assert!(server_boot.contains("@net/server/Shop:buy"));
    assert!(server_boot.contains("@net/server/Trade:sell"));

    // Invalid: unexported local, overwritten local, nested inside `if`, and unexported in `shared`.
    let bad_dir = TempDir::new("net-unexported-bad");
    write_file(
        &bad_dir.path().join("rogrid.toml"),
        "[project]\nname = \"unexported-remotes\"\n",
    );
    write_file(
        &bad_dir.path().join("src/server/Bad.luau"),
        r#"--!strict
local Net = require("@rogrid/net")

local forgotten = Net.remote(function(player: Player)
    local _ = player
end)
local _ = forgotten

local overwritten = Net.remote(function(player: Player)
    local _ = player
end)
overwritten = function(player: Player)
    local _ = player
end

if true then
    local nested = Net.remote(function(player: Player)
        local _ = player
    end)
    local _ = nested
end

return {
    overwritten = overwritten,
}
"#,
    );
    write_file(
        &bad_dir.path().join("src/shared/BadShared.luau"),
        r#"--!strict
local Net = require("@rogrid/net")
local nope = Net.remote(function() end)
local _ = nope
return {}
"#,
    );

    let bad_out = compile(&CompileOptions {
        root_dir: bad_dir.path().to_path_buf(),
        out_dir: None,
        ..Default::default()
    })
    .unwrap();
    assert!(bad_out.diagnostics.has_errors());
    let unexported_count = bad_out
        .diagnostics
        .items()
        .iter()
        .filter(|d| d.code == constants::DIAG_NET_UNEXPORTED_REMOTE)
        .count();
    let invalid_realm_count = bad_out
        .diagnostics
        .items()
        .iter()
        .filter(|d| d.code == constants::DIAG_NET_INVALID_REALM)
        .count();
    assert_eq!(unexported_count, 3, "{:?}", bad_out.diagnostics);
    assert_eq!(invalid_realm_count, 1, "{:?}", bad_out.diagnostics);
}

#[test]
fn local_type_aliases_take_precedence_over_roblox_class_names_and_checks_pass_flag() {
    let dir = TempDir::new("net-type-shadow-and-check-flag");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname = \"shadow-type\"\n",
    );
    write_file(
        &dir.path().join("src/server/Tools.luau"),
        r#"--!strict
local Net = require("@rogrid/net")

type Tool = {
	id: string,
	tier: number,
}

local function isAllowed(_player: Player, _tool: Tool): boolean
	return true
end

local equip = Net.remote({ check = isAllowed }, function(player: Player, tool: Tool): string
	local _ = player
	return tool.id
end)

local unguarded = Net.remote(function(player: Player, tool: Tool)
	local _ = player
	local _ = tool
end)

return {
	equip = equip,
	unguarded = unguarded,
}
"#,
    );

    let out = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();
    assert!(!out.diagnostics.has_errors(), "{:?}", out.diagnostics);

    // Local `type Tool` resolves to record `{ id: string, tier: number }`, NOT Roblox `IsA("Tool")`.
    let stub = fs::read_to_string(dir.path().join(".rogrid/stubs/net/server/Tools.luau")).unwrap();
    assert!(stub.contains("tool: { id: string, tier: number }"));

    let server_boot = fs::read_to_string(
        dir.path()
            .join(".rogrid/out/ServerScriptService/RoGrid/_Boot.server.luau"),
    )
    .unwrap();
    assert!(!server_boot.contains(":IsA(\"Tool\")"));
    assert!(server_boot.contains("t[\"id\"]"));
    assert!(server_boot.contains("t[\"tier\"]"));
    // `equip` passes `minChecks = 1`, while `unguarded` passes `minChecks = 0`.
    assert!(server_boot.contains("Runtime.registerServerRequest(\"@net/server/Tools:equip\", 1,"));
    assert!(
        server_boot
            .contains("Runtime.registerServerEvent(\"@net/server/Tools:unguarded\", false, 0,")
    );
}

#[test]
fn supports_aliased_net_bindings_parenthesized_returns_and_rejects_bad_check_and_generics() {
    let dir = TempDir::new("net-aliases-and-checks");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname = \"alias-test\"\n",
    );
    write_file(
        &dir.path().join("src/server/Shop.luau"),
        r#"--!strict
local Net = require("@rogrid/net")
local N2 = Net
local remote = Net.remote

local M = {}
M.buy = remote(function(player: Player, qty: number): boolean
	local _ = player
	return qty > 0
end)
M.sell = N2.remote(function(player: Player, item: string)
	local _ = player
	local _ = item
end)

return (M)
"#,
    );

    let ok_out = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();
    assert!(!ok_out.diagnostics.has_errors(), "{:?}", ok_out.diagnostics);
    let stub = fs::read_to_string(dir.path().join(".rogrid/stubs/net/server/Shop.luau")).unwrap();
    assert!(
        stub.contains("function Net.buy(qty: number): boolean"),
        "{stub}"
    );
    assert!(
        stub.contains("function Net.sell(item: string): ()"),
        "{stub}"
    );

    // Non-callable arithmetic expression in `check` and unparameterized generic type alias are rejected.
    write_file(
        &dir.path().join("src/server/Bad.luau"),
        r#"--!strict
local Net = require("@rogrid/net")
type Box<T> = { value: T }

return {
	badCheck = Net.remote({ check = 1 + 2 }, function(player: Player)
		local _ = player
	end),
	badGeneric = Net.remote(function(player: Player, b: Box)
		local _ = player
		local _ = b
	end),
}
"#,
    );

    let bad_out = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: None,
        ..Default::default()
    })
    .unwrap();
    assert!(bad_out.diagnostics.has_errors());
    assert!(
        bad_out
            .diagnostics
            .items()
            .iter()
            .any(|d| d.code == constants::DIAG_NET_INVALID_OPTION),
        "{:?}",
        bad_out.diagnostics
    );
    assert!(
        bad_out
            .diagnostics
            .items()
            .iter()
            .any(|d| d.code == constants::DIAG_NET_UNSUPPORTED_TYPE
                && d.message.contains("generic type alias")),
        "{:?}",
        bad_out.diagnostics
    );
}

#[test]
fn enforces_wire_safe_map_keys_finite_datatypes_and_void_alias() {
    // 1. Valid wire-safe maps, finite sequence/physics datatypes, and `type Void = nil`.
    let ok_dir = TempDir::new("net-wire-safe-ok");
    write_file(
        &ok_dir.path().join("rogrid.toml"),
        "[project]\nname = \"wire-safe-ok\"\n",
    );
    write_file(
        &ok_dir.path().join("src/server/Vfx.luau"),
        r#"--!strict
local Net = require("@rogrid/net")
type Void = nil
type TeamKey = "red" | "blue"

return {
	apply = Net.remote(
		function(
			_p: Player,
			counts: { [string]: number },
			teamScores: { [TeamKey]: number },
			tags: { string },
			curve: NumberSequence,
			grad: ColorSequence,
			phys: PhysicalProperties
		): { [string]: boolean }
			local _ = counts
			local _ = teamScores
			local _ = tags
			local _ = curve
			local _ = grad
			local _ = phys
			return { ok = true }
		end
	),
	ping = Net.remote({ unreliable = true }, function(_p: Player): Void
		return nil
	end),
}
"#,
    );
    write_file(
        &ok_dir.path().join("src/client/Hud.luau"),
        r#"--!strict
local Net = require("@rogrid/net")
type Void = nil

return {
	toast = Net.remote(function(_msg: string): Void
		return nil
	end),
}
"#,
    );

    let ok_out = compile(&CompileOptions {
        root_dir: ok_dir.path().to_path_buf(),
        out_dir: Some(ok_dir.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();
    assert!(!ok_out.diagnostics.has_errors(), "{:?}", ok_out.diagnostics);

    let boot = fs::read_to_string(
        ok_dir
            .path()
            .join(".rogrid/out/ServerScriptService/RoGrid/_Boot.server.luau"),
    )
    .unwrap();
    assert!(boot.contains("typeof(v) ~= \"NumberSequence\""), "{boot}");
    assert!(boot.contains("kp.Envelope"), "{boot}");
    assert!(boot.contains("typeof(v) ~= \"ColorSequence\""), "{boot}");
    assert!(
        boot.contains("typeof(v) ~= \"PhysicalProperties\""),
        "{boot}"
    );
    assert!(boot.contains("x.ElasticityWeight"), "{boot}");
    assert!(!rogrid_luau::parse(&boot).has_errors());

    // 2. Non-string map keys on Net params, Net returns, and nested State values fail at compile time.
    let bad_dir = TempDir::new("net-wire-safe-bad");
    write_file(
        &bad_dir.path().join("rogrid.toml"),
        "[project]\nname = \"wire-safe-bad\"\n",
    );
    write_file(
        &bad_dir.path().join("src/server/Bad.luau"),
        r#"--!strict
local Net = require("@rogrid/net")
local State = require("@rogrid/state")

type BadPayload = {
	byPlayer: { [Player]: number },
}

return {
	playerKeys = Net.remote(function(_p: Player, scores: { [Player]: number })
		local _ = scores
	end),
	vectorKeys = Net.remote(function(_p: Player, flags: { [Vector3]: boolean })
		local _ = flags
	end),
	mixedKeys = Net.remote(function(_p: Player, mixed: { [string | number]: boolean })
		local _ = mixed
	end),
	badReturn = Net.remote(function(_p: Player): BadPayload
		return { byPlayer = {} }
	end),
	badState = State.global({ byPlayer = {} :: { [Player]: number } }),
}
"#,
    );

    let bad_out = compile(&CompileOptions {
        root_dir: bad_dir.path().to_path_buf(),
        out_dir: None,
        ..Default::default()
    })
    .unwrap();
    assert!(bad_out.diagnostics.has_errors());

    let net_errors = bad_out
        .diagnostics
        .items()
        .iter()
        .filter(|d| {
            d.code == constants::DIAG_NET_UNSUPPORTED_TYPE
                && d.message.contains("cannot be sent over Roblox remotes")
        })
        .count();
    let state_errors = bad_out
        .diagnostics
        .items()
        .iter()
        .filter(|d| {
            d.code == DIAG_STATE_UNSUPPORTED_TYPE
                && d.message.contains("cannot be sent over Roblox remotes")
        })
        .count();
    assert_eq!(net_errors, 4, "{:?}", bad_out.diagnostics);
    assert_eq!(state_errors, 1, "{:?}", bad_out.diagnostics);
}

#[test]
fn rejects_empty_check_table_and_disambiguates_s2c_target_and_excluded_params() {
    let bad = TempDir::new("net-empty-check");
    write_file(&bad.path().join("rogrid.toml"), "[project]\nname = \"x\"\n");
    write_file(
        &bad.path().join("src/server/Shop.luau"),
        r#"--!strict
local Net = require("@rogrid/net")
return {
	buy = Net.remote({ check = {} }, function(player: Player, id: string)
		local _ = player
		local _ = id
	end),
}
"#,
    );
    let out = compile(&CompileOptions {
        root_dir: bad.path().to_path_buf(),
        out_dir: None,
        ..Default::default()
    })
    .unwrap();
    assert!(
        out.diagnostics
            .items()
            .iter()
            .any(|d| d.code == constants::DIAG_NET_INVALID_OPTION),
        "expected empty `check = {{}}` to emit invalid option diagnostic, got: {:?}",
        out.diagnostics
    );

    let s2c = TempDir::new("net-s2c-param-clash");
    write_file(&s2c.path().join("rogrid.toml"), "[project]\nname = \"x\"\n");
    write_file(
        &s2c.path().join("src/client/Fx.luau"),
        r#"--!strict
local Net = require("@rogrid/net")
return {
	spawn = Net.remote(function(target: Vector3, excluded: string)
		local _ = target
		local _ = excluded
	end),
}
"#,
    );
    let out = compile(&CompileOptions {
        root_dir: s2c.path().to_path_buf(),
        out_dir: Some(s2c.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();
    assert!(!out.diagnostics.has_errors(), "{:?}", out.diagnostics);

    let stub = fs::read_to_string(s2c.path().join(".rogrid/stubs/net/client/Fx.luau")).unwrap();
    assert!(
        stub.contains("fire = function(_target: PlayerTarget, target: Vector3, excluded: string)")
    );
    assert!(stub.contains(
        "fireExcept = function(_excluded: PlayerTarget, target: Vector3, excluded: string)"
    ));
    assert!(!rogrid_luau::parse(&stub).has_errors(), "{stub}");

    let proxy = fs::read_to_string(
        s2c.path()
            .join(".rogrid/out/ReplicatedStorage/RoGrid/_Net/client/Fx.luau"),
    )
    .unwrap();
    assert!(!rogrid_luau::parse(&proxy).has_errors(), "{proxy}");
}

#[test]
fn resolves_shadowed_import_types_lexically_and_rejects_overwritten_or_conditional_exports() {
    let shadowed = TempDir::new("net-shadowed-imports");
    write_file(
        &shadowed.path().join("rogrid.toml"),
        "[project]\nname = \"shadow-test\"\n",
    );
    write_file(
        &shadowed.path().join("src/shared/First.luau"),
        "--!strict\nexport type Item = string\nreturn {}\n",
    );
    write_file(
        &shadowed.path().join("src/shared/Second.luau"),
        "--!strict\nexport type Item = number\nreturn {}\n",
    );
    write_file(
        &shadowed.path().join("src/server/Shop.luau"),
        r#"--!strict
local Net = require("@rogrid/net")
local T = require("@shared/First")
local buy = Net.remote(function(player: Player, item: T.Item): string
	local _ = player
	return item
end)
local T = require("@shared/Second")
local sell = Net.remote(function(player: Player, id: T.Item): number
	local _ = player
	return id
end)
return {
	buy = buy,
	sell = sell,
}
"#,
    );

    let out = compile(&CompileOptions {
        root_dir: shadowed.path().to_path_buf(),
        out_dir: Some(shadowed.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();
    assert!(!out.diagnostics.has_errors(), "{:?}", out.diagnostics);

    let stub =
        fs::read_to_string(shadowed.path().join(".rogrid/stubs/net/server/Shop.luau")).unwrap();
    assert!(
        stub.contains("function Net.buy(item: string): string"),
        "expected `buy` to resolve T.Item to string:\n{stub}"
    );
    assert!(
        stub.contains("function Net.sell(id: number): number"),
        "expected `sell` to resolve T.Item to number:\n{stub}"
    );

    let boot = fs::read_to_string(
        shadowed
            .path()
            .join(".rogrid/out/ServerScriptService/RoGrid/_Boot.server.luau"),
    )
    .unwrap();
    assert!(boot.contains("typeof(a0) == \"string\""), "{boot}");
    assert!(boot.contains("typeof(a0) == \"number\""), "{boot}");

    // Overwritten by `function M.buy() end`, aliased deletion `A.buy = nil`, and conditional
    // overwrite inside `if` must all fail cleanly instead of wiring stale validators.
    for (label, source) in [
        (
            "fn-overwrite",
            r#"--!strict
local Net = require("@rogrid/net")
local M = {}
M.buy = Net.remote(function(player: Player, x: string) local _ = player local _ = x end)
function M.buy() end
return M
"#,
        ),
        (
            "alias-delete",
            r#"--!strict
local Net = require("@rogrid/net")
local M = {}
M.buy = Net.remote(function(player: Player, x: string) local _ = player local _ = x end)
local A = M
A.buy = nil
return M
"#,
        ),
        (
            "cond-overwrite",
            r#"--!strict
local Net = require("@rogrid/net")
local M = {}
M.buy = Net.remote(function(player: Player, x: string) local _ = player local _ = x end)
if math.random() > 0.5 then
	M.buy = function() end
end
return M
"#,
        ),
        (
            "nested-local-reassign",
            r#"--!strict
local Net = require("@rogrid/net")
local buy = Net.remote(function(player: Player, x: string) local _ = player local _ = x end)
if math.random() > 0.5 then
	buy = function(_player: Player, _x: string) end
end
return { buy = buy }
"#,
        ),
        (
            "function-local-overwrite",
            r#"--!strict
local Net = require("@rogrid/net")
local buy = Net.remote(function(player: Player, x: string) local _ = player local _ = x end)
function buy(_player: Player, _x: string) end
return { buy = buy }
"#,
        ),
        (
            "dynamic-key-overwrite-top-level",
            r#"--!strict
local Net = require("@rogrid/net")
local M: { [string]: unknown } = {}
M.buy = Net.remote(function(player: Player, x: string) local _ = player local _ = x end)
local k = "buy"
M[k] = function() end
return M
"#,
        ),
        (
            "dynamic-key-overwrite-nested",
            r#"--!strict
local Net = require("@rogrid/net")
local M: { [string]: unknown } = {}
M.buy = Net.remote(function(player: Player, x: string) local _ = player local _ = x end)
local function swap(k: string)
	M[k] = function() end
end
swap("buy")
return M
"#,
        ),
    ] {
        let dir = TempDir::new(label);
        write_file(&dir.path().join("rogrid.toml"), "[project]\nname = \"x\"\n");
        write_file(&dir.path().join("src/server/Shop.luau"), source);
        let res = compile(&CompileOptions {
            root_dir: dir.path().to_path_buf(),
            out_dir: None,
            ..Default::default()
        })
        .unwrap();
        assert!(
            res.diagnostics
                .items()
                .iter()
                .any(|d| d.code == constants::DIAG_NET_UNEXPORTED_REMOTE),
            "expected {label} to fail with net/unexported-remote, got: {:?}",
            res.diagnostics
        );
    }
}

#[test]
fn rejects_exponential_type_alias_blowup_quickly() {
    let dir = TempDir::new("net-exp-type-alias");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname = \"exp\"\n",
    );
    write_file(
        &dir.path().join("src/server/Bomb.luau"),
        r#"--!strict
local Net = require("@rogrid/net")
type T0 = { a: number, b: number }
type T1 = { a: T0, b: T0, c: T0 }
type T2 = { a: T1, b: T1, c: T1 }
type T3 = { a: T2, b: T2, c: T2 }
type T4 = { a: T3, b: T3, c: T3 }
type T5 = { a: T4, b: T4, c: T4 }
type T6 = { a: T5, b: T5, c: T5 }
type T7 = { a: T6, b: T6, c: T6 }
type T8 = { a: T7, b: T7, c: T7 }
type T9 = { a: T8, b: T8, c: T8 }
type T10 = { a: T9, b: T9, c: T9 }
type T11 = { a: T10, b: T10, c: T10 }
type T12 = { a: T11, b: T11, c: T11 }

return {
	send = Net.remote(function(_p: Player, _x: T12) end),
}
"#,
    );

    let start = std::time::Instant::now();
    let res = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: None,
        ..Default::default()
    })
    .unwrap();
    let elapsed = start.elapsed();

    assert!(
        elapsed < std::time::Duration::from_secs(1),
        "exponential alias took too long: {elapsed:?}"
    );
    assert!(
        res.diagnostics
            .items()
            .iter()
            .any(|d| d.code == constants::DIAG_NET_UNSUPPORTED_TYPE
                && d.message.contains("maximum complexity")),
        "expected complexity diagnostic, got: {:?}",
        res.diagnostics
    );
}
