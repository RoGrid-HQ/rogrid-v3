use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use rogrid_luau::{AstType, CallArg, ExportedCall, LiteralValue, Span, TableField};

use crate::compiler::diagnostics::Diagnostics;
use crate::compiler::features::net::ir::{
    EndpointDirection, EndpointIr, EndpointOptions, NetIr, NetModuleIr, ParamIr, TypeAliasIr,
    TypeExpr,
};
use crate::compiler::ir::{ParsedFile, ProjectIr, Realm, Scope, VirtualModule};
use crate::compiler::layout::{logical_key, path_segments};
use crate::compiler::luau;
use crate::constants;

/// Registers `@rogrid` and `@net` base aliases and virtual modules unconditionally
/// so even empty projects emit `.luaurc` aliases and the `@rogrid` editor stub.
pub fn init(project: &mut ProjectIr) {
    let rogrid_spec = format!("@{}", constants::ALIAS_ROGRID);
    if project.virtual_modules.contains_key(&rogrid_spec) {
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
        rogrid_spec.clone(),
        VirtualModule {
            specifier: rogrid_spec,
            scope: Scope::Root,
            allowed_realms: vec![Realm::Server, Realm::Client, Realm::Shared],
            roblox_require: format!("require({runtime_expr})"),
        },
    );

    project.features.get_or_default::<NetIr>();
}

pub fn extract(file: &ParsedFile, project: &mut ProjectIr, diagnostics: &mut Diagnostics) {
    let rogrid_spec = format!("@{}", constants::ALIAS_ROGRID);
    let mut imports_rogrid = file.ast.requires.iter().any(|r| r.target == rogrid_spec);

    let net_ir = project.features.get_or_default::<NetIr>();

    // Record require bindings (used to resolve `@rogrid` and cross-file `Types.Foo` references).
    let mut rogrid_bindings = BTreeSet::new();
    let bindings_entry = net_ir
        .require_bindings
        .entry(file.source.relative_path.clone())
        .or_default();

    for rb in &file.ast.require_bindings {
        bindings_entry.insert(rb.binding.clone(), rb.target.clone());
        if rb.target == rogrid_spec {
            rogrid_bindings.insert(rb.binding.clone());
            imports_rogrid = true;
        }
    }

    // Record type aliases across all modules (including `shared/`).
    if !file.ast.type_aliases.is_empty() {
        let aliases_entry = net_ir
            .type_aliases
            .entry(file.source.relative_path.clone())
            .or_default();
        for alias in &file.ast.type_aliases {
            aliases_entry.insert(
                alias.name.clone(),
                TypeAliasIr {
                    exported: alias.exported,
                    ty: lower_ast_type(&alias.ty),
                },
            );
        }
    }

    if imports_rogrid {
        net_ir
            .rogrid_importer_scopes
            .insert(file.source.scope.clone());
        project.add_active_realm(file.source.scope.clone(), Realm::Shared);
    }

    if rogrid_bindings.is_empty() {
        return;
    }

    let mut endpoints = Vec::new();
    let mut seen_names = BTreeSet::new();
    for call in &file.ast.exported_calls {
        if !rogrid_bindings.contains(&call.object) || call.method != constants::NET_METHOD_REMOTE {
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
    let (opts_fields, non_record_spans, fn_arg) = match call.args.as_slice() {
        [fn_arg @ CallArg::Function { .. }] => (None, &[][..], fn_arg),
        [
            CallArg::Table {
                fields,
                non_record_spans,
                ..
            },
            fn_arg @ CallArg::Function { .. },
        ] => (Some(fields.as_slice()), non_record_spans.as_slice(), fn_arg),
        _ => {
            diagnostics.error(
                constants::DIAG_NET_INVALID_REMOTE,
                format!(
                    "`{}` must pass an inline function (or an options table followed by an inline function) to `remote(...)`",
                    call.export_name
                ),
                Some(file_path.to_path_buf()),
                Some(call.span),
            );
            return None;
        }
    };

    let options = parse_options(opts_fields, non_record_spans, file_path, diagnostics);

    let CallArg::Function {
        params,
        return_types,
        is_vararg,
        ..
    } = fn_arg
    else {
        unreachable!()
    };

    let params = params
        .iter()
        .map(|p| ParamIr {
            name: p.name.clone(),
            ty: p.ty.as_ref().map(lower_ast_type),
            span: p.span,
        })
        .collect();

    let return_types = return_types.iter().map(lower_ast_type).collect();

    Some(EndpointIr {
        name: call.export_name.clone(),
        direction,
        options,
        params,
        return_types,
        is_vararg: *is_vararg,
        span: call.span,
    })
}

fn parse_options(
    fields: Option<&[TableField]>,
    non_record_spans: &[Span],
    file_path: &Path,
    diagnostics: &mut Diagnostics,
) -> EndpointOptions {
    let mut opts = EndpointOptions::default();

    for &span in non_record_spans {
        diagnostics.error(
            constants::DIAG_NET_INVALID_OPTION,
            "`remote` options table must only contain named fields",
            Some(file_path.to_path_buf()),
            Some(span),
        );
    }

    let Some(fields) = fields else {
        return opts;
    };

    for field in fields {
        match field.key.as_str() {
            constants::NET_OPT_UNRELIABLE => match field.value {
                LiteralValue::Bool { value } => opts.unreliable = value,
                _ => diagnostics.error(
                    constants::DIAG_NET_INVALID_OPTION,
                    format!(
                        "option `{}` must be a boolean literal",
                        constants::NET_OPT_UNRELIABLE
                    ),
                    Some(file_path.to_path_buf()),
                    Some(field.span),
                ),
            },
            constants::NET_OPT_AWAIT => match field.value {
                LiteralValue::Bool { value } => opts.await_void = value,
                _ => diagnostics.error(
                    constants::DIAG_NET_INVALID_OPTION,
                    format!(
                        "option `{}` must be a boolean literal",
                        constants::NET_OPT_AWAIT
                    ),
                    Some(file_path.to_path_buf()),
                    Some(field.span),
                ),
            },
            constants::NET_OPT_CHECK => match field.value {
                LiteralValue::Other => opts.has_check = true,
                LiteralValue::Nil => {}
                _ => diagnostics.error(
                    constants::DIAG_NET_INVALID_OPTION,
                    format!(
                        "option `{}` must be a check function or table of check functions",
                        constants::NET_OPT_CHECK
                    ),
                    Some(file_path.to_path_buf()),
                    Some(field.span),
                ),
            },
            unknown => {
                diagnostics.error(
                    constants::DIAG_NET_INVALID_OPTION,
                    format!("unknown `remote` option `{unknown}`"),
                    Some(file_path.to_path_buf()),
                    Some(field.span),
                );
            }
        }
    }

    opts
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

fn lower_ast_type(ty: &AstType) -> TypeExpr {
    match ty {
        AstType::Nil { span } => TypeExpr::Nil { span: *span },
        AstType::Reference {
            prefix,
            name,
            params,
            span,
        } => {
            if !params.is_empty() {
                return TypeExpr::Unsupported { span: *span };
            }
            TypeExpr::Reference {
                prefix: prefix.clone(),
                name: name.clone(),
                span: *span,
            }
        }
        AstType::LiteralBool { value, span } => TypeExpr::LiteralBool {
            value: *value,
            span: *span,
        },
        AstType::LiteralString { value, span } => TypeExpr::LiteralString {
            value: value.clone(),
            span: *span,
        },
        AstType::Union { types, span } => TypeExpr::Union {
            types: types.iter().map(lower_ast_type).collect(),
            span: *span,
        },
        AstType::Intersection { types, span } => TypeExpr::Intersection {
            types: types.iter().map(lower_ast_type).collect(),
            span: *span,
        },
        AstType::Table {
            props,
            indexer,
            span,
        } => TypeExpr::Table {
            props: props
                .iter()
                .map(|p| (p.name.clone(), lower_ast_type(&p.ty)))
                .collect(),
            indexer: indexer
                .as_ref()
                .map(|idx| Box::new((lower_ast_type(&idx.key), lower_ast_type(&idx.value)))),
            span: *span,
        },
        AstType::Unsupported { span } => TypeExpr::Unsupported { span: *span },
        AstType::Unknown => TypeExpr::Unsupported {
            span: rogrid_luau::Span {
                begin: rogrid_luau::Position { line: 0, column: 0 },
                end: rogrid_luau::Position { line: 0, column: 0 },
            },
        },
    }
}
