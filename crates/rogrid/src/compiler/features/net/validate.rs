use crate::compiler::diagnostics::Diagnostics;
use crate::compiler::features::net::ir::{
    EndpointDirection, EndpointIr, EndpointKind, LuauType, NetIr, RobloxType,
};
use crate::compiler::features::net::types;
use crate::compiler::ir::{ModuleIr, ProjectIr};
use crate::constants;

pub fn validate(project: &ProjectIr, diagnostics: &mut Diagnostics) {
    let Some(net_ir) = project.features.get::<NetIr>() else {
        return;
    };

    for module in &project.modules {
        let Some(net_mod) = net_ir.modules.get(&module.relative_path) else {
            continue;
        };

        for ep in &net_mod.endpoints {
            validate_endpoint(ep, module, project, net_ir, diagnostics);
        }
    }
}

fn validate_endpoint(
    ep: &EndpointIr,
    module: &ModuleIr,
    project: &ProjectIr,
    net_ir: &NetIr,
    diagnostics: &mut Diagnostics,
) {
    if ep.is_vararg {
        diagnostics.error(
            constants::DIAG_NET_UNSUPPORTED_TYPE,
            format!("remote `{}` cannot use variadic `...` parameters", ep.name),
            Some(module.relative_path.clone()),
            Some(ep.span),
        );
    }

    match ep.direction {
        EndpointDirection::ClientToServer => {
            // First parameter must be `: Player`.
            match ep.params.first() {
                None => {
                    diagnostics.error(
                        constants::DIAG_NET_MISSING_PLAYER_PARAM,
                        format!(
                            "server remote `{}` must declare `player: Player` as its first parameter",
                            ep.name
                        ),
                        Some(module.relative_path.clone()),
                        Some(ep.span),
                    );
                }
                Some(first) => {
                    let is_player = first
                        .ty
                        .as_ref()
                        .and_then(|ty| types::resolve_type(ty, module, project, net_ir).ok())
                        == Some(LuauType::Roblox(RobloxType::Player));
                    if !is_player {
                        diagnostics.error(
                            constants::DIAG_NET_MISSING_PLAYER_PARAM,
                            format!(
                                "first parameter `{}` of server remote `{}` must be typed as `Player`",
                                first.name, ep.name
                            ),
                            Some(module.relative_path.clone()),
                            Some(first.span),
                        );
                    }
                }
            }

            // Remaining parameters are payload arguments from client.
            for param in ep.params.iter().skip(1) {
                validate_param(param, &ep.name, module, project, net_ir, diagnostics);
            }

            // Validate return types.
            for ret in &ep.return_types {
                if let Err(reason) = types::resolve_type(ret, module, project, net_ir) {
                    diagnostics.error(
                        constants::DIAG_NET_UNSUPPORTED_TYPE,
                        format!("remote `{}` return type error: {reason}", ep.name),
                        Some(module.relative_path.clone()),
                        Some(ret.span()),
                    );
                }
            }

            // Unreliable endpoints cannot yield / return values.
            if ep.options.unreliable && ep.kind() == EndpointKind::Request {
                diagnostics.error(
                    constants::DIAG_NET_UNRELIABLE_REQUEST,
                    format!(
                        "remote `{}` cannot combine `unreliable = true` with a return value or `await = true`",
                        ep.name
                    ),
                    Some(module.relative_path.clone()),
                    Some(ep.span),
                );
            }
        }
        EndpointDirection::ServerToClient => {
            if ep.options.has_check {
                diagnostics.error(
                    constants::DIAG_NET_CLIENT_CHECK_FORBIDDEN,
                    format!(
                        "client remote `{}` cannot use `{}` (checks only run on server remotes)",
                        ep.name,
                        constants::NET_OPT_CHECK
                    ),
                    Some(module.relative_path.clone()),
                    Some(ep.span),
                );
            }

            if ep.has_non_void_return() || ep.options.await_void {
                diagnostics.error(
                    constants::DIAG_NET_CLIENT_REQUEST_FORBIDDEN,
                    format!(
                        "client remote `{}` cannot return a value or use `await = true` (server-to-client requests are forbidden)",
                        ep.name
                    ),
                    Some(module.relative_path.clone()),
                    Some(ep.span),
                );
            }

            for param in &ep.params {
                validate_param(param, &ep.name, module, project, net_ir, diagnostics);
            }
        }
    }
}

fn validate_param(
    param: &crate::compiler::features::net::ir::ParamIr,
    ep_name: &str,
    module: &ModuleIr,
    project: &ProjectIr,
    net_ir: &NetIr,
    diagnostics: &mut Diagnostics,
) {
    let Some(ty_expr) = &param.ty else {
        diagnostics.error(
            constants::DIAG_NET_MISSING_TYPE,
            format!(
                "parameter `{}` on remote `{ep_name}` must have an explicit type annotation",
                param.name
            ),
            Some(module.relative_path.clone()),
            Some(param.span),
        );
        return;
    };

    if let Err(reason) = types::resolve_type(ty_expr, module, project, net_ir) {
        diagnostics.error(
            constants::DIAG_NET_UNSUPPORTED_TYPE,
            format!("parameter `{}` on remote `{ep_name}`: {reason}", param.name),
            Some(module.relative_path.clone()),
            Some(ty_expr.span()),
        );
    }
}
