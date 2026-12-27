---
title: Watching changes
description: Keep your UI in sync with server state using State.watch on the client.
---

`State.watch` runs a function on the client, then runs it again whenever the state it uses changes. It's the easiest way to keep your UI in sync with the server.

## Your first watcher

Say the server keeps a round timer in [global state](/state/scopes/#global-state). Read it inside `State.watch` to show it on screen:

```luau title="src/client/main.luau"
local Players = game:GetService("Players")
local State = require("@rogrid/state")
local RoundState = require("@state/server/Round")

local ui = Players.LocalPlayer:WaitForChild("PlayerGui"):WaitForChild("RoundGui")
local statusLabel = ui:WaitForChild("StatusLabel") :: TextLabel

State.watch(function()
	local round = RoundState.round
	if round then
		statusLabel.Text = `{round.status}: {round.timeLeft}`
	else
		statusLabel.Text = "Loading..."
	end
end)
```

That's all you need. There's no event to connect and no list of values to subscribe to. RoGrid sees that the function reads `RoundState.round` and runs it again each time the round changes.

:::tip
Turn off `ResetOnSpawn` on any `ScreenGui` a long-lived watcher updates. Otherwise, Roblox replaces it when the player respawns, and your watcher keeps updating the old one.
:::

`State.watch` only works on the client. On the server, you already know when state changes, because your own code changes it.

## Handling `nil`

A watcher runs once right away, often before the first values have arrived from the server. At that point the state is still `nil`, which is why the example checks `if round then`.

You don't need to wait for anything. When the values arrive, the watcher runs again. Use the `nil` case to show a loading message, or skip it and leave your UI as it is:

```luau
State.watch(function()
	if PlayerState.wallet then
		coinsLabel.Text = `Coins: {PlayerState.wallet.coins}`
	end
end)
```

State also goes back to `nil` if the server hides it from the player, so the same check covers that too.

## What a watcher follows

A watcher follows every state it reads, and you can read as many as you like:

```luau
State.watch(function()
	local round = RoundState.round
	local wallet = PlayerState.wallet
	if round and wallet then
		infoLabel.Text = `{round.status} | {wallet.coins} coins`
	end
end)
```

This runs when either `round` or `wallet` changes. If the server changes both in the same frame, or changes one of them several times, the updates arrive together and the watcher runs once with the final values.

For a watcher to notice a read, it has to happen inside the function itself. Two cases to look out for:

- **Reading outside the watcher.** If you write `local wallet = PlayerState.wallet` at the top of your file, you keep whatever it was at that moment, which is usually `nil`. Read it inside the watcher instead.
- **Reading later.** State you read inside a button's `Activated` handler or a `task.spawn` isn't followed, even if that code is inside the watcher.

### Reacting to one field

Watchers follow a whole state, not single fields. A watcher that only uses `round.status` still runs every second when `round.timeLeft` ticks down. That's fine for setting text, but not for something like playing a sound. Remember the last value and compare:

```luau
local lastStatus: string? = nil

State.watch(function()
	local round = RoundState.round
	if round and round.status ~= lastStatus then
		lastStatus = round.status
		roundSound:Play()
	end
end)
```

## Cleaning up between runs

If your watcher creates something, return a function that removes it. RoGrid calls it before the next run, and once more when you stop the watcher.

This makes lists simple. Create a row for each entry, and clear the old rows before the new ones appear:

```luau title="src/client/PlotList.luau"
local Players = game:GetService("Players")
local State = require("@rogrid/state")
local PlotState = require("@state/server/Plots")

local function start()
	local ui = Players.LocalPlayer:WaitForChild("PlayerGui"):WaitForChild("PlotGui")
	local list = ui:WaitForChild("List") :: ScrollingFrame
	local template = ui:WaitForChild("RowTemplate") :: TextLabel

	State.watch(function()
		local rows: { TextLabel } = {}

		for plotId, plot in PlotState.plots or {} do
			local row = template:Clone()
			row.Text = `{plotId}: {plot.owner} (level {plot.level})`
			row.Parent = list
			table.insert(rows, row)
		end

		return function()
			for _, row in rows do
				row:Destroy()
			end
		end
	end)
end

return { start = start }
```

Require it from `src/client/main.luau` and call `PlotList.start()`. When a plot is claimed, upgraded, or released, the list updates itself.

## Stopping a watcher

A watcher for your main HUD can run for the whole game. For a menu that opens and closes, stop the watcher when the menu goes away. `State.watch` returns a connection with a `Disconnect` method, just like a Roblox event:

```luau title="src/client/ShopMenu.luau"
local Players = game:GetService("Players")
local ReplicatedStorage = game:GetService("ReplicatedStorage")
local State = require("@rogrid/state")
local PlayerState = require("@state/server/PlayerData")

local playerGui = Players.LocalPlayer:WaitForChild("PlayerGui")
local template = ReplicatedStorage:WaitForChild("ShopMenu") :: ScreenGui

local function open()
	local menu = template:Clone()
	local coinsLabel = menu:WaitForChild("CoinsLabel") :: TextLabel
	local closeButton = menu:WaitForChild("CloseButton") :: TextButton
	menu.Parent = playerGui

	local watcher = State.watch(function()
		if PlayerState.wallet then
			coinsLabel.Text = `Coins: {PlayerState.wallet.coins}`
		end
	end)

	closeButton.Activated:Once(function()
		watcher:Disconnect()
		menu:Destroy()
	end)
end

return { open = open }
```

`Disconnect` also runs the watcher's cleanup function if it returned one. You can check `watcher.Connected` to see whether it's still running.

## Tips for good watchers

- **Don't yield.** Avoid `task.wait`, `WaitForChild`, and remote calls inside a watcher. The first run would hold up the code after `State.watch`, and later runs could overlap. Find your UI before you create the watcher, and use `task.spawn` for slow work.
- **Keep them small.** A watcher can run often, so stick to things like setting text or showing a frame. Several small watchers are better than one that updates your whole UI.
- **Errors stay contained.** If a watcher errors during an update, you'll see it in the output and your other watchers keep running. The broken one tries again on the next change. An error on the very first run stops the code that called `State.watch`, like any other function call.

## Next steps

- **[State scopes](/state/scopes/):** Choose between global, player, and dict state, and control who sees it.
- **[Typed remotes](/networking/remotes/):** Send one-time messages, like announcements, instead of values that stay around.
