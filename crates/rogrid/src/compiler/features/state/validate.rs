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

            if decl.nullable && value_type == LuauType::Nil {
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
