use std::path::PathBuf;

use rogrid_luau::Span;

/// Diagnostic codes emitted by the base compiler and module resolver.
pub const DIAG_SYNTAX_ERROR: &str = "syntax/parse-error";
pub const DIAG_LAYOUT_AMBIGUOUS_SRC: &str = "layout/ambiguous-src";
pub const DIAG_LAYOUT_MISSING_GROUP: &str = "layout/missing-group";
pub const DIAG_LAYOUT_MISSING_PLACE: &str = "layout/missing-place";
pub const DIAG_LAYOUT_MODULE_FOLDER_COLLISION: &str = "layout/module-folder-collision";
pub const DIAG_LAYOUT_OUTPUT_COLLISION: &str = "layout/output-collision";
pub const DIAG_LAYOUT_INVALID_LUAURC: &str = "layout/invalid-luaurc";
pub const DIAG_LAYOUT_FORBIDDEN_SCRIPT_SUFFIX: &str = "layout/forbidden-script-suffix";
pub const DIAG_LAYOUT_ROOT_INIT_FORBIDDEN: &str = "layout/root-init-forbidden";
pub const DIAG_LAYOUT_ENTRYPOINT_CASE: &str = "layout/entrypoint-case";
pub const DIAG_LAYOUT_SHARED_ENTRYPOINT: &str = "layout/shared-entrypoint";
pub const DIAG_LAYOUT_LUA_EXTENSION: &str = "layout/unsupported-lua-extension";
pub const DIAG_IMPORT_UNKNOWN_ALIAS: &str = "import/unknown-alias";
pub const DIAG_IMPORT_NOT_FOUND: &str = "import/not-found";
pub const DIAG_IMPORT_CROSS_REALM: &str = "import/cross-realm";
pub const DIAG_IMPORT_CROSS_PLACE: &str = "import/cross-place";
pub const DIAG_IMPORT_ENTRYPOINT: &str = "import/entrypoint";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub severity: Severity,
    pub code: String,
    pub message: String,
    pub file: Option<PathBuf>,
    pub span: Option<Span>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Diagnostics {
    items: Vec<Diagnostic>,
}

impl Diagnostics {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, diagnostic: Diagnostic) {
        self.items.push(diagnostic);
    }

    pub fn error(
        &mut self,
        code: impl Into<String>,
        message: impl Into<String>,
        file: Option<PathBuf>,
        span: Option<Span>,
    ) {
        self.push(Diagnostic {
            severity: Severity::Error,
            code: code.into(),
            message: message.into(),
            file,
            span,
        });
    }

    pub fn warning(
        &mut self,
        code: impl Into<String>,
        message: impl Into<String>,
        file: Option<PathBuf>,
        span: Option<Span>,
    ) {
        self.push(Diagnostic {
            severity: Severity::Warning,
            code: code.into(),
            message: message.into(),
            file,
            span,
        });
    }

    pub fn has_errors(&self) -> bool {
        self.items.iter().any(|d| d.severity == Severity::Error)
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn items(&self) -> &[Diagnostic] {
        &self.items
    }
}
