use std::path::Path;

use super::constants;
use crate::compiler::diagnostics::Diagnostics;
use crate::compiler::features::net::ir::{EndpointDirection, EndpointKind, NetIr, NetModuleIr};
use crate::compiler::features::net::{stubs, validators};
use crate::compiler::ir::{BootPhase, EmitMode, EmitPlan, ModuleIr, ProjectIr, Realm};
use crate::compiler::layout::{generated_module_file_path, instance_segments, realm_rogrid_dir};
use crate::compiler::luau;
use crate::compiler::types::LuauType;
use crate::constants as common;

pub fn generate(project: &ProjectIr, emit_plan: &mut EmitPlan, diagnostics: &mut Diagnostics) {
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
            diagnostics,
        );
    }
}

fn emit_place_net_runtime(
    project: &ProjectIr,
    net_ir: &NetIr,
    base_dir: &Path,
    place_name: Option<&str>,
    emit_plan: &mut EmitPlan,
    diagnostics: &mut Diagnostics,
) {
    let is_multi_place = place_name.is_some();
    let out_dir = base_dir.join(common::OUT_SUBDIR_NAME);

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

    let has_net_importer = net_ir
        .net_importer_scopes
        .iter()
        .any(|scope| project.config.includes_scope(scope, place_name));

    if active_net_modules.is_empty() && !has_net_importer {
        return;
    }

    // 1. Emit shared `_Flush.luau` and `_Runtime.luau` into ReplicatedStorage/RoGrid/
    let flush_path = crate::compiler::layout::generated_module_path(
        &out_dir,
        Realm::Shared,
        common::GENERATED_FLUSH_MODULE,
    );
    emit_plan.insert(flush_path, luau::FLUSH_RUNTIME_SOURCE);

    let runtime_path = crate::compiler::layout::generated_module_path(
        &out_dir,
        Realm::Shared,
        constants::GENERATED_RUNTIME_MODULE,
    );
    emit_plan.insert(runtime_path, runtime_module_source(project.emit_mode));

    if active_net_modules.is_empty() {
        return;
    }

    // 2. Emit generated `_Net/<...>.luau` proxy modules
    let active_paths: Vec<&Path> = active_net_modules
        .iter()
        .map(|(_, net_mod)| net_mod.net_rel_path.as_path())
        .collect();

    for (module, net_mod) in &active_net_modules {
        let proxy_path = realm_rogrid_dir(&out_dir, Realm::Shared)
            .join(constants::GENERATED_NET_DIR)
            .join(generated_module_file_path(
                &net_mod.net_rel_path,
                &active_paths,
            ));
        emit_plan.insert_checked(
            proxy_path,
            build_proxy_module(net_mod),
            Some(module.relative_path.clone()),
            diagnostics,
        );
    }

    // 3. Contribute to shared `_Boot.server.luau` (frame-1 remote pre-creation + C->S handlers)
    let server_boot_path =
        realm_rogrid_dir(&out_dir, Realm::Server).join(common::GENERATED_SERVER_BOOT_FILE);
    let (prepare_block, register_block) =
        build_server_boot_blocks(&active_net_modules, is_multi_place, project.emit_mode);
    if !prepare_block.is_empty() {
        emit_plan.add_boot_block(&server_boot_path, BootPhase::Prepare, prepare_block);
    }
    if !register_block.is_empty() {
        emit_plan.add_boot_block(server_boot_path, BootPhase::Modules, register_block);
    }

    // 4. Contribute to shared `_Boot.client.luau` only when this place actually has S->C endpoints
    let has_any_s2c = active_net_modules.iter().any(|(_, net_mod)| {
        net_mod
            .endpoints
            .iter()
            .any(|ep| ep.direction == EndpointDirection::ServerToClient)
    });
    if has_any_s2c {
        let client_boot_path =
            realm_rogrid_dir(&out_dir, Realm::Client).join(common::GENERATED_CLIENT_BOOT_FILE);
        emit_plan.add_boot_block(
            client_boot_path,
            BootPhase::Modules,
            build_client_boot_block(&active_net_modules, is_multi_place),
        );
    }
}

fn build_proxy_module(net_mod: &NetModuleIr) -> String {
    let mut out = String::from(luau::GENERATED_HEADER);
    out.push_str(&luau::runtime_require_line(
        constants::GENERATED_RUNTIME_MODULE,
    ));
    out.push_str(&stubs::render_net_module_type(net_mod));
    out.push_str("\nlocal Net: { [string]: unknown } = {}\n\n");

    for ep in &net_mod.endpoints {
        let id = luau::escape_string(&crate::compiler::schema::wire_id(
            &net_mod.net_specifier,
            &ep.name,
        ));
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

    out.push_str("\nreturn (Net :: unknown) :: NetModule\n");
    out
}

fn build_server_boot_blocks(
    active_modules: &[(&ModuleIr, &NetModuleIr)],
    is_multi_place: bool,
    mode: EmitMode,
) -> (String, String) {
    // Phase 1 (`Prepare`): pre-create all remote instances synchronously on frame 1
    // before any user server modules load so yielding startup never stalls remote discovery.
    let mut prepare = String::new();
    let mut precreated_any = false;
    for (_, net_mod) in active_modules {
        for ep in &net_mod.endpoints {
            if !precreated_any {
                prepare.push_str("do\n\t");
                prepare.push_str(
                    luau::runtime_require_line(constants::GENERATED_RUNTIME_MODULE).trim_end(),
                );
                prepare.push('\n');
                precreated_any = true;
            }
            let id = luau::escape_string(&crate::compiler::schema::wire_id(
                &net_mod.net_specifier,
                &ep.name,
            ));
            if mode == EmitMode::Dev
                && let Some(sig) = &ep.resolved
            {
                let names = sig
                    .payload_params
                    .iter()
                    .map(|(name, _)| format!("\"{}\"", luau::escape_string(name)))
                    .collect::<Vec<_>>()
                    .join(", ");
                prepare.push_str(&format!("\tif game:GetService(\"RunService\"):IsStudio() then Runtime.describe(\"{id}\", {{{names}}}) end\n"));
            }
            match (ep.direction, ep.kind()) {
                (EndpointDirection::ClientToServer, EndpointKind::Request) => {
                    prepare.push_str(&format!("\tRuntime.ensureRequest(\"{id}\")\n"));
                }
                _ => {
                    prepare.push_str(&format!(
                        "\tRuntime.ensureEvent(\"{id}\", {})\n",
                        ep.options.unreliable
                    ));
                }
            }
        }
    }
    if precreated_any {
        prepare.push_str("end\n");
    }

    // Phase 2 (`Modules`): register C->S handlers, spawning each user module independently
    // so a yielding or failing user module never stalls other modules' remotes.
    let mut registry = validators::ValidatorRegistry::new();
    registry.report_slot = mode == EmitMode::Dev;
    let mut registrations = String::new();

    for (module, net_mod) in active_modules {
        let has_c2s = net_mod
            .endpoints
            .iter()
            .any(|ep| ep.direction == EndpointDirection::ClientToServer);
        if !has_c2s {
            continue;
        }

        let req_expr = luau::server_module_instance_expr(module, is_multi_place);

        registrations.push_str("\ttask.spawn(function()\n");
        registrations.push_str(&format!("\t\tlocal _m = require({req_expr})\n"));

        for ep in &net_mod.endpoints {
            if ep.direction != EndpointDirection::ClientToServer {
                continue;
            }

            let id = luau::escape_string(&crate::compiler::schema::wire_id(
                &net_mod.net_specifier,
                &ep.name,
            ));
            let Some(sig) = &ep.resolved else {
                continue;
            };
            let param_types: Vec<LuauType> = sig
                .payload_params
                .iter()
                .map(|(_, ty)| ty.clone())
                .collect();
            let validator_src = registry.generate_args_validator(&param_types);

            let mut handler_expr = String::from("_m");
            luau::append_index(&mut handler_expr, &ep.name);

            match ep.kind() {
                EndpointKind::Request => {
                    registrations.push_str(&format!(
                        "\t\tRuntime.registerServerRequest(\"{id}\", {}, {validator_src}, {handler_expr})\n",
                        ep.options.min_checks
                    ));
                }
                EndpointKind::Event => {
                    registrations.push_str(&format!(
                        "\t\tRuntime.registerServerEvent(\"{id}\", {}, {}, {validator_src}, {handler_expr})\n",
                        ep.options.unreliable, ep.options.min_checks
                    ));
                }
            }
        }
        registrations.push_str("\tend)\n");
    }

    let mut register = String::new();
    if !registrations.is_empty() {
        register.push_str("do\n\t");
        register
            .push_str(luau::runtime_require_line(constants::GENERATED_RUNTIME_MODULE).trim_end());
        register.push('\n');
        let prelude = registry.emit_prelude();
        if !prelude.is_empty() {
            for line in prelude.lines() {
                if line.is_empty() {
                    register.push('\n');
                } else {
                    register.push('\t');
                    register.push_str(line);
                    register.push('\n');
                }
            }
        }
        register.push_str(&registrations);
        register.push_str("end\n");
    }

    (prepare, register)
}

fn build_client_boot_block(
    active_modules: &[(&ModuleIr, &NetModuleIr)],
    is_multi_place: bool,
) -> String {
    let mut out = String::from("do\n\t");
    out.push_str(luau::runtime_require_line(constants::GENERATED_RUNTIME_MODULE).trim_end());
    out.push('\n');

    for (module, net_mod) in active_modules {
        let has_s2c = net_mod
            .endpoints
            .iter()
            .any(|ep| ep.direction == EndpointDirection::ServerToClient);
        if !has_s2c {
            continue;
        }

        let segments = instance_segments(module, is_multi_place);

        // `_Boot.client.luau` sits inside `StarterPlayerScripts/RoGrid/`, so Luau
        // require-by-string (`require("./...")`) resolves sibling/nested client modules
        // with full `--!strict` types.
        let req_expr = if segments.is_empty() {
            "script.Parent".to_string()
        } else {
            format!("\"./{}\"", luau::escape_string(&segments.join("/")))
        };

        out.push_str("\ttask.spawn(function()\n");
        out.push_str(&format!("\t\tlocal _m = require({req_expr})\n"));
        for ep in &net_mod.endpoints {
            if ep.direction != EndpointDirection::ServerToClient {
                continue;
            }
            let id = luau::escape_string(&crate::compiler::schema::wire_id(
                &net_mod.net_specifier,
                &ep.name,
            ));
            let mut handler_expr = String::from("_m");
            luau::append_index(&mut handler_expr, &ep.name);
            out.push_str(&format!(
                "\t\tRuntime.registerClientEvent(\"{id}\", {}, {handler_expr})\n",
                ep.options.unreliable
            ));
        }
        out.push_str("\tend)\n");
    }

    out.push_str("end\n");
    out
}

const NET_RUNTIME_TEMPLATE: &str = include_str!("runtime.luau");

fn runtime_module_source(emit_mode: EmitMode) -> String {
    let max_queue = constants::NET_MAX_RELIABLE_QUEUE_LEN.to_string();
    let source = luau::render_template(
        NET_RUNTIME_TEMPLATE,
        &[
            ("__ROGRID_REMOTES_FOLDER__", common::ROBLOX_REMOTES_FOLDER),
            ("__ROGRID_MAX_RELIABLE_QUEUE_LEN__", &max_queue),
        ],
    );
    let mut sites = Vec::new();
    let mut insert =
        |name: &str, body: &str| sites.push((format!("-- __NET_{name}__"), body.to_owned()));
    insert(
        "DEV_INIT",
        &format!(
            "{}\nlocal EXPOSE_SERVER_ERRORS = RunService:IsStudio()",
            luau::INSPECTOR_RECORDER_TYPE
        ),
    );
    insert(
        "TRACE",
        r#"if recorder then
	local trace = ""
	local ok, value = xpcall(fn, function(err: unknown)
		trace = debug.traceback(nil, 2)
		return err
	end, ...)
	return ok, value, trace
end"#,
    );
    insert("CHECK_TRACE", r#", trace"#);
    insert("THREW", r#", _index, tostring(allowed), trace"#);
    insert("BLOCKED", r#", _index"#);
    insert(
        "BAD_ID",
        r#"if recorder then recorder.finishCall(ticket, "rejected", nil, "invalid request ID", nil, nil, nil) end"#,
    );
    insert(
        "HANDLER_START",
        r#"local started = if recorder then os.clock() else nil"#,
    );
    insert("HANDLER_TRACE", r#", handlerStack"#);
    insert(
        "CLIENT_ERROR",
        r#"if EXPOSE_SERVER_ERRORS then clientErr = errText end
if recorder then recorder.finishCall(ticket, "handler_error", nil, errText, handlerStack, started, nil) end"#,
    );
    insert(
        "HANDLER_OK",
        r#"if recorder then recorder.finishCall(ticket, "ok", nil, nil, nil, started, resultOrErr) end"#,
    );
    insert("REPLY_PARAM", ", fromQueue: boolean?");
    insert("REPLY_QUEUED", ", true");
    insert("REPLY_ERROR", ", failure");
    insert(
        "REPLY_FAIL",
        r#"if not sentOk and recorder then recorder.send(id, false, "fire", player, nil, fromQueue == true, failure or "failed to send response") end"#,
    );
    insert(
        "DESCRIBE",
        r#"describe = function(id: string, names: {string})
	if recorder then recorder.describe(id, names) end
end,"#,
    );

    // Both server registrations use the same validator and check result packs.
    for (site, request, reliability) in [("EVENT", false, "unreliable"), ("REQUEST", true, "false")]
    {
        insert(
            &format!("{site}_BEGIN"),
            &format!(
                "local ticket = if recorder then recorder.beginCall(id, player, {request}, {reliability}, checks ~= nil, ...) else nil"
            ),
        );
        insert(&format!("{site}_VALIDATE"), ", slot");
        insert(
            &format!("{site}_VALIDATE_FAIL"),
            r#"if recorder then
	local rawArg = if slot and slot > 0 then select(slot, ...) else nil
	recorder.finishCall(ticket, "rejected", slot, typeof(rawArg), nil, nil, nil)
end"#,
        );
        insert(&format!("{site}_CHECK"), ", ordinal, reason, stack");
        insert(
            &format!("{site}_CHECK_FAIL"),
            r#"if recorder then recorder.finishCall(ticket, if reason then "check_error" else "blocked", ordinal, reason, stack, nil, nil) end"#,
        );
    }
    insert(
        "EVENT_START",
        r#"local started = if recorder then os.clock() else nil
local function invoke(...: unknown)"#,
    );
    insert(
        "EVENT_FINISH",
        r#"return true
end
if recorder then
	local ok, err, trace = protectedCall(invoke, ...)
	if not ok then
		recorder.finishCall(ticket, "handler_error", nil, tostring(err), trace, started, nil)
		error(tostring(err) .. "\n" .. trace, 0)
	end
	recorder.finishCall(ticket, "ok", nil, nil, nil, started, nil)
else
	invoke(...)
end"#,
    );
    for (site, id, queued) in [
        ("ERROR_REPLY", "id", "fromQueue == true"),
        ("QUEUED_EVENT", "item.ev.Name", "true"),
    ] {
        insert(&format!("{site}_START"), "local sent, failure =");
        insert(
            &format!("{site}_END"),
            &format!(
                r#"local sink = recorder
if sink and not sent then sink.send({id}, false, "fire", player, nil, {queued}, failure or "failed to send") end"#
            ),
        );
    }
    // One observation per logical send, including multi-recipient operations.
    for (mode, players, excluded) in [
        ("fire", "target", "nil"),
        ("fireAll", "Players:GetPlayers()", "nil"),
        ("fireExcept", "Players:GetPlayers()", "skip"),
    ] {
        insert(&format!("{mode}_QUEUE"), "local queued =");
        insert(
            &format!("{mode}_QUEUED"),
            &format!(
                r#"if recorder then recorder.send(id, unreliable, "{mode}", recipients, nil, queued, if queued then nil else "reliable outbox reached capacity", ...) end"#
            ),
        );
        insert(
            &format!("{mode}_BEGIN"),
            "local function dispatch(...: unknown)",
        );
        insert(
            &format!("{mode}_SENT"),
            &format!(
                r#"end
if recorder then
	local ok, err = pcall(dispatch, ...)
	recorder.send(id, unreliable, "{mode}", {players}, {excluded}, false, if ok then nil else err, ...)
	if not ok then error(err, 0) end
else
	dispatch(...)
end"#
            ),
        );
    }
    let sites: Vec<_> = sites
        .iter()
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect();
    luau::dev_probes(&source, emit_mode, &sites)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_net_runtime_parses_strictly_with_no_any_or_placeholders() {
        for emit_mode in [EmitMode::Release, EmitMode::Dev] {
            let rendered = runtime_module_source(emit_mode);
            assert!(rendered.starts_with("--!strict\n"));
            for source in [NET_RUNTIME_TEMPLATE, rendered.as_str()] {
                crate::strict::assert_strict_luau_source("net", source);
            }
            assert!(!rendered.contains("__ROGRID_"));
        }
    }
}
