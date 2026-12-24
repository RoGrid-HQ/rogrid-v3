pub mod analysis;
pub mod ast;
pub mod constants;
mod ffi;

use std::slice;
use std::sync::Once;

use serde::Deserialize;

pub use ast::{
    AstTableIndexer, AstTableProp, AstType, Block, ExportedCall, Expr, FunctionExpr, LocalBinding,
    LocalId, MemberCall, RequireBinding, RequireCall, Stat, TableItem, TableItemKind,
    TypeAliasDecl, UnaryOp,
};

static INIT_FLAGS: Once = Once::new();

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
pub struct Position {
    pub line: u32,
    pub column: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
pub struct Span {
    pub begin: Position,
    pub end: Position,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct HotComment {
    pub header: bool,
    pub content: String,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SyntaxError {
    pub message: String,
    pub span: Span,
}

#[derive(Debug, Clone, Default)]
pub struct ParseOptions {
    pub capture_comments: bool,
}

#[derive(Debug, Deserialize)]
struct RawParsePayload {
    lines: usize,
    hot_comments: Vec<HotComment>,
    errors: Vec<SyntaxError>,
    root: Block,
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

    // SAFETY: `source` is a valid UTF-8 buffer of `source.len()` bytes; the returned
    // pointer is owned by C++ and freed unconditionally before this function returns.
    let raw =
        unsafe { ffi::rogrid_luau_parse(source.as_ptr(), source.len(), options.capture_comments) };
    assert!(!raw.is_null(), "rogrid_luau_parse returned null");

    let payload: RawParsePayload = unsafe {
        let res = &*raw;
        assert!(
            !res.json_ptr.is_null(),
            "rogrid_luau_parse returned null JSON buffer"
        );
        let bytes = slice::from_raw_parts(res.json_ptr, res.json_len);
        let json_str = String::from_utf8_lossy(bytes);
        serde_json::from_str(&json_str)
            .expect("failed to deserialize AST JSON from rogrid-luau C++ bridge")
    };

    unsafe {
        ffi::rogrid_luau_parse_result_free(raw);
    }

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
    fn tracks_aliased_modules_aliased_methods_and_parenthesized_returns() {
        let src = r#"--!strict
local Net = require("@rogrid/net")
local State = require("@rogrid/state")

local N2 = Net
local remote = Net.remote
local g = State.global

local match = g("match", { round = 1 })

local M = {}
M.buy = remote(function(player: Player) end)
M.sell = N2.remote(function(player: Player) end)

return (M)
"#;
        let out = parse(src);
        assert!(!out.has_errors(), "unexpected errors: {:?}", out.errors);
        assert_eq!(out.exported_calls.len(), 2);
        assert_eq!(out.exported_calls[0].export_name, "buy");
        assert_eq!(out.exported_calls[0].require_target, "@rogrid/net");
        assert_eq!(out.exported_calls[0].method, "remote");
        assert_eq!(out.exported_calls[1].export_name, "sell");
        assert_eq!(out.exported_calls[1].require_target, "@rogrid/net");
        assert_eq!(out.exported_calls[1].method, "remote");

        let state_call = out
            .member_calls
            .iter()
            .find(|c| c.require_target == "@rogrid/state")
            .expect("expected aliased State.global call");
        assert!(state_call.top_level);
        assert_eq!(state_call.method, "global");
        assert_eq!(state_call.binding_name.as_deref(), Some("match"));
    }

    #[test]
    fn extracts_member_calls_with_annotations_nested_tables_and_type_assertions() {
        let src = r#"--!strict
local State = require("@rogrid/state")

type Save = { level: number }

local match = State.global("match", { arena = "Dunes", timeLeft = 60, nested = { ok = true } })
local admin = State.global("admin", { private = true }, { logs = {} :: { string } })
local save = State.player("save", nil :: Save?)
local scores: { [Team]: { points: number } } = State.dict("scores", { points = 0 })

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
        assert_eq!(out.member_calls[1].args.len(), 3);
        assert!(out.member_calls[2].top_level);
        assert!(matches!(
            out.member_calls[2].args[1],
            Expr::TypeAssertion { .. }
        ));
        assert!(out.member_calls[3].top_level);
        assert!(out.member_calls[3].binding_annotation.is_some());
        assert!(!out.member_calls[4].top_level);
        assert_eq!(out.member_calls[4].method, "show");
    }

    #[test]
    fn reports_syntax_errors_with_span() {
        let src = "local x = \n";
        let out = parse(src);
        assert!(out.has_errors());
        assert_eq!(out.errors[0].span.begin.line, 1);
    }
}
