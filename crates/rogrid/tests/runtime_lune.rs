mod common;

use std::path::Path;
use std::process::Command;

use common::{TempDir, write_file};
use rogrid::compiler::{CompileOptions, compile};

fn require_lune() -> bool {
    let available = Command::new("lune")
        .arg("--version")
        .output()
        .is_ok_and(|out| out.status.success());
    if !available {
        let required =
            std::env::var_os("CI").is_some() || std::env::var_os("ROGRID_REQUIRE_LUNE").is_some();
        assert!(
            !required,
            "`lune` binary is required in CI (or when ROGRID_REQUIRE_LUNE is set) but was not found in PATH"
        );
        eprintln!("skipping Lune runtime test: `lune` binary not found in PATH");
    }
    available
}

const HARNESS_SOURCE: &str = include_str!("lune/harness.luau");

fn run_lune_script(project_root: &Path, script_body: &str) {
    write_file(&project_root.join("_harness.luau"), HARNESS_SOURCE);

    let script_path = project_root.join("_lune_test.luau");
    let full_script = format!(
        "local Harness = require(\"./_harness\")\n\
         local outDir = require(\"@lune/process\").args[1]\n\
         local world = Harness.new(outDir)\n\n\
         {script_body}\n"
    );
    write_file(&script_path, &full_script);

    let out_dir = project_root.join(".rogrid/out");
    let output = Command::new("lune")
        .arg("run")
        .arg(&script_path)
        .arg(&out_dir)
        .output()
        .expect("failed to execute `lune`");

    assert!(
        output.status.success(),
        "Lune runtime test failed (exit {:?}):\n--- stdout ---\n{}\n--- stderr ---\n{}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}

#[test]
fn lune_executes_net_remotes_validators_checks_and_s2c() {
    if !require_lune() {
        return;
    }

    let dir = TempDir::new("lune-net-e2e");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname = \"lune-net\"\n",
    );
    write_file(
        &dir.path().join("src/shared/Types.luau"),
        r#"--!strict
export type Order = {
	item: string,
	qty: number,
	note: string?,
}
return {}
"#,
    );
    write_file(
        &dir.path().join("src/server/Shop.luau"),
        r#"--!strict
local Net = require("@rogrid/net")
local Types = require("@shared/Types")
local Hud = require("@net/client/Hud")

local log: { string } = {}

local function maxTen(_player: Player, order: Types.Order): boolean
	return order.qty > 0 and order.qty <= 10
end

local buy = Net.remote({ check = maxTen }, function(player: Player, order: Types.Order): string
	local entry = player.Name .. ":" .. order.item .. "x" .. tostring(order.qty)
	table.insert(log, entry)
	return entry
end)

local tag = Net.remote(function(player: Player, tags: { string })
	table.insert(log, player.Name .. ":tags=" .. table.concat(tags, ","))
end)

local move = Net.remote({ unreliable = true }, function(player: Player, speed: number)
	table.insert(log, player.Name .. ":speed=" .. tostring(speed))
end)

local function announce(target: Player, msg: string)
	Hud.toast.fire(target, msg)
end

local function announceAll(msg: string)
	Hud.toast.fireAll(msg)
end

local function announceExcept(excluded: Player, msg: string)
	Hud.toast.fireExcept(excluded, msg)
end

return {
	buy = buy,
	tag = tag,
	move = move,
	announce = announce,
	announceAll = announceAll,
	announceExcept = announceExcept,
	log = log,
}
"#,
    );
    write_file(
        &dir.path().join("src/client/Hud.luau"),
        r#"--!strict
local Net = require("@rogrid/net")

local received: { string } = {}

local toast = Net.remote(function(msg: string)
	table.insert(received, msg)
end)

return {
	toast = toast,
	received = received,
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

    run_lune_script(
        dir.path(),
        r#"
local serverBoot = world.services.ServerScriptService.RoGrid:WaitForChild("_Boot")
world.server.require(serverBoot)

local alice, aliceClient = world.addPlayer("Alice", nil)
local bob, bobClient = world.addPlayer("Bob", nil)

local clientBoot = world.services.StarterPlayer.StarterPlayerScripts.RoGrid:WaitForChild("_Boot")
aliceClient.require(clientBoot)
bobClient.require(clientBoot)

local aliceShop = aliceClient.require(world.services.ReplicatedStorage.RoGrid._Net.server.Shop)
local serverShop = world.server.require(world.services.ServerScriptService.RoGrid.Shop)

-- 1. Valid request succeeds and returns exact result.
local receipt = aliceShop.buy({ item = "sword", qty = 3 })
assert(receipt == "Alice:swordx3", "unexpected receipt: " .. tostring(receipt))

-- Optional field works when provided.
local receipt2 = aliceShop.buy({ item = "shield", qty = 1, note = "gift" })
assert(receipt2 == "Alice:shieldx1")

-- 2. Runtime validators reject bad inputs (NaN, inf, unknown field, wrong type, extra arg).
local okNan = pcall(function()
	aliceShop.buy({ item = "sword", qty = 0 / 0 })
end)
assert(not okNan, "NaN qty should be rejected")

local okInf = pcall(function()
	aliceShop.buy({ item = "sword", qty = math.huge })
end)
assert(not okInf, "Inf qty should be rejected")

local okExtraField = pcall(function()
	aliceShop.buy({ item = "sword", qty = 1, hacked = true })
end)
assert(not okExtraField, "unknown record field should be rejected")

local okExtraArg = pcall(function()
	aliceShop.buy({ item = "sword", qty = 1 }, "unexpected")
end)
assert(not okExtraArg, "extra trailing argument should be rejected")

-- 3. Server `check` guard rejects qty > 10.
local okCheck = pcall(function()
	aliceShop.buy({ item = "sword", qty = 99 })
end)
assert(not okCheck, "check guard should reject qty > 10")

-- 4. Dense array event passes valid list and drops sparse/bad tables silently.
local beforeCount = #serverShop.log
aliceShop.tag({ "vip", "beta" })
assert(#serverShop.log == beforeCount + 1)
assert(serverShop.log[#serverShop.log] == "Alice:tags=vip,beta")

aliceShop.tag({ [1] = "a", [3] = "sparse" })
aliceShop.tag({ [1] = 123 })
assert(#serverShop.log == beforeCount + 1, "invalid array payloads must be dropped")

-- 5. Unreliable event passes finite number and drops NaN.
aliceShop.move(16)
assert(serverShop.log[#serverShop.log] == "Alice:speed=16")
aliceShop.move(0 / 0)
assert(serverShop.log[#serverShop.log] == "Alice:speed=16", "NaN speed must be dropped")

-- 6. Server -> Client `fire`, `fireAll`, `fireExcept`.
local aliceHud = aliceClient.require(world.services.StarterPlayer.StarterPlayerScripts.RoGrid.Hud)
local bobHud = bobClient.require(world.services.StarterPlayer.StarterPlayerScripts.RoGrid.Hud)

serverShop.announce(alice, "only-alice")
serverShop.announceAll("everyone")
serverShop.announceExcept(alice, "except-alice")

assert(#aliceHud.received == 2 and aliceHud.received[1] == "only-alice" and aliceHud.received[2] == "everyone")
assert(#bobHud.received == 2 and bobHud.received[1] == "everyone" and bobHud.received[2] == "except-alice")
"#,
    );
}

#[test]
fn lune_executes_state_replication_visibility_neutral_and_cleanup() {
    if !require_lune() {
        return;
    }

    let dir = TempDir::new("lune-state-e2e");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname = \"lune-state\"\n",
    );
    write_file(
        &dir.path().join("src/server/Rewards.luau"),
        r#"--!strict
return {
	grant = function(items: { string }, item: string)
		table.insert(items, item)
	end,
}
"#,
    );
    write_file(
        &dir.path().join("src/server/GameState.luau"),
        r#"--!strict
local State = require("@rogrid/state")
local Rewards = require("./Rewards")

local match = State.global({
	phase = "lobby",
	round = 1,
})

local intel = State.global({
	code = "red-secret",
}, { private = true })

local wallet = State.player({
	coins = 100,
	items = {} :: { string },
})

local badges = State.player({
	stars = 0,
}, { public = true })

local plots = State.dict({} :: { [string]: { owner: string, level: number } }, { public = true })
local secretDict = State.dict({} :: { [string]: { note: string } })

return {
	match = match,
	intel = intel,
	wallet = wallet,
	badges = badges,
	plots = plots,
	secretDict = secretDict,
	grantItem = function(player: Player, item: string)
		Rewards.grant(wallet.edit(player).items, item)
	end,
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

    run_lune_script(
        dir.path(),
        r#"
local stateServerBoot = world.services.ServerScriptService.RoGrid:WaitForChild("_Boot")
world.server.require(stateServerBoot)

local redTeam = world.makeTeam("Red")
local blueTeam = world.makeTeam("Blue")

local alice, aliceClient = world.addPlayer("Alice", redTeam)
local bob, bobClient = world.addPlayer("Bob", blueTeam)

local stateClientBoot = world.services.StarterPlayer.StarterPlayerScripts.RoGrid:WaitForChild("_Boot")
aliceClient.require(stateClientBoot)
bobClient.require(stateClientBoot)

local serverGame = world.server.require(world.services.ServerScriptService.RoGrid.GameState)
local aliceState = aliceClient.require(world.services.ReplicatedStorage.RoGrid._State.server.GameState)
local bobState = bobClient.require(world.services.ReplicatedStorage.RoGrid._State.server.GameState)

-- Initial Heartbeat delivers full snapshot to both clients.
world.stepHeartbeat()

assert(aliceState.match.phase == "lobby" and aliceState.match.round == 1)
assert(table.isfrozen(aliceState.match), "client state tables must be frozen")
assert(aliceState.wallet.coins == 100 and bobState.wallet.coins == 100)
assert(aliceState.intel == nil and bobState.intel == nil, "private global hidden initially")

-- 1. Reads return frozen real tables; writing outside `.edit()` throws loudly.
local frozenWallet = serverGame.wallet.get(alice)
assert(table.isfrozen(frozenWallet), "server .get() must return a frozen table")
local okBadMut = pcall(function()
	(frozenWallet :: any).coins = 999
end)
assert(not okBadMut, "mutating a frozen .get() table must fail loudly")

-- Private player state mutation & cross-module helper `table.insert` only updates that player.
local draft = serverGame.wallet.edit(alice)
draft.coins -= 25
serverGame.grantItem(alice, "Sword")
serverGame.match.edit().round = 2
world.stepHeartbeat()

assert(aliceState.wallet.coins == 75)
assert(#aliceState.wallet.items == 1 and aliceState.wallet.items[1] == "Sword")
assert(bobState.wallet.coins == 100)
assert(aliceState.match.round == 2 and bobState.match.round == 2)

-- Stale draft held past Heartbeat is frozen and rejects further writes loudly!
assert(table.isfrozen(draft), "draft must freeze after Heartbeat flush")
local okStaleMut = pcall(function()
	draft.coins = 1
end)
assert(not okStaleMut, "mutating a stale draft after Heartbeat must fail loudly")

-- Passing a shallow-frozen table to `.set()` and calling `.edit()` same frame thaws nested tables too.
local frozenNested = table.freeze({ "Shield" })
serverGame.wallet.set(alice, { coins = 80, items = frozenNested })
table.insert(serverGame.wallet.edit(alice).items, "Bow")
world.stepHeartbeat()
assert(aliceState.wallet.coins == 80 and #aliceState.wallet.items == 2 and aliceState.wallet.items[2] == "Bow")

-- 2. Team visibility + `player.Neutral` guard + explicit player-over-team precedence.
serverGame.intel.show(redTeam)
world.stepHeartbeat()
assert(aliceState.intel ~= nil and aliceState.intel.code == "red-secret")
assert(bobState.intel == nil)

-- Explicit player hide overrides team show!
serverGame.intel.hide(alice)
world.stepHeartbeat()
assert(aliceState.intel == nil, "explicit player hide must override team show")

-- Explicit player show overrides back, then Neutral revokes team-only visibility.
serverGame.intel.show(alice)
world.stepHeartbeat()
assert(aliceState.intel ~= nil and aliceState.intel.code == "red-secret")

serverGame.intel.hide(alice)
serverGame.intel.hide(redTeam)
world.stepHeartbeat()
serverGame.intel.show(redTeam)
-- Re-show alice via team only (clear explicit override by showing redTeam on a fresh key or check neutral):
serverGame.secretDict.set("k1", { note = "team-only" })
serverGame.secretDict.show("k1", redTeam)
world.stepHeartbeat()
assert(aliceState.secretDict["k1"] ~= nil and aliceState.secretDict["k1"].note == "team-only")

-- Flip Alice to Neutral while keeping `alice.Team == redTeam` (Roblox quirk):
-- Alice must immediately lose access to Red's team-only state via GetPropertyChangedSignal.
alice.Neutral = true
world.stepHeartbeat()
assert(aliceState.secretDict["k1"] == nil, "neutral player must not see team-private state")

-- 3. Dict create, `pairs(dict.all())`, per-key hide, edit, same-frame remove+set ACL reset, and delete.
serverGame.plots.set("p1", { owner = "Alice", level = 1 })
serverGame.plots.edit("p1").level = 2
serverGame.plots.hide("p1", bob)
local seenPlotCount = 0
for k, v in pairs(serverGame.plots.all()) do
	assert(k == "p1" and v.level == 2)
	seenPlotCount += 1
end
assert(seenPlotCount == 1, "pairs(dict.all()) must iterate natively")
world.stepHeartbeat()

assert(aliceState.plots["p1"] ~= nil and aliceState.plots["p1"].owner == "Alice" and aliceState.plots["p1"].level == 2)
assert(bobState.plots["p1"] == nil, "hidden dict key must not replicate to Bob")

-- Same-frame remove + set on private dict must NOT leak access to previous viewers!
serverGame.secretDict.set("k2", { note = "old-secret" })
serverGame.secretDict.show("k2", alice)
world.stepHeartbeat()
assert(aliceState.secretDict["k2"] ~= nil and aliceState.secretDict["k2"].note == "old-secret")

serverGame.secretDict.remove("k2")
serverGame.secretDict.set("k2", { note = "new-secret" })
world.stepHeartbeat()
assert(aliceState.secretDict["k2"] == nil, "same-frame remove+set must revoke previous viewers")

serverGame.plots.remove("p1")
world.stepHeartbeat()
assert(aliceState.plots["p1"] == nil)

-- 4. PlayerRemoving keeps server row alive synchronously for DataStore save hooks,
--    clears it on deferred flush, ignores late writes for departed players,
--    and removes leaving player from other clients' public state.
serverGame.badges.edit(bob).stars = 7
world.stepHeartbeat()
assert(aliceState.badges[bob] ~= nil and aliceState.badges[bob].stars == 7)

world.removePlayer(bob)
assert(serverGame.wallet.get(bob) ~= nil and serverGame.wallet.get(bob).coins == 100, "wallet must remain readable during synchronous PlayerRemoving")
assert(aliceState.badges[bob] == nil, "client removes leaving player from public player state")

world.flushDeferred()
assert(serverGame.wallet.get(bob) == nil, "wallet cleared after deferred cleanup")

-- Late write to departed player must be ignored (no memory leak).
serverGame.wallet.set(bob, { coins = 999, items = {} })
assert(serverGame.wallet.get(bob) == nil, "departed player write must not leak a row")
"#,
    );
}

#[test]
fn lune_executes_unified_net_and_state_boot_end_to_end() {
    if !require_lune() {
        return;
    }

    let dir = TempDir::new("lune-unified-boot");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname = \"unified-boot\"\n",
    );
    write_file(
        &dir.path().join("src/server/Shop.luau"),
        r#"--!strict
local Net = require("@rogrid/net")
local State = require("@rogrid/state")
local Hud = require("@net/client/Hud")

local wallet = State.player({ coins = 100 })

local buy = Net.remote(function(player: Player, cost: number): boolean
	if wallet.get(player).coins < cost then
		return false
	end
	wallet.edit(player).coins -= cost
	Hud.onBought.fire(player, cost)
	return true
end)

return {
	wallet = wallet,
	buy = buy,
}
"#,
    );
    write_file(
        &dir.path().join("src/client/Hud.luau"),
        r#"--!strict
local Net = require("@rogrid/net")

local receipts: { number } = {}

local onBought = Net.remote(function(cost: number)
	table.insert(receipts, cost)
end)

return {
	onBought = onBought,
	receipts = receipts,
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

    // Only unified `_Boot` scripts exist (no `_StateBoot` files).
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

    run_lune_script(
        dir.path(),
        r#"
-- Single unified server boot wires both Net remotes and State replication.
world.server.require(world.services.ServerScriptService.RoGrid:WaitForChild("_Boot"))

local alice, aliceClient = world.addPlayer("Alice", nil)

-- Single unified client boot starts State sync and connects S->C remotes.
aliceClient.require(world.services.StarterPlayer.StarterPlayerScripts.RoGrid:WaitForChild("_Boot"))

local aliceShop = aliceClient.require(world.services.ReplicatedStorage.RoGrid._Net.server.Shop)
local aliceState = aliceClient.require(world.services.ReplicatedStorage.RoGrid._State.server.Shop)
local aliceHud = aliceClient.require(world.services.StarterPlayer.StarterPlayerScripts.RoGrid.Hud)

world.stepHeartbeat()
assert(aliceState.wallet.coins == 100)

local ok = aliceShop.buy(40)
assert(ok == true)
assert(#aliceHud.receipts == 1 and aliceHud.receipts[1] == 40)

world.stepHeartbeat()
assert(aliceState.wallet.coins == 60)
"#,
    );
}

#[test]
fn lune_executes_state_watch_atomic_batches_cleanup_disconnect_and_isolation() {
    if !require_lune() {
        return;
    }

    let dir = TempDir::new("lune-state-watch");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname = \"lune-watch\"\n",
    );
    write_file(
        &dir.path().join("src/server/GameState.luau"),
        r#"--!strict
local State = require("@rogrid/state")

local match = State.global({ round = 1 })
local wallet = State.player({ coins = 100 })
local badges = State.player({ stars = 0 }, { public = true })

return {
	match = match,
	wallet = wallet,
	badges = badges,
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

    run_lune_script(
        dir.path(),
        r#"
world.server.require(world.services.ServerScriptService.RoGrid:WaitForChild("_Boot"))

local alice, aliceClient = world.addPlayer("Alice", nil)
local bob, bobClient = world.addPlayer("Bob", nil)

aliceClient.require(world.services.StarterPlayer.StarterPlayerScripts.RoGrid:WaitForChild("_Boot"))
bobClient.require(world.services.StarterPlayer.StarterPlayerScripts.RoGrid:WaitForChild("_Boot"))

local serverGame = world.server.require(world.services.ServerScriptService.RoGrid.GameState)
local aliceRuntime = aliceClient.require(world.services.ReplicatedStorage.RoGrid._StateRuntime)
local aliceState = aliceClient.require(world.services.ReplicatedStorage.RoGrid._State.server.GameState)

-- 1. Client state module proxy is read-only.
local okWrite = pcall(function()
	aliceState.match = { round = 999 }
end)
assert(not okWrite, "client state must reject direct writes")

-- 2. Single watcher reading both `match` and `wallet` runs immediately (before sync)
--    and tracks conditional dependencies cleanly.
local hudRuns = 0
local cleanups = 0
local lastText = ""

local hudConn = aliceRuntime.watch(function()
	hudRuns += 1
	if aliceState.match and aliceState.wallet then
		lastText = "R" .. tostring(aliceState.match.round) .. ":" .. tostring(aliceState.wallet.coins)
	else
		lastText = "loading"
	end
	return function()
		cleanups += 1
	end
end)

assert(hudConn.Connected == true)
assert(hudRuns == 1 and lastText == "loading" and cleanups == 0)

-- Initial Heartbeat delivers both `match` and `wallet` in one batch -> runs ONCE atomically!
world.stepHeartbeat()
assert(hudRuns == 2, "expected single atomic run on initial batch, got " .. tostring(hudRuns))
assert(cleanups == 1, "expected cleanup before re-run")
assert(lastText == "R1:100")

-- Mutate BOTH `match` and `wallet` in the same Heartbeat -> still runs ONCE with both new values!
serverGame.match.edit().round = 2
serverGame.wallet.edit(alice).coins = 250
world.stepHeartbeat()
assert(hudRuns == 3, "expected single atomic run on multi-store batch, got " .. tostring(hudRuns))
assert(lastText == "R2:250")

-- Mutate an UNRELATED store (`badges`) -> `hudConn` must NOT re-run!
serverGame.badges.edit(bob).stars = 5
world.stepHeartbeat()
assert(hudRuns == 3, "unrelated store update must not re-run watcher")

-- 3. Public player store watcher updates immediately when a player leaves.
local badgeCount = 0
local badgeConn = aliceRuntime.watch(function()
	badgeCount = 0
	if aliceState.badges then
		for _ in aliceState.badges do
			badgeCount += 1
		end
	end
end)
assert(badgeCount == 2)

world.removePlayer(bob)
assert(badgeCount == 1, "PlayerRemoving must notify watchers of public player stores")
badgeConn:Disconnect()

-- 4. Fault isolation & recovery: a buggy watcher logs an error without stopping sibling
--    watchers, keeps its tracked stores intact, and recovers on subsequent updates.
local shouldFail = false
local recoveredCoins = 0
local brokenConn = aliceRuntime.watch(function()
	if shouldFail then
		error("boom before reading state")
	end
	if aliceState.wallet then
		recoveredCoins = aliceState.wallet.coins
	end
end)

shouldFail = true
serverGame.wallet.edit(alice).coins = 300
world.stepHeartbeat()
assert(#world.spawnedErrors == 1, "expected broken watcher error to be reported")
assert(brokenConn.Connected == true)
assert(hudRuns == 4 and lastText == "R2:300", "sibling watcher must still update after another watcher errors")

shouldFail = false
serverGame.wallet.edit(alice).coins = 350
world.stepHeartbeat()
assert(recoveredCoins == 350, "watcher must keep subscriptions and recover after a transient error")
assert(hudRuns == 5 and lastText == "R2:350")
brokenConn:Disconnect()

-- 5. Disconnect runs final cleanup, flips Connected = false, and stops future runs.
hudConn:Disconnect()
assert(hudConn.Connected == false)
assert(cleanups == 5, "Disconnect must run final cleanup")

serverGame.wallet.edit(alice).coins = 999
world.stepHeartbeat()
assert(hudRuns == 5, "disconnected watcher must never re-run")
"#,
    );
}

#[test]
fn lune_fails_closed_when_declared_check_is_missing_at_runtime() {
    if !require_lune() {
        return;
    }

    let dir = TempDir::new("lune-check-fail-closed");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname = \"check-fail-closed\"\n",
    );
    write_file(
        &dir.path().join("src/server/Admin.luau"),
        r#"--!strict
local Net = require("@rogrid/net")

local Checks: { [string]: ((Player) -> boolean)? } = {}
local ran = false

-- Simulates a typo like `check = Checks.isAdmim` that evaluates to `nil` at runtime.
local nuke = Net.remote({ check = Checks.isAdmim :: any }, function(_player: Player)
	ran = true
end)

return {
	nuke = nuke,
	wasRan = function(): boolean
		return ran
	end,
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

    run_lune_script(
        dir.path(),
        r#"
world.server.require(world.services.ServerScriptService.RoGrid:WaitForChild("_Boot"))
assert(#world.spawnedErrors == 1, "expected missing runtime check to error at registration")
assert(string.find(tostring(world.spawnedErrors[1]), "declared `check`") ~= nil)

local _alice, aliceClient = world.addPlayer("Alice", nil)
local aliceAdmin = aliceClient.require(world.services.ReplicatedStorage.RoGrid._Net.server.Admin)
local serverAdmin = world.server.require(world.services.ServerScriptService.RoGrid.Admin)

-- Firing the remote must NOT run the unguarded handler.
aliceAdmin.nuke()
assert(serverAdmin.wasRan() == false, "handler with missing runtime check must never execute")
"#,
    );
}

#[test]
fn lune_executes_entrypoints_in_deterministic_boot_order_with_preload() {
    if !require_lune() {
        return;
    }

    let dir = TempDir::new("lune-entrypoints-e2e");
    write_file(
        &dir.path().join("rogrid.toml"),
        r#"
[project]
name = "entrypoints-e2e"

[places.arena]
groups = ["zeta", "alpha"]
"#,
    );
    write_file(
        &dir.path().join("src/shared/Trace.luau"),
        r#"--!strict
local log: { string } = {}
return {
	push = function(item: string)
		table.insert(log, item)
	end,
	all = function(): { string }
		return log
	end,
}
"#,
    );
    write_file(
        &dir.path().join("src/server/Game.luau"),
        r#"--!strict
local State = require("@rogrid/state")
local Trace = require("@shared/Trace")
Trace.push("module:Game")
return {
	match = State.global({ round = 1 }),
}
"#,
    );
    write_file(
        &dir.path().join("src/server/main.luau"),
        r#"--!strict
local Trace = require("@shared/Trace")
local Game = require("./Game")
Trace.push("main:root:round=" .. tostring(Game.match.get().round))
Game.match.edit().round = 2
"#,
    );
    write_file(
        &dir.path().join("groups/zeta/server/main.luau"),
        r#"--!strict
local Trace = require("@shared/Trace")
Trace.push("main:zeta")
if true then
	return
end
Trace.push("main:zeta:unreachable")
"#,
    );
    write_file(
        &dir.path().join("groups/alpha/server/main.luau"),
        r#"--!strict
local Trace = require("@shared/Trace")
Trace.push("main:alpha")
error("isolated alpha boom")
"#,
    );
    write_file(
        &dir.path().join("places/arena/server/main.luau"),
        r#"--!strict
local Trace = require("@shared/Trace")
local Game = require("@server/Game")
Trace.push("main:arena:round=" .. tostring(Game.match.get().round))
"#,
    );
    write_file(
        &dir.path().join("src/preload/Banner.luau"),
        r#"--!strict
local ran = false
return {
	mark = function()
		ran = true
	end,
	didRun = function(): boolean
		return ran
	end,
}
"#,
    );
    write_file(
        &dir.path().join("places/arena/preload/main.luau"),
        r#"--!strict
local Banner = require("@preload/Banner")
Banner.mark()
"#,
    );

    let out = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();
    assert!(!out.diagnostics.has_errors(), "{:?}", out.diagnostics);

    // Run Lune against `.rogrid/places/arena/out`.
    write_file(&dir.path().join("_harness.luau"), HARNESS_SOURCE);
    let script_path = dir.path().join("_lune_test.luau");
    write_file(
        &script_path,
        r#"local Harness = require("./_harness")
local outDir = require("@lune/process").args[1]
local world = Harness.new(outDir)

-- Boot server: BootPhase::Modules (`Game`) runs BEFORE BootPhase::Entrypoints
-- (`root` -> `zeta` -> `alpha` -> `arena`), early `return` exits cleanly, and
-- `alpha`'s error is isolated so `arena` still runs!
world.server.require(world.services.ServerScriptService.RoGrid:WaitForChild("_Boot"))
local trace = world.server.require(world.services.ReplicatedStorage.RoGrid.core.Trace).all()

assert(#trace == 5, "expected 5 trace entries, got " .. tostring(#trace))
assert(trace[1] == "module:Game", "got: " .. tostring(trace[1]))
assert(trace[2] == "main:root:round=1", "got: " .. tostring(trace[2]))
assert(trace[3] == "main:zeta", "got: " .. tostring(trace[3]))
assert(trace[4] == "main:alpha", "got: " .. tostring(trace[4]))
assert(trace[5] == "main:arena:round=2", "got: " .. tostring(trace[5]))
assert(#world.spawnedErrors == 1, "expected isolated alpha error")
assert(string.find(tostring(world.spawnedErrors[1]), "isolated alpha boom") ~= nil)

-- Boot preload on a client: waits for preload modules and executes `arena/preload/main.luau`.
local _alice, aliceClient = world.addPlayer("Alice", nil)
aliceClient.require(world.services.ReplicatedFirst.RoGrid:WaitForChild("_Boot"))
local banner = aliceClient.require(world.services.ReplicatedFirst.RoGrid.core.Banner)
assert(banner.didRun() == true, "preload entrypoint must run via ReplicatedFirst/_Boot")
"#,
    );

    let out_dir = dir.path().join(".rogrid/places/arena/out");
    let output = Command::new("lune")
        .arg("run")
        .arg(&script_path)
        .arg(&out_dir)
        .output()
        .expect("failed to execute `lune`");

    assert!(
        output.status.success(),
        "Lune multi-place entrypoints test failed (exit {:?}):\n--- stdout ---\n{}\n--- stderr ---\n{}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}
