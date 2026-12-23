--!strict

local Config = require("./config")
local Transport = require("./transport")

export type PluginSettings = {
	host: string,
	port: number,
	autoConnect: boolean,
	active: boolean,
}

local Settings = {}

function Settings.isValidPort(port: number): boolean
	return port >= Config.MIN_PORT and port <= Config.MAX_PORT and port == math.floor(port)
end

function Settings.load(plugin: Plugin): PluginSettings
	local rawHost = plugin:GetSetting(Config.SETTINGS.HOST)
	local host = if type(rawHost) == "string" and Transport.isLoopbackHost(rawHost)
		then rawHost
		else Config.DEFAULT_HOST

	local rawPort = plugin:GetSetting(Config.SETTINGS.PORT)
	local port = if type(rawPort) == "number" and Settings.isValidPort(rawPort)
		then rawPort
		else Config.DEFAULT_PORT

	local rawAuto = plugin:GetSetting(Config.SETTINGS.AUTO_CONNECT)
	local autoConnect = if type(rawAuto) == "boolean" then rawAuto else true

	local rawActive = plugin:GetSetting(Config.SETTINGS.ACTIVE)
	local active = if type(rawActive) == "boolean" then rawActive else autoConnect

	return {
		host = host,
		port = port,
		autoConnect = autoConnect,
		active = active,
	}
end

function Settings.setHost(plugin: Plugin, host: string)
	plugin:SetSetting(Config.SETTINGS.HOST, host)
end

function Settings.setPort(plugin: Plugin, port: number)
	plugin:SetSetting(Config.SETTINGS.PORT, port)
end

function Settings.setAutoConnect(plugin: Plugin, enabled: boolean)
	plugin:SetSetting(Config.SETTINGS.AUTO_CONNECT, enabled)
end

function Settings.setActive(plugin: Plugin, active: boolean)
	plugin:SetSetting(Config.SETTINGS.ACTIVE, active)
end

return Settings
