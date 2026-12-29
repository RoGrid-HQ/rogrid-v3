---
title: CLI commands
description: Every rogrid command and flag, with short examples and a CI setup you can copy.
---

The `rogrid` CLI creates your project, builds it, checks it for mistakes, and connects it to Studio and your AI tools. Most days you'll only need one command: `rogrid dev`.

| Command | What it does |
| --- | --- |
| [`rogrid init`](#rogrid-init) | Creates a new project |
| [`rogrid dev`](#rogrid-dev) | Builds your project and rebuilds it on every save |
| [`rogrid check`](#rogrid-check) | Looks for mistakes without writing any files |
| [`rogrid build`](#rogrid-build) | Creates the release version of your game |
| [`rogrid plugin`](#rogrid-plugin) | Installs and manages the Studio Companion plugin |
| [`rogrid mcp`](#rogrid-mcp) | Gives AI coding assistants access to your project |

Run `dev`, `check`, and `build` from your project root, the folder that contains `rogrid.toml`.

## rogrid init

Creates a new project:

```bash
rogrid init my-game
```

When you give RoGrid a folder name, it asks about these settings.

| Prompt | Default |
| --- | --- |
| Project name | Your folder name |
| Project layout | Single-place |
| Source folder layout | `src/` |
| Studio sync tool | Rojo, or Argon if only Argon is installed |
| Initialize a git repository? | Yes |

If you leave out the folder name, it asks for that first. If you choose a multi-place layout, it also asks for your place names. The git question is skipped inside an existing repository.

RoGrid marks the tools it finds on your `PATH` as installed. Choose **None** to start your sync tool yourself.

To skip the questions, pass `-y`. With `-y` or in a script, syncing defaults to `none`. To have RoGrid start Rojo for you, include `--sync rojo`.

```bash
rogrid init my-game -y --sync rojo
```

You can also start with several places in one project:

```bash
rogrid init sky-arena --places lobby,arena --sync argon -y
```

| Option | What it does |
| --- | --- |
| `[PATH]` | Folder to create the project in. Defaults to the current folder. |
| `--name <NAME>` | Project name. Defaults to the folder name. |
| `--places <PLACES>` | Comma-separated place names for a multi-place project. |
| `--no-src` | Puts `server/`, `client/`, and `shared/` at the project root instead of inside `src/`. |
| `--sync <TOOL>` | Chooses `rojo`, `argon`, or `none` for `rogrid dev` and skips the sync prompt. |
| `--no-git` | Skips `git init`. You still get a `.gitignore`. |
| `-y`, `--yes` | Skips the questions and uses defaults. |

It's safe to run in a folder that already has files. If `rogrid.toml` or a file RoGrid needs to create already exists, `init` stops instead of overwriting it. An existing `.gitignore` is kept, with `.rogrid/` added to it.

RoGrid also creates [`.vscode/settings.json`](/tooling/editor/) for VS Code and Cursor. If the file already exists, RoGrid leaves it untouched.

:::note[Moving an existing project?]
Rename any `.server.luau` and `.client.luau` files before you run `rogrid init`, as shown in [Project structure](/concepts/project-structure/#no-serverluau-or-clientluau). If `init` stops on one you missed, rename it and run `rogrid build` to finish setting up.
:::

## rogrid dev

Builds your project, then rebuilds it every time you save:

```bash
rogrid dev
```

```text
rogrid v0.4.0

  build       3 modules in 1ms
  companion   127.0.0.1:34873
  sync        rojo (localhost:34872)
  watching    for changes...
```

Leave it running while you work, and press Ctrl+C to stop it. If you save a mistake, RoGrid prints the error and keeps watching. Your last working build stays in place until you fix it.

If you chose Rojo or Argon during setup, RoGrid starts it after the first successful build. [Connect the matching Studio plugin](/getting-started/first-project/#sync-into-studio) to the address on the `sync` line. Ctrl+C stops the servers RoGrid started.

You can change [your sync settings](/reference/configuration/#sync) in `rogrid.toml` or override them for one session with these options.

| Option | What it does |
| --- | --- |
| `--port <PORT>` | Port for the [Studio Companion](/tooling/studio/). Defaults to `34873`. |
| `--no-companion` | Watches and rebuilds without the Studio Companion connection. |
| `--sync <TOOL>` | Uses `rojo`, `argon`, or `none` for this session. |
| `--no-sync` | Same as `--sync none`. You can't combine it with `--sync`. |
| `--sync-port <PORT>` | Sets the sync port for a single-place project or one place selected with `--place`. |
| `--place <PLACES>` | In a multi-place project, syncs only the named places, such as `--place lobby,arena`. RoGrid still builds every place. |

If syncing is off, RoGrid warns you when you pass `--place` or `--sync-port`. Choose a tool with `--sync` or set [`dev.sync`](/reference/configuration/#sync) in `rogrid.toml`.

If a sync port is busy or a server exits, RoGrid keeps building on save. Free the port or fix the problem, then restart `rogrid dev`. Changing that place's sync settings in `rogrid.toml` also starts a new attempt.

When syncing [multiple places](/concepts/realms/#building-and-syncing-places), RoGrid skips places without `place_ids`. You can work on an unpublished place by selecting just that place.

```bash
rogrid dev --sync rojo --place lobby --sync-port 34880
```

Working on two single-place projects at once? Give the second one its own Companion and sync ports.

```bash
rogrid dev --port 34874 --sync-port 34880
```

Enter `34874` in the Studio Companion panel and `34880` in Rojo or Argon.

## rogrid check

Looks for mistakes without writing any files:

```bash
rogrid check
```

```text
✓ checked 3 modules with 0 errors in 1ms
```

When something is wrong, you get the file, line, and column:

```text
error[import/cross-realm]: `client` module cannot import `server` module `src/server/Shop.luau`
  --> src/client/main.luau:1:22

✗ failed with 1 error
```

The name in brackets tells you which rule was broken. You can look it up in [Diagnostics](/reference/diagnostics/).

:::note
`rogrid check` covers syntax and RoGrid's own rules, such as imports, file layout, remotes, and state. General Luau type errors show up in your editor through `luau-lsp`. See [Editor setup](/tooling/editor/).
:::

## rogrid build

Creates the release version of your game:

```bash
rogrid build
```

```text
✓ built 3 modules (12 written, 5 unchanged) in 1ms
```

The result goes into `.rogrid/`, along with a project file for Rojo or Argon:

- **Single-place:** `.rogrid/default.project.json`
- **Multi-place:** `.rogrid/places/<name>/default.project.json`, one for each place

### Before you publish

Always publish the `rogrid build` version. Here's what changes when you build for players.

| | `rogrid dev` | `rogrid build` |
| --- | --- | --- |
| When a server remote errors | The client sees the original error only in Studio | The client sees a generic message |
| Play activity and state for your assistant | Available only in Studio | Left out |
| Studio Companion details | Included, so the plugin recognizes your project | Left out |

To publish an update:

1. Stop `rogrid dev` with Ctrl+C. Both commands write to `.rogrid/`, so leaving it running can replace your release version.
2. Run `rogrid build`.
3. Sync the result into your real place with Rojo or Argon, then publish from Studio.

:::caution[Don't publish a place file made with `rojo build`]
`rojo build .rogrid/default.project.json -o game.rbxl` creates a place with only your code and packages. Maps, UI, and anything else you made in Studio aren't in it.
:::

## rogrid plugin

Manages the [Studio Companion](/tooling/studio/) plugin.

| Command | What it does |
| --- | --- |
| `rogrid plugin install` | Installs the plugin, or updates it if it's already there |
| `rogrid plugin status` | Shows whether the plugin is installed and up to date |
| `rogrid plugin uninstall` | Removes the plugin |
| `rogrid plugin export <FILE>` | Saves the plugin to a file so you can install it yourself |

RoGrid finds your Studio plugins folder automatically. If it can't, `install`, `status`, and `uninstall` accept a `--path`:

```bash
rogrid plugin install --path "/path/to/Roblox/Plugins"
```

To use the same folder every time, set the `ROGRID_PLUGINS_DIR` environment variable instead.

## rogrid mcp

Lets AI coding assistants read your project's build status, places, remotes, and state:

```bash
rogrid mcp
```

You won't usually run this yourself. Your assistant starts it for you once it's in your settings, as shown in [Use it with AI assistants](/tooling/studio/#use-it-with-ai-assistants).

| Option | What it does |
| --- | --- |
| `--path <PATH>` | Project folder to read. Defaults to the current folder. |

Your assistant can check your build and places with `rogrid_status` and look up types with `rogrid_schema`. To use `rogrid_activity` and `rogrid_state`, run `rogrid dev`, connect the Studio Companion, and press Play. If you use `--no-companion`, only local project details and type checks are available.

## Help and version

Add `--help` (or `-h`) to any command to see its options:

```bash
rogrid --help
rogrid init --help
```

To see which version you're using, run `rogrid --version` (or `-V`):

```bash
rogrid --version
```

```text
rogrid 0.4.0
```

## Run it in CI

`rogrid check` and `rogrid build` work in CI with no extra flags:

| Exit code | Meaning |
| --- | --- |
| `0` | Everything passed |
| `1` | RoGrid found an error, or couldn't finish |
| `2` | The command or one of its flags was typed incorrectly |

First, pin RoGrid to your project so CI uses the same version you do:

```bash
rokit init
rokit add RoGrid-HQ/rogrid-v3 rogrid
```

Commit the `rokit.toml` this creates, then add a workflow. This one uses GitHub Actions:

```yaml title=".github/workflows/check.yml"
name: Check

on: [push, pull_request]

jobs:
  check:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - uses: CompeyDev/setup-rokit@v0.2.2
      - run: rogrid check
```

If you use Wally or Pesde packages, install them before `rogrid check`. Otherwise your `@pkg` imports are reported as not found.
