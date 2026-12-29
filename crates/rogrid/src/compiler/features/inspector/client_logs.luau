--!strict
-- __CONFIG__
-- __LOG_HOOK__

local Http = game:GetService("HttpService")
local Run = game:GetService("RunService")
local started = false
local function start()
	if started or not Run:IsStudio() or not Run:IsClient() then
		return
	end
	started = true
	local relay: RemoteEvent? = nil
	local pending: { Data } = {}
	local missed = 0
	listen(function(row)
		if not relay and #pending >= C.LIVE_LOG_PENDING then
			missed += 1
			table.remove(pending, 1)
		end
		table.insert(pending, row)
	end)
	local storage = game:GetService("ReplicatedStorage")
	local function attach(child: Instance)
		if
			child.Name == C.INSPECTOR_LOG_REMOTE
			and child:IsA("RemoteEvent")
			and child:GetAttribute(C.ATTR_ROGRID_BUILD) == C.build
		then
			relay = child
		end
	end
	local function watch(root: Instance)
		if root.Name ~= "RoGrid" then
			return
		end
		root.ChildAdded:Connect(attach)
		local existing = root:FindFirstChild(C.INSPECTOR_LOG_REMOTE)
		if existing then
			attach(existing)
		end
	end
	storage.ChildAdded:Connect(watch)
	local root = storage:FindFirstChild("RoGrid")
	if root then
		watch(root)
	end
	local last, seq = 0, 0
	Run.Heartbeat:Connect(function()
		local remote = relay
		local now = os.clock()
		if not remote or not pending[1] or (now - last) * 1000 < C.LIVE_LOG_INTERVAL_MS then
			return
		end
		last = now
		seq += 1
		local logs = pending
		pending = {}
		if missed > 0 then
			table.insert(logs, 1, { level = "warning", message = string.format("RoGrid: %d client logs expired before relay startup", missed) } :: Data)
			missed = 0
		end
		pcall(function()
			remote:FireServer(Http:JSONEncode({ seq = seq, logs = logs }))
		end)
	end)
end
return { start = start }
