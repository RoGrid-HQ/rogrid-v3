mod codegen;
mod extract;
mod ir;
mod rewrite;
mod validate;

use crate::compiler::diagnostics::Diagnostics;
use crate::compiler::feature::Feature;
use crate::compiler::ir::{EmitPlan, ParsedFile, ProjectIr};

pub const DIAG_IMPORT_DUPLICATE_MODULE: &str = "import/duplicate-module";

/// Validates `require("...")` imports, enforces realm & multi-place isolation,
/// and rewrites module imports to Roblox runtime `require(...)` paths.
pub struct ImportsFeature;

impl Feature for ImportsFeature {
    fn name(&self) -> &'static str {
        "imports"
    }

    fn extract(&self, file: &ParsedFile, project: &mut ProjectIr, diagnostics: &mut Diagnostics) {
        extract::extract(file, project, diagnostics);
    }

    fn validate(&self, project: &mut ProjectIr, diagnostics: &mut Diagnostics) {
        validate::validate(project, diagnostics);
    }

    fn generate(
        &self,
        project: &ProjectIr,
        emit_plan: &mut EmitPlan,
        diagnostics: &mut Diagnostics,
    ) {
        codegen::generate(project, emit_plan, diagnostics);
    }
}
