-- Test-only Lune harness that executes RoGrid's unmodified compiled Luau output
-- across a simulated Server and multiple Clients with deterministic Heartbeat/defer control.

local fs = require("@lune/fs")
local luau = require("@lune/luau")

local serde = require("@lune/serde")
local Http = {
	GenerateGUID = function() return "d970fd91-05e8-470c-b4af-c28586f67626" end,
	JSONEncode = function(_, value)
		return (serde.encode("json", value):gsub("{}", "[]"))
	end,
	JSONDecode = function(_, text) return serde.decode("json",text) end,
}
local Harness = {}

local function createSignal()
	local listeners = {}
	return {
		Connect = function(_self, fn)
			local conn = { _fn = fn, Connected = true }
			table.insert(listeners, conn)
			function conn:Disconnect()
				self.Connected = false
			end
			return conn
		end,
		Once = function(self, fn)
			local conn
			conn = self:Connect(function(...)
				conn:Disconnect()
				fn(...)
			end)
			return conn
		end,
		_fire = function(self, ...)
			-- Match Roblox RBXScriptSignal LIFO firing order (newest listener first).
			local snapshot = table.clone(listeners)
			for i = #snapshot, 1, -1 do
				local conn = snapshot[i]
				if conn.Connected then
					conn._fn(...)
				end
			end
		end,
	}
end

local CLASS_PARENTS = {
	Folder = "Instance",
	ModuleScript = "Instance",
	Script = "Instance",
	LocalScript = "Instance",
	BaseRemoteEvent = "Instance",
	RemoteEvent = "BaseRemoteEvent",
	UnreliableRemoteEvent = "BaseRemoteEvent",
	Player = "Instance",
	Team = "Instance",
	BasePart = "Instance",
	Part = "BasePart",
}

local function isA(className, query)
	local current = className
	while current ~= nil do
		if current == query then
			return true
		end
		current = CLASS_PARENTS[current]
	end
	return false
end

local INSTANCE_TAG = newproxy(false)

local function makeInstance(className, name)
	local children = {}
	local attributes = {}
	local propSignals = {}
	local props = {
		ClassName = className,
		Destroying = createSignal(),
		ChildAdded = createSignal(),
		SetAttribute = function(_, key, value) attributes[key] = value end,
		GetAttribute = function(_, key) return attributes[key] end,
		Name = name or className,
		Parent = nil,
		[INSTANCE_TAG] = true,
	}

	local obj
	local mt = {
		__index = function(_self, key)
			if key == "Destroy" then
				return function()
					props.Destroying:_fire()
					obj.Parent = nil
				end
			elseif key == "IsA" then
				return function(_s, query)
					return isA(props.ClassName, query)
				end
			elseif key == "IsAncestorOf" then
				return function(_, other)
					while other.Parent do
						other = other.Parent
						if other == obj then return true end
					end
					return false
				end
			elseif key == "GetPropertyChangedSignal" then
				return function(_s, propName)
					local sig = propSignals[propName]
					if sig == nil then
						sig = createSignal()
						propSignals[propName] = sig
					end
					return sig
				end
			elseif key == "FindFirstChild" then
				return function(_s, childName)
					return children[childName]
				end
			elseif key == "WaitForChild" then
				return function(_s, childName)
					local child = children[childName]
					if child == nil then
						error("Mock WaitForChild missing: " .. tostring(props.Name) .. "." .. tostring(childName))
					end
					return child
				end
			elseif key == "GetChildren" then
				return function(_s)
					local list = {}
					for _, child in children do
						table.insert(list, child)
					end
					return list
				end
			elseif props[key] ~= nil then
				return props[key]
			else
				return children[key]
			end
		end,
		__newindex = function(_self, key, value)
			if key == "Parent" then
				local oldParent = props.Parent
				if oldParent ~= nil then
					local oldChildren = rawget(oldParent, "_children")
					if oldChildren and oldChildren[props.Name] == obj then
						oldChildren[props.Name] = nil
					end
				end
				props.Parent = value
				if value ~= nil then
					local newChildren = rawget(value, "_children")
					if newChildren then
						newChildren[props.Name] = obj
						value.ChildAdded:_fire(obj)
					end
				end
			elseif key == "Name" then
				local oldName = props.Name
				local parent = props.Parent
				if parent ~= nil then
					local parentChildren = rawget(parent, "_children")
					if parentChildren and parentChildren[oldName] == obj then
						parentChildren[oldName] = nil
					end
				end
				props.Name = value
				if parent ~= nil then
					local parentChildren = rawget(parent, "_children")
					if parentChildren then
						parentChildren[value] = obj
					end
				end
			else
				local prev = props[key]
				props[key] = value
				if prev ~= value then
					local sig = propSignals[key]
					if sig ~= nil then
						sig:_fire()
					end
				end
			end
		end,
	}

	obj = setmetatable({ _children = children, _props = props }, mt)
	return obj
end

local function maketypeof(origTypeof)
	return function(value)
		if type(value) == "table" and value[INSTANCE_TAG] == true then
			return "Instance"
		end
		return origTypeof(value)
	end
end

local function stripExtension(fileName)
	if string.sub(fileName, -12) == ".server.luau" then
		return string.sub(fileName, 1, -13), "Script"
	elseif string.sub(fileName, -12) == ".client.luau" then
		return string.sub(fileName, 1, -13), "LocalScript"
	elseif string.sub(fileName, -5) == ".luau" then
		return string.sub(fileName, 1, -6), "ModuleScript"
	end
	return nil, nil
end

local function mountDirectory(dirPath, parentInst)
	if not fs.isDir(dirPath) then
		return
	end
	local entries = fs.readDir(dirPath)
	table.sort(entries)

	for _, entry in entries do
		local full = dirPath .. "/" .. entry
		if fs.isDir(full) then
			local initFile = full .. "/init.luau"
			local node
			if fs.isFile(initFile) then
				node = makeInstance("ModuleScript", entry)
				node._sourcePath = initFile
				node._source = fs.readFile(initFile)
			else
				node = makeInstance("Folder", entry)
			end
			node.Parent = parentInst
			mountDirectory(full, node)
		elseif fs.isFile(full) and entry ~= "init.luau" then
			local instName, className = stripExtension(entry)
			if instName ~= nil then
				local node = makeInstance(className, instName)
				node._sourcePath = full
				node._source = fs.readFile(full)
				node.Parent = parentInst
			end
		end
	end
end

function Harness.new(outDir, studio)
	local close = {}
	local elapsed = 0
	local userId = 0
	local origTypeof = typeof
	local mockTypeof = maketypeof(origTypeof)

	local services = {
		ServerScriptService = makeInstance("Folder", "ServerScriptService"),
		ReplicatedStorage = makeInstance("Folder", "ReplicatedStorage"),
		StarterPlayer = makeInstance("Folder", "StarterPlayer"),
		ReplicatedFirst = makeInstance("Folder", "ReplicatedFirst"),
	}
	local starterPlayerScripts = makeInstance("Folder", "StarterPlayerScripts")
	starterPlayerScripts.Parent = services.StarterPlayer

	mountDirectory(outDir .. "/ServerScriptService", services.ServerScriptService)
	mountDirectory(outDir .. "/ReplicatedStorage", services.ReplicatedStorage)
	mountDirectory(outDir .. "/StarterPlayer/StarterPlayerScripts", starterPlayerScripts)
	mountDirectory(outDir .. "/ReplicatedFirst", services.ReplicatedFirst)

	local metaPath = outDir .. "/ReplicatedStorage/RoGrid/init.meta.json"
	if fs.isFile(metaPath) then
		local meta = Http:JSONDecode(fs.readFile(metaPath))
		for key, value in meta.properties.Attributes do
			services.ReplicatedStorage.RoGrid:SetAttribute(key, value.String)
		end
	end
	local playersList = {}
	local serverPlayerAdded = createSignal()
	local serverPlayerRemoving = createSignal()
	local serverHeartbeat = createSignal()
	local clientEnvs = {}
	local deferredQueue = {}
	local delayed = {}
	local warnings = {}
	local mockOs = table.clone(os)
	-- Deterministic virtual clock by default so CI preemption never trips the 2 ms diff budget.
	mockOs.clock = function()
		return elapsed
	end
	local spawnedErrors = {}
	local failNextFireClientFor = nil

	local function createRemoteInstance(className)
		local inst = makeInstance(className, className)
		if className == "RemoteEvent" or className == "UnreliableRemoteEvent" then
			inst.OnServerEvent = createSignal()
			inst._clientSignals = {}

			function inst:_clientSignalFor(player)
				local sig = inst._clientSignals[player]
				if sig == nil then
					sig = createSignal()
					inst._clientSignals[player] = sig
				end
				return sig
			end

			function inst:FireClient(target, ...)
				if failNextFireClientFor == target then
					failNextFireClientFor = nil
					error("Simulated FireClient delivery failure")
				end
				local sig = inst._clientSignals[target]
				if sig ~= nil then
					sig:_fire(...)
				end
			end

			function inst:FireAllClients(...)
				for _, player in playersList do
					local sig = inst._clientSignals[player]
					if sig ~= nil then
						sig:_fire(...)
					end
				end
			end
		end
		return inst
	end

	local function wrapRemoteForClient(rawRemote, player)
		if mockTypeof(rawRemote)=="Instance" and rawRemote:IsA("BaseRemoteEvent") then
			local proxy = {}
			return setmetatable(proxy, {
				__index = function(_self, key)
					if key == "OnClientEvent" then
						return rawRemote:_clientSignalFor(player)
					elseif key == "FireServer" then
						return function(_s, ...)
							rawRemote.OnServerEvent:_fire(player, ...)
						end
					elseif key == "IsA" then
						return function(_s, query)
							return rawRemote:IsA(query)
						end
					elseif key == INSTANCE_TAG then
						return true
					else
						return rawRemote[key]
					end
				end,
			})
		end
		return rawRemote
	end

	local function wrapFolderForClient(rawFolder, player)
		return setmetatable({}, {
			__index = function(_self, key)
				if key == "FindFirstChild" then
					return function(_s, name)
						local child = rawFolder:FindFirstChild(name)
						return if child ~= nil then wrapRemoteForClient(child, player) else nil
					end
				elseif key == "WaitForChild" then
					return function(_s, name)
						return wrapRemoteForClient(rawFolder:WaitForChild(name), player)
					end
				elseif key == "IsA" then
					return function(_s, query)
						return rawFolder:IsA(query)
					end
				elseif key == INSTANCE_TAG then
					return true
				else
					local val = rawFolder[key]
					if val ~= nil then
						return wrapRemoteForClient(val, player)
					end
					return nil
				end
			end,
		})
	end

	local function makeRealm(isServer, localPlayer)
		local moduleCache = {}
		local clientPlayerRemoving = if isServer then nil else createSignal()

		local playersService = {
			LocalPlayer = localPlayer,
			PlayerAdded = if isServer then serverPlayerAdded else createSignal(),
			PlayerRemoving = if isServer then serverPlayerRemoving else clientPlayerRemoving,
			GetPlayers = function(_self)
				return table.clone(playersList)
			end,
		}

		local log, scriptError = createSignal(), createSignal()
		local runService = {
			IsStudio = function() return studio ~= false end,
			IsServer = function(_self)
				return isServer
			end,
			IsClient = function(_self)
				return not isServer
			end,
			Heartbeat = if isServer then serverHeartbeat else createSignal(),
			PreRender = createSignal(),
		}

		local replicatedStorageView = if isServer
			then services.ReplicatedStorage
			else setmetatable({}, {
				__index = function(_self, key)
					if key == "ChildAdded" then
						return {Connect=function(_, callback)
							return services.ReplicatedStorage.ChildAdded:Connect(function(child)
								callback(if child.Name == "RoGrid" then wrapFolderForClient(child, localPlayer) else child)
							end)
						end}
					elseif key == "FindFirstChild" then
						return function(_s, name)
							local child = services.ReplicatedStorage:FindFirstChild(name)
							if child ~= nil and (name == "RoGridRemotes" or name=="RoGrid") then
								return wrapFolderForClient(child, localPlayer)
							end
							return child
						end
					elseif key == "WaitForChild" then
						return function(_s, name)
							local child = services.ReplicatedStorage:WaitForChild(name)
							if name == "RoGridRemotes" or name=="RoGrid" then
								return wrapFolderForClient(child, localPlayer)
							end
							return child
						end
					elseif key == INSTANCE_TAG then
						return true
					else
						if key=="RoGrid" then return wrapFolderForClient(services.ReplicatedStorage.RoGrid,localPlayer) end
						return services.ReplicatedStorage[key]
					end
				end,
			})

		local mockGame = {
			BindToClose = function(_,callback) table.insert(close, callback) end,
			GetService = function(_self, name)
				if name == "HttpService" then return Http
				elseif name == "LogService" then return {MessageOut=log}
				elseif name == "ScriptContext" then return {Error=scriptError}
				elseif name == "Players" then
					return playersService
				elseif name == "RunService" then
					return runService
				elseif name == "ReplicatedStorage" then
					return replicatedStorageView
				elseif services[name] ~= nil then
					return services[name]
				end
				error("Unsupported mock service: " .. tostring(name))
			end,
		}

		local mockInstance = {
			new = function(className)
				if className == "RemoteEvent" or className == "UnreliableRemoteEvent" then
					return createRemoteInstance(className)
				end
				local instance=makeInstance(className,className)
				if className=="BindableEvent" then
					instance.Event=createSignal()
					instance.Fire=function(_,...) instance.Event:_fire(...) end
				elseif className=="BindableFunction" then
					instance.Invoke=function(_,...) return instance.OnInvoke(...) end
				end
				return instance
			end,
		}

		local mockTask = {
			wait=function() elapsed+=1/60 return 1/60 end,
			delay = function(seconds, fn)
				table.insert(delayed, {seconds = seconds, fn = fn})
			end,
			defer = function(fn, ...)
				local args = table.pack(...)
				table.insert(deferredQueue, function()
					fn(table.unpack(args, 1, args.n))
				end)
			end,
			spawn = function(fnOrThread, ...)
				local co = if type(fnOrThread) == "thread"
					then fnOrThread
					else coroutine.create(fnOrThread)
				local ok, err = coroutine.resume(co, ...)
				if not ok then
					table.insert(spawnedErrors, err)
				end
				return co
			end,
			cancel = function(co)
				pcall(coroutine.close, co)
			end,
		}

		local loadScript

		local function resolveRelative(callerInst, relPath)
			local base = callerInst.Parent
			if callerInst._sourcePath and string.sub(callerInst._sourcePath, -10) == "/init.luau" then
				base = callerInst
			end

			local rest = relPath
			if string.sub(rest, 1, 2) == "./" then
				rest = string.sub(rest, 3)
			elseif string.sub(rest, 1, 6) == "@self/" then
				base = callerInst
				rest = string.sub(rest, 7)
			end

			local current = base
			for seg in string.gmatch(rest, "[^/]+") do
				if seg == ".." then
					current = current.Parent
				elseif seg ~= "." then
					current = current:FindFirstChild(seg)
				end
				assert(current ~= nil, "Could not resolve relative require `" .. relPath .. "` from " .. tostring(callerInst.Name))
			end
			return current
		end

		loadScript = function(inst)
			if moduleCache[inst] ~= nil then
				return moduleCache[inst].value
			end
			assert(inst._source ~= nil, "Instance has no Luau source: " .. tostring(inst.Name))
			local source = inst._source

			local env = setmetatable({
				game = mockGame,
				Enum = require("@lune/roblox").Enum,
				os = mockOs,
				warn = function(message) table.insert(warnings, message) end,
				script = inst,
				Instance = mockInstance,
				typeof = mockTypeof,
				task = mockTask,
				require = function(target)
					if type(target) == "string" then
						return loadScript(resolveRelative(inst, target))
					end
					return loadScript(target)
				end,
			}, { __index = _G })

			local chunk = luau.load(source, {
				debugName = inst._sourcePath,
				environment = env,
			})
			local result = chunk()
			moduleCache[inst] = { value = result }
			return result
		end

		return {
			log=log,
			scriptError=scriptError,
			heartbeat=runService.Heartbeat,
			require = loadScript,
			boot = function(inst) return mockTask.spawn(loadScript, inst) end,
			render = function() runService.PreRender:_fire(1 / 60) end,
			game = mockGame,
			playerRemoving = clientPlayerRemoving,
		}
	end

	local server = makeRealm(true, nil)

	local world = {
		server = server,
		advance=function(seconds) elapsed+=seconds end,
		close=function() for _,fn in close do fn() end end,
		services = services,
		spawnedErrors = spawnedErrors,
		warnings = warnings,
		setClock = function(clock) mockOs.clock = clock end,
		runNextTimeout = function()
			local deadline = math.huge
			for _, timer in delayed do deadline = math.min(deadline, timer.seconds) end
			local batch = delayed
			delayed = {}
			for _, timer in batch do
				if timer.seconds == deadline then
					timer.fn()
				else
					timer.seconds -= deadline
					table.insert(delayed, timer)
				end
			end
		end,
		failNextFireClient = function(targetPlayer)
			failNextFireClientFor = targetPlayer
		end,
	}

	function world.makeTeam(name)
		local team = makeInstance("Team", name)
		team.PlayerAdded = createSignal()
		team.PlayerRemoved = createSignal()
		team.GetPlayers = function(_self)
			local list = {}
			for _, p in playersList do
				if not p.Neutral and p.Team == team then
					table.insert(list, p)
				end
			end
			return list
		end
		return team
	end

	function world.setPlayerTeam(player, newTeam)
		local oldTeam = if player.Neutral then nil else player.Team
		if oldTeam == newTeam then
			return
		end
		player.Team = newTeam
		player.Neutral = (newTeam == nil)
		if oldTeam ~= nil and oldTeam.PlayerRemoved ~= nil then
			oldTeam.PlayerRemoved:_fire(player)
		end
		if newTeam ~= nil and newTeam.PlayerAdded ~= nil then
			newTeam.PlayerAdded:_fire(player)
		end
	end

	function world.addPlayer(name, team)
		local player = makeInstance("Player", name)
		player.Parent = services.ReplicatedStorage -- live parent so `player.Parent ~= nil`
		userId+=1
		player.UserId=userId
		player.Team = team
		player.Neutral = (team == nil)
		table.insert(playersList, player)

		local client = makeRealm(false, player)
		clientEnvs[player] = client
		serverPlayerAdded:_fire(player)
		return player, client
	end

	function world.removePlayer(player)
		for i, p in playersList do
			if p == player then
				table.remove(playersList, i)
				break
			end
		end
		serverPlayerRemoving:_fire(player)
		for otherPlayer, client in clientEnvs do
			if otherPlayer ~= player and client.playerRemoving ~= nil then
				client.playerRemoving:_fire(player)
			end
		end
		player.Parent = nil
		clientEnvs[player] = nil
	end

	function world.stepHeartbeat()
		serverHeartbeat:_fire(1 / 60)
	end

	function world.flushDeferred()
		while #deferredQueue > 0 do
			local batch = deferredQueue
			deferredQueue = {}
			for _, fn in batch do
				fn()
			end
		end
	end

	return world
end

return Harness
