use crate::compiler::diagnostics::Diagnostics;
use crate::compiler::features::imports::ir::{ExtractedRequire, ImportsIr, ModuleImports};
use crate::compiler::ir::{ParsedFile, ProjectIr};

pub fn extract(file: &ParsedFile, project: &mut ProjectIr, _diagnostics: &mut Diagnostics) {
    let requires = file
        .analysis
        .requires
        .iter()
        .map(|req| ExtractedRequire {
            target: req.target.clone(),
            call_span: req.call_span,
            arg_span: req.arg_span,
        })
        .collect();

    let ir = project.features.get_or_default::<ImportsIr>();
    ir.by_module.insert(
        file.source.relative_path.clone(),
        ModuleImports { requires },
    );
}
