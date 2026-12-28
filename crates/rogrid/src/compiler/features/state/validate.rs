use std::path::PathBuf;

use rogrid_luau::Span;

use super::ir::{
    HintKey, ResolvedStateSchema, StateDeclIr, StateIr, StateKind, StoreRef, StoreUse,
};
use crate::compiler::diagnostics::Diagnostics;
use crate::compiler::ir::{ModuleIr, ModuleKind, ProjectIr, TextEdit};
use crate::compiler::resolve::ResolvedTarget;
use crate::compiler::types::{LuauType, resolve_type};
use crate::constants;

struct SchemaError {
    code: &'static str,
    message: String,
    span: Span,
}

pub fn validate(project: &mut ProjectIr, diagnostics: &mut Diagnostics) {
    validate_uses(project, diagnostics);
    let mut resolved_schemas: Vec<(PathBuf, usize, ResolvedStateSchema)> = Vec::new();

    if let Some(state_ir) = project.features.get::<StateIr>() {
        for (mod_path, state_mod) in &state_ir.modules {
            for (idx, decl) in state_mod.decls.iter().enumerate() {
                match resolve_state_schema(decl, project) {
                    Ok(schema) => resolved_schemas.push((mod_path.clone(), idx, schema)),
                    Err(err) => diagnostics.error(
                        err.code,
                        err.message,
                        Some(decl.source_module.clone()),
                        Some(err.span),
                    ),
                }
            }
        }
    }

    if let Some(state_ir) = project.features.get_mut::<StateIr>() {
        for (mod_path, idx, schema) in resolved_schemas {
            if let Some(state_mod) = state_ir.modules.get_mut(&mod_path)
                && let Some(decl) = state_mod.decls.get_mut(idx)
            {
                decl.resolved = Some(schema);
            }
        }
    }
}

fn validate_state_value_type(ty: &LuauType, name: &str, span: Span) -> Result<(), SchemaError> {
    if ty.contains_buffer() {
        return Err(SchemaError {
            code: constants::DIAG_STATE_UNSUPPORTED_TYPE,
            message: format!(
                "state `{name}` cannot contain `buffer` (`table.freeze` cannot freeze buffers; use `string` in state or `@rogrid/net` for binary payloads)"
            ),
            span,
        });
    }
    ty.validate_wire_safe().map_err(|reason| SchemaError {
        code: constants::DIAG_STATE_UNSUPPORTED_TYPE,
        message: format!("state `{name}` value type error: {reason}"),
        span,
    })
}

fn resolve_state_schema(
    decl: &StateDeclIr,
    project: &ProjectIr,
) -> Result<ResolvedStateSchema, SchemaError> {
    let module = project
        .modules
        .iter()
        .find(|m| m.relative_path == decl.source_module)
        .expect("state declaration module must exist in ProjectIr");

    let expr = &decl.initial_type;
    let span = expr.span();

    match decl.kind {
        StateKind::Global => {
            let resolved = resolve_type(expr, module, project).map_err(|reason| SchemaError {
                code: constants::DIAG_STATE_UNSUPPORTED_TYPE,
                message: format!("state `{}` value type error: {reason}", decl.name),
                span,
            })?;
            match &resolved {
                LuauType::Record(_) | LuauType::Map { .. } | LuauType::Array(_) => {
                    validate_state_value_type(&resolved, &decl.name, span)?;
                    Ok(ResolvedStateSchema {
                        value_type: resolved,
                        dict_key: None,
                    })
                }
                _ => Err(SchemaError {
                    code: constants::DIAG_STATE_UNSUPPORTED_TYPE,
                    message: format!(
                        "global state `{}` must be a table (found `{}`)",
                        decl.name,
                        resolved.to_luau_type()
                    ),
                    span,
                }),
            }
        }
        StateKind::Player => {
            let value_type = resolve_type(expr, module, project).map_err(|reason| SchemaError {
                code: constants::DIAG_STATE_UNSUPPORTED_TYPE,
                message: format!("state `{}` value type error: {reason}", decl.name),
                span,
            })?;

            if decl.nullable && (!value_type.is_nullable() || value_type == LuauType::Nil) {
                return Err(SchemaError {
                    code: constants::DIAG_STATE_UNSUPPORTED_TYPE,
                    message: format!(
                        "nullable player state `{}` must resolve to an optional data type (not bare `nil`)",
                        decl.name
                    ),
                    span,
                });
            }

            validate_state_value_type(&value_type, &decl.name, span)?;

            Ok(ResolvedStateSchema {
                value_type,
                dict_key: None,
            })
        }
        StateKind::Dict => {
            let resolved = resolve_type(expr, module, project).map_err(|reason| SchemaError {
                code: constants::DIAG_STATE_UNSUPPORTED_TYPE,
                message: format!("dict state `{}` type error: {reason}", decl.name),
                span,
            })?;
            match resolved {
                LuauType::Array(elem) => {
                    validate_state_value_type(&elem, &decl.name, span)?;
                    Ok(ResolvedStateSchema {
                        value_type: *elem,
                        dict_key: Some(LuauType::Number),
                    })
                }
                LuauType::Map { key, value } => {
                    if matches!(*key, LuauType::String | LuauType::Number) || key.is_team() {
                        validate_state_value_type(&value, &decl.name, span)?;
                        Ok(ResolvedStateSchema {
                            value_type: *value,
                            dict_key: Some(*key),
                        })
                    } else {
                        Err(SchemaError {
                            code: constants::DIAG_STATE_INVALID_KEY_TYPE,
                            message: format!(
                                "dict state `{}` key type `{}` is not supported (supported key types: `string`, `number`, `Team`)",
                                decl.name,
                                key.to_luau_type()
                            ),
                            span,
                        })
                    }
                }
                other => Err(SchemaError {
                    code: constants::DIAG_STATE_INVALID_KEY_TYPE,
                    message: format!(
                        "dict state `{}` initial value must be a dictionary type `{{ [string | number | Team]: T }}` (found `{}`)",
                        decl.name,
                        other.to_luau_type()
                    ),
                    span,
                }),
            }
        }
    }
}

fn resolve_store<'a>(
    project: &'a ProjectIr,
    ir: &'a StateIr,
    module: &ModuleIr,
    target: &StoreRef,
) -> Option<&'a StateDeclIr> {
    match target {
        StoreRef::Local(span) => ir
            .modules
            .get(&module.relative_path)?
            .decls
            .iter()
            .find(|d| d.span == *span),
        StoreRef::Imported { target, field } => {
            let state_module = match project.resolve_module(module, target).ok()? {
                ResolvedTarget::Module(idx) => {
                    ir.modules.get(&project.modules[idx].relative_path)?
                }
                ResolvedTarget::Virtual(vm) => ir
                    .modules
                    .values()
                    .find(|m| m.state_specifier == vm.specifier)?,
            };
            state_module.decls.iter().find(|d| d.name == *field)
        }
    }
}

fn validate_uses(project: &mut ProjectIr, diagnostics: &mut Diagnostics) {
    let Some(ir) = project.features.get::<StateIr>() else {
        return;
    };
    let mut hidden = Vec::new();
    let mut hints = Vec::new();
    for module in &project.modules {
        let path = &module.relative_path;
        let Some(file) = ir.files.get(path) else {
            continue;
        };
        let resolve = |target: &StoreRef| resolve_store(project, ir, module, target);
        let mut last_hint = None;
        for usage in &file.uses {
            match usage {
                StoreUse::Visibility {
                    target,
                    method,
                    arity,
                    span,
                } => {
                    let decl = target.as_ref().and_then(resolve);
                    let valid = decl.is_some_and(|d| {
                        d.kind != StateKind::Player
                            && *arity
                                == 1 + usize::from(d.kind == StateKind::Dict)
                                    + usize::from(method != constants::STATE_METHOD_VIEWERS)
                    });
                    if !valid {
                        let viewers = if method == constants::STATE_METHOD_VIEWERS {
                            ""
                        } else {
                            ", followed by a Player or list of Players"
                        };
                        diagnostics.error(
                            constants::DIAG_STATE_INVALID_VISIBILITY,
                            format!("invalid arguments to `State.{method}`: provide a global or a dictionary and key{viewers}"),
                            Some(path.clone()),
                            Some(*span),
                        );
                    } else if let Some(d) = decl
                        && method == constants::STATE_METHOD_HIDE
                        && d.kind == StateKind::Global
                    {
                        hidden.push((d.source_module.clone(), d.span));
                    }
                }
                StoreUse::Reassign { target, span } => {
                    if resolve(target).is_some() || matches!(target, StoreRef::Local(_)) {
                        diagnostics.error(
                            constants::DIAG_STATE_REASSIGNED_STORE,
                            constants::STATE_REASSIGNMENT_ERROR,
                            Some(path.clone()),
                            Some(*span),
                        );
                    }
                }
                StoreUse::LiveTarget { target, span } => {
                    if resolve(target).is_some() || matches!(target, StoreRef::Local(_)) {
                        diagnostics.error(
                            constants::DIAG_STATE_INVALID_LIVE,
                            constants::STATE_LIVE_TARGET_ERROR,
                            Some(path.clone()),
                            Some(*span),
                        );
                    }
                }
                StoreUse::Write {
                    target,
                    table,
                    runtime,
                    key,
                    span,
                    terminated,
                } => {
                    let Some(decl) = resolve(target) else {
                        continue;
                    };
                    let mut args = table.clone();
                    let mut edit = |span, replacement| {
                        hints.push((path.clone(), TextEdit { span, replacement }))
                    };
                    let point = |at| Span { begin: at, end: at };
                    let mut suffix = "";
                    if decl.kind != StateKind::Global {
                        // The background scan handles arbitrary index expressions.
                        let Some(key) = key else { continue };
                        args.push_str(", ");
                        match key {
                            HintKey::Simple(key) => args.push_str(key),
                            HintKey::Member {
                                access,
                                span: key_span,
                                temp,
                            } => {
                                // A property read can invoke __index. Share its result
                                // between the assignment and hint in a local scope.
                                edit(point(span.begin), format!("do local {temp} = {access}; "));
                                edit(*key_span, temp.clone());
                                args.push_str(temp);
                                suffix = " end";
                            }
                        }
                    }
                    let hint = format!("{runtime}.{}({args})", constants::STATE_INTERNAL_HINT);
                    if module.kind == ModuleKind::Entrypoint {
                        // Keep the hint inside the entrypoint thunk, including on its final statement.
                        edit(point(span.begin), format!("{hint}; "));
                        if !suffix.is_empty() {
                            edit(point(span.end), suffix.into());
                        }
                    } else {
                        // Luau rejects both a doubled semicolon and a call followed
                        // by a parenthesized statement without a separator.
                        let another = last_hint.replace(span.end) == Some(span.end);
                        let separator = if *terminated || another { "" } else { ";" };
                        edit(point(span.end), format!("{separator} {hint};{suffix}"));
                    }
                }
            }
        }
    }
    let ir = project.features.get_mut::<StateIr>().unwrap();
    for (path, span) in hidden {
        if let Some(decl) = ir
            .modules
            .get_mut(&path)
            .and_then(|m| m.decls.iter_mut().find(|d| d.span == span))
        {
            decl.hidden = true;
        }
    }
    for (path, edit) in hints {
        ir.files.get_mut(&path).unwrap().edits.push(edit);
    }
}
