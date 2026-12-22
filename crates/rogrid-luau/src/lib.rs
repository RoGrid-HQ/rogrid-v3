pub mod ast;
pub mod constants;
mod ffi;

use std::slice;
use std::sync::Once;

use serde::Deserialize;

pub use ast::{
    AstTableIndexer, AstTableProp, AstType, CallArg, ExportedCall, LiteralValue, MemberCall,
    ModuleDetails, ParamDecl, RequireBinding, TableField, TypeAliasDecl,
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

impl From<ffi::RoGridLuauPosition> for Position {
    fn from(value: ffi::RoGridLuauPosition) -> Self {
        Self {
            line: value.line,
            column: value.column,
        }
    }
}

impl From<ffi::RoGridLuauSpan> for Span {
    fn from(value: ffi::RoGridLuauSpan) -> Self {
        Self {
            begin: value.begin.into(),
            end: value.end.into(),
        }
    }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TopLevelStatKind {
    Local,
    LocalFunction,
    Function,
    TypeAlias,
    TypeFunction,
    Return,
    Expr,
    Assign,
    Other,
}

impl From<ffi::RoGridLuauStatKind> for TopLevelStatKind {
    fn from(kind: ffi::RoGridLuauStatKind) -> Self {
        match kind {
            ffi::RoGridLuauStatKind::Local => Self::Local,
            ffi::RoGridLuauStatKind::LocalFunction => Self::LocalFunction,
            ffi::RoGridLuauStatKind::Function => Self::Function,
            ffi::RoGridLuauStatKind::TypeAlias => Self::TypeAlias,
            ffi::RoGridLuauStatKind::TypeFunction => Self::TypeFunction,
            ffi::RoGridLuauStatKind::Return => Self::Return,
            ffi::RoGridLuauStatKind::Expr => Self::Expr,
            ffi::RoGridLuauStatKind::Assign => Self::Assign,
            ffi::RoGridLuauStatKind::Other => Self::Other,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopLevelStat {
    pub kind: TopLevelStatKind,
    pub span: Span,
    pub exported: bool,
    pub is_const: bool,
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequireCall {
    pub call_span: Span,
    pub arg_span: Span,
    pub target: String,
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
    pub statements: Vec<TopLevelStat>,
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

unsafe fn bytes_to_string(ptr: *const u8, len: usize) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    let bytes = unsafe { slice::from_raw_parts(ptr, len) };
    Some(String::from_utf8_lossy(bytes).into_owned())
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

    let output = unsafe {
        let res = &*raw;

        let hot_comments = if res.hot_comments.is_null() || res.hot_comments_len == 0 {
            Vec::new()
        } else {
            slice::from_raw_parts(res.hot_comments, res.hot_comments_len)
                .iter()
                .map(|hc| HotComment {
                    header: hc.header,
                    content: bytes_to_string(hc.content_ptr, hc.content_len).unwrap_or_default(),
                    span: hc.span.into(),
                })
                .collect()
        };

        let errors = if res.errors.is_null() || res.errors_len == 0 {
            Vec::new()
        } else {
            slice::from_raw_parts(res.errors, res.errors_len)
                .iter()
                .map(|err| SyntaxError {
                    message: bytes_to_string(err.message_ptr, err.message_len).unwrap_or_default(),
                    span: err.span.into(),
                })
                .collect()
        };

        let statements = if res.stats.is_null() || res.stats_len == 0 {
            Vec::new()
        } else {
            slice::from_raw_parts(res.stats, res.stats_len)
                .iter()
                .map(|st| TopLevelStat {
                    kind: st.kind.into(),
                    span: st.span.into(),
                    exported: st.exported,
                    is_const: st.is_const,
                    name: bytes_to_string(st.name_ptr, st.name_len),
                })
                .collect()
        };

        let requires = if res.require_calls.is_null() || res.require_calls_len == 0 {
            Vec::new()
        } else {
            slice::from_raw_parts(res.require_calls, res.require_calls_len)
                .iter()
                .map(|req| RequireCall {
                    call_span: req.call_span.into(),
                    arg_span: req.arg_span.into(),
                    target: bytes_to_string(req.target_ptr, req.target_len).unwrap_or_default(),
                })
                .collect()
        };

        let details: ModuleDetails =
            if let Some(json_str) = bytes_to_string(res.details_json_ptr, res.details_json_len) {
                serde_json::from_str(&json_str)
                    .expect("failed to deserialize module details JSON from rogrid-luau C++ bridge")
            } else {
                ModuleDetails::default()
            };

        ParseOutput {
            lines: res.lines,
            hot_comments,
            errors,
            statements,
            requires,
            require_bindings: details.require_bindings,
            type_aliases: details.type_aliases,
            exported_calls: details.exported_calls,
            member_calls: details.member_calls,
        }
    };

    unsafe {
        ffi::rogrid_luau_parse_result_free(raw);
    }

    output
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
        assert_eq!(out.statements.len(), 3);
        assert_eq!(out.statements[0].kind, TopLevelStatKind::TypeAlias);
        assert!(out.statements[0].exported);
        assert_eq!(out.statements[0].name.as_deref(), Some("Item"));
        assert_eq!(out.statements[1].kind, TopLevelStatKind::LocalFunction);
        assert_eq!(out.statements[1].name.as_deref(), Some("helper"));
        assert_eq!(out.statements[2].kind, TopLevelStatKind::Return);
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
        assert_eq!(out.statements.len(), 2);
        assert_eq!(out.statements[0].kind, TopLevelStatKind::Local);
        assert!(out.statements[0].exported);
        assert_eq!(out.statements[0].name.as_deref(), Some("count"));
        assert_eq!(out.statements[1].kind, TopLevelStatKind::LocalFunction);
        assert!(out.statements[1].exported);
        assert_eq!(out.statements[1].name.as_deref(), Some("greet"));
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
        assert_eq!(out.type_aliases.len(), 1);
        assert_eq!(out.type_aliases[0].name, "Purchase");
        assert!(out.type_aliases[0].exported);
        assert_eq!(out.exported_calls.len(), 2);
        assert_eq!(out.exported_calls[0].export_name, "buy");
        assert_eq!(out.exported_calls[0].object, "Net");
        assert_eq!(out.exported_calls[0].method, "remote");
        assert_eq!(out.exported_calls[1].export_name, "aim");
        assert_eq!(out.exported_calls[1].args.len(), 2);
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
            CallArg::TypeAssertion { .. }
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
