---
title: Imports and aliases
description: Import modules with short @ paths, use Wally and Pesde packages, and get autocomplete for all of it.
---

In RoGrid, you import a module by where its file lives in your project. There's no `script.Parent.Parent` to count and no `WaitForChild` to remember:

```luau title="src/server/Shop.luau"
local Prices = require("@shared/Prices")
```

`@shared` is an alias for `src/shared/`, so this loads `src/shared/Prices.luau`. It works the same from any file, and it keeps working if you move the file that contains the import.

## Available aliases

These are ready to use in every project:

| Alias | What you get | Use it in |
| --- | --- | --- |
| `@server/*` | Modules in `src/server/` | Server |
| `@client/*` | Modules in `src/client/` | Client |
| `@shared/*` | Modules in `src/shared/` | Server, client, shared |
| `@preload/*` | Modules in `src/preload/` | Preload |
| `@net/server/*` | Remotes from a server module | Client |
| `@net/client/*` | Remotes from a client module | Server |
| `@state/server/*` | Synced state from a server module | Client |
| `@rogrid/net` | The tools for creating remotes | Server, client, shared |
| `@rogrid/state` | Create state on the server and react to changes on either side | Server, client |

Shared modules can import `@rogrid/net`, but you can only create remotes in `server/` and `client/`.

If you use an alias somewhere it isn't allowed, RoGrid shows an error with the file and line. [Realms and places](/concepts/realms/#what-can-import-what) explains the reasons behind these rules.

A few details are good to know:

- Leave off the `.luau` extension.
- Capital letters matter. `@server/shop` won't find `Shop.luau`.
- To import a folder with an `init.luau`, use the folder's name. `src/server/Round/init.luau` is `@server/Round`.
- You can't import `main.luau`. Move any code you want to reuse into a regular module.
- Always write the path as a plain string. RoGrid doesn't check imports like `require(script.Parent.Shop)`.

## Relative imports

For files that sit close together, use a relative path. `./` starts in the current folder, and `../` goes up one level:

```luau title="src/server/Weapons/Sword.luau"
local Damage = require("./Damage")
local Leaderstats = require("../Leaderstats")
```

Here, `./Damage` is `src/server/Weapons/Damage.luau`, and `../Leaderstats` is `src/server/Leaderstats.luau`.

Relative paths are great inside a feature folder, because you can move the whole folder without changing them. For everything else, an alias is easier to read.

### Inside `init.luau`

An `init.luau` file stands in for its whole folder, so `./` starts next to the folder instead of inside it. To import a file from inside the folder, use `@self/`:

```luau title="src/server/Round/init.luau"
-- src/server/Round/Map.luau
local Map = require("@self/Map")

-- src/server/Leaderstats.luau
local Leaderstats = require("./Leaderstats")
```

`@self` only works in `init.luau` files.

## Importing remotes and state

The client can't import a server module directly, but it can import the parts you've chosen to share. Use the same path you'd use for the file, with `@net/` or `@state/` in front:

```luau title="src/client/ShopMenu.luau"
local Shop = require("@net/server/Shop")
local ShopState = require("@state/server/Shop")
```

Both lines refer to `src/server/Shop.luau`. The first gives you its [remotes](/networking/remotes/), and the second gives you its [synced state](/state/scopes/). Your client starts with the first values already in place. Read them directly or use [`State.live`](/state/watchers/) to keep a label up to date.

To create remotes or state in the first place, use the modules that come with RoGrid. You don't have to install anything:

```luau title="src/server/Shop.luau"
local Net = require("@rogrid/net")
local State = require("@rogrid/state")
```

Server code that wants to use another server module should import it normally, with `@server/Shop`.

## Places and groups

In a [multi-place game](/concepts/realms/#games-with-multiple-places), every place and group gets an alias with its own name. Add the realm after it:

| Import | File |
| --- | --- |
| `@arena/server/Spawns` | `places/arena/src/server/Spawns.luau` |
| `@combat/shared/WeaponStats` | `groups/combat/src/shared/WeaponStats.luau` |
| `@net/arena/server/Match` | Remotes from `places/arena/src/server/Match.luau` |
| `@state/combat/server/Weapons` | State from `groups/combat/src/server/Weapons.luau` |

`@server`, `@client`, and `@shared` still point to the main `src/` folder, no matter which place you use them in.

## Wally and Pesde packages

RoGrid works with packages from [Wally](https://wally.run/) and [Pesde](https://pesde.dev/). Install them as usual, then import them with `@pkg/` or `@server-pkg/`:

| Alias | Wally folder | Pesde folder | Use it in |
| --- | --- | --- | --- |
| `@pkg/*` | `Packages/` | `roblox_packages/` | Server, client, shared |
| `@server-pkg/*` | `ServerPackages/` | `roblox_server_packages/` | Server |

For example, add a shared package and a server package to `wally.toml`:

```toml title="wally.toml"
[dependencies]
Signal = "sleitnick/signal@2.0.3"

[server-dependencies]
ProfileStore = "lm-loleris/profilestore@1.0.3"
```

Then run `wally install` and import them by the names on the left:

```luau title="src/server/PlayerData.luau"
local ProfileStore = require("@server-pkg/ProfileStore")
local Signal = require("@pkg/Signal")
```

There's no project file to edit. Once your code imports a package, RoGrid makes sure your packages are synced into Studio with the rest of your game.

If RoGrid can't find a package, check that you've run the install command and that the name matches exactly. Stick to one package manager per project too, since RoGrid shows an error if it finds both shared package folders or both server package folders.

:::note[Using a `[place]` section?]
Wally needs one when a server package depends on a shared package. Use these paths so they match where RoGrid puts your packages:

```toml title="wally.toml"
[place]
shared-packages = "game.ReplicatedStorage.Packages"
server-packages = "game.ServerScriptService.Packages"
```

Pesde uses shorter names for the same paths:

```toml title="pesde.toml"
[place]
shared = "game.ReplicatedStorage.Packages"
server = "game.ServerScriptService.Packages"
```

Any other path causes a `packages/mount-mismatch` error.
:::

After a build, you get autocomplete and exported types for both Wally and Pesde packages. For example, you can use `Signal.Signal<number>` to describe a signal that sends a number. You don't need to run `wally-package-types` or `rojo sourcemap`. See [Editor setup](/tooling/editor/) if you're adding packages to an existing project.

## Autocomplete and `.luaurc`

Your editor knows about these aliases because of a file called `.luaurc` at the top of your project. RoGrid creates it for you, updates it on every build, and includes your places, groups, and packages.

You can change other settings in this file, but RoGrid manages the `aliases` section. Any aliases you add yourself are removed on the next build. See [Your .luaurc file](/tooling/editor/#your-luaurc-file) for a full example.

:::tip[Autocomplete not showing up?]
Types for `@net`, `@state`, `@rogrid`, `@pkg`, and `@server-pkg` come from the `.rogrid/` folder, which isn't in git. Run `rogrid build` after cloning a project, and keep `rogrid dev` running while you work so new remotes and state show up when you save.
:::

## Next steps

- **[Realms and places](/concepts/realms/):** Understand what each part of your game can import.
- **[Typed remotes](/networking/remotes/):** Create the functions you import from `@net/`.
- **[State scopes](/state/scopes/):** Create the data you import from `@state/`.
- **[Editor setup](/tooling/editor/):** Get the most out of autocomplete.
