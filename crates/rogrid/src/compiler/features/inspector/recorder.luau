--!strict
-- __CONFIG__
-- __LOG_HOOK__

local Http = game:GetService("HttpService")
local Run = game:GetService("RunService")
local Players = game:GetService("Players")
local origin: number? = nil
local function now(): number
	return if origin then math.max(0, math.floor((os.clock() - origin) * 1000)) else 0
end

local function playerRef(p: Player): Data
	return { id = p.UserId, name = if validName(p.Name) then p.Name else "Player" }
end
local function cut(reason: string): Data
	return { kind = "cut", reason = reason }
end
local function finite(n: number): boolean
	return n == n and math.abs(n) < math.huge
end
-- A private key distinguishes captured engine values from user tables that
-- happen to have fields named kind, type or text.
local capturedValue = {}
type RawTable = { [unknown]: unknown }
local function project(value: unknown): unknown
	-- A shared subtree can expand exponentially even without a cycle. Stop
	-- only when the projected value alone cannot possibly fit one WS frame.
	local remaining = C.COMPANION_MAX_WS_FRAME_BYTES
	local seen: { [unknown]: boolean } = {}
	local function visit(v: unknown, depth: number): unknown
		if v == nil then
			return { kind = "nil" }
		end
		if typeof(v) == "boolean" then
			return v
		end
		if typeof(v) == "number" then
			return if finite(v) then v else cut("nonfinite")
		end
		if typeof(v) == "string" then
			remaining -= #v
			return if remaining < 0 then cut("size") elseif utf8.len(v) then v else cut("invalid")
		end
		if typeof(v) == "table" then
			local saved = rawget(v :: RawTable, capturedValue)
			if saved then return saved end
			if seen[v] then
				return cut("cycle")
			end
			if depth >= C.LIVE_MAX_RECURSION_DEPTH then
				return cut("depth")
			end
			seen[v] = true
			local entries: { Data } = {}
			local partial = false
			for k, child in next, v :: { [unknown]: unknown } do
				if (typeof(k) == "string" and utf8.len(k)) or (typeof(k) == "number" and finite(k)) then
					remaining -= #('{"key":,"value":}') + (if typeof(k) == "string" then #k else 0)
					if remaining < 0 then
						break
					end
					table.insert(entries, { key = k, value = visit(child, depth + 1) } :: Data)
				else
					partial = true
				end
			end
			seen[v] = nil
			return { kind = "table", entries = entries, partial = partial, count = if partial then nil else #entries }
		end
		if typeof(v) == "Instance" then
			return { kind = "roblox", type = v.ClassName, text = textValue(v.Name) }
		end
		if
			typeof(v) == "Vector3"
			or typeof(v) == "Vector2"
			or typeof(v) == "CFrame"
			or typeof(v) == "Color3"
			or typeof(v) == "EnumItem"
		then
			return { kind = "roblox", type = typeof(v), text = tostring(v) }
		end
		return cut("unsupported")
	end
	local projected = visit(value, 0)
	return if remaining < 0 then cut("size") else projected
end

local dropped = { normal = 0, problems = 0, logs = 0, state = 0 }
-- Unlink superseded samples in constant time. Only the first and latest
-- successes for each key survive a seal interval, with the full call count.
type Node = { row: Data, prev: Node?, next: Node? }
type Queue = { head: Node?, tail: Node?, size: number }
local normal: Queue = { size = 0 }
local problems: Queue = { size = 0 }
local first: { [string]: boolean } = {}
local hot: { [string]: Node } = {}
local function unlink(list: Queue, node: Node)
	list.size -= 1
	if node.prev then node.prev.next = node.next else list.head = node.next end
	if node.next then node.next.prev = node.prev else list.tail = node.prev end
end
local function queue(row: Data, problem: boolean, key: string?)
	row.atMs = now()
	local list = if problem then problems else normal
	-- Allow a coalesced replacement even at capacity. Bound the backlog
	-- before touching the per-key indexes, including during a stalled seal.
	local prior = if key and not problem then hot[key] else nil
	if prior then
		row.count = (prior.row.count :: number) + 1
		unlink(list, prior)
	elseif list.size >= C.LIVE_PENDING_PER_QUEUE then
		if problem then
			dropped.problems += 1
		elseif row.kind == "log" then
			dropped.logs += 1
		else
			dropped.normal += 1
		end
		return
	end
	local node: Node = { row = row }
	list.size += 1
	if key and not problem then
		if first[key] then
			hot[key] = node
		else
			first[key] = true
		end
	end
	node.prev = list.tail
	if list.tail then list.tail.next = node else list.head = node end
	list.tail = node
end

local names: { [string]: { string } } = {}
local function describe(wire: string, params: { string })
	names[wire] = params
end
-- Snapshot mutable data before checks and handlers. Preserve aliases in
-- this private copy so even a shared subtree costs only one traversal.
-- Only materialize the wire entries for samples that survive coalescing.
type Tuple = { [number]: unknown, n: number }
local function capture(...: unknown): Tuple
	local tuple: Tuple = table.pack(...)
	local copies: { [unknown]: RawTable } = {}
	local function own(v: unknown, depth: number): unknown
		if typeof(v) == "table" then
			if copies[v] then return copies[v] end
			if depth >= C.LIVE_MAX_RECURSION_DEPTH then
				return { [capturedValue] = cut("depth") }
			end
			local copy: RawTable = {}
			copies[v] = copy
			for key, child in next, v :: RawTable do
				if typeof(key) == "string" or typeof(key) == "number" then
					copy[key] = own(child, depth + 1)
				else
					-- An unsupported key makes the table partial. Never retain it.
					copy[false] = true
				end
			end
			return copy
		end
		if typeof(v) == "Instance" then
			return { [capturedValue] = { kind = "roblox", type = v.ClassName, text = textValue(v.Name) } }
		end
		if typeof(v) == "function" or typeof(v) == "thread" or typeof(v) == "userdata" then
			return { [capturedValue] = cut("unsupported") }
		end
		return v
	end
	for i = 1, tuple.n do
		tuple[i] = own(tuple[i], 0)
	end
	return tuple
end
local function materialize(row: Data)
	local params = names[row.wire :: string] or {}
	local tuple = row.args :: Tuple
	local result: { Data } = {}
	for i = 1, math.max(tuple.n, #params) do
		local name = params[i] or (if #params > 0 then "extra" .. (i - #params) else "arg" .. i)
		table.insert(result, { name = name, value = project(tuple[i]) } :: Data)
	end
	row.args = result
	if row.returns then
		local returns = row.returns :: Tuple
		local values: { unknown } = {}
		for i = 1, returns.n do
			values[i] = project(returns[i])
		end
		row.returns = values
	end
end
local function beginCall(
	wire: string,
	actor: Player,
	request: boolean,
	unreliable: boolean,
	checks: boolean,
	...: unknown
): Data
	return {
		kind = "remote",
		wire = wire,
		direction = "client_to_server",
		actor = playerRef(actor),
		call = if request then "request" else "event",
		unreliable = unreliable,
		args = capture(...),
		checks = if checks then "passed" else "none",
		validation = "passed",
		count = 1,
	}
end
local function finishCall(
	row: Data?,
	outcome: string,
	index: unknown,
	reason: unknown,
	trace: unknown,
	started: unknown,
	returns: unknown
)
	if not row then
		return
	end
	row.outcome = outcome
	if outcome == "rejected" then
		row.validation = "failed"
		row.checks = "skipped"
		if typeof(index) == "number" then
			local value = (row.args :: Tuple)[index]
			local actual = reason
			local saved = if typeof(value) == "table" then rawget(value :: RawTable, capturedValue) else nil
			if typeof(saved) == "table" and (saved :: Data).kind == "roblox" then
				actual = (saved :: Data).type
			end
			reason = if index == 0
				then "unexpected extra arguments"
				else "argument " .. index .. " got " .. tostring(actual)
		end
	elseif outcome == "blocked" or outcome == "check_error" then
		row.checkIndex = index
		row.checks = "failed"
	end
	if typeof(reason) == "string" then
		row.reason = textValue(reason)
	end
	if typeof(trace) == "string" then
		row.stack = frames(trace)
	end
	if typeof(started) == "number" then
		row.handlerUs = math.max(0, math.floor((os.clock() - started) * 1000000))
	end
	if typeof(returns) == "table" then
		local tuple = returns :: Tuple
		row.returns = capture(table.unpack(tuple, 1, tuple.n))
	end
	queue(row, outcome ~= "ok", (row.wire :: string) .. ":" .. tostring((row.actor :: Data).id))
end
local function send(
	wire: string,
	unreliable: boolean,
	mode: string,
	target: Player | { Player },
	skip: { [Player]: boolean }?,
	queued: boolean,
	failure: unknown,
	...: unknown
)
	local players: { Data } = {}
	local seen: { [Player]: boolean } = {}
	local list: { Player } = if typeof(target) == "table" then target else { target }
	for _, player in list do
		if not seen[player] and (not skip or not skip[player]) then
			seen[player] = true
			table.insert(players, playerRef(player))
		end
	end
	local key = wire .. ":" .. mode .. Http:JSONEncode(players)
	local row: Data = {
		kind = "remote",
		wire = wire,
		direction = "server_to_client",
		call = "event",
		unreliable = unreliable,
		target = { mode = mode, players = players, count = #players, partial = false },
		args = capture(...),
		queued = queued,
		validation = "skipped",
		checks = "none",
		outcome = if failure ~= nil then "send_error" else "ok",
		count = 1,
	}
	if failure ~= nil then
		row.reason = if typeof(failure) == "string" then textValue(failure) else "send failed"
	end
	queue(row, failure ~= nil, key)
end

-- Cache immutable row projections. Checkpoints walk stable keys in slices.
local cache: { [string]: Data } = {}
local dirty: { [string]: Data } = {}
local dirtyOrder: { string } = {}
local needsSnapshot = false
local dirtyCursor = 1
local checkpoint: { Data } = {}
local cursor = 1
local teams: { [Team]: number } = setmetatable({}, { __mode = "k" }) :: { [Team]: number }
local teamId = 0
local function update(key: string, row: Data)
	cache[key] = if row.op == "remove" then nil else row
	-- The pending declaration must precede baseline rows even if the store
	-- becomes ready before the first batch. Only the ready status coalesces.
	if row.kind == "store" and row.ready == false then
		key ..= "\0pending"
	end
	if not dirty[key] then
		table.insert(dirtyOrder, key)
	end
	dirty[key] = row
end
local function registerStore(wire: string, kind: string, public: boolean)
	update(
		wire,
		{ kind = "store", wire = wire, storeKind = kind, public = public, ready = false, rowCount = 0, partial = false, atMs = now() }
	)
end
local function storeStatus(wire: string, count: number, partial: boolean)
	local old = cache[wire]
	if not old or (old.ready and old.rowCount == count and old.partial == partial) then
		return
	end
	local status = table.clone(old)
	status.ready, status.rowCount, status.partial, status.atMs = true, count, partial, now()
	update(wire, status)
end
local function observeRow(wire: string, key: unknown, value: unknown, access: { [Player]: boolean }?, invalid: boolean)
	local store = cache[wire]
	if not store then
		return
	end
	local k: Data = { kind = "global" }
	local identity = "global"
	if store.storeKind == "player" then
		k = { kind = "player", player = playerRef(key :: Player) }
		identity = "p" .. tostring((key :: Player).UserId)
	elseif store.storeKind == "dict" then
		if typeof(key) == "Instance" and key:IsA("Team") then
			if not teams[key] then
				teamId += 1
				teams[key] = teamId
			end
			local name = key.Name
			k = { kind = "team", id = teams[key], name = if validName(name) then name else "Team" }
			identity = "t" .. tostring(teams[key])
		elseif
			(typeof(key) == "string" and utf8.len(key))
			or (typeof(key) == "number" and finite(key))
		then
			k = { kind = typeof(key), value = key }
			identity = typeof(key) .. ":" .. Http:JSONEncode(key)
		else
			dropped.state += 1
			return
		end
	end
	local exceptions: { Data } = {}
	if access then
		for p in access do
			if p.Parent then
				table.insert(exceptions, playerRef(p))
			end
		end
	end
	local row: Data = {
		kind = "row",
		atMs = now(),
		wire = wire,
		key = k,
		op = if invalid then "invalid" elseif value == nil then "remove" else "put",
		viewersPartial = invalid and access == nil,
	}
	if not invalid or access then
		row[if store.public then "exclusions" else "grants"] = exceptions
	end
	if value ~= nil and not invalid then
		row.value = project(value)
	end
	update(wire .. "\0" .. identity, row)
end

local function log(row: Data, player: Player?)
	row.kind, row.side = "log", if player then "client" else "server"
	if player then
		row.player = playerRef(player)
	end
	queue(row, row.level == "error" or row.level == "warning", nil)
end
local function validLog(item: unknown): boolean
	if typeof(item) ~= "table" then
		return false
	end
	local data = item :: Data
	for key in data do
		if key ~= "level" and key ~= "message" and key ~= "source" and key ~= "line" and key ~= "stack" then
			return false
		end
	end
	if typeof(data.message) ~= "string" then
		return false
	end
	if data.level ~= "error" and data.level ~= "warning" and data.level ~= "info" and data.level ~= "output" then
		return false
	end
	if
		data.source ~= nil
		and (
			typeof(data.source) ~= "string"
			or #data.source == 0
			or not validName(data.source)
		)
	then
		return false
	end
	if (data.source == nil) ~= (data.line == nil) then
		return false
	end
	if
		data.line ~= nil
		and (typeof(data.line) ~= "number" or data.line % 1 ~= 0 or data.line < 1 or data.line > C.LIVE_SAFE_INTEGER)
	then
		return false
	end
	if data.stack ~= nil then
		if typeof(data.stack) ~= "table" then
			return false
		end
		for i, frame in data.stack :: { unknown } do
			if typeof(i) ~= "number" or typeof(frame) ~= "table" then
				return false
			end
			local f = frame :: Data
			for key in f do
				if key ~= "source" and key ~= "line" then
					return false
				end
			end
			if
				typeof(f.source) ~= "string"
				or #f.source == 0
				or not validName(f.source)
				or typeof(f.line) ~= "number"
				or f.line < 1
				or f.line > C.LIVE_SAFE_INTEGER
				or f.line % 1 ~= 0
			then
				return false
			end
		end
	end
	return true
end
local function relay(root: Instance)
	if root:FindFirstChild(C.INSPECTOR_LOG_REMOTE) then
		dropped.logs += 1
		return
	end
	local remote = Instance.new("RemoteEvent")
	remote.Name = C.INSPECTOR_LOG_REMOTE
	remote:SetAttribute(C.ATTR_ROGRID_BUILD, C.build)
	local seq: { [Player]: number } = {}
	Players.PlayerRemoving:Connect(function(player)
		seq[player] = nil
	end)
	remote.OnServerEvent:Connect(function(player, raw: unknown, ...: unknown)
		if typeof(raw) ~= "string" or select("#", ...) ~= 0 then
			return
		end
		local ok, decoded = pcall(Http.JSONDecode, Http, raw)
		if not ok or typeof(decoded) ~= "table" then
			return
		end
		local data = decoded :: Data
		for key in data do
			if key ~= "logs" and key ~= "seq" then
				return
			end
		end
		local n = data.seq
		if
			typeof(n) ~= "number"
			or n % 1 ~= 0
			or n > C.LIVE_SAFE_INTEGER
			or n <= (seq[player] or 0)
			or typeof(data.logs) ~= "table"
		then
			return
		end
		local items = data.logs :: { Data }
		if #items == 0 then
			return
		end
		for i, item in items do
			if typeof(i) ~= "number" or not validLog(item) then
				return
			end
		end
		seq[player] = n
		for _, item in items do
			log(item, player)
		end
	end)
	remote.Parent = root
end

-- Chunking is a transport choice. Only a value that cannot fit even by
-- itself in one frame is replaced. Preserve neighboring arguments and rows.
local oversized = "<value exceeds WebSocket frame size>"
local function encodeRecord(row: Data, available: number): string
	if row.kind == "remote" then
		materialize(row)
	end
	local encoded = Http:JSONEncode(row)
	if #encoded <= available then
		return encoded
	end
	type Candidate = { size: number, replace: () -> () }
	local candidates: { Candidate } = {}
	local function offer(value: unknown, replace: () -> ())
		if value ~= nil then
			table.insert(candidates, { size = #Http:JSONEncode(value), replace = replace })
		end
	end
	offer(row.value, function() row.value = cut("size") end)
	offer(row.message, function() row.message = oversized end)
	offer(row.reason, function() row.reason = oversized end)
	offer(row.stack, function()
		row.stack = nil
		if row.message then row.message = (row.message :: string) .. " <stack exceeds frame size>" end
		if row.reason then row.reason = (row.reason :: string) .. " <stack exceeds frame size>" end
	end)
	if row.args then
		for _, arg in row.args :: { Data } do
			offer(arg.value, function() arg.value = cut("size") end)
		end
	end
	if row.returns then
		local values = row.returns :: { unknown }
		for i, value in values do
			offer(value, function() values[i] = cut("size") end)
		end
	end
	if row.target then
		local target = row.target :: Data
		offer(target.players, function() target.players, target.partial = {}, true end)
	end
	for _, key in { "grants", "exclusions" } do
		offer(row[key], function() row[key], row.viewersPartial = {}, true end)
	end
	table.sort(candidates, function(a: Candidate, b: Candidate) return a.size > b.size end)
	for _, candidate in candidates do
		candidate.replace()
		encoded = Http:JSONEncode(row)
		if #encoded <= available then
			return encoded
		end
	end
	-- An oversized key cannot be shortened without aliasing a different row.
	error("record identity exceeds frame size")
end

local started = false
local function start()
	if started or not Run:IsStudio() or not Run:IsServer() then
		return
	end
	started = true
	origin = os.clock()
	local root = game:GetService("ReplicatedStorage").RoGrid
	local runId = Http:GenerateGUID(false)
	local folder = Instance.new("Folder")
	folder.Name = C.LIVE_FOLDER
	folder:SetAttribute(C.LIVE_ATTR_RUN, runId)
	folder:SetAttribute(C.ATTR_ROGRID_BUILD, C.build)
	folder:SetAttribute(C.LIVE_ATTR_MIXED, root:GetAttribute(C.ATTR_ROGRID_BUILD) ~= C.build)
	folder:SetAttribute(C.LIVE_ATTR_VERSION, C.COMPANION_PROTOCOL_VERSION)
	local read = Instance.new("BindableFunction")
	read.Name = C.LIVE_READ
	read.Parent = folder
	local batch = Instance.new("BindableEvent")
	batch.Name = C.LIVE_BATCH
	batch.Parent = folder
	local ring: { [number]: string } = {}
	local seq, ack, last, snapshot, retry = 0, 0, 0, 0, 0
	local consumer, sealed, backlog = false, false, false
	-- Keep unacknowledged problems outside the ordinary replay ring. Reuse
	-- their original sequence so reconnects cannot double-count them.
	type Saved = { seq: number, raw: string, count: number }
	local startup: { Saved } = {}
	local savedBytes = 0
	local function forget()
		local saved = table.remove(startup, 1) :: Saved
		savedBytes -= #saved.raw
	end
	read.OnInvoke = function(after: unknown, request: unknown, sent: unknown): (number, number, string?)
		local oldest = math.max(1, seq - C.LIVE_REPLAY_BATCHES + 1)
		if typeof(after) ~= "number" or after % 1 ~= 0 or after < 0 or after > seq or typeof(request) ~= "boolean" then
			return oldest, seq, nil
		end
		consumer = true
		ack = math.max(ack, after)
		while startup[1] and startup[1].seq <= ack do
			forget()
		end
		if request and not checkpoint[cursor] and now() >= retry then
			needsSnapshot = true
		end
		local nextSeq = after + 1
		if typeof(sent) == "number" and sent % 1 == 0 and sent >= after and sent <= seq then
			nextSeq = sent + 1
		end
		if nextSeq < oldest then
			for _, saved in startup do
				if saved.seq >= oldest then break end
				if saved.seq >= nextSeq then
					return saved.seq, seq, saved.raw
				end
			end
		end
		return oldest, seq, ring[math.max(nextSeq, oldest)]
	end

	local function pending(): boolean
		return normal.head ~= nil or problems.head ~= nil or dirtyOrder[dirtyCursor] ~= nil or checkpoint[cursor] ~= nil
	end
	local function seal(final: boolean)
		if sealed then
			return
		end
		local t = now()
		local deadline = os.clock() + C.HEARTBEAT_BUDGET_US / 1000000
		if needsSnapshot and not checkpoint[cursor] then
			needsSnapshot = false
			retry = t + C.SNAPSHOT_RETRY_MS
			snapshot += 1
			checkpoint = { { kind = "snapshot_begin" } :: Data }
			for _, row in cache do
				if row.kind == "store" then
					table.insert(checkpoint, row)
				end
			end
			for _, row in cache do
				if row.kind == "row" then
					table.insert(checkpoint, row)
				end
			end
			-- Invalid rows are complete observations. Only a lost checkpoint
			-- record (see append) makes the whole snapshot incomplete.
			table.insert(checkpoint, { kind = "snapshot_end", partial = false } :: Data)
			cursor, dirtyCursor = 1, 1
			table.clear(dirty)
			table.clear(dirtyOrder)
		end
		local players: { Data } = {}
		-- Studio can start tearing down player instances during BindToClose.
		-- Loss of the roster must never prevent the terminal batch.
		local rosterOk = pcall(function()
			for _, p in Players:GetPlayers() do
				table.insert(players, playerRef(p))
			end
		end)
		local frame = {
			type = "live_batch", runId = runId, build = C.build, seq = seq + 1,
			atMs = t, players = players, playersPartial = not rosterOk, dropped = dropped, final = false,
		}
		local records: { string } = {}
		local protected: { string } = {}
		local function envelope(): string
			return Http:JSONEncode(frame):sub(1, -2) .. ',"records":['
		end
		local prefix = envelope()
		if #prefix + 2 >= C.COMPANION_MAX_WS_FRAME_BYTES then
			frame.players, frame.playersPartial = {}, true
			prefix = envelope()
		end
		local payloadBytes = 0
		local function publish(terminal: boolean)
			frame.final = terminal
			prefix = envelope()
			if #prefix + payloadBytes + 2 > C.COMPANION_MAX_WS_FRAME_BYTES then
				frame.players, frame.playersPartial = {}, true
				prefix = envelope()
			end
			local encoded = prefix .. table.concat(records, ",") .. "]}"
			seq += 1
			last, sealed = t, terminal
			ring[seq - C.LIVE_REPLAY_BATCHES] = nil
			ring[seq] = encoded
			if #protected > 0 then
				local raw = if #protected == #records then encoded else prefix .. table.concat(protected, ",") .. "]}"
				table.insert(startup, { seq = seq, raw = raw, count = #protected })
				savedBytes += #raw
				while savedBytes > C.LIVE_RUN_MEMORY_BYTES do
					dropped.problems += startup[1].count
					forget()
				end
			end
			-- A listener can disappear while closing. The sealed batch remains
			-- readable from the ring even if notification fails.
			pcall(batch.Fire, batch, encoded)
			if not terminal then
				table.clear(records)
				table.clear(protected)
				frame.seq = seq + 1
				prefix = envelope()
				payloadBytes = 0
			end
		end
		local worked = false
		local function timeLeft(): boolean
			return final or not worked or os.clock() < deadline
		end
		local function append(row: Data, problem: boolean)
			worked = true
			local ok, raw = pcall(encodeRecord, table.clone(row), C.COMPANION_MAX_WS_FRAME_BYTES - #prefix - 2)
			if not ok then
				if row.kind == "row" or row.kind == "store" then
					dropped.state += 1
					if checkpoint[cursor] then checkpoint[#checkpoint].partial = true end
				elseif problem then
					dropped.problems += 1
				else
					dropped.normal += 1
				end
				raw = Http:JSONEncode({ kind = "log", atMs = t, side = "server", level = "warning", message = "RoGrid: unable to encode record within WebSocket frame" })
			end
			if #records > 0 and #prefix + payloadBytes + #raw + 3 > C.LIVE_CHUNK_BYTES then
				publish(false)
			end
			payloadBytes += #raw + (if #records == 0 then 0 else 1)
			table.insert(records, raw)
			if problem then table.insert(protected, raw) end
		end
		local function drain(list: Queue)
			while list.head and timeLeft() do
				local node = list.head
				unlink(list, node)
				append(node.row, list == problems)
			end
		end
		drain(problems)
		local slice = 0
		while checkpoint[cursor] and timeLeft() and (final or slice < C.CHECKPOINT_ROWS_PER_TICK) do
			local row = table.clone(checkpoint[cursor])
			row.snapshot, row.atMs = snapshot, t
			append(row, false)
			cursor += 1
			slice += 1
		end
		if not checkpoint[cursor] then
			table.clear(checkpoint)
			while dirtyOrder[dirtyCursor] and timeLeft() do
				local key = dirtyOrder[dirtyCursor]
				append(dirty[key], false)
				dirtyCursor += 1
				dirty[key] = nil
			end
			if dirtyCursor > #dirtyOrder then
				table.clear(dirtyOrder)
				dirtyCursor = 1
			end
		end
		drain(normal)
		table.clear(first)
		table.clear(hot)
		backlog = pending()
		publish(final)
	end
	folder.Parent = script
	local flushLogs = listen(function(row)
		log(row, nil)
	end)
	pcall(relay, root)
	seal(false)
	Run.Heartbeat:Connect(function()
		local interval = if consumer and (pending() or needsSnapshot) then C.SEAL_INTERVAL_MS else C.QUIET_INTERVAL_MS
		if backlog or now() - last >= interval then
			pcall(seal, false)
		end
	end)
	game:BindToClose(function()
		local deadline = os.clock() + C.LIVE_STOP_DRAIN_MS / 1000
		if consumer then
			repeat
				task.wait()
				if pending() then
					pcall(seal, false)
				end
			until os.clock() + C.SEAL_INTERVAL_MS / 1000 >= deadline
		end
		pcall(flushLogs)
		pcall(seal, true)
		while consumer and ack < seq and os.clock() < deadline do
			task.wait()
		end
	end)
end

-- Keep observer failures separate from game dispatch, including early imports.
local function safe<A...>(fn: (A...) -> ()): (A...) -> ()
	return function(...: A...)
		local ok = pcall(fn, ...)
		if not ok then
			dropped.normal += 1
		end
	end
end
return {
	start = start,
	describe = safe(describe),
	send = safe(send),
	finishCall = safe(finishCall),
	registerStore = safe(registerStore),
	observeRow = safe(observeRow),
	storeStatus = safe(storeStatus),
	beginCall = function(...: unknown): Data?
		local ok, ticket = pcall((beginCall :: unknown) :: (...unknown) -> Data, ...)
		return if ok then ticket else nil
	end,
}
