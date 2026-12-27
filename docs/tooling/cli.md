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

RoGrid asks up to four questions:

| Prompt | Default |
| --- | --- |
| Project name | Your folder name |
| Project layout | Single-place |
| Source folder layout | `src/` |
| Initialize a git repository? | Yes |

If you leave out the folder name, it asks for that first. If you choose a multi-place layout, it also asks for your place names. The git question is skipped inside an existing repository.

To skip the questions, pass `-y`. Any option you don't set uses its default:

```bash
rogrid init my-game -y
```

You can also start with several places in one project:

```bash
rogrid init sky-arena --places lobby,arena -y
```

| Option | What it does |
| --- | --- |
| `[PATH]` | Folder to create the project in. Defaults to the current folder. |
| `--name <NAME>` | Project name. Defaults to the folder name. |
| `--places <PLACES>` | Comma-separated place names for a multi-place project. |
| `--no-src` | Puts `server/`, `client/`, and `shared/` at the project root instead of inside `src/`. |
| `--no-git` | Skips `git init`. You still get a `.gitignore`. |
| `-y`, `--yes` | Skips the questions and uses defaults. |

It's safe to run in a folder that already has files. If `rogrid.toml` or a file RoGrid needs to create already exists, `init` stops instead of overwriting it. An existing `.gitignore` is kept, with `.rogrid/` added to it.

:::note[Moving an existing project?]
Rename any `.server.luau` and `.client.luau` files before you run `rogrid init`, as shown in [Project structure](/concepts/project-structure/#no-serverluau-or-clientluau). If `init` stops on one you missed, rename it and run `rogrid build` to finish setting up.
:::

## rogrid dev

Builds your project, then rebuilds it every time you save:

```bash
rogrid dev
```

```text
rogrid v0.1.0

  build       3 modules in 1ms
  companion   127.0.0.1:34873
  watching    for changes...
```

Leave it running while you work, and press Ctrl+C to stop it. If you save a mistake, RoGrid prints the error and keeps watching. Your last working build stays in place until you fix it.

`rogrid dev` doesn't sync code into Studio by itself. Run Rojo or Argon alongside it, as shown in [Your first project](/getting-started/first-project/#sync-into-studio).

| Option | What it does |
| --- | --- |
| `--port <PORT>` | Port for the [Studio Companion](/tooling/studio/). Defaults to `34873`. |
| `--no-companion` | Watches and rebuilds without the Studio Companion connection. |

Working on two projects at once? Give the second one its own port:

```bash
rogrid dev --port 34874
```

Then enter the same port in the Studio Companion panel.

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

Always publish the `rogrid build` version. It differs from the `rogrid dev` version in two ways:

| | `rogrid dev` | `rogrid build` |
| --- | --- | --- |
| When a server remote errors | The client sees the original error | The client sees a generic message |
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
rogrid 0.1.0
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
