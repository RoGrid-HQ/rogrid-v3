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

-- Stale draft held past Heartbeat is frozen and rejects further writes loudly!
assert(table.isfrozen(draft), "draft must freeze after Heartbeat flush")
local okStaleMut = pcall(function()
	draft.coins = 1
end)
assert(not okStaleMut, "mutating a stale draft after Heartbeat must fail loudly")

-- `.set()` clones and freezes its own copy: caller's table stays mutable before and after Heartbeat,
-- and `.get()` is immediately frozen even before Heartbeat.
local callerItems = { "Shield" }
local callerData = { coins = 80, items = callerItems }
serverGame.wallet.set(alice, callerData)
assert(table.isfrozen(serverGame.wallet.get(alice)), ".get() must be frozen immediately after .set()")
assert(table.isfrozen(serverGame.wallet.get(alice).items), "nested tables in .get() must be frozen immediately")
callerData.coins = 999
table.insert(callerItems, "MutatedAfterSet")
table.insert(serverGame.wallet.edit(alice).items, "Bow")
world.stepHeartbeat()
assert(not table.isfrozen(callerData) and not table.isfrozen(callerItems), ".set() must never freeze caller's tables")
callerData.coins = 1234
assert(aliceState.wallet.coins == 80 and #aliceState.wallet.items == 2 and aliceState.wallet.items[1] == "Shield" and aliceState.wallet.items[2] == "Bow")

-- 2. Player-only show/hide + `.viewers()` + direct Team.PlayerAdded/PlayerRemoved wiring.
assert(#serverGame.intel.viewers() == 0, "private global starts with 0 viewers")
assert(#serverGame.match.viewers() == 2, "public global starts with all online players")

-- Connect Roblox Team events directly to `.show` / `.hide` (zero override ambiguity!):
serverGame.intel.show(redTeam:GetPlayers())
local connAdd = redTeam.PlayerAdded:Connect(serverGame.intel.show)
local connRem = redTeam.PlayerRemoved:Connect(serverGame.intel.hide)
world.stepHeartbeat()
assert(aliceState.intel ~= nil and aliceState.intel.code == "red-secret")
assert(bobState.intel == nil)
local intelViewers = serverGame.intel.viewers()
assert(table.isfrozen(intelViewers) and #intelViewers == 1 and intelViewers[1] == alice)

-- Bob joins Red -> automatically receives intel via Team.PlayerAdded:Connect(intel.show).
world.setPlayerTeam(bob, redTeam)
world.stepHeartbeat()
assert(bobState.intel ~= nil and bobState.intel.code == "red-secret")
assert(#serverGame.intel.viewers() == 2)

-- Alice leaves Red -> automatically loses intel via Team.PlayerRemoved:Connect(intel.hide).
world.setPlayerTeam(alice, blueTeam)
world.stepHeartbeat()
assert(aliceState.intel == nil)
assert(#serverGame.intel.viewers() == 1 and serverGame.intel.viewers()[1] == bob)

-- Hide always removes; show always adds (last call wins, no order surprises).
connAdd:Disconnect()
connRem:Disconnect()
serverGame.intel.hide(bob)
serverGame.intel.show(alice)
world.stepHeartbeat()
assert(bobState.intel == nil and aliceState.intel ~= nil)
assert(#serverGame.intel.viewers() == 1 and serverGame.intel.viewers()[1] == alice)

-- Public global `.hide()` removes from `.viewers()` and `.show()` restores.
serverGame.match.hide(bob)
world.stepHeartbeat()
assert(bobState.match == nil)
assert(#serverGame.match.viewers() == 1 and serverGame.match.viewers()[1] == alice)
serverGame.match.show(bob)
world.stepHeartbeat()
assert(bobState.match ~= nil and bobState.match.round == 2)
assert(#serverGame.match.viewers() == 2)

-- Passing a Team directly to `.show()` now fails loudly.
local okTeamTarget = pcall(function()
	(serverGame.intel.show :: any)(redTeam)
end)
assert(not okTeamTarget, "Team is no longer a valid ViewerTarget")

-- Dict `.viewers(key)` returns `{}` for missing keys, allowed players for private, non-hidden for public.
assert(#serverGame.plots.viewers("missing") == 0)
serverGame.secretDict.set("k1", { note = "alice-only" })
serverGame.secretDict.show("k1", { alice })
world.stepHeartbeat()
assert(aliceState.secretDict["k1"] ~= nil and aliceState.secretDict["k1"].note == "alice-only")
assert(#serverGame.secretDict.viewers("k1") == 1 and serverGame.secretDict.viewers("k1")[1] == alice)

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

-- Same-frame remove + set on private dict must NOT leak access to previous viewers,
-- even when the replacement value is deeply equal to the removed value!
serverGame.secretDict.set("k2", { note = "old-secret" })
serverGame.secretDict.show("k2", alice)
world.stepHeartbeat()
assert(aliceState.secretDict["k2"] ~= nil and aliceState.secretDict["k2"].note == "old-secret")

serverGame.secretDict.remove("k2")
serverGame.secretDict.set("k2", { note = "old-secret" })
world.stepHeartbeat()
assert(aliceState.secretDict["k2"] == nil, "same-frame remove+equal-set must revoke previous viewers")

-- Same-frame clear + equal-set on private dict must also revoke previous viewers!
serverGame.secretDict.set("k3", { note = "clear-secret" })
serverGame.secretDict.show("k3", alice)
world.stepHeartbeat()
assert(aliceState.secretDict["k3"] ~= nil and aliceState.secretDict["k3"].note == "clear-secret")

serverGame.secretDict.clear()
serverGame.secretDict.set("k3", { note = "clear-secret" })
world.stepHeartbeat()
assert(aliceState.secretDict["k3"] == nil, "same-frame clear+equal-set must revoke previous viewers")

-- Same-frame remove + equal-set on public dict must clear old hide overrides!
serverGame.plots.set("p2", { owner = "Alice", level = 1 })
serverGame.plots.hide("p2", bob)
world.stepHeartbeat()
assert(bobState.plots["p2"] == nil)

serverGame.plots.remove("p2")
serverGame.plots.set("p2", { owner = "Alice", level = 1 })
world.stepHeartbeat()
assert(bobState.plots["p2"] ~= nil and bobState.plots["p2"].owner == "Alice", "same-frame remove+equal-set must clear old hides on public dict")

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
local aliceRuntime = aliceClient.require(world.services.ReplicatedStorage.RoGrid._StateClient)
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

-- 5. Yielding watcher must NOT block sibling watchers, and stale cleanups returned
--    after a superseded yield are immediately disposed.
local shouldYield = false
local yieldedThread: thread? = nil
local staleCleanupCount = 0
local siblingCoins = 0
local yieldConn = aliceRuntime.watch(function()
	if aliceState.wallet then
		local _ = aliceState.wallet.coins
	end
	if shouldYield then
		shouldYield = false
		yieldedThread = coroutine.running()
		coroutine.yield()
		return function()
			staleCleanupCount += 1
		end
	end
	return nil
end)
local siblingConn = aliceRuntime.watch(function()
	if aliceState.wallet then
		siblingCoins = aliceState.wallet.coins
	end
end)

shouldYield = true
serverGame.wallet.edit(alice).coins = 400
world.stepHeartbeat()
assert(yieldedThread ~= nil, "expected yielding watcher to suspend")
assert(siblingCoins == 400, "yielding watcher must not block sibling watcher")
assert(hudRuns == 6 and lastText == "R2:400", "hud watcher must not be blocked by yielding watcher")

-- A newer update supersedes the suspended run; resuming the old thread must dispose its stale cleanup immediately.
serverGame.wallet.edit(alice).coins = 450
world.stepHeartbeat()
assert(siblingCoins == 450)
local okResume, resumeErr = coroutine.resume(yieldedThread :: thread)
assert(okResume, tostring(resumeErr))
assert(staleCleanupCount == 1, "superseded yielding watcher's stale cleanup must run immediately")
yieldConn:Disconnect()
siblingConn:Disconnect()

-- 6. Disconnect runs final cleanup, flips Connected = false, and stops future runs.
hudConn:Disconnect()
assert(hudConn.Connected == false)
assert(cleanups == 7, "Disconnect must run final cleanup")

serverGame.wallet.edit(alice).coins = 999
world.stepHeartbeat()
assert(hudRuns == 7, "disconnected watcher must never re-run")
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
local nukeList = Net.remote({ check = { isAlive, Checks.isAdmim :: any } }, function(_player: Player)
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
StateRuntime._rogridStartServer()

local redTeam = world.makeTeam("Red")
local blueTeam = world.makeTeam("Blue")

-- Load and register Economy first (simulating fast module), before players subscribe.
local economyServer = world.server.require(world.services.ServerScriptService.RoGrid.Economy)
StateRuntime._rogridRegister("@state/server/Economy:wallet", economyServer.wallet)
StateRuntime._rogridRegister("@state/server/Economy:secret", economyServer.secret)
StateRuntime._rogridRegister("@state/server/Economy:teamIntel", economyServer.teamIntel)

local alice, aliceClient = world.addPlayer("Alice", redTeam)
economyServer.teamIntel.show(alice)
local stateClientBoot = world.services.StarterPlayer.StarterPlayerScripts.RoGrid:WaitForChild("_Boot")
aliceClient.require(stateClientBoot)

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
economyServer.wallet.edit(alice).coins = 500
economyServer.secret.hide(alice)
economyServer.teamIntel.hide(alice)

local questsServer = world.server.require(world.services.ServerScriptService.RoGrid.Quests)
StateRuntime._rogridRegister("@state/server/Quests:board", questsServer.board)
StateRuntime._rogridRegister("@state/server/Quests:progress", questsServer.progress)
questsServer.progress.edit(alice).done = 3

local bob, bobClient = world.addPlayer("Bob", blueTeam)
bobClient.require(stateClientBoot)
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
fn lune_state_handles_lifo_player_added_frozen_same_frame_get_nested_freeze_and_fireclient_recovery()
 {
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
	Wallet.wallet.edit(player).coins += 40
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
--    and calls `wallet.edit(player).coins += 40` -> must lazy-init to 10 + 40 = 50 without crashing!
local alice, aliceClient = world.addPlayer("Alice", nil)
assert(walletServer.wallet.get(alice).coins == 50, "LIFO PlayerAdded edit must work via lazy init")

-- 2. Same-frame `.get()` after `.edit()` returns BOTH the fresh value AND a frozen table.
walletServer.wallet.edit(alice).coins = 75
local sameFrameSnap = walletServer.wallet.get(alice)
assert(sameFrameSnap.coins == 75, "same-frame .get() must reflect latest .edit()")
local mutateSnapOk = pcall(function()
	(sameFrameSnap :: any).coins = 999
end)
assert(not mutateSnapOk, "same-frame .get() snapshot must be strictly frozen")

local allSnap = walletServer.wallet.all()
local mutateAllOk = pcall(function()
	(allSnap[alice] :: any).coins = 999
end)
assert(not mutateAllOk, "same-frame .all() snapshot must also freeze edited rows")

-- 3. Inserting a shallow-frozen table with mutable nested table must deeply freeze on commit.
local inner = { tag = "v2" }
local shallow = table.freeze({ level = 2, nested = inner })
walletServer.wallet.edit(alice).meta = shallow
world.stepHeartbeat()
local mutateNestedOk = pcall(function()
	inner.tag = "mutated"
end)
assert(not mutateNestedOk, "nested tables inside a shallow-frozen table must be deeply frozen on commit")

-- 4. Simulated FireClient failure must automatically recover on the next Heartbeat.
aliceClient.require(clientBoot)
local aliceWallet = aliceClient.require(world.services.ReplicatedStorage.RoGrid._State.server.Wallet)
world.stepHeartbeat()
assert(aliceWallet.wallet ~= nil and aliceWallet.wallet.coins == 75 and aliceWallet.wallet.meta.nested.tag == "v2")

-- Fail the next FireClient delivery to Alice while mutating `coins`.
world.failNextFireClient(alice)
walletServer.wallet.edit(alice).coins = 123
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
	local w = wallet.edit(player)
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
	return wallet.get(player).coins
end)

local multiNil = Net.remote(function(_player: Player): (string?, string, number?)
	return nil, "ok", nil
end)

local editThenThrow = Net.remote(function(player: Player): boolean
	wallet.edit(player).coins -= 7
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
aliceClient.require(clientBoot)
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
local r1, r2, r3 = aliceShopNet.multiNil()
assert(r1 == nil and r2 == "ok" and r3 == nil, "nil-preserving multi-return failed")

-- 4. Validation failure & failed check deliver clean client errors (never hang).
local badArgOk, badArgErr = pcall(function()
	(aliceShopNet.buy :: any)("not-a-number")
end)
assert(not badArgOk and string.find(tostring(badArgErr), "invalid arguments", 1, true) ~= nil, "expected validation error, got: " .. tostring(badArgErr))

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
    run_lune_script(
        dir.path(),
        r#"
local serverBoot = world.services.ServerScriptService.RoGrid:WaitForChild("_Boot")
world.server.require(serverBoot)
local clientBoot = world.services.StarterPlayer.StarterPlayerScripts.RoGrid:WaitForChild("_Boot")
local alice, aliceClient = world.addPlayer("Alice", nil)
aliceClient.require(clientBoot)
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
assert(errReceived ~= nil and string.find(errReceived, "intentional server boom", 1, true) ~= nil, "dev mode must surface raw server error, got: " .. tostring(errReceived))
"#,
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
	healthy.edit().tick = 999
end)

local ping = Net.remote(function(_player: Player): number
	return healthy.get().tick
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
local clientBoot = world.services.StarterPlayer.StarterPlayerScripts.RoGrid:WaitForChild("_Boot")

local alice, aliceClient = world.addPlayer("Alice", nil)
local bob, bobClient = world.addPlayer("Bob", nil)
aliceClient.require(clientBoot)
bobClient.require(clientBoot)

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
	(gameServer.secret.hide :: any)({ alice, "not-a-player" })
end)
assert(not badListOk, "expected bad viewer list to error")
gameServer.secret.edit().code = "beta"
world.stepHeartbeat()
assert(aliceState.secret ~= nil and aliceState.secret.code == "beta", "alice must remain visible after failed hide() call")

-- 3. Failed FireClient delivery right after `hide()` must remove the hidden store on recovery!
world.failNextFireClient(alice)
gameServer.secret.hide(alice)
world.stepHeartbeat()
assert(aliceState.secret ~= nil and aliceState.secret.code == "beta", "failed hide delivery should not have reached alice yet")
world.stepHeartbeat()
assert(aliceState.secret == nil, "recovery snapshot must remove hidden global store from alice")
assert(bobState.secret ~= nil and bobState.secret.code == "beta", "bob still sees global store")

-- 4. Poison pill (locked metatable table in `.edit()`) must NOT freeze other stores or RPC replies!
local locked = setmetatable({ bad = true }, { __metatable = "locked" })
local fragileDraft: any = gameServer.fragile.edit()
fragileDraft.payload = locked
gameServer.healthy.edit().tick = 42

local pingResult: number? = nil
local pingCo = coroutine.create(function()
	pingResult = aliceNet.ping()
end)
assert(coroutine.resume(pingCo))
world.stepHeartbeat()

assert(aliceState.healthy.tick == 42, "healthy store must keep replicating despite locked-metatable poison pill")
assert(pingResult == 42, "RPC replies must still flush despite poison pill, got: " .. tostring(pingResult))

-- 5. Cyclic table inserted via `.edit()` must be quarantined without breaking subsequent frames.
local cyc: { [string]: unknown } = {}
cyc.self = cyc
local fragileDraft2: any = gameServer.fragile.edit()
fragileDraft2.payload = cyc
gameServer.healthy.edit().tick = 43
world.stepHeartbeat()
assert(aliceState.healthy.tick == 43, "healthy store must replicate even if another store inserts a cyclic table")
"#,
    );
}
