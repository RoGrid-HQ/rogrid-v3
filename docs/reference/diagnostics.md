---
title: Diagnostics
description: What RoGrid's build errors mean, why they happen, and how to fix them.
---

When something in your project won't work in Roblox, RoGrid tells you before you press Play. This page lists every error code, why it happens, and how to fix it. Got an error in front of you? Search this page for its code.

## Reading an error

Say a client script tries to require a server module:

```text
error[import/cross-realm]: `client` module cannot import `server` module `src/server/Shop.luau`
  --> src/client/main.luau:1:22

✗ failed with 1 error
```

Each error has three parts:

- **The code**, `import/cross-realm`. The first half is the topic, the second half is the problem.
- **The message**, which says what went wrong and often how to fix it.
- **The location**, written as `file:line:column`. Errors about a whole file or folder may skip the line number, or the location entirely.

You'll see the same errors from every command, with small differences in what happens next:

- `rogrid dev` keeps running. Fix the problem, save, and it tries again. The exception is [`.luaurc`](#layoutinvalid-luaurc), which it doesn't watch.
- `rogrid check` and `rogrid build` stop with a failing exit code, so CI catches mistakes too.

RoGrid never writes a broken build. While there are errors, Studio keeps the last version that worked.

:::tip[Got a long list?]
Start at the top and rebuild often. One mistake can cause several errors: a broken remote in `Shop.luau` also makes `@net/server/Shop` show up as not found. Some file checks only run once everything else passes, so a new error after a fix is normal.
:::

Every error code stops the build. Lines that start with `warn:` don't, and they're usually about tools around your project, like Studio Companion.

RoGrid also doesn't look for ordinary type mistakes, like passing a string to a function that wants a number. Your editor does that. See [Editor setup](/tooling/editor/).

## Common mistakes

| What you're trying to do | Error |
| --- | --- |
| Require server code from the client | [`import/cross-realm`](#importcross-realm) |
| Import a module that RoGrid can't find | [`import/not-found`](#importnot-found) |
| Keep using `.server.luau` or `.client.luau` files | [`layout/forbidden-script-suffix`](#layoutforbidden-script-suffix) |
| Send `any`, a function, or another type that can't be sent | [`net/unsupported-type`](#netunsupported-type) |
| Create a remote inside a function, or forget to return it | [`net/unexported-remote`](#netunexported-remote) |
| Create state inside a function | [`state/non-top-level`](#statenon-top-level) |
| Start state with `nil` or an empty table | [`state/unsupported-type`](#stateunsupported-type) |

## Syntax and config

### `syntax/parse-error`

Luau can't read the file, usually because of a missing `end`, bracket, or value. The line in the error is where Luau got stuck, so the real mistake is often just above it.

```luau
-- Won't build: the value is missing, but Luau reports the next line
local price =
return { price = price }
```

```luau
-- Works
local price = 100
return { price = price }
```

### `layout/invalid-luaurc`

RoGrid can't read the `.luaurc` file in your project root. It has to be plain JSON, so remove any comments and trailing commas. If you haven't customized it, you can delete the file and RoGrid will create a new one.

`rogrid dev` ignores files that start with a dot, so it won't notice your fix right away. Save any `.luau` file, restart `rogrid dev`, or run `rogrid build`.

### Problems in `rogrid.toml`

Config problems start with a plain `error:` and have no code:

| Message | How to fix it |
| --- | --- |
| ``no `rogrid.toml` found`` | Run the command from the folder that contains `rogrid.toml`. |
| ``unknown field `...` `` | Check the spelling. The message lists the keys that work there. |
| ``missing field `name` `` | Add `name = "my-game"` under `[project]`. |
| ``cannot overlap reserved source, package, or `.git` directory`` | Pick a different `out` folder, like `build`. |
| ``refusing to write to `...` `` | Your `out` folder already has other files in it. Empty it or pick a new one. |
| ``place name `...` is reserved`` | Rename the place or group. RoGrid already uses that name. |
| `collides with place` or `collides case-insensitively` | Give every place and group its own name. Changing only the capitalization isn't enough. |
| `cannot be set in multi-place projects` | Move `place_ids` from `[project]` to each `[places.<name>]` section. |
| ``is listed in multiple `[places.*]` entries`` | Keep each Roblox place ID in one place only. |

[Configuration](/reference/configuration/) covers every key and its rules.

## Structure and entrypoints

An entrypoint is a `main.luau` that RoGrid runs for you at startup. These errors are about where files live and what those startup files can do. [Project structure](/concepts/project-structure/) has the full picture.

### `layout/forbidden-script-suffix`

The file ends in `.server.luau`, `.client.luau`, or `.plugin.luau`. RoGrid uses the folder to decide where code runs, so these endings aren't needed.

Rename the file to plain `.luau`, then require it from `main.luau`:

```text
src/server/Shop.server.luau   ->   src/server/Shop.luau
src/server/init.server.luau   ->   src/server/main.luau
```

### `layout/unsupported-lua-extension`

The file ends in `.lua`. Rename it to `.luau`.

### `layout/entrypoint-case`

The file is called something like `Main.luau`. Startup files must be lowercase, so rename it to `main.luau`. If it isn't meant to run at startup, give it a different name.

### `layout/shared-entrypoint`

There's a `main.luau` in `shared/`. Shared code doesn't start on its own. Move startup code to `server/main.luau` or `client/main.luau`, or rename the file if it's a regular module.

### `layout/root-init-forbidden`

There's an `init.luau` directly inside `server/`, `client/`, `shared/`, or `preload/`. Use `main.luau` for startup code. For a regular module, move it into its own folder, like `shared/Items/init.luau`.

### `layout/module-folder-collision`

A module and a folder next to it have the same name, which Roblox can't represent. Move the module into the folder and call it `init.luau`:

```text
Won't build              Works

server/                  server/
├── Shop.luau            └── Shop/
└── Shop/                    ├── init.luau
    └── Stock.luau           └── Stock.luau
```

You can still import it as `@server/Shop`.

### `layout/ambiguous-src`

You have a `src/` folder and also `server/`, `client/`, `shared/`, or `preload/` right next to it. Pick one layout and move everything there. In multi-place projects, each place and group can make its own choice.

### `layout/missing-place`

`rogrid.toml` lists a place that has no folder. For `[places.lobby]`, create `places/lobby/`, or remove the section if you don't need it.

### `layout/missing-group`

A place uses a group that has no folder. For `groups = ["combat"]`, create `groups/combat/`, or take the name off the list.

### `layout/output-collision`

One of your files has the same name as a file RoGrid creates, such as `_Boot`, `_Runtime`, `_Net`, or `_State`. Rename yours. If you avoid starting names with an underscore, you won't run into this.

### `entrypoint/return-value`

A `main.luau` returns a value. Nothing can require a startup file, so there's nobody to receive it. An empty `return` is still fine if you want to stop early:

```luau title="src/server/main.luau"
-- Won't build
return { ready = true }
```

```luau title="src/server/main.luau"
-- Works: stop early without a value
if game.PlaceId == 0 then
	return
end

print("Running in a published place")
```

If other files need the value, move it into a regular module.

### `entrypoint/export-forbidden`

A `main.luau` uses `export`, like `export type Item = ...`. Move it into a regular module, such as `shared/Types.luau`, and import it from there.

## Imports and realms

A realm is the side your code runs on: `server`, `client`, `shared`, or `preload`. [Imports and aliases](/concepts/imports/) explains the import paths used here.

### `import/cross-realm`

The code you're importing isn't available on this side. Most often, it's a client script requiring a server module. Import the module's remotes or synced state instead:

```luau title="src/client/main.luau"
-- Won't build: the client can't see server code
local Shop = require("@server/Shop")
```

```luau title="src/client/main.luau"
-- Works: import its remotes and state
local Shop = require("@net/server/Shop")
local ShopState = require("@state/server/Shop")
```

If both sides need the same code, like a list of prices, move it to `shared/`.

Here's what each side can import:

| Code in | Can import |
| --- | --- |
| `server/` | `@server/`, `@shared/`, `@net/client/`, `@rogrid/net`, `@rogrid/state`, `@pkg/`, `@server-pkg/` |
| `client/` | `@client/`, `@shared/`, `@net/server/`, `@state/server/`, `@rogrid/net`, `@rogrid/state`, `@pkg/` |
| `shared/` | `@shared/`, `@rogrid/net`, `@pkg/` |
| `preload/` | `@preload/` |

Notice that `@net/server/` is only for the client. If one server module needs another, require it directly with `@server/Shop`. Shared code can import `@rogrid/net`, but remotes themselves can only be created in `server/` and `client/`.

### `import/not-found`

Nothing exists at that path. Check these first:

- **Spelling and capitalization.** `@server/shop` won't find `Shop.luau`.
- **The start of the path.** Use an `@` path, or `./` and `../`. A bare `require("Shop")` won't work.
- **Missing packages.** For `@pkg/` and `@server-pkg/`, run `wally install` or `pesde install`.

If the path starts with `@net/` or `@state/`, the module also needs at least one working remote or piece of state. Look for another error in that file and fix it first.

`@self/` only works in a file named `init.luau`. Everywhere else, use `./`.

### `import/unknown-alias`

RoGrid doesn't recognize the name after `@`. It's usually a typo, like `@srever/Shop`. In multi-place projects, it can also be a place or group that isn't in `rogrid.toml`. A folder in `groups/` only counts once a place lists it.

Aliases you add to `.luaurc` yourself won't work, because RoGrid manages that list. Use the built-in ones instead.

### `import/cross-place`

The module belongs to a place or group this code can't use:

| Code in | Can import from |
| --- | --- |
| Your root folder | The root folder only |
| A group | The root folder and that same group |
| A place | The root folder, its own `groups`, and that same place |

To share code between a few places, move it into a group and list that group for each place. If every place needs it, move it to your root folder.

```toml title="rogrid.toml"
[places.lobby]
groups = ["combat"]

[places.arena]
groups = ["combat"]
```

### `import/duplicate-module`

Two files share one import path, like `Shop.luau` and `Shop/init.luau`. Keep one and delete or rename the other.

### `import/entrypoint`

You're requiring a `main.luau`. Those run on their own and can't be imported. Move the code you want to share into a regular module, then require that from both files.

## Packages

### `packages/conflicting-dirs`

Your project has packages from both Wally and Pesde, such as `Packages/` next to `roblox_packages/`. Delete the folder from the one you don't use.

### `packages/mount-mismatch`

Your `wally.toml` or `pesde.toml` says packages live somewhere other than where RoGrid puts them, so packages couldn't find each other in game. Update the paths in the `[place]` section, or remove them, then install your packages again.

```toml title="wally.toml"
[place]
shared-packages = "game.ReplicatedStorage.Packages"
server-packages = "game.ServerScriptService.Packages"
```

```toml title="pesde.toml"
[place]
shared = "game.ReplicatedStorage.Packages"
server = "game.ServerScriptService.Packages"
```

You'll also get this code if either file isn't valid TOML.

## Networking

These errors come from [`Net.remote`](/networking/remotes/). The short examples leave out the `require` line for `@rogrid/net`.

### `net/unexported-remote`

RoGrid can't find the remote in the table your module returns. Create remotes at the top level of the file, not inside a function or an `if`, and include them in that table:

```luau title="src/server/Shop.luau"
-- Won't build: created inside a function
local function setup()
	return Net.remote(function(player: Player) end)
end

return { buy = setup() }
```

```luau title="src/server/Shop.luau"
-- Works: created at the top level and returned
local buy = Net.remote(function(player: Player) end)

return { buy = buy }
```

You'll also see this if you replace a remote later on, for example inside an `if`. To turn a feature off, check for it inside the remote's function instead.

### `net/invalid-remote`

`Net.remote` needs the function written right inside the call, so RoGrid can read its types. If you're passing options, write that table inside the call too.

```luau title="src/server/Shop.luau"
local function buyItem(player: Player, item: string)
	print(player.Name, "bought", item)
end

-- Won't build: the function is written somewhere else
local buy = Net.remote(buyItem)

return { buy = buy }
```

```luau title="src/server/Shop.luau"
local function buyItem(player: Player, item: string)
	print(player.Name, "bought", item)
end

-- Works: call it from inside
local buy = Net.remote(function(player: Player, item: string)
	buyItem(player, item)
end)

return { buy = buy }
```

### `net/missing-player-param`

The first parameter of a server remote is always the player who called it. Add `player: Player` to the front, including the type:

```luau title="src/server/Shop.luau"
-- Won't build
local buy = Net.remote(function(item: string) end)

return { buy = buy }
```

```luau title="src/server/Shop.luau"
-- Works
local buy = Net.remote(function(player: Player, item: string) end)

return { buy = buy }
```

### `net/missing-type`

A parameter has no type, so RoGrid can't check what gets sent. Add one, like `item: string`.

### `net/unsupported-type`

A parameter or return type can't be sent between the client and server. The word "boundary" in these messages means exactly that: the line between the two sides.

```luau title="src/server/Shop.luau"
-- Won't build: `any` could be anything
local buy = Net.remote(function(player: Player, order: any) end)

return { buy = buy }
```

```luau title="src/server/Shop.luau"
-- Works: describe what you're sending
type Order = { item: string, amount: number }

local buy = Net.remote(function(player: Player, order: Order) end)

return { buy = buy }
```

The end of the message tells you which fix you need:

| Message says | How to fix it |
| --- | --- |
| `unsupported or unknown boundary type` | Check for a typo. If the type is `any`, `unknown`, or something like `DateTime` or `TweenInfo`, send plain values instead. |
| `unsupported type annotation` | Functions, `typeof(...)`, and types like `Array<string>` can't be used. For a list, write `{ string }`. |
| `map key type ... cannot be sent` | Use text keys, like `{ [string]: number }`. For players, use `tostring(player.UserId)`. |
| `is not exported` | Add `export` in front of the type in the other file. |
| `tables mixing named fields and an indexer` | Move the `[string]: ...` part into its own field. |
| ``cannot use variadic `...` parameters`` | Replace `...` with a list, like `items: { string }`. |
| `generic type alias` | Write a version of the type without `<T>`. |
| `cyclic type alias` | The type contains itself. Send a flat list instead. |

See [Runtime validation](/networking/validation/) for all the types you can send.

### `net/invalid-option`

Something in the options table is wrong. A remote accepts three options:

| Option | Value |
| --- | --- |
| `unreliable` | `true` or `false` |
| `await` | `true` or `false` |
| `check` | A check function, or a table of them |

Write `true` or `false` directly. A variable won't work for those two.

### `net/unreliable-request`

An unreliable remote returns a value or uses `await = true`. Unreliable messages can get lost, so there may never be an answer to wait for. Remove `unreliable = true`, or make the remote one-way. Only real return values count here, so `: nil` and `: ()` are still one-way without `await = true`.

### `net/client-request-forbidden`

A remote in a client module returns a value (anything other than `: nil` or `: ()`) or uses `await = true`. The server can't wait on a client, since a slow or cheating player could leave it hanging. Make the remote one-way. If you need something back, have the client send it by calling a server remote.

### `net/client-check-forbidden`

A remote in a client module uses `check`. [Checks](/networking/checks/) protect your server from bad requests, so they only work on server remotes. Remove the option.

### `net/invalid-realm`

There's a remote in `shared/`. Move it to `server/` if clients call it, or to `client/` if the server calls it.

### `net/entrypoint-forbidden`

There's a remote in `main.luau`. Move it into a regular module, like `src/server/Shop.luau`. You don't need to require that module from `main.luau`. RoGrid loads it for you.

### `net/duplicate-endpoint`

Two remotes in one module have the same name, so one would replace the other. Rename one of them.

## State

These errors come from [`@rogrid/state`](/state/scopes/). The short examples leave out the `require` line here too.

### `state/non-top-level`

State has to be created at the top level of the file, not inside a function or an `if`, so it exists as soon as the server starts:

```luau title="src/server/Round.luau"
-- Won't build: created inside a function
local function newRound()
	return State.global({ timeLeft = 60 })
end

return { round = newRound() }
```

```luau title="src/server/Round.luau"
-- Works: create it once, then update it
local round = State.global({ timeLeft = 60 })

local function newRound()
	round.timeLeft = 60
end

return { round = round, newRound = newRound }
```

### `state/unexported-state`

State was created but isn't in the table your module returns, so clients can't reach it. Add it, like `return { wallet = wallet }`. You'll also see this if you replace the state later on, for example inside an `if`. Update its values instead.

### `state/unsupported-type`

RoGrid can't tell what your state will hold, or it holds something that can't be synced. The usual cause is `nil` or an empty table, since neither says what will go there later. Write the type after the value, using `::` to separate them:

```luau title="src/server/Round.luau"
-- Won't build: what kind of winner? A list of what?
local round = State.global({ winner = nil, maps = {} })

return { round = round }
```

```luau title="src/server/Round.luau"
-- Works: say what goes there
local round = State.global({
	winner = nil :: Player?,
	maps = {} :: { string },
})

return { round = round }
```

Other messages you might see:

| Message says | How to fix it |
| --- | --- |
| `cannot infer static type` | The value comes from a function or variable. Add its type, like `os.clock() :: number`. |
| `must start with a table` or `must be a table` | Global state is always a table. Use `State.global({ timeLeft = 60 })`, not `State.global(60)`. |
| `needs a dictionary type assertion` | Tell `State.dict` what it holds, like `{} :: { [string]: Score }`. |
| `contains non-named entries` | Add a type after the list, like `{ "Castle", "Desert" } :: { string }`. |
| ``cannot contain `buffer` `` | Use a string, or send the buffer through a remote. |
| `map key type ... cannot be sent` | Use text keys inside your state, like `{ [string]: number }`. |

### `state/invalid-key-type`

`State.dict` keys can be a `string`, a `number`, or a `Team`. If you wanted one entry per player, use `State.player`, which does that for you:

```luau title="src/server/Stats.luau"
-- Won't build: players can't be keys
local stats = State.dict({} :: { [Player]: { kills: number } })

return { stats = stats }
```

```luau title="src/server/Stats.luau"
-- Works: every player gets their own copy
local stats = State.player({ kills = 0 })

return { stats = stats }
```

### `state/invalid-call`

The call has too many or too few arguments. `State.global`, `State.player`, and `State.dict` take a starting value and an optional options table.

### `state/invalid-live`

Assign `State.live` directly to a Roblox instance property. A state table can't be the target. Put the whole expression inside the call, including any text you want around a value.

```luau
coinsLabel.Text = State.live(`Coins: {ShopState.wallet.coins}`)
```

You can also write `coinsLabel["Text"]`. A variable property name, a local declaration, or a call nested inside another expression won't work.

If you need a value from `...`, save it in a local before calling `State.live`.

### `state/invalid-signal`

Pass one expression to `State.on` or one table to `State.added` or `State.removed`. Attach your callback to the result, as in `State.on(round.status):Connect(announce)`.

Save values from `...` in locals before using them in a signal expression. In an inline `State.added` callback, the second parameter follows the entry. Assign to a new local if you want to change the value for your own calculations.

### `state/invalid-visibility`

Use `State.show(vault, player)` for a global and `State.show(trades, id, player)` for a dictionary. `State.hide` takes the same arguments. For `State.viewers`, leave off the player. Player state uses the `public` option on its declaration.

### `state/reassigned-store`

Keep the table you created. Change a field with `round.status = "Playing"` or replace an entry with `plots[id] = newPlot`. To empty a dictionary, use `table.clear(plots)`.

### `state/invalid-option`

The only option is `public`, and it must be written as `true` or `false`, like `State.player({ coins = 0 }, { public = true })`.

### `state/invalid-realm`

Create state and manage its visibility in `server/`. You can [react to changes](/state/watchers/) with `State.live`, `State.on`, `State.added`, and `State.removed` on either side.

### `state/entrypoint-forbidden`

State was created in `main.luau`. Move it into a regular module, like `src/server/Round.luau`.

### `state/duplicate-name`

Two pieces of state in one module have the same name, or you returned the same state under two names. Give each one a single, unique name:

```luau title="src/server/Round.luau"
local round = State.global({ timeLeft = 60 })

-- Won't build: one piece of state, two names
return { round = round, match = round }
```

```luau title="src/server/Round.luau"
local round = State.global({ timeLeft = 60 })

-- Works
return { round = round }
```

## Still stuck?

If an error doesn't make sense or a fix here doesn't work, [open an issue on GitHub](https://github.com/RoGrid-HQ/rogrid-v3/issues) with the full message and the code it points to.
