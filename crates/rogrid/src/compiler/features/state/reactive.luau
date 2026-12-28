--!strict
-- Shared by the two runtimes. A signal belongs to the scheduler only while it
-- has listeners. Evaluate a getter once per signal, even with multiple listeners.
type Reader = () -> unknown
type Handler = (unknown, unknown) -> ()
type Listener = {
	Connected: boolean,
	Disconnect: (self: Listener) -> (),
	once: boolean,
	callback: Handler,
}
type Cell = { value: unknown }
type Notification = { key: unknown, value: unknown }
type Job = {
	read: Reader,
	worker: thread?,
	revision: number,
	poll: boolean,
	kind: string,
	listeners: { Listener },
	entries: { [unknown]: Cell },
	initialized: boolean,
	disconnected: boolean,
	last: unknown,
	warned: boolean,
	stopped: boolean,
	cleanup: (() -> ())?,
}
-- Entry subscriptions each own a job. Keep their connection order as well
-- as the order within a shared signal, with constant-time job removal.
type Registry = {
	first: Job?,
	last: Job?,
	links: { [Job]: { previous: Job?, following: Job? } },
}
local jobs: Registry = { first = nil, last = nil, links = {} }
local frameJobs: Registry = { first = nil, last = nil, links = {} }
local scheduled: { Job }? = {}
local revision = 0
local bindings: { [Instance]: { [string]: Listener } } =
	(setmetatable({}, { __mode = "k" }) :: unknown) :: { [Instance]: { [string]: Listener } }

local function register(registry: Registry, j: Job)
	local last = registry.last
	registry.links[j] = { previous = last, following = nil }
	if last then
		registry.links[last].following = j
	else
		registry.first = j
	end
	registry.last = j
end

local function unregister(registry: Registry, j: Job)
	local link = registry.links[j]
	local previous, following = link.previous, link.following
	if previous then
		registry.links[previous].following = following
	else
		registry.first = following
	end
	if following then
		registry.links[following].previous = previous
	else
		registry.last = previous
	end
	registry.links[j] = nil
end

local function job(kind: string, read: Reader, poll: boolean?): Job
	return {
		kind = kind, read = read, revision = revision, worker = nil, poll = poll == true, listeners = {}, entries = {},
		initialized = false, disconnected = false, last = nil, warned = false, stopped = false, cleanup = nil,
	}
end

local function disconnectAll(j: Job)
	j.stopped = true
	j.worker = nil
	for _, listener in table.clone(j.listeners) do
		listener:Disconnect()
	end
end

local function report(j: Job, err: unknown)
	if not j.warned then
		j.warned = true
		warn("__ROGRID_READ_FAILED__" .. tostring(err))
	end
end

-- Reuse one coroutine per expression. Only the scheduler can yield the
-- completion token, so a yielding getter cannot stall a render or a flush.
local completed = newproxy(false)
local function worker(read: Reader): thread
	return coroutine.create(function()
		while true do
			coroutine.yield(completed, (read()))
		end
	end)
end

local function sample(j: Job): (boolean, unknown)
	local co = j.worker or worker(j.read)
	j.worker = co
	local ok, token, value = coroutine.resume(co)
	if not ok then
		j.worker = nil
		report(j, token)
		return false, nil
	end
	if token ~= completed then
		warn("__ROGRID_YIELD__")
		disconnectAll(j)
		task.cancel(co)
		return false, nil
	end
	j.revision = revision
	return true, value
end

local function dispatch(listener: Listener, a: unknown, b: unknown)
	if not listener.Connected then
		return
	end
	if listener.once then
		listener:Disconnect()
	end
	task.spawn(function()
		local ok, err = pcall(listener.callback, a, b)
		if not ok then
			warn("__ROGRID_LISTENER_FAILED__" .. tostring(err))
		end
	end)
end

local function fire(j: Job, a: unknown, b: unknown)
	-- A listener can disconnect or subscribe another listener during dispatch.
	for _, listener in table.clone(j.listeners) do
		dispatch(listener, a, b)
	end
end

local function updateValue(j: Job, value: unknown): boolean
	local prev = j.last
	local nextValue = if j.kind == "on" then captureValue(prev, value) else value
	if j.initialized and (prev == nextValue or (prev ~= prev and nextValue ~= nextValue)) then
		return false
	end
	local publish = j.initialized or j.kind == "live"
	j.initialized = true
	j.last = nextValue
	if publish then
		fire(j, nextValue, prev)
	end
	return publish
end

local function entryValue(j: Job, key: unknown, cell: Cell): unknown
	if j.kind ~= "getter" then
		return cell.value
	end
	-- Read through the map so a row is fresh even when its binding runs before
	-- this signal in the batch, or the originating connection was a Once.
	return function(): unknown
		local ok, map = pcall(j.read)
		if ok and typeof(map) == "table" then
			local current = rawget(map :: Map, key)
			if current ~= nil then
				cell.value = current
			end
		end
		return cell.value
	end
end

local function updateEntries(j: Job, value: unknown, initial: Listener?): boolean
	if value ~= nil and typeof(value) ~= "table" then
		error("__ROGRID_EXPECTED_MAP__")
	end
	local map = value :: Map?
	-- Finish the entire comparison before a callback can resize the source
	-- map, disconnect its listener, or recursively start another evaluation.
	local pending: { Notification } = {}
	for key, cell in j.entries do
		if map == nil or rawget(map, key) == nil then
			j.entries[key] = nil
			if initial == nil and j.kind == "removed" then
				table.insert(pending, { key = key, value = cell.value })
			end
		end
	end
	if map then
		for key, row in map do
			local cell = j.entries[key]
			local added = cell == nil
			if added then
				cell = { value = row :: unknown } :: Cell
				j.entries[key] = cell
			else
				cell.value = row
			end
			if j.kind ~= "removed" and (initial or added) then
				table.insert(pending, { key = key, value = entryValue(j, key, cell) })
			end
		end
	end
	for _, item in pending do
		if initial then
			dispatch(initial, item.key, item.value)
			if not initial.Connected then
				break
			end
		else
			fire(j, item.key, item.value)
		end
	end
	return #pending > 0
end

local function evaluate(j: Job, initial: Listener?): boolean
	local ok, value = sample(j)
	if j.kind == "on" or j.kind == "live" then
		return ok and updateValue(j, value)
	end
	-- A hidden parent can make a nested map read throw. The failed sample
	-- carries nil, so remove all previously visible entries in either case.
	return updateEntries(j, value, initial)
end

local function runJob(j: Job, initial: Listener?): boolean
	local ok, result = pcall(evaluate, j, initial)
	if not ok then
		report(j, result)
	end
	return ok and result == true
end

local function stepJobs(frameOnly: boolean): boolean
	if not frameOnly then
		revision += 1
	end
	-- Callbacks may add and remove jobs. Keep iteration independent of changes
	-- to the registry. A reentrant step borrows a separate work list.
	local batch: { Job } = scheduled or {}
	scheduled = nil
	local source = if frameOnly then frameJobs else jobs
	local current = source.first
	while current do
		table.insert(batch, current)
		current = source.links[current].following
	end
	local callbacks = false
	for _, j in batch do
		if source.links[j] and runJob(j, nil) and j.kind ~= "live" then
			callbacks = true
		end
	end
	table.clear(batch)
	scheduled = batch
	return callbacks
end

local function connect(j: Job, callback: Handler, once: boolean): Listener
	local listener: Listener = {
		Connected = not j.stopped,
		callback = callback,
		once = once,
		Disconnect = function(self: Listener)
			if self.Connected then
				self.Connected = false
				table.remove(j.listeners, table.find(j.listeners, self))
				if #j.listeners == 0 then
					unregister(jobs, j)
					if j.poll then
						unregister(frameJobs, j)
					end
					j.worker = nil
					j.disconnected = true
					j.initialized = false
					j.last = nil
					table.clear(j.entries)
					if j.cleanup then
						j.cleanup()
					end
				end
			end
		end,
	}
	if listener.Connected then
		table.insert(j.listeners, listener)
		if #j.listeners == 1 then
			register(jobs, j)
			if j.poll then
				register(frameJobs, j)
			end
		end
		if j.kind == "on" then
			-- A patch may have arrived after signal creation but before the
			-- first connection. Catch up without firing inside Connect.
			if j.disconnected then
				-- Disconnected intervals are never replayed. Take a new baseline
				-- even for frame-dependent values that changed without a patch.
				j.disconnected = false
				runJob(j, nil)
			elseif j.revision ~= revision then
				task.defer(function()
					if jobs.links[j] and j.revision ~= revision then
						runJob(j, nil)
					end
				end)
			end
		elseif j.kind ~= "live" then
			runJob(j, listener)
		end
	end
	return listener
end

local function signal(j: Job)
	-- Each entry subscription starts with its own set of keys. A second
	-- Connect must never consume changes pending for an earlier listener.
	local function subscription(): Job
		return if j.kind == "on" then j else job(j.kind, j.read, j.poll)
	end
	return {
		__CONNECT__ = function(_self: unknown, callback: Handler)
			return connect(subscription(), callback, false)
		end,
		__ONCE__ = function(_self: unknown, callback: Handler)
			return connect(subscription(), callback, true)
		end,
		__WAIT__ = function(_self: unknown): (unknown, unknown)
			local waiting = coroutine.running()
			local immediate = false
			local first: unknown, second: unknown = nil, nil
			local listener = connect(subscription(), function(a, b)
				if coroutine.status(waiting) == "suspended" then
					task.spawn(waiting, a, b)
				else
					immediate, first, second = true, a, b
				end
			end, true)
			if immediate then
				return first, second
			end
			if not listener.Connected then
				error("__ROGRID_DISCONNECTED__")
			end
			return coroutine.yield()
		end,
	}
end

local function on(read: Reader, poll: boolean?)
	local j = job("on", read, poll)
	-- Capture at creation. A later Connect observes a render-to-effect change
	-- on the next evaluation without replaying an initial event.
	runJob(j, nil)
	return signal(j)
end

local function added(read: Reader, poll: boolean?, getter: boolean?)
	return signal(job(if getter then "getter" else "added", read, poll))
end

local function removed(read: Reader, poll: boolean?)
	return signal(job("removed", read, poll))
end

local function live(target: Instance, prop: string, read: Reader, poll: boolean?)
	assert(typeof(target) == "Instance", "RoGrid: __ROGRID_LIVE_TARGET_ERROR__")
	local props = bindings[target]
	if not props then
		props = {}
		bindings[target] = props
	end
	local old = props[prop]
	if old then
		old:Disconnect()
	end
	local j = job("live", read, poll)
	local listener = connect(j, function(value)
		local ok, err = pcall(function()
			((target :: unknown) :: { [string]: unknown })[prop] = value
		end)
		if not ok then
			report(j, err)
		end
	end, false)
	props[prop] = listener
	local destroying = target.Destroying:Once(function()
		listener:Disconnect()
	end)
	j.cleanup = function()
		destroying:Disconnect()
		props[prop] = nil
	end
	runJob(j, nil)
end
