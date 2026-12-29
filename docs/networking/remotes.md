---
title: Typed remotes
description: Call server functions from the client, return values, and send events back to players with @rogrid/net.
---

Remotes let your client and server talk to each other. In RoGrid, you write a normal function, wrap it in `Net.remote(...)`, and call it from the other side. There are no `RemoteEvent` instances to create, name, or wait for.

## Your first remote

Say players can vote for the next map. Write the vote function on the server, wrap it in `Net.remote`, and return it from the module:

```luau title="src/server/Voting.luau"
local Net = require("@rogrid/net")

local MAPS = { "Castle", "Desert", "Volcano" }

local vote = Net.remote(function(player: Player, map: string): boolean
	if not table.find(MAPS, map) then
		return false
	end

	player:SetAttribute("Vote", map)
	return true
end)

return { vote = vote }
```

On the client, import the same module through `@net/` and call the function:

```luau title="src/client/main.luau"
local Players = game:GetService("Players")
local Voting = require("@net/server/Voting")

local ui = Players.LocalPlayer:WaitForChild("PlayerGui"):WaitForChild("VotingGui")
local castleButton = ui:WaitForChild("CastleButton") :: TextButton

castleButton.Activated:Connect(function()
	local counted = Voting.vote("Castle")
	castleButton.Text = if counted then "Voted!" else "Not available"
end)
```

Every server remote takes `player: Player` as its first parameter. Roblox provides it, so the client only passes the rest: `Voting.vote("Castle")`.

The import path follows your folders. `src/server/Voting.luau` becomes `@net/server/Voting`, and your editor autocompletes its remotes with their real parameter and return types. Server modules with remotes load on their own, so you don't need to require them from `main.luau`.

:::note[A few small rules]
- Give every parameter a type.
- Write the function directly inside `Net.remote(...)`, as above.
- Create remotes at the top level of a module and include them in the table it returns.
- Keep them in regular `server` or `client` modules, not in `main.luau` or `shared/`.
:::

### Helpers can live in the same module

A module can return ordinary functions next to its remotes, so related code stays together:

```luau title="src/server/Voting.luau"
local Players = game:GetService("Players")

local function countVotes(map: string): number
	local count = 0
	for _, player in Players:GetPlayers() do
		if player:GetAttribute("Vote") == map then
			count += 1
		end
	end
	return count
end

return { vote = vote, countVotes = countVotes }
```

Other server modules can call `countVotes` through `@server/Voting`. The client's `@net/server/Voting` only contains `vote`, because only remotes show up there.

Server modules can call `vote` through `@server/Voting` too. That runs the plain function directly, so you pass the `player` yourself, and types and [checks](/networking/checks/) aren't applied.

## Returning values

When a remote has a return type, the client waits for the server's answer, just like calling a function that yields. You can return more than one value, so `vote` could also send back a message to display:

```luau title="src/server/Voting.luau"
local vote = Net.remote(function(player: Player, map: string): (boolean, string)
	if not table.find(MAPS, map) then
		return false, "That map isn't available"
	end

	player:SetAttribute("Vote", map)
	return true, `You voted for {map}`
end)
```

```luau title="src/client/main.luau"
local counted, message = Voting.vote("Castle")
```

:::tip
Always write the return type. Without `: boolean` or similar after the parameters, RoGrid treats the remote as one-way and the client gets nothing back. `: nil` and `: ()` count as one-way too, unless you set [`await = true`](#one-way-remotes).
:::

### Handling errors

A server that answers "no" is different from a call that fails. When `vote` returns `false`, everything worked and you got your answer. If the server function errors, or RoGrid rejects the call, there is no answer, so the call errors on the client instead.

Use `pcall` when you want to handle both:

```luau title="src/client/main.luau"
local ok, result, message = pcall(Voting.vote, "Castle")

if not ok then
	-- The call failed, so result is the error text
	warn("Could not vote:", result)
elseif result then
	castleButton.Text = "Voted!"
else
	-- The server answered, but said no
	castleButton.Text = message
end
```

When you test a `rogrid dev` build in Studio, the client sees the original server error to help you debug. RoGrid checks `RunService:IsStudio()` before sharing it. Outside Studio or with `rogrid build`, the client sees a generic message and the full error stays in your server logs.

This only applies when the client is waiting for an answer. If a one-way remote is rejected, the call is simply ignored.

:::caution[Two things to plan for]
- **There's no built-in timeout.** If your server function never finishes, the client keeps waiting.
- **Errors don't undo changes.** If your function errors halfway through, any state it already changed stays changed, so check everything first and edit last.
:::

### State arrives first

If a remote changes [synced state](/state/scopes/) that the player can see and has already loaded, they receive that change before the remote's answer. Once a `buy` call returns `true`, their coins on the client already show the new balance, so you don't need to send it back yourself.

The same goes for [events you send to clients](#sending-events-to-clients), as long as they aren't unreliable. The one exception is a server sending so many messages at once that RoGrid's queue fills up, where this order isn't guaranteed.

## One-way remotes

Leave out the return type when the client doesn't need an answer. The call sends the message and your code carries on right away:

```luau title="src/server/Voting.luau"
local clearVote = Net.remote(function(player: Player)
	player:SetAttribute("Vote", nil)
end)

return { vote = vote, clearVote = clearVote }
```

```luau title="src/client/main.luau"
Voting.clearVote()
```

Sometimes there's nothing to return, but you still want to know when the server is done. Add `await = true` and the client waits for the function to finish:

```luau title="src/server/Lobby.luau"
local Net = require("@rogrid/net")

local respawn = Net.remote({ await = true }, function(player: Player)
	player:LoadCharacterAsync()
end)

return { respawn = respawn }
```

```luau title="src/client/main.luau"
local Lobby = require("@net/server/Lobby")

Lobby.respawn()
print("Character is ready")
```

## Sending events to clients

It works the other way around too. Put the remote in a client module to describe what happens when a message arrives:

```luau title="src/client/Announcements.luau"
local StarterGui = game:GetService("StarterGui")
local Net = require("@rogrid/net")

local show = Net.remote(function(message: string)
	StarterGui:SetCore("SendNotification", {
		Title = "Announcement",
		Text = message,
	})
end)

return { show = show }
```

Then import it on the server through `@net/client/` and fire it:

```luau title="src/server/main.luau"
local Announcements = require("@net/client/Announcements")

task.spawn(function()
	while true do
		task.wait(60)
		Announcements.show.fireAll("A new round is starting!")
	end
end)
```

Client remotes don't take a `player` parameter, since they already run on that player's device. They're also always one-way, so the server never gets stuck waiting on a client.

### Choosing who receives it

Each client remote has three ways to send:

| Method | Who receives it |
| --- | --- |
| `fire(player, ...)` | One player, or a list of players |
| `fireAll(...)` | Everyone in the server |
| `fireExcept(player, ...)` | Everyone except one player, or a list of players |

```luau
-- One player
Announcements.show.fire(player, "You unlocked a new badge!")

-- A whole team
Announcements.show.fire(redTeam:GetPlayers(), "Defend the flag!")

-- Everyone else
Announcements.show.fireExcept(player, `{player.Name} found the treasure!`)
```

:::tip
If you're sending the same value every time it changes, like coins or a round timer, use [synced state](/state/scopes/) instead. Remotes are best for things that happen once.
:::

## Unreliable remotes

Some updates happen so often that losing one doesn't matter, like where a player is aiming. Add `unreliable = true` to send them faster, with no guarantee that each one arrives or stays in order:

```luau title="src/server/Aim.luau"
local Players = game:GetService("Players")
local Net = require("@rogrid/net")

local directions: { [Player]: Vector3 } = {}

local update = Net.remote({ unreliable = true }, function(player: Player, direction: Vector3)
	directions[player] = direction
end)

Players.PlayerRemoving:Connect(function(player)
	directions[player] = nil
end)

return { update = update }
```

```luau title="src/client/main.luau"
local Aim = require("@net/server/Aim")

task.spawn(function()
	while true do
		local camera = workspace.CurrentCamera
		if camera then
			Aim.update(camera.CFrame.LookVector)
		end
		task.wait(0.1)
	end
end)
```

`task.spawn` lets the loop run in the background, so the rest of `main.luau` keeps going.

The option works on client remotes too, which makes it handy for quick visual effects. Unreliable remotes are always one-way, so they can't return a value or use `await`. Keep them small too, because Roblox drops large ones. Stick with regular remotes for anything that has to arrive, such as purchases or votes.

## Keeping remotes safe

RoGrid compares what a client sends against the types you wrote before your function runs. If someone sends a number where `vote` expects a string, your code never sees it. [Runtime validation](/networking/validation/) covers the types you can use, including tables, unions, and Roblox types.

Types can't tell you whether a player is *allowed* to do something, though. That's why `vote` still looks for the map in `MAPS`. For rules you want to reuse, like cooldowns or admin-only actions, pass a `check` function:

```luau title="src/server/Voting.luau"
local ADMINS = { 1234567 } -- Roblox user IDs

local function isAdmin(player: Player): boolean
	return table.find(ADMINS, player.UserId) ~= nil
end

local resetVotes = Net.remote({ check = isAdmin }, function(player: Player)
	for _, voter in Players:GetPlayers() do
		voter:SetAttribute("Vote", nil)
	end
end)

return { vote = vote, clearVote = clearVote, resetVotes = resetVotes }
```

Learn how to write them in [Server checks](/networking/checks/).

## Next steps

- **[Runtime validation](/networking/validation/):** See which types you can send and how bad input is handled.
- **[Server checks](/networking/checks/):** Add cooldowns, permissions, and other rules to your remotes.
- **[State scopes](/state/scopes/):** Share live data with players without sending events by hand.
- **[Realms and places](/concepts/realms/):** Use remotes in games with more than one place.
