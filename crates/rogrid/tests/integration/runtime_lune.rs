use std::path::Path;
use std::process::Command;

use crate::common::{TempDir, write_file};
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

const HARNESS_SOURCE: &str = include_str!("../lune/harness.luau");

fn run_lune_script(project_root: &Path, script_body: &str) {
    write_file(&project_root.join("_harness.luau"), HARNESS_SOURCE);

    let script_path = project_root.join("_lune_test.luau");
    let full_script = format!(
        "local Harness = require(\"./_harness\")\n\
         local outDir = require(\"@lune/process\").args[1]\n\
         local world = Harness.new(outDir)\n\n\
         {script_body}\nprint(\"ROGRID_TEST_COMPLETE\")\n"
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
        // Lune exits successfully if the main coroutine yields forever.
        output.status.success()
            && String::from_utf8_lossy(&output.stdout).contains("ROGRID_TEST_COMPLETE"),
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
aliceClient.boot(clientBoot)
bobClient.boot(clientBoot)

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
}, { public = false })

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
		Rewards.grant(wallet[player].items, item)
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
aliceClient.boot(stateClientBoot)
bobClient.boot(stateClientBoot)

local serverGame = world.server.require(world.services.ServerScriptService.RoGrid.GameState)
local aliceState = aliceClient.require(world.services.ReplicatedStorage.RoGrid._State.server.GameState)
local bobState = bobClient.require(world.services.ReplicatedStorage.RoGrid._State.server.GameState)

-- Capture raw wire batches sent to Alice to verify compact OP_SET snapshots vs minimal OP_EDIT diffs.
local aliceWireBatches = {}
local stateRemote = world.services.ReplicatedStorage.RoGridRemotes.RoGridState
stateRemote:_clientSignalFor(alice):Connect(function(batch)
	table.insert(aliceWireBatches, batch)
end)

-- Initial Heartbeat delivers full snapshot to both clients using raw OP_SET (1) tables (no per-field wrappers).
world.stepHeartbeat()

assert(#aliceWireBatches == 1, "expected single initial batch")
local foundRawWallet = false
for _, patch in aliceWireBatches[1] do
	if patch[1] == "@state/server/GameState:wallet" then
		assert(patch[2] == 1, "initial snapshot must use compact OP_SET (1), got " .. tostring(patch[2]))
		assert(type(patch[3]) == "table" and patch[3].coins == 100, "OP_SET payload must be raw table")
		foundRawWallet = true
	end
end
assert(foundRawWallet, "expected wallet snapshot in initial batch")

assert(aliceState.match.phase == "lobby" and aliceState.match.round == 1)
assert(table.isfrozen(aliceState.match), "client state tables must be frozen")
assert(aliceState.wallet.coins == 100 and bobState.wallet.coins == 100)
assert(aliceState.intel == nil and bobState.intel == nil, "private global hidden initially")

local State = world.server.require(world.services.ServerScriptService.RoGrid._StateServer)
assert(getmetatable(serverGame.match) == nil and getmetatable(serverGame.wallet[alice]) == nil)
assert(getmetatable(serverGame.plots) == nil and getmetatable(serverGame.wallet[alice].items) == nil)
assert(not pcall(function() aliceState.wallet.coins = 0 end))
assert(not pcall(function() table.insert(aliceState.wallet.items, "oops") end))

-- Private player state mutation & cross-module helper `table.insert` only updates that player.
local draft = serverGame.wallet[alice]
draft.coins -= 25
serverGame.grantItem(alice, "Sword")
serverGame.match.round = 2
world.stepHeartbeat()

-- Incremental edit still sends minimal OP_EDIT (3) with only changed fields (e.g. `round` only on `match`).
local foundMatchEdit = false
for _, patch in aliceWireBatches[2] do
	if patch[1] == "@state/server/GameState:match" then
		assert(patch[2] == 3, "incremental edit must use OP_EDIT (3), got " .. tostring(patch[2]))
		assert(#patch[3] == 1 and patch[3][1][1] == "round" and patch[3][1][3] == 2)
		foundMatchEdit = true
	end
end
assert(foundMatchEdit, "expected minimal OP_EDIT for match.round")

assert(aliceState.wallet.coins == 75)
assert(#aliceState.wallet.items == 1 and aliceState.wallet.items[1] == "Sword")
assert(bobState.wallet.coins == 100)
assert(aliceState.match.round == 2 and bobState.match.round == 2)

-- References retained by other modules stay live across frames.
draft.coins = 1
world.stepHeartbeat()
assert(aliceState.wallet.coins == 1)
local callerItems = { "Shield" }
local callerData = { coins = 80, items = callerItems }
serverGame.wallet[alice] = callerData
assert(serverGame.wallet[alice] == callerData)
world.stepHeartbeat()
local before = aliceState.wallet
callerData.coins = 999
world.stepHeartbeat()
assert(before.coins == 80 and aliceState.wallet.coins == 999)
assert(before.items == aliceState.wallet.items, "unchanged branches must share identity")
table.insert(callerItems, "Bow")
world.stepHeartbeat()
assert(#aliceState.wallet.items == 2 and #before.items == 1)

-- 2. Player-only show/hide + `.viewers()` + direct Team.PlayerAdded/PlayerRemoved wiring.
assert(#State.viewers(serverGame.intel) == 0, "private global starts with 0 viewers")
assert(#State.viewers(serverGame.match) == 2, "public global starts with all online players")

-- Connect Roblox Team events directly to `.show` / `.hide` (zero override ambiguity!):
State.show(serverGame.intel, redTeam:GetPlayers())
local connAdd = redTeam.PlayerAdded:Connect(function(p) State.show(serverGame.intel, p) end)
local connRem = redTeam.PlayerRemoved:Connect(function(p) State.hide(serverGame.intel, p) end)
world.stepHeartbeat()
assert(aliceState.intel ~= nil and aliceState.intel.code == "red-secret")
assert(bobState.intel == nil)
local intelViewers = State.viewers(serverGame.intel)
assert(table.isfrozen(intelViewers) and #intelViewers == 1 and intelViewers[1] == alice)

-- Bob joins Red -> automatically receives intel via Team.PlayerAdded.
world.setPlayerTeam(bob, redTeam)
world.stepHeartbeat()
assert(bobState.intel ~= nil and bobState.intel.code == "red-secret")
assert(#State.viewers(serverGame.intel) == 2)

-- Alice leaves Red -> automatically loses intel via Team.PlayerRemoved.
world.setPlayerTeam(alice, blueTeam)
world.stepHeartbeat()
assert(aliceState.intel == nil)
assert(#State.viewers(serverGame.intel) == 1 and State.viewers(serverGame.intel)[1] == bob)

-- Hide always removes; show always adds (last call wins, no order surprises).
connAdd:Disconnect()
connRem:Disconnect()
State.hide(serverGame.intel, bob)
State.show(serverGame.intel, alice)
world.stepHeartbeat()
assert(bobState.intel == nil and aliceState.intel ~= nil)
assert(#State.viewers(serverGame.intel) == 1 and State.viewers(serverGame.intel)[1] == alice)

-- Public global `.hide()` removes from `.viewers()` and `.show()` restores.
State.hide(serverGame.match, bob)
world.stepHeartbeat()
assert(bobState.match == nil)
assert(#State.viewers(serverGame.match) == 1 and State.viewers(serverGame.match)[1] == alice)
State.show(serverGame.match, bob)
world.stepHeartbeat()
assert(bobState.match ~= nil and bobState.match.round == 2)
assert(#State.viewers(serverGame.match) == 2)

-- Passing a Team directly to `.show()` now fails loudly.
local okTeamTarget = pcall(function()
	State.show(serverGame.intel, redTeam)
end)
assert(not okTeamTarget, "Team is no longer a valid ViewerTarget")

-- Dict `.viewers(key)` returns `{}` for missing keys, allowed players for private, non-hidden for public.
assert(#State.viewers(serverGame.plots, "missing") == 0)
serverGame.secretDict["k1"] = { note = "alice-only" }
State.show(serverGame.secretDict, "k1", { alice })
world.stepHeartbeat()
assert(aliceState.secretDict["k1"] ~= nil and aliceState.secretDict["k1"].note == "alice-only")
assert(#State.viewers(serverGame.secretDict, "k1") == 1 and State.viewers(serverGame.secretDict, "k1")[1] == alice)

-- 3. Dict create, `pairs(plots)`, per-key hide, edit, same-frame remove+set ACL reset, and delete.
serverGame.plots["p1"] = { owner = "Alice", level = 1 }
serverGame.plots["p1"].level = 2
State.hide(serverGame.plots, "p1", bob)
local seenPlotCount = 0
for k, v in pairs(serverGame.plots) do
	assert(k == "p1" and v.level == 2)
	seenPlotCount += 1
end
assert(seenPlotCount == 1, "pairs(plots) must iterate natively")
world.stepHeartbeat()

assert(aliceState.plots["p1"] ~= nil and aliceState.plots["p1"].owner == "Alice" and aliceState.plots["p1"].level == 2)
assert(bobState.plots["p1"] == nil, "hidden dict key must not replicate to Bob")

-- Same-frame remove + set on private dict must NOT leak access to previous viewers,
-- even when the replacement value is deeply equal to the removed value!
serverGame.secretDict["k2"] = { note = "old-secret" }
State.show(serverGame.secretDict, "k2", alice)
world.stepHeartbeat()
assert(aliceState.secretDict["k2"] ~= nil and aliceState.secretDict["k2"].note == "old-secret")

serverGame.secretDict["k2"] = nil
serverGame.secretDict["k2"] = { note = "old-secret" }
world.stepHeartbeat()
assert(aliceState.secretDict["k2"] == nil, "same-frame remove+equal-set must revoke previous viewers")

-- Same-frame clear + equal-set on private dict must also revoke previous viewers!
serverGame.secretDict["k3"] = { note = "clear-secret" }
State.show(serverGame.secretDict, "k3", alice)
world.stepHeartbeat()
assert(aliceState.secretDict["k3"] ~= nil and aliceState.secretDict["k3"].note == "clear-secret")

table.clear(serverGame.secretDict)
serverGame.secretDict["k3"] = { note = "clear-secret" }
world.stepHeartbeat()
assert(aliceState.secretDict["k3"] == nil, "same-frame clear+equal-set must revoke previous viewers")

-- Same-frame remove + equal-set on public dict must clear old hide overrides!
serverGame.plots["p2"] = { owner = "Alice", level = 1 }
State.hide(serverGame.plots, "p2", bob)
world.stepHeartbeat()
assert(bobState.plots["p2"] == nil)

serverGame.plots["p2"] = nil
serverGame.plots["p2"] = { owner = "Alice", level = 1 }
world.stepHeartbeat()
assert(bobState.plots["p2"] ~= nil and bobState.plots["p2"].owner == "Alice", "same-frame remove+equal-set must clear old hides on public dict")

serverGame.plots["p1"] = nil
world.stepHeartbeat()
assert(aliceState.plots["p1"] == nil)

-- 4. PlayerRemoving keeps server row alive synchronously for DataStore save hooks,
--    clears it on deferred flush, ignores late writes for departed players,
--    and removes leaving player from other clients' public state.
serverGame.badges[bob].stars = 7
world.stepHeartbeat()
assert(aliceState.badges[bob] ~= nil and aliceState.badges[bob].stars == 7)

world.removePlayer(bob)
assert(serverGame.wallet[bob] ~= nil and serverGame.wallet[bob].coins == 100, "wallet must remain readable during synchronous PlayerRemoving")
assert(aliceState.badges[bob] == nil, "client removes leaving player from public player state")

world.flushDeferred()
assert(serverGame.wallet[bob] == nil, "wallet cleared after deferred cleanup")

-- Late write to departed player must be ignored (no memory leak).
serverGame.wallet[bob] = { coins = 999, items = {} }
world.stepHeartbeat()
assert(serverGame.wallet[bob] == nil, "departed player write must not leak a row")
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
	if wallet[player].coins < cost then
		return false
	end
	wallet[player].coins -= cost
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
aliceClient.boot(world.services.StarterPlayer.StarterPlayerScripts.RoGrid:WaitForChild("_Boot"))

local aliceShop = aliceClient.require(world.services.ReplicatedStorage.RoGrid._Net.server.Shop)
local aliceState = aliceClient.require(world.services.ReplicatedStorage.RoGrid._State.server.Shop)
local aliceHud = aliceClient.require(world.services.StarterPlayer.StarterPlayerScripts.RoGrid.Hud)

world.stepHeartbeat()
assert(aliceState.wallet.coins == 100)

local ok
world.failNextFireClient(alice)
assert(coroutine.resume(coroutine.create(function() ok = aliceShop.buy(40) end)))
world.stepHeartbeat()
assert(ok == nil and #aliceHud.receipts == 0, "queued replies wait for recovery")
world.stepHeartbeat()
assert(ok == true and aliceState.wallet.coins == 60)
assert(#aliceHud.receipts == 1 and aliceHud.receipts[1] == 40)

world.stepHeartbeat()
assert(aliceState.wallet.coins == 60)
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
local function isAlive(_player: Player): boolean
	return true
end
local ran = false

-- Simulates a typo like `check = Checks.isAdmim` that evaluates to `nil` at runtime.
local nuke = Net.remote({ check = Checks.isAdmim }, function(_player: Player)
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
    write_file(
        &dir.path().join("src/server/AdminList.luau"),
        r#"--!strict
local Net = require("@rogrid/net")

local Checks: { [string]: ((Player) -> boolean)? } = {}
local function isAlive(_player: Player): boolean
	return true
end
local ran = false

-- Simulates a trailing nil in a check list (`{ isAlive, Checks.isAdmim }`) that Luau shrinks to 1 element.
local nukeList = Net.remote({ check = { isAlive, Checks.isAdmim } }, function(_player: Player)
	ran = true
end)

return {
	nukeList = nukeList,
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
assert(#world.spawnedErrors == 2, "expected both missing runtime checks to error at registration, got " .. tostring(#world.spawnedErrors))
assert(string.find(tostring(world.spawnedErrors[1]), "declared `check`") ~= nil)
assert(string.find(tostring(world.spawnedErrors[2]), "declared `check`") ~= nil)

local _alice, aliceClient = world.addPlayer("Alice", nil)
local aliceAdmin = aliceClient.require(world.services.ReplicatedStorage.RoGrid._Net.server.Admin)
local serverAdmin = world.server.require(world.services.ServerScriptService.RoGrid.Admin)
local aliceAdminList = aliceClient.require(world.services.ReplicatedStorage.RoGrid._Net.server.AdminList)
local serverAdminList = world.server.require(world.services.ServerScriptService.RoGrid.AdminList)

-- Firing either remote must NOT run the unguarded handler.
aliceAdmin.nuke()
aliceAdminList.nukeList()
assert(serverAdmin.wasRan() == false, "handler with missing single check must never execute")
assert(serverAdminList.wasRan() == false, "handler with trailing nil check in list must never execute")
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
Trace.push("main:root:round=" .. tostring(Game.match.round))
Game.match.round = 2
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
Trace.push("main:arena:round=" .. tostring(Game.match.round))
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

#[test]
fn lune_state_late_registered_store_does_not_drop_other_stores_updates() {
    let dir = TempDir::new("lune_state_late_store");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname = \"LateStoreGame\"\n",
    );
    write_file(
        &dir.path().join("src/server/Economy.luau"),
        r#"--!strict
local State = require("@rogrid/state")

local wallet = State.player({
	coins = 100,
})

local secret = State.global({
	code = "alpha",
})

local teamIntel = State.global({
	plan = "push-mid",
}, { public = false })

return {
	wallet = wallet,
	secret = secret,
	teamIntel = teamIntel,
}
"#,
    );
    write_file(
        &dir.path().join("src/server/Quests.luau"),
        r#"--!strict
local State = require("@rogrid/state")

local board = State.global({
	active = "Find Gems",
})

local progress = State.player({
	done = 0,
})

return {
	board = board,
	progress = progress,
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
local StateRuntime = world.server.require(world.services.ServerScriptService.RoGrid._StateServer)
StateRuntime._rogridStartServer(0)

local redTeam = world.makeTeam("Red")
local blueTeam = world.makeTeam("Blue")

-- Load and register Economy first (simulating fast module), before players subscribe.
local economyServer = world.server.require(world.services.ServerScriptService.RoGrid.Economy)
StateRuntime._rogridRegister("@state/server/Economy:wallet", economyServer.wallet)
StateRuntime._rogridRegister("@state/server/Economy:secret", economyServer.secret)
StateRuntime._rogridRegister("@state/server/Economy:teamIntel", economyServer.teamIntel)

local alice, aliceClient = world.addPlayer("Alice", redTeam)
StateRuntime.show(economyServer.teamIntel, alice)
local stateClientBoot = world.services.StarterPlayer.StarterPlayerScripts.RoGrid:WaitForChild("_Boot")
aliceClient.boot(stateClientBoot)

local aliceEconomy = aliceClient.require(world.services.ReplicatedStorage.RoGrid._State.server.Economy)
local aliceQuests = aliceClient.require(world.services.ReplicatedStorage.RoGrid._State.server.Quests)

-- Initial Heartbeat delivers Economy to Alice; Quests hasn't registered on server yet.
world.stepHeartbeat()
assert(aliceEconomy.wallet.coins == 100)
assert(aliceEconomy.secret ~= nil and aliceEconomy.secret.code == "alpha")
assert(aliceEconomy.teamIntel ~= nil and aliceEconomy.teamIntel.plan == "push-mid")
assert(aliceQuests.board == nil and aliceQuests.progress == nil)

-- Same frame: mutate Economy, hide secret & teamIntel from Alice,
-- load & register late Quests module, AND join a brand-new player Bob.
economyServer.wallet[alice].coins = 500
StateRuntime.hide(economyServer.secret, alice)
StateRuntime.hide(economyServer.teamIntel, alice)

local questsServer = world.server.require(world.services.ServerScriptService.RoGrid.Quests)
StateRuntime._rogridRegister("@state/server/Quests:board", questsServer.board)
StateRuntime._rogridRegister("@state/server/Quests:progress", questsServer.progress)
questsServer.progress[alice].done = 3

local bob, bobClient = world.addPlayer("Bob", blueTeam)
bobClient.boot(stateClientBoot)
local bobEconomy = bobClient.require(world.services.ReplicatedStorage.RoGrid._State.server.Economy)
local bobQuests = bobClient.require(world.services.ReplicatedStorage.RoGrid._State.server.Quests)

world.stepHeartbeat()

-- Alice gets late-registered Quests (including same-frame edit) AND all Economy changes!
assert(aliceQuests.board ~= nil and aliceQuests.board.active == "Find Gems", "Alice must receive late Quests board")
assert(aliceQuests.progress ~= nil and aliceQuests.progress.done == 3, "Alice must receive late Quests progress")
assert(aliceEconomy.wallet.coins == 500, "late store registration must not drop Alice's wallet update")
assert(aliceEconomy.secret == nil, "late store registration must not leak hidden secret store")
assert(aliceEconomy.teamIntel == nil, "late store registration must not skip Alice's team change")

-- Bob (new subscriber on the same frame) gets clean initial snapshots of both stores.
assert(bobEconomy.wallet.coins == 100)
assert(bobEconomy.secret ~= nil and bobEconomy.secret.code == "alpha")
assert(bobEconomy.teamIntel == nil)
assert(bobQuests.board ~= nil and bobQuests.board.active == "Find Gems")
assert(bobQuests.progress ~= nil and bobQuests.progress.done == 0)
"#,
    );
}

#[test]
fn lune_state_handles_lifo_player_added_held_references_and_fireclient_recovery() {
    let dir = TempDir::new("lune-state-hardening");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname = \"lune-state-hardening\"\n",
    );
    write_file(
        &dir.path().join("src/server/Wallet.luau"),
        r#"--!strict
local State = require("@rogrid/state")

export type WalletData = {
	coins: number,
	meta: { level: number, nested: { tag: string } },
}

local wallet = State.player({
	coins = 10,
	meta = { level = 1, nested = { tag = "init" } },
} :: WalletData)

return {
	wallet = wallet,
}
"#,
    );
    write_file(
        &dir.path().join("src/server/main.luau"),
        r#"--!strict
local Players = game:GetService("Players")
local Wallet = require("./Wallet")

-- Registered AFTER _rogridStartServer: under real Roblox LIFO firing order, this
-- callback runs BEFORE RoGrid's own PlayerAdded listener!
Players.PlayerAdded:Connect(function(player: Player)
	Wallet.wallet[player].coins += 40
end)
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
assert(#world.spawnedErrors == 0, "server boot errored: " .. tostring(world.spawnedErrors[1]))

local walletServer = world.server.require(world.services.ServerScriptService.RoGrid.Wallet)
local clientBoot = world.services.StarterPlayer.StarterPlayerScripts.RoGrid:WaitForChild("_Boot")

-- 1. LIFO PlayerAdded: user listener in server/main.luau runs BEFORE RoGrid's listener
--    and calls `wallet[player].coins += 40` -> must lazy-init to 10 + 40 = 50 without crashing!
local alice, aliceClient = world.addPlayer("Alice", nil)
assert(walletServer.wallet[alice].coins == 50, "LIFO PlayerAdded edit must work via lazy init")

local held = walletServer.wallet[alice]
held.coins = 75
local inner = { tag = "v1" }
held.meta = table.freeze({ level = 2, nested = inner })
world.stepHeartbeat()
inner.tag = "v2"
assert(walletServer.wallet[alice] == held)

-- 4. Simulated FireClient failure must automatically recover on the next Heartbeat.
aliceClient.boot(clientBoot)
local aliceWallet = aliceClient.require(world.services.ReplicatedStorage.RoGrid._State.server.Wallet)
world.stepHeartbeat()
assert(aliceWallet.wallet ~= nil and aliceWallet.wallet.coins == 75 and aliceWallet.wallet.meta.nested.tag == "v2")

-- Fail the next FireClient delivery to Alice while mutating `coins`.
world.failNextFireClient(alice)
walletServer.wallet[alice].coins = 123
world.stepHeartbeat()
assert(aliceWallet.wallet.coins == 75, "failed FireClient should not have delivered 123 yet")

-- On the very next Heartbeat (even with no further edits), recovery sends a full snapshot!
world.stepHeartbeat()
assert(aliceWallet.wallet.coins == 123, "automatic FireClient recovery must deliver 123 on next Heartbeat")
"#,
    );
}

#[test]
fn lune_net_and_state_causal_ordering_and_rpc_edge_cases() {
    let dir = TempDir::new("lune-net-state-ordering");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname = \"causal-order\"\n",
    );
    write_file(
        &dir.path().join("src/client/Hud.luau"),
        r#"--!strict
local Net = require("@rogrid/net")
local ShopState = require("@state/server/Shop")

export type BoughtPayload = {
	item: string,
	tag: string,
}

local log: { { kind: string, coins: number, item: string, tag: string } } = {}

local onBought = Net.remote(function(payload: BoughtPayload)
	local coins = if ShopState.wallet ~= nil then ShopState.wallet.coins else -1
	table.insert(log, {
		kind = "onBought",
		coins = coins,
		item = payload.item,
		tag = payload.tag,
	})
end)

return {
	onBought = onBought,
	log = log,
}
"#,
    );
    write_file(
        &dir.path().join("src/server/Shop.luau"),
        r#"--!strict
local Net = require("@rogrid/net")
local State = require("@rogrid/state")
local Hud = require("@net/client/Hud")

local wallet = State.player({
	coins = 100,
	purchases = 0,
})

local function allowPositive(_player: Player, price: number): boolean
	return price > 0
end

local buy = Net.remote({ check = allowPositive }, function(player: Player, price: number): boolean
	local w = wallet[player]
	if w.coins < price then
		return false
	end
	w.coins -= price
	local payload = { item = "sword", tag = "original" }
	Hud.onBought.fire(player, payload)
	-- Mutating payload after `fire` must NOT affect queued delivery, and `w` must stay writable!
	payload.tag = "mutated_after_fire"
	w.purchases += 1
	return true
end)

local pingCoins = Net.remote(function(player: Player): number
	return wallet[player].coins
end)

local multiNil = Net.remote(function(_player: Player): (string?, string, number?)
	return nil, "ok", nil
end)

local editThenThrow = Net.remote(function(player: Player): boolean
	wallet[player].coins -= 7
	error("intentional server boom")
end)

return {
	wallet = wallet,
	buy = buy,
	pingCoins = pingCoins,
	multiNil = multiNil,
	editThenThrow = editThenThrow,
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
assert(#world.spawnedErrors == 0, "server boot errored: " .. tostring(world.spawnedErrors[1]))

local clientBoot = world.services.StarterPlayer.StarterPlayerScripts.RoGrid:WaitForChild("_Boot")

-- 1. Frame-1 startup RPC: Alice boots and immediately calls `Shop.buy(10)` BEFORE any Heartbeat.
local alice, aliceClient = world.addPlayer("Alice", nil)
aliceClient.boot(clientBoot)
local aliceShopNet = aliceClient.require(world.services.ReplicatedStorage.RoGrid._Net.server.Shop)
local aliceShopState = aliceClient.require(world.services.ReplicatedStorage.RoGrid._State.server.Shop)
local aliceHud = aliceClient.require(world.services.StarterPlayer.StarterPlayerScripts.RoGrid.Hud)

local buyResult = nil
local coinsRightAfterBuy = nil
local purchasesRightAfterBuy = nil
local hudLenRightAfterBuy = nil

local buyCo = coroutine.create(function()
	buyResult = aliceShopNet.buy(10)
	coinsRightAfterBuy = aliceShopState.wallet.coins
	purchasesRightAfterBuy = aliceShopState.wallet.purchases
	hudLenRightAfterBuy = #aliceHud.log
end)
local okStart, startErr = coroutine.resume(buyCo)
assert(okStart, tostring(startErr))
-- Because state is pending (initial subscribe + dirty wallet), reply waits for Heartbeat.
assert(buyResult == nil, "buy should wait for Heartbeat state flush")

world.stepHeartbeat()

-- Client sees: (a) state updated to 90 coins & 1 purchase (draft stayed writable across fire!),
-- (b) onBought ran BEFORE buy returned and ALREADY saw coins == 90 with deep-copied tag == "original",
-- (c) buy returned true and saw coins == 90 & purchases == 1 & onBought already recorded!
assert(buyResult == true, "expected buy to return true")
assert(coinsRightAfterBuy == 90, "expected coins == 90 immediately after buy(), got " .. tostring(coinsRightAfterBuy))
assert(purchasesRightAfterBuy == 1, "draft must stay writable after Hud.onBought.fire")
assert(hudLenRightAfterBuy == 1, "onBought must run BEFORE buy() returns")
assert(aliceHud.log[1].coins == 90, "onBought handler must see updated coins == 90, got " .. tostring(aliceHud.log[1].coins))
assert(aliceHud.log[1].tag == "original", "queued S2C payload must be deep-copied at fire() time")

-- 2. Fast path: when no state is dirty, read-only RPC returns immediately without Heartbeat!
local immediateCoins = aliceShopNet.pingCoins()
assert(immediateCoins == 90, "fast-path read-only RPC must return immediately")

-- 3. Multiple return values with interior & trailing nils are preserved accurately.
local r1, r2, r3
local multi = coroutine.create(function() r1, r2, r3 = aliceShopNet.multiNil() end)
assert(coroutine.resume(multi))
assert(coroutine.status(multi) == "suspended", "second call shares the frame's causal flush")
world.stepHeartbeat()
assert(coroutine.status(multi) == "dead")
assert(r1 == nil and r2 == "ok" and r3 == nil, "nil-preserving multi-return failed")

-- 4. Validation failure & failed check deliver clean client errors (never hang).
local badArgOk, badArgErr = pcall(function()
	aliceShopNet.buy("not-a-number")
end)
assert(not badArgOk and string.find(tostring(badArgErr), "invalid arguments", 1, true) ~= nil, "expected validation error, got: " .. tostring(badArgErr))

world.stepHeartbeat()
local badCheckOk, badCheckErr = pcall(function()
	aliceShopNet.buy(-5)
end)
assert(not badCheckOk and string.find(tostring(badCheckErr), "check failed", 1, true) ~= nil, "expected check error, got: " .. tostring(badCheckErr))

-- 5. Handler error AFTER state edit: state still commits first, and Release mode hides raw server errors.
local errReceived = nil
local coinsOnError = nil
local errCo = coroutine.create(function()
	local ok, err = pcall(function()
		aliceShopNet.editThenThrow()
	end)
	assert(not ok, "expected editThenThrow to error")
	errReceived = tostring(err)
	coinsOnError = aliceShopState.wallet.coins
end)
assert(coroutine.resume(errCo))
world.stepHeartbeat()
assert(errReceived ~= nil and string.find(errReceived, "internal server error", 1, true) ~= nil, "expected generic release error, got: " .. tostring(errReceived))
assert(string.find(errReceived, "intentional server boom", 1, true) == nil, "release mode must not leak raw server error message: " .. tostring(errReceived))
assert(coinsOnError == 83, "state edited before server error must still be applied before error arrives")

-- 6. Unserializable/failing FireClient on success reply triggers fallback error reply (never hangs).
world.failNextFireClient(alice)
local failReplyOk, failReplyErr = pcall(function()
	return aliceShopNet.pingCoins()
end)
assert(not failReplyOk and string.find(tostring(failReplyErr), "failed to send response", 1, true) ~= nil, "expected fallback error reply, got: " .. tostring(failReplyErr))

-- 7. Cancelled client coroutine awaiting a queued reply does not error or leak when Heartbeat drains.
local cancelCo = coroutine.create(function()
	aliceShopNet.buy(5)
end)
assert(coroutine.resume(cancelCo))
assert(coroutine.status(cancelCo) == "suspended")
coroutine.close(cancelCo)
world.stepHeartbeat()
assert(#world.spawnedErrors == 0, "cancelled awaiting coroutine must not produce spawned errors: " .. tostring(world.spawnedErrors[1]))
assert(aliceShopState.wallet.coins == 78, "server state edit from buy(5) still replicated cleanly")
"#,
    );

    // 8. In Dev mode (`rogrid dev`), full server error strings are forwarded to the client for debugging.
    let dev_out = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: Some(dir.path().to_path_buf()),
        emit_mode: rogrid::compiler::EmitMode::Dev,
    })
    .unwrap();
    assert!(
        !dev_out.diagnostics.has_errors(),
        "{:?}",
        dev_out.diagnostics
    );
    let dev_script = r#"
local serverBoot = world.services.ServerScriptService.RoGrid:WaitForChild("_Boot")
world.server.require(serverBoot)
local clientBoot = world.services.StarterPlayer.StarterPlayerScripts.RoGrid:WaitForChild("_Boot")
local alice, aliceClient = world.addPlayer("Alice", nil)
aliceClient.boot(clientBoot)
local aliceShopNet = aliceClient.require(world.services.ReplicatedStorage.RoGrid._Net.server.Shop)
world.stepHeartbeat()

local errReceived: string? = nil
local co = coroutine.create(function()
	local ok, err = pcall(function()
		aliceShopNet.editThenThrow()
	end)
	assert(not ok, "expected editThenThrow to error")
	errReceived = tostring(err)
end)
assert(coroutine.resume(co))
world.stepHeartbeat()
assert(errReceived ~= nil)
local grid = world.services.ServerScriptService.RoGrid
local root = world.services.ReplicatedStorage.RoGrid
if not world.server.game:GetService("RunService"):IsStudio() then
	assert(errReceived:find("internal server error",1,true))
	assert(not grid._Inspector.Live and not root._InspectorLog)
else
	assert(errReceived:find("intentional server boom",1,true),errReceived)
	local bridge = assert(grid._Inspector.Live, "server recorder did not start")
	assert(not bridge:GetAttribute("BuildMixed"))
	local read = bridge.Read
	local _,seq,encoded = read:Invoke(0,true)
	assert(seq==1 and encoded, "missing startup history")
	local http = world.server.game:GetService("HttpService")
	local enum = require("@lune/roblox").Enum
	assert(root._InspectorLog, "Studio relay not installed")
	aliceClient.log:_fire("client warning",enum.MessageType.MessageWarning)
	world.server.log:_fire("Stack Begin",enum.MessageType.MessageInfo)
	world.server.log:_fire("server warning",enum.MessageType.MessageWarning)
	world.advance(1)
	aliceClient.heartbeat:_fire()
	world.stepHeartbeat()
	local _,latest,raw=read:Invoke(1,false)
	assert(latest>1 and raw,"missing bridge batch")
	local batch=http:JSONDecode(raw)
	local seen={}
	for _,record in batch.records do
		seen[record.kind]=true
		if record.kind=="remote" then
			assert(record.outcome=="handler_error" and record.reason:find("intentional server boom",1,true),raw)
			assert(record.actor.id==alice.UserId and record.args and #record.args==0,raw)
		elseif record.kind=="log" then
			assert(record.message~="Stack Begin")
			seen[record.side]=true
			if record.side=="client" then assert(record.player.name=="Alice") end
		end
	end
	assert(seen.remote and seen.server and seen.client and seen.store and seen.row and seen.snapshot_end,raw)

	-- Direct sends still throw, and a queued request still gets its fallback reply.
	local hud = world.server.require(root._Net.client.Hud)
	world.failNextFireClient(alice)
	local ok, err = pcall(hud.onBought.fire, alice, {item="sword",tag="direct"})
	assert(not ok and tostring(err):find("Simulated FireClient",1,true),tostring(err))
	local reply = world.services.ReplicatedStorage.RoGridRemotes["@net/server/Shop:pingCoins"]
	local fire = reply.FireClient
	local failed = false
	reply.FireClient = function(self, player, id, success, ...)
		if success then
			failed = true
			error("queued FireClient failure")
		end
		fire(self, player, id, success, ...)
	end
	world.server.require(grid.Shop).wallet[alice].coins -= 1
	local fallback
	local pending = coroutine.create(function()
		local success, msg = pcall(aliceShopNet.pingCoins)
		assert(not success)
		fallback = tostring(msg)
	end)
	assert(coroutine.resume(pending))
	assert(not failed and coroutine.status(pending) == "suspended")
	world.stepHeartbeat()
	assert(failed and fallback and fallback:find("failed to send response",1,true),tostring(fallback))
	hud.onBought.fire({alice,alice}, {item="sword",tag="duplicates"})
	world.advance(1)
	world.stepHeartbeat()
	local _,after,sendBatch = read:Invoke(latest,false)
	local sends, unique = {}, false
	for _,record in http:JSONDecode(sendBatch).records do
		if record.outcome == "ok" and record.wire == "@net/client/Hud:onBought" then
			assert(record.target.count == 1 and #record.target.players == 1, sendBatch)
			unique = true
		elseif record.outcome == "send_error" then
			sends[record.wire] = record.queued
		end
	end
	assert(unique,sendBatch)
	assert(sends["@net/client/Hud:onBought"] == false and sends["@net/server/Shop:pingCoins"] == true,sendBatch)
	latest = after
	world.close()
	local final=false
	for i=latest,latest+5 do
		local _,_,last=read:Invoke(i,false)
		if last and http:JSONDecode(last).final then final=true break end
	end
	assert(final,"BindToClose did not seal final")
end
"#;
    run_lune_script(dir.path(), dev_script);
    run_lune_script(
        dir.path(),
        &format!("world = Harness.new(outDir,false)\n{dev_script}"),
    );
}

#[test]
fn lune_hardening_poison_pill_bad_viewer_list_hide_recovery_and_throwing_check() {
    let dir = TempDir::new("lune-security-hardening");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname = \"hardening\"\n",
    );
    write_file(
        &dir.path().join("src/server/Game.luau"),
        r#"--!strict
local Net = require("@rogrid/net")
local State = require("@rogrid/state")

local secret = State.global({ code = "alpha" })
local healthy = State.global({ tick = 1 })
local fragile = State.global({ payload = { count = 0 } })

local function throwingCheck(_player: Player, _x: number): boolean
	error("check exploded")
end

local reqWithThrowingCheck = Net.remote({ check = throwingCheck }, function(_player: Player, x: number): number
	return x + 1
end)

local evWithThrowingCheck = Net.remote({ check = throwingCheck }, function(_player: Player, _x: number)
	healthy.tick = 999
end)

local ping = Net.remote(function(_player: Player): number
	return healthy.tick
end)

return {
	secret = secret,
	healthy = healthy,
	fragile = fragile,
	reqWithThrowingCheck = reqWithThrowingCheck,
	evWithThrowingCheck = evWithThrowingCheck,
	ping = ping,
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
assert(#world.spawnedErrors == 0, "server boot errored: " .. tostring(world.spawnedErrors[1]))

local gameServer = world.server.require(world.services.ServerScriptService.RoGrid.Game)
local State = world.server.require(world.services.ServerScriptService.RoGrid._StateServer)
local clientBoot = world.services.StarterPlayer.StarterPlayerScripts.RoGrid:WaitForChild("_Boot")

local alice, aliceClient = world.addPlayer("Alice", nil)
local bob, bobClient = world.addPlayer("Bob", nil)
aliceClient.boot(clientBoot)
bobClient.boot(clientBoot)

local aliceState = aliceClient.require(world.services.ReplicatedStorage.RoGrid._State.server.Game)
local bobState = bobClient.require(world.services.ReplicatedStorage.RoGrid._State.server.Game)
local aliceNet = aliceClient.require(world.services.ReplicatedStorage.RoGrid._Net.server.Game)

world.stepHeartbeat()
assert(aliceState.secret.code == "alpha" and bobState.secret.code == "alpha")
assert(aliceState.healthy.tick == 1)

-- 1. Throwing `check` on a request must reply with an error (never hang) and fail closed on events.
local reqOk, reqErr = pcall(function()
	return aliceNet.reqWithThrowingCheck(5)
end)
assert(not reqOk and string.find(tostring(reqErr), "check failed", 1, true) ~= nil, "expected check failure error, got: " .. tostring(reqErr))
aliceNet.evWithThrowingCheck(5)
world.stepHeartbeat()
assert(aliceState.healthy.tick == 1, "throwing event check must fail closed")

-- 2. Partial bad list on `hide` must not partially mutate earlier valid players.
local badListOk = pcall(function()
	State.hide(gameServer.secret, { alice, "not-a-player" })
end)
assert(not badListOk, "expected bad viewer list to error")
gameServer.secret.code = "beta"
world.stepHeartbeat()
assert(aliceState.secret ~= nil and aliceState.secret.code == "beta", "alice must remain visible after failed hide() call")

-- 3. Failed FireClient delivery right after `hide()` must remove the hidden store on recovery!
world.failNextFireClient(alice)
State.hide(gameServer.secret, alice)
world.stepHeartbeat()
assert(aliceState.secret ~= nil and aliceState.secret.code == "beta", "failed hide delivery should not have reached alice yet")
world.stepHeartbeat()
assert(aliceState.secret == nil, "recovery snapshot must remove hidden global store from alice")
assert(bobState.secret ~= nil and bobState.secret.code == "beta", "bob still sees global store")

-- 4. Poison pill (table with a locked metatable) must NOT freeze other stores or RPC replies!
local locked = setmetatable({ bad = true }, { __metatable = "locked" })
local fragileDraft = gameServer.fragile
fragileDraft.payload = locked
gameServer.healthy.tick = 42

local pingResult: number? = nil
local pingCo = coroutine.create(function()
	pingResult = aliceNet.ping()
end)
assert(coroutine.resume(pingCo))
world.stepHeartbeat()

assert(aliceState.healthy.tick == 42, "healthy store must keep replicating despite locked-metatable poison pill")
assert(pingResult == 42, "RPC replies must still flush despite poison pill, got: " .. tostring(pingResult))

-- 5. A cyclic table must be quarantined without breaking subsequent frames.
local cyc: { [string]: unknown } = {}
cyc.self = cyc
local fragileDraft2 = gameServer.fragile
fragileDraft2.payload = cyc
gameServer.healthy.tick = 43
world.stepHeartbeat()
assert(aliceState.healthy.tick == 43, "healthy store must replicate even if another store inserts a cyclic table")
"#,
    );
}

fn state_world(files: &[(&str, &str)], script: &str) {
    if !require_lune() {
        return;
    }
    let dir = TempDir::new("state-world");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname = \"state-world\"\n",
    );
    for (path, source) in files {
        write_file(&dir.path().join(format!("src/{path}.luau")), source);
    }
    let out = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();
    assert!(!out.diagnostics.has_errors(), "{:?}", out.diagnostics);
    run_lune_script(dir.path(), script);
}

#[test]
fn lune_state_boot_waits_for_empty_envelope_and_survives_failed_and_yielding_modules() {
    state_world(
        &[
            (
                "server/Secrets",
                r#"local S = require("@rogrid/state")
return { code = S.global({secret = 42}, {public = false}) }"#,
            ),
            (
                "server/Broken",
                r#"local S = require("@rogrid/state")
error("broken module")
return { broken = S.global({value = 1}) }"#,
            ),
            (
                "server/Slow",
                r#"local S = require("@rogrid/state")
coroutine.yield()
return { slow = S.global({value = 2}) }"#,
            ),
            ("client/Log", "return {}"),
            (
                "client/main",
                r#"local log = require("./Log")
local Secrets = require("@state/server/Secrets")
assert(Secrets.code == nil)
log.started = true"#,
            ),
            (
                "preload/main",
                r#"game:GetService("Players").LocalPlayer.Name = "Preloaded""#,
            ),
        ],
        r#"
local server = world.services.ServerScriptService.RoGrid
world.server.require(server._Boot)
local alice, client = world.addPlayer("Alice")
local ui = world.services.StarterPlayer.StarterPlayerScripts.RoGrid
client.boot(world.services.ReplicatedFirst.RoGrid._Boot)
assert(alice.Name == "Preloaded")
local log = client.require(ui.Log)
local boot = client.boot(ui._Boot)
local received = 0
world.services.ReplicatedStorage.RoGridRemotes.RoGridState:_clientSignalFor(alice):Connect(function(batch, initial)
	assert(initial and #batch == 0)
	received += 1
end)
world.stepHeartbeat()
assert(not log.started and coroutine.status(boot) == "suspended" and received == 0)
assert(#world.warnings == 1 and string.find(world.warnings[1], "broken module", 1, true))
world.runNextTimeout()
assert(not log.started and coroutine.status(boot) == "suspended", "client must wait through server fallback")
world.stepHeartbeat()
assert(log.started and received == 1 and coroutine.status(boot) == "dead")
world.runNextTimeout()
assert(#world.warnings == 2, "client timed out before fallback snapshot")
assert(string.find(world.warnings[2], "timed out", 1, true))
assert(#world.spawnedErrors == 0, tostring(world.spawnedErrors[1]))
"#,
    );
    state_world(
        &[
            (
                "server/Secret",
                r#"local S = require("@rogrid/state")
return { secret = S.player(nil :: number?) }"#,
            ),
            (
                "client/main",
                r#"game:GetService("Players").LocalPlayer.Name = "Ready""#,
            ),
        ],
        r#"
world.server.require(world.services.ServerScriptService.RoGrid._Boot)
local player, client = world.addPlayer("Waiting")
client.boot(world.services.StarterPlayer.StarterPlayerScripts.RoGrid._Boot)
assert(player.Name == "Waiting")
world.stepHeartbeat()
assert(player.Name == "Ready" and #world.warnings == 0)
"#,
    );
    state_world(
        &[(
            "client/main",
            r#"local State = require("@rogrid/state")
local player = game:GetService("Players").LocalPlayer
local status = "Ready"
player.Name = State.live(status)"#,
        )],
        r#"
local player, client = world.addPlayer("Waiting")
client.boot(world.services.StarterPlayer.StarterPlayerScripts.RoGrid._Boot)
assert(player.Name == "Ready" and #world.spawnedErrors == 0)
"#,
    );
}

#[test]
fn lune_reactive_lifetimes_live_rows_waiters_errors_and_server_cascades() {
    state_world(
        &[
            (
                "server/Game",
                r#"local S = require("@rogrid/state")
local round = S.global({status = "Lobby", time = 3, derived = 0})
local plots = S.dict({} :: {[string]: {level: number}}, {public = true})
local saves = S.player(nil :: {coins: number}?)
local stats = {}
plots.A = {level = 1}
S.on(round.time):Connect(function(value) round.derived = value * 2 end)
S.added(saves):Connect(function(p, data)
	local coins = Instance.new("IntValue")
	coins.Value = S.live(data.coins)
	stats[p] = coins
end)
S.removed(saves):Connect(function(p, last)
	stats[p]:Destroy()
	stats[p] = nil
	stats.last = last.coins
end)
return {round = round, plots = plots, saves = saves, stats = stats}"#,
            ),
            ("client/Log", "return {}"),
            (
                "client/main",
                r#"local S = require("@rogrid/state")
local Game = require("@state/server/Game")
local log = require("./Log")
log.first = Game.round.status
log.changes = {}
log.adds = 0
log.gets = 0
log.removals = {}
log.search = Instance.new("TextBox")
log.label = Instance.new("TextLabel")
log.search.Text = "Lobby"
local tab = true
local function getRow()
	log.gets += 1
	return {Label = log.label}
end
getRow().Label.Text = S.live(Game.round.status)
log.label.Visible = S.live(tab and log.search.Text == Game.round.status)
log.toggle = function() tab = not tab end
log.rebind = function()
	log.label.Text = S.live(log.search.Text)
end
log.conn = S.on(Game.round.status):Connect(function(value, previous)
	table.insert(log.changes, {value,previous, Game.round.derived})
end)
S.on(Game.round.status):Once(function() error("isolated listener") end)
S.added(Game.plots):Connect(function(k, plot)
	log.adds += 1
	local row = Instance.new("IntValue")
	row.Value = S.live(plot.level)
	log[k] = row
	log.read = function() return plot.level end
end)
S.added(Game.plots):Once(function(_, v)
	log.once = function() return v.level end
end)
S.removed(Game.plots):Connect(function(k, last)
	table.insert(log.removals,{k,last.level})
	log[k]:Destroy()
end)
local function named(k,v) log.named = {k, v.level} end
S.added(Game.plots):Once(named)
log.firstKey, log.firstPlot = S.added(Game.plots):Wait()
log.waitKey, log.lastPlot = S.removed(Game.plots):Wait()"#,
            ),
        ],
        r#"
local server = world.services.ServerScriptService.RoGrid
world.server.require(server._Boot)
local Game = world.server.require(server.Game)
local S = world.server.require(server._StateServer)
local alice, client = world.addPlayer("Alice")
local ui = world.services.StarterPlayer.StarterPlayerScripts.RoGrid
local log = client.require(ui.Log)
local State = client.require(world.services.ReplicatedStorage.RoGrid._StateClient)
local view = client.require(world.services.ReplicatedStorage.RoGrid._State.server.Game)
client.boot(ui._Boot)
assert(log.first == nil)
local data = {coins = 20}
Game.saves[alice] = data
world.stepHeartbeat()
assert(#world.spawnedErrors == 0, tostring(world.spawnedErrors[1]))
assert(log.first == "Lobby" and log.label.Text == "Lobby" and log.gets == 1)
assert(#log.changes == 0 and log.adds == 1 and #log.removals == 0)
assert(log.A.Value == 1 and log.named[1] == "A" and log.named[2] == 1)
assert(log.firstKey == "A" and log.firstPlot.level == 1)
assert(Game.stats[alice].Value == 20)
local original = log.A
log.label.Text = "manual"
log.label.Parent = ui
log.label.Parent = nil
log.toggle()
client.render()
assert(log.label.Visible == false and log.label.Text == "manual")
log.toggle()
log.search.Text = "Other"
client.render()
assert(log.label.Visible == false)
log.search.Text = "Lobby"
client.render()
assert(log.label.Visible == true)
local nan = 0/0
local nanChanges = 0
local nanConn = State._on(function() return nan end, true):Connect(function() nanChanges += 1 end)
client.render()
client.render()
assert(nanChanges == 0)
nanConn:Disconnect()
local between = State._on(function() return view.round.time end)
Game.round.time = 2
data.coins += 5
Game.plots.A.level += 1
world.stepHeartbeat()
assert(Game.stats[alice].Value == 25)
local caughtUp = false
between:Once(function(v, prev) caughtUp = v == 2 and prev == 3 end)
assert(not caughtUp)
world.flushDeferred()
assert(caughtUp)
assert(view.round.derived == 4 and #log.changes == 0)
assert(original.Value == 2 and log.read() == 2 and log.once() == 2)
assert(log.label.Text == "manual", "unchanged binding must skip writes")
Game.plots.A = {level = 9}
Game.round.status = "Playing"
Game.round.time = 1
world.stepHeartbeat()
assert(log.label.Text == "Playing" and log.gets == 1)
assert(#log.changes == 1 and log.changes[1][1] == "Playing" and log.changes[1][2] == "Lobby" and log.changes[1][3] == 2)
assert(log.adds == 1 and log.read() == 9 and log.once() == 9)
assert(#world.warnings == 1, tostring(world.warnings[1]))
log.rebind()
assert(log.label.Text == "Lobby")
log.conn:Disconnect()
assert(not log.conn.Connected)
Game.round.status = "Done"
S.hide(Game.plots, "A", alice)
world.stepHeartbeat()
assert(log.label.Text == "Lobby" and #log.changes == 1)
assert(#log.removals == 1 and log.removals[1][2] == 9)
assert(log.waitKey == "A" and log.lastPlot.level == 9 and log.read() == 9)
log.label:Destroy()
log.search.Text = "New"
S.show(Game.plots, "A", alice)
Game.plots.A.level = 10
world.stepHeartbeat()
client.render()
assert(log.label.Text == "Lobby" and original.Value == 9)
assert(log.adds == 2 and log.A.Value == 10)
Game.plots.A = nil
world.stepHeartbeat()
assert(#log.removals == 2 and log.removals[2][2] == 10)
local value = 0
local signal = State._on(function() return value end, true)
value = 1
local fired = 0
local once = signal:Once(function(v, prev) assert(v == 1 and prev == 0) fired += 1 end)
assert(fired == 0)
client.render()
assert(fired == 1 and not once.Connected)
local got, old
assert(coroutine.resume(coroutine.create(function() got, old = signal:Wait() end)))
value = 2
client.render()
assert(got == 2 and old == 1)
local attempts = 0
local broken = State._on(function() attempts += 1 error("bad getter") end, true):Connect(function() end)
client.render()
client.render()
assert(attempts == 3 and #world.warnings == 2)
broken:Disconnect()
local yielding = State._on(function() coroutine.yield() end, true):Connect(function() end)
assert(not yielding.Connected and #world.warnings == 3)
world.removePlayer(alice)
assert(Game.saves[alice] == data)
world.flushDeferred()
world.stepHeartbeat()
assert(Game.saves[alice] == nil and Game.stats.last == 25 and Game.stats[alice] == nil)
assert(#world.spawnedErrors == 0, tostring(world.spawnedErrors[1]))
"#,
    );
}

#[test]
fn lune_random_raw_table_mutations_preserve_snapshots_and_reset_private_grants() {
    state_world(
        &[(
            "server/Data",
            r#"local S = require("@rogrid/state")
local inventory = S.global({items = {} :: {number}, nested = {price = 0, enabled = false}})
local plots = S.dict({} :: {[number]: {score: number}}, {public = true})
local private = S.dict({} :: {[string]: {value: number}})
return {inventory = inventory, plots = plots, private = private}"#,
        )],
        r#"
local root = world.services.ServerScriptService.RoGrid
world.server.require(root._Boot)
local state = world.server.require(root._StateServer)
local data = world.server.require(root.Data)
local alice, client = world.addPlayer("Alice")
client.boot(world.services.StarterPlayer.StarterPlayerScripts.RoGrid._Boot)
local view = client.require(world.services.ReplicatedStorage.RoGrid._State.server.Data)
local items, nested = data.inventory.items, data.inventory.nested
data.private.A = {value = 1}
state.show(data.private, "A", alice)
world.stepHeartbeat()
assert(view.private.A.value == 1)
data.private.A = {value = 2}
assert(#state.viewers(data.private, "A") == 0)
world.stepHeartbeat()
assert(view.private.A == nil)
-- A malformed replacement cannot send an old owner's row to a new viewer.
local bob, other = world.addPlayer("Bob")
other.boot(world.services.StarterPlayer.StarterPlayerScripts.RoGrid._Boot)
local otherView = other.require(world.services.ReplicatedStorage.RoGrid._State.server.Data)
world.stepHeartbeat()
data.private.A = {value = function() end}
state.show(data.private, "A", bob)
world.stepHeartbeat()
assert(otherView.private.A == nil and #world.warnings == 1)
table.clear(world.warnings)
data.private.A.value = 3
world.stepHeartbeat()
assert(otherView.private.A.value == 3)
math.randomseed(1547)
for step = 1, 600 do
	local before = view.inventory
	local oldPrice = before.nested.price
	for _ = 1, math.random(1, 8) do
		local key, op = math.random(1, 20), math.random(1, 11)
		if op == 1 then table.insert(items, key)
		elseif op == 2 and #items > 0 then table.remove(items, math.random(1, #items))
		elseif op == 3 then table.sort(items)
		elseif op == 4 then table.clear(items)
		elseif op == 5 then nested.price += key
		elseif op == 6 then nested.enabled = not nested.enabled
		elseif op == 7 then data.plots[key] = { score = step }
		elseif op == 8 then data.plots[key] = nil
		elseif op == 9 then table.clear(data.plots)
		elseif op == 10 and data.plots[key] then data.plots[key].score += 1
		else data.plots[key] = {score = 0} end
	end
	world.stepHeartbeat()
	assert(before.nested.price == oldPrice)
	assert(view.inventory.nested.price == nested.price and view.inventory.nested.enabled == nested.enabled)
	assert(table.isfrozen(view.inventory.items) and #view.inventory.items == #items)
	for i, item in items do assert(view.inventory.items[i] == item) end
	for k, plot in data.plots do assert(view.plots[k].score == plot.score) end
	for k, plot in view.plots do assert(data.plots[k].score == plot.score) end
end
assert(#world.warnings == 0 and #world.spawnedErrors == 0)
"#,
    );
}

#[test]
fn lune_large_dictionary_prioritizes_hints_and_resumes_background_comparisons() {
    state_world(
        &[(
            "server/Lots",
            r#"local S = require("@rogrid/state")
local lots = S.dict({} :: {[number]: {score: number}})
local small = S.global({ count = 0 })
local function change(id: number)
	local row = lots[id]
	if row then lots[id].score = 4 end
end
local function computed(p, key)
	lots[p.UserId].score = 3
	lots[key()].score = 2
end
return {lots = lots, small = small, change = change, computed = computed}"#,
        )],
        r#"
local root = world.services.ServerScriptService.RoGrid
world.server.require(root._Boot)
local S = world.server.require(root._StateServer)
local data = world.server.require(root.Lots)
local held = data.lots
for i = 1, 100000 do held[i] = { score = 1 } end
local player, client = world.addPlayer("Alice")
S.show(held, 100000, player)
S.show(held, 99999, player)
player.UserId = 99998
S.show(held, player.UserId, player)
client.boot(world.services.StarterPlayer.StarterPlayerScripts.RoGrid._Boot)
local view = client.require(world.services.ReplicatedStorage.RoGrid._State.server.Lots)
world.stepHeartbeat()
assert(view.lots[100000].score == 1 and view.lots[99999].score == 1)
-- Advance the clock by a whole second at every budget check. Hinted
-- writes must still win when the background scan only visits one row.
local ticks = 0
world.setClock(function() ticks += 1 return ticks end)
data.change(100000)
local reads, samples = 0, 0
local memberReads = 0
local owner = setmetatable({}, { __index = function()
    memberReads += 1
    return player.UserId
end })
data.computed(owner, function() reads += 1 return 99999 end)
data.small.count = 1
S._live(player, "Name", function() samples += 1 return tostring(samples) end)
world.stepHeartbeat()
assert(view.lots[100000].score == 4 and view.lots[99999].score == 1 and ticks > 1)
assert(view.lots[99998].score == 3 and reads == 1 and memberReads == 1, "computed key must be evaluated once")
assert(samples == 2, "property-only live binding must not trigger cascades")
world.stepHeartbeat()
assert(view.small.count == 1, "paused dictionary starved the next store")
assert(view.lots[99999].score == 1, "dynamic key forced a full map scan")
-- Resume after deleting the saved cursor. No invalid next key or skipped rows.
held[2] = nil
world.setClock(function() return 0 end)
world.stepHeartbeat()
assert(view.lots[99999].score == 2)
held[99999] = nil
held[100001] = { score = 3 }
world.stepHeartbeat()
assert(view.lots[99999] == nil and view.lots[100001] == nil)
assert(#world.warnings == 0 and #world.spawnedErrors == 0)
"#,
    );
}

#[test]
fn lune_primitive_grants_and_hidden_nested_entry_lifetimes() {
    state_world(
        &[
            (
                "server/Vault",
                r#"local State = require("@rogrid/state")
local vault = State.global({ codes = {} :: { [string]: number } })
local bids = State.dict({} :: { [string]: number })
local function bid(p: Player)
    bids.x = 5; State.show(bids, "x", p); bids.x = 6
end
local function reset()
    bids.x = nil
    bids.x = 9
end
return { vault = vault, bids = bids, bid = bid, reset = reset }"#,
            ),
            (
                "client/Log",
                "return { reads = {}, removed = {}, added = 0 }",
            ),
            (
                "client/main",
                r#"local State = require("@rogrid/state")
local Vault = require("@state/server/Vault")
local log = require("./Log")
State.added(Vault.vault.codes):Connect(function(k, v)
    log.added += 1
    log.reads[k] = function() return v end
end)
State.removed(Vault.vault.codes):Connect(function(k, v)
    log.removed[k] = v
end)"#,
            ),
        ],
        r#"
local root = world.services.ServerScriptService.RoGrid
world.server.require(root._Boot)
local S, data = world.server.require(root._StateServer), world.server.require(root.Vault)
local p, client = world.addPlayer("Bidder")
local ui = world.services.StarterPlayer.StarterPlayerScripts.RoGrid
local log = client.require(ui.Log)
local view = client.require(world.services.ReplicatedStorage.RoGrid._State.server.Vault)
data.vault.codes.a, data.vault.codes.b = 1, 2
data.bid(p)
client.boot(ui._Boot)
world.stepHeartbeat()
assert(S.viewers(data.bids, "x")[1] == p and view.bids.x == 6)
assert(log.added == 2 and log.reads.a() == 1 and log.reads.b() == 2)
data.bids.x = 7
data.vault.codes.a = 3
world.stepHeartbeat()
assert(view.bids.x == 7 and log.reads.a() == 3)
data.reset()
S.hide(data.vault, p)
world.stepHeartbeat()
assert(view.bids.x == nil and #S.viewers(data.bids, "x") == 0)
assert(view.vault == nil and log.removed.a == 3 and log.removed.b == 2)
assert(log.reads.a() == 3 and log.reads.b() == 2)
S.show(data.vault, p)
world.stepHeartbeat()
assert(log.added == 4 and #world.spawnedErrors == 0)
"#,
    );
}

#[test]
fn lune_added_finishes_each_map_pass_before_mutating_callbacks() {
    state_world(
        &[(
            "server/Bids",
            r#"local State = require("@rogrid/state")
local bids = State.dict({} :: {[string]: number})
local counts = {}
for i = 1, 64 do bids["start" .. i] = 1 end
State.added(bids):Connect(function(k, v)
    counts[k] = (counts[k] or 0) + 1
    if v == 1 then
        for i = 1, 8 do bids[k .. ":" .. i] = 2 end
    end
end)
return { bids = bids, counts = counts }"#,
        )],
        r#"
local root = world.services.ServerScriptService.RoGrid
world.server.require(root._Boot)
local data = world.server.require(root.Bids)
-- New keys were absent from the initial comparison and arrive on the next step.
for i = 1, 64 do
    assert(data.counts["start" .. i] == 1)
    assert(data.counts["start" .. i .. ":1"] == nil)
end
world.stepHeartbeat()
for i = 1, 64 do data.bids["later" .. i] = 1 end
world.stepHeartbeat()
world.stepHeartbeat()
local count = 0
for k in data.bids do
    count += 1
    assert(data.counts[k] == 1, k .. " fired " .. tostring(data.counts[k]) .. " times")
end
assert(count == 2 * 64 * 9)
assert(#world.warnings == 0 and #world.spawnedErrors == 0)
"#,
    );
}

#[test]
fn lune_server_observations_are_frozen_and_allow_local_values() {
    state_world(
        &[(
            "server/Watch",
            r#"local State = require("@rogrid/state")
local round = State.global({ status = "Lobby" })
local part = Instance.new("Part")
round.status = "Playing"
(part :: BasePart).Name = "x"
return { round = round, part = part }"#,
        )],
        r#"
local root = world.services.ServerScriptService.RoGrid
world.server.require(root._Boot)
local S = world.server.require(root._StateServer)
local data = world.server.require(root.Watch)
assert(data.part.Name == "x")
local observed = { nested = { count = 1 }, fn = function() return "ok" end,
    co = coroutine.running(), handle = newproxy(false), bytes = buffer.create(2) }
local changes = {}
S._on(function() return observed end):Connect(function(new, prev)
    assert(table.isfrozen(new) and table.isfrozen(prev))
    assert(table.isfrozen(new.nested) and table.isfrozen(prev.nested))
    assert(not pcall(function() new.nested.count = 0 end))
    assert(not pcall(function() prev.fn = nil end))
    assert(new.fn() == "ok" and prev.fn == observed.fn)
    table.insert(changes, {new.nested.count, prev.nested.count})
end)
for i = 2, 3 do
    observed.nested.count = i
    world.stepHeartbeat()
    assert(#changes == i - 1 and changes[i - 1][1] == i and changes[i - 1][2] == i - 1, tostring(world.warnings[1]))
end
local reads = 0
local ok, err = pcall(S._live, {}, "Name", function() reads += 1 return "oops" end)
assert(not ok and string.find(tostring(err), "RoGrid: State.live target must be an Instance", 1, true))
world.stepHeartbeat()
assert(reads == 0 and #world.warnings == 0 and #world.spawnedErrors == 0)
-- The same values remain illegal in replicated data.
data.round.status = observed.fn
world.stepHeartbeat()
assert(#world.warnings == 1 and string.find(world.warnings[1], "unsupported state value", 1, true))
"#,
    );
}

#[test]
fn lune_on_reconnect_resets_idle_workers_and_render_reentry_preserves_listener_order() {
    state_world(
        &[(
            "server/Store",
            r#"local State = require("@rogrid/state")
return { round = State.global({ n = 0 }) }"#,
        )],
        r#"
local root = world.services.ServerScriptService.RoGrid
world.server.require(root._Boot)
local round = world.server.require(root.Store).round
local p, client = world.addPlayer("Alice")
client.boot(world.services.StarterPlayer.StarterPlayerScripts.RoGrid._Boot)
local S = client.require(world.services.ReplicatedStorage.RoGrid._StateClient)
local view = client.require(world.services.ReplicatedStorage.RoGrid._State.server.Store)
world.stepHeartbeat()
local worker
local signal = S._on(function()
    worker = coroutine.running()
    return view.round.n
end)
local initialWorker = worker
local log = {}
round.n = 1
world.stepHeartbeat()
local first = signal:Connect(function(new, old) table.insert(log, {new, old}) end)
world.flushDeferred()
assert(#log == 1 and log[1][1] == 1 and log[1][2] == 0)
first:Disconnect()
round.n = 2
world.stepHeartbeat()
signal:Connect(function(new, old) table.insert(log, {new, old}) end)
world.flushDeferred()
assert(#log == 1 and worker ~= initialWorker)
round.n = 3
world.stepHeartbeat()
assert(#log == 2 and log[2][1] == 3 and log[2][2] == 2)
local value, samples, order = 0, 0, {}
local reactive = S._on(function() samples += 1 return value end, true)
local second
reactive:Once(function()
    table.insert(order, "first")
    second:Disconnect()
    reactive:Connect(function() table.insert(order, "late") end)
    value = 2
    client.render()
end)
second = reactive:Connect(function() table.insert(order, "second") end)
reactive:Connect(function(n) table.insert(order, "third" .. n) end)
value = 1
client.render()
assert(samples == 3, "reentrant render must evaluate once per step")
assert(table.concat(order, ",") == "first,third2,late,third1", table.concat(order, ","))
local rows, visits = {}, {}
local entries = S._added(function() return rows end, true)
local connections = {}
for i = 1, 6 do
    connections[i] = entries:Connect(function() table.insert(visits, i) end)
end
connections[1]:Disconnect()
connections[4]:Disconnect()
connections[6]:Disconnect()
rows.x = 1
client.render()
assert(table.concat(visits, ",") == "2,3,5", "entry signal listener order")
local cancelled
local listener = S._on(function() cancelled = coroutine.running() coroutine.yield() end, true):Connect(function() end)
assert(not listener.Connected and coroutine.status(cancelled) == "dead")
assert(#world.warnings == 1 and #world.spawnedErrors == 0)
"#,
    );
}

#[test]
fn lune_rpc_probes_are_budgeted_once_and_held_writes_precede_replies() {
    state_world(
        &[(
            "server/Board",
            r#"local State = require("@rogrid/state")
local Net = require("@rogrid/net")
local scores = State.dict({} :: {[number]: { points: number }}, {public = true})
local read = Net.remote(function(_p: Player): number
    return scores[256].points
end)
local edit = Net.remote(function(_p: Player): number
    local row = scores[256]
    row.points += 1
    return row.points
end)
local hinted = Net.remote(function(_p: Player): number
    scores[256].points += 1
    return scores[256].points
end)
return {scores = scores, read = read, edit = edit, hinted = hinted}"#,
        )],
        r#"
local root = world.services.ServerScriptService.RoGrid
world.server.require(root._Boot)
local scores = world.server.require(root.Board).scores
for i = 1, 256 do scores[i] = { points = 0 } end
local p, client = world.addPlayer("Player")
client.boot(world.services.StarterPlayer.StarterPlayerScripts.RoGrid._Boot)
local shared = world.services.ReplicatedStorage.RoGrid
local api = client.require(shared._Net.server.Board)
local view = client.require(shared._State.server.Board)
world.stepHeartbeat()
local ticks, returned = 0, 0
local function request(fn, expected)
    local co = coroutine.create(function()
        local result = fn()
        assert(result == expected and view.scores[256].points == expected)
        returned += 1
    end)
    local ok, err = coroutine.resume(co)
    assert(ok, tostring(err))
    return coroutine.status(co)
end
world.setClock(function() ticks += 1 return 0 end)
assert(request(api.read, 0) == "dead")
local probe = ticks
assert(probe >= 256)
-- The first call was clean. A later write through a held row still has to
-- arrive before the reply without probing the whole dictionary again.
assert(request(api.edit, 1) == "suspended")
for i = 1, 30 do assert(request(api.read, 1) == "suspended") end
assert(ticks == probe and returned == 1 and view.scores[256].points == 0)
world.stepHeartbeat()
assert(returned == 32 and view.scores[256].points == 1)
-- Even a clean, read-only request must wait if the budget runs out.
ticks = 0
world.setClock(function() ticks += 1 return ticks end)
assert(request(api.read, 1) == "suspended" and ticks == 2)
world.stepHeartbeat()
assert(returned == 33)
-- Dirty hints queue without first walking unrelated rows.
ticks = 0
assert(request(api.hinted, 2) == "suspended" and ticks == 0)
world.stepHeartbeat()
assert(returned == 34 and view.scores[256].points == 2)
assert(#world.warnings == 0 and #world.spawnedErrors == 0, tostring(world.spawnedErrors[1]))
"#,
    );
}

#[test]
fn lune_server_nonsettling_expression_warns_once_across_heartbeats() {
    state_world(
        &[(
            "server/Clock",
            r#"local State = require("@rogrid/state")
local count = { changes = 0 }
State.on(os.clock() % 1):Connect(function() count.changes += 1 end)
return { clock = State.global({ on = true }), count = count }"#,
        )],
        r#"
local root = world.services.ServerScriptService.RoGrid
local now = 0
world.setClock(function() now += 0.01 return now end)
world.server.require(root._Boot)
local count = world.server.require(root.Clock).count
for i = 1, 5 do
    local before = count.changes
    world.stepHeartbeat()
    assert(count.changes > before)
end
assert(#world.warnings == 1 and string.find(world.warnings[1], "cascade limit", 1, true))
assert(#world.spawnedErrors == 0)
"#,
    );
}

#[test]
fn lune_dev_event_stack_delayed_plugin_replay_and_shutdown() {
    if !require_lune() {
        return;
    }
    let dir = TempDir::new("live-replay");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname='replay'\n",
    );
    write_file(
        &dir.path().join("src/server/Game.luau"),
        r#"--!strict
local Net = require("@rogrid/net")
local function deny(_p: Player): boolean
    error("check reason")
end
local throw = Net.remote(function(_p: Player, count: number)
    error("event reason")
end)
local blocked = Net.remote({check=deny},function(_p: Player)
    error("never called")
end)
local poke = Net.remote(function(_p: Player, _i: number) end)
local State = require("@rogrid/state")
local score = State.global({value = 0})
local bids = State.dict({} :: {[string]: {amount: number}})
return {throw=throw,blocked=blocked,poke=poke,score=score,bids=bids}
"#,
    );
    let output = compile(&CompileOptions {
        root_dir: dir.path().into(),
        out_dir: Some(dir.path().into()),
        emit_mode: rogrid::compiler::EmitMode::Dev,
    })
    .unwrap();
    assert!(!output.diagnostics.has_errors(), "{:?}", output.diagnostics);
    write_file(
        &dir.path().join("live.luau"),
        include_str!("../../../../plugin/live.luau"),
    );
    write_file(
        &dir.path().join("config.luau"),
        include_str!("../../../../plugin/config.luau"),
    );
    run_lune_script(dir.path(), include_str!("../lune/live.luau"));
}
