--!strict

local Studio = require("@self/studio")
local EditMode = require("@self/modes/edit")
local PlayServerMode = require("@self/modes/playServer")
local PlayClientMode = require("@self/modes/playClient")

local mode = Studio.getMode()
local cleanup: () -> ()

if mode == "edit" then
	cleanup = EditMode.start(plugin)
elseif mode == "play_server" then
	cleanup = PlayServerMode.start(plugin)
else
	cleanup = PlayClientMode.start(plugin)
end

plugin.Unloading:Connect(cleanup)
