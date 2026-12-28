--!strict

local Config = require("./config")
local Settings = require("./settings")
local Studio = require("./studio")
local Transport = require("./transport")
local Types = require("./types")

export type SessionOptions = {
	plugin: Plugin,
	autoStart: boolean?,
	onChange: ((state: Types.ViewState) -> ())?,
}

export type SessionHandle = {
	getState: () -> Types.ViewState,
	connect: () -> (),
	disconnect: () -> (),
	setHost: (host: string) -> (),
	setPort: (port: number) -> (),
	toggleAutoConnect: () -> (),
	destroy: () -> (),
}

local Session = {}

local function identityChanged(a: Types.StudioIdentity, b: Types.StudioIdentity): boolean
	return a.project ~= b.project
		or a.place ~= b.place
		or a.placeId ~= b.placeId
		or a.gameId ~= b.gameId
end

function Session.create(options: SessionOptions): SessionHandle
	local plugin = options.plugin
	local saved = Settings.load(plugin)

	local alive = true
	local manuallyDisconnected = false
	local reconnectBlocked = false
	local connectingInFlight = false
	local connectionGen = 0
	local activeSocket: Transport.SocketHandle? = nil
	local state: Types.ViewState = {
		status = "disconnected",
		host = saved.host,
		port = saved.port,
		autoConnect = saved.autoConnect,
		identity = Studio.readIdentity(),
		server = nil,
		lastError = nil,
	}
	-- The server may resolve a place from PlaceId before Studio has synced its attributes.
	local reportedIdentity = state.identity

	local function notify()
		if alive and options.onChange then
			options.onChange(state)
		end
	end

	local function closeSocket()
		if activeSocket then
			local sock = activeSocket
			activeSocket = nil
			sock.close()
		end
	end

	local function disconnect()
		manuallyDisconnected = true
		reconnectBlocked = false
		connectingInFlight = false
		connectionGen += 1
		closeSocket()
		state.status = "disconnected"
		state.server = nil
		state.lastError = nil
		Settings.setActive(plugin, false)
		notify()
	end

	local function attemptConnect(silent: boolean)
		if connectingInFlight or state.status == "connected" then
			return
		end

		if not silent then
			manuallyDisconnected = false
			reconnectBlocked = false
		end
		if not Transport.isLoopbackHost(state.host) then
			if not silent then
				state.status = "error"
				state.lastError = "Only loopback hosts (127.0.0.1 / localhost) are allowed"
				notify()
			end
			return
		end

		closeSocket()
		connectingInFlight = true
		connectionGen += 1
		local gen = connectionGen
		local closedSynchronously = false
		state.identity = Studio.readIdentity()
		if not silent then
			state.status = "connecting"
			state.lastError = nil
			notify()
		end

		local created, err = Transport.connectWebSocket(state.host, state.port, {
			onOpen = function(socket: Transport.SocketHandle)
				if not alive or connectionGen ~= gen then
					socket.close()
					return
				end
				-- Keep status as connecting until server validates `hello` and replies `accepted`.
				activeSocket = socket
				state.identity = Studio.readIdentity()
				reportedIdentity = state.identity
				local sent = socket.send(Transport.buildIdentityPayload("hello", state.identity))
				if not sent then
					connectingInFlight = false
					closeSocket()
					if not silent then
						state.status = "error"
						state.lastError = "Failed to send handshake to rogrid dev"
						notify()
					end
				end
			end,
			onMessage = function(msg: Transport.ServerMessage)
				if not alive or connectionGen ~= gen then
					return
				end
				if msg.type == "accepted" or msg.type == "compile_status" then
					if msg.type == "accepted" then
						connectingInFlight = false
						reconnectBlocked = false
						state.status = "connected"
						state.lastError = nil
						Settings.setActive(plugin, true)
					end
					state.server = msg.server
					local identity = table.clone(reportedIdentity)
					identity.place = msg.resolvedPlace or reportedIdentity.place
					state.identity = identity
					notify()
				elseif msg.type == "rejected" or msg.type == "error" then
					connectingInFlight = false
					closeSocket()
					state.status = "error"
					state.server = nil
					state.lastError = msg.reason or msg.message or "Rejected by rogrid dev"
					if msg.retryable == false then
						reconnectBlocked = true
						Settings.setActive(plugin, false)
					end
					notify()
				end
			end,
			onClosed = function(reason: string?)
				if not alive or connectionGen ~= gen then
					return
				end
				closedSynchronously = true
				connectingInFlight = false
				activeSocket = nil
				local wasConnected = state.status == "connected"
				state.server = nil

				if silent and not wasConnected then
					-- Background probe failed while already disconnected; keep UI steady without flashing.
					return
				end

				if reason and not manuallyDisconnected then
					state.status = "error"
					state.lastError = reason
				else
					state.status = "disconnected"
					state.lastError = nil
				end
				notify()
			end,
		})

		if not created then
			connectingInFlight = false
			if not silent then
				state.status = "error"
				state.lastError = err or "Could not open WebSocket to rogrid dev"
				notify()
			end
			return
		end

		if connectionGen == gen and not closedSynchronously then
			activeSocket = created
			task.delay(Config.HANDSHAKE_TIMEOUT_SEC, function()
				if alive and connectionGen == gen and connectingInFlight then
					connectingInFlight = false
					closeSocket()
					if not silent then
						state.status = "error"
						state.lastError = "Handshake timed out waiting for rogrid dev"
						notify()
					end
				end
			end)
		else
			created.close()
		end
	end

	local function connect()
		attemptConnect(false)
	end

	local function shouldAutoReconnect(): boolean
		if options.autoStart ~= nil then
			return options.autoStart
		end
		return state.autoConnect
	end

	-- Reconnect loop + live identity sync (e.g. if Rojo syncs ReplicatedStorage.RoGrid after connect).
	local loopThread = task.spawn(function()
		while alive do
			if state.status == "connected" and activeSocket then
				task.wait(Config.HEARTBEAT_INTERVAL_SEC)
				if not alive then
					break
				end
				local nextIdentity = Studio.readIdentity()
				local socket = activeSocket
				if socket then
					local sent: boolean
					if identityChanged(reportedIdentity, nextIdentity) then
						local changedPlace = reportedIdentity.placeId ~= nextIdentity.placeId
							or reportedIdentity.gameId ~= nextIdentity.gameId
						reportedIdentity = nextIdentity
						-- Keep the last accepted status while synced attributes arrive in this window.
						if changedPlace then
							state.identity = nextIdentity
							state.server = nil
							notify()
						end
						sent = socket.send(Transport.buildIdentityPayload("identity", nextIdentity))
					else
						sent = socket.send({ type = "ping" })
					end
					if not sent and activeSocket == socket then
						closeSocket()
						state.status = "disconnected"
						state.server = nil
						notify()
					end
				end
			elseif
				shouldAutoReconnect()
				and not manuallyDisconnected
				and not reconnectBlocked
				and not connectingInFlight
				and Transport.isLoopbackHost(state.host)
			then
				attemptConnect(true)
				task.wait(Config.RECONNECT_INTERVAL_SEC)
			else
				task.wait(Config.RECONNECT_INTERVAL_SEC)
			end
		end
	end)

	return {
		getState = function(): Types.ViewState
			return state
		end,
		connect = connect,
		disconnect = disconnect,
		setHost = function(host: string)
			if not Transport.isLoopbackHost(host) then
				state.status = "error"
				state.lastError = "Only loopback hosts (127.0.0.1 / localhost) are allowed"
				notify()
				return
			end
			reconnectBlocked = false
			state.host = host
			Settings.setHost(plugin, host)
			notify()
		end,
		setPort = function(port: number)
			if Transport.isValidPort(port) then
				reconnectBlocked = false
				state.port = port
				Settings.setPort(plugin, port)
				notify()
			end
		end,
		toggleAutoConnect = function()
			state.autoConnect = not state.autoConnect
			Settings.setAutoConnect(plugin, state.autoConnect)
			notify()
		end,
		destroy = function()
			alive = false
			pcall(task.cancel, loopThread)
			closeSocket()
		end,
	}
end

return Session
