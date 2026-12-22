use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use rogrid_luau::{AstType, CallArg, ExportedCall, LiteralValue, TableField};

use crate::compiler::diagnostics::Diagnostics;
use crate::compiler::features::imports::resolve::logical_key;
use crate::compiler::features::net::ir::{
    EndpointDirection, EndpointIr, EndpointOptions, NetIr, NetModuleIr, ParamIr, TypeAliasIr,
    TypeExpr,
};
use crate::compiler::ir::{ParsedFile, ProjectIr, Realm, Scope, VirtualModule};
use crate::constants;

pub fn extract(file: &ParsedFile, project: &mut ProjectIr, diagnostics: &mut Diagnostics) {
    ensure_base_virtuals(project);

    let net_ir = project.features.get_or_default::<NetIr>();

    // Record require bindings (used to resolve `@rogrid` and cross-file `Types.Foo` references).
    let mut rogrid_bindings = BTreeSet::new();
    let bindings_entry = net_ir
        .require_bindings
        .entry(file.source.relative_path.clone())
        .or_default();

    for rb in &file.ast.require_bindings {
        bindings_entry.insert(rb.binding.clone(), rb.target.clone());
        if rb.target == format!("@{}", constants::ALIAS_ROGRID) {
            rogrid_bindings.insert(rb.binding.clone());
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

    if rogrid_bindings.is_empty() {
        return;
    }

    let mut endpoints = Vec::new();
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

        if let Some(ep) =
            extract_remote_call(call, direction, &file.source.relative_path, diagnostics)
        {
            endpoints.push(ep);
        }
    }

    if endpoints.is_empty() {
        return;
    }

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

    // Ensure `default.project.json` mounts runtime & bootstrap folders.
    project.extra_active_realms.insert(Realm::Shared);
    project.extra_active_realms.insert(Realm::Server);
    project.extra_active_realms.insert(Realm::Client);

    let net_ir = project.features.get_or_default::<NetIr>();
    net_ir.modules.insert(
        file.source.relative_path.clone(),
        NetModuleIr {
            relative_path: file.source.relative_path.clone(),
            scope: file.source.scope.clone(),
            realm: file.source.realm,
            module_path: file.source.module_path.clone(),
            net_specifier,
            net_rel_path,
            endpoints,
        },
    );
}

fn ensure_base_virtuals(project: &mut ProjectIr) {
    let rogrid_spec = format!("@{}", constants::ALIAS_ROGRID);
    if project.virtual_modules.contains_key(&rogrid_spec) {
        return;
    }

    let stubs_root = PathBuf::from(project.config.out_dir_name()).join(constants::STUBS_DIR_NAME);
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

    let runtime_require = format!(
        "require(game:GetService(\"{}\").{}.{})",
        constants::SERVICE_REPLICATED_STORAGE,
        constants::ROGRID_SERVICE_FOLDER,
        constants::GENERATED_RUNTIME_MODULE
    );

    project.virtual_modules.insert(
        rogrid_spec.clone(),
        VirtualModule {
            specifier: rogrid_spec,
            scope: Scope::Root,
            allowed_realms: vec![Realm::Server, Realm::Client, Realm::Shared],
            roblox_require: runtime_require,
        },
    );
}

fn extract_remote_call(
    call: &ExportedCall,
    direction: EndpointDirection,
    file_path: &Path,
    diagnostics: &mut Diagnostics,
) -> Option<EndpointIr> {
    let (opts_fields, fn_arg) = match call.args.as_slice() {
        [fn_arg @ CallArg::Function { .. }] => (None, fn_arg),
        [
            CallArg::Table { fields, .. },
            fn_arg @ CallArg::Function { .. },
        ] => (Some(fields.as_slice()), fn_arg),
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

    let options = parse_options(opts_fields, file_path, diagnostics);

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
    file_path: &Path,
    diagnostics: &mut Diagnostics,
) -> EndpointOptions {
    let mut opts = EndpointOptions::default();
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
    for comp in logical.components() {
        if let std::path::Component::Normal(s) = comp {
            segments.push(s.to_string_lossy().into_owned());
        }
    }

    let specifier = format!("@{}/{}", constants::ALIAS_NET, segments.join("/"));
    let mut rel_path = PathBuf::new();
    for seg in &segments {
        rel_path.push(seg);
    }

    let mut expr = format!(
        "game:GetService(\"{}\").{}.{}",
        constants::SERVICE_REPLICATED_STORAGE,
        constants::ROGRID_SERVICE_FOLDER,
        constants::GENERATED_NET_DIR
    );
    for seg in &segments {
        if seg.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && seg
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        {
            expr.push('.');
            expr.push_str(seg);
        } else {
            expr.push_str("[\"");
            expr.push_str(seg);
            expr.push_str("\"]");
        }
    }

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
                .map(|p| (p.name.clone(), lower_ast_type(&p.ty), p.span))
                .collect(),
            indexer: indexer.as_ref().map(|idx| {
                Box::new((
                    lower_ast_type(&idx.key),
                    lower_ast_type(&idx.value),
                    idx.span,
                ))
            }),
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
