mod codegen;
mod extract;
pub mod ir;
mod stubs;
mod types;
mod validate;
mod validators;

use crate::compiler::diagnostics::Diagnostics;
use crate::compiler::feature::Feature;
use crate::compiler::ir::{EmitPlan, ParsedFile, ProjectIr};

/// Compiles `rg.remote(...)` C->S and S->C endpoints, generates automatic Luau runtime
/// validators, `--!strict` `@rogrid` and `@net/*` editor stubs, and Roblox boot/proxy modules.
pub struct NetFeature;

impl Feature for NetFeature {
    fn name(&self) -> &'static str {
        "net"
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
