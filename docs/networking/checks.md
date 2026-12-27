---
title: Server checks
description: Add permissions, cooldowns, and game rules to your remotes with small, reusable check functions.
---

RoGrid already makes sure a client sends the right [types](/networking/validation/). A check decides whether that player is allowed to make the call right now. It's a small function that runs on the server before your remote does.

## Why types aren't enough

Imagine a remote for attacking with a sword. It takes a `target: Model`, so RoGrid rejects anything that isn't a model. An exploiter can still send a perfectly valid model from across the map, attack while dead, or call the remote 100 times a second.

None of that is a type problem. Those are the rules of your game, and checks are where you write them.

## Your first check

A check receives the player and the same arguments as your remote. Return `true` to let the call through, or `false` to block it:

```luau title="src/server/Combat.luau"
local Net = require("@rogrid/net")

local function isInRange(player: Player, target: Model): boolean
	local character = player.Character
	if not character then
		return false
	end

	local distance = (character:GetPivot().Position - target:GetPivot().Position).Magnitude
	return distance <= 10
end

local attack = Net.remote({ check = isInRange }, function(player: Player, target: Model)
	local humanoid = target:FindFirstChildOfClass("Humanoid")
	if humanoid then
		humanoid:TakeDamage(20)
	end
end)

return { attack = attack }
```

Nothing changes on the client. It still calls `Combat.attack(target)`.

Types are always validated first, so inside `isInRange` you already know `target` is a real `Model`.

## When a check blocks a call

If a check returns `false`, your remote's function never runs. What the client sees depends on the kind of remote:

- **One-way remotes**, like `attack`, ignore the call.
- **Remotes that return a value or use `await = true`** error on the client with a message like `RoGrid: check failed for @net/server/Admin:startRound`. You can [catch it with `pcall`](/networking/remotes/#handling-errors).

Mistakes keep the remote closed too. If a check errors, the call is blocked and the error shows up as a warning in your server output. Forgetting to return a value also counts as `false`. So does a check that's `nil`, on its own or in a list, so a typo like `Checks.isAlve` never silently skips a rule.

## Reusable checks

Rules like "is this player alive?" come up in lots of remotes. Keep them together in a normal server module:

```luau title="src/server/Checks.luau"
local Players = game:GetService("Players")

local Checks = {}

function Checks.isAlive(player: Player): boolean
	local character = player.Character
	local humanoid = character and character:FindFirstChildOfClass("Humanoid")
	return humanoid ~= nil and humanoid.Health > 0
end

function Checks.cooldown(seconds: number)
	local lastUsed: { [Player]: number } = {}

	Players.PlayerRemoving:Connect(function(player)
		lastUsed[player] = nil
	end)

	return function(player: Player): boolean
		local now = os.clock()
		local last = lastUsed[player]
		if last and now - last < seconds then
			return false
		end

		lastUsed[player] = now
		return true
	end
end

return Checks
```

Both checks only need the player, so that's the only parameter they take. You can use them on any remote, whatever other arguments it has.

### Cooldowns

`Checks.isAlive` is a check you pass as is. `Checks.cooldown` needs a setting, so you call it with a number of seconds and it returns the check:

```luau title="src/server/Emotes.luau"
local Net = require("@rogrid/net")
local Checks = require("@server/Checks")

local wave = Net.remote({ check = Checks.cooldown(2) }, function(player: Player)
	player:SetAttribute("Emote", "Wave")
end)

return { wave = wave }
```

Each call to `Checks.cooldown` starts a separate timer. To make several remotes share one, save it in a variable and pass that to each of them:

```luau
local abilityCooldown = Checks.cooldown(5)

local dash = Net.remote({ check = abilityCooldown }, function(player: Player)
	-- Dash forward
end)

local slam = Net.remote({ check = abilityCooldown }, function(player: Player)
	-- Slam the ground
end)
```

### Permissions

Permission checks work the same way. This one only lets certain players through:

```luau title="src/server/Admin.luau"
local Net = require("@rogrid/net")

local ADMINS = { 1234567 } -- Roblox user IDs

local function isAdmin(player: Player): boolean
	return table.find(ADMINS, player.UserId) ~= nil
end

local kick = Net.remote({ check = isAdmin }, function(player: Player, target: Player)
	target:Kick("You were kicked by an admin.")
end)

return { kick = kick }
```

Hiding the admin panel on the client is still nice for your players, but this check is what actually protects the remote.

## Using more than one check

Pass a list to combine several rules. Here's `attack` again, now with the `Checks` module from above:

```luau title="src/server/Combat.luau"
local Checks = require("@server/Checks")

local attack = Net.remote(
	{ check = { isInRange, Checks.isAlive, Checks.cooldown(0.5) } },
	function(player: Player, target: Model)
		local humanoid = target:FindFirstChildOfClass("Humanoid")
		if humanoid then
			humanoid:TakeDamage(20)
		end
	end
)
```

Checks run from first to last and stop at the first one that blocks the call. All of them have to pass before your function runs.

:::tip[A good order]
Start with checks that use the remote's own arguments, like `isInRange`. Put cooldowns last, so a blocked attempt doesn't use one up.
:::

## Check or regular code?

Use a check for calls that shouldn't happen at all: a player who isn't an admin, is too far away, or is clicking too fast.

If the answer is something the player should see, handle it in your function and return it. Not having enough coins is a normal part of using a shop, so `buy` should return `false` or a message instead of failing a check.

:::note
Checks only work on server remotes. Client remotes are called by your own server, so there's nothing to guard, and RoGrid reports an error if you add one.
:::

## Next steps

- **[Typed remotes](/networking/remotes/):** Return values, handle errors, and send events to clients.
- **[Runtime validation](/networking/validation/):** See every type you can use in a remote.
- **[State scopes](/state/scopes/):** Keep coins, health, and other live data in sync with your players.
