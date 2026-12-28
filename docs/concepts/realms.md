---
title: Realms and places
description: What server, client, shared, and preload mean, what each one can import, and how to build games with multiple places.
---

A **realm** is where a piece of code runs. RoGrid has four of them, and each one is a folder in your project:

| Realm | Where it runs | Where you'll find it in Studio |
| --- | --- | --- |
| `server` | On the game server | `ServerScriptService` |
| `client` | On each player's device | `StarterPlayerScripts` |
| `shared` | On whichever side imports it | `ReplicatedStorage` |
| `preload` | On each player's device, while the game loads | `ReplicatedFirst` |

## Choosing a realm

- **`server`** is for anything you need to trust, like saving data, giving rewards, and dealing damage. Players never receive this code.
- **`client`** is for what a player sees and does, like menus, input, camera, and effects.
- **`shared`** is for things both sides need to agree on, like item prices, types, and helper functions.
- **`preload`** is for loading screens. Most games only need [one small file](/concepts/project-structure/#running-code-while-the-game-loads) here, or none at all.

:::note[Keep secrets on the server]
Everything outside `server/` is sent to players, and exploiters can read it. That includes `shared/`.
:::

The server and each client get their own copy of a shared module. If the server changes a value in a shared table, players won't see the change. To keep live data in sync, use [state](/state/scopes/).

## What can import what

RoGrid checks every import, so server code can't slip into the client by accident:

| Code in | Import `server` | Import `client` | Import `shared` | Import `preload` |
| --- | --- | --- | --- | --- |
| `server` | Yes | No | Yes | No |
| `client` | No | Yes | Yes | No |
| `shared` | No | No | Yes | No |
| `preload` | No | No | No | Yes |

If you break one of these rules, `rogrid dev`, `rogrid check`, and `rogrid build` all point to the exact line:

```text
error[import/cross-realm]: `client` module cannot import `server` module `src/server/Shop.luau`
  --> src/client/ShopMenu.luau:1:22
```

### Working across the boundary

When you run into that error, there's usually a simple way forward.

**Both sides need the same values?** Move them to `shared/`. Here, the server can check a price and the client can display it:

```luau title="src/shared/Prices.luau"
local Prices: { [string]: number } = {
	sword = 100,
	potion = 25,
}

return Prices
```

**The client needs the server to do something, or needs its live data?** Import the server module through `@net/` or `@state/` instead of `@server/`:

```luau title="src/client/ShopMenu.luau"
local Prices = require("@shared/Prices")
local Shop = require("@net/server/Shop")
local ShopState = require("@state/server/Shop")
```

`@net/server/Shop` only gives the client the [remotes](/networking/remotes/) from `src/server/Shop.luau`, and `@state/server/Shop` only gives it the [synced state](/state/scopes/). The rest of the file stays on the server.

It works in the other direction too. The server can use `@net/client/` to send events to a client module.

## Games with multiple places

Many Roblox games are made of several places, like a lobby where players queue and an arena where they fight. With RoGrid, they can all live in one project and share code.

To start a new multi-place project, list your places when you create it:

```bash
rogrid init my-game --places lobby,arena,dungeon
```

This adds each place to `rogrid.toml`. You can add more later by adding a section and creating a matching folder in `places/`.

Your code can go in three spots, depending on who needs it:

| Folder | Included in |
| --- | --- |
| `src/` | Every place |
| `groups/<name>/` | Only the places that list the group |
| `places/<name>/` | Only that place |

Each of them can have its own `server/`, `client/`, `shared/`, and `preload/` folders.

### Sharing code with groups

Say the arena and dungeon both have combat, but the lobby doesn't. Putting combat in `src/` would add it to the lobby too. Instead, create a group and list it for the places that need it:

```toml title="rogrid.toml"
[project]
name = "my-game"

[places.lobby]

[places.arena]
groups = ["combat"]

[places.dungeon]
groups = ["combat"]
```

The group's code goes in a folder with the same name:

```text
my-game/
├── rogrid.toml
├── src/                    Every place
├── groups/
│   └── combat/
│       └── src/            Arena and dungeon
│           ├── server/
│           ├── client/
│           └── shared/
└── places/
    ├── lobby/
    │   └── src/            Lobby only
    ├── arena/
    │   └── src/            Arena only
    └── dungeon/
        └── src/            Dungeon only
```

As in a single-place project, the inner `src/` folders are optional. `places/lobby/server/` works just as well as `places/lobby/src/server/`.

### Importing from places and groups

To import from a place or group, start with its name, followed by the realm:

```luau title="places/arena/src/server/Match.luau"
local Items = require("@shared/Items")
local Weapons = require("@combat/server/Weapons")
local Spawns = require("@arena/server/Spawns")
```

`@server`, `@client`, and `@shared` always point to the main `src/` folder, even when you use them inside a place. That's why the arena's own module is `@arena/server/Spawns` and not `@server/Spawns`.

Places are kept separate, so code can only import from folders it's guaranteed to ship with:

| Code in | Can import from |
| --- | --- |
| `src/` | `src/` |
| `groups/combat/` | `src/` and `groups/combat/` |
| `places/arena/` | `src/`, `places/arena/`, and the groups the arena lists |

The realm rules from earlier still apply. Arena client code can import `@combat/shared/WeaponStats`, for example, but not `@combat/server/Weapons`.

Remotes and state follow the same naming. If `Weapons.luau` has a remote, arena clients import it from `@net/combat/server/Weapons`.

### Building and syncing places

RoGrid builds every place at once. Each one gets its own project file with just the code it needs. For example, the lobby gets nothing from the arena, the dungeon, or the combat group.

To work on the lobby and arena together, choose a [sync tool](/reference/configuration/#sync) and add the Roblox place ID to each place's section in `rogrid.toml`. Use your own IDs here.

```toml title="rogrid.toml"
[project]
name = "my-game"

[dev]
sync = "rojo"

[places.lobby]
place_ids = [1234567890]

[places.arena]
groups = ["combat"]
place_ids = [2345678901]

[places.dungeon]
groups = ["combat"]
```

Run `rogrid dev` and open each place in its own Studio window. Connect the Rojo plugin to the address shown for that place. With the default ports, the lobby uses `localhost:34872` and the arena uses `localhost:34874`. Studio Companion uses the port in between.

RoGrid skips any place without IDs when you sync all places or select several with `--place lobby,arena`. To try an unpublished dungeon in a local file, sync it on its own.

```bash
rogrid dev --place dungeon
```

RoGrid still builds every place. If the dungeon already has `place_ids`, those limits still apply.

### Startup order

A place can have more than one `main.luau`: one from `src/`, one from each group, and one of its own. They start in that order, with groups following the order you listed them. In the arena, that's:

1. `src/server/main.luau`
2. `groups/combat/src/server/main.luau`
3. `places/arena/src/server/main.luau`

Each file runs independently, so if one is waiting on something, the next one still starts. The client follows the same order.

Remember that `src/server/main.luau` runs in every place. If something should only happen in the lobby, start it from the lobby's own `main.luau`.

### Naming places and groups

Names can use letters, numbers, `-`, and `_`, but can't start with `_`. Because they become `@` imports, a place and a group can't share a name, and names RoGrid already uses, like `server`, `shared`, and `net`, aren't available.

## Next steps

- **[Imports and aliases](/concepts/imports/):** See every `@` import in one place, including packages.
- **[Typed remotes](/networking/remotes/):** Let the client and server talk to each other.
- **[State scopes](/state/scopes/):** Keep live data in sync with your players.
- **[Configuration](/reference/configuration/):** Look up all the settings for places and groups.
