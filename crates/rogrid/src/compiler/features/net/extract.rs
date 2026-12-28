use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use rogrid_luau::{Expr, TableItem};

use crate::compiler::analysis::ExportedCall;
use crate::compiler::diagnostics::Diagnostics;
use crate::compiler::features::net::ir::{
    EndpointDirection, EndpointIr, EndpointOptions, NetIr, NetModuleIr, ParamIr,
};
use crate::compiler::ir::{ModuleKind, ParsedFile, ProjectIr, Realm, Scope, VirtualModule};
use crate::compiler::layout::{display_forward_slashes, logical_key, path_segments};
use crate::compiler::luau;
use crate::compiler::types::lower_ast_type;
use crate::constants;

/// Registers `@rogrid` and `@net` base aliases and the `@rogrid/net` virtual module
/// unconditionally so even empty projects emit `.luaurc` aliases and the editor stub.
pub fn init(project: &mut ProjectIr) {
    let net_spec = constants::ROGRID_NET_SPECIFIER;
    if project.virtual_modules.contains_key(net_spec) {
        return;
    }

    let stubs_root = project
        .config
        .out_dir_path()
        .join(constants::STUBS_DIR_NAME);
    project.luaurc_aliases.insert(
        constants::ALIAS_ROGRID.to_string(),
        stubs_root.join(constants::ALIAS_ROGRID),
    );
    project.luaurc_aliases.insert(
        constants::ALIAS_NET.to_string(),
        stubs_root.join(constants::ALIAS_NET),
    );

    project
        .virtual_alias_prefixes
        .insert(constants::ALIAS_ROGRID.to_string());
    project
        .virtual_alias_prefixes
        .insert(constants::ALIAS_NET.to_string());

    let runtime_expr = luau::service_instance_expr(
        constants::SERVICE_REPLICATED_STORAGE,
        &[constants::GENERATED_RUNTIME_MODULE.to_string()],
    );

    project.virtual_modules.insert(
        net_spec.to_string(),
        VirtualModule {
            specifier: net_spec.to_string(),
            scope: Scope::Root,
            allowed_realms: vec![Realm::Server, Realm::Client, Realm::Shared],
            roblox_require: format!("require({runtime_expr})"),
            roblox_require_by_realm: BTreeMap::new(),
        },
    );

    project.features.get_or_default::<NetIr>();
}

pub fn extract(file: &ParsedFile, project: &mut ProjectIr, diagnostics: &mut Diagnostics) {
    let net_spec = constants::ROGRID_NET_SPECIFIER;
    let imports_net = file.analysis.requires.iter().any(|r| r.target == net_spec);

    if imports_net {
        let net_ir = project.features.get_or_default::<NetIr>();
        net_ir.net_importer_scopes.insert(file.source.scope.clone());
        project.add_active_realm(file.source.scope.clone(), Realm::Shared);
    }

    let mut endpoints = Vec::new();
    let mut seen_names = BTreeSet::new();
    let mut exported_spans = HashSet::new();
    for mutation in &file.analysis.ambiguous_mutations {
        if mutation.require_target != net_spec || mutation.method != constants::NET_METHOD_REMOTE {
            continue;
        }
        exported_spans.insert(mutation.decl_span);
        diagnostics.error(
            constants::DIAG_NET_UNEXPORTED_REMOTE,
            format!(
                "remote export `{}` is conditionally modified after declaration; exported remotes must be unconditionally bound on the module return table",
                mutation.export_name
            ),
            Some(file.source.relative_path.clone()),
            Some(mutation.mutation_span),
        );
    }

    for call in &file.analysis.exported_calls {
        if call.require_target != net_spec || call.method != constants::NET_METHOD_REMOTE {
            continue;
        }
        exported_spans.insert(call.span);

        if file.source.kind == ModuleKind::Entrypoint {
            diagnostics.error(
                constants::DIAG_NET_ENTRYPOINT_FORBIDDEN,
                format!(
                    "`Net.remote(...)` cannot be declared in entrypoint `{}`; move remote declarations into a regular `.luau` module",
                    display_forward_slashes(&file.source.relative_path)
                ),
                Some(file.source.relative_path.clone()),
                Some(call.span),
            );
            continue;
        }

        let direction = match file.source.realm {
            Realm::Server => EndpointDirection::ClientToServer,
            Realm::Client => EndpointDirection::ServerToClient,
            other => {
                diagnostics.error(
                    constants::DIAG_NET_INVALID_REALM,
                    format!(
                        "`{}` cannot declare `remote` endpoints (only `server` and `client` modules can)",
                        other
                    ),
                    Some(file.source.relative_path.clone()),
                    Some(call.span),
                );
                continue;
            }
        };

        if !seen_names.insert(call.export_name.clone()) {
            diagnostics.error(
                constants::DIAG_NET_DUPLICATE_ENDPOINT,
                format!(
                    "duplicate remote endpoint `{}` in `{}`",
                    call.export_name,
                    file.source.relative_path.display()
                ),
                Some(file.source.relative_path.clone()),
                Some(call.span),
            );
            continue;
        }

        if let Some(ep) =
            extract_remote_call(call, direction, &file.source.relative_path, diagnostics)
        {
            endpoints.push(ep);
        }
    }

    for call in &file.analysis.member_calls {
        if call.require_target != net_spec || call.method != constants::NET_METHOD_REMOTE {
            continue;
        }
        if exported_spans.contains(&call.span) {
            continue;
        }

        if file.source.kind == ModuleKind::Entrypoint {
            diagnostics.error(
                constants::DIAG_NET_ENTRYPOINT_FORBIDDEN,
                format!(
                    "`Net.remote(...)` cannot be declared in entrypoint `{}`; move remote declarations into a regular `.luau` module",
                    display_forward_slashes(&file.source.relative_path)
                ),
                Some(file.source.relative_path.clone()),
                Some(call.span),
            );
            continue;
        }

        if !matches!(file.source.realm, Realm::Server | Realm::Client) {
            diagnostics.error(
                constants::DIAG_NET_INVALID_REALM,
                format!(
                    "`{}` cannot declare `remote` endpoints (only `server` and `client` modules can)",
                    file.source.realm
                ),
                Some(file.source.relative_path.clone()),
                Some(call.span),
            );
            continue;
        }

        let message = if !call.top_level {
            "`Net.remote(...)` must be declared at module top level and exported on the module's return table"
        } else {
            "`Net.remote(...)` must be exported on the module's return table (e.g. `return { name = Net.remote(...) }` or `return { name = myRemote }`)"
        };
        diagnostics.error(
            constants::DIAG_NET_UNEXPORTED_REMOTE,
            message,
            Some(file.source.relative_path.clone()),
            Some(call.span),
        );
    }

    if endpoints.is_empty() {
        return;
    }

    let has_s2c = endpoints
        .iter()
        .any(|ep| ep.direction == EndpointDirection::ServerToClient);

    let (net_specifier, net_rel_path, roblox_require) = build_net_paths(
        &file.source.scope,
        file.source.realm,
        &file.source.module_path,
    );

    let allowed_realms = match file.source.realm {
        Realm::Server => vec![Realm::Client],
        Realm::Client => vec![Realm::Server],
        _ => Vec::new(),
    };

    project.virtual_modules.insert(
        net_specifier.clone(),
        VirtualModule {
            specifier: net_specifier.clone(),
            scope: file.source.scope.clone(),
            allowed_realms,
            roblox_require,
            roblox_require_by_realm: BTreeMap::new(),
        },
    );

    // Mount only the realms actually needed for this scope's places.
    project.add_active_realm(file.source.scope.clone(), Realm::Shared);
    project.add_active_realm(file.source.scope.clone(), Realm::Server);
    if has_s2c {
        project.add_active_realm(file.source.scope.clone(), Realm::Client);
    }

    let net_ir = project.features.get_or_default::<NetIr>();
    net_ir.modules.insert(
        file.source.relative_path.clone(),
        NetModuleIr {
            net_specifier,
            net_rel_path,
            endpoints,
        },
    );
}

fn extract_remote_call(
    call: &ExportedCall,
    direction: EndpointDirection,
    file_path: &Path,
    diagnostics: &mut Diagnostics,
) -> Option<EndpointIr> {
    let (opts_items, func) = match call.args.as_slice() {
        [fn_arg] => match fn_arg.unwrap_group() {
            Expr::Function { func } => (None, func),
            _ => {
                emit_invalid_remote(call, file_path, diagnostics);
                return None;
            }
        },
        [opts_arg, fn_arg] => match (opts_arg.unwrap_group(), fn_arg.unwrap_group()) {
            (Expr::Table { items, .. }, Expr::Function { func }) => (Some(items.as_slice()), func),
            _ => {
                emit_invalid_remote(call, file_path, diagnostics);
                return None;
            }
        },
        _ => {
            emit_invalid_remote(call, file_path, diagnostics);
            return None;
        }
    };

    let options = parse_options(opts_items, file_path, diagnostics);

    let params = func
        .params
        .iter()
        .map(|p| ParamIr {
            name: p.name.clone(),
            ty: p
                .annotation
                .as_ref()
                .map(|ty| lower_ast_type(ty, &call.scope_requires)),
            span: p.span,
        })
        .collect();

    let return_types = func
        .return_types
        .iter()
        .map(|ty| lower_ast_type(ty, &call.scope_requires))
        .collect();

    Some(EndpointIr {
        name: call.export_name.clone(),
        direction,
        options,
        params,
        return_types,
        is_vararg: func.is_vararg,
        span: call.span,
        resolved: None,
    })
}

fn emit_invalid_remote(call: &ExportedCall, file_path: &Path, diagnostics: &mut Diagnostics) {
    diagnostics.error(
        constants::DIAG_NET_INVALID_REMOTE,
        format!(
            "`{}` must pass an inline function (or an options table followed by an inline function) to `remote(...)`",
            call.export_name
        ),
        Some(file_path.to_path_buf()),
        Some(call.span),
    );
}

fn parse_options(
    items: Option<&[TableItem]>,
    file_path: &Path,
    diagnostics: &mut Diagnostics,
) -> EndpointOptions {
    let mut opts = EndpointOptions::default();

    let Some(items) = items else {
        return opts;
    };

    for item in items {
        let Some(key) = item.record_key() else {
            diagnostics.error(
                constants::DIAG_NET_INVALID_OPTION,
                "`remote` options table must only contain named fields",
                Some(file_path.to_path_buf()),
                Some(item.span),
            );
            continue;
        };

        match key {
            constants::NET_OPT_UNRELIABLE => match item.value.unwrap_group() {
                Expr::Bool { value, .. } => opts.unreliable = *value,
                _ => diagnostics.error(
                    constants::DIAG_NET_INVALID_OPTION,
                    format!(
                        "option `{}` must be a boolean literal",
                        constants::NET_OPT_UNRELIABLE
                    ),
                    Some(file_path.to_path_buf()),
                    Some(item.span),
                ),
            },
            constants::NET_OPT_AWAIT => match item.value.unwrap_group() {
                Expr::Bool { value, .. } => opts.await_void = *value,
                _ => diagnostics.error(
                    constants::DIAG_NET_INVALID_OPTION,
                    format!(
                        "option `{}` must be a boolean literal",
                        constants::NET_OPT_AWAIT
                    ),
                    Some(file_path.to_path_buf()),
                    Some(item.span),
                ),
            },
            constants::NET_OPT_CHECK => {
                if let Some(min_checks) = validate_check_expr(&item.value) {
                    opts.has_check = min_checks > 0;
                    opts.min_checks = min_checks;
                } else {
                    diagnostics.error(
                        constants::DIAG_NET_INVALID_OPTION,
                        format!(
                            "option `{}` must be a check function or table of check functions",
                            constants::NET_OPT_CHECK
                        ),
                        Some(file_path.to_path_buf()),
                        Some(item.span),
                    );
                }
            }
            unknown => {
                diagnostics.error(
                    constants::DIAG_NET_INVALID_OPTION,
                    format!("unknown `remote` option `{unknown}`"),
                    Some(file_path.to_path_buf()),
                    Some(item.span),
                );
            }
        }
    }

    opts
}

/// Validates the expression supplied to `check = <expr>`.
/// Returns `Some(0)` for explicit `nil`, `Some(n)` for a plausible callable/table
/// expression (requiring at least `n` check functions at runtime, where `n` is the
/// item count for table literals and `1` otherwise), and `None` for clearly
/// non-callable literals, empty tables, or arithmetic/string operations.
fn validate_check_expr(expr: &Expr) -> Option<usize> {
    match expr.unwrap_group() {
        Expr::Nil { .. } => Some(0),
        Expr::TypeAssertion { expr, .. } => validate_check_expr(expr),
        Expr::Bool { .. }
        | Expr::Number { .. }
        | Expr::String { .. }
        | Expr::Unary { .. }
        | Expr::Binary { .. }
        | Expr::InterpString { .. } => None,
        Expr::Table { items, .. } => {
            if items.is_empty() {
                None
            } else {
                Some(items.len())
            }
        }
        Expr::Function { .. }
        | Expr::Local { .. }
        | Expr::Global { .. }
        | Expr::IndexName { .. }
        | Expr::IndexExpr { .. }
        | Expr::Call { .. }
        | Expr::IfElse { .. }
        | Expr::Instantiate { .. }
        | Expr::Varargs { .. }
        | Expr::Other { .. } => Some(1),
        Expr::Group { .. } => unreachable!("unwrap_group stripped Group"),
    }
}

fn build_net_paths(scope: &Scope, realm: Realm, module_path: &Path) -> (String, PathBuf, String) {
    let logical = logical_key(module_path);
    let mut segments: Vec<String> = Vec::new();

    match scope {
        Scope::Root => {}
        Scope::Group(name) | Scope::Place(name) => segments.push(name.clone()),
    }
    segments.push(realm.dir_name().to_string());
    segments.extend(path_segments(&logical));

    let specifier = format!("@{}/{}", constants::ALIAS_NET, segments.join("/"));
    let mut rel_path = PathBuf::new();
    for seg in &segments {
        rel_path.push(seg);
    }

    let mut instance_segments = Vec::with_capacity(segments.len() + 1);
    instance_segments.push(constants::GENERATED_NET_DIR.to_string());
    instance_segments.extend(segments);

    let expr =
        luau::service_instance_expr(constants::SERVICE_REPLICATED_STORAGE, &instance_segments);
    (specifier, rel_path, format!("require({expr})"))
}
