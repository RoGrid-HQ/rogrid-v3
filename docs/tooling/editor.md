---
title: Editor setup
description: Set up luau-lsp in VS Code, Cursor, or Neovim for autocomplete across your RoGrid project.
---

RoGrid works with [`luau-lsp`](https://github.com/JohnnyMorganz/luau-lsp), the Luau language server for VS Code, Cursor, Neovim, and other editors. Once it's set up, you get autocomplete and type errors for your modules, remotes, and state, including calls from the client to the server.

RoGrid creates the types for you. You only need to install `luau-lsp` and change two settings.

## VS Code and Cursor

Install **Luau Language Server** by JohnnyMorganz from the Extensions panel. It's available in both editors.

Then create `.vscode/settings.json` in your project root. Cursor reads the same file:

```json title=".vscode/settings.json"
{
  "luau-lsp.fflags.enableNewSolver": true,
  "luau-lsp.sourcemap.enabled": false
}
```

- **`enableNewSolver`** turns on Luau's new type solver, which RoGrid's types need. It's off by default, and synced state won't autocomplete without it.
- **`sourcemap.enabled`** turns off a Rojo feature that RoGrid imports don't use. If you leave it on, the extension warns that it can't find `default.project.json`.

Open the command palette and run **Luau: Reload Language Server** to apply the settings.

:::tip
Commit `.vscode/settings.json` so everyone on your team gets the same setup.
:::

## Neovim

Use [luau-lsp.nvim](https://github.com/lopi-py/luau-lsp.nvim), which also downloads the Roblox types for you. It needs Neovim 0.12 or later, with `luau-lsp` 1.60.0 or later on your `PATH`. Here's the setup with lazy.nvim:

```lua
{
  "lopi-py/luau-lsp.nvim",
  opts = {
    fflags = {
      enable_new_solver = true,
    },
    sourcemap = {
      enabled = false,
    },
  },
}
```

Don't also enable `luau_lsp` through `lspconfig` or `mason-lspconfig`, because the two can conflict.

If your types don't refresh after a build, let the language server watch for file changes:

```lua
vim.lsp.config("*", {
  capabilities = {
    workspace = {
      didChangeWatchedFiles = {
        dynamicRegistration = true,
      },
    },
  },
})
```

## Try it out

Start `rogrid dev` and add a remote on the server:

```luau title="src/server/Shop.luau"
local Net = require("@rogrid/net")

local buy = Net.remote(function(player: Player, item: string): boolean
	return item == "sword"
end)

return { buy = buy }
```

Save it, then call it from the client:

```luau title="src/client/main.luau"
local Shop = require("@net/server/Shop")

local ok = Shop.buy("sword")
```

Type `Shop.` and your editor suggests `buy`. Hover over it and you'll see that it takes a `string` and returns a `boolean`. If you pass a number instead, you get an error right away.

## Your .luaurc file

`.luaurc` is a small settings file that tells Luau tools how to read your project. RoGrid creates it in your project root when you run `rogrid init`, and keeps it current each time `rogrid dev` or `rogrid build` succeeds:

```json title=".luaurc"
{
  "aliases": {
    "client": "./src/client",
    "net": "./.rogrid/stubs/net",
    "preload": "./src/preload",
    "rogrid": "./.rogrid/stubs/rogrid",
    "server": "./src/server",
    "shared": "./src/shared",
    "state": "./.rogrid/stubs/state"
  },
  "languageMode": "strict"
}
```

The `aliases` are what make imports like `@shared/Config` and `@net/server/Shop` work in your editor. RoGrid adds more for your places, groups, and packages when you have them.

### Add your own settings

You can add other settings to `.luaurc`, and RoGrid keeps them. For example, this turns off one lint rule:

```json title=".luaurc" {4-6}
{
  "aliases": { ... },
  "languageMode": "strict",
  "lint": {
    "LocalUnused": false
  }
}
```

Here, `{ ... }` stands for the aliases already in your file. Leave those as they are.

There are a few things to know before you edit it:

- **RoGrid manages `aliases`.** Anything you add or change there is replaced on the next build.
- **Use plain JSON.** Comments and trailing commas cause a `layout/invalid-luaurc` error.
- **Saving `.luaurc` doesn't trigger a rebuild.** `rogrid dev` ignores files that start with a dot. Save any `.luau` file afterward, or run `rogrid build` if `rogrid dev` isn't running.

Commit `.luaurc` with the rest of your project. The generated types live in `.rogrid/`, which git ignores, so run `rogrid build` once after cloning a project.

## Strict mode is already on

You may be used to writing `--!strict` at the top of every Luau file. In a RoGrid project you don't need to, because `"languageMode": "strict"` in `.luaurc` covers all of them.

The `main.luau` files from `rogrid init` include the comment anyway. You can keep it or delete it.

To relax a single file, such as older code you're moving over, put `--!nonstrict` on its first line. To change the default for the whole project, set `languageMode` in `.luaurc`. RoGrid keeps your choice.

## Fix missing autocomplete

If something isn't showing up, work through these in order:

1. **Check your `rogrid dev` terminal.** Types only update after a build with no errors, so one mistake can hold back a remote you just added. If `rogrid dev` isn't running, start it or run `rogrid build`. `rogrid check` doesn't update types.
2. **Open the right folder.** Your editor should be open at the project root, where `rogrid.toml` and `.luaurc` are.
3. **Make sure the remote or state is returned.** The client only sees what your server module returns.
4. **Reload the language server.** In VS Code or Cursor, run **Luau: Reload Language Server** from the command palette. In Neovim, restart the editor.

Some problems have a more specific cause:

| What you see | What to do |
| --- | --- |
| `Key 'wallet' not found in table 'StateModule'` | Turn on the new type solver in your editor settings. |
| `read keyword is illegal here` in a file inside `.rogrid/` | Turn on the new type solver in your editor settings. |
| `Unable to find project file default.project.json` | Set `luau-lsp.sourcemap.enabled` to `false`. |
| `@pkg` imports aren't found | Install your Wally or Pesde packages, then build again. |
| A Wally package has no types | The import path works, but `luau-lsp` may not find the package's types. Your game still runs normally. |

Avoid editing files inside `.rogrid/` to fix a type. RoGrid rewrites them, so change your own module instead and save.
