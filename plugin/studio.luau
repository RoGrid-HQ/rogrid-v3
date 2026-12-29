--!strict

local HttpService = game:GetService("HttpService")
local ReplicatedStorage = game:GetService("ReplicatedStorage")
local RunService = game:GetService("RunService")

local Config = require("./config")
local Types = require("./types")

export type StudioMode = Types.StudioMode
export type StudioIdentity = Types.StudioIdentity

local Studio = {}

local instanceId = HttpService:GenerateGUID(false)

function Studio.getMode(): StudioMode?
	if RunService:IsEdit() then
		return "edit"
	end
	if RunService:IsServer() then
		return "play_server"
	end
	return nil
end

local function readRoGridAttribute(name: string): string?
	local folder = ReplicatedStorage:FindFirstChild(Config.ROGRID_FOLDER_NAME)
	if not folder then
		return nil
	end
	local value = folder:GetAttribute(name)
	if type(value) == "string" and value ~= "" then
		return value
	end
	return nil
end

function Studio.readIdentity(): StudioIdentity
	local mode = assert(Studio.getMode())
	return {
		build = if mode == "edit" then readRoGridAttribute(Config.ATTR_BUILD) else nil,
		instanceId = instanceId,
		mode = mode,
		project = readRoGridAttribute(Config.ATTR_PROJECT),
		place = readRoGridAttribute(Config.ATTR_PLACE),
		placeId = game.PlaceId,
		gameId = game.GameId,
	}
end

return Studio
