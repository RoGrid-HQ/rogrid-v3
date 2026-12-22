use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::compiler::features::net::ir::{
    EndpointDirection, EndpointIr, LuauType, NetIr, RobloxType, TypeExpr,
};
use crate::compiler::ir::{ModuleIr, ProjectIr};
use crate::compiler::resolve::ResolvedTarget;
use crate::constants;

pub struct ResolvedSignature {
    /// Payload parameters (`player` stripped on Client -> Server endpoints).
    pub payload_params: Vec<(String, LuauType)>,
    pub return_types: Vec<LuauType>,
}

/// Resolves an endpoint's validated payload parameter and return types once for codegen/stubs.
pub fn resolve_endpoint_signature(
    ep: &EndpointIr,
    module: &ModuleIr,
    project: &ProjectIr,
    net_ir: &NetIr,
) -> ResolvedSignature {
    let skip = usize::from(ep.direction == EndpointDirection::ClientToServer);
    let payload_params = ep
        .params
        .iter()
        .skip(skip)
        .map(|p| {
            let ty =
                p.ty.as_ref()
                    .map(|e| {
                        resolve_type(e, module, project, net_ir)
                            .expect("endpoint parameter type was validated in Stage 3")
                    })
                    .expect("endpoint parameter annotation was validated in Stage 3");
            (p.name.clone(), ty)
        })
        .collect();

    let return_types = ep
        .return_types
        .iter()
        .map(|e| {
            resolve_type(e, module, project, net_ir)
                .expect("endpoint return type was validated in Stage 3")
        })
        .collect();

    ResolvedSignature {
        payload_params,
        return_types,
    }
}

pub fn resolve_type(
    expr: &TypeExpr,
    module: &ModuleIr,
    project: &ProjectIr,
    net_ir: &NetIr,
) -> Result<LuauType, String> {
    let mut visiting = BTreeSet::new();
    resolve_inner(expr, module, project, net_ir, &mut visiting, 0)
}

fn resolve_inner(
    expr: &TypeExpr,
    module: &ModuleIr,
    project: &ProjectIr,
    net_ir: &NetIr,
    visiting: &mut BTreeSet<(PathBuf, String)>,
    depth: usize,
) -> Result<LuauType, String> {
    if depth > constants::MAX_TYPE_RESOLUTION_DEPTH {
        return Err("type alias nesting exceeds maximum depth".to_string());
    }

    match expr {
        TypeExpr::Nil { .. } => Ok(LuauType::Nil),
        TypeExpr::LiteralBool { value, .. } => Ok(LuauType::LiteralBool(*value)),
        TypeExpr::LiteralString { value, .. } => Ok(LuauType::LiteralString(value.clone())),
        TypeExpr::Unsupported { .. } => {
            Err("unsupported type annotation on network boundary".to_string())
        }
        TypeExpr::Reference { prefix, name, .. } => resolve_reference(
            prefix.as_deref(),
            name,
            module,
            project,
            net_ir,
            visiting,
            depth,
        ),
        TypeExpr::Union { types, .. } => {
            let mut resolved = Vec::with_capacity(types.len());
            let mut has_nil = false;

            for ty in types {
                let item = resolve_inner(ty, module, project, net_ir, visiting, depth + 1)?;
                push_union_item(item, &mut resolved, &mut has_nil);
            }

            if resolved.is_empty() {
                return Ok(LuauType::Nil);
            }

            let base = if resolved.len() == 1 {
                resolved.remove(0)
            } else {
                LuauType::Union(resolved)
            };

            if has_nil {
                Ok(LuauType::Optional(Box::new(base)))
            } else {
                Ok(base)
            }
        }
        TypeExpr::Intersection { types, .. } => {
            let mut merged_fields: Vec<(String, LuauType)> = Vec::new();
            for ty in types {
                let item = resolve_inner(ty, module, project, net_ir, visiting, depth + 1)?;
                match item {
                    LuauType::Record(fields) => {
                        for (k, v) in fields {
                            if let Some((_, existing)) =
                                merged_fields.iter().find(|(ek, _)| ek == &k)
                            {
                                if existing != &v {
                                    return Err(format!(
                                        "conflicting field `{k}` in record intersection (`{}` vs `{}`)",
                                        existing.to_luau_type(),
                                        v.to_luau_type()
                                    ));
                                }
                            } else {
                                merged_fields.push((k, v));
                            }
                        }
                    }
                    _ => {
                        return Err(
                            "only record table intersections are supported on network boundaries"
                                .to_string(),
                        );
                    }
                }
            }
            Ok(LuauType::Record(merged_fields))
        }
        TypeExpr::Table { props, indexer, .. } => {
            if props.is_empty()
                && let Some(idx) = indexer
            {
                let (key_expr, val_expr) = idx.as_ref();
                let key = resolve_inner(key_expr, module, project, net_ir, visiting, depth + 1)?;
                let value = resolve_inner(val_expr, module, project, net_ir, visiting, depth + 1)?;
                if key == LuauType::Number {
                    return Ok(LuauType::Array(Box::new(value)));
                }
                return Ok(LuauType::Map {
                    key: Box::new(key),
                    value: Box::new(value),
                });
            }

            if indexer.is_some() {
                return Err(
                    "tables mixing named fields and an indexer are not supported on network boundaries"
                        .to_string(),
                );
            }

            let mut fields = Vec::with_capacity(props.len());
            for (name, prop_expr) in props {
                let prop_ty =
                    resolve_inner(prop_expr, module, project, net_ir, visiting, depth + 1)?;
                fields.push((name.clone(), prop_ty));
            }
            Ok(LuauType::Record(fields))
        }
    }
}

fn push_union_item(item: LuauType, out: &mut Vec<LuauType>, has_nil: &mut bool) {
    match item {
        LuauType::Nil => *has_nil = true,
        LuauType::Optional(inner) => {
            *has_nil = true;
            push_union_item(*inner, out, has_nil);
        }
        LuauType::Union(nested) => {
            for sub in nested {
                push_union_item(sub, out, has_nil);
            }
        }
        other => out.push(other),
    }
}

fn resolve_reference(
    prefix: Option<&str>,
    name: &str,
    module: &ModuleIr,
    project: &ProjectIr,
    net_ir: &NetIr,
    visiting: &mut BTreeSet<(PathBuf, String)>,
    depth: usize,
) -> Result<LuauType, String> {
    if let Some(module_binding) = prefix {
        let Some(target_req) = net_ir
            .require_bindings
            .get(&module.relative_path)
            .and_then(|map| map.get(module_binding))
        else {
            return Err(format!(
                "cannot resolve type `{module_binding}.{name}`: `{module_binding}` is not a known required module"
            ));
        };

        let target_idx = match project.resolve_module(module, target_req) {
            Ok(ResolvedTarget::Module(idx)) => idx,
            _ => {
                return Err(format!(
                    "cannot resolve imported module `{module_binding}` for type `{module_binding}.{name}`"
                ));
            }
        };

        let target_mod = &project.modules[target_idx];
        let Some(alias) = net_ir
            .type_aliases
            .get(&target_mod.relative_path)
            .and_then(|map| map.get(name))
        else {
            return Err(format!(
                "type `{name}` not found in `{}`",
                target_mod.relative_path.display()
            ));
        };

        if !alias.exported {
            return Err(format!(
                "type `{name}` in `{}` is not exported (use `export type {name} = ...`)",
                target_mod.relative_path.display()
            ));
        }

        return expand_alias(
            &target_mod.relative_path,
            name,
            &alias.ty,
            target_mod,
            project,
            net_ir,
            visiting,
            depth,
        );
    }

    match name {
        "string" => return Ok(LuauType::String),
        "number" => return Ok(LuauType::Number),
        "boolean" => return Ok(LuauType::Boolean),
        "nil" => return Ok(LuauType::Nil),
        _ => {}
    }

    if let Some(rt) = RobloxType::from_name(name) {
        return Ok(LuauType::Roblox(rt));
    }

    if let Some(alias) = net_ir
        .type_aliases
        .get(&module.relative_path)
        .and_then(|map| map.get(name))
    {
        return expand_alias(
            &module.relative_path,
            name,
            &alias.ty,
            module,
            project,
            net_ir,
            visiting,
            depth,
        );
    }

    Err(format!("unsupported or unknown boundary type `{name}`"))
}

#[allow(clippy::too_many_arguments)]
fn expand_alias(
    owner_path: &Path,
    name: &str,
    ty: &TypeExpr,
    owner_module: &ModuleIr,
    project: &ProjectIr,
    net_ir: &NetIr,
    visiting: &mut BTreeSet<(PathBuf, String)>,
    depth: usize,
) -> Result<LuauType, String> {
    let key = (owner_path.to_path_buf(), name.to_string());
    if !visiting.insert(key.clone()) {
        return Err(format!(
            "cyclic type alias `{name}` is not supported on network boundaries"
        ));
    }
    let result = resolve_inner(ty, owner_module, project, net_ir, visiting, depth + 1);
    visiting.remove(&key);
    result
}
