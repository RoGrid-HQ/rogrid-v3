use crate::Span;

/// Dense per-file lexical identifier assigned to each distinct `Luau::AstLocal*`.
/// Two locals with the same name in different/shadowed scopes always have distinct `LocalId`s.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LocalId(pub u32);

#[derive(Debug, Clone, PartialEq)]
pub struct LocalBinding {
    pub id: LocalId,
    pub name: String,
    pub is_const: bool,
    pub is_exported: bool,
    pub annotation: Option<AstType>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub body: Vec<Stat>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FunctionExpr {
    pub params: Vec<LocalBinding>,
    pub return_types: Vec<AstType>,
    pub is_vararg: bool,
    pub body: Block,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stat {
    Local {
        vars: Vec<LocalBinding>,
        values: Vec<Expr>,
        is_const: bool,
        is_exported: bool,
        span: Span,
    },
    LocalFunction {
        name: LocalBinding,
        func: Box<FunctionExpr>,
        is_const: bool,
        span: Span,
    },
    Function {
        name: Box<Expr>,
        func: Box<FunctionExpr>,
        span: Span,
    },
    Assign {
        vars: Vec<Expr>,
        values: Vec<Expr>,
        span: Span,
    },
    CompoundAssign {
        var: Box<Expr>,
        value: Box<Expr>,
        span: Span,
    },
    Return {
        values: Vec<Expr>,
        span: Span,
    },
    Expr {
        expr: Box<Expr>,
        span: Span,
    },
    TypeAlias {
        name: String,
        exported: bool,
        generics: Vec<GenericTypeParam>,
        generic_packs: Vec<GenericTypePackParam>,
        ty: AstType,
        span: Span,
    },
    TypeFunction {
        name: String,
        exported: bool,
        body: Option<Box<FunctionExpr>>,
        span: Span,
    },
    If {
        condition: Box<Expr>,
        condition_local: Option<Box<LocalBinding>>,
        then_body: Block,
        else_body: Option<Box<Stat>>,
        span: Span,
    },
    While {
        condition: Box<Expr>,
        condition_local: Option<Box<LocalBinding>>,
        body: Block,
        span: Span,
    },
    Repeat {
        body: Block,
        condition: Box<Expr>,
        span: Span,
    },
    For {
        var: Box<LocalBinding>,
        from: Box<Expr>,
        to: Box<Expr>,
        step: Option<Box<Expr>>,
        body: Block,
        span: Span,
    },
    ForIn {
        vars: Vec<LocalBinding>,
        values: Vec<Expr>,
        body: Block,
        span: Span,
    },
    Block {
        block: Block,
    },
    TryCatch {
        try_body: Block,
        catch_var: Option<LocalBinding>,
        catch_body: Block,
        span: Span,
    },
    Other {
        span: Span,
    },
}

impl Stat {
    pub fn has_generics(&self) -> bool {
        matches!(self, Self::TypeAlias { generics, generic_packs, .. }
            if !generics.is_empty() || !generic_packs.is_empty())
    }

    pub fn span(&self) -> Span {
        match self {
            Self::Local { span, .. }
            | Self::LocalFunction { span, .. }
            | Self::Function { span, .. }
            | Self::Assign { span, .. }
            | Self::CompoundAssign { span, .. }
            | Self::Return { span, .. }
            | Self::Expr { span, .. }
            | Self::TypeAlias { span, .. }
            | Self::TypeFunction { span, .. }
            | Self::If { span, .. }
            | Self::While { span, .. }
            | Self::Repeat { span, .. }
            | Self::For { span, .. }
            | Self::ForIn { span, .. }
            | Self::TryCatch { span, .. }
            | Self::Other { span } => *span,
            Self::Block { block } => block.span,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnaryOp {
    Not,
    Minus,
    Len,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TableItemKind {
    List,
    Record,
    General,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TableItem {
    pub kind: TableItemKind,
    pub key: Option<Expr>,
    pub value: Expr,
    pub span: Span,
}

impl TableItem {
    /// Returns the string key name if this item is a named record entry (`foo = val`).
    pub fn record_key(&self) -> Option<&str> {
        if self.kind != TableItemKind::Record {
            return None;
        }
        match self.key.as_ref().map(Expr::unwrap_group) {
            Some(Expr::String { value, .. }) => Some(value.as_str()),
            _ => None,
        }
    }

    /// Returns the string key name if this item is a named record entry (`foo = val`)
    /// or a bracketed string literal key (`["foo"] = val`).
    pub fn string_key(&self) -> Option<&str> {
        match self.kind {
            TableItemKind::Record | TableItemKind::General => {
                match self.key.as_ref().map(Expr::unwrap_group) {
                    Some(Expr::String { value, .. }) => Some(value.as_str()),
                    _ => None,
                }
            }
            TableItemKind::List => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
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
        raw_bytes: Vec<u8>,
        span: Span,
    },
    Local {
        id: LocalId,
        name: String,
        span: Span,
    },
    Global {
        name: String,
        span: Span,
    },
    Group {
        expr: Box<Expr>,
        span: Span,
    },
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
        span: Span,
    },
    Binary {
        left: Box<Expr>,
        right: Box<Expr>,
        span: Span,
    },
    IndexName {
        expr: Box<Expr>,
        index: String,
        span: Span,
    },
    IndexExpr {
        expr: Box<Expr>,
        index: Box<Expr>,
        span: Span,
    },
    Call {
        func: Box<Expr>,
        args: Vec<Expr>,
        is_self: bool,
        span: Span,
    },
    Function {
        func: Box<FunctionExpr>,
    },
    Table {
        items: Vec<TableItem>,
        span: Span,
    },
    TypeAssertion {
        expr: Box<Expr>,
        ty: Box<AstType>,
        span: Span,
    },
    IfElse {
        condition: Box<Expr>,
        condition_local: Option<Box<LocalBinding>>,
        then_expr: Box<Expr>,
        else_expr: Option<Box<Expr>>,
        span: Span,
    },
    InterpString {
        expressions: Vec<Expr>,
        span: Span,
    },
    Instantiate {
        expr: Box<Expr>,
        type_args: Vec<AstType>,
        span: Span,
    },
    Varargs {
        span: Span,
    },
    Other {
        span: Span,
    },
}

impl Expr {
    pub fn span(&self) -> Span {
        match self {
            Self::Nil { span }
            | Self::Bool { span, .. }
            | Self::Number { span, .. }
            | Self::String { span, .. }
            | Self::Local { span, .. }
            | Self::Global { span, .. }
            | Self::Group { span, .. }
            | Self::Unary { span, .. }
            | Self::Binary { span, .. }
            | Self::IndexName { span, .. }
            | Self::IndexExpr { span, .. }
            | Self::Call { span, .. }
            | Self::Table { span, .. }
            | Self::TypeAssertion { span, .. }
            | Self::IfElse { span, .. }
            | Self::InterpString { span, .. }
            | Self::Instantiate { span, .. }
            | Self::Varargs { span }
            | Self::Other { span } => *span,
            Self::Function { func } => func.span,
        }
    }

    /// Strips any wrapping parenthesized groups `(expr)`.
    pub fn unwrap_group(&self) -> &Self {
        let mut cur = self;
        while let Self::Group { expr, .. } = cur {
            cur = expr;
        }
        cur
    }

    /// Returns `Some(value)` if this expression is a numeric literal or negated numeric literal
    /// (e.g. `42`, `-1`, `(-3.5)`). `Some(None)` represents a non-finite numeric literal.
    pub fn as_number_literal(&self) -> Option<Option<f64>> {
        match self.unwrap_group() {
            Self::Number { value, .. } => Some(*value),
            Self::Unary {
                op: UnaryOp::Minus,
                expr,
                ..
            } => expr.as_number_literal().map(|opt| opt.map(|n| -n)),
            _ => None,
        }
    }

    /// Returns `true` if this expression is `nil` (possibly wrapped in groups or type assertions).
    pub fn is_nil_literal(&self) -> bool {
        match self.unwrap_group() {
            Self::Nil { .. } => true,
            Self::TypeAssertion { expr, .. } => expr.is_nil_literal(),
            _ => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum AstType {
    Nil {
        span: Span,
    },
    Reference {
        prefix: Option<String>,
        prefix_local: Option<LocalId>,
        name: String,
        params: Vec<AstTypeOrPack>,
        span: Span,
    },
    Typeof {
        expr: Box<Expr>,
        span: Span,
    },
    Function {
        signature: Box<AstFunctionType>,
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

#[derive(Debug, Clone, PartialEq)]
pub struct AstTableProp {
    pub name: String,
    pub ty: AstType,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AstTableIndexer {
    pub key: AstType,
    pub value: AstType,
    pub span: Span,
}

impl AstType {
    pub fn span(&self) -> Option<Span> {
        match self {
            Self::Nil { span }
            | Self::Reference { span, .. }
            | Self::Typeof { span, .. }
            | Self::Function { span, .. }
            | Self::LiteralBool { span, .. }
            | Self::LiteralString { span, .. }
            | Self::Union { span, .. }
            | Self::Intersection { span, .. }
            | Self::Table { span, .. }
            | Self::Unsupported { span } => Some(*span),
            Self::Unknown => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct GenericParam<T> {
    pub name: String,
    pub default: Option<T>,
    pub default_span: Option<Span>,
    pub span: Span,
}

pub type GenericTypeParam = GenericParam<AstType>;
pub type GenericTypePackParam = GenericParam<AstTypePack>;

#[derive(Debug, Clone, PartialEq)]
pub enum AstTypeOrPack {
    Type(AstType),
    Pack(AstTypePack),
}

#[derive(Debug, Clone, PartialEq)]
pub enum AstTypePack {
    Explicit {
        types: Vec<AstType>,
        tail: Option<Box<AstTypePack>>,
        span: Span,
    },
    Variadic {
        ty: Box<AstType>,
        span: Span,
    },
    Generic {
        name: String,
        span: Span,
    },
    Unsupported {
        span: Span,
    },
}

impl AstTypePack {
    pub fn span(&self) -> Span {
        match self {
            Self::Explicit { span, .. }
            | Self::Variadic { span, .. }
            | Self::Generic { span, .. }
            | Self::Unsupported { span } => *span,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AstFunctionType {
    pub generics: Vec<GenericTypeParam>,
    pub generic_packs: Vec<GenericTypePackParam>,
    pub params: Vec<AstType>,
    pub tail: Option<Box<AstTypePack>>,
    pub return_pack: AstTypePack,
}
