use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use rogrid_luau::{AstType, Span};

use crate::compiler::ir::{ModuleIr, ProjectIr};
use crate::compiler::luau;
use crate::compiler::resolve::ResolvedTarget;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RobloxType {
    Vector3,
    Vector2,
    CFrame,
    Color3,
    UDim,
    UDim2,
    Buffer,
    Instance,
    Player,
    Team,
}

impl RobloxType {
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "Vector3" => Some(Self::Vector3),
            "Vector2" => Some(Self::Vector2),
            "CFrame" => Some(Self::CFrame),
            "Color3" => Some(Self::Color3),
            "UDim" => Some(Self::UDim),
            "UDim2" => Some(Self::UDim2),
            "buffer" => Some(Self::Buffer),
            "Instance" => Some(Self::Instance),
            "Player" => Some(Self::Player),
            "Team" => Some(Self::Team),
            _ => None,
        }
    }

    pub const fn luau_name(self) -> &'static str {
        match self {
            Self::Vector3 => "Vector3",
            Self::Vector2 => "Vector2",
            Self::CFrame => "CFrame",
            Self::Color3 => "Color3",
            Self::UDim => "UDim",
            Self::UDim2 => "UDim2",
            Self::Buffer => "buffer",
            Self::Instance => "Instance",
            Self::Player => "Player",
            Self::Team => "Team",
        }
    }
}

/// Resolved, validated Luau boundary type shared across compiler features.
#[derive(Debug, Clone, PartialEq, Eq)]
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
            Self::Roblox(rt) => rt.luau_name().to_string(),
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
            Self::Array(elem) => {
                if readonly {
                    format!("{{ read [number]: {} }}", elem.render_luau_type(true))
                } else {
                    format!("{{ {} }}", elem.render_luau_type(false))
                }
            }
            Self::Map { key, value } => {
                if readonly {
                    format!(
                        "{{ read [{}]: {} }}",
                        key.to_luau_type(),
                        value.render_luau_type(true)
                    )
                } else {
                    format!("{{ [{}]: {} }}", key.to_luau_type(), value.to_luau_type())
                }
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
    pub ty: TypeExpr,
}

/// Project-wide index of Luau type aliases and top-level `require` bindings,
/// populated once during Stage 2 (`extract`) so every feature can resolve
/// local and cross-file types without cross-feature imports.
#[derive(Debug, Default)]
pub struct TypeRegistry {
    pub type_aliases: BTreeMap<PathBuf, BTreeMap<String, TypeAliasIr>>,
    pub require_bindings: BTreeMap<PathBuf, BTreeMap<String, String>>,
}

/// Converts a raw `rogrid_luau::AstType` into a feature-agnostic `TypeExpr`.
pub fn lower_ast_type(ty: &AstType) -> TypeExpr {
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
                .map(|p| (p.name.clone(), lower_ast_type(&p.ty)))
                .collect(),
            indexer: indexer
                .as_ref()
                .map(|idx| Box::new((lower_ast_type(&idx.key), lower_ast_type(&idx.value)))),
            span: *span,
        },
        AstType::Unsupported { span } => TypeExpr::Unsupported { span: *span },
        AstType::Unknown => TypeExpr::Unsupported {
            span: Span {
                begin: rogrid_luau::Position { line: 0, column: 0 },
                end: rogrid_luau::Position { line: 0, column: 0 },
            },
        },
    }
}

pub fn resolve_type(
    expr: &TypeExpr,
    module: &ModuleIr,
    project: &ProjectIr,
) -> Result<LuauType, String> {
    let mut visiting = BTreeSet::new();
    resolve_inner(expr, module, project, &mut visiting, 0)
}

fn resolve_inner(
    expr: &TypeExpr,
    module: &ModuleIr,
    project: &ProjectIr,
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
            Err("unsupported type annotation on RoGrid boundary".to_string())
        }
        TypeExpr::Reference { prefix, name, .. } => {
            resolve_reference(prefix.as_deref(), name, module, project, visiting, depth)
        }
        TypeExpr::Union { types, .. } => {
            let mut resolved = Vec::with_capacity(types.len());
            let mut has_nil = false;

            for ty in types {
                let item = resolve_inner(ty, module, project, visiting, depth + 1)?;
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
                let item = resolve_inner(ty, module, project, visiting, depth + 1)?;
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
                let key = resolve_inner(key_expr, module, project, visiting, depth + 1)?;
                let value = resolve_inner(val_expr, module, project, visiting, depth + 1)?;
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
                let prop_ty = resolve_inner(prop_expr, module, project, visiting, depth + 1)?;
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
    visiting: &mut BTreeSet<(PathBuf, String)>,
    depth: usize,
) -> Result<LuauType, String> {
    if let Some(module_binding) = prefix {
        let Some(target_req) = project
            .type_registry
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
            &alias.ty,
            target_mod,
            project,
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

    if let Some(alias) = project
        .type_registry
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
            visiting,
            depth,
        );
    }

    Err(format!("unsupported or unknown boundary type `{name}`"))
}

fn expand_alias(
    owner_path: &Path,
    name: &str,
    ty: &TypeExpr,
    owner_module: &ModuleIr,
    project: &ProjectIr,
    visiting: &mut BTreeSet<(PathBuf, String)>,
    depth: usize,
) -> Result<LuauType, String> {
    let key = (owner_path.to_path_buf(), name.to_string());
    if !visiting.insert(key.clone()) {
        return Err(format!(
            "cyclic type alias `{name}` is not supported on RoGrid boundaries"
        ));
    }
    let result = resolve_inner(ty, owner_module, project, visiting, depth + 1);
    visiting.remove(&key);
    result
}
