use std::path::Path;

use crate::compiler::diagnostics::Diagnostics;
use crate::compiler::features::state::ir::StateIr;
use crate::compiler::features::state::stubs;
use crate::compiler::ir::{BootPhase, EmitPlan, ModuleIr, ProjectIr, Realm};
use crate::compiler::layout::realm_rogrid_dir;
use crate::compiler::luau;
use crate::constants;

const STATE_RUNTIME_TEMPLATE: &str = include_str!("runtime.luau");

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
    let runtime_path = realm_rogrid_dir(&out_dir, Realm::Shared).join(format!(
        "{}.{}",
        constants::GENERATED_STATE_RUNTIME_MODULE,
        constants::LUAU_EXTENSION
    ));
    emit_plan.insert(runtime_path, state_runtime_source());

    if active_decl_modules.is_empty() {
        return;
    }

    // 2. Contribute to shared `_Boot.server.luau`:
    //    - `Prepare` starts server listeners & Heartbeat on frame 1 before any user
    //      module can yield, so client initial-subscribe handshakes are never dropped.
    //    - `Modules` loads each declaring server module in its own `task.spawn`.
    let server_boot_path =
        realm_rogrid_dir(&out_dir, Realm::Server).join(constants::GENERATED_SERVER_BOOT_FILE);
    emit_plan.add_boot_block(
        &server_boot_path,
        BootPhase::Prepare,
        build_server_prepare_block(),
    );
    emit_plan.add_boot_block(
        server_boot_path,
        BootPhase::Modules,
        build_server_modules_block(&active_decl_modules, is_multi_place),
    );

    // 3. Contribute to shared `_Boot.client.luau` (connects client sync listener first on frame 1)
    let client_boot_path =
        realm_rogrid_dir(&out_dir, Realm::Client).join(constants::GENERATED_CLIENT_BOOT_FILE);
    emit_plan.add_boot_block(
        client_boot_path,
        BootPhase::Prepare,
        build_client_prepare_block(),
    );
}

fn build_server_prepare_block() -> String {
    let mut out = String::from("do\n\t");
    out.push_str(luau::runtime_require_line(constants::GENERATED_STATE_RUNTIME_MODULE).trim_end());
    out.push('\n');
    out.push_str(&format!(
        "\tRuntime.{}()\n",
        constants::STATE_INTERNAL_START_SERVER
    ));
    out.push_str("end\n");
    out
}

fn build_server_modules_block(active_modules: &[&ModuleIr], is_multi_place: bool) -> String {
    let mut out = String::new();
    for module in active_modules {
        let req_expr = luau::server_module_instance_expr(module, is_multi_place);
        out.push_str("task.spawn(function()\n");
        out.push_str(&format!("\tlocal _ = require({req_expr})\n"));
        out.push_str("end)\n");
    }
    out
}

fn build_client_prepare_block() -> String {
    let mut out = String::from("do\n\t");
    out.push_str(luau::runtime_require_line(constants::GENERATED_STATE_RUNTIME_MODULE).trim_end());
    out.push('\n');
    out.push_str(&format!(
        "\tRuntime.{}()\n",
        constants::STATE_INTERNAL_START_CLIENT
    ));
    out.push_str("end\n");
    out
}

fn state_runtime_source() -> String {
    luau::render_template(
        STATE_RUNTIME_TEMPLATE,
        &[
            (
                "__ROGRID_REMOTES_FOLDER__",
                constants::ROBLOX_REMOTES_FOLDER,
            ),
            ("__ROGRID_STATE_REMOTE__", constants::ROBLOX_STATE_REMOTE),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_state_runtime_parses_strictly_with_no_any_or_placeholders() {
        let rendered = state_runtime_source();
        assert!(rendered.starts_with("--!strict\n"));
        for source in [STATE_RUNTIME_TEMPLATE, rendered.as_str()] {
            assert_eq!(source.lines().next(), Some("--!strict"));
            assert!(!source.contains(":: any"));
            assert!(!source.contains(": any"));
            let parsed = rogrid_luau::parse(source);
            assert!(
                !parsed.has_errors(),
                "state runtime failed to parse: {:?}",
                parsed.errors
            );
        }
        assert!(!rendered.contains("__ROGRID_"));
    }
}
