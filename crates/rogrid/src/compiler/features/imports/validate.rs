use super::DIAG_IMPORT_DUPLICATE_MODULE;
use crate::compiler::diagnostics::Diagnostics;
use crate::compiler::features::imports::ir::ImportsIr;
use crate::compiler::ir::ProjectIr;
use crate::compiler::layout::display_forward_slashes;
use crate::compiler::resolve;

pub fn validate(project: &ProjectIr, diagnostics: &mut Diagnostics) {
    for &(first_idx, dup_idx) in project.module_index.duplicates() {
        let first = &project.modules[first_idx];
        let dup = &project.modules[dup_idx];
        diagnostics.error(
            DIAG_IMPORT_DUPLICATE_MODULE,
            format!(
                "module `{}` collides with `{}` (both resolve to the same logical require path)",
                display_forward_slashes(&dup.relative_path),
                display_forward_slashes(&first.relative_path)
            ),
            Some(dup.relative_path.clone()),
            None,
        );
    }

    let Some(imports_ir) = project.features.get::<ImportsIr>() else {
        return;
    };

    for module in &project.modules {
        let Some(mod_imports) = imports_ir.by_module.get(&module.relative_path) else {
            continue;
        };

        for req in &mod_imports.requires {
            if let Err(err) = project.resolve_module(module, &req.target) {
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
