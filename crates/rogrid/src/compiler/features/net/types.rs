use std::collections::BTreeSet;
use std::path::Path;

use crate::compiler::features::imports::resolve::{self, ModuleIndex, ResolvedTarget};
use crate::compiler::features::net::ir::{LuauType, NetIr, RobloxType, TypeExpr};
use crate::compiler::ir::{ModuleIr, ProjectIr};
use crate::constants;

pub fn resolve_type(
    expr: &TypeExpr,
    module: &ModuleIr,
    project: &ProjectIr,
    net_ir: &NetIr,
    index: &ModuleIndex<'_>,
) -> Result<LuauType, String> {
    let mut visiting = BTreeSet::new();
    resolve_inner(expr, module, project, net_ir, index, &mut visiting, 0)
}

fn resolve_inner(
    expr: &TypeExpr,
    module: &ModuleIr,
    project: &ProjectIr,
    net_ir: &NetIr,
    index: &ModuleIndex<'_>,
    visiting: &mut BTreeSet<(String, String)>,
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
            index,
            visiting,
            depth,
        ),
        TypeExpr::Union { types, .. } => {
            let mut resolved = Vec::with_capacity(types.len());
            let mut has_nil = false;

            for ty in types {
                let item = resolve_inner(ty, module, project, net_ir, index, visiting, depth + 1)?;
                match item {
                    LuauType::Nil => has_nil = true,
                    LuauType::Optional(inner) => {
                        has_nil = true;
                        resolved.push(*inner);
                    }
                    LuauType::Union(nested) => resolved.extend(nested),
                    other => resolved.push(other),
                }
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
            let mut merged_fields = Vec::new();
            for ty in types {
                let item = resolve_inner(ty, module, project, net_ir, index, visiting, depth + 1)?;
                match item {
                    LuauType::Record(fields) => {
                        for (k, v) in fields {
                            if let Some((_, existing)) =
                                merged_fields.iter_mut().find(|(ek, _)| ek == &k)
                            {
                                *existing = v;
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
                let (key_expr, val_expr, _) = idx.as_ref();
                let key = resolve_inner(
                    key_expr,
                    module,
                    project,
                    net_ir,
                    index,
                    visiting,
                    depth + 1,
                )?;
                let value = resolve_inner(
                    val_expr,
                    module,
                    project,
                    net_ir,
                    index,
                    visiting,
                    depth + 1,
                )?;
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
            for (name, prop_expr, _) in props {
                let prop_ty = resolve_inner(
                    prop_expr,
                    module,
                    project,
                    net_ir,
                    index,
                    visiting,
                    depth + 1,
                )?;
                fields.push((name.clone(), prop_ty));
            }
            Ok(LuauType::Record(fields))
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn resolve_reference(
    prefix: Option<&str>,
    name: &str,
    module: &ModuleIr,
    project: &ProjectIr,
    net_ir: &NetIr,
    index: &ModuleIndex<'_>,
    visiting: &mut BTreeSet<(String, String)>,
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

        let target_idx = match index.resolve(module, target_req, project) {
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
            index,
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
            index,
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
    index: &ModuleIndex<'_>,
    visiting: &mut BTreeSet<(String, String)>,
    depth: usize,
) -> Result<LuauType, String> {
    let key = (owner_path.display().to_string(), name.to_string());
    if !visiting.insert(key.clone()) {
        return Err(format!(
            "cyclic type alias `{name}` is not supported on network boundaries"
        ));
    }
    let result = resolve_inner(
        ty,
        owner_module,
        project,
        net_ir,
        index,
        visiting,
        depth + 1,
    );
    visiting.remove(&key);
    result
}

pub fn build_index(project: &ProjectIr) -> ModuleIndex<'_> {
    resolve::build_index(project)
}
