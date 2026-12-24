mod common;

use std::fs;

use common::{TempDir, write_file};
use rogrid::compiler::{CompileOptions, compile};
use rogrid::constants;
use serde_json::Value;

#[test]
fn compiles_global_player_and_dict_states_with_strict_luau_and_realm_stubs() {
    let dir = TempDir::new("state-full");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname = \"state-demo\"\n",
    );

    write_file(
        &dir.path().join("src/shared/SaveTypes.luau"),
        r#"--!strict
export type Save = {
	level: number,
	coins: number,
}
"#,
    );

    write_file(
        &dir.path().join("src/server/Game.luau"),
        r#"--!strict
local State = require("@rogrid/state")
local SaveTypes = require("@shared/SaveTypes")

local match = State.global("match", { arena = "Dunes", timeLeft = 60 })
local admin = State.global("admin", { private = true }, { logs = {} :: { string } })
local wallet = State.player("wallet", { coins = 100 })
local stats = State.player("stats", { public = true }, { kills = 0 })
local save = State.player("save", nil :: SaveTypes.Save?)
local plots = State.dict("plots", { level = 1, locked = false })
type ScoreMap = { [Team]: { points: number } }
local scores: ScoreMap = State.dict("scores", { points = 0 })
local slots = State.dict("slots", { public = true }, { item = "" }) :: { [number]: { item: string } }
local inlineGlobal = require("@rogrid/state").global("inlineGlobal", { ok = true })

-- Shadowing `State` with another local must not be mistaken for `@rogrid/state`.
local function shadowed()
	local State = { global = function(_a: string, _b: number) return 0 end }
	return State.global("notARealState", 123)
end

export function tick(player: Player, team: Team)
	match.timeLeft -= 1
	wallet[player].coins -= 50
	stats[player].kills += 1
	save[player] = { level = 2, coins = 500 }
	plots.A = { level = 1, locked = false }
	scores[team] = { points = 10 }
	slots[1] = { item = "Sword" }
	inlineGlobal.ok = false

	State.show(plots, "A", player)
	State.show(plots, "A", team)
	State.hide(plots, "A", player)
	State.show(admin, player)
	State.hide(admin, player)
	local _ = shadowed()
end
"#,
    );

    // Second server script reads/mutates `State.wallet` directly without requiring Game.luau.
    write_file(
        &dir.path().join("src/server/Shop.luau"),
        r#"--!strict
local State = require("@rogrid/state")

export function charge(player: Player, amount: number)
	State.wallet[player].coins -= amount
end
"#,
    );

    write_file(
        &dir.path().join("src/client/HUD.luau"),
        r#"--!strict
local State = require("@rogrid/state")

export function render(otherPlayer: Player, team: Team)
	if State.match then
		print(State.match.arena, State.match.timeLeft)
	end
	if State.admin then
		print(#State.admin.logs)
	end
	if State.wallet then
		print(State.wallet.coins)
	end
	if State.stats and State.stats[otherPlayer] then
		print(State.stats[otherPlayer].kills)
	end
	if State.save then
		print(State.save.level)
	end
	if State.plots and State.plots.A then
		print(State.plots.A.level)
	end
	if State.scores and State.scores[team] then
		print(State.scores[team].points)
	end
	if State.slots and State.slots[1] then
		print(State.slots[1].item)
	end
end
"#,
    );

    let output = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();

    assert!(!output.diagnostics.has_errors(), "{:?}", output.diagnostics);

    // Every emitted `.luau` file must parse cleanly with zero `:: any`.
    for (path, content) in output.emit_plan.files() {
        if path.extension().and_then(|e| e.to_str()) == Some("luau") {
            let parsed = rogrid_luau::parse(content);
            assert!(
                !parsed.has_errors(),
                "generated file `{}` had Luau syntax errors: {:?}\n---\n{content}",
                path.display(),
                parsed.errors
            );
            assert!(
                !content.contains(":: any"),
                "generated file `{}` must not contain `:: any`",
                path.display()
            );
        }
    }

    // Check per-realm `.luaurc` overrides point `@rogrid` to realm-specific stub directories.
    let server_luaurc: Value =
        serde_json::from_str(&fs::read_to_string(dir.path().join("src/server/.luaurc")).unwrap())
            .unwrap();
    assert_eq!(
        server_luaurc["aliases"]["rogrid"],
        "../../.rogrid/stubs/server/rogrid"
    );

    let client_luaurc: Value =
        serde_json::from_str(&fs::read_to_string(dir.path().join("src/client/.luaurc")).unwrap())
            .unwrap();
    assert_eq!(
        client_luaurc["aliases"]["rogrid"],
        "../../.rogrid/stubs/client/rogrid"
    );

    // Both `@rogrid/net` and `@rogrid/state` exist inside server and client stub dirs.
    assert!(
        dir.path()
            .join(".rogrid/stubs/server/rogrid/net.luau")
            .is_file()
    );
    assert!(
        dir.path()
            .join(".rogrid/stubs/client/rogrid/net.luau")
            .is_file()
    );

    let server_stub =
        fs::read_to_string(dir.path().join(".rogrid/stubs/server/rogrid/state.luau")).unwrap();
    assert!(
        server_stub.contains("match = (nil :: unknown) :: { arena: string, timeLeft: number }")
    );
    assert!(server_stub.contains("admin = (nil :: unknown) :: { logs: { string } }"));
    assert!(server_stub.contains("wallet = (nil :: unknown) :: { [Player]: { coins: number } }"));
    assert!(server_stub.contains("stats = (nil :: unknown) :: { [Player]: { kills: number } }"));
    assert!(
        server_stub
            .contains("save = (nil :: unknown) :: { [Player]: { level: number, coins: number }? }")
    );
    assert!(
        server_stub.contains(
            "plots = (nil :: unknown) :: { [string]: { level: number, locked: boolean } }"
        )
    );
    assert!(server_stub.contains("scores = (nil :: unknown) :: { [Team]: { points: number } }"));
    assert!(server_stub.contains("slots = (nil :: unknown) :: { [number]: { item: string } }"));
    assert!(server_stub.contains("inlineGlobal = (nil :: unknown) :: { ok: boolean }"));
    assert!(!server_stub.contains("showAll"));
    assert!(!server_stub.contains("hideAll"));

    let client_stub =
        fs::read_to_string(dir.path().join(".rogrid/stubs/client/rogrid/state.luau")).unwrap();
    assert!(!client_stub.contains("local function global"));
    assert!(!client_stub.contains("local function show"));
    assert!(client_stub.contains("export type WatchConnection = {"));
    assert!(client_stub.contains("read Connected: boolean,"));
    assert!(client_stub.contains("Disconnect: (self: WatchConnection) -> (),"));
    assert!(client_stub.contains("read watch: ((effect: () -> (() -> ())?) -> WatchConnection)"));
    assert!(client_stub.contains("read match: { read arena: string, read timeLeft: number }?"));
    assert!(client_stub.contains("read admin: { read logs: { read [number]: string } }?"));
    assert!(client_stub.contains("read wallet: { read coins: number }?"));
    assert!(client_stub.contains("read stats: { read [Player]: { read kills: number } }?"));
    assert!(client_stub.contains("read save: { read level: number, read coins: number }?"));
    assert!(
        client_stub.contains(
            "read plots: { read [string]: { read level: number, read locked: boolean } }?"
        )
    );
    assert!(client_stub.contains("read scores: { read [Team]: { read points: number } }?"));
    assert!(client_stub.contains("read slots: { read [number]: { read item: string } }?"));
    assert!(client_stub.contains("read inlineGlobal: { read ok: boolean }?"));
    assert!(!client_stub.contains("notARealState"));

    // Check generated runtime and boot scripts.
    let runtime_src = fs::read_to_string(
        dir.path()
            .join(".rogrid/out/ReplicatedStorage/RoGrid/_StateRuntime.luau"),
    )
    .unwrap();
    assert!(runtime_src.contains(constants::ROBLOX_STATE_REMOTE));
    assert!(runtime_src.contains("local OP_REMOVE = 0"));
    assert!(runtime_src.contains("local OP_EDIT = 3"));
    assert!(runtime_src.contains("scanAllStores()"));
    assert!(runtime_src.contains("if childKey ~= nil then"));
    assert!(!runtime_src.contains("__rogrid_del_v1__"));
    assert!(!runtime_src.contains("__rogrid_map_v1__"));
    assert!(runtime_src.contains("Players.PlayerRemoving:Connect(function(leavingPlayer: Player)"));
    assert!(runtime_src.contains("if player.Parent == nil or subscribedPlayers[player] then"));
    assert!(runtime_src.contains("isViewerSetEmpty"));
    assert!(runtime_src.contains("buffer.create"));
    assert!(runtime_src.contains("task.defer"));
    assert!(runtime_src.contains("__len = function"));
    assert!(runtime_src.contains("select(\"#\", ...)"));
    assert!(runtime_src.contains("keyViewers[key] = nil"));
    assert!(!runtime_src.contains("showAll"));
    assert!(!runtime_src.contains("hideAll"));

    let server_boot = fs::read_to_string(
        dir.path()
            .join(".rogrid/out/ServerScriptService/RoGrid/_Boot.server.luau"),
    )
    .unwrap();
    assert!(server_boot.contains(
        "task.spawn(function()\n\tlocal _ = require(game:GetService(\"ServerScriptService\").RoGrid.Game)\nend)"
    ));
    assert!(!server_boot.contains("RoGrid.Shop"));
    assert!(server_boot.contains(&format!(
        "Runtime.{}()",
        constants::STATE_INTERNAL_START_SERVER
    )));

    let client_boot = fs::read_to_string(
        dir.path()
            .join(".rogrid/out/StarterPlayer/StarterPlayerScripts/RoGrid/_Boot.client.luau"),
    )
    .unwrap();
    assert!(client_boot.contains(&format!(
        "Runtime.{}()",
        constants::STATE_INTERNAL_START_CLIENT
    )));

    // Check compiled sources rewrite `@rogrid/state` to `_StateRuntime`.
    let compiled_hud = fs::read_to_string(
        dir.path()
            .join(".rogrid/out/StarterPlayer/StarterPlayerScripts/RoGrid/HUD.luau"),
    )
    .unwrap();
    assert!(compiled_hud.contains(
        "local State = require(game:GetService(\"ReplicatedStorage\").RoGrid._StateRuntime)"
    ));
}

#[test]
fn multi_place_state_isolates_places_and_stubs() {
    let dir = TempDir::new("state-multi-place");
    write_file(
        &dir.path().join("rogrid.toml"),
        r#"
[project]
name = "multi-state"

[places.lobby]

[places.arena]
groups = ["gameplay"]
"#,
    );

    write_file(
        &dir.path().join("groups/gameplay/server/GroupState.luau"),
        r#"--!strict
local State = require("@rogrid/state")
local groupStats = State.global("groupStats", { kills = 0 })
export const getKills = function(): number return groupStats.kills end
"#,
    );
    write_file(
        &dir.path().join("groups/gameplay/client/GroupUI.luau"),
        r#"--!strict
local State = require("@rogrid/state")
if State.groupStats then print(State.groupStats.kills) end
"#,
    );

    write_file(
        &dir.path().join("src/server/CoreState.luau"),
        r#"--!strict
local State = require("@rogrid/state")
local coreData = State.global("coreData", { version = 1 })
export const getVersion = function(): number return coreData.version end
"#,
    );

    write_file(
        &dir.path().join("places/lobby/src/server/LobbyState.luau"),
        r#"--!strict
local State = require("@rogrid/state")
local lobbyQueue = State.global("lobbyQueue", { waiting = 0 })
local round = State.global("round", { stage = "idle" })
export const get = function() return lobbyQueue, round end
"#,
    );
    write_file(
        &dir.path().join("places/lobby/src/client/LobbyUI.luau"),
        r#"--!strict
local State = require("@rogrid/state")
if State.lobbyQueue then print(State.lobbyQueue.waiting) end
"#,
    );

    write_file(
        &dir.path().join("places/arena/server/ArenaState.luau"),
        r#"--!strict
local State = require("@rogrid/state")
local arenaMatch = State.global("arenaMatch", { timeLeft = 120 })
local round = State.global("round", { roundNum = 1 })
export const get = function() return arenaMatch, round end
"#,
    );
    write_file(
        &dir.path().join("places/arena/client/ArenaUI.luau"),
        r#"--!strict
local State = require("@rogrid/state")
if State.arenaMatch then print(State.arenaMatch.timeLeft) end
"#,
    );

    let output = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();

    assert!(!output.diagnostics.has_errors(), "{:?}", output.diagnostics);

    // Check place-scoped realm `.luaurc` paths.
    let lobby_client_luaurc: Value = serde_json::from_str(
        &fs::read_to_string(dir.path().join("places/lobby/src/client/.luaurc")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        lobby_client_luaurc["aliases"]["rogrid"],
        "../../../../.rogrid/stubs/places/lobby/client/rogrid"
    );

    let arena_client_luaurc: Value = serde_json::from_str(
        &fs::read_to_string(dir.path().join("places/arena/client/.luaurc")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        arena_client_luaurc["aliases"]["rogrid"],
        "../../../.rogrid/stubs/places/arena/client/rogrid"
    );

    // Lobby stub sees coreData + lobbyQueue + lobby's `round`, NOT arenaMatch.
    let lobby_stub = fs::read_to_string(
        dir.path()
            .join(".rogrid/stubs/places/lobby/client/rogrid/state.luau"),
    )
    .unwrap();
    assert!(lobby_stub.contains("read coreData:"));
    assert!(lobby_stub.contains("read lobbyQueue:"));
    assert!(lobby_stub.contains("read round: { read stage: string }?"));
    assert!(!lobby_stub.contains("arenaMatch"));

    // Group stub sees root + its own group states, NOT place states.
    let group_client_luaurc: Value = serde_json::from_str(
        &fs::read_to_string(dir.path().join("groups/gameplay/client/.luaurc")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        group_client_luaurc["aliases"]["rogrid"],
        "../../../.rogrid/stubs/groups/gameplay/client/rogrid"
    );
    let group_stub = fs::read_to_string(
        dir.path()
            .join(".rogrid/stubs/groups/gameplay/client/rogrid/state.luau"),
    )
    .unwrap();
    assert!(group_stub.contains("read coreData:"));
    assert!(group_stub.contains("read groupStats:"));
    assert!(!group_stub.contains("arenaMatch"));
    assert!(!group_stub.contains("lobbyQueue"));

    // Arena stub sees coreData + groupStats + arenaMatch + arena's `round`, NOT lobbyQueue.
    let arena_stub = fs::read_to_string(
        dir.path()
            .join(".rogrid/stubs/places/arena/client/rogrid/state.luau"),
    )
    .unwrap();
    assert!(arena_stub.contains("read coreData:"));
    assert!(arena_stub.contains("read groupStats:"));
    assert!(arena_stub.contains("read arenaMatch:"));
    assert!(arena_stub.contains("read round: { read roundNum: number }?"));
    assert!(!arena_stub.contains("lobbyQueue"));

    // Arena boot script requires core + arena state modules ONLY.
    let arena_boot = fs::read_to_string(
        dir.path()
            .join(".rogrid/places/arena/out/ServerScriptService/RoGrid/_Boot.server.luau"),
    )
    .unwrap();
    assert!(arena_boot.contains("RoGrid.core.CoreState"));
    assert!(arena_boot.contains("RoGrid.arena.ArenaState"));
    assert!(!arena_boot.contains("LobbyState"));
}

#[test]
fn reports_state_validation_errors() {
    let dir = TempDir::new("state-errors");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname = \"state-errs\"\n",
    );

    write_file(
        &dir.path().join("src/server/A.luau"),
        r#"--!strict
local State = require("@rogrid/state")

local dup = State.global("dup", { a = 1 })
local reserved = State.global("show", { a = 1 })
local invalidName = State.global("123-bad", { a = 1 })
local badOpt1 = State.global("g1", { public = true }, { a = 1 })
local badOpt2 = State.player("p1", { private = true }, { a = 1 })
local badNilGlobal = State.global("g2", nil)
local badNilTypedGlobal = State.global("g2b", nil :: number?)
local badPrimGlobal = State.global("g2c", 42)
local badEmptyGlobal = State.global("g2d", {})
local badDupFieldGlobal = State.global("g2e", { a = 1, a = 2 })
local badNilPlayer = State.player("p2", nil)
local badPlayerKey: { [number]: { coins: number } } = State.player("p3", { coins = 0 })
local badEmptyField = State.global("g3", { logs = {} })
local badDictKey: { [boolean]: { x: number } } = State.dict("d1", { x = 1 })
local badArity = State.global("g4")

local function nested()
	local inner = State.global("inner", { a = 1 })
	State.show(dup)
	return inner
end

export const unused = function()
	return dup, reserved, invalidName, badOpt1, badOpt2, badNilGlobal, badNilTypedGlobal, badPrimGlobal, badEmptyGlobal, badDupFieldGlobal, badNilPlayer, badPlayerKey, badEmptyField, badDictKey, badArity, nested
end
"#,
    );

    write_file(
        &dir.path().join("src/server/B.luau"),
        r#"--!strict
local State = require("@rogrid/state")
local dup2 = State.global("dup", { b = 2 })
export const unused = function() return dup2 end
"#,
    );

    write_file(
        &dir.path().join("src/client/BadClient.luau"),
        r#"--!strict
local State = require("@rogrid/state")
local nope = State.global("clientState", { x = 1 })
State.show(nope, game.Players.LocalPlayer)
"#,
    );

    write_file(
        &dir.path().join("src/shared/BadShared.luau"),
        r#"--!strict
local State = require("@rogrid/state")
export const x = State
"#,
    );

    let output = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: None,
        ..Default::default()
    })
    .unwrap();

    assert!(output.diagnostics.has_errors());
    let codes: Vec<&str> = output
        .diagnostics
        .items()
        .iter()
        .map(|d| d.code.as_str())
        .collect();

    assert!(
        codes.contains(&constants::DIAG_STATE_DUPLICATE_NAME),
        "{codes:?}"
    );
    assert!(
        codes.contains(&constants::DIAG_STATE_RESERVED_NAME),
        "{codes:?}"
    );
    assert!(
        codes.contains(&constants::DIAG_STATE_INVALID_NAME),
        "{codes:?}"
    );
    assert!(
        codes.contains(&constants::DIAG_STATE_INVALID_OPTION),
        "{codes:?}"
    );
    assert!(
        codes.contains(&constants::DIAG_STATE_UNSUPPORTED_TYPE),
        "{codes:?}"
    );
    assert!(
        codes.contains(&constants::DIAG_STATE_INVALID_KEY_TYPE),
        "{codes:?}"
    );
    assert!(
        codes.contains(&constants::DIAG_STATE_INVALID_CALL),
        "{codes:?}"
    );
    assert!(
        codes.contains(&constants::DIAG_STATE_NON_TOP_LEVEL),
        "{codes:?}"
    );
    assert!(
        codes.contains(&constants::DIAG_STATE_INVALID_REALM),
        "{codes:?}"
    );
    assert!(
        codes.contains(&constants::DIAG_IMPORT_CROSS_REALM),
        "{codes:?}"
    );
}

#[test]
fn state_and_net_coexist_cleanly_in_same_modules() {
    let dir = TempDir::new("state-and-net");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname = \"combo\"\n",
    );

    write_file(
        &dir.path().join("src/server/Shop.luau"),
        r#"--!strict
local Net = require("@rogrid/net")
local State = require("@rogrid/state")

local wallet = State.player("wallet", { coins = 100 })

export const buy = Net.remote(function(player: Player, cost: number): boolean
	if wallet[player].coins < cost then
		return false
	end
	wallet[player].coins -= cost
	return true
end)
"#,
    );

    write_file(
        &dir.path().join("src/client/ShopUI.luau"),
        r#"--!strict
local Shop = require("@net/server/Shop")
local State = require("@rogrid/state")

export function buyItem()
	if State.wallet and State.wallet.coins >= 50 then
		Shop.buy(50)
	end
end
"#,
    );

    let output = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();

    assert!(!output.diagnostics.has_errors(), "{:?}", output.diagnostics);

    // Both runtimes emit into a single unified `_Boot.server.luau` and `_Boot.client.luau`.
    assert!(
        dir.path()
            .join(".rogrid/out/ReplicatedStorage/RoGrid/_Runtime.luau")
            .is_file()
    );
    assert!(
        dir.path()
            .join(".rogrid/out/ReplicatedStorage/RoGrid/_StateRuntime.luau")
            .is_file()
    );
    let unified_server_boot = fs::read_to_string(
        dir.path()
            .join(".rogrid/out/ServerScriptService/RoGrid/_Boot.server.luau"),
    )
    .unwrap();
    assert!(unified_server_boot.contains("Runtime.ensureFunction("));
    assert!(unified_server_boot.contains(constants::STATE_INTERNAL_START_SERVER));
    assert!(unified_server_boot.contains("Runtime.registerServerRequest("));
    // Phase 1 (`Prepare`) runs before Phase 2 (`Modules`).
    assert!(
        unified_server_boot
            .find(constants::STATE_INTERNAL_START_SERVER)
            .unwrap()
            < unified_server_boot
                .find("Runtime.registerServerRequest(")
                .unwrap()
    );

    assert!(
        dir.path()
            .join(".rogrid/out/StarterPlayer/StarterPlayerScripts/RoGrid/_Boot.client.luau")
            .is_file()
    );
    assert!(
        !dir.path()
            .join(".rogrid/out/ServerScriptService/RoGrid/_StateBoot.server.luau")
            .exists()
    );
    assert!(
        !dir.path()
            .join(".rogrid/out/StarterPlayer/StarterPlayerScripts/RoGrid/_StateBoot.client.luau")
            .exists()
    );
}

#[test]
fn validates_state_watch_realm_args_and_reserved_name() {
    let dir = TempDir::new("state-watch-validation");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname = \"watch-val\"\n",
    );
    write_file(
        &dir.path().join("src/server/Bad.luau"),
        r#"--!strict
local State = require("@rogrid/state")
local reservedWatch = State.global("watch", { ok = true })
local _ = reservedWatch
State.watch(function() end)
return {}
"#,
    );
    write_file(
        &dir.path().join("src/client/Hud.luau"),
        r#"--!strict
local State = require("@rogrid/state")
local conn = State.watch(function() end)
conn:Disconnect()
State.watch()
return {}
"#,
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
    assert!(
        codes.contains(&constants::DIAG_STATE_RESERVED_NAME),
        "{codes:?}"
    );
    assert!(
        codes.contains(&constants::DIAG_STATE_INVALID_REALM),
        "{codes:?}"
    );
    assert!(
        codes.contains(&constants::DIAG_STATE_INVALID_CALL),
        "{codes:?}"
    );
}

#[test]
fn supports_aliased_state_bindings_and_negative_numeric_literals() {
    let dir = TempDir::new("state-aliases-and-negatives");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname = \"state-aliases\"\n",
    );
    write_file(
        &dir.path().join("src/server/Match.luau"),
        r#"--!strict
local State = require("@rogrid/state")
local S2 = State
local g = State.global

local match = g("match", { round = 1, offset = -10 })
local scores = S2.player("scores", { points = (-5) })

local _ = match
local _ = scores
return {}
"#,
    );

    let out = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();
    assert!(!out.diagnostics.has_errors(), "{:?}", out.diagnostics);

    let client_stub =
        fs::read_to_string(dir.path().join(".rogrid/stubs/client/rogrid/state.luau")).unwrap();
    assert!(
        client_stub.contains("match: { read round: number, read offset: number }")
            || client_stub.contains("match: { read offset: number, read round: number }"),
        "{client_stub}"
    );
    assert!(
        client_stub.contains("scores: { read points: number }"),
        "{client_stub}"
    );
}
