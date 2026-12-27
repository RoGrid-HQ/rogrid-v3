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
	round.set({ status = status, timeLeft = duration })

	while round.get().timeLeft > 0 do
		task.wait(1)
		round.edit().timeLeft -= 1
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
	if wallet.get(player).coins < price then
		return false
	end

	wallet.edit(player).coins -= price
	table.insert(inventory.edit(player).items, item)
	return true
end

return { wallet = wallet, inventory = inventory, buyItem = buyItem }
```

Each player gets their value when they join, and it's cleaned up after they leave. You can still read it in `Players.PlayerRemoving` to save it, as long as you call `.get(player)` before anything that yields.

### Loading saved data

If a player's data has to load first, start with `nil` and set it when it's ready:

```luau title="src/server/Saves.luau"
local DataStoreService = game:GetService("DataStoreService")
local Players = game:GetService("Players")
local State = require("@rogrid/state")

local store = DataStoreService:GetDataStore("Saves")

type Save = { level: number, coins: number }

local save = State.player(nil :: Save?)

local function loadSave(player: Player)
	local ok, data = pcall(function()
		return store:GetAsync(tostring(player.UserId))
	end)

	if not ok then
		warn(`Could not load data for {player.Name}:`, data)
		return
	end

	save.set(player, data or { level = 1, coins = 0 })
end

Players.PlayerAdded:Connect(loadSave)
for _, player in Players:GetPlayers() do
	task.spawn(loadSave, player)
end

return { save = save }
```

If the player leaves while their data is loading, the `.set` is ignored.

:::caution[Don't replace real data with defaults]
If loading fails, leave the state as `nil`. Only write to the DataStore when `save.get(player)` isn't `nil`, or a short outage could overwrite someone's progress with a fresh save.
:::

## Dict state

Use `State.dict` when you have many of something and the list changes while the game runs. Each entry has its own key. This one tracks who owns each plot in a tycoon:

```luau title="src/server/Plots.luau"
local State = require("@rogrid/state")

type Plot = { owner: string, level: number }

local plots = State.dict({} :: { [string]: Plot }, { public = true })

local function claim(player: Player, plotId: string): boolean
	if plots.get(plotId) then
		return false
	end

	plots.set(plotId, { owner = player.Name, level = 1 })
	return true
end

local function upgrade(plotId: string)
	if plots.get(plotId) then
		plots.edit(plotId).level += 1
	end
end

local function release(plotId: string)
	plots.remove(plotId)
end

return { plots = plots, claim = claim, upgrade = upgrade, release = release }
```

A dict always needs a type, because it usually starts empty. Keys can be a `string`, a `number`, or a `Team`. For data keyed by player, use `State.player` instead.

Notice `{ public = true }`. Dict entries are private by default, so without it no player would see the plots. More on that in [Choosing who sees it](#choosing-who-sees-it).

## Reading and updating

The three scopes share the same methods. Global state needs no key, player state takes a player, and dict state takes a key:

| | `State.global` | `State.player` | `State.dict` |
| --- | --- | --- | --- |
| Read | `get()` | `get(player)` | `get(key)` |
| Change some fields | `edit()` | `edit(player)` | `edit(key)` |
| Replace it | `set(value)` | `set(player, value)` | `set(key, value)` |
| Read all of them | | `all()` | `all()` |
| Remove | | | `remove(key)`, `clear()` |

**`get`** is for reading only. Trying to change the table it returns causes an error, so you can't update state by accident. On a dict, it returns `nil` when the key doesn't exist.

**`edit`** gives you a table you can change directly, including nested tables. Only the fields that changed are sent. The value has to exist already, so use `set` to add a dict entry or fill in a player value that started as `nil`.

**`set`** replaces the whole value with a copy of the table you pass in.

:::tip
Call `.edit` each time you want to make a change. The table it returns is only good for the current frame, so don't hold on to it across a `task.wait`.
:::

Player and dict state can also hold simple values. Update those with `set`, since `edit` only works on tables:

```luau
local level = State.player(1)

local function levelUp(player: Player)
	level.set(player, level.get(player) + 1)
end
```

## Reading on the client

Import the same module through `@state/` to read its state from the client. `src/server/PlayerData.luau` becomes `@state/server/PlayerData`:

```luau title="src/client/main.luau"
local PlayerState = require("@state/server/PlayerData")

local function canAfford(price: number): boolean
	local wallet = PlayerState.wallet
	return wallet ~= nil and wallet.coins >= price
end
```

You get the values directly, with autocomplete and no `.get`. What you read depends on the scope:

| On the server | On the client |
| --- | --- |
| `State.global` | `RoundState.round.timeLeft` |
| `State.player` | `PlayerState.wallet.coins` (your own) |
| `State.player` with `{ public = true }` | `PlayerState.stats[player].kills` |
| `State.dict` | `PlotState.plots[plotId].level` |

There are three things to keep in mind:

- **State starts as `nil`.** It takes a moment for the first values to arrive after a player joins, so check for `nil` before you use them.
- **Single entries can be `nil` too.** In dicts and public player state, `PlotState.plots[plotId]` or `PlayerState.stats[player]` is `nil` when that entry doesn't exist or is hidden from you. Check it before reading a field like `.level`.
- **Clients can only read.** Writing to state on the client causes an error. To change something, call a [remote](/networking/remotes/) and let the server decide.

Each update brings a new table, so read `PlayerState.wallet` again when you need it instead of saving it in a variable for later. To update your UI whenever a value changes, use [`State.watch`](/state/watchers/).

### State and remotes

When a remote changes state and then returns, the client normally receives the new state first. If the player can see that state and has already loaded it, it's up to date by the time the call returns:

```luau title="src/client/main.luau"
local Shop = require("@net/server/Shop")
local ShopState = require("@state/server/Shop")

local function buySword()
	if Shop.buy("sword") and ShopState.wallet then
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

Make the state private, then call `show` for the players who should see it. Here, only players who find the note learn the vault code:

```luau title="src/server/Vault.luau"
local State = require("@rogrid/state")

local vault = State.global({ code = "4821" }, { public = false })

local function findNote(player: Player)
	vault.show(player)
end

return { vault = vault, findNote = findNote }
```

Until then, `vault` is `nil` on their client. The code is never sent to them, so there's nothing for an exploiter to dig up.

With a dict, you choose per entry. Pass the key first, then a player or a list of players. This trade is only visible to the two people in it:

```luau title="src/server/Trades.luau"
local State = require("@rogrid/state")

type Trade = { from: string, to: string, offer: string }

local trades = State.dict({} :: { [number]: Trade })
local nextId = 0

local function start(from: Player, to: Player, offer: string): number
	nextId += 1
	trades.set(nextId, { from = from.Name, to = to.Name, offer = offer })
	trades.show(nextId, { from, to })
	return nextId
end

return { trades = trades, start = start }
```

### Hiding it again

`hide` takes the same arguments as `show` and does the opposite. The value disappears from that player's client:

```luau
vault.hide(player)
trades.hide(tradeId, player)
```

Updating a dict entry with `edit` or `set` keeps the same viewers. Removing it forgets them, so if you add the same key again later, call `show` again too.

To check who can see something right now, `vault.viewers()` and `trades.viewers(tradeId)` return a list of players.

:::note[Use private state for secrets]
`show` and `hide` only last until the player leaves the server. If you `hide` public state from someone and they rejoin, they can see it again. For anything secret, use `{ public = false }` with `show`. That way, a player who rejoins sees nothing until you show it to them again.
:::

## Next steps

- **[Watching changes](/state/watchers/):** Update your UI whenever state changes.
- **[Typed remotes](/networking/remotes/):** Let players ask the server to change state.
- **[Realms and places](/concepts/realms/):** Use state in games with more than one place.
