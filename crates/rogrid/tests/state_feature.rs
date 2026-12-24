mod common;

use std::fs;

use common::{TempDir, write_file};
use rogrid::compiler::{CompileOptions, compile};
use rogrid::constants;
use serde_json::Value;

#[test]
fn compiles_global_player_and_dict_states_with_strict_luau_and_module_stubs() {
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

local match = State.global({ arena = "Dunes", timeLeft = 60 })
local admin = State.global({ logs = {} :: { string } }, { public = false })
local wallet = State.player({ coins = 100 })
local stats = State.player({ kills = 0 }, { public = true })
local save = State.player(nil :: SaveTypes.Save?)
local plots = State.dict({} :: { [string]: { level: number, locked: boolean } })
type ScoreMap = { [Team]: { points: number } }
local scores = State.dict({} :: ScoreMap)
local slots = State.dict({} :: { [number]: { item: string } }, { public = true })
local inlineGlobal = require("@rogrid/state").global({ ok = true })

-- Shadowing `State` with another local must not be mistaken for `@rogrid/state`.
local function shadowed()
	local State = { global = function(_b: number) return 0 end }
	return State.global(123)
end

local function tick(player: Player, team: Team)
	match.edit().timeLeft -= 1
	wallet.edit(player).coins -= 50
	stats.edit(player).kills += 1
	save.set(player, { level = 2, coins = 500 })
	plots.set("A", { level = 1, locked = false })
	scores.set(team, { points = 10 })
	slots.set(1, { item = "Sword" })
	inlineGlobal.edit().ok = false

	plots.show("A", player)
	plots.show("A", { player })
	plots.hide("A", player)
	admin.show(player)
	admin.hide(player)
	local _viewers = admin.viewers()
	local _plotViewers = plots.viewers("A")
	local _ = shadowed()
end

return {
	match = match,
	admin = admin,
	wallet = wallet,
	stats = stats,
	save = save,
	plots = plots,
	scores = scores,
	slots = slots,
	inlineGlobal = inlineGlobal,
	tick = tick,
}
"#,
    );

    // Second server script imports `@server/Game` directly (load-order safe, zero globals).
    write_file(
        &dir.path().join("src/server/Shop.luau"),
        r#"--!strict
local Game = require("@server/Game")

local function charge(player: Player, amount: number)
	Game.wallet.edit(player).coins -= amount
end

return { charge = charge }
"#,
    );

    // Client imports the generated read-only `@state/server/Game` module.
    write_file(
        &dir.path().join("src/client/HUD.luau"),
        r#"--!strict
local State = require("@rogrid/state")
local Game = require("@state/server/Game")

local function render(otherPlayer: Player, team: Team)
	local conn = State.watch(function()
		if Game.match then
			print(Game.match.arena, Game.match.timeLeft)
		end
		if Game.admin then
			print(#Game.admin.logs)
		end
		if Game.wallet then
			print(Game.wallet.coins)
		end
		if Game.stats and Game.stats[otherPlayer] then
			print(Game.stats[otherPlayer].kills)
		end
		if Game.save then
			print(Game.save.level)
		end
		if Game.plots and Game.plots.A then
			print(Game.plots.A.level)
		end
		if Game.scores and Game.scores[team] then
			print(Game.scores[team].points)
		end
		if Game.slots and Game.slots[1] then
			print(Game.slots[1].item)
		end
	end)
	conn:Disconnect()
end

return { render = render }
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

    // Root `.luaurc` wires `@rogrid` and `@state`; no nested realm `.luaurc` files are emitted.
    let root_luaurc: Value =
        serde_json::from_str(&fs::read_to_string(dir.path().join(".luaurc")).unwrap()).unwrap();
    assert_eq!(root_luaurc["aliases"]["rogrid"], "./.rogrid/stubs/rogrid");
    assert_eq!(root_luaurc["aliases"]["state"], "./.rogrid/stubs/state");
    assert!(!dir.path().join("src/server/.luaurc").exists());
    assert!(!dir.path().join("src/client/.luaurc").exists());

    // Single `@rogrid/state` stub exposes typed store handles (`Global`, `PlayerState`, `Dict`).
    let api_stub = fs::read_to_string(dir.path().join(".rogrid/stubs/rogrid/state.luau")).unwrap();
    assert!(api_stub.contains("export type WatchConnection = {"));
    assert!(api_stub.contains("export type Global<T> = {"));
    assert!(api_stub.contains("export type PlayerState<T> = {"));
    assert!(api_stub.contains("export type Dict<K, V> = {"));
    assert!(
        api_stub
            .contains("local function global<T>(initial: T, options: StateOptions?): Global<T>")
    );
    assert!(
        api_stub.contains(
            "local function player<T>(initial: T, options: StateOptions?): PlayerState<T>"
        )
    );
    assert!(api_stub.contains(
        "local function dict<K, V>(initial: { [K]: V }, options: StateOptions?): Dict<K, V>"
    ));
    assert!(api_stub.contains("watch = (watch :: unknown) ::"));
    assert!(!api_stub.contains("showAll"));
    assert!(!api_stub.contains("hideAll"));

    // Generated read-only `@state/server/Game` client stub exposes every exported store.
    let module_stub =
        fs::read_to_string(dir.path().join(".rogrid/stubs/state/server/Game.luau")).unwrap();
    assert!(module_stub.contains("read match: { read arena: string, read timeLeft: number }?"));
    assert!(module_stub.contains("read admin: { read logs: { string } }?"));
    assert!(module_stub.contains("read wallet: { read coins: number }?"));
    assert!(module_stub.contains("read stats: { [Player]: { read kills: number } }?"));
    assert!(module_stub.contains("read save: { read level: number, read coins: number }?"));
    assert!(
        module_stub
            .contains("read plots: { [string]: { read level: number, read locked: boolean } }?")
    );
    assert!(module_stub.contains("read scores: { [Team]: { read points: number } }?"));
    assert!(module_stub.contains("read slots: { [number]: { read item: string } }?"));
    assert!(module_stub.contains("read inlineGlobal: { read ok: boolean }?"));
    assert!(!module_stub.contains("notARealState"));
    assert!(!module_stub.contains("tick"));

    // Check generated client proxy module under `ReplicatedStorage/RoGrid/_State/server/Game.luau`.
    let client_proxy = fs::read_to_string(
        dir.path()
            .join(".rogrid/out/ReplicatedStorage/RoGrid/_State/server/Game.luau"),
    )
    .unwrap();
    assert!(client_proxy.contains(&format!(
        "Runtime.{}(",
        constants::STATE_INTERNAL_MAKE_CLIENT_MODULE
    )));
    assert!(client_proxy.contains("match = \"@state/server/Game:match\""));
    assert!(client_proxy.contains("wallet = \"@state/server/Game:wallet\""));

    // Check generated split server & client runtimes (server code never shipped to clients).
    let server_runtime_src = fs::read_to_string(
        dir.path()
            .join(".rogrid/out/ServerScriptService/RoGrid/_StateServer.luau"),
    )
    .unwrap();
    assert!(server_runtime_src.contains(constants::ROBLOX_STATE_REMOTE));
    assert!(server_runtime_src.contains("local OP_REMOVE = 0"));
    assert!(server_runtime_src.contains("local OP_EDIT = 3"));
    assert!(!server_runtime_src.contains("scanAllStores"));
    assert!(server_runtime_src.contains("diffSeal"));
    assert!(server_runtime_src.contains("listViewers"));
    assert!(!server_runtime_src.contains("GetPropertyChangedSignal(\"Team\")"));
    assert!(server_runtime_src.contains("isViewerSetEmpty"));
    assert!(server_runtime_src.contains("task.defer"));
    assert!(server_runtime_src.contains("keyViewers[key] = nil"));

    let client_runtime_src = fs::read_to_string(
        dir.path()
            .join(".rogrid/out/ReplicatedStorage/RoGrid/_StateClient.luau"),
    )
    .unwrap();
    assert!(client_runtime_src.contains(constants::ROBLOX_STATE_REMOTE));
    assert!(client_runtime_src.contains("if childKey ~= nil then"));
    assert!(
        client_runtime_src
            .contains("Players.PlayerRemoving:Connect(function(leavingPlayer: Player)")
    );
    assert!(!client_runtime_src.contains("flushReplication"));
    assert!(!client_runtime_src.contains("diffSeal"));

    let server_boot = fs::read_to_string(
        dir.path()
            .join(".rogrid/out/ServerScriptService/RoGrid/_Boot.server.luau"),
    )
    .unwrap();
    assert!(
        server_boot
            .contains("local _m = require(game:GetService(\"ServerScriptService\").RoGrid.Game)")
    );
    assert!(server_boot.contains(&format!(
        "Runtime.{}(\"@state/server/Game:match\", _m.match)",
        constants::STATE_INTERNAL_REGISTER
    )));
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

    // Check compiled client source rewrites `@rogrid/state` and `@state/server/Game`.
    let compiled_hud = fs::read_to_string(
        dir.path()
            .join(".rogrid/out/StarterPlayer/StarterPlayerScripts/RoGrid/HUD.luau"),
    )
    .unwrap();
    assert!(compiled_hud.contains(
        "local State = require(game:GetService(\"ReplicatedStorage\").RoGrid._StateClient)"
    ));
    assert!(compiled_hud.contains(
        "local Game = require(game:GetService(\"ReplicatedStorage\").RoGrid._State.server.Game)"
    ));

    // Server source rewrites `@rogrid/state` to `ServerScriptService.RoGrid._StateServer`.
    let compiled_game = fs::read_to_string(
        dir.path()
            .join(".rogrid/out/ServerScriptService/RoGrid/Game.luau"),
    )
    .unwrap();
    assert!(compiled_game.contains(
        "local State = require(game:GetService(\"ServerScriptService\").RoGrid._StateServer)"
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
local groupStats = State.global({ kills = 0 })
return { groupStats = groupStats }
"#,
    );
    write_file(
        &dir.path().join("groups/gameplay/client/GroupUI.luau"),
        r#"--!strict
local GroupState = require("@state/gameplay/server/GroupState")
if GroupState.groupStats then print(GroupState.groupStats.kills) end
"#,
    );

    write_file(
        &dir.path().join("src/server/CoreState.luau"),
        r#"--!strict
local State = require("@rogrid/state")
local coreData = State.global({ version = 1 })
return { coreData = coreData }
"#,
    );

    write_file(
        &dir.path().join("places/lobby/src/server/LobbyState.luau"),
        r#"--!strict
local State = require("@rogrid/state")
local lobbyQueue = State.global({ waiting = 0 })
local round = State.global({ stage = "idle" })
return { lobbyQueue = lobbyQueue, round = round }
"#,
    );
    write_file(
        &dir.path().join("places/lobby/src/client/LobbyUI.luau"),
        r#"--!strict
local CoreState = require("@state/server/CoreState")
local LobbyState = require("@state/lobby/server/LobbyState")
if CoreState.coreData and LobbyState.lobbyQueue then
	print(CoreState.coreData.version, LobbyState.lobbyQueue.waiting)
end
"#,
    );

    write_file(
        &dir.path().join("places/arena/server/ArenaState.luau"),
        r#"--!strict
local State = require("@rogrid/state")
local arenaMatch = State.global({ timeLeft = 120 })
local round = State.global({ roundNum = 1 })
return { arenaMatch = arenaMatch, round = round }
"#,
    );
    write_file(
        &dir.path().join("places/arena/client/ArenaUI.luau"),
        r#"--!strict
local GroupState = require("@state/gameplay/server/GroupState")
local ArenaState = require("@state/arena/server/ArenaState")
if GroupState.groupStats and ArenaState.arenaMatch then
	print(GroupState.groupStats.kills, ArenaState.arenaMatch.timeLeft)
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

    // Per-module stubs live under `.rogrid/stubs/state/<scope>/server/<Module>.luau`.
    let lobby_stub = fs::read_to_string(
        dir.path()
            .join(".rogrid/stubs/state/lobby/server/LobbyState.luau"),
    )
    .unwrap();
    assert!(lobby_stub.contains("read lobbyQueue:"));
    assert!(lobby_stub.contains("read round: { read stage: string }?"));

    let group_stub = fs::read_to_string(
        dir.path()
            .join(".rogrid/stubs/state/gameplay/server/GroupState.luau"),
    )
    .unwrap();
    assert!(group_stub.contains("read groupStats:"));

    let arena_stub = fs::read_to_string(
        dir.path()
            .join(".rogrid/stubs/state/arena/server/ArenaState.luau"),
    )
    .unwrap();
    assert!(arena_stub.contains("read arenaMatch:"));
    assert!(arena_stub.contains("read round: { read roundNum: number }?"));

    // Arena boot script requires core + gameplay + arena state modules ONLY.
    let arena_boot = fs::read_to_string(
        dir.path()
            .join(".rogrid/places/arena/out/ServerScriptService/RoGrid/_Boot.server.luau"),
    )
    .unwrap();
    assert!(arena_boot.contains("RoGrid.core.CoreState"));
    assert!(arena_boot.contains("RoGrid.groups.gameplay.GroupState"));
    assert!(arena_boot.contains("RoGrid.arena.ArenaState"));
    assert!(!arena_boot.contains("LobbyState"));

    // Cross-place state import from lobby client -> arena state is rejected.
    write_file(
        &dir.path()
            .join("places/lobby/src/client/BadCrossPlace.luau"),
        "local _ = require(\"@state/arena/server/ArenaState\")\nreturn {}\n",
    );
    let cross_place = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: None,
        ..Default::default()
    })
    .unwrap();
    assert!(
        cross_place
            .diagnostics
            .items()
            .iter()
            .any(|d| d.code == constants::DIAG_IMPORT_CROSS_PLACE),
        "{:?}",
        cross_place.diagnostics
    );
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

local dup = State.global({ a = 1 })
local unexported = State.global({ a = 1 })
local badOpt1 = State.global({ a = 1 }, { private = true })
local badOpt2 = State.player({ a = 1 }, { private = true })
local badNilGlobal = State.global(nil)
local badNilTypedGlobal = State.global(nil :: number?)
local badPrimGlobal = State.global(42)
local badEmptyGlobal = State.global({})
local badDupFieldGlobal = State.global({ a = 1, a = 2 })
local badNilPlayer = State.player(nil)
local badEmptyField = State.global({ logs = {} })
local badDictKey = State.dict({} :: { [boolean]: { x: number } })
local badBuffer = State.global({ raw = nil :: buffer? })
local badArity = State.global()

local function nested()
	local inner = State.global({ a = 1 })
	return inner
end

local _ = unexported
local _ = nested

return {
	dup = dup,
	dupAgain = dup,
	badOpt1 = badOpt1,
	badOpt2 = badOpt2,
	badNilGlobal = badNilGlobal,
	badNilTypedGlobal = badNilTypedGlobal,
	badPrimGlobal = badPrimGlobal,
	badEmptyGlobal = badEmptyGlobal,
	badDupFieldGlobal = badDupFieldGlobal,
	badNilPlayer = badNilPlayer,
	badEmptyField = badEmptyField,
	badDictKey = badDictKey,
	badBuffer = badBuffer,
	badArity = badArity,
}
"#,
    );

    // Server importing `@state/server/A` is forbidden (server imports `@server/A` directly).
    write_file(
        &dir.path().join("src/server/B.luau"),
        r#"--!strict
local State = require("@rogrid/state")
local ok = State.global({ b = 2 })
return { ok = ok }
"#,
    );
    write_file(
        &dir.path().join("src/server/BadServerImport.luau"),
        r#"--!strict
local _ = require("@state/server/B")
return {}
"#,
    );

    write_file(
        &dir.path().join("src/client/BadClient.luau"),
        r#"--!strict
local State = require("@rogrid/state")
local nope = State.global({ x = 1 })
return { nope = nope }
"#,
    );

    write_file(
        &dir.path().join("src/shared/BadShared.luau"),
        r#"--!strict
local State = require("@rogrid/state")
return { x = State }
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
        codes.contains(&constants::DIAG_STATE_UNEXPORTED_STATE),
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
        output
            .diagnostics
            .items()
            .iter()
            .any(|d| d.code == constants::DIAG_STATE_UNSUPPORTED_TYPE
                && d.message.contains("cannot contain `buffer`")),
        "{:?}",
        output.diagnostics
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

local wallet = State.player({ coins = 100 })

local buy = Net.remote(function(player: Player, cost: number): boolean
	if wallet.get(player).coins < cost then
		return false
	end
	wallet.edit(player).coins -= cost
	return true
end)

return {
	wallet = wallet,
	buy = buy,
}
"#,
    );

    write_file(
        &dir.path().join("src/client/ShopUI.luau"),
        r#"--!strict
local Shop = require("@net/server/Shop")
local ShopState = require("@state/server/Shop")

local function buyItem()
	if ShopState.wallet and ShopState.wallet.coins >= 50 then
		Shop.buy(50)
	end
end

return { buyItem = buyItem }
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
            .join(".rogrid/out/ServerScriptService/RoGrid/_StateServer.luau")
            .is_file()
    );
    assert!(
        dir.path()
            .join(".rogrid/out/ReplicatedStorage/RoGrid/_StateClient.luau")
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
    assert!(unified_server_boot.contains(&format!(
        "Runtime.{}(\"@state/server/Shop:wallet\", _m.wallet)",
        constants::STATE_INTERNAL_REGISTER
    )));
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
}

#[test]
fn validates_state_watch_realm_and_args_and_allows_former_reserved_names() {
    let dir = TempDir::new("state-watch-validation");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname = \"watch-val\"\n",
    );
    // Exporting a state named `watch` is now completely valid because states are module-scoped.
    write_file(
        &dir.path().join("src/server/Good.luau"),
        r#"--!strict
local State = require("@rogrid/state")
local watch = State.global({ ok = true })
return { watch = watch }
"#,
    );
    write_file(
        &dir.path().join("src/server/Bad.luau"),
        r#"--!strict
local State = require("@rogrid/state")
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
    assert_eq!(codes.len(), 2, "{codes:?}");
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
fn supports_aliased_state_bindings_same_names_across_modules_and_negative_literals() {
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

local data = g({ round = 1, offset = -10 })
local scores = S2.player({ points = (-5) })

return {
	data = data,
	scores = scores,
}
"#,
    );
    // A second server module can also export `data` with no collision.
    write_file(
        &dir.path().join("src/server/Shop.luau"),
        r#"--!strict
local State = require("@rogrid/state")

return {
	data = State.global({ featured = "Sword" }),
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

    let match_stub =
        fs::read_to_string(dir.path().join(".rogrid/stubs/state/server/Match.luau")).unwrap();
    assert!(
        match_stub.contains("data: { read round: number, read offset: number }")
            || match_stub.contains("data: { read offset: number, read round: number }"),
        "{match_stub}"
    );
    assert!(
        match_stub.contains("scores: { read points: number }"),
        "{match_stub}"
    );

    let shop_stub =
        fs::read_to_string(dir.path().join(".rogrid/stubs/state/server/Shop.luau")).unwrap();
    assert!(
        shop_stub.contains("data: { read featured: string }?"),
        "{shop_stub}"
    );
}
