--!strict
-- The plugin and game have separate module caches. Only sealed batches cross
-- this boundary, and only the accepted Play server can forward them.
local Http = game:GetService("HttpService")
local Server = game:GetService("ServerScriptService")
local Config = require("./config")
local Transport = require("./transport")

export type Handle = {
	onReady: (callback: () -> ()) -> (),
	resume: (socket: Transport.SocketHandle, failed: () -> ()) -> (),
	pause: () -> (),
	message: (msg: Transport.ServerMessage) -> (),
	destroy: () -> (),
}
type Frame = { raw: string, terminal: boolean }
type Bridge = { read: BindableFunction, batch: BindableEvent, run: string, build: string, mixed: boolean }
local Live = {}

local function discover(): Bridge?
	local root = Server:FindFirstChild(Config.ROGRID_FOLDER_NAME)
	local module = if root then root:FindFirstChild(Config.GENERATED_INSPECTOR_MODULE) else nil
	if not module or not module:IsA("ModuleScript") then
		return nil
	end
	local folder = module:FindFirstChild(Config.LIVE_FOLDER)
	if
		not folder
		or not folder:IsA("Folder")
		or folder:GetAttribute(Config.LIVE_ATTR_VERSION) ~= Config.PROTOCOL_VERSION
	then
		return nil
	end
	local read, batch = folder:FindFirstChild(Config.LIVE_READ), folder:FindFirstChild(Config.LIVE_BATCH)
	local run, build, mixed =
		folder:GetAttribute(Config.LIVE_ATTR_RUN),
		folder:GetAttribute(Config.ATTR_BUILD),
		folder:GetAttribute(Config.LIVE_ATTR_MIXED)
	if not read or not read:IsA("BindableFunction") or not batch or not batch:IsA("BindableEvent") then
		return nil
	end
	if
		typeof(run) ~= "string"
		or #run ~= Config.LIVE_GUID_CHARS
		or typeof(build) ~= "string"
		or #build ~= Config.LIVE_BUILD_BYTES * 2
		or typeof(mixed) ~= "boolean"
	then
		return nil
	end
	return { read = read, batch = batch, run = run, build = build, mixed = mixed }
end

function Live.create(): Handle
	local bridge: Bridge? = nil
	local socket: Transport.SocketHandle? = nil
	local ready, opening, alive = false, false, true
	local ack, sent, gen, floor = 0, 0, 0, 0
	local needSnapshot = false
	local nextSnapshot = 0
	local lastAck = 0
	local worker: thread? = nil
	local batchConn: RBXScriptConnection? = nil
	local notify: (() -> ())? = nil
	local fail: () -> () = function() end
	local pending: { [number]: Frame } = {}
	local function pause()
		gen += 1
		ready, opening = false, false
		socket = nil
		table.clear(pending)
		if worker and coroutine.running() ~= worker then
			pcall(task.cancel, worker)
		end
		worker = nil
	end
	local function cache(binding: Bridge, raw: unknown)
		if typeof(raw) ~= "string" or #raw > Config.COMPANION_MAX_WS_FRAME_BYTES then
			return
		end
		local ok, decoded = pcall(Http.JSONDecode, Http, raw)
		if not ok or typeof(decoded) ~= "table" then
			return
		end
		local data = decoded :: { [string]: unknown }
		local n = data.seq
		if
			data.type ~= "live_batch"
			or data.runId ~= binding.run
			or data.build ~= binding.build
			or typeof(data.final) ~= "boolean"
		then
			return
		end
		if typeof(n) ~= "number" or n % 1 ~= 0 or n <= sent or n > Config.LIVE_SAFE_INTEGER or pending[n] then
			return
		end
		if typeof(data.records) ~= "table" then
			return
		end
		pending[n] = { raw = raw, terminal = data.final }
	end
	local function flush(unloading: boolean)
		local active = socket
		if not active or not ready or (not alive and not unloading) then
			return
		end
		while pending[sent + 1] do
			local frame = pending[sent + 1]
			if sent == math.max(ack, floor) then
				lastAck = os.clock()
			end
			if not active.sendLive(frame.raw, frame.terminal) then
				fail()
				return
			end
			sent += 1
			pending[sent] = nil
			if frame.terminal then
				break
			end
		end
	end
	-- Only this worker invokes the game. Batch callbacks can forward a contiguous
	-- prefix while a read is yielding, but never advance the acknowledged cursor.
	local function replay(binding: Bridge, generation: number)
		while alive and gen == generation and ready do
			if sent > math.max(ack, floor) and (os.clock() - lastAck) * 1000 > Config.LIVE_ACK_TIMEOUT_MS then
				fail()
				return
			end
			local request = needSnapshot and os.clock() >= nextSnapshot
			if request then
				nextSnapshot = os.clock() + Config.SNAPSHOT_RETRY_MS / 1000
			end
			local returned = false
			local timeout = task.delay(Config.LIVE_INVOKE_TIMEOUT_MS / 1000, function()
				if not returned and gen == generation then
					fail()
				end
			end)
			local ok, oldest, newest, raw = pcall(function(): (unknown, unknown, unknown)
				return binding.read:Invoke(ack, request, sent)
			end)
			returned = true
			pcall(task.cancel, timeout)
			if not alive or gen ~= generation then
				return
			end
			if not ok or type(oldest) ~= "number" or type(newest) ~= "number" then
				fail()
				return
			end
			if sent == math.max(ack, floor) and oldest > sent + 1 then
				-- The callback may still hold frames that rolled out of replay.
				local nextSeq = oldest
				for n in pending do
					if n > sent then nextSeq = math.min(nextSeq, n) end
				end
				floor = nextSeq - 1
				sent = floor
				lastAck = os.clock()
				needSnapshot = true
			end
			cache(binding, raw)
			local before = sent
			flush(false)
			if sent == before or sent >= newest then
				task.wait()
			end
		end
	end
	local function attach()
		if not alive then
			return
		end
		local found = discover()
		if bridge and found and bridge.read == found.read and bridge.batch == found.batch then
			return
		end
		if batchConn then
			batchConn:Disconnect()
		end
		flush(false)
		pause()
		bridge = found
		sent, ack, floor, nextSnapshot = 0, 0, 0, 0
		if found then
			batchConn = found.batch.Event:Connect(function(raw: unknown)
				if bridge == found and (opening or ready) then
					cache(found, raw)
					flush(false)
				end
			end)
			if notify then
				notify()
			end
		end
	end
	local added = Server.DescendantAdded:Connect(function(child)
		if child.Name == Config.LIVE_FOLDER or child.Name == Config.LIVE_BATCH or child.Name == Config.LIVE_READ then
			attach()
		end
	end)
	local removed = Server.DescendantRemoving:Connect(function(child)
		if bridge and (child == bridge.read or child == bridge.batch or child:IsAncestorOf(bridge.read)) then
			flush(true)
			task.defer(attach)
		end
	end)
	local function open(binding: Bridge, active: Transport.SocketHandle)
		opening = true
		local generation = gen
		if not active.send({ type = "live_open", runId = binding.run, build = binding.build, buildMixed = binding.mixed }) then
			fail()
			return
		end
		task.delay(Config.LIVE_ACK_TIMEOUT_MS / 1000, function()
			if generation == gen and not ready and alive then
				fail()
			end
		end)
	end
	attach()
	return {
		onReady = function(callback)
			notify = callback
		end,
		pause = pause,
		resume = function(active, failed)
			local binding = bridge
			if not binding or socket then
				return
			end
			socket, fail = active, failed
			open(binding, active)
		end,
		message = function(msg)
			local binding, through, active = bridge, msg.throughSeq, socket
			if not binding or not active or binding.run ~= msg.runId or not through then
				return
			end
			if msg.type == "live_conflict" and not ready then
				-- Leave the accepted Studio session connected. Replay will
				-- supply missed batches when ownership becomes available.
				opening = false
				table.clear(pending)
				gen += 1
				local generation = gen
				task.delay(Config.RECONNECT_INTERVAL_SEC, function()
					if alive and generation == gen and not ready then
						open(binding, active)
					end
				end)
			elseif msg.type == "live_ready" and not ready then
				opening = false
				sent, ack, ready, floor = through, through, true, through
				for n in pending do
					if n <= through then
						pending[n] = nil
					end
				end
				needSnapshot = msg.needSnapshot == true
				lastAck = os.clock()
				worker = task.defer(replay, binding, gen)
			elseif msg.type == "live_ack" and ready and through >= ack and through <= sent then
				ack = through
				lastAck = os.clock()
				needSnapshot = msg.needSnapshot == true
				flush(false)
			end
		end,
		destroy = function()
			alive = false
			added:Disconnect()
			removed:Disconnect()
			if batchConn then
				batchConn:Disconnect()
			end
			flush(true)
			pause()
		end,
	}
end
return Live
