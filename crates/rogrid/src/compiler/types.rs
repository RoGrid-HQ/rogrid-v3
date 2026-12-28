use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use rogrid_luau::{AstType, Span};

use crate::compiler::ir::{ModuleIr, ProjectIr};
use crate::compiler::luau;
use crate::compiler::resolve::ResolvedTarget;
use crate::compiler::roblox_api;
use crate::constants;

/// Feature-agnostic syntactic type expression lowered from `rogrid_luau::AstType`
/// during Stage 2 (`extract`) so raw parser ASTs never leak past `extract`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeExpr {
    Nil {
        span: Span,
    },
    Reference {
        prefix: Option<String>,
        /// Lexically resolved require target for `prefix` at the exact AST site (if any).
        resolved_module: Option<String>,
        name: String,
        span: Span,
    },
    LiteralBool {
        value: bool,
        span: Span,
    },
    LiteralString {
        value: String,
        span: Span,
    },
    Union {
        types: Vec<TypeExpr>,
        span: Span,
    },
    Intersection {
        types: Vec<TypeExpr>,
        span: Span,
    },
    Table {
        props: Vec<(String, TypeExpr)>,
        indexer: Option<Box<(TypeExpr, TypeExpr)>>,
        span: Span,
    },
    Unsupported {
        span: Span,
    },
}

impl TypeExpr {
    pub fn span(&self) -> Span {
        match self {
            Self::Nil { span }
            | Self::Reference { span, .. }
            | Self::LiteralBool { span, .. }
            | Self::LiteralString { span, .. }
            | Self::Union { span, .. }
            | Self::Intersection { span, .. }
            | Self::Table { span, .. }
            | Self::Unsupported { span } => *span,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum RobloxType {
    /// Wire-serializable Roblox datatype (e.g. `Vector3`, `CFrame`, `BrickColor`, `buffer`).
    DataType(&'static str),
    /// Base `Instance` type.
    Instance,
    /// Concrete or abstract Roblox `Instance` subclass (e.g. `Player`, `Team`, `BasePart`, `Model`).
    InstanceClass(String),
    /// Roblox `Enum.<Name>` item type (e.g. `Enum.KeyCode`, `Enum.Material`).
    Enum(String),
}

impl RobloxType {
    pub fn from_name(name: &str) -> Option<Self> {
        if name == "Instance" {
            return Some(Self::Instance);
        }
        if let Some(dt) = roblox_api::lookup_wire_datatype(name) {
            return Some(Self::DataType(dt));
        }
        if roblox_api::is_instance_class(name) {
            return Some(Self::InstanceClass(name.to_string()));
        }
        None
    }

    pub fn from_enum_name(name: &str) -> Option<Self> {
        roblox_api::is_enum(name).then(|| Self::Enum(name.to_string()))
    }

    pub fn to_luau_name(&self) -> String {
        match self {
            Self::DataType(dt) => (*dt).to_string(),
            Self::Instance => "Instance".to_string(),
            Self::InstanceClass(cls) => cls.clone(),
            Self::Enum(enum_name) => format!("Enum.{enum_name}"),
        }
    }
}

/// Resolved, validated Luau boundary type shared across compiler features.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum LuauType {
    String,
    Number,
    Boolean,
    Nil,
    Roblox(RobloxType),
    LiteralString(String),
    LiteralBool(bool),
    Optional(Box<LuauType>),
    Union(Vec<LuauType>),
    Array(Box<LuauType>),
    Map {
        key: Box<LuauType>,
        value: Box<LuauType>,
    },
    Record(Vec<(String, LuauType)>),
}

impl LuauType {
    pub fn is_player(&self) -> bool {
        matches!(self, Self::Roblox(RobloxType::InstanceClass(cls)) if cls == "Player")
    }

    pub fn is_team(&self) -> bool {
        matches!(self, Self::Roblox(RobloxType::InstanceClass(cls)) if cls == "Team")
    }

    /// Returns `true` if `nil` is an accepted runtime value for this type.
    pub fn is_nullable(&self) -> bool {
        match self {
            Self::Nil | Self::Optional(_) => true,
            Self::Union(items) => items.iter().any(Self::is_nullable),
            _ => false,
        }
    }

    /// Returns `true` if this type can serve as a dictionary key over Roblox remotes.
    /// Roblox `RemoteEvent`/`RemoteFunction` serialization only preserves string keys
    /// in dictionary tables (dense arrays `{ T }` are represented as `LuauType::Array`).
    pub fn is_wire_safe_map_key(&self) -> bool {
        match self {
            Self::String | Self::LiteralString(_) => true,
            Self::Union(items) => !items.is_empty() && items.iter().all(Self::is_wire_safe_map_key),
            _ => false,
        }
    }

    /// Validates that a resolved type can be faithfully round-tripped over Roblox remotes
    /// without silent key stringification or key loss.
    pub fn validate_wire_safe(&self) -> Result<(), String> {
        match self {
            Self::String
            | Self::Number
            | Self::Boolean
            | Self::Nil
            | Self::Roblox(_)
            | Self::LiteralString(_)
            | Self::LiteralBool(_) => Ok(()),
            Self::Optional(inner) | Self::Array(inner) => inner.validate_wire_safe(),
            Self::Union(items) => {
                for item in items {
                    item.validate_wire_safe()?;
                }
                Ok(())
            }
            Self::Record(fields) => {
                for (_, ty) in fields {
                    ty.validate_wire_safe()?;
                }
                Ok(())
            }
            Self::Map { key, value } => {
                if !key.is_wire_safe_map_key() {
                    let k = key.to_luau_type();
                    let v = value.to_luau_type();
                    return Err(format!(
                        "map key type `{k}` cannot be sent over Roblox remotes (Roblox only preserves string keys in dictionary tables; use `{{ [string]: {v} }}` or a list of `{{ key: {k}, value: {v} }}` entries instead)"
                    ));
                }
                value.validate_wire_safe()
            }
        }
    }

    /// Returns `true` if `buffer` appears anywhere inside this type.
    pub fn contains_buffer(&self) -> bool {
        match self {
            Self::Roblox(RobloxType::DataType("buffer")) => true,
            Self::Optional(inner) | Self::Array(inner) => inner.contains_buffer(),
            Self::Union(items) => items.iter().any(Self::contains_buffer),
            Self::Map { key, value } => key.contains_buffer() || value.contains_buffer(),
            Self::Record(fields) => fields.iter().any(|(_, ty)| ty.contains_buffer()),
            _ => false,
        }
    }

    /// Counts total AST nodes in this resolved type for alias-expansion complexity budgeting.
    fn node_count(&self) -> usize {
        match self {
            Self::String
            | Self::Number
            | Self::Boolean
            | Self::Nil
            | Self::Roblox(_)
            | Self::LiteralString(_)
            | Self::LiteralBool(_) => 1,
            Self::Optional(inner) | Self::Array(inner) => 1 + inner.node_count(),
            Self::Union(items) => 1 + items.iter().map(Self::node_count).sum::<usize>(),
            Self::Map { key, value } => 1 + key.node_count() + value.node_count(),
            Self::Record(fields) => 1 + fields.iter().map(|(_, v)| v.node_count()).sum::<usize>(),
        }
    }

    /// Renders a valid `--!strict` Luau type expression.
    pub fn to_luau_type(&self) -> String {
        self.render_luau_type(false)
    }

    /// Renders a valid `--!strict` Luau type expression with `read` modifiers on table properties.
    pub fn to_readonly_luau_type(&self) -> String {
        self.render_luau_type(true)
    }

    fn render_luau_type(&self, readonly: bool) -> String {
        match self {
            Self::String => "string".to_string(),
            Self::Number => "number".to_string(),
            Self::Boolean => "boolean".to_string(),
            Self::Nil => "nil".to_string(),
            Self::Roblox(rt) => rt.to_luau_name(),
            Self::LiteralString(s) => format!("\"{}\"", luau::escape_string(s)),
            Self::LiteralBool(b) => b.to_string(),
            Self::Optional(inner) => match inner.as_ref() {
                Self::Union(_) => format!("({})?", inner.render_luau_type(readonly)),
                _ => format!("{}?", inner.render_luau_type(readonly)),
            },
            Self::Union(items) => items
                .iter()
                .map(|item| item.render_luau_type(readonly))
                .collect::<Vec<_>>()
                .join(" | "),
            Self::Array(elem) if readonly => {
                format!("{{ read [number]: {} }}", elem.render_luau_type(true))
            }
            Self::Array(elem) => {
                format!("{{ {} }}", elem.render_luau_type(readonly))
            }
            Self::Map { key, value } => {
                format!(
                    "{{ {}[{}]: {} }}",
                    if readonly { "read " } else { "" },
                    key.to_luau_type(),
                    value.render_luau_type(readonly)
                )
            }
            Self::Record(fields) => {
                if fields.is_empty() {
                    "{}".to_string()
                } else {
                    let prefix = if readonly { "read " } else { "" };
                    let parts = fields
                        .iter()
                        .map(|(k, v)| {
                            format!(
                                "{prefix}{}: {}",
                                luau::format_table_type_key(k),
                                v.render_luau_type(readonly)
                            )
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                    format!("{{ {parts} }}")
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct TypeAliasIr {
    pub exported: bool,
    pub has_generics: bool,
    pub ty: TypeExpr,
}

/// Project-wide index of Luau type aliases populated once during Stage 2 (`extract`)
/// so every feature can resolve local and cross-file types without cross-feature imports.
#[derive(Debug, Default)]
pub struct TypeRegistry {
    pub type_aliases: BTreeMap<PathBuf, BTreeMap<String, TypeAliasIr>>,
}

/// Converts a raw `rogrid_luau::AstType` into a feature-agnostic `TypeExpr`, capturing
/// exact lexical `require("...")` targets for any module-prefixed type references (`T.Item`).
pub fn lower_ast_type(ty: &AstType, scope_requires: &BTreeMap<String, String>) -> TypeExpr {
    match ty {
        AstType::Nil { span } => TypeExpr::Nil { span: *span },
        AstType::Reference {
            prefix,
            name,
            params,
            span,
            ..
        } => {
            if !params.is_empty() {
                return TypeExpr::Unsupported { span: *span };
            }
            let resolved_module = prefix
                .as_deref()
                .and_then(|p| scope_requires.get(p).cloned());
            TypeExpr::Reference {
                prefix: prefix.clone(),
                resolved_module,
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
            types: types
                .iter()
                .map(|t| lower_ast_type(t, scope_requires))
                .collect(),
            span: *span,
        },
        AstType::Intersection { types, span } => TypeExpr::Intersection {
            types: types
                .iter()
                .map(|t| lower_ast_type(t, scope_requires))
                .collect(),
            span: *span,
        },
        AstType::Table {
            props,
            indexer,
            span,
        } => TypeExpr::Table {
            props: props
                .iter()
                .map(|p| (p.name.clone(), lower_ast_type(&p.ty, scope_requires)))
                .collect(),
            indexer: indexer.as_ref().map(|idx| {
                Box::new((
                    lower_ast_type(&idx.key, scope_requires),
                    lower_ast_type(&idx.value, scope_requires),
                ))
            }),
            span: *span,
        },
        AstType::Function { span, .. }
        | AstType::Typeof { span, .. }
        | AstType::Unsupported { span } => TypeExpr::Unsupported { span: *span },
        AstType::Unknown => TypeExpr::Unsupported {
            span: Span {
                begin: rogrid_luau::Position { line: 0, column: 0 },
                end: rogrid_luau::Position { line: 0, column: 0 },
            },
        },
    }
}

struct ResolveCtx {
    visiting: BTreeSet<(PathBuf, String)>,
    memo: HashMap<(PathBuf, String), LuauType>,
    remaining_nodes: usize,
}

impl ResolveCtx {
    fn new() -> Self {
        Self {
            visiting: BTreeSet::new(),
            memo: HashMap::new(),
            remaining_nodes: constants::MAX_TYPE_RESOLUTION_NODES,
        }
    }

    fn consume_nodes(&mut self, count: usize) -> Result<(), String> {
        if count > self.remaining_nodes {
            return Err(format!(
                "boundary type expansion exceeds maximum complexity ({} nodes)",
                constants::MAX_TYPE_RESOLUTION_NODES
            ));
        }
        self.remaining_nodes -= count;
        Ok(())
    }
}

pub fn resolve_type(
    expr: &TypeExpr,
    module: &ModuleIr,
    project: &ProjectIr,
) -> Result<LuauType, String> {
    let mut ctx = ResolveCtx::new();
    resolve_inner(expr, module, project, &mut ctx, 0)
}

fn resolve_inner(
    expr: &TypeExpr,
    module: &ModuleIr,
    project: &ProjectIr,
    ctx: &mut ResolveCtx,
    depth: usize,
) -> Result<LuauType, String> {
    if depth > constants::MAX_TYPE_RESOLUTION_DEPTH {
        return Err("type alias nesting exceeds maximum depth".to_string());
    }
    ctx.consume_nodes(1)?;

    match expr {
        TypeExpr::Nil { .. } => Ok(LuauType::Nil),
        TypeExpr::LiteralBool { value, .. } => Ok(LuauType::LiteralBool(*value)),
        TypeExpr::LiteralString { value, .. } => Ok(LuauType::LiteralString(value.clone())),
        TypeExpr::Unsupported { .. } => {
            Err("unsupported type annotation on RoGrid boundary".to_string())
        }
        TypeExpr::Reference {
            prefix,
            resolved_module,
            name,
            ..
        } => resolve_reference(
            prefix.as_deref(),
            resolved_module.as_deref(),
            name,
            module,
            project,
            ctx,
            depth,
        ),
        TypeExpr::Union { types, .. } => {
            let mut resolved = Vec::with_capacity(types.len());
            let mut has_nil = false;

            for ty in types {
                let item = resolve_inner(ty, module, project, ctx, depth + 1)?;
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
                let item = resolve_inner(ty, module, project, ctx, depth + 1)?;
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
                            "only record table intersections are supported on RoGrid boundaries"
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
                let key = resolve_inner(key_expr, module, project, ctx, depth + 1)?;
                let value = resolve_inner(val_expr, module, project, ctx, depth + 1)?;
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
                    "tables mixing named fields and an indexer are not supported on RoGrid boundaries"
                        .to_string(),
                );
            }

            let mut fields = Vec::with_capacity(props.len());
            for (name, prop_expr) in props {
                let prop_ty = resolve_inner(prop_expr, module, project, ctx, depth + 1)?;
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
    resolved_module: Option<&str>,
    name: &str,
    module: &ModuleIr,
    project: &ProjectIr,
    ctx: &mut ResolveCtx,
    depth: usize,
) -> Result<LuauType, String> {
    if let Some(module_binding) = prefix {
        if module_binding == "Enum" && resolved_module.is_none() {
            return RobloxType::from_enum_name(name)
                .map(LuauType::Roblox)
                .ok_or_else(|| format!("unknown Roblox enum `Enum.{name}`"));
        }

        let Some(target_req) = resolved_module else {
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
        let Some(alias) = project
            .type_registry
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
            alias,
            target_mod,
            project,
            ctx,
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

    // Local module type aliases take precedence over global Roblox class/datatype names
    // (e.g. a user-defined `type Tool = { id: string }` must not be shadowed by Roblox's `Tool`).
    if let Some(alias) = project
        .type_registry
        .type_aliases
        .get(&module.relative_path)
        .and_then(|map| map.get(name))
    {
        return expand_alias(
            &module.relative_path,
            name,
            alias,
            module,
            project,
            ctx,
            depth,
        );
    }

    if let Some(rt) = RobloxType::from_name(name) {
        return Ok(LuauType::Roblox(rt));
    }

    Err(format!("unsupported or unknown boundary type `{name}`"))
}

fn expand_alias(
    owner_path: &Path,
    name: &str,
    alias: &TypeAliasIr,
    owner_module: &ModuleIr,
    project: &ProjectIr,
    ctx: &mut ResolveCtx,
    depth: usize,
) -> Result<LuauType, String> {
    if alias.has_generics {
        return Err(format!(
            "generic type alias `{name}` is not supported on RoGrid boundaries"
        ));
    }
    let key = (owner_path.to_path_buf(), name.to_string());
    if let Some(cached) = ctx.memo.get(&key).cloned() {
        ctx.consume_nodes(cached.node_count())?;
        return Ok(cached);
    }
    if !ctx.visiting.insert(key.clone()) {
        return Err(format!(
            "cyclic type alias `{name}` is not supported on RoGrid boundaries"
        ));
    }
    let result = resolve_inner(&alias.ty, owner_module, project, ctx, depth + 1);
    ctx.visiting.remove(&key);
    if let Ok(ref resolved) = result {
        ctx.memo.insert(key, resolved.clone());
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roblox_api_tables_are_strictly_sorted_and_cover_classes_datatypes_and_enums() {
        for table in [
            roblox_api::ROBLOX_WIRE_DATATYPES,
            roblox_api::ROBLOX_INSTANCE_CLASSES,
            roblox_api::ROBLOX_ENUMS,
        ] {
            for pair in table.windows(2) {
                assert!(
                    pair[0] < pair[1],
                    "roblox_api table not strictly sorted: `{}` >= `{}`",
                    pair[0],
                    pair[1]
                );
            }
        }

        assert_eq!(
            RobloxType::from_name("Instance"),
            Some(RobloxType::Instance)
        );
        assert_eq!(
            RobloxType::from_name("Player"),
            Some(RobloxType::InstanceClass("Player".to_string()))
        );
        assert_eq!(
            RobloxType::from_name("BasePart"),
            Some(RobloxType::InstanceClass("BasePart".to_string()))
        );
        assert_eq!(
            RobloxType::from_name("Model"),
            Some(RobloxType::InstanceClass("Model".to_string()))
        );
        assert_eq!(
            RobloxType::from_name("BrickColor"),
            Some(RobloxType::DataType("BrickColor"))
        );
        assert_eq!(
            RobloxType::from_name("buffer"),
            Some(RobloxType::DataType("buffer"))
        );
        assert_eq!(
            RobloxType::from_enum_name("KeyCode"),
            Some(RobloxType::Enum("KeyCode".to_string()))
        );

        assert_eq!(RobloxType::from_name("BasePrat"), None);
        assert_eq!(RobloxType::from_name("Object"), None);
        assert_eq!(RobloxType::from_name("RBXScriptSignal"), None);
        assert_eq!(RobloxType::from_enum_name("NotARealEnum"), None);
    }
}
