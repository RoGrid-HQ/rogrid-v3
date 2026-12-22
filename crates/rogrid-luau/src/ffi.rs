use std::ffi::c_void;

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct RoGridLuauPosition {
    pub line: u32,
    pub column: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct RoGridLuauSpan {
    pub begin: RoGridLuauPosition,
    pub end: RoGridLuauPosition,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct RoGridLuauHotComment {
    pub header: bool,
    pub span: RoGridLuauSpan,
    pub content_ptr: *const u8,
    pub content_len: usize,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct RoGridLuauError {
    pub span: RoGridLuauSpan,
    pub message_ptr: *const u8,
    pub message_len: usize,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum RoGridLuauStatKind {
    Local = 0,
    LocalFunction = 1,
    Function = 2,
    TypeAlias = 3,
    TypeFunction = 4,
    Return = 5,
    Expr = 6,
    Assign = 7,
    Other = 8,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct RoGridLuauTopLevelStat {
    pub kind: RoGridLuauStatKind,
    pub span: RoGridLuauSpan,
    pub exported: bool,
    pub is_const: bool,
    pub name_ptr: *const u8,
    pub name_len: usize,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct RoGridLuauRequireCall {
    pub call_span: RoGridLuauSpan,
    pub arg_span: RoGridLuauSpan,
    pub target_ptr: *const u8,
    pub target_len: usize,
}

#[repr(C)]
pub struct RoGridLuauParseResult {
    pub owner: *mut c_void,
    pub lines: usize,
    pub hot_comments: *const RoGridLuauHotComment,
    pub hot_comments_len: usize,
    pub errors: *const RoGridLuauError,
    pub errors_len: usize,
    pub stats: *const RoGridLuauTopLevelStat,
    pub stats_len: usize,
    pub require_calls: *const RoGridLuauRequireCall,
    pub require_calls_len: usize,
    pub details_json_ptr: *const u8,
    pub details_json_len: usize,
}

unsafe extern "C" {
    pub fn rogrid_luau_set_bool_flag(name_ptr: *const u8, name_len: usize, value: bool) -> bool;

    pub fn rogrid_luau_parse(
        source_ptr: *const u8,
        source_len: usize,
        capture_comments: bool,
    ) -> *mut RoGridLuauParseResult;

    pub fn rogrid_luau_parse_result_free(result: *mut RoGridLuauParseResult);
}
