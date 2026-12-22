use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use rogrid_luau::Span;

use crate::compiler::ir::Scope;
use crate::compiler::luau;

/// Feature-local syntactic type expression converted from `rogrid_luau::AstType`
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
        }
    }
}

/// Resolved, validated Luau boundary type used by validators, stubs, and codegen.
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
        match self {
            Self::String => "string".to_string(),
            Self::Number => "number".to_string(),
            Self::Boolean => "boolean".to_string(),
            Self::Nil => "nil".to_string(),
            Self::Roblox(rt) => rt.luau_name().to_string(),
            Self::LiteralString(s) => format!("\"{}\"", luau::escape_string(s)),
            Self::LiteralBool(b) => b.to_string(),
            Self::Optional(inner) => match inner.as_ref() {
                Self::Union(_) => format!("({})?", inner.to_luau_type()),
                _ => format!("{}?", inner.to_luau_type()),
            },
            Self::Union(items) => items
                .iter()
                .map(Self::to_luau_type)
                .collect::<Vec<_>>()
                .join(" | "),
            Self::Array(elem) => format!("{{ {} }}", elem.to_luau_type()),
            Self::Map { key, value } => {
                format!("{{ [{}]: {} }}", key.to_luau_type(), value.to_luau_type())
            }
            Self::Record(fields) => {
                if fields.is_empty() {
                    "{}".to_string()
                } else {
                    let parts = fields
                        .iter()
                        .map(|(k, v)| {
                            format!("{}: {}", luau::format_table_type_key(k), v.to_luau_type())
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndpointDirection {
    ClientToServer,
    ServerToClient,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndpointKind {
    Event,
    Request,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EndpointOptions {
    pub unreliable: bool,
    pub await_void: bool,
    pub has_check: bool,
}

#[derive(Debug, Clone)]
pub struct ParamIr {
    pub name: String,
    pub ty: Option<TypeExpr>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct EndpointIr {
    pub name: String,
    pub direction: EndpointDirection,
    pub options: EndpointOptions,
    pub params: Vec<ParamIr>,
    pub return_types: Vec<TypeExpr>,
    pub is_vararg: bool,
    pub span: Span,
}

impl EndpointIr {
    pub fn has_non_void_return(&self) -> bool {
        !self.return_types.is_empty()
            && !matches!(self.return_types.as_slice(), [TypeExpr::Nil { .. }])
    }

    /// Computes whether this endpoint is a yielding Request or a one-way Event.
    pub fn kind(&self) -> EndpointKind {
        if self.direction == EndpointDirection::ServerToClient {
            return EndpointKind::Event;
        }
        if self.has_non_void_return() || self.options.await_void {
            EndpointKind::Request
        } else {
            EndpointKind::Event
        }
    }
}

#[derive(Debug, Clone)]
pub struct NetModuleIr {
    /// Virtual import specifier, e.g. `@net/server/Shop` or `@net/lobby/server/Queue`.
    pub net_specifier: String,
    /// Relative path inside `<out>/stubs/net/` and `<Service>/_Net/`, e.g. `server/Shop`.
    pub net_rel_path: PathBuf,
    pub endpoints: Vec<EndpointIr>,
}

/// Typed per-project IR owned by `compiler/features/net/`.
#[derive(Debug, Default)]
pub struct NetIr {
    pub type_aliases: BTreeMap<PathBuf, BTreeMap<String, TypeAliasIr>>,
    pub require_bindings: BTreeMap<PathBuf, BTreeMap<String, String>>,
    /// Scopes containing at least one module that imports `@rogrid` (even without remotes).
    pub rogrid_importer_scopes: BTreeSet<Scope>,
    pub modules: BTreeMap<PathBuf, NetModuleIr>,
}
