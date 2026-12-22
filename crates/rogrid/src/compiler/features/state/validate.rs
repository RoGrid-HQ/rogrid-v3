use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

use rogrid_luau::Span;

use crate::compiler::diagnostics::Diagnostics;
use crate::compiler::features::state::ir::{StateDeclIr, StateIr, StateKind};
use crate::compiler::ir::ProjectIr;
use crate::compiler::layout::display_forward_slashes;
use crate::compiler::types::{LuauType, RobloxType, resolve_type};
use crate::constants;

/// Validated, resolved schema for a `StateDeclIr` shared by validation and stub generation.
#[derive(Debug, Clone)]
pub(crate) struct ResolvedStateSchema {
    pub value_type: LuauType,
    pub dict_key: Option<LuauType>,
}

pub(crate) struct SchemaError {
    pub code: &'static str,
    pub message: String,
    pub span: Span,
}

pub fn validate(project: &ProjectIr, diagnostics: &mut Diagnostics) {
    let Some(state_ir) = project.features.get::<StateIr>() else {
        return;
    };

    validate_unique_names(project, state_ir, diagnostics);

    for decl in &state_ir.decls {
        if let Err(err) = resolve_state_schema(decl, project) {
            diagnostics.error(
                err.code,
                err.message,
                Some(decl.source_module.clone()),
                Some(err.span),
            );
        }
    }
}

pub(crate) fn resolve_state_schema(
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
                    LuauType::Map { key, value }
                        if *key == LuauType::Roblox(RobloxType::Player) =>
                    {
                        *value
                    }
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

            if decl.nullable && value_type == LuauType::Nil {
                let span = decl
                    .binding_annotation
                    .as_ref()
                    .or(decl.initial_type.as_ref())
                    .map(|e| e.span())
                    .unwrap_or(decl.span);
                return Err(SchemaError {
                    code: constants::DIAG_STATE_UNSUPPORTED_TYPE,
                    message: format!(
                        "nullable player state `{}` must resolve to an optional data type (not bare `nil`)",
                        decl.name
                    ),
                    span,
                });
            }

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
                    LuauType::Array(elem) => Ok(ResolvedStateSchema {
                        value_type: *elem,
                        dict_key: Some(LuauType::Number),
                    }),
                    LuauType::Map { key, value } => match *key {
                        LuauType::String
                        | LuauType::Number
                        | LuauType::Roblox(RobloxType::Team) => Ok(ResolvedStateSchema {
                            value_type: *value,
                            dict_key: Some(*key),
                        }),
                        other => Err(SchemaError {
                            code: constants::DIAG_STATE_INVALID_KEY_TYPE,
                            message: format!(
                                "dict state `{}` key type `{}` is not supported (supported key types: `string`, `number`, `Team`)",
                                decl.name,
                                other.to_luau_type()
                            ),
                            span: ann.span(),
                        }),
                    },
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
                Ok(ResolvedStateSchema {
                    value_type,
                    dict_key: Some(LuauType::String),
                })
            }
        }
    }
}

fn validate_unique_names(project: &ProjectIr, state_ir: &StateIr, diagnostics: &mut Diagnostics) {
    let mut reported_duplicates: HashSet<(PathBuf, Span)> = HashSet::new();

    for target in project.config.place_targets() {
        let mut seen: BTreeMap<&str, &StateDeclIr> = BTreeMap::new();
        for decl in &state_ir.decls {
            if !project
                .config
                .includes_scope(&decl.scope, target.place_name)
            {
                continue;
            }
            if let Some(prev) = seen.get(decl.name.as_str()) {
                let key = (decl.source_module.clone(), decl.span);
                if reported_duplicates.insert(key) {
                    let place_suffix = target
                        .place_name
                        .map(|p| format!(" in place `{p}`"))
                        .unwrap_or_default();
                    diagnostics.error(
                        constants::DIAG_STATE_DUPLICATE_NAME,
                        format!(
                            "duplicate state `{}`{place_suffix} (already declared in `{}`)",
                            decl.name,
                            display_forward_slashes(&prev.source_module)
                        ),
                        Some(decl.source_module.clone()),
                        Some(decl.span),
                    );
                }
            } else {
                seen.insert(decl.name.as_str(), decl);
            }
        }
    }
}
