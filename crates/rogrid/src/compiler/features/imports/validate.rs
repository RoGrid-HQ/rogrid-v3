use crate::compiler::diagnostics::Diagnostics;
use crate::compiler::features::imports::ir::ImportsIr;
use crate::compiler::features::imports::resolve;
use crate::compiler::ir::ProjectIr;

pub fn validate(project: &ProjectIr, diagnostics: &mut Diagnostics) {
    let Some(imports_ir) = project.features.get::<ImportsIr>() else {
        return;
    };

    let index = resolve::build_index(project);

    for module in &project.modules {
        let Some(mod_imports) = imports_ir.by_module.get(&module.relative_path) else {
            continue;
        };

        for req in &mod_imports.requires {
            if let Err(err) = index.resolve(module, &req.target, project) {
                diagnostics.error(
                    resolve::diagnostic_code(err.kind),
                    err.message,
                    Some(module.relative_path.clone()),
                    Some(req.arg_span),
                );
            }
        }
    }
}
