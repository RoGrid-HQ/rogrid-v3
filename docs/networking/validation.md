---
title: Runtime validation
description: See which types you can send through remotes, how RoGrid checks them, and what happens to bad input.
---

Exploiters can call your remotes with anything they like: the wrong type, a missing argument, or a table full of junk. RoGrid checks every call from a client against the types you already wrote, before your function runs. There's nothing extra to set up.

## How it works

Here's a remote that lets players place parts in a building game:

```luau title="src/server/Building.luau"
local Net = require("@rogrid/net")

local place = Net.remote(function(player: Player, shape: "Block" | "Ball", position: Vector3)
	local part = Instance.new("Part")
	part.Shape = if shape == "Ball" then Enum.PartType.Ball else Enum.PartType.Block
	part.Position = position
	part.Anchored = true
	part.Parent = workspace
end)

return { place = place }
```

Those type annotations are the rules. Your function only runs when every argument matches:

```luau
-- This one runs
Building.place("Block", Vector3.new(0, 5, 0))

-- These never reach your function
Building.place("Pyramid", Vector3.new(0, 5, 0)) -- not an allowed shape
Building.place("Block") -- missing position
Building.place("Block", Vector3.new(0 / 0, 5, 0)) -- not a real position
Building.place("Block", Vector3.new(0, 5, 0), "extra") -- too many arguments
```

Your editor uses the same types, so it points out most of these mistakes in your own code while you type.

## Supported types

| Type | What gets through |
| --- | --- |
| `string` | Any string |
| `number` | Any number except `NaN` and infinity |
| `boolean` | `true` or `false` |
| `"Block" \| "Ball"` | Exactly one of the listed values |
| `string?` | A string, or nothing |
| `{ string }` | A list where every item is a string |
| `{ item: string, amount: number }` | A table with exactly these fields |
| `{ [string]: number }` | A dictionary with string keys and number values |
| `Vector3`, `CFrame`, `Color3` | That Roblox datatype |
| `Player`, `Model`, `BasePart` | An instance of that class |
| `Enum.KeyCode` | An item from that enum |

You can combine these types, such as a list of tables with optional fields.

### Numbers and strings

`NaN` and infinity are rejected because they can slip past comparisons and break your math. Everything else about a number is up to you: `number` still allows `-5`, `0.5`, and a billion. The same goes for `string`, which can be empty or very long.

When the size matters, check it in your function:

```luau title="src/server/Shop.luau"
local buyPotions = Net.remote(function(player: Player, amount: number): boolean
	if amount < 1 or amount > 99 or amount % 1 ~= 0 then
		return false
	end

	-- Give the player their potions
	return true
end)
```

### Optional values

Add `?` when an argument or field can be left out:

```luau
local sendGift = Net.remote(function(player: Player, recipient: Player, note: string?)
	-- note is a string or nil
end)
```

The client can call `sendGift(friend)` or `sendGift(friend, "Enjoy!")`. If a note is included, it still has to be a string.

### Fixed choices

A list of exact strings is a great fit for modes, slots, and actions. The client gets autocomplete for each option, and nothing else gets through:

```luau
type Slot = "Weapon" | "Armor" | "Pet"

local unequip = Net.remote(function(player: Player, slot: Slot)
	player:SetAttribute(slot, nil)
end)
```

You can use `|` with other types too, like `string | number` or a choice between two table shapes.

### Tables

For a table with named fields, every required field has to be there with the right type. Unknown fields are rejected as well, so nobody can sneak in extra data.

Lists like `{ string }` can be empty, but they can't have gaps. Every item is checked.

Dictionaries need **string keys**, because Roblox doesn't reliably keep other kinds of keys when it sends a table. If you'd normally use a `Player` as the key, send a list instead:

```luau title="src/client/Scoreboard.luau"
type Score = { player: Player, points: number }

-- Instead of { [Player]: number }
local show = Net.remote(function(scores: { Score })
	for _, score in scores do
		print(score.player.Name, score.points)
	end
end)
```

:::note
`{ [number]: string }` means the same as `{ string }`, so it has to be a list without gaps. To send something like slot numbers with empty slots in between, use a list of tables such as `{ slot: number, item: string }`.
:::

### Roblox datatypes

You can send `Axes`, `BrickColor`, `CFrame`, `Color3`, `ColorSequence`, `Faces`, `Font`, `NumberRange`, `NumberSequence`, `PhysicalProperties`, `Ray`, `Rect`, `Region3`, `Region3int16`, `UDim`, `UDim2`, `Vector2`, `Vector2int16`, `Vector3`, `Vector3int16`, and `buffer`.

The `NaN` and infinity rule applies inside these too. A `Vector3` or `CFrame` with a broken number in it is rejected before it can reach your game code.

### Instances

Use any Roblox class name. Classes that inherit from it are accepted as well, so `BasePart` allows a `Part` or a `MeshPart`, while `Part` turns a `MeshPart` away. Use `Instance` if you really want to accept anything.

The server only knows about instances that exist on the server. If a client sends a part it created in its own script, the server receives `nil`, and the call is rejected unless that type is optional.

### Enums

Write the enum's name to accept any of its items, like `Enum.KeyCode` or `Enum.Material`. `EnumItem` accepts an item from any enum.

## Sharing types

When the client and server use the same table, export its type from a `shared` module:

```luau title="src/shared/Types.luau"
export type Outfit = {
	shirt: string,
	color: Color3,
	hat: string?,
}

return {}
```

Then use it in your remote like any other type:

```luau title="src/server/Outfits.luau"
local Net = require("@rogrid/net")
local Types = require("@shared/Types")

local save = Net.remote(function(player: Player, outfit: Types.Outfit): boolean
	-- outfit has a shirt, a color, and maybe a hat
	return true
end)

return { save = save }
```

```luau title="src/client/main.luau"
local Outfits = require("@net/server/Outfits")
local Types = require("@shared/Types")

local outfit: Types.Outfit = {
	shirt = "Hoodie",
	color = Color3.fromRGB(80, 120, 255),
}

Outfits.save(outfit)
```

Change `Outfit` in one place, and your editor and the server's checks both follow.

## What you can't send

Some types can't be sent or checked, so they aren't allowed in remotes:

- Functions and threads.
- `any` and `unknown`, since there would be nothing to check.
- Types with type parameters, like `Box<string>`.
- Types that contain themselves, like a tree of nested nodes.
- Tables that mix named fields with other keys, like `{ name: string, [string]: number }`.
- Variable arguments (`...`). Use a list instead.
- Other Roblox types, like `TweenInfo` or `RBXScriptSignal`.

You don't have to memorize these. `rogrid dev`, `rogrid check`, and `rogrid build` all point to the exact spot:

```text
error[net/unsupported-type]: parameter `data` on remote `save`: unsupported or unknown boundary type `any`
  --> src/server/Outfits.luau:4:56
```

The same rules apply to the values you return and to [client remotes](/networking/remotes/#sending-events-to-clients).

## When bad input arrives

What happens next depends on whether the client is waiting for an answer:

- **One-way remotes:** The call is ignored. Your function doesn't run, and the client isn't told.
- **Remotes that return a value or use `await = true`:** Your function doesn't run, and the call errors on the client with a message like `RoGrid: invalid arguments for @net/server/Outfits:save`. See [Handling errors](/networking/remotes/#handling-errors) to catch it.

:::tip
Ignored calls don't print anything. If a one-way remote seems to do nothing, compare the values you're sending with the types on the server function first.
:::

## What isn't checked

RoGrid checks what clients send, because that's the part exploiters control. Values your server returns or sends to clients come from your own code, so they rely on your editor's type checking and aren't checked again when they arrive.

Types also can't tell you whether a call is *fair*. A `Model` might be on the other side of the map, and a valid call can still be sent 100 times a second. That's what [server checks](/networking/checks/) are for.

## Next steps

- **[Server checks](/networking/checks/):** Add permissions, cooldowns, and distance rules to your remotes.
- **[Typed remotes](/networking/remotes/):** Go back over requests, one-way remotes, and client events.
- **[Imports and aliases](/concepts/imports/):** Learn how `@shared/`, `@server/`, and `@net/` paths work.
