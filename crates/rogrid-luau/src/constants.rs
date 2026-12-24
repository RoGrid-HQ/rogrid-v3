/// Official Luau parser fast flags enabled by default so RoGrid parses modern
/// Roblox Studio Luau syntax (including Luau Modularity `export` values and
/// conditional `if local` / `while local` bindings).
pub const DEFAULT_PARSER_BOOL_FLAGS: &[(&str, bool)] = &[
    ("LuauSolverV2", true),
    ("LuauExportValueSyntax", true),
    ("LuauExperimentalIfLocalSyntax", true),
    ("LuauExperimentalWhileLocalSyntax", true),
    ("LuauNoInline", true),
];

/// Binary AST wire header magic (`"RGAS"` in little-endian) and format version shared
/// between `cpp/ast_bin.cpp` and `src/decode.rs`.
pub const AST_BIN_MAGIC: u32 = 0x5247_4153;
pub const AST_BIN_VERSION: u8 = 1;

/// Maximum AST nesting depth accepted by the binary decoder (above Luau's own parser
/// recursion limit of 1000 so valid Luau never hits a decode panic).
pub const MAX_AST_DECODE_DEPTH: usize = 2048;
