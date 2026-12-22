use serde::Deserialize;

use crate::Span;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RequireBinding {
    pub binding: String,
    pub target: String,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct TypeAliasDecl {
    pub name: String,
    pub exported: bool,
    pub ty: AstType,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AstType {
    Nil {
        span: Span,
    },
    Reference {
        prefix: Option<String>,
        name: String,
        params: Vec<AstType>,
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
        types: Vec<AstType>,
        span: Span,
    },
    Intersection {
        types: Vec<AstType>,
        span: Span,
    },
    Table {
        props: Vec<AstTableProp>,
        indexer: Option<Box<AstTableIndexer>>,
        span: Span,
    },
    Unsupported {
        span: Span,
    },
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AstTableProp {
    pub name: String,
    pub ty: AstType,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AstTableIndexer {
    pub key: AstType,
    pub value: AstType,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ExportedCall {
    pub export_name: String,
    pub object: String,
    pub method: String,
    #[serde(default)]
    pub require_target: Option<String>,
    pub args: Vec<CallArg>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct MemberCall {
    pub object: String,
    pub method: String,
    #[serde(default)]
    pub require_target: Option<String>,
    pub args: Vec<CallArg>,
    pub top_level: bool,
    pub binding_name: Option<String>,
    pub binding_annotation: Option<AstType>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CallArg {
    Function {
        params: Vec<ParamDecl>,
        return_types: Vec<AstType>,
        is_vararg: bool,
        span: Span,
    },
    Table {
        fields: Vec<TableField>,
        #[serde(default)]
        non_record_spans: Vec<Span>,
        span: Span,
    },
    Nil {
        span: Span,
    },
    Bool {
        value: bool,
        span: Span,
    },
    Number {
        value: Option<f64>,
        span: Span,
    },
    String {
        value: String,
        span: Span,
    },
    TypeAssertion {
        expr: Box<CallArg>,
        ty: AstType,
        span: Span,
    },
    Other {
        span: Span,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ParamDecl {
    pub name: String,
    pub ty: Option<AstType>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct TableField {
    pub key: String,
    pub value: LiteralValue,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LiteralValue {
    Nil,
    Bool {
        value: bool,
    },
    Number {
        value: Option<f64>,
    },
    String {
        value: String,
    },
    Table {
        fields: Vec<TableField>,
        #[serde(default)]
        non_record_spans: Vec<Span>,
    },
    TypeAssertion {
        ty: AstType,
    },
    Other,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct ModuleDetails {
    pub require_bindings: Vec<RequireBinding>,
    pub type_aliases: Vec<TypeAliasDecl>,
    pub exported_calls: Vec<ExportedCall>,
    #[serde(default)]
    pub member_calls: Vec<MemberCall>,
}
