use std::path::{Path, PathBuf};
use std::process::Command;

use crate::common::{TempDir, write_file};
use rogrid::compiler::{CompileOptions, compile};
use serde_json::{Value, json};

struct LuauToolEnv {
    defs_none: PathBuf,
    defs_plugin: PathBuf,
}

fn require_luau_lsp() -> Option<LuauToolEnv> {
    let required = std::env::var_os("ROGRID_REQUIRE_LUAU_LSP").is_some();

    let lsp_ok = Command::new("luau-lsp")
        .arg("--version")
        .output()
        .is_ok_and(|out| out.status.success());

    let default_cache = std::env::var_os("HOME")
        .map(PathBuf::from)
        .map(|h| h.join(".cache/rogrid-luau-types"));

    let defs_none = std::env::var_os("ROGRID_LUAU_DEFS_NONE")
        .map(PathBuf::from)
        .or_else(|| {
            default_cache
                .as_ref()
                .map(|c| c.join("globalTypes.None.d.luau"))
        });
    let defs_plugin = std::env::var_os("ROGRID_LUAU_DEFS_PLUGIN")
        .map(PathBuf::from)
        .or_else(|| {
            default_cache
                .as_ref()
                .map(|c| c.join("globalTypes.PluginSecurity.d.luau"))
        });

    match (lsp_ok, defs_none, defs_plugin) {
        (true, Some(none), Some(plugin)) if none.is_file() && plugin.is_file() => {
            Some(LuauToolEnv {
                defs_none: none,
                defs_plugin: plugin,
            })
        }
        _ => {
            assert!(
                !required,
                "`luau-lsp` and Roblox globalTypes definitions (ROGRID_LUAU_DEFS_NONE / ROGRID_LUAU_DEFS_PLUGIN) are required in CI"
            );
            eprintln!("skipping luau-lsp typecheck test: `luau-lsp` or globalTypes defs not found");
            None
        }
    }
}

fn run_luau_analyze(cwd: &Path, defs: &Path, sourcemap: Option<&Path>, targets: &[&str]) {
    let mut cmd = Command::new("luau-lsp");
    cmd.current_dir(cwd)
        .arg("analyze")
        .arg("--platform=roblox")
        .arg("--no-flags-enabled")
        .arg("--flag:LuauSolverV2=true")
        .arg(format!("--defs={}", defs.display()));

    if let Some(sm) = sourcemap {
        cmd.arg(format!("--sourcemap={}", sm.display()));
    }
    for target in targets {
        cmd.arg(target);
    }

    let output = cmd.output().expect("failed to execute `luau-lsp analyze`");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        output.status.success() && !stdout.contains("TypeError:") && !stderr.contains("TypeError:"),
        "luau-lsp analyze failed (exit {:?}) in `{}`:\n--- stdout ---\n{stdout}\n--- stderr ---\n{stderr}",
        output.status.code(),
        cwd.display(),
    );
}

fn build_sourcemap_node(name: &str, class_name: &str, path: &Path) -> Value {
    let mut children = Vec::new();
    let mut entries: Vec<_> = std::fs::read_dir(path)
        .unwrap()
        .map(|e| e.unwrap())
        .collect();
    entries.sort_by_key(|e| e.file_name());

    let init_file = path.join("init.luau");
    let mut node_class = class_name;
    let mut node_file_paths: Option<Vec<String>> = None;
    if class_name == "Folder" && init_file.is_file() {
        node_class = "ModuleScript";
        node_file_paths = Some(vec![init_file.to_string_lossy().into_owned()]);
    }

    for entry in entries {
        let child_path = entry.path();
        let file_name = entry.file_name().to_string_lossy().into_owned();
        if child_path.is_dir() {
            children.push(build_sourcemap_node(&file_name, "Folder", &child_path));
        } else if file_name == "init.luau" && node_file_paths.is_some() {
            continue;
        } else if let Some(stem) = file_name.strip_suffix(".server.luau") {
            children.push(json!({
                "name": stem,
                "className": "Script",
                "filePaths": [child_path.to_string_lossy()]
            }));
        } else if let Some(stem) = file_name.strip_suffix(".client.luau") {
            children.push(json!({
                "name": stem,
                "className": "LocalScript",
                "filePaths": [child_path.to_string_lossy()]
            }));
        } else if let Some(stem) = file_name.strip_suffix(".luau") {
            children.push(json!({
                "name": stem,
                "className": "ModuleScript",
                "filePaths": [child_path.to_string_lossy()]
            }));
        }
    }

    let mut obj = serde_json::Map::new();
    obj.insert("name".into(), json!(name));
    obj.insert("className".into(), json!(node_class));
    if let Some(fps) = node_file_paths {
        obj.insert("filePaths".into(), json!(fps));
    }
    obj.insert("children".into(), json!(children));
    Value::Object(obj)
}

#[test]
fn luau_lsp_typechecks_plugin_source_cleanly() {
    let Some(env) = require_luau_lsp() else {
        return;
    };

    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();

    run_luau_analyze(&repo_root, &env.defs_plugin, None, &["plugin"]);

    // Exercise both wire tool names and a build with no active sync server.
    let fixture = TempDir::new("plugin-sync-types");
    std::fs::copy(
        repo_root.join("plugin/types.luau"),
        fixture.path().join("types.luau"),
    )
    .unwrap();
    write_file(
        &fixture.path().join("status.luau"),
        r#"--!strict
local Types = require("./types")

local function status(sync: Types.SyncInfo?): Types.ServerInfo
    return { sync = sync, project = "Game", places = {}, compileStatus = "ok", errorCount = 0 }
end

return {
    status(nil),
    status({ tool = "rojo", port = 34874 }),
    status({ tool = "argon", port = 8000 }),
}
"#,
    );
    run_luau_analyze(fixture.path(), &env.defs_plugin, None, &["status.luau"]);
}

#[test]
fn luau_lsp_typechecks_generated_stubs_runtimes_proxies_and_user_code() {
    let Some(env) = require_luau_lsp() else {
        return;
    };

    let dir = TempDir::new("luau-typecheck-e2e");
    write_file(
        &dir.path().join("rogrid.toml"),
        "[project]\nname = \"typecheck-demo\"\n",
    );
    write_file(
        &dir.path().join("src/shared/Types.luau"),
        r#"--!strict
export type Order = {
	item: string,
	qty: number,
	note: string?,
}

return {}
"#,
    );
    write_file(
        &dir.path().join("src/server/Rewards.luau"),
        r#"--!strict
local function grant(items: { string }, item: string)
	table.insert(items, item)
end

return {
	grant = grant,
}
"#,
    );
    write_file(
        &dir.path().join("src/server/Match.luau"),
        r#"--!strict
local State = require("@rogrid/state")
local Rewards = require("./Rewards")

export type Save = { level: number, coins: number }
export type Score = { points: number }

local match = State.global({ round = 1, map = "Dunes", tags = {} :: { string } })
local intel = State.global({ code = "alpha" }, { public = false })
local wallet = State.player({
	coins = 100,
	items = {} :: { string },
	bag = {} :: { { name: string, qty: number } },
})
local badges = State.player({ stars = 0 }, { public = true })
local save = State.player(nil :: Save?)
local scores = State.dict({} :: { [Team]: Score }, { public = true })
local plots = State.dict({} :: { [string]: { level: number } })
local slots = State.dict({} :: { [number]: { item: string } })

local function nextRound(player: Player, team: Team?)
	local part: Instance = Instance.new("Part")
	match.map = "Playing"
	(part :: BasePart).Name = "x"
	match.round += 1
	wallet[player].coins += 10
	Rewards.grant(wallet[player].items, "Medal")
	for _, entry in wallet[player].bag do
		local _itemName: string = entry.name
		local _itemQty: number = entry.qty
	end
	badges[player].stars += 1
	local profile = { Data = { level = 2, coins = wallet[player].coins } }
	save[player] = profile.Data
	State.show(intel, player)
	State.hide(intel, player)
	local _intelViewers: { Player } = State.viewers(intel)
	plots.A = { level = 1 }
	local plot = plots.A
	if plot then plot.level += 1 end
	State.show(plots, "A", player)
	local _plotViewers: { Player } = State.viewers(plots, "A")
	plots.A = nil
	slots[1] = { item = "Sword" }
	if team then
		State.show(intel, team:GetPlayers())
		scores[team] = { points = 1 }
		for k, score in scores do
			local _name: string = k.Name
			if score then local _pts: number = score.points end
		end
	end
	State.added(save):Connect(function(p, data)
		local coins = Instance.new("IntValue")
		coins.Value = State.live(data.coins)
		coins.Parent = p
	end)
end

return {
	match = match,
	intel = intel,
	wallet = wallet,
	badges = badges,
	save = save,
	scores = scores,
	plots = plots,
	slots = slots,
	nextRound = nextRound,
}
"#,
    );
    write_file(
        &dir.path().join("src/server/Shop.luau"),
        r#"--!strict
local Net = require("@rogrid/net")
local Types = require("@shared/Types")
local Match = require("@server/Match")
local Hud = require("@net/client/Hud")

local function isPositive(_player: Player, order: Types.Order): boolean
	return order.qty > 0
end

local function underCap(_player: Player, order: Types.Order): boolean
	return order.qty <= 10
end

local function isVerifiedPlayer(player: Player): boolean
	return player.UserId > 0
end

local buy = Net.remote({ check = isPositive }, function(player: Player, order: Types.Order): boolean
	if Match.wallet[player].coins < order.qty then
		return false
	end
	Match.wallet[player].coins -= order.qty
	Hud.onBought.fire(player, order.item, order.qty)
	Hud.onBought.fireAll(order.item, order.qty)
	Hud.onBought.fireExcept(player, order.item, order.qty)
	return true
end)

local bulkBuy = Net.remote(
	{ check = { isVerifiedPlayer, isPositive, underCap } },
	function(player: Player, order: Types.Order): boolean
		Match.wallet[player].coins -= order.qty
		return true
	end
)

local adminBuy = Net.remote(
	{ check = isVerifiedPlayer },
	function(player: Player, order: Types.Order): boolean
		Match.wallet[player].coins -= order.qty
		return true
	end
)

local mixedOrderBuy = Net.remote(
	{ check = { isPositive, isVerifiedPlayer } },
	function(player: Player, order: Types.Order): boolean
		Match.wallet[player].coins -= order.qty
		return true
	end
)

local ping = Net.remote({ unreliable = true }, function(_player: Player, pos: Vector3)
	local _ = pos.X
end)

local applyStyle = Net.remote(
	function(
		_player: Player,
		curve: NumberSequence,
		grad: ColorSequence,
		phys: PhysicalProperties
	)
		local _ = curve
		local _ = grad
		local _ = phys
	end
)

return {
	buy = buy,
	bulkBuy = bulkBuy,
	adminBuy = adminBuy,
	mixedOrderBuy = mixedOrderBuy,
	ping = ping,
	applyStyle = applyStyle,
}
"#,
    );
    write_file(
        &dir.path().join("src/client/Hud.luau"),
        r#"--!strict
local Net = require("@rogrid/net")
local State = require("@rogrid/state")
local Shop = require("@net/server/Shop")
local Match = require("@state/server/Match")

local onBought = Net.remote(function(item: string, qty: number)
	local _ = item
	local _ = qty
end)

local function mount(): State.Connection
	local label = Instance.new("TextLabel")
	local search = Instance.new("TextBox")
	local tab = "Weapons"
	local f
	f = State.live
	label.Text = f(Match.match.map)
	require("@rogrid/state").on<<string>>(tab):Connect(function(value) print(value) end)
	label.Visible = State.live(tab == "Weapons")
	label.Text = State.live(`{Match.wallet.coins}: {Match.match.map}`)
	local _round: number = Match.match.round
	local _ok: boolean = Shop.buy({ item = "Potion", qty = 1 })
	local _bulk: boolean = Shop.bulkBuy({ item = "Arrow", qty = 5 })
	Shop.ping(Vector3.new(1, 2, 3))
	State.added(Match.plots):Connect(function(id, plot)
		local row = Instance.new("TextButton")
		row.Name = id
		row.LayoutOrder = State.live(-plot.level)
		row.Visible = State.live(search.Text == "" or plot.level > 0)
		row.Activated:Connect(function() print(plot.level) end)
	end)
	State.removed(Match.scores):Once(function(team, score)
		local _team: Team = team
		local _points: number = score.points
	end)
	local function handle(p: Player, badge: {read stars: number})
		print(p.Name, badge.stars)
	end
	State.added(Match.badges):Connect(handle)
	local observe = State.on
	return observe(Match.wallet.coins):Connect(function(coins, previous)
		local _gain: number = coins - previous
	end)
end

return {
	onBought = onBought,
	mount = mount,
}
"#,
    );
    write_file(
        &dir.path().join("src/server/Shop.v2.luau"),
        r#"--!strict
local Net = require("@rogrid/net")
return {
	quote = Net.remote(function(_player: Player, id: string): number
		return #id
	end),
}
"#,
    );
    write_file(
        &dir.path().join("src/server/main.luau"),
        r#"--!strict
local Players = game:GetService("Players")
local Match = require("./Match")

local function onPlayer(player: Player)
	Match.nextRound(player, player.Team)
end

if #Players:GetPlayers() < 0 then
	return
end

Players.PlayerAdded:Connect(onPlayer)
"#,
    );
    write_file(
        &dir.path().join("src/client/main.luau"),
        r#"--!strict
local Hud = require("./Hud")
local ShopV2 = require("@net/server/Shop.v2")

local _conn = Hud.mount()
local _price: number = ShopV2.quote("shield")
"#,
    );
    write_file(
        &dir.path().join("src/preload/Theme.luau"),
        "--!strict\nreturn { accent = Color3.fromRGB(10, 20, 30) }\n",
    );
    write_file(
        &dir.path().join("src/preload/main.luau"),
        r#"--!strict
local Theme = require("./Theme")
local _color: Color3 = Theme.accent
"#,
    );

    write_file(
        &dir.path().join("src/client/Adapters.luau"),
        r#"--!strict
local State = require("@rogrid/state")

type Source<T> = (() -> T) & ((T) -> ())
type Value<T> = { set: (self: Value<T>, T) -> () }
type Scope = { [number]: State.Connection, Value: <T>(self: Scope, T) -> Value<T> }
local function adapters(
	Vide: { source: <T>(T) -> Source<T>, cleanup: (State.Connection) -> () },
	React: { useState: <T>(T) -> (T, (T) -> ()), useEffect: (() -> () -> (), { unknown }) -> () }
)
	local function vide<T>(read: () -> T): () -> T
		local src = Vide.source(read())
		Vide.cleanup(State.on(read()):Connect(function(v) src(v) end))
		return src
	end
	local function fusion<T>(scope: Scope, read: () -> T): Value<T>
		local val = scope:Value(read())
		table.insert(scope, State.on(read()):Connect(function(v) val:set(v) end))
		return val
	end
	local function useRoGrid<T>(read: () -> T, deps: { unknown }?): T
		local value, setValue = React.useState(read())
		React.useEffect(function()
			setValue(read())
			local conn = State.on(read()):Connect(function(v) setValue(v) end)
			return function() conn:Disconnect() end
		end, deps or {})
		return value
	end
	return vide, fusion, useRoGrid
end
return adapters
"#,
    );
    let out = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();
    assert!(!out.diagnostics.has_errors(), "{:?}", out.diagnostics);

    // 1. Typecheck editor `src/` (using `.luaurc` + `.rogrid/stubs/`) and `.rogrid/stubs/`.
    for (path, content) in out.emit_plan.files() {
        if path.extension().is_some_and(|ext| ext == "luau") {
            assert!(content.starts_with("--!strict\n"), "{}", path.display());
            assert!(!content.contains(": any"), "{}", path.display());
        }
    }
    run_luau_analyze(dir.path(), &env.defs_none, None, &["src", ".rogrid/stubs"]);

    // 2. Typecheck compiled `.rogrid/out/` (runtimes, typed `_Net`/`_State` proxies,
    //    rewritten user modules, and `_Boot.{server,client}.luau`) with a DataModel sourcemap.
    let out_root = dir.path().join(".rogrid/out");
    let sourcemap = json!({
        "name": "DataModel",
        "className": "DataModel",
        "children": [
            build_sourcemap_node(
                "ServerScriptService",
                "ServerScriptService",
                &out_root.join("ServerScriptService"),
            ),
            build_sourcemap_node(
                "ReplicatedStorage",
                "ReplicatedStorage",
                &out_root.join("ReplicatedStorage"),
            ),
            {
                "name": "StarterPlayer",
                "className": "StarterPlayer",
                "children": [
                    build_sourcemap_node(
                        "StarterPlayerScripts",
                        "StarterPlayerScripts",
                        &out_root.join("StarterPlayer/StarterPlayerScripts"),
                    )
                ]
            },
            build_sourcemap_node(
                "ReplicatedFirst",
                "ReplicatedFirst",
                &out_root.join("ReplicatedFirst"),
            )
        ]
    });
    let sm_path = dir.path().join(".rogrid/sourcemap.json");
    write_file(&sm_path, &serde_json::to_string_pretty(&sourcemap).unwrap());

    run_luau_analyze(dir.path(), &env.defs_none, Some(&sm_path), &[".rogrid/out"]);

    // Each line must independently fail under the same Solver V2 configuration.
    let bad = r#"--!strict
local Match = require("./Match")
local Client = require("@state/server/Match")
local State = require("@rogrid/state")
local function bad(player: Player)
	Match.match.roudn = 0
	Match.wallet[player].coisn = 0
	Match.wallet[player].bag[1].nam = "typo"
	Match.plots["X"].level = 1
	Match.save[player].level = 1
	Client.wallet.coins = 0
	Client.wallet.bag[1].name = "hack"
	table.insert(Client.wallet.items, "hack")
	Client.plots["X"] = nil
	Client.badges[player] = nil
	print(Client.plots["Y"].level)
	print(Client.intel.code)
	print(Client.save.level)
	Instance.new("TextLabel").Text = State.live(Client.wallet.coins)
end
return bad
"#;
    write_file(&dir.path().join("src/server/_BadMutation.luau"), bad);
    let neg_out = Command::new("luau-lsp")
        .current_dir(dir.path())
        .args([
            "analyze",
            "--platform=roblox",
            "--no-flags-enabled",
            "--flag:LuauSolverV2=true",
        ])
        .arg(format!("--defs={}", env.defs_none.display()))
        .arg("src/server/_BadMutation.luau")
        .output()
        .unwrap();
    let errors = String::from_utf8_lossy(&neg_out.stderr);
    for line in 6..=19 {
        assert!(
            errors
                .lines()
                .any(|e| e.contains(&format!("_BadMutation.luau({line},"))
                    && e.contains("TypeError:")),
            "expected a type error on line {line}:\n{errors}"
        );
    }
}
