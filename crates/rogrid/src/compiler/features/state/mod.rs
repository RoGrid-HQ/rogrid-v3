mod codegen;
mod extract;
pub mod ir;
mod stubs;
mod validate;

use crate::compiler::diagnostics::Diagnostics;
use crate::compiler::feature::Feature;
use crate::compiler::ir::{EmitPlan, ParsedFile, ProjectIr};

/// Compiles `@rogrid/state` declarations (`State.global`, `State.player`, `State.dict`)
/// and visibility controls (`State.show`, `State.showAll`, `State.hide`, `State.hideAll`):
/// validates state names, options, and value/key types, and emits the `--!strict` runtime,
/// server/client boot scripts, and per-realm `@rogrid/state` editor stubs.
pub struct StateFeature;

impl Feature for StateFeature {
    fn name(&self) -> &'static str {
        "state"
    }

    fn init(&self, project: &mut ProjectIr) {
        extract::init(project);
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
