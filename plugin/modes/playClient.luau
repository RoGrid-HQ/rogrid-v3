--!strict

local Session = require("../session")
local Settings = require("../settings")

local PlayClientMode = {}

function PlayClientMode.start(plugin: Plugin): () -> ()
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

return PlayClientMode
