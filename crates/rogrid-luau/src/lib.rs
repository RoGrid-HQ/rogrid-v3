pub mod ast;
pub mod constants;
mod decode;
mod ffi;

use std::slice;
use std::sync::Once;

pub use ast::{
    AstTableIndexer, AstTableProp, AstType, Block, Expr, FunctionExpr, LocalBinding, LocalId, Stat,
    TableItem, TableItemKind, UnaryOp,
};

static INIT_FLAGS: Once = Once::new();

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Position {
    pub line: u32,
    pub column: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Span {
    pub begin: Position,
    pub end: Position,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotComment {
    pub header: bool,
    pub content: String,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntaxError {
    pub message: String,
    pub span: Span,
}

#[derive(Debug, Clone, Default)]
pub struct ParseOptions {
    pub capture_comments: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParseOutput {
    pub lines: usize,
    pub hot_comments: Vec<HotComment>,
    pub errors: Vec<SyntaxError>,
    pub root: Block,
}

impl ParseOutput {
    pub fn has_errors(&self) -> bool {
        !self.errors.is_empty()
    }
}

struct ParseResultGuard(*mut ffi::RoGridLuauParseResult);

impl Drop for ParseResultGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` was allocated by `rogrid_luau_parse` and is freed once here.
            unsafe { ffi::rogrid_luau_parse_result_free(self.0) };
        }
    }
}

fn ensure_default_flags_initialized() {
    INIT_FLAGS.call_once(|| {
        for &(name, value) in constants::DEFAULT_PARSER_BOOL_FLAGS {
            // SAFETY: `name` points to valid UTF-8 bytes of length `name.len()`.
            let applied =
                unsafe { ffi::rogrid_luau_set_bool_flag(name.as_ptr(), name.len(), value) };
            assert!(
                applied,
                "failed to set Luau parser bool flag `{name}` (flag missing in vendored Luau)"
            );
        }
    });
}

pub fn parse(source: &str) -> ParseOutput {
    parse_with_options(source, &ParseOptions::default())
}

pub fn parse_with_options(source: &str, options: &ParseOptions) -> ParseOutput {
    if source.len() >= constants::PARSER_LARGE_STACK_THRESHOLD_BYTES
        && let Ok(output) = std::thread::scope(|s| {
            std::thread::Builder::new()
                .name("rogrid-luau-parse".to_string())
                .stack_size(constants::PARSER_THREAD_STACK_BYTES)
                .spawn_scoped(s, || parse_on_current_thread(source, options))
                .and_then(|handle| {
                    handle
                        .join()
                        .map_err(|_| std::io::Error::other("parser thread panicked"))
                })
        })
    {
        return output;
    }

    parse_on_current_thread(source, options)
}

fn parse_error_output(source: &str, message: String) -> ParseOutput {
    let zero = Span {
        begin: Position { line: 0, column: 0 },
        end: Position { line: 0, column: 0 },
    };
    ParseOutput {
        lines: source.lines().count(),
        hot_comments: Vec::new(),
        errors: vec![SyntaxError {
            message,
            span: zero,
        }],
        root: Block {
            body: Vec::new(),
            span: zero,
        },
    }
}

fn parse_on_current_thread(source: &str, options: &ParseOptions) -> ParseOutput {
    ensure_default_flags_initialized();

    // SAFETY: `source` is a valid UTF-8 buffer of `source.len()` bytes; `ParseResultGuard`
    // frees the returned C++ buffer unconditionally even if decoding unwinds.
    let raw =
        unsafe { ffi::rogrid_luau_parse(source.as_ptr(), source.len(), options.capture_comments) };
    if raw.is_null() {
        return parse_error_output(
            source,
            "Luau parser failed internally (exception or out of memory)".to_string(),
        );
    }
    let guard = ParseResultGuard(raw);

    let decoded = unsafe {
        let res = &*guard.0;
        if res.data_ptr.is_null() || res.data_len == 0 {
            drop(guard);
            return parse_error_output(
                source,
                "rogrid_luau_parse returned empty AST buffer".to_string(),
            );
        }
        let bytes = slice::from_raw_parts(res.data_ptr, res.data_len);
        decode::decode_parse_result(bytes)
    };
    drop(guard);

    match decoded {
        Ok(payload) => ParseOutput {
            lines: payload.lines,
            hot_comments: payload.hot_comments,
            errors: payload.errors,
            root: payload.root,
        },
        Err(err) => parse_error_output(source, format!("failed to decode Luau AST: {err}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_strict_luau_module() {
        let src = r#"--!strict
export type Item = { id: string, count: number }

local function helper(x: number): number
    return x + 1
end

return {
    helper = helper,
}
"#;
        let out = parse(src);
        assert!(!out.has_errors(), "unexpected errors: {:?}", out.errors);
        assert_eq!(out.hot_comments.len(), 1);
        assert_eq!(out.hot_comments[0].content, "strict");
        assert_eq!(out.root.body.len(), 3);
        assert!(matches!(
            &out.root.body[0],
            Stat::TypeAlias {
                exported: true,
                name,
                has_generics: false,
                ..
            } if name == "Item"
        ));
        assert!(matches!(
            &out.root.body[1],
            Stat::LocalFunction { name, .. } if name.name == "helper"
        ));
        assert!(matches!(&out.root.body[2], Stat::Return { .. }));
    }

    #[test]
    fn rejects_unshipped_experimental_luau_syntax_by_default() {
        for snippet in [
            "export const x = 1\n",
            "export local count: number = 1\n",
            "export function greet(name: string): string return name end\n",
            "local function f(x: number?) if local y = x then return y end return 0 end\n",
            "local function g(next: () -> number?) while local y = next() do local _ = y end end\n",
        ] {
            let out = parse(snippet);
            assert!(
                out.has_errors(),
                "expected experimental syntax to be rejected by default: {snippet}"
            );
        }
    }

    #[test]
    fn handles_deeply_nested_ui_trees_callbacks_elseif_and_concat_chains() {
        let mut ui = String::from("--!strict\nlocal function render(e: any)\n\treturn ");
        for _ in 0..60 {
            ui.push_str("e(\"Frame\", { child = ");
        }
        ui.push_str("e(\"TextLabel\", { Text = \"ok\" })");
        for _ in 0..60 {
            ui.push_str(" })");
        }
        ui.push_str("\nend\nreturn render\n");
        let ui_out = parse(&ui);
        assert!(!ui_out.has_errors(), "{:?}", ui_out.errors);

        let mut if_chain = String::from(
            "--!strict\nlocal function f(x: number): number\n\tif x == 0 then return 0\n",
        );
        for i in 1..=950 {
            if_chain.push_str(&format!("\telseif x == {i} then return {i}\n"));
        }
        if_chain.push_str("\telse return -1 end\nend\nreturn f\n");
        // Verify 950-branch elseif chains do not overflow even when called from a 1 MiB stack thread.
        let if_out = std::thread::Builder::new()
            .stack_size(1024 * 1024)
            .spawn(move || parse(&if_chain))
            .unwrap()
            .join()
            .unwrap();
        assert!(!if_out.has_errors(), "{:?}", if_out.errors);

        let mut concat = String::from("--!strict\nlocal s = \"0\"");
        for i in 1..=150 {
            concat.push_str(&format!(" .. \"{i}\""));
        }
        concat.push_str("\nreturn s\n");
        let concat_out = parse(&concat);
        assert!(!concat_out.has_errors(), "{:?}", concat_out.errors);

        let mut cb = String::from("--!strict\nlocal function run(f: any)\n");
        for _ in 0..50 {
            cb.push_str("\tf(function()\n");
        }
        cb.push_str("\t\treturn 1\n");
        for _ in 0..50 {
            cb.push_str("\tend)\n");
        }
        cb.push_str("end\nreturn run\n");
        let cb_out = parse(&cb);
        assert!(!cb_out.has_errors(), "{:?}", cb_out.errors);
    }

    #[test]
    fn preserves_raw_string_bytes_and_generic_instantiation_type_args() {
        let src = "--!strict\nlocal raw = \"\\255\\0\\254\"\nlocal x = make<<Team, number>>()\nreturn raw, x\n";
        let out = parse(src);
        assert!(!out.has_errors(), "{:?}", out.errors);

        let Stat::Local { values, .. } = &out.root.body[0] else {
            panic!("expected first stat to be local");
        };
        let Expr::String { raw_bytes, .. } = &values[0] else {
            panic!("expected string literal");
        };
        assert_eq!(raw_bytes, &[255, 0, 254]);

        let Stat::Local { values: v2, .. } = &out.root.body[1] else {
            panic!("expected second stat to be local");
        };
        let Expr::Call { func, .. } = &v2[0] else {
            panic!("expected call expr");
        };
        let Expr::Instantiate { type_args, .. } = func.as_ref() else {
            panic!("expected instantiate expr, got {func:?}");
        };
        assert_eq!(type_args.len(), 2);
        assert!(matches!(&type_args[0], AstType::Reference { name, .. } if name == "Team"));
        assert!(matches!(&type_args[1], AstType::Reference { name, .. } if name == "number"));
    }

    #[test]
    fn reports_syntax_errors_with_span() {
        let src = "local x = \n";
        let out = parse(src);
        assert!(out.has_errors());
        assert_eq!(out.errors[0].span.begin.line, 1);
    }
}
