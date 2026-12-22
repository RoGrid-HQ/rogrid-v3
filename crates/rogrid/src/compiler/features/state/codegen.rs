use std::path::Path;

use crate::compiler::diagnostics::Diagnostics;
use crate::compiler::features::state::ir::StateIr;
use crate::compiler::features::state::stubs;
use crate::compiler::ir::{EmitPlan, ModuleIr, ProjectIr};
use crate::compiler::luau;
use crate::constants;

pub fn generate(project: &ProjectIr, emit_plan: &mut EmitPlan, _diagnostics: &mut Diagnostics) {
    let Some(state_ir) = project.features.get::<StateIr>() else {
        return;
    };

    stubs::emit_stubs(project, state_ir, emit_plan);

    for target in project.config.place_targets() {
        emit_place_state_runtime(
            project,
            state_ir,
            &target.base_dir,
            target.place_name,
            emit_plan,
        );
    }
}

fn emit_place_state_runtime(
    project: &ProjectIr,
    state_ir: &StateIr,
    base_dir: &Path,
    place_name: Option<&str>,
    emit_plan: &mut EmitPlan,
) {
    let is_multi_place = place_name.is_some();
    let out_dir = base_dir.join(constants::OUT_SUBDIR_NAME);

    let active_decl_modules: Vec<&ModuleIr> = project
        .modules
        .iter()
        .filter(|m| {
            state_ir.decl_modules.contains(&m.relative_path)
                && project.config.includes_scope(&m.scope, place_name)
        })
        .collect();

    let has_state_importer = state_ir
        .state_importer_scopes
        .iter()
        .any(|scope| project.config.includes_scope(scope, place_name));

    if active_decl_modules.is_empty() && !has_state_importer {
        return;
    }

    // 1. Emit shared `_StateRuntime.luau` into ReplicatedStorage/RoGrid/_StateRuntime.luau
    let runtime_path = out_dir
        .join(constants::SERVICE_REPLICATED_STORAGE)
        .join(constants::ROGRID_SERVICE_FOLDER)
        .join(format!(
            "{}.{}",
            constants::GENERATED_STATE_RUNTIME_MODULE,
            constants::LUAU_EXTENSION
        ));
    emit_plan.insert(runtime_path, state_runtime_source());

    if active_decl_modules.is_empty() {
        return;
    }

    // 2. Emit `_StateBoot.server.luau` (loads server state modules & starts Heartbeat replication)
    let server_boot_path = out_dir
        .join(constants::SERVICE_SERVER_SCRIPT_SERVICE)
        .join(constants::ROGRID_SERVICE_FOLDER)
        .join(constants::GENERATED_STATE_SERVER_BOOT_FILE);
    emit_plan.insert(
        server_boot_path,
        build_server_boot(&active_decl_modules, is_multi_place),
    );

    // 3. Emit `_StateBoot.client.luau` (connects client sync listener & requests initial snapshot)
    let client_boot_path = out_dir
        .join(constants::SERVICE_STARTER_PLAYER)
        .join(constants::SERVICE_STARTER_PLAYER_SCRIPTS)
        .join(constants::ROGRID_SERVICE_FOLDER)
        .join(constants::GENERATED_STATE_CLIENT_BOOT_FILE);
    emit_plan.insert(client_boot_path, build_client_boot());
}

fn build_server_boot(active_modules: &[&ModuleIr], is_multi_place: bool) -> String {
    let mut out = String::from(luau::GENERATED_HEADER);
    out.push_str(&luau::runtime_require_line(
        constants::GENERATED_STATE_RUNTIME_MODULE,
    ));

    for module in active_modules {
        let req_expr = luau::server_module_instance_expr(module, is_multi_place);

        // Wrap each module require in `do ... end` to keep root-scope local usage O(1).
        out.push_str("do\n");
        out.push_str(&format!("\tlocal _ = require({req_expr})\n"));
        out.push_str("end\n\n");
    }

    out.push_str(&format!(
        "Runtime.{}()\n",
        constants::STATE_INTERNAL_START_SERVER
    ));
    out
}

fn build_client_boot() -> String {
    let mut out = String::from(luau::GENERATED_HEADER);
    out.push_str(&luau::runtime_require_line(
        constants::GENERATED_STATE_RUNTIME_MODULE,
    ));
    out.push_str(&format!(
        "Runtime.{}()\n",
        constants::STATE_INTERNAL_START_CLIENT
    ));
    out
}

fn state_runtime_source() -> String {
    let types_decl = stubs::rogrid_state_types_decl();
    format!(
        r##"{header}local Players = game:GetService("Players")
local ReplicatedStorage = game:GetService("{replicated_storage}")
local RunService = game:GetService("RunService")

{types_decl}
local DELETE_TOKEN = "{delete_token}"
local MAP_TAG = "{map_tag}"

type ViewerSet = {{
	showAll: boolean,
	players: {{ [Player]: boolean }},
	teams: {{ [Team]: boolean }},
	excludedPlayers: {{ [Player]: boolean }},
	excludedTeams: {{ [Team]: boolean }},
}}

type SingleSent = {{
	visible: boolean,
	snapshot: unknown,
}}

type KeyedSent = {{
	rows: {{ [unknown]: unknown }},
}}

type StoreRecord = {{
	name: string,
	kind: "global" | "player" | "dict",
	public: boolean,
	data: unknown,
	backing: {{ [unknown]: unknown }}?,
	template: unknown,
	globalViewers: ViewerSet?,
	keyViewers: {{ [unknown]: ViewerSet }}?,
	globalSent: {{ [Player]: SingleSent }}?,
	playerPrivateSent: {{ [Player]: SingleSent }}?,
	keyedSent: {{ [Player]: KeyedSent }}?,
}}

local State: {{ [string]: unknown }} = {{}}
local storesByName: {{ [string]: StoreRecord }} = {{}}
local storeByHandle: {{ [unknown]: StoreRecord }} = {{}}
local subscribedPlayers: {{ [Player]: boolean }} = {{}}
local serverStarted = false
local clientStarted = false

local function deepClone(value: unknown): unknown
	if typeof(value) == "buffer" then
		local src = value :: buffer
		local copy = buffer.create(buffer.len(src))
		buffer.copy(copy, 0, src)
		return copy
	end
	if typeof(value) ~= "table" then
		return value
	end
	local src = value :: {{ [unknown]: unknown }}
	local copy: {{ [unknown]: unknown }} = {{}}
	for k, v in src do
		copy[k] = deepClone(v)
	end
	return copy
end

local function deepFreeze(value: unknown): unknown
	if typeof(value) ~= "table" then
		return value
	end
	local tbl = value :: {{ [unknown]: unknown }}
	if table.isfrozen(tbl) then
		return tbl
	end
	for _, v in tbl do
		deepFreeze(v)
	end
	table.freeze(tbl)
	return tbl
end

local function valuesEqual(a: unknown, b: unknown): boolean
	if typeof(a) == "buffer" and typeof(b) == "buffer" then
		return buffer.tostring(a :: buffer) == buffer.tostring(b :: buffer)
	end
	if a == b then
		return true
	end
	return a ~= a and b ~= b
end

local function diffValue(prev: unknown, curr: unknown): (boolean, unknown)
	if typeof(prev) ~= "table" or typeof(curr) ~= "table" then
		if valuesEqual(prev, curr) then
			return false, nil
		end
		return true, deepClone(curr)
	end

	local prevTbl = prev :: {{ [unknown]: unknown }}
	local currTbl = curr :: {{ [unknown]: unknown }}
	local delta: {{ [unknown]: unknown }} = {{}}
	local changed = false

	for k, currVal in currTbl do
		local prevVal = prevTbl[k]
		if prevVal == nil then
			delta[k] = deepClone(currVal)
			changed = true
		else
			local subChanged, subDelta = diffValue(prevVal, currVal)
			if subChanged then
				delta[k] = subDelta
				changed = true
			end
		end
	end

	for k in prevTbl do
		if currTbl[k] == nil then
			delta[k] = DELETE_TOKEN
			changed = true
		end
	end

	if not changed then
		return false, nil
	end
	return true, delta
end

-- Roblox RemoteEvents only preserve string keys and contiguous 1..N integer keys.
-- Any table with non-string keys (Player, Team) or sparse numeric keys is encoded as
-- a contiguous list of `{{ key, value }}` pairs so keys arrive intact on the client.
local function needsTaggedMap(tbl: {{ [unknown]: unknown }}): boolean
	local hasString = false
	local hasNumber = false
	local numCount = 0
	local maxNum = 0

	for k in tbl do
		local kt = typeof(k)
		if kt == "string" then
			hasString = true
		elseif kt == "number" then
			local n = k :: number
			if n < 1 or n ~= n or n == math.huge or math.floor(n) ~= n then
				return true
			end
			hasNumber = true
			numCount += 1
			if n > maxNum then
				maxNum = n
			end
		else
			return true
		end
	end

	if hasString and hasNumber then
		return true
	end
	if hasNumber and numCount ~= maxNum then
		return true
	end
	return false
end

local function encodeWire(value: unknown): unknown
	if typeof(value) ~= "table" then
		return value
	end
	local tbl = value :: {{ [unknown]: unknown }}
	if needsTaggedMap(tbl) then
		local entries: {{ {{ unknown }} }} = {{}}
		for k, v in tbl do
			table.insert(entries, {{ k, encodeWire(v) }})
		end
		return {{
			[MAP_TAG] = true,
			entries = entries,
		}}
	end
	local out: {{ [unknown]: unknown }} = {{}}
	for k, v in tbl do
		out[k] = encodeWire(v)
	end
	return out
end

local function decodeWire(value: unknown): unknown
	if typeof(value) ~= "table" then
		return value
	end
	local tbl = value :: {{ [unknown]: unknown }}
	if tbl[MAP_TAG] == true and typeof(tbl.entries) == "table" then
		local out: {{ [unknown]: unknown }} = {{}}
		for _, pair in tbl.entries :: {{ {{ unknown }} }} do
			out[pair[1]] = decodeWire(pair[2])
		end
		return out
	end
	local out: {{ [unknown]: unknown }} = {{}}
	for k, v in tbl do
		out[k] = decodeWire(v)
	end
	return out
end

local function applyPatch(prev: unknown, patch: unknown): unknown
	if patch == DELETE_TOKEN then
		return nil
	end
	if typeof(patch) ~= "table" then
		return patch
	end

	local patchTbl = patch :: {{ [unknown]: unknown }}
	local nextTbl: {{ [unknown]: unknown }} = {{}}
	if typeof(prev) == "table" then
		for k, v in prev :: {{ [unknown]: unknown }} do
			nextTbl[k] = v
		end
	end

	for k, patchVal in patchTbl do
		if patchVal == DELETE_TOKEN then
			nextTbl[k] = nil
		else
			nextTbl[k] = applyPatch(nextTbl[k], patchVal)
		end
	end

	return deepFreeze(nextTbl)
end

local function makeViewerSet(defaultShowAll: boolean): ViewerSet
	return {{
		showAll = defaultShowAll,
		players = {{}},
		teams = {{}},
		excludedPlayers = {{}},
		excludedTeams = {{}},
	}}
end

local function canView(viewers: ViewerSet, player: Player): boolean
	local team = player.Team
	if team ~= nil and viewers.teams[team] then
		return true
	end
	if viewers.players[player] then
		return true
	end
	if not viewers.showAll then
		return false
	end
	if viewers.excludedPlayers[player] then
		return false
	end
	if team ~= nil and viewers.excludedTeams[team] then
		return false
	end
	return true
end

local function setPlayerAccess(viewers: ViewerSet, player: Player, allow: boolean)
	if allow then
		viewers.players[player] = true
		viewers.excludedPlayers[player] = nil
	else
		viewers.players[player] = nil
		if viewers.showAll then
			viewers.excludedPlayers[player] = true
		end
	end
end

local function applyViewerChange(viewers: ViewerSet, target: ViewerTarget, allow: boolean)
	if typeof(target) == "Instance" then
		if target:IsA("Player") then
			setPlayerAccess(viewers, target, allow)
		elseif target:IsA("Team") then
			if allow then
				viewers.teams[target] = true
				viewers.excludedTeams[target] = nil
			else
				viewers.teams[target] = nil
				if viewers.showAll then
					viewers.excludedTeams[target] = true
				end
			end
		else
			error("RoGrid: state viewer target must be a Player, {{ Player }}, or Team")
		end
	elseif typeof(target) == "table" then
		for _, item in target :: {{ Player }} do
			if typeof(item) == "Instance" and item:IsA("Player") then
				setPlayerAccess(viewers, item, allow)
			else
				error("RoGrid: state viewer list must contain Player instances")
			end
		end
	else
		error("RoGrid: state viewer target must be a Player, {{ Player }}, or Team")
	end
end

local function getRemotesFolder(): Folder
	local existing = ReplicatedStorage:FindFirstChild("{remotes_folder}")
	if existing and existing:IsA("Folder") then
		return existing
	end
	if RunService:IsServer() then
		local folder = Instance.new("Folder")
		folder.Name = "{remotes_folder}"
		folder.Parent = ReplicatedStorage
		return folder
	end
	local waited = ReplicatedStorage:WaitForChild("{remotes_folder}")
	assert(waited:IsA("Folder"), "RoGrid: expected {remotes_folder} to be a Folder")
	return waited
end

local function ensureStateRemote(): RemoteEvent
	local folder = getRemotesFolder()
	local existing = folder:FindFirstChild("{state_remote}")
	if existing and existing:IsA("RemoteEvent") then
		return existing
	end
	if RunService:IsServer() then
		local ev = Instance.new("RemoteEvent")
		ev.Name = "{state_remote}"
		ev.Parent = folder
		return ev
	end
	local waited = folder:WaitForChild("{state_remote}")
	assert(waited:IsA("RemoteEvent"), "RoGrid: expected RemoteEvent for {state_remote}")
	return waited
end

local function initPlayerRows(store: StoreRecord, player: Player)
	if store.kind ~= "player" or store.template == nil then
		return
	end
	local rows = store.data :: {{ [Player]: unknown }}
	if rows[player] == nil then
		rows[player] = deepClone(store.template)
	end
end

local function assertServer(methodName: string)
	if not RunService:IsServer() then
		error("RoGrid: `State." .. methodName .. "` can only be called on the server")
	end
end

local function registerStore(store: StoreRecord, handle: unknown)
	if storesByName[store.name] ~= nil then
		error("RoGrid: duplicate state `" .. store.name .. "`")
	end
	storesByName[store.name] = store
	storeByHandle[handle] = store
	State[store.name] = handle
end

local function {global}<T>(name: string, ...: unknown): T
	assertServer("{global}")
	local argCount = select("#", ...)
	local isPrivate = false
	local initial: unknown = nil
	if argCount >= 2 then
		local firstArg: unknown = select(1, ...)
		local opts = firstArg :: GlobalOptions
		isPrivate = opts.{private} == true
		initial = select(2, ...)
	elseif argCount == 1 then
		initial = select(1, ...)
	end

	if typeof(initial) ~= "table" then
		error("RoGrid: `State.{global}` requires an initial table for `" .. name .. "`")
	end

	local data = deepClone(initial)
	local store: StoreRecord = {{
		name = name,
		kind = "global",
		public = not isPrivate,
		data = data,
		backing = nil,
		template = nil,
		globalViewers = makeViewerSet(not isPrivate),
		keyViewers = nil,
		globalSent = {{}},
		playerPrivateSent = nil,
		keyedSent = nil,
	}}
	registerStore(store, data)
	return data :: T
end

local function {player}<T>(name: string, ...: unknown): {{ [Player]: T }}
	assertServer("{player}")
	local argCount = select("#", ...)
	local isPublic = false
	local template: unknown = nil
	if argCount >= 2 then
		local firstArg: unknown = select(1, ...)
		local opts = firstArg :: PublicOptions
		isPublic = opts.{public} == true
		template = select(2, ...)
	elseif argCount == 1 then
		template = select(1, ...)
	end

	local rows: {{ [Player]: unknown }} = {{}}
	local store: StoreRecord = {{
		name = name,
		kind = "player",
		public = isPublic,
		data = rows,
		backing = (rows :: unknown) :: {{ [unknown]: unknown }},
		template = if template ~= nil then deepClone(template) else nil,
		globalViewers = nil,
		keyViewers = nil,
		globalSent = nil,
		playerPrivateSent = if isPublic then nil else {{}},
		keyedSent = if isPublic then {{}} else nil,
	}}
	registerStore(store, rows)

	for _, existingPlayer in Players:GetPlayers() do
		initPlayerRows(store, existingPlayer)
	end

	return (rows :: unknown) :: {{ [Player]: T }}
end

local function {dict}<V>(name: string, ...: unknown): {{ [string]: V }}
	assertServer("{dict}")
	local argCount = select("#", ...)
	local isPublic = false
	if argCount >= 2 then
		local firstArg: unknown = select(1, ...)
		local opts = firstArg :: PublicOptions
		isPublic = opts.{public} == true
	end

	local backing: {{ [unknown]: unknown }} = {{}}
	local keyViewers: {{ [unknown]: ViewerSet }} = {{}}

	-- Thin proxy clears viewers immediately when `dict[key] = nil`, preventing
	-- same-frame delete + recreate from leaking access to previous viewers.
	local proxy = setmetatable({{}}, {{
		__index = function(_self: unknown, key: unknown): unknown
			return backing[key]
		end,
		__newindex = function(_self: unknown, key: unknown, value: unknown)
			backing[key] = value
			if value == nil then
				keyViewers[key] = nil
			end
		end,
		__iter = function(): (typeof(next), {{ [unknown]: unknown }})
			return next, backing
		end,
		__len = function(): number
			return #backing
		end,
	}})

	local store: StoreRecord = {{
		name = name,
		kind = "dict",
		public = isPublic,
		data = proxy,
		backing = backing,
		template = nil,
		globalViewers = nil,
		keyViewers = keyViewers,
		globalSent = nil,
		playerPrivateSent = nil,
		keyedSent = {{}},
	}}
	registerStore(store, proxy)
	return (proxy :: unknown) :: {{ [string]: V }}
end

local function getStoreForVisibility(handle: unknown, methodName: string): StoreRecord
	local store = storeByHandle[handle]
	if store == nil then
		error("RoGrid: `State." .. methodName .. "` received an unknown state handle")
	end
	return store
end

local function setVisibility(
	handle: unknown,
	second: ViewerTarget | DictKey,
	third: ViewerTarget?,
	allow: boolean,
	methodName: string
)
	assertServer(methodName)
	local store = getStoreForVisibility(handle, methodName)
	if store.kind == "global" then
		if third ~= nil then
			error("RoGrid: `State." .. methodName .. "` on a global state takes `(store, target)` without a key")
		end
		local viewers = store.globalViewers
		assert(viewers ~= nil, "RoGrid: missing global viewers")
		applyViewerChange(viewers, second :: ViewerTarget, allow)
	elseif store.kind == "dict" then
		if third == nil then
			error("RoGrid: `State." .. methodName .. "` on a dict requires `(dict, key, target)`")
		end
		local map = store.keyViewers
		assert(map ~= nil, "RoGrid: missing dict key viewers")
		local viewers = map[second]
		if viewers == nil then
			if not allow and not store.public then
				return
			end
			viewers = makeViewerSet(store.public)
			map[second] = viewers
		end
		applyViewerChange(viewers, third, allow)
	else
		error("RoGrid: `State." .. methodName .. "` only supports `global` and `dict` states")
	end
end

local function setVisibilityAll(handle: unknown, key: DictKey?, allow: boolean, methodName: string)
	assertServer(methodName)
	local store = getStoreForVisibility(handle, methodName)
	if store.kind == "global" then
		if key ~= nil then
			error("RoGrid: `State." .. methodName .. "` on a global state takes `(store)` without a key")
		end
		local viewers = store.globalViewers
		assert(viewers ~= nil, "RoGrid: missing global viewers")
		viewers.showAll = allow
		table.clear(viewers.excludedPlayers)
		table.clear(viewers.excludedTeams)
		if not allow then
			table.clear(viewers.players)
			table.clear(viewers.teams)
		end
	elseif store.kind == "dict" then
		if key == nil then
			error("RoGrid: `State." .. methodName .. "` on a dict requires `(dict, key)`")
		end
		local map = store.keyViewers
		assert(map ~= nil, "RoGrid: missing dict key viewers")
		if allow then
			local viewers = map[key]
			if viewers == nil then
				viewers = makeViewerSet(true)
				map[key] = viewers
			else
				viewers.showAll = true
				table.clear(viewers.excludedPlayers)
				table.clear(viewers.excludedTeams)
			end
		else
			map[key] = makeViewerSet(false)
		end
	else
		error("RoGrid: `State." .. methodName .. "` only supports `global` and `dict` states")
	end
end

local function {show}(store: unknown, second: ViewerTarget | DictKey, third: ViewerTarget?)
	setVisibility(store, second, third, true, "{show}")
end

local function {hide}(store: unknown, second: ViewerTarget | DictKey, third: ViewerTarget?)
	setVisibility(store, second, third, false, "{hide}")
end

local function {show_all}(store: unknown, key: DictKey?)
	setVisibilityAll(store, key, true, "{show_all}")
end

local function {hide_all}(store: unknown, key: DictKey?)
	setVisibilityAll(store, key, false, "{hide_all}")
end

local function diffSingleStore(
	sentMap: {{ [Player]: SingleSent }},
	player: Player,
	visible: boolean,
	current: unknown
): (boolean, unknown)
	local sent = sentMap[player]
	if visible then
		if sent == nil or not sent.visible then
			local snap = deepClone(current)
			sentMap[player] = {{ visible = true, snapshot = snap }}
			return true, snap
		end
		local changed, delta = diffValue(sent.snapshot, current)
		if changed then
			sent.snapshot = deepClone(current)
			return true, delta
		end
		return false, nil
	end

	if sent ~= nil and sent.visible then
		sent.visible = false
		sent.snapshot = nil
		return true, DELETE_TOKEN
	end
	if sent == nil then
		sentMap[player] = {{ visible = false, snapshot = nil }}
	end
	return false, nil
end

local function collectPlayerDelta(player: Player): {{ [string]: unknown }}?
	local packet: {{ [string]: unknown }}? = nil

	for name, store in storesByName do
		if store.kind == "global" then
			local viewers = store.globalViewers
			local sentMap = store.globalSent
			assert(viewers ~= nil and sentMap ~= nil, "RoGrid: invalid global store")

			local changed, payload = diffSingleStore(sentMap, player, canView(viewers, player), store.data)
			if changed then
				if packet == nil then
					packet = {{}}
				end
				(packet :: {{ [string]: unknown }})[name] = payload
			end
		elseif store.kind == "player" and not store.public then
			local rows = store.data :: {{ [Player]: unknown }}
			local sentMap = store.playerPrivateSent
			assert(sentMap ~= nil, "RoGrid: invalid private player store")

			local current = rows[player]
			local changed, payload = diffSingleStore(sentMap, player, current ~= nil, current)
			if changed then
				if packet == nil then
					packet = {{}}
				end
				(packet :: {{ [string]: unknown }})[name] = payload
			end
		else
			-- Public player store or dict store (keyed collection on client)
			local backing = store.backing
			local sentMap = store.keyedSent
			assert(backing ~= nil and sentMap ~= nil, "RoGrid: invalid keyed store")

			local existingSent = sentMap[player]
			local isFirstSync = existingSent == nil
			local entry: KeyedSent
			if existingSent == nil then
				entry = {{ rows = {{}} }}
				sentMap[player] = entry
			else
				entry = existingSent
			end

			local keyedDelta: {{ [unknown]: unknown }} = {{}}
			local hasKeyedChange = isFirstSync

			for key, currVal in backing do
				local visible = store.public
				if store.keyViewers ~= nil then
					local kv = store.keyViewers[key]
					if kv ~= nil then
						visible = canView(kv, player)
					end
				end

				local prevVal = entry.rows[key]
				if visible then
					if prevVal == nil then
						local snap = deepClone(currVal)
						entry.rows[key] = snap
						keyedDelta[key] = snap
						hasKeyedChange = true
					else
						local changed, delta = diffValue(prevVal, currVal)
						if changed then
							entry.rows[key] = deepClone(currVal)
							keyedDelta[key] = delta
							hasKeyedChange = true
						end
					end
				elseif prevVal ~= nil then
					entry.rows[key] = nil
					keyedDelta[key] = DELETE_TOKEN
					hasKeyedChange = true
				end
			end

			for key in entry.rows do
				if backing[key] == nil then
					entry.rows[key] = nil
					keyedDelta[key] = DELETE_TOKEN
					hasKeyedChange = true
				end
			end

			if hasKeyedChange then
				if packet == nil then
					packet = {{}}
				end
				(packet :: {{ [string]: unknown }})[name] = keyedDelta
			end
		end
	end

	return packet
end

local function flushReplication(remote: RemoteEvent)
	for player in subscribedPlayers do
		if player.Parent == nil then
			subscribedPlayers[player] = nil
		else
			local packet = collectPlayerDelta(player)
			if packet ~= nil then
				remote:FireClient(player, encodeWire(packet))
			end
		end
	end
end

local function cleanupPlayer(player: Player)
	subscribedPlayers[player] = nil
	for _, store in storesByName do
		if store.globalViewers ~= nil then
			store.globalViewers.players[player] = nil
			store.globalViewers.excludedPlayers[player] = nil
		end
		if store.keyViewers ~= nil then
			for _, kv in store.keyViewers do
				kv.players[player] = nil
				kv.excludedPlayers[player] = nil
			end
		end
		if store.globalSent ~= nil then
			store.globalSent[player] = nil
		end
		if store.playerPrivateSent ~= nil then
			store.playerPrivateSent[player] = nil
		end
		if store.keyedSent ~= nil then
			store.keyedSent[player] = nil
		end
	end

	-- Defer clearing `rows[player]` until after all synchronous `PlayerRemoving`
	-- listeners run so user DataStore save hooks can safely read player state first.
	task.defer(function()
		for _, store in storesByName do
			if store.kind == "player" then
				local rows = store.data :: {{ [Player]: unknown }}
				rows[player] = nil
			end
		end
	end)
end

local function startServer()
	if serverStarted or not RunService:IsServer() then
		return
	end
	serverStarted = true

	local remote = ensureStateRemote()

	Players.PlayerAdded:Connect(function(player: Player)
		for _, store in storesByName do
			initPlayerRows(store, player)
		end
	end)

	-- Backfill any players who joined while server modules were loading.
	for _, existingPlayer in Players:GetPlayers() do
		for _, store in storesByName do
			initPlayerRows(store, existingPlayer)
		end
	end

	Players.PlayerRemoving:Connect(cleanupPlayer)

	remote.OnServerEvent:Connect(function(player: Player)
		if subscribedPlayers[player] then
			return
		end
		subscribedPlayers[player] = true
		for _, store in storesByName do
			initPlayerRows(store, player)
		end
		local initialPacket = collectPlayerDelta(player)
		if initialPacket ~= nil then
			remote:FireClient(player, encodeWire(initialPacket))
		end
	end)

	RunService.Heartbeat:Connect(function()
		flushReplication(remote)
	end)
end

local function startClient()
	if clientStarted or not RunService:IsClient() then
		return
	end
	clientStarted = true

	local remote = ensureStateRemote()

	remote.OnClientEvent:Connect(function(rawPacket: unknown)
		local decoded = decodeWire(rawPacket)
		if typeof(decoded) ~= "table" then
			return
		end
		for name, patch in decoded :: {{ [string]: unknown }} do
			if typeof(name) == "string" then
				State[name] = applyPatch(State[name], patch)
			end
		end
	end)

	remote:FireServer()
end

State.{global} = ({global} :: unknown) :: {global_sig}
State.{player} = ({player} :: unknown) :: {player_sig}
State.{dict} = ({dict} :: unknown) :: {dict_sig}
State.{show} = ({show} :: unknown) :: {show_sig}
State.{show_all} = ({show_all} :: unknown) :: {show_all_sig}
State.{hide} = ({hide} :: unknown) :: {show_sig}
State.{hide_all} = ({hide_all} :: unknown) :: {show_all_sig}
State.{start_server} = startServer
State.{start_client} = startClient

return State
"##,
        header = luau::GENERATED_HEADER,
        replicated_storage = constants::SERVICE_REPLICATED_STORAGE,
        delete_token = constants::STATE_DELETE_TOKEN,
        map_tag = constants::STATE_MAP_TAG,
        remotes_folder = constants::ROBLOX_REMOTES_FOLDER,
        state_remote = constants::ROBLOX_STATE_REMOTE,
        global = constants::STATE_METHOD_GLOBAL,
        player = constants::STATE_METHOD_PLAYER,
        dict = constants::STATE_METHOD_DICT,
        show = constants::STATE_METHOD_SHOW,
        show_all = constants::STATE_METHOD_SHOW_ALL,
        hide = constants::STATE_METHOD_HIDE,
        hide_all = constants::STATE_METHOD_HIDE_ALL,
        private = constants::STATE_OPT_PRIVATE,
        public = constants::STATE_OPT_PUBLIC,
        start_server = constants::STATE_INTERNAL_START_SERVER,
        start_client = constants::STATE_INTERNAL_START_CLIENT,
        global_sig = stubs::global_signature(),
        player_sig = stubs::player_signature(),
        dict_sig = stubs::dict_signature(),
        show_sig = stubs::show_hide_signature(),
        show_all_sig = stubs::show_hide_all_signature(),
    )
}
