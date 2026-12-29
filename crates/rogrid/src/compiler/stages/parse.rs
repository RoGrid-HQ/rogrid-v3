use crate::compiler::analysis;
use crate::compiler::diagnostics::{self, Diagnostics};
use crate::compiler::ir::{ParsedFile, SourceFile};

/// Parses discovered Luau files using `rogrid-luau` and records syntax errors as diagnostics.
pub fn parse_files(sources: Vec<SourceFile>, diagnostics: &mut Diagnostics) -> Vec<ParsedFile> {
    let mut parsed = Vec::with_capacity(sources.len());

    for source in sources {
        let ast = rogrid_luau::parse(&source.contents);
        for err in &ast.errors {
            diagnostics.error(
                diagnostics::DIAG_SYNTAX_ERROR,
                err.message.clone(),
                Some(source.relative_path.clone()),
                Some(err.span),
            );
        }
        let analysis = analysis::analyze_module(&ast.root);
        parsed.push(ParsedFile {
            source,
            ast,
            analysis,
        });
    }

    parsed
}
