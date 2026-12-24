pub mod analysis;
pub mod ast;
pub mod constants;
mod decode;
mod ffi;

use std::slice;
use std::sync::Once;

pub use ast::{
    AstTableIndexer, AstTableProp, AstType, Block, ExportedCall, Expr, FunctionExpr, LocalBinding,
    LocalId, MemberCall, RequireBinding, RequireCall, Stat, TableItem, TableItemKind,
    TypeAliasDecl, UnaryOp,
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
    pub requires: Vec<RequireCall>,
    pub require_bindings: Vec<RequireBinding>,
    pub type_aliases: Vec<TypeAliasDecl>,
    pub exported_calls: Vec<ExportedCall>,
    pub member_calls: Vec<MemberCall>,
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
    ensure_default_flags_initialized();

    // SAFETY: `source` is a valid UTF-8 buffer of `source.len()` bytes; `ParseResultGuard`
    // frees the returned C++ buffer unconditionally even if decoding unwinds.
    let raw =
        unsafe { ffi::rogrid_luau_parse(source.as_ptr(), source.len(), options.capture_comments) };
    assert!(!raw.is_null(), "rogrid_luau_parse returned null");
    let guard = ParseResultGuard(raw);

    let decoded = unsafe {
        let res = &*guard.0;
        assert!(
            !res.data_ptr.is_null(),
            "rogrid_luau_parse returned null binary AST buffer"
        );
        let bytes = slice::from_raw_parts(res.data_ptr, res.data_len);
        decode::decode_parse_result(bytes)
    };
    drop(guard);

    match decoded {
        Ok(payload) => {
            let analyzed = analysis::analyze_module(&payload.root);
            ParseOutput {
                lines: payload.lines,
                hot_comments: payload.hot_comments,
                errors: payload.errors,
                root: payload.root,
                requires: analyzed.requires,
                require_bindings: analyzed.require_bindings,
                type_aliases: analyzed.type_aliases,
                exported_calls: analyzed.exported_calls,
                member_calls: analyzed.member_calls,
            }
        }
        Err(err) => {
            let zero = Span {
                begin: Position { line: 0, column: 0 },
                end: Position { line: 0, column: 0 },
            };
            ParseOutput {
                lines: source.lines().count(),
                hot_comments: Vec::new(),
                errors: vec![SyntaxError {
                    message: format!("failed to decode Luau AST: {err}"),
                    span: zero,
                }],
                root: Block {
                    body: Vec::new(),
                    span: zero,
                },
                requires: Vec::new(),
                require_bindings: Vec::new(),
                type_aliases: Vec::new(),
                exported_calls: Vec::new(),
                member_calls: Vec::new(),
            }
        }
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
    fn parses_luau_modularity_and_if_local_syntax() {
        let src = r#"--!strict
export local count: number = 1

export function greet(name: string?): string
    if local actual = name then
        return "Hello " .. actual
    end
    return "Hello"
end
"#;
        let out = parse(src);
        assert!(!out.has_errors(), "unexpected errors: {:?}", out.errors);
        assert_eq!(out.root.body.len(), 2);
        assert!(matches!(
            &out.root.body[0],
            Stat::Local {
                is_exported: true,
                vars,
                ..
            } if vars.len() == 1 && vars[0].name == "count"
        ));
        assert!(matches!(
            &out.root.body[1],
            Stat::LocalFunction { name, .. } if name.is_exported && name.name == "greet"
        ));
    }

    #[test]
    fn extracts_string_require_calls_and_ignores_shadowed_local() {
        let src = r#"--!strict
local Math = require("@shared/Math")
local Helper = require "./Helper"

local function loadLater()
    return require("@lobby/server/Queue")
end

local function shadowed()
    local require = function(_: string) return nil end
    return require("@not/a/real/import")
end
"#;
        let out = parse(src);
        assert!(!out.has_errors(), "unexpected errors: {:?}", out.errors);
        assert_eq!(out.requires.len(), 3);
        assert_eq!(out.requires[0].target, "@shared/Math");
        assert_eq!(out.requires[0].arg_span.begin.line, 1);
        assert_eq!(out.requires[1].target, "./Helper");
        assert_eq!(out.requires[2].target, "@lobby/server/Queue");
    }

    #[test]
    fn extracts_bindings_type_aliases_and_exported_calls() {
        let src = r#"--!strict
local Net = require("@rogrid/net")
local Types = require("@shared/Types")

export type Purchase = {
    itemId: string,
    qty: number,
    tags: { string }?,
}

export type Box<T> = { value: T }

export const buy = Net.remote(function(player: Player, req: Types.Purchase): boolean
    return true
end)

export const aim = Net.remote({ unreliable = true }, function(player: Player, dir: Vector3)
end)
"#;
        let out = parse(src);
        assert!(!out.has_errors(), "unexpected errors: {:?}", out.errors);
        assert_eq!(out.require_bindings.len(), 2);
        assert_eq!(out.require_bindings[0].binding, "Net");
        assert_eq!(out.require_bindings[0].target, "@rogrid/net");
        assert_eq!(out.type_aliases.len(), 2);
        assert_eq!(out.type_aliases[0].name, "Purchase");
        assert!(out.type_aliases[0].exported);
        assert!(!out.type_aliases[0].has_generics);
        assert_eq!(out.type_aliases[1].name, "Box");
        assert!(out.type_aliases[1].has_generics);
        assert_eq!(out.exported_calls.len(), 2);
        assert_eq!(out.exported_calls[0].export_name, "buy");
        assert_eq!(out.exported_calls[0].object, "Net");
        assert_eq!(out.exported_calls[0].method, "remote");
        assert_eq!(out.exported_calls[1].export_name, "aim");
        assert_eq!(out.exported_calls[1].args.len(), 2);
    }

    #[test]
    fn tracks_aliased_modules_aliased_methods_parenthesized_and_frozen_returns() {
        let src = r#"--!strict
local Net = require("@rogrid/net")
local State = require("@rogrid/state")

local N2 = Net
local remote = Net.remote
local g = State.global

local match = g({ round = 1 })

local M = {}
M.buy = remote(function(player: Player) end)
M.sell = N2.remote(function(player: Player) end)
M.match = match

return table.freeze((M))
"#;
        let out = parse(src);
        assert!(!out.has_errors(), "unexpected errors: {:?}", out.errors);
        assert_eq!(out.exported_calls.len(), 3);
        assert_eq!(out.exported_calls[0].export_name, "buy");
        assert_eq!(out.exported_calls[1].export_name, "sell");
        assert_eq!(out.exported_calls[2].export_name, "match");
        assert_eq!(out.exported_calls[2].require_target, "@rogrid/state");

        // Inline `return table.freeze({ ... })` also works.
        let inline_frozen = r#"--!strict
local Net = require("@rogrid/net")
return table.freeze({
    ping = Net.remote(function(player: Player) end),
})
"#;
        let out2 = parse(inline_frozen);
        assert!(!out2.has_errors(), "{:?}", out2.errors);
        assert_eq!(out2.exported_calls.len(), 1);
        assert_eq!(out2.exported_calls[0].export_name, "ping");
    }

    #[test]
    fn handles_deeply_nested_ui_trees_callbacks_elseif_and_concat_chains() {
        // 60 nested Vide/React-style UI calls (~300 JSON depth levels previously, panicked at 25).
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

        // 150-branch elseif chain (previously panicked at 120).
        let mut if_chain = String::from(
            "--!strict\nlocal function f(x: number): number\n\tif x == 0 then return 0\n",
        );
        for i in 1..=150 {
            if_chain.push_str(&format!("\telseif x == {i} then return {i}\n"));
        }
        if_chain.push_str("\telse return -1 end\nend\nreturn f\n");
        let if_out = parse(&if_chain);
        assert!(!if_out.has_errors(), "{:?}", if_out.errors);

        // 150-term string concat chain (previously panicked at 122).
        let mut concat = String::from("--!strict\nlocal s = \"0\"");
        for i in 1..=150 {
            concat.push_str(&format!(" .. \"{i}\""));
        }
        concat.push_str("\nreturn s\n");
        let concat_out = parse(&concat);
        assert!(!concat_out.has_errors(), "{:?}", concat_out.errors);

        // 50 nested callbacks (previously panicked at 20).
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
    fn extracts_member_calls_with_annotations_nested_tables_and_type_assertions() {
        let src = r#"--!strict
local State = require("@rogrid/state")

type Save = { level: number }

local match = State.global({ arena = "Dunes", timeLeft = 60, nested = { ok = true } })
local admin = State.global({ private = true }, { logs = {} :: { string } })
local save = State.player(nil :: Save?)
local scores: { [Team]: { points: number } } = State.dict({ points = 0 })

local function helper()
    State.show(admin, player)
end
"#;
        let out = parse(src);
        assert!(!out.has_errors(), "unexpected errors: {:?}", out.errors);
        assert_eq!(out.member_calls.len(), 5);
        assert!(out.member_calls[0].top_level);
        assert_eq!(out.member_calls[0].method, "global");
        assert_eq!(out.member_calls[0].binding_name.as_deref(), Some("match"));
        assert!(out.member_calls[1].top_level);
        assert_eq!(out.member_calls[1].args.len(), 2);
        assert!(out.member_calls[2].top_level);
        assert!(matches!(
            out.member_calls[2].args[0],
            Expr::TypeAssertion { .. }
        ));
        assert!(out.member_calls[3].top_level);
        assert!(out.member_calls[3].binding_annotation.is_some());
        assert!(!out.member_calls[4].top_level);
        assert_eq!(out.member_calls[4].method, "show");
    }

    #[test]
    fn clears_stale_table_exports_when_fields_or_table_are_overwritten() {
        let overwritten_field = r#"--!strict
local Net = require("@rogrid/net")
local M = {}
M.buy = Net.remote(function(player: Player) end)
M.sell = Net.remote(function(player: Player) end)
M.buy = function() end
M.keep = Net.remote(function(player: Player) end)
M.sell = nil
return M
"#;
        let out = parse(overwritten_field);
        assert!(!out.has_errors(), "{:?}", out.errors);
        assert_eq!(out.exported_calls.len(), 1);
        assert_eq!(out.exported_calls[0].export_name, "keep");
        // All 3 `Net.remote` calls are still recorded as member_calls so `net/unexported-remote` catches them!
        assert_eq!(out.member_calls.len(), 3);

        let overwritten_table = r#"--!strict
local Net = require("@rogrid/net")
local M = { buy = Net.remote(function(player: Player) end) }
M = getSomething()
return M
"#;
        let out2 = parse(overwritten_table);
        assert!(!out2.has_errors(), "{:?}", out2.errors);
        assert!(out2.exported_calls.is_empty());
        assert_eq!(out2.member_calls.len(), 1);
    }

    #[test]
    fn reports_syntax_errors_with_span() {
        let src = "local x = \n";
        let out = parse(src);
        assert!(out.has_errors());
        assert_eq!(out.errors[0].span.begin.line, 1);
    }
}
