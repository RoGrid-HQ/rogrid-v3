/// Official Luau parser fast flags enabled by default so RoGrid matches shipped
/// Roblox Studio / live Luau syntax. Experimental flags (`LuauExportValueSyntax`,
/// `LuauExperimentalIfLocalSyntax`, `LuauExperimentalWhileLocalSyntax`) stay `false`
/// until Roblox ships them natively; all compiler AST/analyzer plumbing for
/// `is_exported` remains intact so flipping them to `true` re-enables them cleanly.
pub const DEFAULT_PARSER_BOOL_FLAGS: &[(&str, bool)] = &[
    ("LuauSolverV2", true),
    ("LuauExportValueSyntax", false),
    ("LuauExperimentalIfLocalSyntax", false),
    ("LuauExperimentalWhileLocalSyntax", false),
    ("LuauNoInline", true),
];

/// Binary AST wire header magic (`"RGAS"` in little-endian) and format version shared
/// between `cpp/ast_bin.cpp` and `src/decode.rs`.
pub const AST_BIN_MAGIC: u32 = 0x5247_4153;
pub const AST_BIN_VERSION: u8 = 1;

/// Maximum AST nesting depth accepted by the binary decoder (above Luau's own parser
/// recursion limit of 1000 so valid Luau never hits a decode panic).
pub const MAX_AST_DECODE_DEPTH: usize = 2048;

/// Stack size (bytes) used when parsing larger Luau sources so deeply nested `elseif`
/// chains up to Luau's own recursion limit cannot overflow small platform stacks (e.g. 1 MiB).
pub const PARSER_THREAD_STACK_BYTES: usize = 8 * 1024 * 1024;

/// Source size threshold (bytes) above which parsing runs on a dedicated larger-stack thread.
pub const PARSER_LARGE_STACK_THRESHOLD_BYTES: usize = 512;
