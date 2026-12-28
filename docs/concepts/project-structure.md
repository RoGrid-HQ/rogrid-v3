---
title: Project structure
description: Where your code goes, how main.luau starts your game, and what RoGrid generates for you.
---

In a RoGrid project, the folder a file lives in decides where it runs. Server code goes in `server/`, client code goes in `client/`, and anything both sides need goes in `shared/`.

## The basic layout

`rogrid init` sets up the essentials. Once your game has grown a little, it might look like this:

```text
my-game/
├── rogrid.toml
├── .luaurc
├── .rogrid/
└── src/
    ├── server/
    │   ├── main.luau
    │   ├── Leaderstats.luau
    │   └── Shop.luau
    ├── client/
    │   ├── main.luau
    │   └── ShopMenu.luau
    ├── shared/
    │   └── Prices.luau
    └── preload/
        └── main.luau
```

| Path | What it's for |
| --- | --- |
| `rogrid.toml` | Your project's name and settings |
| `src/server/` | Code that runs on the server |
| `src/client/` | Code that runs on each player's device |
| `src/shared/` | Modules both sides can use |
| `src/preload/` | Optional code that runs while the game is still loading |
| `.luaurc` | Import settings for your editor, kept up to date by RoGrid |
| `.rogrid/` | The output RoGrid builds for Roblox |

Inside those folders, organize things however you like. Subfolders become part of the import path, so `src/server/Weapons/Sword.luau` is `@server/Weapons/Sword`.

:::note[Prefer no src folder?]
Run `rogrid init --no-src` to put `server/`, `client/`, and `shared/` at the top of your project instead. Both layouts work the same way, but you can't mix them.
:::

## Starting your game with `main.luau`

`server/main.luau` runs once when a server starts. `client/main.luau` runs once for each player when they join. Every other file is a regular module that loads when something requires it.

A good pattern is to let each module describe what it does, then start it from `main.luau`. Here's a module that adds a leaderboard:

```luau title="src/server/Leaderstats.luau"
local Players = game:GetService("Players")

local function addLeaderstats(player: Player)
	local leaderstats = Instance.new("Folder")
	leaderstats.Name = "leaderstats"

	local wins = Instance.new("IntValue")
	wins.Name = "Wins"
	wins.Parent = leaderstats

	leaderstats.Parent = player
end

local function start()
	Players.PlayerAdded:Connect(addLeaderstats)
	for _, player in Players:GetPlayers() do
		addLeaderstats(player)
	end
end

return { start = start }
```

And here's the file that starts it:

```luau title="src/server/main.luau"
local Leaderstats = require("@server/Leaderstats")

Leaderstats.start()
```

As your game grows, `main.luau` stays short and shows you exactly what starts, and in what order.

There are a few rules to remember:

- `main.luau` is lowercase and sits directly inside `server/`, `client/`, or `preload/`. A file like `server/Weapons/main.luau` is just a regular module.
- Other files can't require it, so it doesn't return or export anything. You can still use a plain `return` to stop early.
- `shared/` doesn't have one, because shared code only runs when the server or client imports it.
- [Remotes](/networking/remotes/) and [state](/state/scopes/) go in regular modules, not in `main.luau`.

### Modules that load on their own

Server modules that create remotes or state load automatically, so you don't have to require them from `main.luau` just to make them work. The same goes for client modules with remotes.

### Running code while the game loads

Code in `preload/main.luau` is the first to run on a player's device, before the rest of your game has arrived. That makes it the right place for a custom loading screen.

This example shows a `ScreenGui` named `LoadingScreen` that you've placed in `ReplicatedFirst`, then removes it once the game is ready:

```luau title="src/preload/main.luau"
local Players = game:GetService("Players")
local ReplicatedFirst = game:GetService("ReplicatedFirst")

local screen = ReplicatedFirst:WaitForChild("LoadingScreen"):Clone()
screen.Parent = Players.LocalPlayer:WaitForChild("PlayerGui")
ReplicatedFirst:RemoveDefaultLoadingScreen()

if not game:IsLoaded() then
	game.Loaded:Wait()
end
screen:Destroy()
```

You can add more files to `preload/`, but they can only import each other. The rest of your code may not have loaded yet. If the folder doesn't have a `main.luau`, RoGrid leaves it out of your game.

### Startup order

Your game starts in the same order every time:

- **On the server:** modules with remotes or state start first, then `server/main.luau`.
- **On the client:** `preload/main.luau` starts first, from `ReplicatedFirst`, while the rest of your client code loads. Modules with remotes come next, then `client/main.luau`.

Each of these starts in its own thread with `task.spawn`, so a slow one doesn't hold up the rest. It also means `main.luau` can start before an earlier module has finished. If other startup code needs a module right away, don't use `task.wait()` or load from a DataStore at the top level of that module. Put that work in a function like `start()` instead.

There's nothing to configure. If one of your own modules has to start before another, call them in that order in `main.luau`.

## Splitting up a module with `init.luau`

When a module gets too big for one file, turn it into a folder. Rename `Round.luau` to `Round/init.luau` and put the new pieces next to it:

```text
src/server/
├── main.luau
└── Round/
    ├── init.luau
    ├── Countdown.luau
    └── Map.luau
```

The folder still acts as one module, so every `require("@server/Round")` keeps working. Inside `init.luau`, use `@self/` to reach the other files in the folder:

```luau title="src/server/Round/init.luau"
local Countdown = require("@self/Countdown")
local Map = require("@self/Map")

local function start()
	Countdown.run(10)
	Map.load("Castle")
end

return { start = start }
```

Move the original file rather than copying it, because `Round.luau` and a `Round/` folder can't exist side by side. You also can't put `init.luau` directly inside `server/`, `client/`, `shared/`, or `preload/`. For startup code, use `main.luau`.

## No `.server.luau` or `.client.luau`

If you've used Rojo before, you're probably used to naming files `Door.server.luau` or `HUD.client.luau`. Each of those becomes a separate script that starts by itself, and it's hard to know which one runs first.

RoGrid doesn't need the suffixes. The folder already says where the code runs, and `main.luau` decides when it starts. If RoGrid finds one of these files, it shows an error and tells you what to rename.

Here's how to bring over existing files:

| Before | In RoGrid |
| --- | --- |
| `Door.server.luau` | `server/Door.luau`, required from `server/main.luau` |
| `HUD.client.luau` | `client/HUD.luau`, required from `client/main.luau` |
| `init.server.luau` | `server/main.luau` |
| `Door.lua` | `Door.luau` |

A few things to check as you move over:

- **Return something from each module.** Scripts don't return a value, but modules have to. Wrap the old code in a `start()` function, return `{ start = start }`, and call it from `main.luau`.
- **Use the new project file.** Point Rojo or Argon at `.rogrid/default.project.json` instead of your old one.
- **Swap out custom aliases.** RoGrid replaces the `aliases` in an existing `.luaurc` with its own, so update any imports that used yours.

Other dots in file names are fine. `server/Shop.v2.luau` is imported as `@server/Shop.v2`.

## The `.rogrid` folder

Every build writes its output to `.rogrid/`:

```text
.rogrid/
├── default.project.json      The project file you give to Rojo or Argon
├── packages.sourcemap.json   Package map for luau-lsp autocomplete
├── out/                      Your game, ready for Roblox
└── stubs/                    Types that power autocomplete
```

**Don't edit anything in here.** The next build replaces your changes and deletes files it didn't create. Make your changes in `src/` instead.

`rogrid init` adds `.rogrid/` to your `.gitignore`, so it stays out of your repository. After cloning a project, run `rogrid dev` or `rogrid build` once to create it.

In Studio, your code appears in a folder named `RoGrid` inside services like `ServerScriptService` and `ReplicatedStorage`. Maps, models, and UI you build elsewhere in Studio are left alone.

## Games with more than one place

If your game has a lobby and a separate arena, you can keep both in the same project. Code in `src/` goes into every place, and each place gets its own folder for everything else:

```text
my-game/
├── rogrid.toml
├── src/
└── places/
    ├── lobby/
    │   └── src/
    └── arena/
        └── src/
```

Each place has its own `server/`, `client/`, and `shared/` folders, and they work just like the ones on this page. Read [Realms and places](/concepts/realms/#games-with-multiple-places) to set it up.

## Next steps

- **[Realms and places](/concepts/realms/):** See what each folder can import and how to build multi-place games.
- **[Imports and aliases](/concepts/imports/):** Learn every `@` import and how to use Wally or Pesde packages.
- **[Configuration](/reference/configuration/):** Look up the settings in `rogrid.toml`.
