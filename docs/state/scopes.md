---
title: State scopes
description: Share live data from the server with everyone, with one player, or by key using @rogrid/state.
---

State is data that lives on the server and stays up to date on your players' screens. You change a normal table on the server, and RoGrid sends the change to every player who is allowed to see it. There are no events to fire and no values to copy by hand.

## Choosing a scope

There are three kinds of state. Pick the one that matches who the data belongs to:

| Scope | Use it for | Who sees it by default |
| --- | --- | --- |
| `State.global` | One value for the whole server, like the round status or timer | Everyone |
| `State.player` | One value per player, like a wallet or inventory | Only that player |
| `State.dict` | A collection that grows and shrinks, like plots, lobbies, or auctions | Nobody, until you say so |

## Global state

Use `State.global` when there is only one of something. Here's a round timer that every player can see:

```luau title="src/server/Round.luau"
local State = require("@rogrid/state")

local round = State.global({ status = "Intermission", timeLeft = 15 })

local function run(status: string, duration: number)
	round.status = status
	round.timeLeft = duration

	while round.timeLeft > 0 do
		task.wait(1)
		round.timeLeft -= 1
	end
end

return { round = round, run = run }
```

The rest of your server code uses it like any other module:

```luau title="src/server/main.luau"
local Round = require("@server/Round")

task.spawn(function()
	while true do
		Round.run("Intermission", 15)
		Round.run("Playing", 120)
	end
end)
```

`task.spawn` runs the loop in the background, so anything you add below it still runs.

:::note[A few small rules]
- Create state in regular server modules, not in `main.luau`, `client/`, or `shared/`.
- Create it at the top level of the module and include it in the table the module returns.
- Give empty tables and `nil` a type, like `{} :: { string }`, so RoGrid knows what will go in them.
- `State.global` always holds a table, even for a single value.
- State supports the types in [Runtime validation](/networking/validation/), except `buffer`. Buffers work in remotes, but not in state.
:::

## Player state

Use `State.player` when everyone needs their own copy. The table you pass in is the starting value for each player:

```luau title="src/server/PlayerData.luau"
local State = require("@rogrid/state")

local wallet = State.player({ coins = 100 })
local inventory = State.player({ items = {} :: { string } })

local function buyItem(player: Player, item: string, price: number): boolean
	if wallet[player].coins < price then
		return false
	end

	wallet[player].coins -= price
	table.insert(inventory[player].items, item)
	return true
end

return { wallet = wallet, inventory = inventory, buyItem = buyItem }
```

Each player gets their value when they join, and it's cleaned up after they leave. You can still read it in `Players.PlayerRemoving` to save it, as long as you read `wallet[player]` before anything that yields.

### Loading saved data

Use your usual save library to load a player's data. Start with `nil` so you can tell the difference between a new player and someone whose data hasn't arrived yet.

```luau title="src/server/Saves.luau"
local State = require("@rogrid/state")

type Profile = { level: number, coins: number }

local profile = State.player(nil :: Profile?)

-- Call this from your save library once a player's data has loaded.
local function onProfileLoaded(player: Player, data: Profile)
	if player.Parent then
		profile[player] = data
	end
end

return {
	profile = profile,
	onProfileLoaded = onProfileLoaded,
}
```

RoGrid keeps the same table you assigned. For example, if you pass in a ProfileStore profile's `Data` table, changes to its coins also update the player's balance on screen. Check that the player is still in the game before assigning the table.

:::caution[Don't replace real data with defaults]
If loading fails, leave the state as `nil` instead of filling in fresh defaults. Only write back to storage when `profile[player]` isn't `nil`, or a brief outage could overwrite a player's progress.
:::

## Dict state

Use `State.dict` when you have many of something and the list changes while the game runs. Each entry has its own key. This one tracks who owns each plot in a tycoon:

```luau title="src/server/Plots.luau"
local State = require("@rogrid/state")

type Plot = { owner: string, level: number }

local plots = State.dict({} :: { [string]: Plot }, { public = true })

local function claim(player: Player, plotId: string): boolean
	if plots[plotId] then
		return false
	end

	plots[plotId] = { owner = player.Name, level = 1 }
	return true
end

local function upgrade(plotId: string)
	local plot = plots[plotId]
	if plot then
		plot.level += 1
	end
end

local function release(plotId: string)
	plots[plotId] = nil
end

return { plots = plots, claim = claim, upgrade = upgrade, release = release }
```

A dict always needs a type, because it usually starts empty. Keys can be a `string`, a `number`, or a `Team`. For data keyed by player, use `State.player` instead.

Notice `{ public = true }`. Dict entries are private by default, so without it no player would see the plots. More on that in [Choosing who sees it](#choosing-who-sees-it).

## Reading and updating

Use ordinary Luau on the server. Keep the table you declared and change its contents. You can hold on to a row, pass it to another function, or use `table.insert`, `table.remove` and `table.sort` on a list.

For example, you can count a player's plots by looping over the table in `Plots.luau`.

```luau
local function countPlots(player: Player): number
	local count = 0
	for _, plot in plots do
		if plot and plot.owner == player.Name then
			count += 1
		end
	end
	return count
end
```

Set `plots[plotId] = nil` to free a single plot. Use `table.clear(plots)` to free them all at the end of a round.

## Reading on the client

Import the same module through `@state/`. RoGrid waits for the first update before running `client/main.luau`, so you can read your wallet right away. A loading screen in `preload/` still starts immediately. Games without synced state skip the wait.

```luau title="src/client/main.luau"
local PlayerData = require("@state/server/PlayerData")

local function canAfford(price: number): boolean
	return PlayerData.wallet.coins >= price
end
```

| Scope | What the client receives |
| --- | --- |
| Global | The table. Check for `nil` if it's private or you ever call `State.hide` on it. |
| Player | Your own value. If it starts as `nil`, check that your data has loaded. |
| Public player | A table keyed by `Player`. Check that a player's entry exists before using it. |
| Dict | A table of visible entries. A missing or hidden key reads as `nil`. |

Client tables are read-only. Ask the server to make changes with a [remote](/networking/remotes/). Each update gives you a new snapshot, so read `PlayerData.wallet` again when you need the latest balance. To keep your UI up to date, use [`State.live`](/state/watchers/).

### State and remotes

When a remote changes state the player can see, RoGrid sends that change before the reply. You can read the new balance as soon as the purchase succeeds.

```luau title="src/client/main.luau"
local Shop = require("@net/server/Shop")
local ShopState = require("@state/server/Shop")

local function buySword()
	if Shop.buy("sword") then
		print("Coins left:", ShopState.wallet.coins)
	end
end
```

## Choosing who sees it

Pass `{ public = true }` or `{ public = false }` as the second argument to change the default. For example, a leaderboard needs everyone's stats, not just your own:

```luau
local stats = State.player({ kills = 0 }, { public = true })
```

Player state is always one or the other: only the owner sees it, or everyone does. Global and dict state can also be shown to specific players.

### Showing state to some players

Make the state private, then call `State.show` for the players who should see it. Here, only players who find the note learn the vault code:

```luau title="src/server/Vault.luau"
local State = require("@rogrid/state")

local vault = State.global({ code = "4821" }, { public = false })

local function findNote(player: Player)
	State.show(vault, player)
end

return { vault = vault, findNote = findNote }
```

Until then, `vault` is `nil` on their client. The code is never sent to them, so there's nothing for an exploiter to dig up.

With a dict, you choose per entry. Pass the table, the key, then a player or a list of players. This trade is only visible to the two people in it:

```luau title="src/server/Trades.luau"
local State = require("@rogrid/state")

type Trade = { from: string, to: string, offer: string }

local trades = State.dict({} :: { [number]: Trade })
local nextId = 0

local function start(from: Player, to: Player, offer: string): number
	nextId += 1
	trades[nextId] = { from = from.Name, to = to.Name, offer = offer }
	State.show(trades, nextId, { from, to })
	return nextId
end

return { trades = trades, start = start }
```

### Hiding it again

`State.hide` takes the same arguments as `State.show`. The value disappears from that player's screen on the next update.

```luau
State.hide(vault, player)
State.hide(trades, tradeId, player)
```

An entry keeps its viewers when you change a field or update a simple value, like raising a bid from `5` to `6`. Replacing a table or removing the entry resets visibility to the dictionary's default. Call `State.show` again after assigning a new private row.

Use `State.viewers(vault)` or `State.viewers(trades, tradeId)` to get a list of the players who can see it right now.

:::note[Use private state for secrets]
`State.show` and `State.hide` only last until the player leaves the server. If you hide public state from someone and they rejoin, they can see it again. For anything secret, use `{ public = false }` with `State.show`. That way, a player who rejoins sees nothing until you show it to them again.
:::

## Next steps

- **[Reacting to state](/state/watchers/):** Update your UI whenever state changes.
- **[Typed remotes](/networking/remotes/):** Let players ask the server to change state.
- **[Realms and places](/concepts/realms/):** Use state in games with more than one place.
