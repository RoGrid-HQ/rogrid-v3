mod codegen;
mod extract;
pub mod ir;
pub(crate) mod resolve;
pub(crate) mod rewrite;
mod validate;

use crate::compiler::diagnostics::Diagnostics;
use crate::compiler::feature::Feature;
use crate::compiler::ir::{EmitPlan, ParsedFile, ProjectIr};

/// Validates `require("...")` imports, enforces realm & multi-place isolation,
/// and emits root `.luaurc`, per-place compiled `.luau` trees, and `default.project.json`.
pub struct ImportsFeature;

impl Feature for ImportsFeature {
    fn name(&self) -> &'static str {
        "imports"
    }

    fn extract(&self, file: &ParsedFile, project: &mut ProjectIr, diagnostics: &mut Diagnostics) {
        extract::extract(file, project, diagnostics);
    }

    fn validate(&self, project: &ProjectIr, diagnostics: &mut Diagnostics) {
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
