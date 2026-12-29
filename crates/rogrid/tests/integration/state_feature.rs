use std::fs;

use crate::common::{TempDir, write_file};
use rogrid::compiler::diagnostics;
use rogrid::compiler::features::state::constants;
use rogrid::compiler::{CompileOptions, compile};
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
	match.timeLeft -= 1
	wallet[player].coins -= 50
	stats[player].kills += 1
	save[player] = { level = 2, coins = 500 }
	plots.A = { level = 1, locked = false }
	scores[team] = { points = 10 }
	slots[1] = { item = "Sword" }
	inlineGlobal.ok = false
	State.show(plots, "A", player)
	State.show(plots, "A", { player })
	State.hide(plots, "A", player)
	State.show(admin, player)
	State.hide(admin, player)
	local _viewers = State.viewers(admin)
	local _plotViewers = State.viewers(plots, "A")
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
	Game.wallet[player].coins -= amount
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
	local conn = State.on(Game.match.timeLeft):Connect(function()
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

    let api_stub = fs::read_to_string(dir.path().join(".rogrid/stubs/rogrid/state.luau")).unwrap();
    for signature in [
        "export type Connection",
        "type function Seal(",
        "type function PlayerMap(",
        "type function DictMap(",
        "PlayerMap<Player, T>",
        "local State: StateModule",
    ] {
        assert!(api_stub.contains(signature), "{signature}");
    }
    assert!(!api_stub.contains("watch"));
    assert!(!api_stub.contains("read edit:"));

    // Generated read-only `@state/server/Game` client stub exposes every exported store.
    let module_stub =
        fs::read_to_string(dir.path().join(".rogrid/stubs/state/server/Game.luau")).unwrap();
    assert!(module_stub.contains("read admin: { read logs: { read [number]: string } }?"));
    assert!(module_stub.contains("read wallet: { read coins: number },"));
    assert!(module_stub.contains("read match: { read arena: string, read timeLeft: number },"));
    assert!(module_stub.contains("read stats: { read [Player]: { read kills: number }? }"));
    assert!(module_stub.contains("read save: { read level: number, read coins: number }?"));
    assert!(
        module_stub.contains(
            "read plots: { read [string]: { read level: number, read locked: boolean }? }"
        )
    );
    assert!(module_stub.contains("read scores: { read [Team]: { read points: number }? }"));
    assert!(module_stub.contains("read slots: { read [number]: { read item: string }? }"));
    assert!(module_stub.contains("read inlineGlobal: { read ok: boolean }"));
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
    assert!(server_runtime_src.contains("snapCounts"));
    assert!(server_runtime_src.contains("scanRow"));
    assert!(server_runtime_src.contains("listViewers"));
    assert!(!server_runtime_src.contains("GetPropertyChangedSignal(\"Team\")"));
    assert!(server_runtime_src.contains("storeMetaByTable"));
    assert!(server_runtime_src.contains("invalid = (setmetatable({}, { __mode = \"k\" })"));
    assert!(!server_runtime_src.contains("scanAll"));
    assert!(server_runtime_src.contains("task.defer"));
    assert!(server_runtime_src.contains("store.access[key] = nil"));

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
    assert!(!client_runtime_src.contains("scanRow"));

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
        "Runtime.{}(9)",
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
    assert!(lobby_stub.contains("read round: { read stage: string }"));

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
    assert!(arena_stub.contains("read round: { read roundNum: number }"));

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
            .any(|d| d.code == diagnostics::DIAG_IMPORT_CROSS_PLACE),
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
        codes.contains(&diagnostics::DIAG_IMPORT_CROSS_REALM),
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
	if wallet[player].coins < cost then
		return false
	end
	wallet[player].coins -= cost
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
    assert!(unified_server_boot.contains("Runtime.ensureRequest("));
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
fn rejects_invalid_visibility_reassignment_and_reactive_sites() {
    let dir = TempDir::new("state-invalid-uses");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname = \"bad-state\"\n",
    );
    write_file(
        &dir.path().join("src/server/Game.luau"),
        r#"local State = require("@rogrid/state")
local wallet = State.player({ coins = 1 })
local plots = State.dict({} :: { [string]: number })
local round = State.global({ status = "Lobby" })
local function bad(p: Player)
	State.show(wallet, p)
	State.hide(plots, p)
	State.viewers(round, "wrong")
	State.show({}, p)
	round = { status = "Playing" }
end
return { wallet = wallet, plots = plots, round = round, bad = bad }
"#,
    );
    write_file(
        &dir.path().join("src/client/main.luau"),
        r#"local S = require("@rogrid/state")
local a = S.live(1)
print(S.live(2))
a = S.live(3)
a.Text = S.live(1) + 2
a.Text = S.live()
a[key] = S.live(4)
S.on()
S.added(1)
S.removed({}, {})
S.viewers(a)
"#,
    );
    let out = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        ..Default::default()
    })
    .unwrap();
    for (code, count) in [
        (constants::DIAG_STATE_INVALID_VISIBILITY, 4),
        (constants::DIAG_STATE_REASSIGNED_STORE, 1),
        (constants::DIAG_STATE_INVALID_LIVE, 6),
        (constants::DIAG_STATE_INVALID_SIGNAL, 3),
        (constants::DIAG_STATE_INVALID_REALM, 1),
    ] {
        assert_eq!(
            out.diagnostics
                .items()
                .iter()
                .filter(|d| d.code == code)
                .count(),
            count,
            "{code}: {:?}",
            out.diagnostics
        );
    }
}

#[test]
fn rewrites_lexical_reads_and_preserves_every_source_line() {
    let dir = TempDir::new("state-rewrites");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname = \"rewrites\"\n",
    );
    let server = r#"local S = require("@rogrid/state")
local round = S.global({ status = "Lobby" })
local wallet = S.player({ coins = 100 })
local plots = S.dict({} :: { [string]: { level: number } })
local function spend(p)
	wallet[p].coins -= 1
	round.status = "Playing"; print(round.status)
	do local wallet = {} wallet[p] = 4 end
end
return { round = round, wallet = wallet, plots = plots, spend = spend }"#;
    let other = r#"local S = require("@rogrid/state")
local Game = require("./Game")
local function hide(p)
	S.hide(Game.round, p)
	Game.wallet[p].coins += 1
end
return hide"#;
    let client = r#"--!strict
local S = require(
	"@rogrid/state"
)
local Game = require("@state/server/Game")
local _rg_t = 0
local function getRow() return { Label = Instance.new("TextLabel") } end
S.added(Game.plots):Once(function(id, plot)
	getRow().Label["Text"] =
		S.live(
			`{id}: {plot.level}`
		)
	local function clicked() print(plot.level) end
	S.added(Game.plots):Connect(function(other, nested: { read level: number })
		print(plot.level, nested.level)
	end)
	do local plot = {level = 0} print(plot.level) end
	S.on(plot.level):Connect(clicked)
end)
S.removed(
	Game.plots
):Connect(print)
local label = getRow().Label
local observe = S.on
observe(Game.wallet.coins):Connect(print)
label.Text = S.live("Coins " .. Game.wallet.coins) -- tail"#;
    for (name, src) in [
        ("server/Game", server),
        ("server/Other", other),
        ("client/main", client),
    ] {
        write_file(&dir.path().join(format!("src/{name}.luau")), src);
    }
    let out = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();
    assert!(!out.diagnostics.has_errors(), "{:?}", out.diagnostics);
    let stub = fs::read_to_string(dir.path().join(".rogrid/stubs/state/server/Game.luau")).unwrap();
    assert!(
        stub.contains("read round: { read status: string }?"),
        "{stub}"
    );
    for (name, src) in [
        ("ServerScriptService/RoGrid/Game", server),
        ("ServerScriptService/RoGrid/Other", other),
        ("StarterPlayer/StarterPlayerScripts/RoGrid/main", client),
    ] {
        let compiled =
            fs::read_to_string(dir.path().join(format!(".rogrid/out/{name}.luau"))).unwrap();
        assert_eq!(compiled.lines().count(), src.lines().count(), "{compiled}");
        let parsed = rogrid_luau::parse(&compiled);
        assert!(!parsed.has_errors(), "{:?}\n{compiled}", parsed.errors);
        if src == server {
            assert!(
                compiled.contains("wallet[p].coins -= 1; S._hint(wallet, p)"),
                "{compiled}"
            );
            assert!(compiled.contains("S._hint(round)"));
            assert_eq!(compiled.matches("._hint(").count(), 2);
        } else if src == other {
            assert!(compiled.contains("S._hint(Game.wallet, p)"));
        } else {
            assert_eq!(compiled.matches("getRow().Label").count(), 2, "{compiled}");
            assert!(
                compiled.contains("S._live(label, \"Text\", function() return ("),
                "{compiled}"
            );
            assert!(compiled.contains("S._removed(function() return ("));
            assert!(compiled.contains("print(_rg_v().level)"));
            assert!(
                compiled.contains("print(_rg_v().level, _rg_v_"),
                "{compiled}"
            );
            assert!(compiled.contains("local observe = S._on"));
            assert!(compiled.contains("observe(function() return (Game.wallet.coins) end)"));
            assert!(compiled.contains("print(plot.level)"));
            assert!(compiled.contains("S._on(function() return (_rg_v().level)"));
        }
    }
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
        shop_stub.contains("data: { read featured: string }"),
        "{shop_stub}"
    );
}

#[test]
fn rejects_live_store_writes_entry_rebinding_and_lifted_varargs() {
    let dir = TempDir::new("state-expression-diagnostics");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname = \"signals\"\n",
    );
    write_file(
        &dir.path().join("src/server/Store.luau"),
        r#"local State = require("@rogrid/state")
local round = State.global({ status = "Lobby" })
local bids = State.dict({} :: {[string]: number})
round.status = State.live("Playing")
State.added(bids):Connect(function(k, v) v = 2 end)
State.added(bids):Once(function(k, v)
    local function bump() v += 1 end
end)
State.added(bids):Connect(function(k, v)
    do local v = 1 v += 1 end
    print(v)
end)
return { round = round, bids = bids }"#,
    );
    write_file(
        &dir.path().join("src/server/main.luau"),
        r#"local State = require("@rogrid/state")
local Store = require("./Store")
Store.round.status = State.live("Paused")
local alias = Store.round
alias.status = State.live("Playing")"#,
    );
    write_file(
        &dir.path().join("src/client/main.luau"),
        r#"local State = require("@rogrid/state")
local Store = require("@state/server/Store")
Store.round.status = State.live("Lobby")
local function bad(label, ...)
    label.Text = State.live(tostring(...))
    State.on(select(1, ...))
    State.added({ ... })
    State.removed(if true then (...) else {})
end
State.added(Store.bids):Once(function(_, v) v = 0 end)"#,
    );
    let out = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        ..Default::default()
    })
    .unwrap();
    let ds = out.diagnostics.items();
    for (code, message, count) in [
        (
            constants::DIAG_STATE_INVALID_LIVE,
            constants::STATE_LIVE_TARGET_ERROR,
            4,
        ),
        (
            constants::DIAG_STATE_INVALID_SIGNAL,
            constants::STATE_ENTRY_ASSIGNMENT_ERROR,
            3,
        ),
        (
            constants::DIAG_STATE_INVALID_LIVE,
            constants::STATE_VARARGS_ERROR,
            1,
        ),
        (
            constants::DIAG_STATE_INVALID_SIGNAL,
            constants::STATE_VARARGS_ERROR,
            3,
        ),
    ] {
        assert_eq!(
            ds.iter()
                .filter(|d| d.code == code && d.message == message)
                .count(),
            count,
            "{ds:?}"
        );
    }
    assert_eq!(ds.len(), 11, "{ds:?}");
}

#[test]
fn keeps_hint_boundaries_method_aliases_and_snapshot_read_scheduling() {
    let dir = TempDir::new("state-expression-rewrites");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname = \"signals\"\n",
    );
    write_file(
        &dir.path().join("src/server/Store.luau"),
        r#"--!strict
local State = require("@rogrid/state")
local round = State.global({ status = "Lobby" })
local plots = State.dict({} :: {[number]: number})
local other = State.dict({} :: {[number]: number})
local function run(part: Instance, p: Player, getKey: () -> number)
    local active = plots
    active = other
    active[p.UserId] = 4
    active = {}
    active[1] = 7
    plots[getKey()] = 3
    round.status = "Playing"
    (part :: BasePart).Name = "x"
    plots[1], other[1] = 1, 2;
    (part :: BasePart).Name = "y"
end
return { round = round, plots = plots, other = other, run = run }"#,
    );
    write_file(
        &dir.path().join("src/client/main.luau"),
        r#"--!strict
local State = require("@rogrid/state")
local Store = require("@state/server/Store")
local round = Store.round
local label = Instance.new("TextLabel")
local active = round
State.on(active.status):Connect(print)
active = { status = "Changed locally" }
local f; f = State.live; label.Text = f(round.status)
local observe; observe = State.on
observe(round.status):Connect(print)
require("@rogrid/state").on<<string>>(round.status):Connect(print)
State.on((function(...) return ... end)("ok")):Connect(print)"#,
    );
    let out = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();
    assert!(!out.diagnostics.has_errors(), "{:?}", out.diagnostics);
    let output = dir.path().join(".rogrid/out");
    let server = fs::read_to_string(output.join("ServerScriptService/RoGrid/Store.luau")).unwrap();
    let client =
        fs::read_to_string(output.join("StarterPlayer/StarterPlayerScripts/RoGrid/main.luau"))
            .unwrap();
    for text in [&server, &client] {
        let parsed = rogrid_luau::parse(text);
        assert!(!parsed.has_errors(), "{:?}\n{text}", parsed.errors);
    }
    assert!(server.contains("State._hint(round);\n"), "{server}");
    assert!(
        server
            .contains("local _rg_k = p.UserId; active[_rg_k] = 4; State._hint(active, _rg_k); end"),
        "{server}"
    );
    assert!(
        server.contains("State._hint(plots, 1); State._hint(other, 1);"),
        "{server}"
    );
    assert_eq!(server.matches("._hint(").count(), 4, "{server}");
    assert_eq!(server.matches("getKey()").count(), 1);
    assert!(
        client
            .contains("f = State._live; f(label, \"Text\", function() return (round.status) end)"),
        "{client}"
    );
    assert!(client.contains("observe = State._on"), "{client}");
    assert!(
        client.contains("State._on(function() return (active.status) end, true):Connect"),
        "{client}"
    );
    assert!(
        client.contains("observe(function() return (round.status) end):Connect"),
        "{client}"
    );
    assert!(
        client.contains("._on(function() return (round.status) end):Connect"),
        "{client}"
    );
}
