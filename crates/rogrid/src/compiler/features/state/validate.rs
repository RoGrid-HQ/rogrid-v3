use std::path::PathBuf;

use rogrid_luau::Span;

use crate::compiler::diagnostics::Diagnostics;
use crate::compiler::features::state::ir::{ResolvedStateSchema, StateDeclIr, StateIr, StateKind};
use crate::compiler::ir::ProjectIr;
use crate::compiler::types::{LuauType, resolve_type};
use crate::constants;

struct SchemaError {
    code: &'static str,
    message: String,
    span: Span,
}

pub fn validate(project: &mut ProjectIr, diagnostics: &mut Diagnostics) {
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

fn resolve_state_schema(
    decl: &StateDeclIr,
    project: &ProjectIr,
) -> Result<ResolvedStateSchema, SchemaError> {
    let module = project
        .modules
        .iter()
        .find(|m| m.relative_path == decl.source_module)
        .expect("state declaration module must exist in ProjectIr");

    match decl.kind {
        StateKind::Global => {
            let expr = decl
                .binding_annotation
                .as_ref()
                .or(decl.initial_type.as_ref())
                .expect("global state always has a type expression");
            let resolved = resolve_type(expr, module, project).map_err(|reason| SchemaError {
                code: constants::DIAG_STATE_UNSUPPORTED_TYPE,
                message: format!("state `{}` value type error: {reason}", decl.name),
                span: expr.span(),
            })?;
            match &resolved {
                LuauType::Record(_) | LuauType::Map { .. } | LuauType::Array(_) => {
                    resolved
                        .validate_wire_safe()
                        .map_err(|reason| SchemaError {
                            code: constants::DIAG_STATE_UNSUPPORTED_TYPE,
                            message: format!("state `{}` value type error: {reason}", decl.name),
                            span: expr.span(),
                        })?;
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
                    span: expr.span(),
                }),
            }
        }
        StateKind::Player => {
            let value_type = if let Some(ann) = &decl.binding_annotation {
                let resolved =
                    resolve_type(ann, module, project).map_err(|reason| SchemaError {
                        code: constants::DIAG_STATE_UNSUPPORTED_TYPE,
                        message: format!("state `{}` type error: {reason}", decl.name),
                        span: ann.span(),
                    })?;
                match resolved {
                    LuauType::Map { key, value } if key.is_player() => *value,
                    other => {
                        return Err(SchemaError {
                            code: constants::DIAG_STATE_INVALID_KEY_TYPE,
                            message: format!(
                                "player state `{}` annotation must have type `{{ [Player]: T }}` (found `{}`)",
                                decl.name,
                                other.to_luau_type()
                            ),
                            span: ann.span(),
                        });
                    }
                }
            } else {
                let expr = decl
                    .initial_type
                    .as_ref()
                    .expect("player state without binding annotation has initial_type");
                resolve_type(expr, module, project).map_err(|reason| SchemaError {
                    code: constants::DIAG_STATE_UNSUPPORTED_TYPE,
                    message: format!("state `{}` value type error: {reason}", decl.name),
                    span: expr.span(),
                })?
            };

            let value_span = decl
                .binding_annotation
                .as_ref()
                .or(decl.initial_type.as_ref())
                .map(|e| e.span())
                .unwrap_or(decl.span);

            if decl.nullable && value_type == LuauType::Nil {
                return Err(SchemaError {
                    code: constants::DIAG_STATE_UNSUPPORTED_TYPE,
                    message: format!(
                        "nullable player state `{}` must resolve to an optional data type (not bare `nil`)",
                        decl.name
                    ),
                    span: value_span,
                });
            }

            value_type
                .validate_wire_safe()
                .map_err(|reason| SchemaError {
                    code: constants::DIAG_STATE_UNSUPPORTED_TYPE,
                    message: format!("state `{}` value type error: {reason}", decl.name),
                    span: value_span,
                })?;

            Ok(ResolvedStateSchema {
                value_type,
                dict_key: None,
            })
        }
        StateKind::Dict => {
            if let Some(ann) = &decl.binding_annotation {
                let resolved =
                    resolve_type(ann, module, project).map_err(|reason| SchemaError {
                        code: constants::DIAG_STATE_UNSUPPORTED_TYPE,
                        message: format!("dict state `{}` type error: {reason}", decl.name),
                        span: ann.span(),
                    })?;
                match resolved {
                    LuauType::Array(elem) => {
                        elem.validate_wire_safe().map_err(|reason| SchemaError {
                            code: constants::DIAG_STATE_UNSUPPORTED_TYPE,
                            message: format!(
                                "dict state `{}` value type error: {reason}",
                                decl.name
                            ),
                            span: ann.span(),
                        })?;
                        Ok(ResolvedStateSchema {
                            value_type: *elem,
                            dict_key: Some(LuauType::Number),
                        })
                    }
                    LuauType::Map { key, value } => {
                        if matches!(*key, LuauType::String | LuauType::Number) || key.is_team() {
                            value.validate_wire_safe().map_err(|reason| SchemaError {
                                code: constants::DIAG_STATE_UNSUPPORTED_TYPE,
                                message: format!(
                                    "dict state `{}` value type error: {reason}",
                                    decl.name
                                ),
                                span: ann.span(),
                            })?;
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
                                span: ann.span(),
                            })
                        }
                    }
                    other => Err(SchemaError {
                        code: constants::DIAG_STATE_INVALID_KEY_TYPE,
                        message: format!(
                            "dict state `{}` annotation must be a dictionary type `{{ [string | number | Team]: T }}` (found `{}`)",
                            decl.name,
                            other.to_luau_type()
                        ),
                        span: ann.span(),
                    }),
                }
            } else {
                let expr = decl
                    .initial_type
                    .as_ref()
                    .expect("dict state without binding annotation has initial_type");
                let value_type =
                    resolve_type(expr, module, project).map_err(|reason| SchemaError {
                        code: constants::DIAG_STATE_UNSUPPORTED_TYPE,
                        message: format!("state `{}` value type error: {reason}", decl.name),
                        span: expr.span(),
                    })?;
                value_type
                    .validate_wire_safe()
                    .map_err(|reason| SchemaError {
                        code: constants::DIAG_STATE_UNSUPPORTED_TYPE,
                        message: format!("dict state `{}` value type error: {reason}", decl.name),
                        span: expr.span(),
                    })?;
                Ok(ResolvedStateSchema {
                    value_type,
                    dict_key: Some(LuauType::String),
                })
            }
        }
    }
}
