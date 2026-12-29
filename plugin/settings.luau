--!strict

local Config = require("./config")
local Transport = require("./transport")

export type PluginSettings = {
	host: string,
	port: number,
	active: boolean,
}

local Settings = {}

function Settings.load(plugin: Plugin): PluginSettings
	local rawHost = plugin:GetSetting(Config.SETTINGS.HOST)
	local host = if type(rawHost) == "string" and Transport.isLoopbackHost(rawHost)
		then rawHost
		else Config.DEFAULT_HOST

	local rawPort = plugin:GetSetting(Config.SETTINGS.PORT)
	local port = if type(rawPort) == "number" and Transport.isValidPort(rawPort)
		then rawPort
		else Config.DEFAULT_PORT

	local rawActive = plugin:GetSetting(Config.SETTINGS.ACTIVE)
	local active = if type(rawActive) == "boolean" then rawActive else true

	return {
		host = host,
		port = port,
		active = active,
	}
end

function Settings.setHost(plugin: Plugin, host: string)
	plugin:SetSetting(Config.SETTINGS.HOST, host)
end

function Settings.setPort(plugin: Plugin, port: number)
	plugin:SetSetting(Config.SETTINGS.PORT, port)
end

function Settings.setActive(plugin: Plugin, active: boolean)
	plugin:SetSetting(Config.SETTINGS.ACTIVE, active)
end

return Settings
