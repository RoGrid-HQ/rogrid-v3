--!strict

local HttpService = game:GetService("HttpService")

local Config = require("./config")
local Types = require("./types")

export type ServerInfo = Types.ServerInfo
export type StudioIdentity = Types.StudioIdentity

export type ServerMessage = {
	type: string,
	server: ServerInfo?,
	message: string?,
	retryable: boolean?,
	resolvedPlace: string?,
	runId: string?,
	throughSeq: number?,
	needSnapshot: boolean?,
}

export type SocketHandle = {
	sendLive: (raw: string, terminal: boolean) -> boolean,
	send: (payload: { [string]: unknown }) -> boolean,
	close: () -> (),
}

export type SocketCallbacks = {
	onOpen: (socket: SocketHandle) -> (),
	onMessage: (message: ServerMessage) -> (),
	onClosed: (reason: string?) -> (),
}

local Transport = {}

function Transport.isLoopbackHost(host: string): boolean
	return host == "127.0.0.1" or host == "localhost"
end

function Transport.isValidPort(port: number): boolean
	return port >= Config.MIN_PORT and port <= Config.MAX_PORT and port == math.floor(port)
end

local function parseSync(raw: unknown): Types.SyncInfo?
	if type(raw) ~= "table" then
		return nil
	end
	local data = raw :: { [string]: unknown }
	local tool, port = data.tool, data.port
	if (tool == "rojo" or tool == "argon") and type(port) == "number" and Transport.isValidPort(port) then
		return { tool = tool, port = port }
	end
	return nil
end

local function parseServerInfo(raw: unknown): ServerInfo?
	if type(raw) ~= "table" then
		return nil
	end

	local data = raw :: { [string]: unknown }
	local places: { string } = {}
	if type(data.places) == "table" then
		for _, item in data.places :: { unknown } do
			if type(item) == "string" then
				table.insert(places, item)
			end
		end
	end

	local compileStatus: Types.CompileStatus = "unknown"
	if data.compileStatus == "ok" then
		compileStatus = "ok"
	elseif data.compileStatus == "error" then
		compileStatus = "error"
	end

	return {
		sync = parseSync(data.sync),
		project = if type(data.project) == "string" then data.project else nil,
		places = places,
		compileStatus = compileStatus,
		errorCount = if type(data.errorCount) == "number" then data.errorCount else 0,
	}
end

function Transport.connectWebSocket(host: string, port: number, callbacks: SocketCallbacks): (SocketHandle?, string?)
	local url = string.format("ws://%s:%d%s", host, port, Config.WS_PATH)
	local ok, clientOrErr = pcall(function()
		return HttpService:CreateWebStreamClient(Enum.WebStreamClientType.WebSocket, {
			Url = url,
		})
	end)

	if not ok or not clientOrErr then
		return nil, tostring(clientOrErr)
	end

	local client = clientOrErr
	local closed = false
	local terminalSent = false
	local conns: { RBXScriptConnection } = {}

	local function cleanup(notifyReason: string?, shouldNotify: boolean)
		if closed then
			return
		end
		closed = true
		for _, conn in conns do
			conn:Disconnect()
		end
		table.clear(conns)
		if terminalSent then
			task.wait(Config.LIVE_FLUSH_PAUSE_MS / 1000)
		end
		pcall(function()
			client:Close()
		end)
		if shouldNotify then
			callbacks.onClosed(notifyReason)
		end
	end

	local handle: SocketHandle = {
		sendLive = function(raw: string, terminal: boolean): boolean
			if closed or #raw > Config.COMPANION_MAX_WS_FRAME_BYTES then
				return false
			end
			local sent = pcall(client.Send, client, raw)
			terminalSent = terminalSent or (terminal and sent)
			return sent
		end,
		send = function(payload: { [string]: unknown }): boolean
			if closed then
				return false
			end
			local encOk, encoded = pcall(HttpService.JSONEncode, HttpService, payload)
			if not encOk then
				return false
			end
			local sendOk = pcall(function()
				client:Send(encoded)
			end)
			return sendOk
		end,
		close = function()
			cleanup(nil, false)
		end,
	}

	table.insert(
		conns,
		client.Opened:Connect(function()
			if not closed then
				callbacks.onOpen(handle)
			end
		end)
	)

	table.insert(
		conns,
		client.MessageReceived:Connect(function(rawMessage: string)
			if closed then
				return
			end
			local decodeOk, decoded = pcall(HttpService.JSONDecode, HttpService, rawMessage)
			if not decodeOk or type(decoded) ~= "table" then
				return
			end
			local tbl = decoded :: { [string]: unknown }
			if type(tbl.type) ~= "string" then
				return
			end
			if tbl.type == "accepted" and tbl.protocolVersion ~= Config.PROTOCOL_VERSION then
				cleanup("Companion protocol mismatch", true)
				return
			end
			local through = tbl.throughSeq
			if tbl.type == "live_ready" or tbl.type == "live_ack" or tbl.type == "live_conflict" then
				if
					type(tbl.runId) ~= "string"
					or type(through) ~= "number"
					or through < 0
					or through % 1 ~= 0
					or through > Config.LIVE_SAFE_INTEGER
					or type(tbl.needSnapshot) ~= "boolean"
				then
					return
				end
			end
			callbacks.onMessage({
				runId = if type(tbl.runId) == "string" then tbl.runId else nil,
				throughSeq = if type(through) == "number" then through else nil,
				needSnapshot = if type(tbl.needSnapshot) == "boolean" then tbl.needSnapshot else nil,
				type = tbl.type,
				server = parseServerInfo(tbl.server),
				message = if type(tbl.message) == "string" then tbl.message else nil,
				retryable = if type(tbl.retryable) == "boolean" then tbl.retryable else nil,
				resolvedPlace = if type(tbl.resolvedPlace) == "string" then tbl.resolvedPlace else nil,
			})
		end)
	)

	table.insert(
		conns,
		client.Error:Connect(function(statusCode: number, errorMessage: string)
			local reason = if errorMessage ~= ""
				then errorMessage
				else string.format("WebSocket error (%d)", statusCode)
			cleanup(reason, true)
		end)
	)

	table.insert(
		conns,
		client.Closed:Connect(function()
			cleanup(nil, true)
		end)
	)

	return handle, nil
end

function Transport.buildIdentityPayload(
	messageType: "hello" | "identity",
	identity: StudioIdentity
): { [string]: unknown }
	return {
		type = messageType,
		protocolVersion = Config.PROTOCOL_VERSION,
		instanceId = identity.instanceId,
		build = identity.build,
		mode = identity.mode,
		project = identity.project,
		place = identity.place,
		placeId = identity.placeId,
		gameId = identity.gameId,
	}
end

return Transport
