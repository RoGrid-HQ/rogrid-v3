use std::path::Path;

use crate::compiler::features::net::ir::{EndpointDirection, NetIr, NetModuleIr};
use crate::compiler::ir::{EmitPlan, ProjectIr};
use crate::compiler::layout::generated_module_file_path;
use crate::compiler::luau;
use crate::compiler::types::LuauType;
use crate::constants;

pub fn emit_stubs(project: &ProjectIr, net_ir: &NetIr, emit_plan: &mut EmitPlan) {
    let stubs_root = project
        .config
        .out_dir_path()
        .join(constants::STUBS_DIR_NAME);

    // Emit `@rogrid/net` stub once into `.rogrid/stubs/rogrid/net.luau`.
    let net_file_name = format!("{}.{}", constants::ALIAS_NET, constants::LUAU_EXTENSION);
    emit_plan.insert(
        stubs_root.join(constants::ALIAS_ROGRID).join(net_file_name),
        rogrid_net_stub_source(),
    );

    let all_net_paths: Vec<&Path> = net_ir
        .modules
        .values()
        .map(|m| m.net_rel_path.as_path())
        .collect();

    for module in &project.modules {
        let Some(net_mod) = net_ir.modules.get(&module.relative_path) else {
            continue;
        };

        let stub_path = stubs_root
            .join(constants::ALIAS_NET)
            .join(generated_module_file_path(
                &net_mod.net_rel_path,
                &all_net_paths,
            ));

        let stub_src = build_net_module_stub(net_mod);
        emit_plan.insert(stub_path, stub_src);
    }
}

fn rogrid_remote_types_decl() -> String {
    format!(
        r#"export type Check<A...> = ((Player) -> boolean) | ((A...) -> boolean)

export type RemoteOptions<A...> = {{
	read {unreliable}: boolean?,
	read {await_opt}: boolean?,
	read {check}: (Check<A...> | {{ read [number]: Check<A...> }})?,
}}
"#,
        unreliable = constants::NET_OPT_UNRELIABLE,
        await_opt = constants::NET_OPT_AWAIT,
        check = constants::NET_OPT_CHECK,
    )
}

fn remote_export_signature() -> &'static str {
    "(<A..., R...>(handler: (A...) -> R...) -> (A...) -> R...)\n\t\t& (<A..., R...>(options: RemoteOptions<A...>, handler: (A...) -> R...) -> (A...) -> R...)"
}

fn rogrid_net_stub_source() -> String {
    let types_decl = rogrid_remote_types_decl();
    let remote_sig = remote_export_signature();
    format!(
        r#"{header}{types_decl}
local function {remote}<A..., R...>(
	first: ((A...) -> R...) | RemoteOptions<A...>,
	second: ((A...) -> R...)?
): (A...) -> R...
	if second ~= nil then
		return second
	end
	return first :: (A...) -> R...
end

return {{
	{remote} = {remote} :: {remote_sig},
}}
"#,
        header = luau::GENERATED_HEADER,
        remote = constants::NET_METHOD_REMOTE,
    )
}

fn build_net_module_stub(net_mod: &NetModuleIr) -> String {
    let mut out = String::from(luau::GENERATED_HEADER);

    let has_s2c = net_mod
        .endpoints
        .iter()
        .any(|ep| ep.direction == EndpointDirection::ServerToClient);
    if has_s2c {
        out.push_str("export type PlayerTarget = Player | { Player }\n\n");
    }

    out.push_str("local Net = {}\n\n");

    for ep in &net_mod.endpoints {
        let Some(sig) = &ep.resolved else {
            continue;
        };
        let formatted_params: Vec<String> = sig
            .payload_params
            .iter()
            .map(|(name, ty)| format!("{name}: {}", ty.to_luau_type()))
            .collect();

        let mut target = String::from("Net");
        luau::append_index(&mut target, &ep.name);

        match ep.direction {
            EndpointDirection::ClientToServer => {
                let ret_str = format_return_type(&sig.return_types);
                if luau::is_identifier(&ep.name) {
                    out.push_str(&format!(
                        "function Net.{}({}): {ret_str}\n\terror(\"RoGrid editor stub: cannot execute directly\")\nend\n\n",
                        ep.name,
                        formatted_params.join(", "),
                    ));
                } else {
                    out.push_str(&format!(
                        "{target} = function({}): {ret_str}\n\terror(\"RoGrid editor stub: cannot execute directly\")\nend\n\n",
                        formatted_params.join(", "),
                    ));
                }
            }
            EndpointDirection::ServerToClient => {
                let target_param = unique_param_name("target", &sig.payload_params);
                let excluded_param = unique_param_name("excluded", &sig.payload_params);
                let fire_params = if formatted_params.is_empty() {
                    format!("{target_param}: PlayerTarget")
                } else {
                    format!(
                        "{target_param}: PlayerTarget, {}",
                        formatted_params.join(", ")
                    )
                };
                let all_params = formatted_params.join(", ");
                let except_params = if formatted_params.is_empty() {
                    format!("{excluded_param}: PlayerTarget")
                } else {
                    format!(
                        "{excluded_param}: PlayerTarget, {}",
                        formatted_params.join(", ")
                    )
                };

                out.push_str(&format!(
                    "{target} = {{\n\tfire = function({}): ()\n\t\terror(\"RoGrid editor stub: cannot execute directly\")\n\tend,\n\tfireAll = function({}): ()\n\t\terror(\"RoGrid editor stub: cannot execute directly\")\n\tend,\n\tfireExcept = function({}): ()\n\t\terror(\"RoGrid editor stub: cannot execute directly\")\n\tend,\n}}\n\n",
                    fire_params, all_params, except_params
                ));
            }
        }
    }

    out.push_str("return Net\n");
    out
}

pub(crate) fn render_net_module_type(net_mod: &NetModuleIr) -> String {
    let mut out = String::new();
    let has_s2c = net_mod
        .endpoints
        .iter()
        .any(|ep| ep.direction == EndpointDirection::ServerToClient);
    if has_s2c {
        out.push_str("export type PlayerTarget = Player | { Player }\n\n");
    }

    out.push_str("export type NetModule = {\n");
    for ep in &net_mod.endpoints {
        let Some(sig) = &ep.resolved else {
            continue;
        };
        let formatted_params: Vec<String> = sig
            .payload_params
            .iter()
            .map(|(name, ty)| format!("{name}: {}", ty.to_luau_type()))
            .collect();
        let key = luau::format_table_type_key(&ep.name);

        match ep.direction {
            EndpointDirection::ClientToServer => {
                let ret_str = format_return_type(&sig.return_types);
                out.push_str(&format!(
                    "\tread {key}: ({}) -> {ret_str},\n",
                    formatted_params.join(", ")
                ));
            }
            EndpointDirection::ServerToClient => {
                let target_param = unique_param_name("target", &sig.payload_params);
                let excluded_param = unique_param_name("excluded", &sig.payload_params);
                let fire_params = if formatted_params.is_empty() {
                    format!("{target_param}: PlayerTarget")
                } else {
                    format!(
                        "{target_param}: PlayerTarget, {}",
                        formatted_params.join(", ")
                    )
                };
                let all_params = formatted_params.join(", ");
                let except_params = if formatted_params.is_empty() {
                    format!("{excluded_param}: PlayerTarget")
                } else {
                    format!(
                        "{excluded_param}: PlayerTarget, {}",
                        formatted_params.join(", ")
                    )
                };
                out.push_str(&format!(
                    "\tread {key}: {{\n\t\tread fire: ({fire_params}) -> (),\n\t\tread fireAll: ({all_params}) -> (),\n\t\tread fireExcept: ({except_params}) -> (),\n\t}},\n"
                ));
            }
        }
    }
    out.push_str("}\n");
    out
}

fn unique_param_name(preferred: &str, payload_params: &[(String, LuauType)]) -> String {
    if !payload_params.iter().any(|(name, _)| name == preferred) {
        return preferred.to_string();
    }
    let mut candidate = format!("_{preferred}");
    let mut idx = 1usize;
    while payload_params.iter().any(|(name, _)| name == &candidate) {
        candidate = format!("_{preferred}{idx}");
        idx += 1;
    }
    candidate
}

fn format_return_type(return_types: &[LuauType]) -> String {
    if return_types.is_empty() {
        return "()".to_string();
    }

    let rendered: Vec<String> = return_types.iter().map(LuauType::to_luau_type).collect();
    if rendered.len() == 1 {
        rendered.into_iter().next().unwrap()
    } else {
        format!("({})", rendered.join(", "))
    }
}
