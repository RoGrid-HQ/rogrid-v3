---
title: Studio Companion
description: See your live RoGrid build status in Roblox Studio, and share your project with AI coding assistants.
---

The Studio Companion is a small, optional plugin that connects Roblox Studio to `rogrid dev`. It shows whether Studio is connected, which project and place you have open, and whether your latest save built cleanly.

Here's how the three tools work together.

| Tool | Job |
| --- | --- |
| `rogrid dev` | Rebuilds your project on every save and runs your chosen sync tool |
| Rojo or Argon | Syncs the result into Studio |
| Studio Companion | Shows your connection and build status in Studio |

Your game never depends on the plugin, so you can remove it at any time.

## Install the plugin

```bash
rogrid plugin install
```

Restart Studio if it was open, then click **RoGrid** in the **Plugins** tab to show the panel.

RoGrid finds the plugins folder on Windows and macOS, on Linux with Vinegar or TuxBlox, and on Windows from inside WSL. If your folder is somewhere else, pass it with `--path`:

```bash
rogrid plugin install --path "/path/to/Roblox/Plugins"
```

To check on the plugin or remove it:

```bash
rogrid plugin status
rogrid plugin uninstall
```

You don't need to reinstall it when you update RoGrid. The next time you run `rogrid dev`, it updates an outdated plugin for you. Restart Studio to load the new version.

:::note[Installed with `--path`?]
`rogrid dev` only updates plugins in the folders it finds automatically, or in the one set in `ROGRID_PLUGINS_DIR`. Set that variable to your folder, or run the same install command again after you update RoGrid.
:::

## Connect to your project

Start `rogrid dev` in your project folder:

```bash
rogrid dev
```

If you've [chosen a sync tool](/reference/configuration/#sync), RoGrid starts Rojo or Argon for you. Open its plugin in Studio and connect to the `sync` address shown in your terminal.

The Companion connects on its own within a few seconds. It also reconnects if you restart `rogrid dev`. If Studio asks whether the plugin may connect to `127.0.0.1`, allow it. That address is your own computer.

If you click **Disconnect**, the plugin stays disconnected until you click **Connect** or restart Studio.

## What the panel shows

The top corner shows your connection:

| Status | What it means |
| --- | --- |
| **Disconnected** | The plugin hasn't found `rogrid dev`. Start it, or check that the port matches. |
| **Connecting...** | The plugin is waiting for `rogrid dev` to answer. |
| **Connected** | You're all set. |
| **Rejected** | The connection failed. The panel tells you why. |

Once you're connected, you'll also see your project name and the result of your latest build:

- **ready** means your last save built without errors.
- **2 error(s)** means RoGrid found that many problems. The full messages, with file and line number, are in your `rogrid dev` terminal.

The build status updates on every save, so you can catch a mistake before you press Play. Until you fix it, Studio keeps your last working build.

When `rogrid dev` runs Rojo or Argon, the panel also shows the sync address for the place you have open, like `Rojo  localhost:34874`. Use that address in the Rojo or Argon plugin. The IP and port fields in the RoGrid panel are for the Companion connection.

If you're trying out an unpublished place with `rogrid dev --place lobby` and no `place_ids`, use the address in your terminal for the first sync. Once the code reaches Studio, the Companion can identify the place and show its address in the panel.

## Edit and Play sessions

When you press **Play**, the server connects to RoGrid in the background. Your assistant can see remote calls, state changes, and messages from the server and each player. If you clicked **Disconnect**, connect again before you press Play.

Use [`rogrid_status`](#use-it-with-ai-assistants) to check which build is running. If Edit hasn't synced your latest save, let the sync finish. Then stop the test and press Play again.

## Work with multiple places

One `rogrid dev` covers every place in your project. Open each place in its own Studio window and connect Rojo or Argon to the matching port. The Companion uses the Roblox place ID or the synced code to show the place next to the project name, like `sky-arena · lobby`.

For an unpublished local file, sync [one place at a time](/concepts/realms/#building-and-syncing-places) with `rogrid dev --place lobby`.

### Protect against the wrong place

To sync several places at once, add their IDs to `rogrid.toml`. RoGrid skips places without IDs.

```toml title="rogrid.toml"
[project]
name = "sky-arena"

[dev]
sync = "rojo"

[places.lobby]
place_ids = [1234567890]

[places.arena]
place_ids = [2345678901]
```

If you open a published place that isn't listed, or sync the arena's code into the lobby, the Companion shows **Rejected** and explains the mix-up. RoGrid also passes the IDs to Rojo, so it knows which places each project belongs to. Read more in [Configuration](/reference/configuration/).

Once you've set `place_ids`, Rojo won't connect to an unpublished Baseplate, because its `PlaceId` is `0`.

## Change the port

If port `34873` is taken, `rogrid dev` prints a warning and keeps building without the Companion. If you're working on two single-place projects, give the second one its own Companion and sync ports.

```bash
rogrid dev --port 34874 --sync-port 34880
```

In the Companion panel, click **Disconnect** if you're connected, enter `34874`, and click **Connect**. Leave the IP as `127.0.0.1`, since the plugin only connects to your own computer. Use `34880` in Rojo or Argon.

## Fix a rejected connection

Fix the cause shown in the panel, then click **Connect** to try again.

| The panel mentions | What to do |
| --- | --- |
| Studio window belongs to another project | You're running `rogrid dev` for a different project than the one synced into this window. Start the right one, or change the port. |
| PlaceId is not listed | Add the place's ID to `place_ids` in `rogrid.toml`, or open the right place. |
| PlaceId belongs to another place | Rojo is syncing the wrong place into this window. Connect it to the matching server. |
| Protocol version mismatch | Run `rogrid plugin install`, then restart Studio. |

## Use it with AI assistants

`rogrid mcp` lets coding assistants such as Claude Code and Cursor look up facts about your project instead of guessing. They can check whether the last build passed, read the exact types of your remotes, and see which Studio windows are open.

Add it to `.mcp.json` in your project root for Claude Code, or `.cursor/mcp.json` for Cursor:

```json title=".mcp.json"
{
  "mcpServers": {
    "rogrid": {
      "command": "rogrid",
      "args": ["mcp"]
    }
  }
}
```

If your assistant can't find the project, tell it where to look:

```json
"args": ["mcp", "--path", "/path/to/my-game"]
```

Your assistant gets four read-only tools.

| Tool | What you can ask |
| --- | --- |
| `rogrid_status` | Did my last save build? Which places, sync ports, and Studio windows are connected? |
| `rogrid_schema` | What arguments does `Shop.buy` take? Use `match` to find a name or `place` to narrow the list. |
| `rogrid_activity` | Why did my purchase fail? Start with problems, then use `show: "all"` to see what happened around them. |
| `rogrid_state` | How many coins does Sam have? Copy a path such as `Shop.coins.Sam` to see the value and who can see it. |

Try asking "Why couldn't Sam buy the IronSword?" Your assistant can use `event_id` to open one call or `after_id` to read newer activity. The number after `#` identifies an event. Times such as `2:12` start when you press Play. Busy updates may be grouped. RoGrid marks values that are too deeply nested or too large to send.

After you stop, you can still ask what happened. RoGrid shows the latest test for each place. You can also look up retained events from the previous test by ID until the next test starts or you close `rogrid dev`. If the connection ended early, your assistant can tell you where the recording stopped.

You can check your project's types without Studio or `rogrid dev`. If your latest save has errors, a running Companion can show the last working types. To see Play activity and values, leave `rogrid dev` running, connect the Studio Companion, sync your code, and press Play.

Use test data you can share with your assistant. Private values and logs can appear in its replies. Other programs on your computer can read the local Companion. Keep secrets out of your logs and test data.
