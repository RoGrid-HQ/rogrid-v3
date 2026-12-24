use crate::compiler::diagnostics::Diagnostics;
use crate::compiler::features::imports::ir::ImportsIr;
use crate::compiler::features::imports::rewrite::format_roblox_require;
use crate::compiler::ir::{EmitPlan, ProjectIr, TextEdit};
use crate::compiler::resolve::ResolvedTarget;

/// Contributes `require(...)` rewrite `TextEdit`s for every validated import.
/// Final source assembly, `.luaurc`, and `default.project.json` packaging live
/// in the feature-agnostic `stages::link` stage.
pub fn generate(project: &ProjectIr, emit_plan: &mut EmitPlan, _diagnostics: &mut Diagnostics) {
    let Some(imports_ir) = project.features.get::<ImportsIr>() else {
        return;
    };

    let is_multi_place = !project.config.places.is_empty();

    for module in &project.modules {
        let Some(mod_imports) = imports_ir.by_module.get(&module.relative_path) else {
            continue;
        };

        for req in &mod_imports.requires {
            if let Ok(resolved) = project.resolve_module(module, &req.target) {
                let replacement = match resolved {
                    ResolvedTarget::Module(target_idx) => {
                        let target = &project.modules[target_idx];
                        format_roblox_require(module, target, is_multi_place)
                    }
                    ResolvedTarget::Virtual(vm) => vm.roblox_require_for(module.realm).to_string(),
                };
                emit_plan.add_source_edit(
                    module.relative_path.clone(),
                    TextEdit {
                        span: req.call_span,
                        replacement,
                    },
                );
            }
        }
    }
}
