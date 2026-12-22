use std::path::{Path, PathBuf};

use crate::compiler::diagnostics::Diagnostics;
use crate::compiler::features::net::ir::{
    EndpointDirection, EndpointKind, LuauType, NetIr, NetModuleIr,
};
use crate::compiler::features::net::{stubs, types, validators};
use crate::compiler::ir::{EmitPlan, ModuleIr, ProjectIr};
use crate::compiler::layout::{logical_key, path_segments, service_subpath};
use crate::compiler::luau;
use crate::constants;

pub fn generate(project: &ProjectIr, emit_plan: &mut EmitPlan, _diagnostics: &mut Diagnostics) {
    let Some(net_ir) = project.features.get::<NetIr>() else {
        return;
    };

    stubs::emit_stubs(project, net_ir, emit_plan);

    for target in project.config.place_targets() {
        emit_place_net_runtime(
            project,
            net_ir,
            &target.base_dir,
            target.place_name,
            emit_plan,
        );
    }
}

/// Shared Luau type declarations for `Check<A...>` and `RemoteOptions<A...>` used by both
/// `@rogrid` stubs and `_Runtime.luau`.
pub(crate) fn rogrid_remote_types_decl() -> String {
    format!(
        r#"export type Check<A...> = (A...) -> boolean

export type RemoteOptions<A...> = {{
	{unreliable}: boolean?,
	{await_opt}: boolean?,
	{check}: (Check<A...> | {{ Check<A...> }})?,
}}
"#,
        unreliable = constants::NET_OPT_UNRELIABLE,
        await_opt = constants::NET_OPT_AWAIT,
        check = constants::NET_OPT_CHECK,
    )
}

/// Shared strict Luau overload type for `rg.remote`.
pub(crate) fn remote_export_signature() -> &'static str {
    "(<A..., R...>(handler: (A...) -> R...) -> (A...) -> R...)\n\t\t& (<A..., R...>(options: RemoteOptions<A...>, handler: (A...) -> R...) -> (A...) -> R...)"
}

/// Resolves whether a net module path should be emitted as `<rel>/init.luau` (when another
/// net module sits underneath it) or `<rel>.luau`.
pub(crate) fn net_module_file_path(rel_path: &Path, all_paths: &[&Path]) -> PathBuf {
    let has_child = all_paths
        .iter()
        .any(|other| *other != rel_path && other.starts_with(rel_path));
    if has_child {
        rel_path.join(constants::LUAU_INIT_FILE)
    } else {
        rel_path.with_extension(constants::LUAU_EXTENSION)
    }
}

fn emit_place_net_runtime(
    project: &ProjectIr,
    net_ir: &NetIr,
    base_dir: &Path,
    place_name: Option<&str>,
    emit_plan: &mut EmitPlan,
) {
    let is_multi_place = place_name.is_some();
    let out_dir = base_dir.join(constants::OUT_SUBDIR_NAME);

    let mut active_net_modules: Vec<(&ModuleIr, &NetModuleIr)> = Vec::new();
    for module in &project.modules {
        let Some(net_mod) = net_ir.modules.get(&module.relative_path) else {
            continue;
        };
        if !project.config.includes_scope(&module.scope, place_name) {
            continue;
        }
        active_net_modules.push((module, net_mod));
    }

    let has_rogrid_importer = net_ir
        .rogrid_importer_scopes
        .iter()
        .any(|scope| project.config.includes_scope(scope, place_name));

    if active_net_modules.is_empty() && !has_rogrid_importer {
        return;
    }

    // 1. Emit shared `_Runtime.luau` into ReplicatedStorage/RoGrid/_Runtime.luau
    let runtime_path = out_dir
        .join(constants::SERVICE_REPLICATED_STORAGE)
        .join(constants::ROGRID_SERVICE_FOLDER)
        .join(format!(
            "{}.{}",
            constants::GENERATED_RUNTIME_MODULE,
            constants::LUAU_EXTENSION
        ));
    emit_plan.insert(runtime_path, runtime_module_source());

    if active_net_modules.is_empty() {
        return;
    }

    // 2. Emit generated `_Net/<...>.luau` proxy modules
    let active_paths: Vec<&Path> = active_net_modules
        .iter()
        .map(|(_, net_mod)| net_mod.net_rel_path.as_path())
        .collect();

    for (_, net_mod) in &active_net_modules {
        let proxy_path = out_dir
            .join(constants::SERVICE_REPLICATED_STORAGE)
            .join(constants::ROGRID_SERVICE_FOLDER)
            .join(constants::GENERATED_NET_DIR)
            .join(net_module_file_path(&net_mod.net_rel_path, &active_paths));
        emit_plan.insert(proxy_path, build_proxy_module(net_mod));
    }

    // 3. Emit `_Boot.server.luau` (registers C->S handlers & pre-creates S->C remotes)
    let server_boot_path = out_dir
        .join(constants::SERVICE_SERVER_SCRIPT_SERVICE)
        .join(constants::ROGRID_SERVICE_FOLDER)
        .join(constants::GENERATED_SERVER_BOOT_FILE);
    emit_plan.insert(
        server_boot_path,
        build_server_boot(&active_net_modules, project, net_ir, is_multi_place),
    );

    // 4. Emit `_Boot.client.luau` only when this place actually has S->C endpoints
    let has_any_s2c = active_net_modules.iter().any(|(_, net_mod)| {
        net_mod
            .endpoints
            .iter()
            .any(|ep| ep.direction == EndpointDirection::ServerToClient)
    });
    if has_any_s2c {
        let client_boot_path = out_dir
            .join(constants::SERVICE_STARTER_PLAYER)
            .join(constants::SERVICE_STARTER_PLAYER_SCRIPTS)
            .join(constants::ROGRID_SERVICE_FOLDER)
            .join(constants::GENERATED_CLIENT_BOOT_FILE);
        emit_plan.insert(
            client_boot_path,
            build_client_boot(&active_net_modules, is_multi_place),
        );
    }
}

fn runtime_require_line() -> String {
    let expr = luau::service_instance_expr(
        constants::SERVICE_REPLICATED_STORAGE,
        &[constants::GENERATED_RUNTIME_MODULE.to_string()],
    );
    format!("local Runtime = require({expr})\n\n")
}

fn endpoint_wire_id(net_mod: &NetModuleIr, ep_name: &str) -> String {
    format!("{}:{}", net_mod.net_specifier, ep_name)
}

fn build_proxy_module(net_mod: &NetModuleIr) -> String {
    let mut out = String::from(luau::GENERATED_HEADER);
    out.push_str(&runtime_require_line());
    out.push_str("local Net = {}\n\n");

    for ep in &net_mod.endpoints {
        let id = luau::escape_string(&endpoint_wire_id(net_mod, &ep.name));
        let mut target = String::from("Net");
        luau::append_index(&mut target, &ep.name);

        match ep.direction {
            EndpointDirection::ClientToServer => match ep.kind() {
                EndpointKind::Request => {
                    out.push_str(&format!(
                        "{target} = Runtime.makeServerRequestCaller(\"{id}\")\n"
                    ));
                }
                EndpointKind::Event => {
                    out.push_str(&format!(
                        "{target} = Runtime.makeServerEventCaller(\"{id}\", {})\n",
                        ep.options.unreliable
                    ));
                }
            },
            EndpointDirection::ServerToClient => {
                out.push_str(&format!(
                    "{target} = Runtime.makeClientEventProxy(\"{id}\", {})\n",
                    ep.options.unreliable
                ));
            }
        }
    }

    out.push_str("\nreturn Net\n");
    out
}

fn build_server_boot(
    active_modules: &[(&ModuleIr, &NetModuleIr)],
    project: &ProjectIr,
    net_ir: &NetIr,
    is_multi_place: bool,
) -> String {
    let mut out = String::from(luau::GENERATED_HEADER);
    out.push_str(&runtime_require_line());

    for (module, net_mod) in active_modules {
        let has_c2s = net_mod
            .endpoints
            .iter()
            .any(|ep| ep.direction == EndpointDirection::ClientToServer);
        let has_s2c = net_mod
            .endpoints
            .iter()
            .any(|ep| ep.direction == EndpointDirection::ServerToClient);

        if has_c2s {
            let subpath = service_subpath(module, is_multi_place);
            let logical = logical_key(&subpath);
            let segments = path_segments(&logical);
            let req_expr =
                luau::service_instance_expr(constants::SERVICE_SERVER_SCRIPT_SERVICE, &segments);

            // Wrap each module in `do ... end` so root-scope local usage stays O(1)
            // and never hits Luau's 200-local-variable limit.
            out.push_str("do\n");
            out.push_str(&format!("\tlocal _m = require({req_expr})\n"));

            for ep in &net_mod.endpoints {
                if ep.direction != EndpointDirection::ClientToServer {
                    continue;
                }

                let id = luau::escape_string(&endpoint_wire_id(net_mod, &ep.name));
                let sig = types::resolve_endpoint_signature(ep, module, project, net_ir);
                let param_types: Vec<LuauType> =
                    sig.payload_params.into_iter().map(|(_, ty)| ty).collect();
                let validator_src = validators::generate_args_validator(&param_types);

                let mut handler_expr = String::from("_m");
                luau::append_index(&mut handler_expr, &ep.name);

                match ep.kind() {
                    EndpointKind::Request => {
                        out.push_str(&format!(
                            "\tRuntime.registerServerRequest(\"{id}\", {validator_src}, {handler_expr})\n"
                        ));
                    }
                    EndpointKind::Event => {
                        out.push_str(&format!(
                            "\tRuntime.registerServerEvent(\"{id}\", {}, {validator_src}, {handler_expr})\n",
                            ep.options.unreliable
                        ));
                    }
                }
            }
            out.push_str("end\n\n");
        }

        if has_s2c {
            // Pre-create S->C remote instances on server startup so clients never stall waiting.
            for ep in &net_mod.endpoints {
                if ep.direction != EndpointDirection::ServerToClient {
                    continue;
                }
                let id = luau::escape_string(&endpoint_wire_id(net_mod, &ep.name));
                out.push_str(&format!(
                    "Runtime.ensureEvent(\"{id}\", {})\n",
                    ep.options.unreliable
                ));
            }
            out.push('\n');
        }
    }

    out
}

fn build_client_boot(active_modules: &[(&ModuleIr, &NetModuleIr)], is_multi_place: bool) -> String {
    let mut out = String::from(luau::GENERATED_HEADER);
    out.push_str(&runtime_require_line());

    for (module, net_mod) in active_modules {
        let has_s2c = net_mod
            .endpoints
            .iter()
            .any(|ep| ep.direction == EndpointDirection::ServerToClient);
        if !has_s2c {
            continue;
        }

        let subpath = service_subpath(module, is_multi_place);
        let logical = logical_key(&subpath);
        let segments = path_segments(&logical);

        // `_Boot.client.luau` sits inside `StarterPlayerScripts/RoGrid/`, so Luau
        // require-by-string (`require("./...")`) resolves sibling/nested client modules
        // with full `--!strict` types.
        let req_expr = if segments.is_empty() {
            "script.Parent".to_string()
        } else {
            format!("\"./{}\"", luau::escape_string(&segments.join("/")))
        };

        out.push_str("do\n");
        out.push_str(&format!("\tlocal _m = require({req_expr})\n"));
        for ep in &net_mod.endpoints {
            if ep.direction != EndpointDirection::ServerToClient {
                continue;
            }
            let id = luau::escape_string(&endpoint_wire_id(net_mod, &ep.name));
            let mut handler_expr = String::from("_m");
            luau::append_index(&mut handler_expr, &ep.name);
            out.push_str(&format!(
                "\tRuntime.registerClientEvent(\"{id}\", {}, {handler_expr})\n",
                ep.options.unreliable
            ));
        }
        out.push_str("end\n\n");
    }

    out
}

fn runtime_module_source() -> String {
    let types_decl = rogrid_remote_types_decl();
    let remote_sig = remote_export_signature();
    format!(
        r#"{header}local Players = game:GetService("Players")
local ReplicatedStorage = game:GetService("{replicated_storage}")
local RunService = game:GetService("RunService")

{types_decl}
export type PlayerTarget = Player | {{ Player }}

type RuntimeCheckFn = (...unknown) -> boolean
type ErasedServerEventHandler = (Player, ...unknown) -> ()
type ErasedServerRequestHandler = (Player, ...unknown) -> ...unknown
type ErasedClientEventHandler = (...unknown) -> ()

local handlerChecks: {{ [unknown]: {{ RuntimeCheckFn }} }} = {{}}

local function normalizeChecks(checkOpt: unknown): {{ RuntimeCheckFn }}?
	if typeof(checkOpt) == "function" then
		return {{ checkOpt :: RuntimeCheckFn }}
	elseif typeof(checkOpt) == "table" then
		local tbl = checkOpt :: {{ [unknown]: unknown }}
		local list: {{ RuntimeCheckFn }} = {{}}
		local count = 0
		for _ in tbl do
			count += 1
		end
		for i = 1, count do
			local fn = tbl[i]
			if typeof(fn) ~= "function" then
				error("RoGrid: `{check}` table must be a list of functions")
			end
			table.insert(list, fn :: RuntimeCheckFn)
		end
		return list
	elseif checkOpt ~= nil then
		error("RoGrid: `{check}` must be a function or list of functions")
	end
	return nil
end

local function runChecks(checks: {{ RuntimeCheckFn }}?, player: Player, ...: unknown): boolean
	if checks == nil then
		return true
	end
	for _, checkFn in checks do
		if not checkFn(player, ...) then
			return false
		end
	end
	return true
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

local function ensureEvent(id: string, unreliable: boolean): BaseRemoteEvent
	local folder = getRemotesFolder()
	local existing = folder:FindFirstChild(id)
	if existing and existing:IsA("BaseRemoteEvent") then
		return existing
	end
	if RunService:IsServer() then
		local inst: BaseRemoteEvent = if unreliable
			then Instance.new("UnreliableRemoteEvent")
			else Instance.new("RemoteEvent")
		inst.Name = id
		inst.Parent = folder
		return inst
	end
	local waited = folder:WaitForChild(id)
	assert(waited:IsA("BaseRemoteEvent"), "RoGrid: expected BaseRemoteEvent for " .. id)
	return waited
end

local function ensureFunction(id: string): RemoteFunction
	local folder = getRemotesFolder()
	local existing = folder:FindFirstChild(id)
	if existing and existing:IsA("RemoteFunction") then
		return existing
	end
	if RunService:IsServer() then
		local inst = Instance.new("RemoteFunction")
		inst.Name = id
		inst.Parent = folder
		return inst
	end
	local waited = folder:WaitForChild(id)
	assert(waited:IsA("RemoteFunction"), "RoGrid: expected RemoteFunction for " .. id)
	return waited
end

local function {remote}<A..., R...>(
	first: ((A...) -> R...) | RemoteOptions<A...>,
	second: ((A...) -> R...)?
): (A...) -> R...
	if second ~= nil then
		local opts = first :: RemoteOptions<A...>
		local checks = normalizeChecks(opts.{check})
		if checks ~= nil and #checks > 0 then
			handlerChecks[second] = checks
		end
		return second
	end
	return first :: (A...) -> R...
end

local function registerServerEvent<A...>(
	id: string,
	unreliable: boolean,
	validator: (...unknown) -> boolean,
	handler: (Player, A...) -> ()
)
	local ev = ensureEvent(id, unreliable)
	local checks = handlerChecks[handler]
	local erasedHandler = (handler :: unknown) :: ErasedServerEventHandler
	local function onEvent(player: Player, ...: unknown)
		if not validator(...) then
			return
		end
		if not runChecks(checks, player, ...) then
			return
		end
		erasedHandler(player, ...)
	end
	if ev:IsA("UnreliableRemoteEvent") then
		ev.OnServerEvent:Connect(onEvent)
	elseif ev:IsA("RemoteEvent") then
		ev.OnServerEvent:Connect(onEvent)
	end
end

local function registerServerRequest<A..., R...>(
	id: string,
	validator: (...unknown) -> boolean,
	handler: (Player, A...) -> R...
)
	local fn = ensureFunction(id)
	local checks = handlerChecks[handler]
	local erasedHandler = (handler :: unknown) :: ErasedServerRequestHandler
	fn.OnServerInvoke = function(player: Player, ...: unknown): ...unknown
		if not validator(...) then
			error("RoGrid: invalid arguments for " .. id)
		end
		if not runChecks(checks, player, ...) then
			error("RoGrid: check failed for " .. id)
		end
		return erasedHandler(player, ...)
	end
end

local function registerClientEvent<A...>(
	id: string,
	unreliable: boolean,
	handler: (A...) -> ()
)
	local ev = ensureEvent(id, unreliable)
	local erasedHandler = (handler :: unknown) :: ErasedClientEventHandler
	if ev:IsA("UnreliableRemoteEvent") then
		ev.OnClientEvent:Connect(erasedHandler)
	elseif ev:IsA("RemoteEvent") then
		ev.OnClientEvent:Connect(erasedHandler)
	end
end

local function makeServerEventCaller(id: string, unreliable: boolean): (...unknown) -> ()
	local ev = ensureEvent(id, unreliable)
	return function(...: unknown)
		if ev:IsA("UnreliableRemoteEvent") then
			ev:FireServer(...)
		elseif ev:IsA("RemoteEvent") then
			ev:FireServer(...)
		end
	end
end

local function makeServerRequestCaller(id: string): (...unknown) -> ...unknown
	local fn = ensureFunction(id)
	return function(...: unknown): ...unknown
		return fn:InvokeServer(...)
	end
end

local function fireSingle(ev: BaseRemoteEvent, player: Player, ...: unknown)
	if ev:IsA("UnreliableRemoteEvent") then
		ev:FireClient(player, ...)
	elseif ev:IsA("RemoteEvent") then
		ev:FireClient(player, ...)
	end
end

local function makeClientEventProxy(id: string, unreliable: boolean)
	return {{
		fire = function(target: PlayerTarget, ...: unknown)
			local ev = ensureEvent(id, unreliable)
			if typeof(target) == "Instance" then
				fireSingle(ev, target, ...)
			else
				for _, player in target do
					fireSingle(ev, player, ...)
				end
			end
		end,
		fireAll = function(...: unknown)
			local ev = ensureEvent(id, unreliable)
			if ev:IsA("UnreliableRemoteEvent") then
				ev:FireAllClients(...)
			elseif ev:IsA("RemoteEvent") then
				ev:FireAllClients(...)
			end
		end,
		fireExcept = function(excluded: PlayerTarget, ...: unknown)
			local ev = ensureEvent(id, unreliable)
			local skip: {{ [Player]: boolean }} = {{}}
			if typeof(excluded) == "Instance" then
				skip[excluded] = true
			else
				for _, player in excluded do
					skip[player] = true
				end
			end
			for _, player in Players:GetPlayers() do
				if not skip[player] then
					fireSingle(ev, player, ...)
				end
			end
		end,
	}}
end

return {{
	{remote} = {remote} :: {remote_sig},
	ensureEvent = ensureEvent,
	registerServerEvent = registerServerEvent,
	registerServerRequest = registerServerRequest,
	registerClientEvent = registerClientEvent,
	makeServerEventCaller = makeServerEventCaller,
	makeServerRequestCaller = makeServerRequestCaller,
	makeClientEventProxy = makeClientEventProxy,
}}
"#,
        header = luau::GENERATED_HEADER,
        replicated_storage = constants::SERVICE_REPLICATED_STORAGE,
        check = constants::NET_OPT_CHECK,
        remote = constants::NET_METHOD_REMOTE,
        remotes_folder = constants::ROBLOX_REMOTES_FOLDER,
    )
}
