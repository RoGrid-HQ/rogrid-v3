use crate::compiler::diagnostics::Diagnostics;
use crate::compiler::ir::{EmitPlan, ParsedFile, ProjectIr};

/// Contract implemented by every compiler feature under `compiler/features/<name>/`.
///
/// All stage hooks default to no-ops so a feature only implements what it needs.
pub trait Feature {
    fn name(&self) -> &'static str;

    /// Stage 2: Extract feature-specific IR from a parsed Luau file.
    /// Raw Luau ASTs are only accessible in this stage.
    fn extract(
        &self,
        _file: &ParsedFile,
        _project: &mut ProjectIr,
        _diagnostics: &mut Diagnostics,
    ) {
    }

    /// Stage 3: Validate cross-file invariants against typed IR.
    fn validate(&self, _project: &ProjectIr, _diagnostics: &mut Diagnostics) {}

    /// Stage 4: Contribute generated Luau, runtime modules, or type stubs to `EmitPlan`.
    fn generate(
        &self,
        _project: &ProjectIr,
        _emit_plan: &mut EmitPlan,
        _diagnostics: &mut Diagnostics,
    ) {
    }
}
