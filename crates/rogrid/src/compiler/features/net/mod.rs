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

/// Compiles `rg.remote(...)` networking endpoints: extracts endpoint signatures,
/// validates boundary types & realm rules, and emits runtime validators, proxies,
/// boot scripts, and `--!strict` `@rogrid/net` / `@net/*` editor stubs.
pub struct NetFeature;

impl Feature for NetFeature {
    fn name(&self) -> &'static str {
        "net"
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
