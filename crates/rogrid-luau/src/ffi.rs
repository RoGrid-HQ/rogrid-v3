use std::ffi::c_void;

#[repr(C)]
pub struct RoGridLuauParseResult {
    pub owner: *mut c_void,
    pub data_ptr: *const u8,
    pub data_len: usize,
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
