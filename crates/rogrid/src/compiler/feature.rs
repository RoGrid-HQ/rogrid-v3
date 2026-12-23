use crate::compiler::diagnostics::Diagnostics;
use crate::compiler::ir::{EmitPlan, ParsedFile, ProjectIr};
use crate::compiler::schema::ProjectSchema;

/// Contract implemented by every compiler feature under `compiler/features/<name>/`.
///
/// All stage hooks default to no-ops so a feature only implements what it needs.
pub trait Feature {
    fn name(&self) -> &'static str;

    /// Stage 2a: Register project-wide defaults (virtual aliases, base stubs) before
    /// per-file extraction runs, including for empty projects with zero `.luau` files.
    fn init(&self, _project: &mut ProjectIr) {}

    /// Stage 2b: Extract feature-specific IR from a parsed Luau file.
    /// Raw Luau ASTs are only accessible in this stage.
    fn extract(
        &self,
        _file: &ParsedFile,
        _project: &mut ProjectIr,
        _diagnostics: &mut Diagnostics,
    ) {
    }

    /// Stage 3: Validate cross-file invariants against typed IR and optionally cache
    /// resolved feature-private data inside `project.features` (must not mutate shared fields).
    fn validate(&self, _project: &mut ProjectIr, _diagnostics: &mut Diagnostics) {}

    /// Stage 4: Contribute generated Luau, runtime modules, or type stubs to `EmitPlan`.
    fn generate(
        &self,
        _project: &ProjectIr,
        _emit_plan: &mut EmitPlan,
        _diagnostics: &mut Diagnostics,
    ) {
    }

    /// Optional introspection hook: contribute read-only schema metadata for tooling/MCP.
    fn collect_schema(&self, _project: &ProjectIr, _schema: &mut ProjectSchema) {}
}
