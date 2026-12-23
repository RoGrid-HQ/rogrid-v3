--!strict

local Session = require("../session")
local Settings = require("../settings")

local PlayServerMode = {}

function PlayServerMode.start(plugin: Plugin): () -> ()
	local saved = Settings.load(plugin)
	if not saved.active then
		return function() end
	end

	local session = Session.create({
		plugin = plugin,
		autoStart = true,
	})

	return session.destroy
end

return PlayServerMode
