--!strict
-- Preserve valid text in full. Replace malformed byte sequences explicitly so
-- one binary message cannot prevent the entire batch from encoding.
local function textValue(value: string): string
	local _, invalid = utf8.len(value)
	if not invalid then
		return value
	end
	local pieces: { string } = {}
	local start = 1
	while invalid do
		table.insert(pieces, value:sub(start, invalid - 1))
		table.insert(pieces, utf8.char(0xfffd))
		start = invalid + 1
		_, invalid = utf8.len(value, start)
	end
	table.insert(pieces, value:sub(start))
	return table.concat(pieces)
end

-- Luau patterns cover ASCII controls. Rust also rejects Unicode C1 controls.
local function validName(text: string): boolean
	return #text > 0 and utf8.len(text) ~= nil and not text:find("%c") and not text:find("\194[\128-\159]")
end

type Data = { [string]: unknown }
type Frame = { source: string, line: number }
local function frames(text: string): { Frame }
	local list: { Frame } = {}
	for line in text:gmatch("[^\r\n]+") do
		local source, n = line:match("^%s*Script '([^']+)', Line (%d+)")
		if not source then
			source, n = line:match("^%s*(.-), line (%d+)")
		end
		if not source then
			source, n = line:match("^%s*(%a:[\\/][^:]+):(%d+)")
		end
		if not source then
			source, n = line:match("^%s*([^:]+):(%d+)")
		end
		local number = tonumber(n)
		if source and validName(source) and number and number >= 1 and number <= C.LIVE_SAFE_INTEGER and number % 1 == 0 then
			table.insert(list, { source = source, line = number })
		end
	end
	return list
end

local function listen(emit: (Data) -> ()): () -> ()
	local logs = game:GetService("LogService")
	local inLogCallback = false
	local pending: { Data } = {}
	local stacks: { Data } = {}
	local function flush()
		local batch = pending
		pending = {}
		for _, row in batch do
			emit(row)
		end
	end
	local function receive(message: string, level: Enum.MessageType)
		if
			level == Enum.MessageType.MessageInfo
			and (
				message:find("Stack Begin", 1, true)
				or message:find("Stack End", 1, true)
				or message:match("Script '.-', Line %d+")
			)
		then
			return
		end
		local severity = if level == Enum.MessageType.MessageError
			then "error"
			elseif level == Enum.MessageType.MessageWarning then "warning"
			elseif level == Enum.MessageType.MessageInfo then "info"
			else "output"
		local row: Data = { level = severity, message = textValue(message) }
		if severity ~= "error" then
			emit(row)
			return
		end
		row.stack = frames(message)
		for index, info in stacks do
			if info.message == row.message then
				row.stack = info.stack
				table.remove(stacks, index)
				break
			end
		end
		table.insert(pending, row)
		task.defer(function()
			local index = table.find(pending, row)
			if index then
				table.remove(pending, index)
				emit(row)
			end
		end)
	end
	logs.MessageOut:Connect(function(message, level)
		if inLogCallback then
			return
		end
		inLogCallback = true
		pcall(receive, message, level)
		inLogCallback = false
	end)
	pcall(function()
		game:GetService("ScriptContext").Error:Connect(function(message, stack)
			local parsed = frames(stack)
			if #parsed == 0 then
				return
			end
			local text = textValue(message)
			for _, row in pending do
				if row.message == text then
					row.stack = parsed
					return
				end
			end
			local info: Data = { message = text, stack = parsed }
			table.insert(stacks, info)
			task.delay(C.LIVE_DEDUP_MS / 1000, function()
				local index = table.find(stacks, info)
				if index then
					table.remove(stacks, index)
				end
			end)
		end)
	end)
	return flush
end
