---
title: Your first project
description: Create a RoGrid project, sync it into Roblox Studio, and build a working sprint feature.
---

In this guide you'll create a RoGrid project, sync it into Roblox Studio, and add a sprint key that works across the client and server. It takes two short files.

Before you start, make sure you have:

- The `rogrid` CLI. See [Installation](/getting-started/installation/) if you haven't set it up yet.
- Roblox Studio.
- [Rojo](https://rojo.space/docs/v7/getting-started/installation/), including its Studio plugin. If you prefer [Argon](https://argon.wiki/), that works too.

## Create the project

Run `rogrid init` with a folder name:

```bash
rogrid init my-game
cd my-game
```

RoGrid asks a few quick questions. Press Enter at each one to accept the default, which is what this guide uses:

| Prompt | Default |
| --- | --- |
| Project name | `my-game` (your folder name) |
| Project layout | Single-place |
| Source folder layout | `src/` |
| Studio sync tool | Rojo, or Argon if only Argon is installed |
| Initialize a git repository? | Yes |

If the folder is already inside a git repository, RoGrid skips the last question.

:::tip
To skip the prompts and use Rojo, run `rogrid init my-game -y --sync rojo`. With `-y` alone, you manage syncing yourself.
:::

Your new project looks like this:

```text
my-game/
├── rogrid.toml
└── src/
    ├── server/
    │   └── main.luau
    ├── client/
    │   └── main.luau
    └── shared/
```

Code in `server/` runs on the server, code in `client/` runs on each player's device, and `shared/` is for modules both sides can use. The two `main.luau` files run automatically when the game starts.

You'll also see a `.rogrid/` folder. That's the output RoGrid builds for Roblox, so you never need to edit it, and it's already in your `.gitignore`.

The `.luaurc` file next to it tells your editor how to follow RoGrid's imports. RoGrid keeps it up to date, so just commit it with your code.

If you use VS Code or Cursor, just install the **Luau Language Server** extension by JohnnyMorganz. `rogrid init` creates `.vscode/settings.json` for you. If you already had that file or use Neovim, see [Editor setup](/tooling/editor/).

## Start the dev watcher

From inside your project, run:

```bash
rogrid dev
```

```text
rogrid v0.4.0

  build       2 modules in 1ms
  companion   127.0.0.1:34873
  sync        rojo (localhost:34872)
  watching    for changes...
```

Leave this running while you work. Every time you save, RoGrid rebuilds your project and points out any mistakes with the file and line number.

## Sync into Studio

`rogrid dev` starts the tool you picked after the first successful build. Look for the `sync` address in your terminal, then open Roblox Studio.

1. Open a new Baseplate.
2. Open Rojo or Argon from the **Plugins** tab.
3. Check that the port matches the `sync` address. Click **Connect** and accept the changes if prompted.

You'll find a `RoGrid` folder inside `ServerScriptService`, `StarterPlayerScripts`, and `ReplicatedStorage`. From here on, saving a file updates Studio automatically.

:::note[Chose None?]
With `sync = "none"`, start `rojo serve .rogrid/default.project.json` or `argon serve .rogrid/default.project.json` in a second terminal. You can also run `rogrid dev --sync rojo` to try automatic syncing for one session.
:::

## Add a sprint key

Time to build something you can play. Holding Left Shift will make your character run, with the server in charge of the actual speed.

Create `src/server/Sprint.luau`:

```luau title="src/server/Sprint.luau"
local Net = require("@rogrid/net")

local setSprinting = Net.remote(function(player: Player, sprinting: boolean)
	local character = player.Character
	local humanoid = character and character:FindFirstChildOfClass("Humanoid")
	if humanoid then
		humanoid.WalkSpeed = if sprinting then 32 else 16
	end
end)

return { setSprinting = setSprinting }
```

`Net.remote` turns a server function into something the client can call. The first parameter is always the player who called it, and Roblox fills that in for you.

Now replace the contents of `src/client/main.luau` with:

```luau title="src/client/main.luau"
local UserInputService = game:GetService("UserInputService")
local Sprint = require("@net/server/Sprint")

UserInputService.InputBegan:Connect(function(input, gameProcessed)
	if input.KeyCode == Enum.KeyCode.LeftShift and not gameProcessed then
		Sprint.setSprinting(true)
	end
end)

UserInputService.InputEnded:Connect(function(input)
	if input.KeyCode == Enum.KeyCode.LeftShift then
		Sprint.setSprinting(false)
	end
end)
```

The `@net/server/Sprint` import gives the client access to the remotes in `src/server/Sprint.luau`. You call `Sprint.setSprinting(true)` like any other function, with autocomplete, and there's no `RemoteEvent` to create or find.

## Press Play

Save both files, check that `rogrid dev` shows a successful build, and press **Play** in Studio. Hold Left Shift and your character speeds up. Let go and it returns to a walk.

:::note[Nothing happens when you hold Shift?]
Shift Lock may be using the key. Turn off **Shift Lock Switch** in the in-game settings menu and try again.
:::

## Make it faster

Now try changing something. Press **Stop** in Studio, then open `src/server/Sprint.luau` and change `32` to `48`:

```luau title="src/server/Sprint.luau" ins="48"
humanoid.WalkSpeed = if sprinting then 48 else 16
```

Save the file, and `rogrid dev` rebuilds right away:

```text
✓ built 3 modules (1 written, 13 unchanged) in 0ms
```

Press **Play** again and hold Left Shift. You're now running at three times walking speed.

That's the whole loop: edit, save, play. There's nothing to restart and nothing to copy into Studio.

## Add the Studio Companion (optional)

RoGrid has a small Studio plugin that shows whether Studio is connected to `rogrid dev`, along with your live build status. If you didn't add it during installation, run:

```bash
rogrid plugin install
```

Restart Studio if it was already open, then click **RoGrid** in the **Plugins** tab. It connects on its own while `rogrid dev` is running. Your game doesn't depend on it, and you still use Rojo or Argon to sync your code. Read more in [Studio Companion](/tooling/studio/).

## Check and build

Two more commands are useful once your project grows:

```bash
rogrid check
rogrid build
```

`rogrid check` looks for mistakes without writing any files, which makes it a good fit for CI. `rogrid build` creates the release version of your game in `.rogrid/`. Run it before you publish. You'll find every command and option in [CLI commands](/tooling/cli/).

:::caution[Stop `rogrid dev` first]
Both commands write to `.rogrid/`, so press Ctrl+C in the `rogrid dev` terminal before you run `rogrid build`. Otherwise, your next save replaces the release version.
:::

## Next steps

- **[Project structure](/concepts/project-structure/):** Learn where files go and how `main.luau` works.
- **[Typed remotes](/networking/remotes/):** Return values, send events to clients, and choose who receives them.
- **[State scopes](/state/scopes/):** Keep data like coins and round timers in sync with every player.
- **[Editor setup](/tooling/editor/):** Get autocomplete for your remotes and imports.
