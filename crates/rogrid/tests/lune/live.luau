local fs = require("@lune/fs")
local luau = require("@lune/luau")
local game = world.server.game
local server = game:GetService("ServerScriptService")
local http = game:GetService("HttpService")
local folder = server.RoGrid
local function signal()
	local callback
	return {
		Connect = function(_, fn)
			callback = fn
			return {
				Disconnect = function()
					callback = nil
				end,
			}
		end,
		fire = function(_, ...)
			if callback then
				callback(...)
			end
		end,
	}
end
server.DescendantAdded = signal()
server.DescendantRemoving = signal()
local config = require("./config")
local worker
local timers = {}
local clock = 0
local fakeTask = {
	cancel = function(co)
		coroutine.close(co)
	end,
	wait = function()
		coroutine.yield()
	end,
	delay = function(_, fn)
		table.insert(timers, fn)
		return coroutine.create(fn)
	end,
	defer = function(fn, ...)
		worker = coroutine.create(fn)
		assert(coroutine.resume(worker, ...))
		return worker
	end,
}
local live = luau.load(fs.readFile(outDir .. "/../../live.luau"), {
	environment = setmetatable({
		game = game,
		task = fakeTask,
		os = {clock = function() return clock end},
		require = function(name)
			return if name == "./config" then config else {}
		end,
	}, { __index = _G }),
})()
local plugin = live.create()
local opened, frames = {}, {}
local socket = {
	send = function(msg)
		table.insert(opened, msg)
		return true
	end,
	sendLive = function(raw)
		table.insert(frames, http:JSONDecode(raw))
		return true
	end,
}
local function resume()
	plugin.resume(socket, function()
		error("unexpected disconnect")
	end)
end
plugin.onReady(resume)
resume()
assert(#opened == 0)
world.server.require(folder._Boot)
local bridge = assert(folder._Inspector.Live)
local p = world.addPlayer("Sam")
world.stepHeartbeat()
local remotes = world.services.ReplicatedStorage.RoGridRemotes
local ok, err = pcall(function()
	remotes["@net/server/Game:throw"].OnServerEvent:_fire(p, 5)
end)
assert(
	not ok and tostring(err):find("event reason", 1, true) and tostring(err):find("Game.luau", 1, true),
	tostring(err)
)
remotes["@net/server/Game:throw"].OnServerEvent:_fire(p, "invalid")
remotes["@net/server/Game:blocked"].OnServerEvent:_fire(p)
for n = 1, 60 do
	remotes["@net/server/Game:poke"].OnServerEvent:_fire(p, n)
end
world.advance(1)
world.stepHeartbeat()
server.DescendantAdded:fire(bridge)
assert(#opened == 1 and opened[1].type == "live_open" and #frames == 0)
local run = opened[1].runId
local function ack(n)
	plugin.message({ type = "live_ack", runId = run, throughSeq = n, needSnapshot = false })
	assert(coroutine.resume(worker))
end
plugin.message({ type = "live_conflict", runId = run, throughSeq = 0, needSnapshot = false })
timers[1]() -- Old open timeout must be harmless.
timers[2]() -- Periodic retry uses the same accepted socket.
assert(#opened == 2 and opened[2].runId == run and #frames == 0)
plugin.message({ type = "live_ready", runId = run, throughSeq = 0, needSnapshot = true })
assert(frames[1].seq == 1)
ack(1)
assert(frames[2].seq == 2)
local outcomes = {}
local lifecycle, samples = {}, {}
for _, r in frames[2].records do
	if r.wire == "@state/server/Game:bids" then
		continue
	end
	if r.kind == "store" then
		table.insert(lifecycle, if r.ready then "ready" else "pending")
	elseif r.kind == "row" then
		table.insert(lifecycle, "row")
	elseif r.kind == "remote" then
		if r.wire == "@net/server/Game:poke" then
			table.insert(samples, { r.args[1].value, r.count })
		end
		outcomes[r.outcome] = (outcomes[r.outcome] or 0) + 1
		if r.outcome == "check_error" then
			assert(r.checkIndex == 1 and #r.stack > 0)
		end
		if r.outcome == "handler_error" then
			assert(#r.stack > 0 and r.args[1].name == "count" and r.args[1].value == 5)
		end
	end
end
assert(table.concat(lifecycle, ",") == "pending,row,ready", http:JSONEncode(lifecycle))
assert(#samples == 2 and samples[1][1] == 1 and samples[1][2] == 1 and samples[2][1] == 60 and samples[2][2] == 59)
assert(outcomes.handler_error == 1 and outcomes.rejected == 1 and outcomes.check_error == 1, http:JSONEncode(outcomes))
plugin.pause()
resume()
assert(#opened == 3 and opened[3].runId == run)
plugin.message({ type = "live_ready", runId = run, throughSeq = 2, needSnapshot = true })
world.advance(1)
world.stepHeartbeat()
assert(frames[3].seq == 3)
ack(3)
-- A repeated ack can request a fresh checkpoint.
local read = bridge.Read.OnInvoke
local requested = false
bridge.Read.OnInvoke = function(after, request)
	requested = requested or request
	return read(after, request)
end
clock += config.SNAPSHOT_RETRY_MS / 1000
plugin.message({ type = "live_ack", runId = run, throughSeq = 3, needSnapshot = true })
assert(coroutine.resume(worker))
assert(requested)
local enum = require("@lune/roblox").Enum
local msg = "Shop:18: server error"
world.server.log:_fire(msg, enum.MessageType.MessageError)
world.server.scriptError:_fire(msg, "no frames")
world.server.scriptError:_fire("clientless", "Script 'Shop', Line 20")
world.server.log:_fire("clientless", enum.MessageType.MessageError)
world.server.log:_fire(", line 5\nrow\tuser:5 failed\nID:12345678901234567890", enum.MessageType.MessageError)
world.server.log:_fire("C:\\Users\\dev\\Game.luau:42: windows frame", enum.MessageType.MessageError)
local root = world.services.ReplicatedStorage.RoGrid
root.Parent = nil
local _, client = world.addPlayer("Ada")
client.require(world.services.StarterPlayer.StarterPlayerScripts.RoGrid._InspectorClient).start()
client.log:_fire("Client:7: early error", enum.MessageType.MessageError)
world.flushDeferred()
root.Parent = world.services.ReplicatedStorage
world.advance(1)
client.heartbeat:_fire()
local recorder = world.server.require(folder._Inspector)
recorder.registerStore("Teams", "dict", true)
recorder.observeRow("Teams", world.makeTeam(""), 1, nil, false)
recorder.observeRow("Teams", world.makeTeam("bad\tname"), 2, nil, false)
recorder.storeStatus("Teams", 2, false)
for _, value in {p, string.rep("a", 900), function() end} do
	remotes["@net/server/Game:throw"].OnServerEvent:_fire(p, value)
end
world.stepHeartbeat()
local errors, types, teams = {}, {}, 0
for _, r in frames[4].records do
	if r.kind == "log" then
		assert(r.level == "error")
		errors[r.message] = r
		if r.message:find("ID:", 1, true) then assert(#r.stack == 0) end
	elseif r.outcome == "rejected" then
		types[r.reason] = true
	elseif r.wire == "Teams" and r.kind == "row" then
		assert(r.key.name == "Team")
		teams += 1
	end
end
assert(teams == 2 and errors[msg].stack[1].line == 18 and errors.clientless.stack[1].line == 20)
assert(errors["C:\\Users\\dev\\Game.luau:42: windows frame"].stack[1].line == 42)
assert(errors["Client:7: early error"].player.name == "Ada")
for _, actual in {"Player", "string", "function"} do
	assert(types["argument 1 got " .. actual], http:JSONEncode(types))
end
-- Even with no further acks, a burst and a multi-frame Stop drain in order.
local large = string.rep("a", 9000)
local deepStack = {}
for i = 1, 120 do table.insert(deepStack, "Shop:" .. i .. ": frame") end
world.server.log:_fire("long stack", enum.MessageType.MessageError)
world.server.scriptError:_fire("long stack", table.concat(deepStack, "\n"))
for i = 1, 300 do
	client.log:_fire(i .. large, enum.MessageType.MessageOutput)
end
world.advance(1)
client.heartbeat:_fire()
local wide = {}
for i = 1, 500 do wide[i] = i end
wide.self = wide
recorder.send("Notify", false, "fire", {p, p}, nil, false, nil, wide, large, nil)
wide[1] = -1
world.close()
bridge.Read.OnInvoke = function()
	error("read during unload")
end
plugin.destroy()
assert(frames[#frames].final and #frames > 6)
local logs, stack, send = 0, false, false
for n, frame in frames do
	assert(frame.seq == n)
	assert(frame.final == (n == #frames))
	for _, record in frame.records do
		if record.message == "long stack" then
			stack = #record.stack == 120
		elseif record.kind == "log" and record.level == "output" then
			logs += 1
			assert(record.message == logs .. large and record.player.name == "Ada")
		elseif record.wire == "Notify" then
			assert(#record.target.players == 1 and record.target.count == 1)
			assert(record.args[2].value == large and record.args[3].value.kind == "nil")
			local entries = record.args[1].value.entries
			assert(#entries == 501)
			for _, entry in entries do
				if entry.key == "self" then assert(entry.value.reason == "cycle") end
				if entry.key == 1 then assert(entry.value == 1) end
			end
			send = true
		end
	end
end
assert(logs == 300 and stack and send)

-- Unload can run after live_ready but before the deferred replay worker.
-- Queue a burst out of order during live_open, then destroy synchronously.
do
	local oldDefer = fakeTask.defer
	fakeTask.defer = function(fn) return coroutine.create(fn) end
	local fresh = live.create()
	local received = {}
	fresh.resume({
		send = socket.send,
		sendLive = function(raw)
			local f = http:JSONDecode(raw)
			assert(f.seq == #received + 1 and f.final == (f.seq == 100))
			table.insert(received, f)
			return true
		end,
	}, function() error("unexpected disconnect during unload") end)
	for n = 100, 1, -1 do
		bridge.Batch:Fire(http:JSONEncode({type="live_batch", runId=run, build=opened[1].build,
			seq=n, final=n==100, records={}}))
	end
	fresh.message({type="live_ready",runId=run,throughSeq=0,needSnapshot=false})
	fresh.destroy()
	assert(#received == 100)
	fakeTask.defer = oldDefer
end

-- An individual record may exceed the chunk target. A value that cannot
-- fit the physical WS frame is marked, preserving its siblings and Stop.
do
	local busy = Harness.new(outDir)
	local module = busy.services.ServerScriptService.RoGrid._Inspector
	local observer = busy.server.require(module)
	observer.start()
	local terminal, oversized, full, count = false, false, false, 0
	module.Live.Batch.Event:Connect(function(raw)
		assert(#raw <= config.COMPANION_MAX_WS_FRAME_BYTES)
		local frame = http:JSONDecode(raw)
		terminal = frame.final
		for _, record in frame.records do
			if record.kind == "log" then
				if #record.message == 700000 then full = true else count += 1 end
			elseif record.wire == "Huge" then
				assert(record.args[1].value == "keep" and record.args[2].value.reason == "size")
				assert(record.args[3].value == 7)
				oversized = true
			end
		end
	end)
	busy.server.log:_fire(string.rep("x",700000), enum.MessageType.MessageOutput)
	for _ = 1, 600 do busy.server.log:_fire(large, enum.MessageType.MessageOutput) end
	observer.send("Huge", false, "fireAll", {}, nil, false, nil, "keep", string.rep("X",config.COMPANION_MAX_WS_FRAME_BYTES), 7)
	busy.close()
	assert(terminal and oversized and full and count == 600)
end

-- The depth guard is per table. Shallow siblings must still be captured.
do
	local deep = Harness.new(outDir)
	local module = deep.services.ServerScriptService.RoGrid._Inspector
	local observer = deep.server.require(module)
	observer.start()
	local nested = {}
	for _ = 1, 80 do nested = {field=nested} end
	local terminal
	module.Live.Batch.Event:Connect(function(raw) terminal = raw end)
	observer.send("Deep",false,"fireAll",{},nil,false,nil,nested,"shallow")
	deep.close()
	assert(terminal:find('"reason":"depth"',1,true) and terminal:find('"shallow"',1,true),terminal)
	local _, levels = terminal:gsub('"field"', '')
	assert(levels == 30)
end

-- Stop still publishes a terminal record if player teardown races capture.
do
	local closing = Harness.new(outDir)
	local module = closing.services.ServerScriptService.RoGrid._Inspector
	closing.server.require(module).start()
	local terminal
	module.Live.Batch.Event:Connect(function(raw) terminal = http:JSONDecode(raw) end)
	closing.server.game:GetService("Players").GetPlayers = function() error("players unavailable") end
	closing.server.log:_fire("last message", enum.MessageType.MessageOutput)
	closing.close()
	assert(terminal.final and terminal.playersPartial and terminal.records[1].message == "last message")
end

-- Preserve startup problems when quiet seals roll the ordinary replay ring.
do
	local replay = Harness.new(outDir)
	local module = replay.services.ServerScriptService.RoGrid._Inspector
	local observer = replay.server.require(module)
	observer.start()
	replay.server.log:_fire("early failure", enum.MessageType.MessageError)
	replay.flushDeferred()
	for _ = 1, 80 do
		replay.advance(1)
		replay.stepHeartbeat()
	end
	local oldest, latest, raw = module.Live.Read:Invoke(0, false)
	assert(oldest == 2 and latest == 81 and http:JSONDecode(raw).records[1].message == "early failure")
	local nextSeq = module.Live.Read:Invoke(oldest, true)
	assert(nextSeq > oldest + 1)
end

-- A large checkpoint is sliced across Heartbeats. Updates during the
-- checkpoint are sent after the baseline and a later checkpoint can recover.
do
	local replay = Harness.new(outDir)
	local module = replay.services.ServerScriptService.RoGrid._Inspector
	local observer = replay.server.require(module)
	observer.start()
	local seq, rows, partial, began = 1, 0, nil, 0
	module.Live.Batch.Event:Connect(function(raw)
		local frame = http:JSONDecode(raw)
		assert(frame.seq == seq + 1 and frame.dropped.state == 0)
		seq = frame.seq
		for _, record in frame.records do
			if record.kind == "snapshot_begin" then began += 1 end
			if record.kind == "row" then rows += 1 end
			if record.kind == "snapshot_end" then partial = record.partial end
			if record.kind == "store" then assert(record.op == nil) end
		end
	end)
	observer.registerStore("Rows", "dict", true)
	for n = 1, 2200 do observer.observeRow("Rows", n, n, nil, false) end
	observer.storeStatus("Rows", 2200, true)
	module.Live.Read:Invoke(seq, true)
	replay.advance(1)
	replay.stepHeartbeat()
	assert(began == 1 and rows > 0 and rows <= 64 and partial == nil)
	for n = 1, 600 do observer.observeRow("Rows", n, n + 1, nil, false) end
	for _ = 1, 40 do replay.advance(1) replay.stepHeartbeat() end
	assert(partial == false and rows == 2800 and began == 1)
	observer.storeStatus("Rows", 2200, false)
	module.Live.Read:Invoke(seq,true)
	replay.close()
	assert(partial == false and rows == 5000 and began == 2)
end

-- Invalid nested data has no shadow. Deleting the key through a held
-- table must still clear the marker and return the store to ready.
do
	local fresh = Harness.new(outDir)
	local grid = fresh.services.ServerScriptService.RoGrid
	fresh.server.require(grid._Boot)
	local player = fresh.addPlayer("Sam")
	local state = fresh.server.require(grid._StateServer)
	local bids = fresh.server.require(grid.Game).bids
	local records = {}
	grid._Inspector.Live.Batch.Event:Connect(function(raw)
		records = http:JSONDecode(raw).records
	end)
	local function tick()
		fresh.advance(1)
		fresh.stepHeartbeat()
	end
	bids.A = {amount=1}
	state.show(bids,"A",player)
	tick()
	bids.A.cycle = bids.A
	tick()
	local invalid = false
	for _, r in records do
		if r.op == "invalid" then
			assert(r.grants[1].name == "Sam")
			invalid = true
		end
	end
	assert(invalid,http:JSONEncode(records))
	-- A mid-Play reader has missed the initial stores and needs a fresh
	-- baseline. The cyclic bid must not invalidate the healthy score.
	for _ = 1, 80 do tick() end
	local oldest = grid._Inspector.Live.Read:Invoke(0, true)
	assert(oldest > 1)
	tick()
	local complete, score, badStore, badRow = false, false, false, false
	for _, r in records do
		if r.kind == "snapshot_end" then complete = r.partial == false end
		if r.wire == "@state/server/Game:score" and r.kind == "row" then
			score = r.snapshot ~= nil and r.op == "put"
		elseif r.wire == "@state/server/Game:bids" then
			if r.kind == "store" then badStore = r.partial end
			if r.kind == "row" then badRow = r.op == "invalid" end
		end
	end
	assert(complete and score and badStore and badRow, http:JSONEncode(records))
	bids.A = nil
	tick()
	local healthy, removed = false, false
	for _, r in records do
		if r.wire == "@state/server/Game:bids" then
			if r.kind == "store" then healthy = r.ready and not r.partial and r.rowCount == 0 end
			if r.op == "remove" then removed = true end
		end
	end
	assert(healthy and removed,http:JSONEncode(records))
end

-- A producer can outrun the heartbeat encoder for many frames. Every
-- problem must be accounted for and a saturated queue must drain again.
do
	local storm = Harness.new(outDir)
	local module = storm.services.ServerScriptService.RoGrid._Inspector
	local observer = storm.server.require(module)
	observer.start()
	local received, drops, recovered = 0, 0, false
	module.Live.Batch.Event:Connect(function(raw)
		local frame = http:JSONDecode(raw)
		drops = frame.dropped.problems
		for _, record in frame.records do
			if record.message == "storm" then received += 1 end
			if record.message == "after drain" then recovered = true end
		end
	end)
	for _ = 1, 12000 do storm.server.log:_fire("storm", enum.MessageType.MessageWarning) end
	storm.advance(1)
	storm.stepHeartbeat()
	assert(received > 0 and drops > 0 and received + drops == 12000)
	storm.server.log:_fire("after drain", enum.MessageType.MessageWarning)
	storm.close()
	assert(recovered and received + drops == 12000)
end
