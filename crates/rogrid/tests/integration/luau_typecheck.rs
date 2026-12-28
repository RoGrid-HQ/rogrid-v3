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
	match.edit().round += 1
	wallet.edit(player).coins += 10
	Rewards.grant(wallet.edit(player).items, "Medal")
	for _, entry in wallet.get(player).bag do
		local _itemName: string = entry.name
		local _itemQty: number = entry.qty
	end
	badges.edit(player).stars += 1
	save.set(player, { level = 2, coins = wallet.get(player).coins })
	intel.show(player)
	intel.hide(player)
	local _intelViewers: { Player } = intel.viewers()
	plots.set("A", { level = 1 })
	plots.edit("A").level += 1
	plots.show("A", player)
	local _plotViewers: { Player } = plots.viewers("A")
	plots.remove("A")
	slots.set(1, { item = "Sword" })
	if team then
		intel.show(team:GetPlayers())
		local _c1 = team.PlayerAdded:Connect(intel.show)
		local _c2 = team.PlayerRemoved:Connect(intel.hide)
		_c1:Disconnect()
		_c2:Disconnect()
		scores.set(team, { points = 1 })
		scores.edit(team).points += 1
		for k, s in scores.all() do
			local _name: string = k.Name
			local _pts: number = s.points
		end
	end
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
	if Match.wallet.get(player).coins < order.qty then
		return false
	end
	Match.wallet.edit(player).coins -= order.qty
	Hud.onBought.fire(player, order.item, order.qty)
	Hud.onBought.fireAll(order.item, order.qty)
	Hud.onBought.fireExcept(player, order.item, order.qty)
	return true
end)

local bulkBuy = Net.remote(
	{ check = { isVerifiedPlayer, isPositive, underCap } },
	function(player: Player, order: Types.Order): boolean
		Match.wallet.edit(player).coins -= order.qty
		return true
	end
)

local adminBuy = Net.remote(
	{ check = isVerifiedPlayer },
	function(player: Player, order: Types.Order): boolean
		Match.wallet.edit(player).coins -= order.qty
		return true
	end
)

local mixedOrderBuy = Net.remote(
	{ check = { isPositive, isVerifiedPlayer } },
	function(player: Player, order: Types.Order): boolean
		Match.wallet.edit(player).coins -= order.qty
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

local function mount(): State.WatchConnection
	return State.watch(function()
		if Match.match and Match.wallet then
			local _round: number = Match.match.round
			local _coins: number = Match.wallet.coins
			local _hasTag = table.find(Match.match.tags, "vip")
			if Match.scores then
				for team, score in pairs(Match.scores) do
					local _t: Team = team
					local _p: number = score.points
				end
			end
			local _ok: boolean = Shop.buy({ item = "Potion", qty = 1 })
			local _bulk: boolean = Shop.bulkBuy({ item = "Arrow", qty = 5 })
			Shop.ping(Vector3.new(1, 2, 3))
		end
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

    let out = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();
    assert!(!out.diagnostics.has_errors(), "{:?}", out.diagnostics);

    // 1. Typecheck editor `src/` (using `.luaurc` + `.rogrid/stubs/`) and `.rogrid/stubs/`.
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

    // 3. Negative check: ReadOnly<T> must reject mutating record fields nested inside arrays/maps.
    write_file(
        &dir.path().join("src/server/_BadMutation.luau"),
        r#"--!strict
local Match = require("./Match")
local function bad(player: Player)
	Match.wallet.get(player).bag[1].name = "hack"
end
return { bad = bad }
"#,
    );
    let neg_out = Command::new("luau-lsp")
        .current_dir(dir.path())
        .arg("analyze")
        .arg("--flag:LuauSolverV2=true")
        .arg("--base-luaurc=.luaurc")
        .arg(format!("--definitions={}", env.defs_none.display()))
        .arg("src/server/_BadMutation.luau")
        .output()
        .expect("failed to execute luau-lsp for negative ReadOnly check");
    assert!(
        !neg_out.status.success(),
        "expected luau-lsp to reject mutating record inside ReadOnly array"
    );
    let neg_stderr = String::from_utf8_lossy(&neg_out.stderr);
    assert!(
        neg_stderr.contains("read-only") || neg_stderr.contains("TypeError"),
        "expected read-only type error, got:\n{neg_stderr}"
    );
}
