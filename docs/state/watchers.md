---
title: Reacting to state
description: Keep Roblox properties in sync, respond to changes, and build lists that follow your players' data.
---

A timer should show the time left right away. A round-start sound should play only when the round begins. Use `State.live` for the label and `State.on` for the sound. Both work on the client and the server.

## Keeping a property up to date

Start with the [round timer](/state/scopes/#global-state). In Studio, add a `ScreenGui` named `HUD` to `StarterGui` with a `TextLabel` named `Timer` and a `Sound` named `StartSound`. Turn off `ResetOnSpawn` on the HUD.

```luau title="src/client/main.luau"
local Players = game:GetService("Players")
local State = require("@rogrid/state")
local Round = require("@state/server/Round")

local hud = Players.LocalPlayer:WaitForChild("PlayerGui"):WaitForChild("HUD")
local timer = hud:WaitForChild("Timer") :: TextLabel
local sound = hud:WaitForChild("StartSound") :: Sound

timer.Text = State.live(`{Round.round.timeLeft}s`)

State.on(Round.round.status):Connect(function(status, previous)
	if status == "Playing" then
		sound:Play()
	end
	print(previous, "to", status)
end)
```

`State.live` sets the property immediately and writes it again only when the result changes. Assign it directly to a property, with the whole expression inside the parentheses.

On the client, `local w = Shop.wallet` saves a one-time snapshot. Read `Shop.wallet.coins` inside `State.live(...)` to keep a balance up to date.

Binding the same property again replaces the previous binding. Setting `Parent` to `nil` keeps it active, so you can move a menu between screens. Destroying the label stops its bindings automatically.

## Responding to a change

`State.on` gives you the new value and the previous one. It skips the initial value. In the example above, a tick of `timeLeft` leaves the sound alone because `status` hasn't changed.

All three signals, `State.on`, `State.added` and `State.removed`, work like Roblox events. Use `:Connect` to keep listening, `:Once` to listen once, or `:Wait()` to pause the current thread until the signal fires. Save the connection when you want to stop listening later.

```luau
local connection = State.on(Round.round.timeLeft):Connect(function(seconds)
	if seconds == 5 then
		print("Five seconds left!")
	end
end)

timer.Destroying:Once(function()
	connection:Disconnect()
end)
```

## Building a list

Use `State.added` and `State.removed` to give each [plot](/state/scopes/#dict-state) a row. This example uses a `ScrollingFrame` with a `UIListLayout`, a button template, and a search box.

```luau title="src/client/PlotList.luau"
local State = require("@rogrid/state")
local Plots = require("@state/server/Plots")

local function mount(list: ScrollingFrame, template: TextButton, search: TextBox)
	local added = State.added(Plots.plots):Connect(function(id, plot)
		local row = template:Clone()
		row.Name = id
		row.Text = State.live(`{plot.owner} (Lv. {plot.level})`)
		row.LayoutOrder = State.live(-plot.level)
		row.Visible = State.live(
			string.find(plot.owner:lower(), search.Text:lower(), 1, true) ~= nil
		)
		row.Activated:Connect(function()
			print(id, plot.level)
		end)
		row.Parent = list
	end)

	local removed = State.removed(Plots.plots):Connect(function(id, lastPlot)
		print(lastPlot.owner, "left the list")
		local row = list:FindFirstChild(id)
		if row then
			row:Destroy()
		end
	end)

	list.Destroying:Once(function()
		added:Disconnect()
		removed:Disconnect()
	end)
end

return { mount = mount }
```

`State.added` runs once for each visible entry when you connect, then once for each new or newly visible key. Changing a level updates the existing row.

Write the `:Connect` or `:Once` callback inline to keep `plot` live, even inside the button's click handler. If you pass a separate named function, it receives the entry's initial value. Use a new local if you need to reassign that value.

`State.removed` runs when a key disappears or the server hides it. You get the key and its last visible value. It never replays earlier removals.

## Local UI state

You can also use ordinary variables. A menu can switch tabs without sending anything to the server.

```luau
local tab = "Weapons"
weaponsPage.Visible = State.live(tab == "Weapons")
petsPage.Visible = State.live(tab == "Pets")

weaponsButton.Activated:Connect(function()
	tab = "Weapons"
end)

petsButton.Activated:Connect(function()
	tab = "Pets"
end)
```

Keep these expressions quick. RoGrid checks local variables, time and properties like `search.Text` before each frame. Find your UI first and keep waits and remote calls out of expressions. A yielding expression disconnects and prints a warning.

## Using a UI library

You can keep your existing components. Pass a function that reads the latest value, such as `function() return Round.round.timeLeft end`, to a small helper in your client code.

### Vide

Give Vide a source and let it disconnect when the component goes away.

```luau
local function fromRoGrid<T>(read: () -> T): () -> T
	local source = Vide.source(read())
	Vide.cleanup(State.on(read()):Connect(function(value) source(value) end))
	return source
end
```

### Fusion

Keep the connection in the same scope as the value.

```luau
local function fromRoGrid<T>(scope: Fusion.Scope, read: () -> T): Fusion.Value<T>
	local value = scope:Value(read())
	table.insert(scope, State.on(read()):Connect(function(nextValue)
		value:set(nextValue)
	end))
	return value
end
```

### React Lua

Read again when the effect starts so a change between rendering and connecting reaches the component. Return a cleanup function to disconnect on unmount.

```luau
local function useRoGrid<T>(read: () -> T, deps: { unknown }?): T
	local value, setValue = React.useState(read())
	React.useEffect(function()
		setValue(read())
		local connection = State.on(read()):Connect(function(nextValue)
			setValue(nextValue)
		end)
		return function() connection:Disconnect() end
	end, deps or {})
	return value
end
```
