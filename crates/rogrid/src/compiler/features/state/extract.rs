use std::collections::BTreeSet;
use std::path::Path;

use rogrid_luau::{Expr, MemberCall, Span, TableItem};

use crate::compiler::diagnostics::Diagnostics;
use crate::compiler::features::state::ir::{StateDeclIr, StateIr, StateKind, StateVisibility};
use crate::compiler::ir::{ParsedFile, ProjectIr, Realm, Scope, VirtualModule};
use crate::compiler::layout::rogrid_realm_stub_dir;
use crate::compiler::luau;
use crate::compiler::types::{TypeExpr, lower_ast_type};
use crate::constants;

/// Registers `@rogrid/state` and per-realm `@rogrid` `.luaurc` overrides so server and
/// client scripts each see exact autocomplete for `State.<name>` and realm-appropriate methods.
pub fn init(project: &mut ProjectIr) {
    let state_spec = constants::ROGRID_STATE_SPECIFIER;
    if project.virtual_modules.contains_key(state_spec) {
        return;
    }

    let out_dir = project.config.out_dir_path();
    let stubs_root = out_dir.join(constants::STUBS_DIR_NAME);

    project
        .luaurc_aliases
        .entry(constants::ALIAS_ROGRID.to_string())
        .or_insert_with(|| stubs_root.join(constants::ALIAS_ROGRID));
    project
        .virtual_alias_prefixes
        .insert(constants::ALIAS_ROGRID.to_string());

    let scopes: Vec<Scope> = project.scope_roots.keys().cloned().collect();
    for scope in scopes {
        for realm in [Realm::Server, Realm::Client] {
            project.realm_luaurc_aliases.insert(
                (scope.clone(), realm, constants::ALIAS_ROGRID.to_string()),
                rogrid_realm_stub_dir(&out_dir, &scope, realm),
            );
        }
    }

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

    let mut extracted_decls = Vec::new();
    for call in &file.ast.member_calls {
        // Match exact `LocalId` require target so shadowed local bindings named `State`
        // cannot be mistaken for `@rogrid/state`.
        if call.require_target != state_spec {
            continue;
        }

        match call.method.as_str() {
            constants::STATE_METHOD_GLOBAL
            | constants::STATE_METHOD_PLAYER
            | constants::STATE_METHOD_DICT => {
                let kind = match call.method.as_str() {
                    constants::STATE_METHOD_GLOBAL => StateKind::Global,
                    constants::STATE_METHOD_PLAYER => StateKind::Player,
                    _ => StateKind::Dict,
                };
                if let Some(decl) = extract_state_decl(
                    call,
                    kind,
                    file.source.realm,
                    &file.source.relative_path,
                    &file.source.scope,
                    diagnostics,
                ) {
                    extracted_decls.push(decl);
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

    if extracted_decls.is_empty() {
        return;
    }

    project.add_active_realm(file.source.scope.clone(), Realm::Shared);
    project.add_active_realm(file.source.scope.clone(), Realm::Server);
    project.add_active_realm(file.source.scope.clone(), Realm::Client);

    let state_ir = project.features.get_or_default::<StateIr>();
    state_ir
        .decl_modules
        .insert(file.source.relative_path.clone());
    state_ir.decls.extend(extracted_decls);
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
    call: &MemberCall,
    kind: StateKind,
    realm: Realm,
    file_path: &Path,
    scope: &Scope,
    diagnostics: &mut Diagnostics,
) -> Option<StateDeclIr> {
    if realm != Realm::Server {
        diagnostics.error(
            constants::DIAG_STATE_INVALID_REALM,
            format!(
                "`State.{}` can only be declared in `server` modules (found in `{realm}`)",
                call.method
            ),
            Some(file_path.to_path_buf()),
            Some(call.span),
        );
        return None;
    }

    if !call.top_level {
        diagnostics.error(
            constants::DIAG_STATE_NON_TOP_LEVEL,
            format!(
                "`State.{}` must be declared at module top level so RoGrid can type and replicate it",
                call.method
            ),
            Some(file_path.to_path_buf()),
            Some(call.span),
        );
        return None;
    }

    let (name_arg, opts_arg, initial_arg) = match call.args.as_slice() {
        [name_arg, initial_arg] => (name_arg, None, initial_arg),
        [name_arg, opts_arg, initial_arg] => (name_arg, Some(opts_arg), initial_arg),
        _ => {
            diagnostics.error(
                constants::DIAG_STATE_INVALID_CALL,
                format!(
                    "`State.{}` expects `(name, initial)` or `(name, options, initial)`",
                    call.method
                ),
                Some(file_path.to_path_buf()),
                Some(call.span),
            );
            return None;
        }
    };

    let name = match name_arg.unwrap_group() {
        Expr::String { value, .. } => value.clone(),
        _ => {
            diagnostics.error(
                constants::DIAG_STATE_INVALID_NAME,
                format!(
                    "first argument to `State.{}` must be a string literal state name",
                    call.method
                ),
                Some(file_path.to_path_buf()),
                Some(name_arg.span()),
            );
            return None;
        }
    };

    if !luau::is_identifier(&name) {
        diagnostics.error(
            constants::DIAG_STATE_INVALID_NAME,
            format!(
                "state name `{name}` must be a valid Luau identifier (letters, digits, underscores)"
            ),
            Some(file_path.to_path_buf()),
            Some(name_arg.span()),
        );
        return None;
    }

    if constants::STATE_RESERVED_NAMES.contains(&name.as_str()) {
        diagnostics.error(
            constants::DIAG_STATE_RESERVED_NAME,
            format!("state name `{name}` is reserved by `@rogrid/state`"),
            Some(file_path.to_path_buf()),
            Some(name_arg.span()),
        );
        return None;
    }

    let visibility = parse_visibility_options(kind, opts_arg, file_path, diagnostics);
    let binding_annotation = call.binding_annotation.as_ref().map(lower_ast_type);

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
