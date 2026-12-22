use std::path::PathBuf;

use rogrid_luau::Span;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedRequire {
    pub target: String,
    pub call_span: Span,
    pub arg_span: Span,
}

#[derive(Debug, Clone, Default)]
pub struct ModuleImports {
    pub requires: Vec<ExtractedRequire>,
}

/// Per-project IR owned exclusively by `compiler/features/imports/`.
#[derive(Debug, Default)]
pub struct ImportsIr {
    /// Keyed by `ModuleIr.relative_path` for O(1) lookup without duplicating module indices.
    pub by_module: std::collections::BTreeMap<PathBuf, ModuleImports>,
}
