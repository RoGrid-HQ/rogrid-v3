--!strict

local Run = game:GetService("RunService")
if not Run:IsStudio() or (not Run:IsEdit() and not Run:IsServer()) then
	return
end

local Studio = require("@self/studio")
local EditMode = require("@self/modes/edit")
local PlayServerMode = require("@self/modes/playServer")

local mode = Studio.getMode()
local cleanup: () -> ()

if mode == "edit" then
	cleanup = EditMode.start(plugin)
elseif mode == "play_server" then
	cleanup = PlayServerMode.start(plugin)
else
	return
end

plugin.Unloading:Connect(cleanup)
