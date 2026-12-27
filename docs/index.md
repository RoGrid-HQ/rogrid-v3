---
title: Introduction
description: A Luau framework for Roblox games with typed remotes, synced state, and clear client/server boundaries.
---

RoGrid is a Luau framework for building Roblox games. You organize your code into plain `server`, `client`, and `shared` modules, and RoGrid handles the plumbing between them: typed remotes, synced state, automatic input checks, and editor autocomplete.

Instead of wiring up `RemoteEvent` folders by hand, duplicating types across the client and server, or untangling script load order, you write straightforward Luau and ship standard Roblox output.

## Why RoGrid?

- **Typed remotes without the boilerplate.** Wrap a server function in `Net.remote(...)` and call it straight from the client. RoGrid creates the underlying remotes and validates incoming arguments automatically.
- **Synced state in a few lines.** Define global, per-player, or keyed state on the server with `@rogrid/state`. Edit a table on the server and players see the change automatically.
- **Server and client boundaries enforced before you hit Play.** Keep code organized by folder with short `@` imports. If a client script tries to require server code, RoGrid catches it right away.
- **Fits the Roblox tools you already use.** Outputs standard Luau with a `default.project.json` for Rojo or Argon, gives you autocomplete through `luau-lsp`, and supports Wally and Pesde packages.

## How a project looks

A RoGrid project has no `.server.luau` or `.client.luau` suffixes. Where a file lives decides where it runs, and `main.luau` inside `server/` or `client/` runs automatically at startup:

```text
my-game/
├── rogrid.toml
└── src/
    ├── server/
    │   ├── main.luau
    │   └── Shop.luau
    ├── client/
    │   └── main.luau
    └── shared/
```

`rogrid.toml` holds your project name and optional settings. Across your modules, you import files with short aliases like `@server/Shop`, `@client/HUD`, and `@shared/Config`, and the same layout scales to multi-place games in one repository.

Learn more in [Project structure](/concepts/project-structure/) and [Realms and places](/concepts/realms/).

## A quick look

Here is a small shop flow in two files (one on the server, one on the client) showing how synced player state and a typed remote work together.

First, declare each player's wallet and a `buy` remote on the server in `src/server/Shop.luau`:

```luau title="src/server/Shop.luau"
local Net = require("@rogrid/net")
local State = require("@rogrid/state")

local PRICES = { sword = 100, potion = 25 }
local wallet = State.player({ coins = 250 })

local buy = Net.remote(function(player: Player, item: string): boolean
	local price = PRICES[item]
	if not price or wallet.get(player).coins < price then
		return false
	end

	wallet.edit(player).coins -= price
	return true
end)

return { wallet = wallet, buy = buy }
```

On the client, import that server module through `@net/` and `@state/` to keep your HUD in sync with `State.watch` and call `Shop.buy` when a player clicks a button. (`ShopGui` is a `ScreenGui` you've made in Studio with `ResetOnSpawn` turned off.)

```luau title="src/client/main.luau"
local Players = game:GetService("Players")
local State = require("@rogrid/state")
local Shop = require("@net/server/Shop")
local ShopState = require("@state/server/Shop")

local ui = Players.LocalPlayer:WaitForChild("PlayerGui"):WaitForChild("ShopGui")
local coinsLabel = ui:WaitForChild("CoinsLabel") :: TextLabel
local buyButton = ui:WaitForChild("BuySword") :: TextButton

State.watch(function()
	if ShopState.wallet then
		coinsLabel.Text = `Coins: {ShopState.wallet.coins}`
	end
end)

buyButton.Activated:Connect(function()
	local ok = Shop.buy("sword")
	buyButton.Text = if ok then "Purchased!" else "Not enough coins"
end)
```

A lot happens quietly behind those two files:

- **Autocomplete from server to client.** Your editor knows that `Shop.buy` takes a `string` and returns a `boolean`. Roblox fills in the `player` for you, so the client never passes it.
- **Bad input never reaches your code.** If an exploiter sends `nil` or a number instead of an item name, RoGrid rejects it before `buy` runs. Tables and unions are checked the same way.
- **State that stays private and up to date.** Each player only receives their own wallet, and only the fields that changed. It's `nil` until the first sync arrives, which is why the example checks for it. When `coins` changes on the server, `State.watch` runs again and updates the label.

:::tip[Get autocomplete in your editor]
RoGrid writes a `.luaurc` file with strict mode and all of your `@` aliases, and keeps it up to date for you. Add the two `luau-lsp` settings from [Editor setup](/tooling/editor/) to get full autocomplete, including synced state.
:::

Explore the full APIs in [Typed remotes](/networking/remotes/), [Runtime validation](/networking/validation/), and [State scopes](/state/scopes/).

## Your development loop

Install the CLI with [Rokit](https://github.com/rojo-rbx/rokit), create a project, and start the dev watcher:

```bash
rokit add --global RoGrid-HQ/rogrid-v3 rogrid
rogrid init my-game
cd my-game
rogrid dev
```

While `rogrid dev` is running, every save rebuilds your project into `.rogrid/`. That keeps `.rogrid/default.project.json` ready for Rojo or Argon to sync into Roblox Studio, refreshes editor types, and reports live build status to the optional [Studio Companion plugin](/tooling/studio/) (`rogrid plugin install`).

When you want to verify a project in CI or produce a release build, run `rogrid check` or `rogrid build`.

## Where to go next

- **[Installation](/getting-started/installation/):** Install the `rogrid` CLI with Rokit or a prebuilt release binary.
- **[Your first project](/getting-started/first-project/):** Create a project, sync it into Roblox Studio, and run your first Play test.
- **[Project structure](/concepts/project-structure/):** Learn how server/client boundaries, `main.luau` entrypoints, and multi-place layouts work.
- **[Typed remotes](/networking/remotes/):** Build client-to-server requests, server-to-client events, unreliable remotes, and [server checks](/networking/checks/).
- **[State scopes](/state/scopes/):** Sync global, per-player, and keyed state and respond to updates with [watchers](/state/watchers/).
