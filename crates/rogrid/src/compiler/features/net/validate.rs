use std::path::PathBuf;

use crate::compiler::diagnostics::Diagnostics;
use crate::compiler::features::net::ir::{
    EndpointDirection, EndpointIr, NetIr, ParamIr, ResolvedSignature,
};
use crate::compiler::ir::{ModuleIr, ProjectIr};
use crate::compiler::types::{LuauType, resolve_type};
use crate::constants;

pub fn validate(project: &mut ProjectIr, diagnostics: &mut Diagnostics) {
    let mut resolved_entries: Vec<(PathBuf, usize, ResolvedSignature)> = Vec::new();

    if let Some(net_ir) = project.features.get::<NetIr>() {
        for module in &project.modules {
            let Some(net_mod) = net_ir.modules.get(&module.relative_path) else {
                continue;
            };

            for (ep_idx, ep) in net_mod.endpoints.iter().enumerate() {
                if let Some(sig) = validate_endpoint(ep, module, project, diagnostics) {
                    resolved_entries.push((module.relative_path.clone(), ep_idx, sig));
                }
            }
        }
    }

    if let Some(net_ir) = project.features.get_mut::<NetIr>() {
        for (rel_path, ep_idx, sig) in resolved_entries {
            if let Some(net_mod) = net_ir.modules.get_mut(&rel_path)
                && let Some(ep) = net_mod.endpoints.get_mut(ep_idx)
            {
                ep.resolved = Some(sig);
            }
        }
    }
}

fn validate_endpoint(
    ep: &EndpointIr,
    module: &ModuleIr,
    project: &ProjectIr,
    diagnostics: &mut Diagnostics,
) -> Option<ResolvedSignature> {
    let mut valid = true;

    if ep.is_vararg {
        valid = false;
        diagnostics.error(
            constants::DIAG_NET_UNSUPPORTED_TYPE,
            format!("remote `{}` cannot use variadic `...` parameters", ep.name),
            Some(module.relative_path.clone()),
            Some(ep.span),
        );
    }

    let mut payload_params = Vec::new();
    let mut return_types = Vec::new();

    match ep.direction {
        EndpointDirection::ClientToServer => {
            // First parameter must be `: Player`.
            match ep.params.first() {
                None => {
                    valid = false;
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
                        .and_then(|ty| resolve_type(ty, module, project).ok())
                        .is_some_and(|ty| ty.is_player());
                    if !is_player {
                        valid = false;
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
                match validate_param(param, &ep.name, module, project, diagnostics) {
                    Some(ty) => payload_params.push((param.name.clone(), ty)),
                    None => valid = false,
                }
            }

            // Validate return types.
            for ret in &ep.return_types {
                match resolve_type(ret, module, project) {
                    Ok(ty) => {
                        if let Err(reason) = ty.validate_wire_safe() {
                            valid = false;
                            diagnostics.error(
                                constants::DIAG_NET_UNSUPPORTED_TYPE,
                                format!("remote `{}` return type error: {reason}", ep.name),
                                Some(module.relative_path.clone()),
                                Some(ret.span()),
                            );
                        } else {
                            return_types.push(ty);
                        }
                    }
                    Err(reason) => {
                        valid = false;
                        diagnostics.error(
                            constants::DIAG_NET_UNSUPPORTED_TYPE,
                            format!("remote `{}` return type error: {reason}", ep.name),
                            Some(module.relative_path.clone()),
                            Some(ret.span()),
                        );
                    }
                }
            }

            let has_non_void_return =
                !return_types.is_empty() && !matches!(return_types.as_slice(), [LuauType::Nil]);

            // Unreliable endpoints cannot yield / return values.
            if ep.options.unreliable && (has_non_void_return || ep.options.await_void) {
                valid = false;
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
                valid = false;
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

            let mut resolved_client_returns = Vec::new();
            let mut client_return_failed = false;
            for ret in &ep.return_types {
                match resolve_type(ret, module, project) {
                    Ok(ty) => resolved_client_returns.push(ty),
                    Err(_) => client_return_failed = true,
                }
            }
            let has_non_void_return = client_return_failed
                || (!resolved_client_returns.is_empty()
                    && !matches!(resolved_client_returns.as_slice(), [LuauType::Nil]));

            if has_non_void_return || ep.options.await_void {
                valid = false;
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
                match validate_param(param, &ep.name, module, project, diagnostics) {
                    Some(ty) => payload_params.push((param.name.clone(), ty)),
                    None => valid = false,
                }
            }
        }
    }

    valid.then_some(ResolvedSignature {
        payload_params,
        return_types,
    })
}

fn validate_param(
    param: &ParamIr,
    ep_name: &str,
    module: &ModuleIr,
    project: &ProjectIr,
    diagnostics: &mut Diagnostics,
) -> Option<LuauType> {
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
        return None;
    };

    match resolve_type(ty_expr, module, project) {
        Ok(ty) => match ty.validate_wire_safe() {
            Ok(()) => Some(ty),
            Err(reason) => {
                diagnostics.error(
                    constants::DIAG_NET_UNSUPPORTED_TYPE,
                    format!("parameter `{}` on remote `{ep_name}`: {reason}", param.name),
                    Some(module.relative_path.clone()),
                    Some(ty_expr.span()),
                );
                None
            }
        },
        Err(reason) => {
            diagnostics.error(
                constants::DIAG_NET_UNSUPPORTED_TYPE,
                format!("parameter `{}` on remote `{ep_name}`: {reason}", param.name),
                Some(module.relative_path.clone()),
                Some(ty_expr.span()),
            );
            None
        }
    }
}
