use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use rogrid_luau::{AstType, ExportedCall, Expr, MemberCall, Span, TableItem};

use crate::compiler::diagnostics::Diagnostics;
use crate::compiler::features::state::ir::{
    StateDeclIr, StateIr, StateKind, StateModuleIr, StateVisibility,
};
use crate::compiler::ir::{ModuleKind, ParsedFile, ProjectIr, Realm, Scope, VirtualModule};
use crate::compiler::layout::{display_forward_slashes, logical_key, path_segments};
use crate::compiler::luau;
use crate::compiler::types::{TypeExpr, lower_ast_type};
use crate::constants;

/// Registers `@rogrid` and `@state` aliases and the `@rogrid/state` virtual module
/// unconditionally so even empty projects emit `.luaurc` aliases and the editor stub.
pub fn init(project: &mut ProjectIr) {
    let state_spec = constants::ROGRID_STATE_SPECIFIER;
    if project.virtual_modules.contains_key(state_spec) {
        return;
    }

    let stubs_root = project
        .config
        .out_dir_path()
        .join(constants::STUBS_DIR_NAME);

    project
        .luaurc_aliases
        .entry(constants::ALIAS_ROGRID.to_string())
        .or_insert_with(|| stubs_root.join(constants::ALIAS_ROGRID));
    project.luaurc_aliases.insert(
        constants::ALIAS_STATE.to_string(),
        stubs_root.join(constants::ALIAS_STATE),
    );

    project
        .virtual_alias_prefixes
        .insert(constants::ALIAS_ROGRID.to_string());
    project
        .virtual_alias_prefixes
        .insert(constants::ALIAS_STATE.to_string());

    let runtime_expr = luau::service_instance_expr(
        constants::SERVICE_REPLICATED_STORAGE,
        &[constants::GENERATED_STATE_RUNTIME_MODULE.to_string()],
    );

    project.virtual_modules.insert(
        state_spec.to_string(),
        VirtualModule {
            specifier: state_spec.to_string(),
            scope: Scope::Root,
            allowed_realms: vec![Realm::Server, Realm::Client],
            roblox_require: format!("require({runtime_expr})"),
        },
    );

    project.features.get_or_default::<StateIr>();
}

pub fn extract(file: &ParsedFile, project: &mut ProjectIr, diagnostics: &mut Diagnostics) {
    let state_spec = constants::ROGRID_STATE_SPECIFIER;
    let imports_state = file.ast.requires.iter().any(|r| r.target == state_spec)
        || file
            .ast
            .require_bindings
            .iter()
            .any(|rb| rb.target == state_spec);

    if imports_state {
        let state_ir = project.features.get_or_default::<StateIr>();
        state_ir
            .state_importer_scopes
            .insert(file.source.scope.clone());
        project.add_active_realm(file.source.scope.clone(), Realm::Shared);
    }

    // Index binding annotations captured on top-level `MemberCall`s (covering both
    // `local x: T = State.dict(...)` and `State.dict(...) :: T`).
    let member_annotations: HashMap<Span, &AstType> = file
        .ast
        .member_calls
        .iter()
        .filter_map(|call| call.binding_annotation.as_ref().map(|ann| (call.span, ann)))
        .collect();

    let mut decls = Vec::new();
    let mut seen_names = BTreeSet::new();
    let mut exported_spans = HashSet::new();

    for call in &file.ast.exported_calls {
        if call.require_target != state_spec {
            continue;
        }
        let Some(kind) = state_kind_from_method(&call.method) else {
            continue;
        };

        if file.source.kind == ModuleKind::Entrypoint {
            exported_spans.insert(call.span);
            diagnostics.error(
                constants::DIAG_STATE_ENTRYPOINT_FORBIDDEN,
                format!(
                    "`State.{}` cannot be declared in entrypoint `{}`; move state declarations into a regular `.luau` module",
                    call.method,
                    display_forward_slashes(&file.source.relative_path)
                ),
                Some(file.source.relative_path.clone()),
                Some(call.span),
            );
            continue;
        }

        if file.source.realm != Realm::Server {
            exported_spans.insert(call.span);
            diagnostics.error(
                constants::DIAG_STATE_INVALID_REALM,
                format!(
                    "`State.{}` can only be declared in `server` modules (found in `{}`)",
                    call.method, file.source.realm
                ),
                Some(file.source.relative_path.clone()),
                Some(call.span),
            );
            continue;
        }

        if !seen_names.insert(call.export_name.clone()) {
            exported_spans.insert(call.span);
            diagnostics.error(
                constants::DIAG_STATE_DUPLICATE_NAME,
                format!(
                    "duplicate state export `{}` in `{}`",
                    call.export_name,
                    file.source.relative_path.display()
                ),
                Some(file.source.relative_path.clone()),
                Some(call.span),
            );
            continue;
        }

        if !exported_spans.insert(call.span) {
            diagnostics.error(
                constants::DIAG_STATE_DUPLICATE_NAME,
                format!(
                    "state handle `{}` cannot be exported under multiple names",
                    call.export_name
                ),
                Some(file.source.relative_path.clone()),
                Some(call.span),
            );
            continue;
        }

        let binding_annotation = member_annotations.get(&call.span).copied();
        if let Some(decl) = extract_state_decl(
            call,
            kind,
            binding_annotation,
            &file.source.relative_path,
            &file.source.scope,
            diagnostics,
        ) {
            decls.push(decl);
        }
    }

    for call in &file.ast.member_calls {
        if call.require_target != state_spec {
            continue;
        }

        match call.method.as_str() {
            constants::STATE_METHOD_GLOBAL
            | constants::STATE_METHOD_PLAYER
            | constants::STATE_METHOD_DICT => {
                if exported_spans.contains(&call.span) {
                    continue;
                }
                if file.source.kind == ModuleKind::Entrypoint {
                    diagnostics.error(
                        constants::DIAG_STATE_ENTRYPOINT_FORBIDDEN,
                        format!(
                            "`State.{}` cannot be declared in entrypoint `{}`; move state declarations into a regular `.luau` module",
                            call.method,
                            display_forward_slashes(&file.source.relative_path)
                        ),
                        Some(file.source.relative_path.clone()),
                        Some(call.span),
                    );
                } else if file.source.realm != Realm::Server {
                    diagnostics.error(
                        constants::DIAG_STATE_INVALID_REALM,
                        format!(
                            "`State.{}` can only be declared in `server` modules (found in `{}`)",
                            call.method, file.source.realm
                        ),
                        Some(file.source.relative_path.clone()),
                        Some(call.span),
                    );
                } else if !call.top_level {
                    diagnostics.error(
                        constants::DIAG_STATE_NON_TOP_LEVEL,
                        format!(
                            "`State.{}` must be declared at module top level and exported on the module's return table",
                            call.method
                        ),
                        Some(file.source.relative_path.clone()),
                        Some(call.span),
                    );
                } else {
                    diagnostics.error(
                        constants::DIAG_STATE_UNEXPORTED_STATE,
                        format!(
                            "`State.{}(...)` must be exported on the module's return table (e.g. `return {{ name = State.{}(...) }}` or `export const name = State.{}(...)`)",
                            call.method, call.method, call.method
                        ),
                        Some(file.source.relative_path.clone()),
                        Some(call.span),
                    );
                }
            }
            constants::STATE_METHOD_SHOW | constants::STATE_METHOD_HIDE => {
                validate_visibility_call(
                    call,
                    file.source.realm,
                    &file.source.relative_path,
                    2,
                    3,
                    diagnostics,
                );
            }
            constants::STATE_METHOD_WATCH => {
                validate_watch_call(
                    call,
                    file.source.realm,
                    &file.source.relative_path,
                    diagnostics,
                );
            }
            _ => {}
        }
    }

    if decls.is_empty() {
        return;
    }

    let (state_specifier, state_rel_path, roblox_require) = build_state_paths(
        &file.source.scope,
        file.source.realm,
        &file.source.module_path,
    );

    project.virtual_modules.insert(
        state_specifier.clone(),
        VirtualModule {
            specifier: state_specifier.clone(),
            scope: file.source.scope.clone(),
            allowed_realms: vec![Realm::Client],
            roblox_require,
        },
    );

    project.add_active_realm(file.source.scope.clone(), Realm::Shared);
    project.add_active_realm(file.source.scope.clone(), Realm::Server);
    project.add_active_realm(file.source.scope.clone(), Realm::Client);

    let state_ir = project.features.get_or_default::<StateIr>();
    state_ir.modules.insert(
        file.source.relative_path.clone(),
        StateModuleIr {
            state_specifier,
            state_rel_path,
            decls,
        },
    );
}

fn state_kind_from_method(method: &str) -> Option<StateKind> {
    match method {
        constants::STATE_METHOD_GLOBAL => Some(StateKind::Global),
        constants::STATE_METHOD_PLAYER => Some(StateKind::Player),
        constants::STATE_METHOD_DICT => Some(StateKind::Dict),
        _ => None,
    }
}

fn validate_visibility_call(
    call: &MemberCall,
    realm: Realm,
    file_path: &Path,
    min_args: usize,
    max_args: usize,
    diagnostics: &mut Diagnostics,
) {
    if realm != Realm::Server {
        diagnostics.error(
            constants::DIAG_STATE_INVALID_REALM,
            format!(
                "`State.{}` can only be called in `server` modules (found in `{realm}`)",
                call.method
            ),
            Some(file_path.to_path_buf()),
            Some(call.span),
        );
        return;
    }

    if call.args.len() < min_args || call.args.len() > max_args {
        diagnostics.error(
            constants::DIAG_STATE_INVALID_CALL,
            format!(
                "`State.{}` expects {min_args} or {max_args} arguments, found {}",
                call.method,
                call.args.len()
            ),
            Some(file_path.to_path_buf()),
            Some(call.span),
        );
    }
}

fn validate_watch_call(
    call: &MemberCall,
    realm: Realm,
    file_path: &Path,
    diagnostics: &mut Diagnostics,
) {
    if realm != Realm::Client {
        diagnostics.error(
            constants::DIAG_STATE_INVALID_REALM,
            format!(
                "`State.{}` can only be called in `client` modules (found in `{realm}`)",
                call.method
            ),
            Some(file_path.to_path_buf()),
            Some(call.span),
        );
        return;
    }

    if call.args.len() != 1 {
        diagnostics.error(
            constants::DIAG_STATE_INVALID_CALL,
            format!(
                "`State.{}` expects 1 argument (a callback function), found {}",
                call.method,
                call.args.len()
            ),
            Some(file_path.to_path_buf()),
            Some(call.span),
        );
    }
}

fn extract_state_decl(
    call: &ExportedCall,
    kind: StateKind,
    binding_annotation: Option<&AstType>,
    file_path: &Path,
    scope: &Scope,
    diagnostics: &mut Diagnostics,
) -> Option<StateDeclIr> {
    let (opts_arg, initial_arg) = match call.args.as_slice() {
        [initial_arg] => (None, initial_arg),
        [opts_arg, initial_arg] => (Some(opts_arg), initial_arg),
        _ => {
            diagnostics.error(
                constants::DIAG_STATE_INVALID_CALL,
                format!(
                    "`State.{}` expects `(initial)` or `(options, initial)`",
                    call.method
                ),
                Some(file_path.to_path_buf()),
                Some(call.span),
            );
            return None;
        }
    };

    let name = call.export_name.clone();
    let visibility = parse_visibility_options(kind, opts_arg, file_path, diagnostics);
    let binding_annotation = binding_annotation.map(lower_ast_type);

    let (nullable, initial_type) = match kind {
        StateKind::Global => {
            if initial_arg.is_nil_literal() {
                diagnostics.error(
                    constants::DIAG_STATE_UNSUPPORTED_TYPE,
                    format!("global state `{name}` must start with a table, not `nil`"),
                    Some(file_path.to_path_buf()),
                    Some(initial_arg.span()),
                );
                return None;
            }
            let ty = if binding_annotation.is_some() {
                None
            } else {
                Some(infer_type_from_expr(
                    initial_arg,
                    file_path,
                    &name,
                    None,
                    diagnostics,
                )?)
            };
            (false, ty)
        }
        StateKind::Player => match initial_arg.unwrap_group() {
            Expr::TypeAssertion { expr, ty, .. } if expr.is_nil_literal() => {
                (true, Some(lower_ast_type(ty)))
            }
            Expr::Nil { span } => {
                if binding_annotation.is_some() {
                    (true, None)
                } else {
                    diagnostics.error(
                        constants::DIAG_STATE_UNSUPPORTED_TYPE,
                        format!(
                            "nullable player state `{name}` must specify a type (for example `nil :: Save?`)"
                        ),
                        Some(file_path.to_path_buf()),
                        Some(*span),
                    );
                    return None;
                }
            }
            _ => {
                let ty = if binding_annotation.is_some() {
                    None
                } else {
                    Some(infer_type_from_expr(
                        initial_arg,
                        file_path,
                        &name,
                        None,
                        diagnostics,
                    )?)
                };
                (false, ty)
            }
        },
        StateKind::Dict => {
            if initial_arg.is_nil_literal() {
                diagnostics.error(
                    constants::DIAG_STATE_UNSUPPORTED_TYPE,
                    format!("dict state `{name}` cannot have a `nil` initial template"),
                    Some(file_path.to_path_buf()),
                    Some(initial_arg.span()),
                );
                return None;
            }
            let ty = if binding_annotation.is_some() {
                None
            } else {
                Some(infer_type_from_expr(
                    initial_arg,
                    file_path,
                    &name,
                    None,
                    diagnostics,
                )?)
            };
            (false, ty)
        }
    };

    Some(StateDeclIr {
        name,
        kind,
        visibility,
        nullable,
        binding_annotation,
        initial_type,
        resolved: None,
        source_module: file_path.to_path_buf(),
        scope: scope.clone(),
        span: call.span,
    })
}

fn parse_visibility_options(
    kind: StateKind,
    opts_arg: Option<&Expr>,
    file_path: &Path,
    diagnostics: &mut Diagnostics,
) -> StateVisibility {
    let default = match kind {
        StateKind::Global => StateVisibility::Public,
        StateKind::Player | StateKind::Dict => StateVisibility::Private,
    };

    let Some(arg) = opts_arg else {
        return default;
    };

    let Expr::Table { items, .. } = arg.unwrap_group() else {
        diagnostics.error(
            constants::DIAG_STATE_INVALID_OPTION,
            "state options argument must be a table literal",
            Some(file_path.to_path_buf()),
            Some(arg.span()),
        );
        return default;
    };

    let mut visibility = default;
    for item in items {
        let Some(key) = item.record_key() else {
            diagnostics.error(
                constants::DIAG_STATE_INVALID_OPTION,
                "state options table must only contain named fields",
                Some(file_path.to_path_buf()),
                Some(item.span),
            );
            continue;
        };

        match (kind, key) {
            (StateKind::Global, constants::STATE_OPT_PRIVATE) => match item.value.unwrap_group() {
                Expr::Bool { value, .. } => {
                    visibility = if *value {
                        StateVisibility::Private
                    } else {
                        StateVisibility::Public
                    };
                }
                _ => diagnostics.error(
                    constants::DIAG_STATE_INVALID_OPTION,
                    format!(
                        "option `{}` must be a boolean literal",
                        constants::STATE_OPT_PRIVATE
                    ),
                    Some(file_path.to_path_buf()),
                    Some(item.span),
                ),
            },
            (StateKind::Player | StateKind::Dict, constants::STATE_OPT_PUBLIC) => {
                match item.value.unwrap_group() {
                    Expr::Bool { value, .. } => {
                        visibility = if *value {
                            StateVisibility::Public
                        } else {
                            StateVisibility::Private
                        };
                    }
                    _ => diagnostics.error(
                        constants::DIAG_STATE_INVALID_OPTION,
                        format!(
                            "option `{}` must be a boolean literal",
                            constants::STATE_OPT_PUBLIC
                        ),
                        Some(file_path.to_path_buf()),
                        Some(item.span),
                    ),
                }
            }
            (_, unknown) => {
                let expected = match kind {
                    StateKind::Global => constants::STATE_OPT_PRIVATE,
                    StateKind::Player | StateKind::Dict => constants::STATE_OPT_PUBLIC,
                };
                diagnostics.error(
                    constants::DIAG_STATE_INVALID_OPTION,
                    format!(
                        "unknown option `{unknown}` on `State.{}` (supported option: `{expected}`)",
                        match kind {
                            StateKind::Global => constants::STATE_METHOD_GLOBAL,
                            StateKind::Player => constants::STATE_METHOD_PLAYER,
                            StateKind::Dict => constants::STATE_METHOD_DICT,
                        }
                    ),
                    Some(file_path.to_path_buf()),
                    Some(item.span),
                );
            }
        }
    }

    visibility
}

/// Infers a static `TypeExpr` from any Luau initial-value expression (top-level or nested field).
fn infer_type_from_expr(
    expr: &Expr,
    file_path: &Path,
    state_name: &str,
    field_name: Option<&str>,
    diagnostics: &mut Diagnostics,
) -> Option<TypeExpr> {
    let unwrapped = expr.unwrap_group();
    match unwrapped {
        Expr::TypeAssertion { ty, .. } => Some(lower_ast_type(ty)),
        Expr::Table { items, span } => {
            infer_table_type(items, *span, file_path, state_name, field_name, diagnostics)
        }
        Expr::Bool { span, .. } => Some(TypeExpr::Reference {
            prefix: None,
            name: "boolean".to_string(),
            span: *span,
        }),
        e if e.as_number_literal().is_some() => Some(TypeExpr::Reference {
            prefix: None,
            name: "number".to_string(),
            span: e.span(),
        }),
        Expr::String { span, .. } => Some(TypeExpr::Reference {
            prefix: None,
            name: "string".to_string(),
            span: *span,
        }),
        Expr::Nil { span } => {
            if let Some(field) = field_name {
                diagnostics.error(
                    constants::DIAG_STATE_UNSUPPORTED_TYPE,
                    format!(
                        "`nil` on field `{field}` of state `{state_name}` needs a type assertion (for example `nil :: Player?`)"
                    ),
                    Some(file_path.to_path_buf()),
                    Some(*span),
                );
                None
            } else {
                Some(TypeExpr::Nil { span: *span })
            }
        }
        other => {
            let message = match field_name {
                Some(field) => format!(
                    "cannot infer static type for field `{field}` of state `{state_name}`; add a type assertion (`:: Type`)"
                ),
                None => format!(
                    "cannot infer static type for state `{state_name}` from this expression; use a literal table or add a type assertion (`:: MyType`)"
                ),
            };
            diagnostics.error(
                constants::DIAG_STATE_UNSUPPORTED_TYPE,
                message,
                Some(file_path.to_path_buf()),
                Some(other.span()),
            );
            None
        }
    }
}

fn infer_table_type(
    items: &[TableItem],
    span: Span,
    file_path: &Path,
    state_name: &str,
    field_context: Option<&str>,
    diagnostics: &mut Diagnostics,
) -> Option<TypeExpr> {
    if let Some(bad) = items.iter().find(|item| item.record_key().is_none()) {
        diagnostics.error(
            constants::DIAG_STATE_UNSUPPORTED_TYPE,
            format!(
                "state `{state_name}` initial table contains non-named entries; annotate the table with a type assertion (e.g. `{{ ... }} :: {{ string }}`)"
            ),
            Some(file_path.to_path_buf()),
            Some(bad.span),
        );
        return None;
    }

    if items.is_empty() {
        let location = match field_context {
            Some(field_name) => format!("on field `{field_name}` of state `{state_name}`"),
            None => format!("for state `{state_name}`"),
        };
        diagnostics.error(
            constants::DIAG_STATE_UNSUPPORTED_TYPE,
            format!(
                "empty table {location} needs a type assertion (for example `{{}} :: {{ string }}`)"
            ),
            Some(file_path.to_path_buf()),
            Some(span),
        );
        return None;
    }

    let mut seen_keys = BTreeSet::new();
    let mut props = Vec::with_capacity(items.len());
    for item in items {
        let key = item.record_key().expect("checked non-record items above");
        if !seen_keys.insert(key) {
            diagnostics.error(
                constants::DIAG_STATE_UNSUPPORTED_TYPE,
                format!("duplicate field `{key}` in initial table for state `{state_name}`"),
                Some(file_path.to_path_buf()),
                Some(item.span),
            );
            return None;
        }
        let field_ty =
            infer_type_from_expr(&item.value, file_path, state_name, Some(key), diagnostics)?;
        props.push((key.to_string(), field_ty));
    }

    Some(TypeExpr::Table {
        props,
        indexer: None,
        span,
    })
}

fn build_state_paths(scope: &Scope, realm: Realm, module_path: &Path) -> (String, PathBuf, String) {
    let logical = logical_key(module_path);
    let mut segments: Vec<String> = Vec::new();

    match scope {
        Scope::Root => {}
        Scope::Group(name) | Scope::Place(name) => segments.push(name.clone()),
    }
    segments.push(realm.dir_name().to_string());
    segments.extend(path_segments(&logical));

    let specifier = format!("@{}/{}", constants::ALIAS_STATE, segments.join("/"));
    let mut rel_path = PathBuf::new();
    for seg in &segments {
        rel_path.push(seg);
    }

    let mut instance_segments = Vec::with_capacity(segments.len() + 1);
    instance_segments.push(constants::GENERATED_STATE_DIR.to_string());
    instance_segments.extend(segments);

    let expr =
        luau::service_instance_expr(constants::SERVICE_REPLICATED_STORAGE, &instance_segments);
    (specifier, rel_path, format!("require({expr})"))
}
