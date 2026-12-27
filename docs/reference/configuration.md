---
title: Configuration
description: Every setting in rogrid.toml, for single-place and multi-place projects.
---

Every RoGrid project has a `rogrid.toml` file in its root folder. It holds your project's name and, for bigger games, the list of places you're building. Most projects only need two lines:

```toml title="rogrid.toml"
[project]
name = "my-game"
```

`rogrid init` creates this file for you. If `rogrid dev` is running while you edit it, your project rebuilds as soon as you save.

## All settings

| Key | Type | Default | What it does |
| --- | --- | --- | --- |
| [`project.name`](#name) | string | Required | Names your project |
| [`project.out`](#out) | string | `".rogrid"` | Chooses the folder RoGrid builds into |
| [`project.place_ids`](#place_ids) | list of numbers | `[]` | Limits syncing to certain Roblox places (single-place projects only) |
| [`places.<name>.groups`](#groups) | list of strings | `[]` | Adds shared groups of code to a place |
| [`places.<name>.place_ids`](#place_ids-per-place) | list of numbers | `[]` | Limits syncing to certain Roblox places, for one place in your project |

That's the whole file. Any other key is an error, so a typo never gets silently ignored.

## Single-place projects

Here is a single-place project using every setting available to it:

```toml title="rogrid.toml"
[project]
name = "my-game"
out = "build"
place_ids = [1234567890]
```

### `name`

The name of your project. It can be any text that isn't empty.

RoGrid uses it as the project name in the generated `default.project.json`, so it's what you'll see in Rojo or Argon when you connect. In a multi-place project, each place adds its own name to the end, like `my-game-lobby`.

### `out`

The folder RoGrid builds into, relative to `rogrid.toml`. You can leave this out unless you have a reason to change it.

```toml title="rogrid.toml"
[project]
name = "my-game"
out = "build"
```

With this setting, the file you pass to Rojo or Argon becomes `build/default.project.json`.

RoGrid manages everything inside this folder and removes files it no longer needs, so a few rules keep your own work safe:

- It must be a folder inside your project. Absolute paths, `..`, and `.` aren't allowed.
- It can't be, or be inside, a folder that holds your code or packages: `src`, `server`, `client`, `shared`, `preload`, `places`, `groups`, `Packages`, `ServerPackages`, `roblox_packages`, `roblox_server_packages`, or `.git`.
- If the folder already exists, it must be empty or created by RoGrid.

:::note[Changing the output folder later]
Add the new folder to your `.gitignore`, since `rogrid init` only adds `.rogrid/`. RoGrid leaves the old folder in place, so you can delete it yourself.
:::

### `place_ids`

The Roblox place IDs this project belongs to. Setting them helps you avoid syncing your code into the wrong game by accident.

```toml title="rogrid.toml"
[project]
name = "my-game"
place_ids = [1234567890, 9876543210]
```

RoGrid writes the list to `default.project.json` as `servePlaceIds`, the setting Rojo uses to decide which places can connect. [Studio Companion](/tooling/studio/) checks the same list. List more than one ID if you have separate places for testing and production.

IDs must be positive numbers without quotes, and each one can only appear once. To find yours, open the place in Studio and run `print(game.PlaceId)` in the command bar.

Once this is set, an unpublished Baseplate can't connect to Rojo, because its `PlaceId` is `0`.

If your project has any `[places.<name>]` sections, set `place_ids` [on each place](#place_ids-per-place) instead.

## Multi-place projects

Add a `[places.<name>]` section for each place in your game. As soon as you have one, RoGrid builds every place separately:

```toml title="rogrid.toml"
[project]
name = "my-game"

[places.lobby]
groups = ["ui"]
place_ids = [1234567890]

[places.arena]
groups = ["ui", "combat"]
place_ids = [2345678901]

[places.dungeon]
groups = ["ui", "combat"]
place_ids = [3456789012]
```

Each place gets a folder in `places/`, and each group gets a folder in `groups/`:

```text
my-game/
├── rogrid.toml
├── src/              Used by every place
│   ├── server/
│   ├── client/
│   └── shared/
├── groups/
│   ├── ui/           Used by lobby, arena, and dungeon
│   │   └── client/
│   └── combat/       Used by arena and dungeon
│       ├── server/
│       └── shared/
└── places/
    ├── lobby/        Used by one place each
    │   └── server/
    ├── arena/
    │   └── server/
    └── dungeon/
        └── server/
```

Every place also gets its own project file, so you choose which one to sync:

```bash
rojo serve .rogrid/places/lobby/default.project.json
```

:::tip
Starting from scratch? `rogrid init my-game --places lobby,arena` sets up the config and folders for you.
:::

### Place names

The `<name>` in `[places.<name>]` does three jobs. For `[places.lobby]`:

- Its code lives in `places/lobby/`.
- You import its modules with `@lobby/`, like `@lobby/server/Queue`.
- It builds to `.rogrid/places/lobby/`.

A section can be empty, so `[places.lobby]` on its own line is enough to add a place. The folder has to exist, though. A folder in `places/` that isn't listed in `rogrid.toml` is left out of the build.

Place and group names follow the same rules:

- Use only letters, numbers, `-`, and `_`, and don't start with `_`.
- Don't reuse a name, even with different capitalization. A place and a group can't share a name either.
- These names are reserved: `server`, `client`, `shared`, `preload`, `src`, `places`, `groups`, `rogrid`, `net`, `state`, `pkg`, `server-pkg`, `self`, and `core`.

### `groups`

Groups hold code that some of your places need, but not all of them. List the ones a place uses:

```toml title="rogrid.toml"
[places.arena]
groups = ["ui", "combat"]
```

The arena can now import from `@ui/` and `@combat/`, like `@combat/shared/Damage`. There's no separate section for groups. Create the folder in `groups/`, add its name to a place, and it's ready to use.

The order matters if your groups have their own `main.luau`. When the arena starts, RoGrid starts each `main.luau` in this order:

1. Your root code (`src/`)
2. Each group, in the order you listed them (`ui`, then `combat`)
3. The place itself (`places/arena/`)

### `place_ids` per place

This works like [`project.place_ids`](#place_ids), but for one place in your project:

```toml title="rogrid.toml"
[places.lobby]
place_ids = [1234567890]

[places.arena]
place_ids = [2345678901, 3456789012]
```

An ID can only belong to one place. With these set, Studio Companion can also tell which of your places you have open, and won't connect if the synced code belongs to a different one.

## What you don't need to configure

RoGrid works out the rest from your files:

| Looking for | How it works |
| --- | --- |
| Source folder | Put `server/`, `client/`, and `shared/` inside `src/` or directly in the root. RoGrid finds either one. Places and groups can each pick their own layout too. |
| Startup scripts | `main.luau` in `server/`, `client/`, or `preload/` runs automatically. See [Project structure](/concepts/project-structure/). |
| Packages | Wally and Pesde folders are picked up once you install them. See [Imports and aliases](/concepts/imports/). |
| Remotes and state | You declare these in your Luau code with [`Net.remote`](/networking/remotes/) and [`State`](/state/scopes/). |
| Editor aliases | RoGrid keeps `.luaurc` up to date for you. See [Editor setup](/tooling/editor/). |

## When something's wrong

RoGrid checks `rogrid.toml` before it looks at your code. If there's a problem, it points at the line or names the setting to change:

```text
error: failed to parse `/home/you/my-game/rogrid.toml`: TOML parse error at line 3, column 1
  |
3 | src_dir = "src"
  | ^^^^^^^
unknown field `src_dir`, expected one of `name`, `out`, `place_ids`
```

You'll find fixes for the common ones in [Diagnostics](/reference/diagnostics/#problems-in-rogridtoml).

## Next steps

- **[Realms and places](/concepts/realms/):** See how code is shared between places and groups.
- **[Project structure](/concepts/project-structure/):** Learn where files go and what runs at startup.
- **[CLI commands](/tooling/cli/):** Build, check, and watch your project.
