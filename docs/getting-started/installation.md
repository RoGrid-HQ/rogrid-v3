---
title: Installation
description: Install the RoGrid CLI with Rokit, a prebuilt binary, or Cargo, then set up Rojo or Argon and the Studio Companion.
---

RoGrid is a single command-line tool called `rogrid`. Install it, add Rojo or Argon to sync your code into Roblox Studio, and you're ready to build.

## Install with Rokit (recommended)

[Rokit](https://github.com/rojo-rbx/rokit) installs and manages Roblox command-line tools. Once you have it, run:

```bash
rokit add --global RoGrid-HQ/rogrid-v3 rogrid
```

Rokit asks whether you trust the tool the first time. Answer `y`, and `rogrid` is ready to use in any folder.

### Pin a version per project

Working with a team? Add RoGrid to your project's `rokit.toml` so everyone uses the same version:

```bash
rokit add RoGrid-HQ/rogrid-v3 rogrid
```

If your project doesn't have a `rokit.toml` yet, run `rokit init` first. Teammates can then run `rokit install` to get the same tools.

## Download a binary

Prefer not to use Rokit? Download the zip for your system from the [v0.3.0 release](https://github.com/RoGrid-HQ/rogrid-v3/releases/tag/v0.3.0):

| System | File |
| --- | --- |
| Windows (x86_64) | `rogrid-0.3.0-windows-x86_64.zip` |
| macOS (Apple silicon) | `rogrid-0.3.0-macos-aarch64.zip` |
| macOS (Intel) | `rogrid-0.3.0-macos-x86_64.zip` |
| Linux (x86_64) | `rogrid-0.3.0-linux-x86_64.zip` |
| Linux (ARM64) | `rogrid-0.3.0-linux-aarch64.zip` |

Each zip contains one file: `rogrid.exe` on Windows, or `rogrid` everywhere else. Unzip it and move that file into a folder on your `PATH`.

:::note[macOS says the file can't be opened?]
Your browser marks downloaded files as untrusted. Clear that mark with `xattr -d com.apple.quarantine /path/to/rogrid`, then try again.
:::

## Build from source

You'll need the latest stable [Rust](https://rustup.rs/), Git, and a C++ compiler. Then run:

```bash
cargo install --git https://github.com/RoGrid-HQ/rogrid-v3 --tag v0.3.0 --locked rogrid
```

## Check that it works

Open a new terminal and run:

```bash
rogrid --version
```

You should see `rogrid 0.3.0`. To list every command, run `rogrid --help`. If your terminal can't find `rogrid`, check that its folder is on your `PATH`.

## Install Rojo or Argon

RoGrid builds your code, and Rojo or Argon syncs it into Roblox Studio. You only need one of them. If you're not sure, pick Rojo.

**[Rojo](https://rojo.space/docs/v7/getting-started/installation/):**

```bash
rokit add --global rojo-rbx/rojo
rojo plugin install
```

**[Argon](https://argon.wiki/docs/installation):**

```bash
rokit add --global argon-rbx/argon
argon plugin install
```

The second command adds the matching Studio plugin. Restart Studio if it was already open.

## Add the Studio Companion (optional)

RoGrid has its own Studio plugin that shows your live build status while you work:

```bash
rogrid plugin install
```

Restart Studio and you'll find **RoGrid** in the **Plugins** tab. It works alongside Rojo or Argon and doesn't replace them. Read more in [Studio Companion](/tooling/studio/).

## Next step

You're all set. Head to [Your first project](/getting-started/first-project/) to build something you can play.
