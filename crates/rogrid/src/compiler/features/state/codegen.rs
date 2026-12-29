use std::path::Path;

use super::constants;
use crate::compiler::diagnostics::Diagnostics;
use crate::compiler::features::state::ir::{StateIr, StateModuleIr};
use crate::compiler::features::state::stubs;
use crate::compiler::ir::{BootPhase, EmitMode, EmitPlan, ModuleIr, ProjectIr, Realm};
use crate::compiler::layout::{generated_module_file_path, realm_rogrid_dir};
use crate::compiler::luau;
use crate::constants as common;

const STATE_SERVER_RUNTIME_TEMPLATE: &str = include_str!("runtime_server.luau");
const STATE_CLIENT_RUNTIME_TEMPLATE: &str = include_str!("runtime_client.luau");

pub fn generate(project: &ProjectIr, emit_plan: &mut EmitPlan, diagnostics: &mut Diagnostics) {
    let Some(state_ir) = project.features.get::<StateIr>() else {
        return;
    };

    stubs::emit_stubs(project, state_ir, emit_plan);
    for (path, file) in &state_ir.files {
        for edit in &file.edits {
            emit_plan.add_source_edit(path, edit.clone());
        }
    }

    for target in project.config.place_targets() {
        emit_place_state_runtime(
            project,
            state_ir,
            &target.base_dir,
            target.place_name,
            emit_plan,
            diagnostics,
        );
    }
}

fn emit_place_state_runtime(
    project: &ProjectIr,
    state_ir: &StateIr,
    base_dir: &Path,
    place_name: Option<&str>,
    emit_plan: &mut EmitPlan,
    diagnostics: &mut Diagnostics,
) {
    let is_multi_place = place_name.is_some();
    let out_dir = base_dir.join(common::OUT_SUBDIR_NAME);

    let mut active_state_modules: Vec<(&ModuleIr, &StateModuleIr)> = Vec::new();
    for module in &project.modules {
        let Some(state_mod) = state_ir.modules.get(&module.relative_path) else {
            continue;
        };
        if !project.config.includes_scope(&module.scope, place_name) {
            continue;
        }
        active_state_modules.push((module, state_mod));
    }

    let has_state_importer = state_ir
        .state_importer_scopes
        .iter()
        .any(|scope| project.config.includes_scope(scope, place_name));

    if active_state_modules.is_empty() && !has_state_importer {
        return;
    }

    // 1. Emit shared `_Flush.luau` coordinator plus split server & client runtimes so server
    //    replication/diffing/viewer code stays in ServerScriptService and is never replicated.
    let flush_path = crate::compiler::layout::generated_module_path(
        &out_dir,
        Realm::Shared,
        common::GENERATED_FLUSH_MODULE,
    );
    emit_plan.insert(flush_path, luau::FLUSH_RUNTIME_SOURCE);

    let server_runtime_path = crate::compiler::layout::generated_module_path(
        &out_dir,
        Realm::Server,
        constants::GENERATED_STATE_SERVER_RUNTIME_MODULE,
    );
    emit_plan.insert(
        server_runtime_path,
        state_server_runtime_source(project.emit_mode),
    );

    let client_runtime_path = crate::compiler::layout::generated_module_path(
        &out_dir,
        Realm::Shared,
        constants::GENERATED_STATE_CLIENT_RUNTIME_MODULE,
    );
    emit_plan.insert(client_runtime_path, state_client_runtime_source());

    if active_state_modules.is_empty() {
        // Standalone server expressions still need a Heartbeat scheduler.
        if project.modules.iter().any(|m| {
            m.realm == Realm::Server
                && project.config.includes_scope(&m.scope, place_name)
                && state_ir
                    .files
                    .get(&m.relative_path)
                    .is_some_and(|f| !f.edits.is_empty())
        }) {
            emit_plan.add_boot_block(
                realm_rogrid_dir(&out_dir, Realm::Server).join(common::GENERATED_SERVER_BOOT_FILE),
                BootPhase::Prepare,
                build_server_prepare_block(0),
            );
        }
        return;
    }

    // 2. Emit generated `_State/<...>.luau` client proxy modules
    let active_paths: Vec<&Path> = active_state_modules
        .iter()
        .map(|(_, state_mod)| state_mod.state_rel_path.as_path())
        .collect();

    for (module, state_mod) in &active_state_modules {
        let proxy_path = realm_rogrid_dir(&out_dir, Realm::Shared)
            .join(constants::GENERATED_STATE_DIR)
            .join(generated_module_file_path(
                &state_mod.state_rel_path,
                &active_paths,
            ));
        emit_plan.insert_checked(
            proxy_path,
            build_client_proxy_module(state_mod),
            Some(module.relative_path.clone()),
            diagnostics,
        );
    }

    // 3. Contribute to shared `_Boot.server.luau`:
    //    - `Prepare` starts server listeners & Heartbeat on frame 1 before any user
    //      module can yield, so client initial-subscribe handshakes are never dropped.
    //    - `Modules` loads each declaring server module in its own `task.spawn` and
    //      registers each exported state table under its canonical wire ID.
    let server_boot_path =
        realm_rogrid_dir(&out_dir, Realm::Server).join(common::GENERATED_SERVER_BOOT_FILE);
    emit_plan.add_boot_block(
        &server_boot_path,
        BootPhase::Prepare,
        build_server_prepare_block(
            active_state_modules
                .iter()
                .map(|(_, m)| m.decls.len())
                .sum(),
        ),
    );
    emit_plan.add_boot_block(
        server_boot_path,
        BootPhase::Modules,
        build_server_modules_block(&active_state_modules, is_multi_place),
    );

    // 4. Contribute to shared `_Boot.client.luau` (connects client sync listener first on frame 1)
    let client_boot_path =
        realm_rogrid_dir(&out_dir, Realm::Client).join(common::GENERATED_CLIENT_BOOT_FILE);
    emit_plan.add_boot_block(
        client_boot_path,
        BootPhase::Prepare,
        build_client_prepare_block(),
    );
}

fn build_client_proxy_module(state_mod: &StateModuleIr) -> String {
    let mut out = String::from(luau::GENERATED_HEADER);
    out.push_str(&luau::runtime_require_line(
        constants::GENERATED_STATE_CLIENT_RUNTIME_MODULE,
    ));
    out.push_str(&stubs::render_state_module_type(state_mod));
    out.push_str(&format!(
        "\nreturn (Runtime.{}({{\n",
        constants::STATE_INTERNAL_MAKE_CLIENT_MODULE
    ));

    for decl in &state_mod.decls {
        let key = luau::format_table_type_key(&decl.name);
        let wire_id = luau::escape_string(&crate::compiler::schema::wire_id(
            &state_mod.state_specifier,
            &decl.name,
        ));
        out.push_str(&format!("\t{key} = \"{wire_id}\",\n"));
    }

    out.push_str("}) :: unknown) :: StateModule\n");
    out
}

fn build_server_prepare_block(count: usize) -> String {
    luau::boot_block(&format!(
        "{}Runtime.{}({count})",
        luau::server_runtime_require_line(constants::GENERATED_STATE_SERVER_RUNTIME_MODULE),
        constants::STATE_INTERNAL_START_SERVER
    ))
}

fn build_server_modules_block(
    active_modules: &[(&ModuleIr, &StateModuleIr)],
    is_multi_place: bool,
) -> String {
    let mut out = String::from("do\n\t");
    out.push_str(
        luau::server_runtime_require_line(constants::GENERATED_STATE_SERVER_RUNTIME_MODULE)
            .trim_end(),
    );
    out.push('\n');

    for (module, state_mod) in active_modules {
        let req_expr = luau::server_module_instance_expr(module, is_multi_place);
        out.push_str("\ttask.spawn(function()\n\t\tlocal ok, err = pcall(function()\n");
        out.push_str(&format!("\t\t\tlocal _m = require({req_expr})\n"));
        for decl in &state_mod.decls {
            let wire_id = luau::escape_string(&crate::compiler::schema::wire_id(
                &state_mod.state_specifier,
                &decl.name,
            ));
            let mut field = String::from("_m");
            luau::append_index(&mut field, &decl.name);
            out.push_str(&format!(
                "\t\t\tRuntime.{}(\"{wire_id}\", {field})\n",
                constants::STATE_INTERNAL_REGISTER
            ));
        }
        out.push_str(&format!(
            "\t\tend)\n\t\tRuntime.{}({}, ok, err)\n\tend)\n",
            constants::STATE_INTERNAL_MODULE_DONE,
            state_mod.decls.len()
        ));
    }

    out.push_str("end\n");
    out
}

fn build_client_prepare_block() -> String {
    luau::boot_block(&format!(
        "{}Runtime.{}()",
        luau::runtime_require_line(constants::GENERATED_STATE_CLIENT_RUNTIME_MODULE),
        constants::STATE_INTERNAL_START_CLIENT
    ))
}

fn runtime_api(server: bool) -> String {
    use constants::*;
    let (api, implementation) = if server {
        (
            format!(
                r#"{api}    {hint}: (unknown, unknown?) -> (),
    {register}: (string, unknown) -> (),
    {start}: (number) -> (),
    {done}: (number, boolean, unknown) -> (),
"#,
                api = stubs::server_api(),
                hint = STATE_INTERNAL_HINT,
                register = STATE_INTERNAL_REGISTER,
                start = STATE_INTERNAL_START_SERVER,
                done = STATE_INTERNAL_MODULE_DONE
            ),
            format!(
                r#"    {global} = function(value: unknown, options: StateOptions?) return createStore("{global}", value, options) end,
    {player} = function(value: unknown, options: StateOptions?) return createStore("{player}", value, options) end,
    {dict} = function(value: unknown, options: StateOptions?) return createStore("{dict}", value, options) end,
    {show} = function(data: Map, a: unknown, b: unknown?) changeAccess(true, data, a, b) end,
    {hide} = function(data: Map, a: unknown, b: unknown?) changeAccess(false, data, a, b) end,
    {viewers} = listViewers,
    {hint} = hint,
    {register} = registerStore,
    {start} = startServer,
    {done} = moduleDone,
"#,
                global = STATE_METHOD_GLOBAL,
                player = STATE_METHOD_PLAYER,
                dict = STATE_METHOD_DICT,
                show = STATE_METHOD_SHOW,
                hide = STATE_METHOD_HIDE,
                viewers = STATE_METHOD_VIEWERS,
                hint = STATE_INTERNAL_HINT,
                register = STATE_INTERNAL_REGISTER,
                start = STATE_INTERNAL_START_SERVER,
                done = STATE_INTERNAL_MODULE_DONE
            ),
        )
    } else {
        (
            format!(
                "    {}: () -> (),\n    {}: ({{ [string]: string }}) -> unknown,\n",
                STATE_INTERNAL_START_CLIENT, STATE_INTERNAL_MAKE_CLIENT_MODULE
            ),
            format!(
                "    {} = startClient,\n    {} = makeClientModule,\n",
                STATE_INTERNAL_START_CLIENT, STATE_INTERNAL_MAKE_CLIENT_MODULE
            ),
        )
    };
    format!(
        r#"type StateModule = {{
{api}    {live}: (Instance, string, () -> unknown, boolean?) -> (),
    {on}: <T>(() -> T, boolean?) -> ValueSignal<T>,
    {added}: (<K, V>(() -> {{ read [K]: V? }}, boolean, true) -> EntrySignal<K, () -> V>)
        & (<K, V>(() -> {{ read [K]: V? }}, boolean?) -> EntrySignal<K, V>),
    {removed}: <K, V>(() -> {{ read [K]: V? }}, boolean?) -> EntrySignal<K, V>,
}}

return ({{
{implementation}    {live} = live,
    {on} = on,
    {added} = added,
    {removed} = removed,
}} :: unknown) :: StateModule"#,
        live = STATE_INTERNAL_LIVE,
        on = STATE_INTERNAL_ON,
        added = STATE_INTERNAL_ADDED,
        removed = STATE_INTERNAL_REMOVED
    )
}

fn runtime_source(template: &str, server: bool) -> String {
    let scheduler = luau::render_template(
        include_str!("reactive.luau").trim_start_matches("--!strict\n"),
        &[
            ("__CONNECT__", constants::STATE_SIGNAL_CONNECT),
            ("__ONCE__", constants::STATE_SIGNAL_ONCE),
            ("__WAIT__", constants::STATE_SIGNAL_WAIT),
            (
                "__ROGRID_LIVE_TARGET_ERROR__",
                constants::STATE_LIVE_TARGET_ERROR,
            ),
        ],
    );
    let scheduler = luau::render_template(&scheduler, constants::STATE_REACTIVE_MESSAGES);
    let source = luau::render_template(
        template,
        &[
            ("__ROGRID_REMOTES_FOLDER__", common::ROBLOX_REMOTES_FOLDER),
            ("__ROGRID_STATE_REMOTE__", constants::ROBLOX_STATE_REMOTE),
            (
                "__ROGRID_OP_REMOVE__",
                &constants::STATE_OP_REMOVE.to_string(),
            ),
            ("__ROGRID_OP_SET__", &constants::STATE_OP_SET.to_string()),
            ("__ROGRID_OP_EDIT__", &constants::STATE_OP_EDIT.to_string()),
        ],
    );
    luau::splice_template(
        &source,
        &[
            (
                "-- __REACTIVE__",
                &(stubs::signal_types() + "\n" + &scheduler),
            ),
            ("-- __RUNTIME_API__", &runtime_api(server)),
        ],
    )
}

fn state_server_runtime_source(mode: EmitMode) -> String {
    let src = luau::render_template(
        STATE_SERVER_RUNTIME_TEMPLATE,
        &[
            (
                "__ROGRID_OP_REPLACE__",
                &constants::STATE_OP_REPLACE.to_string(),
            ),
            (
                "__ROGRID_STATE_MAX_RECOVERY_RETRIES__",
                &constants::STATE_MAX_RECOVERY_RETRIES.to_string(),
            ),
            (
                "__ROGRID_DIFF_BUDGET_SECS__",
                &constants::STATE_SERVER_DIFF_BUDGET_SECS.to_string(),
            ),
            (
                "__ROGRID_READY_TIMEOUT__",
                &constants::STATE_BOOT_READY_TIMEOUT_SECS.to_string(),
            ),
            (
                "__ROGRID_CASCADE_WARNING__",
                constants::STATE_CASCADE_WARNING,
            ),
            (
                "__ROGRID_MAX_PASSES__",
                &constants::STATE_MAX_CASCADE_PASSES.to_string(),
            ),
        ],
    );
    let src = luau::render_template(&src, constants::STATE_SERVER_MESSAGES);
    let source = luau::splice_template(
        &runtime_source(&src, true),
        &[("-- __SERVER_TYPES__", &stubs::server_types())],
    );
    luau::dev_probes(
        &source,
        mode,
        &[
            ("-- __STATE_INIT__", luau::INSPECTOR_RECORDER_TYPE),
            (
                "-- __STATE_REGISTER__",
                "if recorder then recorder.registerStore(name, store.kind, store.public) end",
            ),
            (
                "-- __STATE_INVALID__",
                "if recorder then\n\tlocal access = store.access[key]\n\trecorder.observeRow(store.name, key, nil, if access then access.players else nil, true)\nend",
            ),
            (
                "-- __STATE_RECOVER__",
                "if recorder and store.invalid[key] and not patch then\n\tlocal access = store.access[key]\n\trecorder.observeRow(store.name, key, store.shadow[key], if access then access.players else nil, false)\nend",
            ),
            (
                "-- __STATE_FLUSH__",
                r#"if recorder then
	for _, store in stores do
		local function observe(key: unknown)
			if not store.invalid[key] and recorder then
				local access = store.access[key]
				recorder.observeRow(store.name, key, store.shadow[key], if access then access.players else nil, false)
			end
		end
		for key in store.patches do observe(key) end
		for key in store.visibility do
			if not store.patches[key] then observe(key) end
		end
		recorder.storeStatus(store.name, store.shadowSize, next(store.invalid) ~= nil)
	end
end"#,
            ),
        ],
    )
}

fn state_client_runtime_source() -> String {
    let src = luau::render_template(
        STATE_CLIENT_RUNTIME_TEMPLATE,
        &[(
            "__ROGRID_CLIENT_READY_TIMEOUT__",
            &constants::STATE_CLIENT_BOOT_READY_TIMEOUT_SECS.to_string(),
        )],
    );
    let src = luau::render_template(&src, constants::STATE_CLIENT_MESSAGES);
    runtime_source(&src, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_state_runtimes_parse_strictly_with_no_any_or_placeholders() {
        for (label, template, rendered) in [
            (
                "server dev",
                STATE_SERVER_RUNTIME_TEMPLATE,
                state_server_runtime_source(EmitMode::Dev),
            ),
            (
                "server",
                STATE_SERVER_RUNTIME_TEMPLATE,
                state_server_runtime_source(EmitMode::Release),
            ),
            (
                "client",
                STATE_CLIENT_RUNTIME_TEMPLATE,
                state_client_runtime_source(),
            ),
        ] {
            assert!(rendered.starts_with("--!strict\n"));
            for source in [template, rendered.as_str()] {
                crate::strict::assert_strict_luau_source(label, source);
            }
            assert!(!rendered.contains("__ROGRID_"));
        }
        // Client runtime must never contain server replication or viewer code.
        let client_src = state_client_runtime_source();
        assert!(!client_src.contains("flushReplication"));
        assert!(!client_src.contains("listViewers"));
        assert!(!client_src.contains("_rogridStartServer"));
    }
}
